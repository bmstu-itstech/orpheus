//! Voice sample source: an optional preloaded head kept in RAM (RT-03) followed by an SPSC
//! ring buffer filled by an IO thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use rtrb::Consumer;

use super::UNKNOWN_FRAMES;

/// State shared between a source's feeder (IO thread) and the RT voice.
#[derive(Debug)]
pub struct SourceShared {
    /// RT has published a position from this particular source (not its predecessor).
    pub position_published: AtomicBool,
    /// Control has issued a newer seek. Never open a queued obsolete decoder.
    pub superseded: AtomicBool,
    /// Enough data buffered to start (or end of stream reached).
    pub primed: AtomicBool,
    /// The feeder pushed its last frame.
    pub eof: AtomicBool,
    pub failed: AtomicBool,
    /// Frames this source delivers in total (head + ring), or [`UNKNOWN_FRAMES`].
    pub total_frames: AtomicU64,
    /// Frames per loop iteration when looping (0 = not looping / unknown).
    pub loop_frames: AtomicU64,
    /// Frames pushed into the ring by the feeder.
    pub pushed: AtomicU64,
    /// Frames popped from the ring by the RT thread.
    pub popped: AtomicU64,
}

impl SourceShared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            position_published: AtomicBool::new(false),
            superseded: AtomicBool::new(false),
            primed: AtomicBool::new(false),
            eof: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            total_frames: AtomicU64::new(UNKNOWN_FRAMES),
            loop_frames: AtomicU64::new(0),
            pushed: AtomicU64::new(0),
            popped: AtomicU64::new(0),
        })
    }

    /// Frames currently waiting in the ring.
    pub fn buffered(&self) -> u64 {
        let pushed = self.pushed.load(Ordering::Acquire);
        pushed.saturating_sub(self.popped.load(Ordering::Acquire))
    }

    pub fn fail(&self) {
        self.failed.store(true, Ordering::Release);
        self.eof.store(true, Ordering::Release);
    }
}

/// Per-voice state readable from the control thread.
#[derive(Debug)]
pub struct VoiceShared {
    /// Playback position relative to file start, in engine frames.
    pub position: AtomicU64,
    /// File duration in µs, `-1` = unknown.
    pub duration_us: AtomicI64,
    pub started: AtomicBool,
    pub finished: AtomicBool,
}

impl VoiceShared {
    pub fn new(initial_position: u64) -> Arc<Self> {
        Arc::new(Self {
            position: AtomicU64::new(initial_position),
            duration_us: AtomicI64::new(-1),
            started: AtomicBool::new(false),
            finished: AtomicBool::new(false),
        })
    }
}

#[derive(Debug)]
pub struct Source {
    head: Option<Arc<[f32]>>,
    head_pos: usize,
    ring: Consumer<f32>,
    pub shared: Arc<SourceShared>,
    /// Offset of this source's first frame on the voice timeline (0 = trim start), in frames.
    pub origin: u64,
}

impl Source {
    pub fn new(
        head: Option<Arc<[f32]>>,
        ring: Consumer<f32>,
        shared: Arc<SourceShared>,
        origin: u64,
    ) -> Self {
        Self {
            head,
            head_pos: 0,
            ring,
            shared,
            origin,
        }
    }

    #[inline]
    fn head_left(&self) -> usize {
        self.head.as_ref().map_or(0, |h| h.len() - self.head_pos)
    }

    /// Can playback begin without an immediate underrun?
    #[inline]
    pub fn ready(&self) -> bool {
        self.head_left() > 0
            || self.shared.primed.load(Ordering::Acquire)
            || self.shared.eof.load(Ordering::Acquire)
    }

    #[inline]
    pub fn failed(&self) -> bool {
        self.head_left() == 0 && self.shared.failed.load(Ordering::Acquire)
    }

    /// Fill `dst` (interleaved stereo, even length) with as many frames as available.
    /// Returns frames read. RT-safe.
    #[inline]
    pub fn read(&mut self, dst: &mut [f32]) -> usize {
        let mut n = 0;
        if let Some(h) = &self.head {
            let k = (h.len() - self.head_pos).min(dst.len());
            dst[..k].copy_from_slice(&h[self.head_pos..self.head_pos + k]);
            self.head_pos += k;
            n = k;
        }
        if n < dst.len() {
            let avail = self.ring.slots() & !1;
            let want = avail.min(dst.len() - n);
            if want > 0 {
                let (filled, _) = self.ring.pop_partial_slice(&mut dst[n..n + want]);
                let got = filled.len();
                n += got;
                self.shared
                    .popped
                    .fetch_add((got / 2) as u64, Ordering::Release);
            }
        }
        n / 2
    }

    /// Nothing left and nothing more will come.
    #[inline]
    pub fn exhausted(&self) -> bool {
        self.head_left() == 0 && self.shared.eof.load(Ordering::Acquire) && self.ring.slots() < 2
    }
}

//! The function every driver (cpal stream, null driver, offline renderer) calls per block.
//!
//! Hand-over between drivers (device unplug → fallback → reconnect) needs the mixer to be
//! reachable from whichever thread currently drives audio. It lives in an `Arc<Mutex<_>>`
//! but the RT thread only ever uses **`try_lock`** — a single atomic compare-exchange that
//! never waits. The lock is contended only during a driver switch or panic recovery; then the
//! callback outputs one block of silence instead of blocking (RT-01).
//!
//! RT-05: rendering runs inside `catch_unwind`; a panic mutes the output, sets
//! `EngineShared::panicked` and the control thread raises an alert and rebuilds the mixer.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, TryLockError};

use super::{EngineShared, Mixer};

#[derive(Debug, Clone)]
pub struct RtCallback {
    mixer: Arc<Mutex<Mixer>>,
    shared: Arc<EngineShared>,
}

impl RtCallback {
    pub fn new(mixer: Mixer) -> Self {
        let shared = Arc::clone(mixer.shared());
        Self {
            mixer: Arc::new(Mutex::new(mixer)),
            shared,
        }
    }

    pub fn shared(&self) -> &Arc<EngineShared> {
        &self.shared
    }

    pub fn sample_rate(&self) -> u32 {
        self.shared.rate
    }

    /// Render interleaved **stereo** f32 into `out` and advance the master clock. RT-safe.
    pub fn process(&self, out: &mut [f32]) {
        let frames = (out.len() / 2) as u64;
        if self.shared.panicked.load(Ordering::Acquire) {
            out.fill(0.0);
        } else {
            match self.mixer.try_lock() {
                Ok(mut m) => {
                    let ok = catch_unwind(AssertUnwindSafe(|| m.render(out))).is_ok();
                    if !ok {
                        out.fill(0.0);
                        self.shared.panics.fetch_add(1, Ordering::Relaxed);
                        self.shared.panicked.store(true, Ordering::Release);
                    }
                }
                Err(TryLockError::WouldBlock) => out.fill(0.0),
                Err(TryLockError::Poisoned(_)) => {
                    out.fill(0.0);
                    self.shared.panicked.store(true, Ordering::Release);
                }
            }
        }
        self.shared.frames.fetch_add(frames, Ordering::AcqRel);
    }

    /// Called from a backend's error callback on buffer under/overflow.
    pub fn note_xrun(&self) {
        self.shared.xruns.fetch_add(1, Ordering::Relaxed);
    }

    /// Control-thread access (blocking lock) — used only for panic recovery.
    pub(crate) fn with_mixer<R>(&self, f: impl FnOnce(&mut Mixer) -> R) -> R {
        let mut g = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }
}

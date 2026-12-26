//! FFmpeg CLI pipe backend (§7.1 fallback "FFmpeg + own compositor"): frames are decoded by an
//! `ffmpeg` child process into RGBA and presented by timestamp against the screen clock.
//!
//! Limitations (README): no embedded audio (the Show Runner plays it through sd-audio, VID-40 /
//! ADR 0011), one process per playing video, loop restarts may cause a short hold.

mod decoder;
pub mod locate;
pub mod probe;

use std::collections::VecDeque;
use std::path::PathBuf;

use crossbeam_channel::TryRecvError;
use sd_core::engines::LoopMode;
use sd_model::TimeUs;

use super::timeline::Timeline;
use super::{OpenParams, SourceInfo, SourceStatus, VideoSource};
use crate::error::VideoError;
use crate::texture::Texture;
pub use decoder::{effective_rate, output_size};
use decoder::{DecodeJob, DecodedFrame, DecoderEvent, DecoderHandle};
pub use locate::{FfmpegPaths, locate};
pub use probe::{MediaProbe, probe, probe_with};

/// Frames buffered between decoder and presenter (1080p RGBA ≈ 8 MB each).
pub const DEFAULT_QUEUE_FRAMES: usize = 6;
/// Frames held locally by the presenter (look-ahead).
const LOCAL_QUEUE: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct FfmpegConfig {
    /// `None` = ffmpeg not found; opening a video then fails with `FfmpegMissing`.
    pub paths: Option<FfmpegPaths>,
    /// VID-33: `-hwaccel auto` (falls back to software automatically).
    pub hw_decode: bool,
    pub queue_frames: usize,
}

impl FfmpegConfig {
    /// Locate ffmpeg with the default search order.
    pub fn detect() -> Self {
        let paths = match locate() {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!("{e}: {}", e.hint());
                None
            }
        };
        Self {
            paths,
            hw_decode: true,
            queue_frames: DEFAULT_QUEUE_FRAMES,
        }
    }
}

/// What to play.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoSpec {
    pub path: PathBuf,
    pub in_point: TimeUs,
    pub out_point: Option<TimeUs>,
    pub looping: LoopMode,
}

#[derive(Debug)]
pub struct FfmpegSource {
    decoder: DecoderHandle,
    probe: Option<MediaProbe>,
    failed: Option<VideoError>,
    timeline: Timeline,
    generation: u64,
    current: Option<DecodedFrame>,
    queue: VecDeque<DecodedFrame>,
    /// Frame duration (from the probed frame rate).
    frame_dur: TimeUs,
    display_fps: u32,
    dropped: u64,
    late_marked: Option<(u32, TimeUs)>,
    eof_final: bool,
    last_pts: TimeUs,
}

impl FfmpegSource {
    pub fn open(
        cfg: &FfmpegConfig,
        spec: VideoSpec,
        params: OpenParams,
    ) -> Result<Self, VideoError> {
        let paths = cfg.paths.clone().ok_or(VideoError::FfmpegMissing)?;
        let timeline = Timeline::new(spec.in_point, spec.out_point, spec.looping);
        let job = DecodeJob {
            ffmpeg: paths.ffmpeg,
            ffprobe: paths.ffprobe,
            path: spec.path,
            in_point: timeline.in_point(),
            out_point: spec.out_point,
            plays: timeline.total_plays(),
            max_size: params.canvas,
            display_fps: params.display_fps.max(1),
            hw_decode: cfg.hw_decode,
            queue_frames: cfg.queue_frames,
        };
        Ok(Self {
            decoder: DecoderHandle::spawn(job)?,
            probe: None,
            failed: None,
            timeline,
            generation: 0,
            current: None,
            queue: VecDeque::new(),
            frame_dur: TimeUs::from_millis(33),
            display_fps: params.display_fps.max(1),
            dropped: 0,
            late_marked: None,
            eof_final: false,
            last_pts: TimeUs::ZERO,
        })
    }

    /// Pull decoder events while the local look-ahead has room.
    fn pump(&mut self) {
        while self.queue.len() < LOCAL_QUEUE && self.failed.is_none() {
            match self.decoder.events.try_recv() {
                Ok(DecoderEvent::Probed(p)) => {
                    self.timeline.set_duration(p.duration);
                    let (n, d) = effective_rate(p.frame_rate, self.display_fps);
                    self.frame_dur = TimeUs(1_000_000 * i64::from(d) / i64::from(n).max(1));
                    self.probe = Some(*p);
                }
                Ok(DecoderEvent::Frame(f)) if f.generation == self.generation => {
                    self.queue.push_back(f);
                }
                Ok(DecoderEvent::Frame(_)) => {}
                Ok(DecoderEvent::Eof {
                    generation,
                    iteration,
                }) if generation == self.generation => {
                    self.on_eof(iteration);
                }
                Ok(DecoderEvent::Eof { .. }) => {}
                Ok(DecoderEvent::Failed(e)) => self.failed = Some(e),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.failed.is_none() && !self.eof_final {
                        self.failed = Some(VideoError::ShutDown);
                    }
                    break;
                }
            }
        }
    }

    fn on_eof(&mut self, iteration: u32) {
        let last = self
            .timeline
            .total_plays()
            .is_some_and(|n| iteration + 1 >= n);
        if last {
            self.eof_final = true;
        }
        if self.timeline.segment().is_none() {
            // Unknown duration: the decoded stream defines it.
            let end = self.timeline.in_point() + self.last_pts + self.frame_dur;
            self.timeline.set_duration(Some(end));
        }
    }

    fn video_fps(&self) -> f64 {
        1_000_000.0 / self.frame_dur.0.max(1) as f64
    }
}

/// Ordering key of a frame.
fn key(f: &DecodedFrame) -> (u32, TimeUs) {
    (f.iteration, f.pts)
}

impl VideoSource for FfmpegSource {
    fn status(&mut self) -> SourceStatus {
        self.pump();
        if let Some(e) = &self.failed {
            if self.current.is_none() && self.queue.is_empty() {
                return SourceStatus::Failed(e.clone());
            }
        }
        if self.probe.is_some() && (self.current.is_some() || !self.queue.is_empty()) {
            SourceStatus::Ready
        } else {
            SourceStatus::Loading
        }
    }

    fn info(&self) -> Option<SourceInfo> {
        let p = self.probe.as_ref()?;
        Some(SourceInfo {
            size: (p.width.unwrap_or(0), p.height.unwrap_or(0)),
            duration: p.duration,
            fps: p.fps,
            has_audio: p.has_audio(),
        })
    }

    fn play(&mut self, now: TimeUs) {
        self.timeline.play(now);
    }

    fn pause(&mut self, now: TimeUs) {
        self.timeline.pause(now);
    }

    fn seek(&mut self, position: TimeUs, now: TimeUs) {
        self.timeline.seek(position, now);
        let loc = self.timeline.locate(now);
        self.generation += 1;
        self.queue.clear();
        self.eof_final = false;
        self.late_marked = None;
        let rel = loc.position - self.timeline.in_point();
        self.decoder.seek(self.generation, loc.iteration, rel);
    }

    fn frame_at(&mut self, now: TimeUs) -> Option<Texture> {
        let loc = self.timeline.locate(now);
        let want = (loc.iteration, loc.position - self.timeline.in_point());
        let mut advanced = 0u64;
        loop {
            self.pump();
            match self.queue.front() {
                Some(f) if key(f) <= want || self.current.is_none() => {
                    if let Some(f) = self.queue.pop_front() {
                        self.last_pts = f.pts;
                        self.current = Some(f);
                        advanced += 1;
                    }
                }
                _ => break,
            }
        }
        // Skipped frames count as dropped only when every frame should have been visible.
        if advanced > 1 && self.video_fps() <= f64::from(self.display_fps) * 1.01 {
            self.dropped += advanced - 1;
        }
        self.check_late(want, loc.finished);
        self.current.as_ref().map(|f| f.texture.clone())
    }

    fn position(&self, now: TimeUs) -> Option<TimeUs> {
        Some(self.timeline.locate(now).position)
    }

    fn remaining(&self, now: TimeUs) -> Option<TimeUs> {
        self.timeline.remaining(now)
    }

    fn is_finished(&self, now: TimeUs) -> bool {
        self.timeline.locate(now).finished
    }

    fn dropped_frames(&self) -> u64 {
        self.dropped
    }
}

impl FfmpegSource {
    /// A tick where the wanted frame is overdue and not decoded yet counts once per missing
    /// frame (decoder can't keep up).
    fn check_late(&mut self, want: (u32, TimeUs), finished: bool) {
        let Some(cur) = &self.current else { return };
        if finished || self.eof_final || !self.timeline.is_running() {
            return;
        }
        let abs = |iteration: u32, pts: TimeUs| match self.timeline.segment() {
            Some(seg) => TimeUs(seg.0.saturating_mul(i64::from(iteration))) + pts,
            None => pts,
        };
        let overdue = if self.timeline.segment().is_some() || want.0 == cur.iteration {
            abs(want.0, want.1) >= abs(cur.iteration, cur.pts) + self.frame_dur + self.frame_dur
        } else {
            want.0 > cur.iteration
        };
        if overdue && self.queue.is_empty() {
            let missing = (want.0, cur.pts + self.frame_dur);
            if self.late_marked != Some(missing) {
                self.late_marked = Some(missing);
                self.dropped += 1;
            }
        }
    }
}

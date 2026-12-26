//! One playing file instance on the RT thread (§11.1 "Voice"): source + gain + fades +
//! scheduled start + loop-aware position.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::Producer;
use sd_core::engines::VoiceId;
use sd_model::entities::Curve;

use super::source::{Source, VoiceShared};
use super::{EngineShared, Garbage, UNKNOWN_FRAMES, dispose};
use crate::dsp::Env;

/// Construction parameters (all times already converted to engine frames).
#[derive(Debug, Clone, Copy)]
pub struct VoiceParams {
    pub id: VoiceId,
    pub bus_slot: u16,
    pub gain: f32,
    pub fade_in: (u32, Curve),
    /// Automatic fade-out before the end (AUD-30).
    pub fade_out: (u32, Curve),
    /// Absolute engine frame to start at (CLK-03), `None` = as soon as ready.
    pub start_at: Option<u64>,
    /// Trim start in engine frames (position base).
    pub trim_start: u64,
    /// Micro fade for seek / hard stop (AUD-23).
    pub micro_fade: u32,
    /// Locked to the master clock (`VoiceSpec::clock_locked`, VID-40): late data is skipped
    /// instead of starting late; a voice without `start_at` is anchored at the first block it
    /// waits in (also after a seek).
    pub clock_locked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,
    Playing,
    Paused,
    AwaitSource,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    None,
    Pause,
    Stop,
    Swap,
}

#[cfg(test)]
mod seek_tests {
    use super::*;
    #[test]
    fn slow_seek_has_no_silent_gap_while_old_audio_is_available() {
        use super::super::SourceShared;
        let (_, rx) = rtrb::RingBuffer::new(8);
        let src = Source::new(Some(vec![0.4; 4096].into()), rx, SourceShared::new(), 0);
        let mut v = Voice::new(
            VoiceParams {
                id: VoiceId(1),
                bus_slot: 0,
                gain: 1.,
                fade_in: (0, Curve::Linear),
                fade_out: (0, Curve::Linear),
                start_at: None,
                trim_start: 0,
                micro_fade: 8,
                clock_locked: false,
            },
            Box::new(src),
            VoiceShared::new(0),
        );
        let (mut garbage, _rx) = rtrb::RingBuffer::new(8);
        let shared = EngineShared::new(48000, false);
        let mut ctx = Ctx {
            garbage: &mut garbage,
            shared: &shared,
        };
        let render = |v: &mut Voice, ctx: &mut Ctx<'_>| {
            let mut out = [0.; 128];
            assert_eq!(
                v.render(&mut out, &mut [0.; 128], 64, 0, ctx),
                Outcome::Alive
            );
            out
        };
        render(&mut v, &mut ctx);
        let (mut tx, rx) = rtrb::RingBuffer::new(512);
        let shared = SourceShared::new();
        v.seek(
            Box::new(Source::new(None, rx, shared.clone(), 480000)),
            8,
            &mut ctx,
        );
        for _ in 0..10 {
            assert!(render(&mut v, &mut ctx).iter().all(|s| *s > 0.39));
        }
        tx.push_entire_slice(&[-0.4; 256]).unwrap();
        shared.primed.store(true, Ordering::Release);
        render(&mut v, &mut ctx);
        assert!(render(&mut v, &mut ctx)[127] < -0.39);
    }

    #[test]
    fn clock_locked_voice_catches_up_after_underrun() {
        use super::super::SourceShared;
        let (mut tx, rx) = rtrb::RingBuffer::new(2048);
        let src_shared = SourceShared::new();
        let src = Source::new(None, rx, src_shared.clone(), 0);
        let mut v = Voice::new(
            VoiceParams {
                id: VoiceId(2),
                bus_slot: 0,
                gain: 1.0,
                fade_in: (0, Curve::Linear),
                fade_out: (0, Curve::Linear),
                start_at: Some(0),
                trim_start: 0,
                micro_fade: 4,
                clock_locked: true,
            },
            Box::new(src),
            VoiceShared::new(0),
        );
        let (mut garbage, _rx) = rtrb::RingBuffer::new(8);
        let shared = EngineShared::new(48000, false);
        let mut ctx = Ctx {
            garbage: &mut garbage,
            shared: &shared,
        };
        // Push 64 frames with value = frame_index, prime, and play block 0 (frames 0..64).
        let push_ramp = |tx: &mut rtrb::Producer<f32>, start: usize, count: usize| {
            let mut data = Vec::with_capacity(count * 2);
            for i in start..start + count {
                data.push(i as f32);
                data.push(i as f32);
            }
            tx.push_entire_slice(&data).unwrap();
        };
        push_ramp(&mut tx, 0, 64);
        src_shared.primed.store(true, Ordering::Release);
        let mut out = [0.0f32; 128];
        let mut scratch = [0.0f32; 128];
        assert_eq!(
            v.render(&mut out, &mut scratch, 64, 0, &mut ctx),
            Outcome::Alive
        );
        assert_eq!(out[0], 0.0);
        assert_eq!(out[126], 63.0);

        // Ring is empty for blocks 1 and 2 (frames 64..192) -> 2 underruns, 128 missed frames.
        out.fill(0.0);
        assert_eq!(
            v.render(&mut out, &mut scratch, 64, 64, &mut ctx),
            Outcome::Alive
        );
        assert!(out.iter().all(|&s| s == 0.0));
        out.fill(0.0);
        assert_eq!(
            v.render(&mut out, &mut scratch, 64, 128, &mut ctx),
            Outcome::Alive
        );
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(shared.underruns.load(Ordering::Relaxed), 2);

        // Feeder refills frames 64..320. Block 3 (block_start = 192) must skip 128 frames
        // (64..192) and play frames 192..256 so audio is back in exact sync with video.
        push_ramp(&mut tx, 64, 256);
        out.fill(0.0);
        assert_eq!(
            v.render(&mut out, &mut scratch, 64, 192, &mut ctx),
            Outcome::Alive
        );
        // After the 4-frame anti-click micro-fade, sample k equals 192 + k.
        assert_eq!(out[10 * 2], 202.0);
        assert_eq!(out[63 * 2], 255.0);
    }
}

/// Result of skipping the late part of a clock-locked voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    /// Caught up: start now.
    Done,
    /// Not enough data yet: keep waiting (the anchor moved by what was skipped).
    Wait,
    /// The source ended while skipping.
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Alive,
    Finished,
    Failed,
}

/// Per-render context handed down by the mixer.
pub(crate) struct Ctx<'a> {
    pub garbage: &'a mut Producer<Garbage>,
    pub shared: &'a EngineShared,
}

#[derive(Debug)]
pub struct Voice {
    pub id: VoiceId,
    pub bus_slot: u16,
    source: Box<Source>,
    pending: Option<Box<Source>>,
    shared: Arc<VoiceShared>,
    gain: Env,
    fade: Env,
    auto: Env,
    state: State,
    after: After,
    started: bool,
    p: VoiceParams,
    auto_started: bool,
    /// Frames played from the current source.
    played: u64,
    /// Missed frames accumulated from underruns on a clock-locked voice (VID-40).
    /// Skipped as soon as the ring refills so audio never drifts permanently behind video.
    late_frames: u64,
    pub(crate) reported: bool,
}

impl Voice {
    pub fn new(p: VoiceParams, source: Box<Source>, shared: Arc<VoiceShared>) -> Self {
        Self {
            id: p.id,
            bus_slot: p.bus_slot,
            source,
            pending: None,
            shared,
            gain: Env::new(p.gain),
            fade: Env::new(1.0),
            auto: Env::new(1.0),
            state: State::Waiting,
            after: After::None,
            started: false,
            p,
            auto_started: false,
            played: 0,
            late_frames: 0,
            reported: false,
        }
    }

    pub fn is_finished(&self) -> bool {
        self.state == State::Finished
    }

    pub fn stop(&mut self, frames: u32, curve: Curve) {
        match self.state {
            State::Playing => {
                let frames = frames.max(self.p.micro_fade);
                // never lengthen a fade that is already shorter
                if !(self.after == After::Stop && self.fade.remaining() <= frames) {
                    self.fade.ramp_to(0.0, frames, curve);
                }
                self.after = After::Stop;
            }
            State::Finished => {}
            _ => self.state = State::Finished,
        }
    }

    pub fn pause(&mut self, frames: u32, curve: Curve) {
        match self.state {
            State::Playing if self.after != After::Stop => {
                self.fade.ramp_to(0.0, frames.max(self.p.micro_fade), curve);
                self.after = After::Pause;
            }
            State::Waiting => {
                self.state = State::Paused;
                if self.p.clock_locked {
                    // Re-anchored when resumed (the picture also starts on resume).
                    self.p.start_at = None;
                }
            }
            _ => {}
        }
    }

    pub fn resume(&mut self, frames: u32, curve: Curve) {
        let frames = frames.max(self.p.micro_fade);
        match self.state {
            State::Paused => {
                if self.started && !self.source.ready() {
                    // A seek during pause installed a new source. Re-enter the normal
                    // startup path; only clock-locked media skips late audio.
                    self.state = State::Waiting;
                    self.p.start_at = None;
                    self.p.fade_in = (frames, curve);
                    return;
                }
                self.state = if self.started {
                    State::Playing
                } else {
                    State::Waiting
                };
                if self.started {
                    self.fade.set(0.0);
                    self.fade.ramp_to(1.0, frames, curve);
                }
            }
            State::Playing if self.after == After::Pause => {
                if self.pending.is_some() {
                    self.after = After::Swap;
                    self.fade
                        .ramp_to(0.0, self.p.micro_fade.max(1), Curve::Linear);
                } else {
                    self.after = After::None;
                    self.fade.ramp_to(1.0, frames, curve);
                }
            }
            _ => {}
        }
    }

    pub fn set_gain(&mut self, gain: f32, frames: u32, curve: Curve) {
        self.gain.ramp_to(gain, frames, curve);
    }

    /// Seek = swap to a new source after a micro fade-out (AUD-23).
    pub(crate) fn seek(&mut self, src: Box<Source>, fade: u32, ctx: &mut Ctx<'_>) {
        if let Some(old) = self.pending.replace(src) {
            dispose(ctx.garbage, Garbage::Source(old), ctx.shared);
        }
        match self.state {
            State::Playing if self.after != After::Stop => {
                if self.after == After::None && !self.p.clock_locked {
                    // Continue the audible source until the destination is primed.
                    return;
                }
                self.fade.ramp_to(0.0, fade.max(1), Curve::Linear);
                if self.after != After::Pause {
                    self.after = After::Swap;
                }
            }
            State::Playing | State::Finished => {}
            State::Waiting | State::Paused | State::AwaitSource => self.swap_now(ctx),
        }
    }

    fn swap_now(&mut self, ctx: &mut Ctx<'_>) {
        let Some(new) = self.pending.take() else {
            return;
        };
        let old = std::mem::replace(&mut self.source, new);
        dispose(ctx.garbage, Garbage::Source(old), ctx.shared);
        self.played = 0;
        self.late_frames = 0;
        self.auto_started = false;
        self.auto.set(1.0);
        if self.started {
            // resume with a micro fade-in at the new position
            self.p.fade_in = (self.p.micro_fade, Curve::Linear);
        }
        if self.state != State::Paused {
            self.state = State::Waiting;
        }
        if !(self.p.clock_locked && !self.started) {
            // A clock-locked voice sought before it started keeps its planned start: it
            // begins there at the new position (with its picture, VID-40).
            self.p.start_at = None;
        }
    }

    fn begin(&mut self) {
        self.state = State::Playing;
        self.started = true;
        self.shared.started.store(true, Ordering::Relaxed);
        let (len, curve) = self.p.fade_in;
        if len > 0 {
            self.fade.set(0.0);
            self.fade.ramp_to(1.0, len, curve);
        } else {
            self.fade.set(1.0);
        }
    }

    fn publish_position(&self) {
        let mut rel = self.source.origin + self.played;
        let loop_len = self.source.shared.loop_frames.load(Ordering::Relaxed);
        if loop_len > 0 {
            rel %= loop_len;
        }
        self.shared
            .position
            .store(self.p.trim_start + rel, Ordering::Relaxed);
        self.source
            .shared
            .position_published
            .store(true, Ordering::Release);
    }

    /// Index (within the next `got` frames) at which the automatic fade-out starts.
    fn auto_trigger(&self, got: usize) -> Option<usize> {
        let (len, _) = self.p.fade_out;
        if self.auto_started || len == 0 {
            return None;
        }
        let total = self.source.shared.total_frames.load(Ordering::Relaxed);
        if total == UNKNOWN_FRAMES {
            return None;
        }
        let at = total.saturating_sub(u64::from(len));
        (self.played + got as u64 > at).then(|| at.saturating_sub(self.played) as usize)
    }

    fn mix(&mut self, bus: &mut [f32], scratch: &[f32], at: usize, got: usize) {
        let trig = self.auto_trigger(got);
        for k in 0..got {
            if trig == Some(k) {
                let total = self.source.shared.total_frames.load(Ordering::Relaxed);
                let left = total.saturating_sub(self.played + k as u64).max(1);
                let (len, curve) = self.p.fade_out;
                self.auto
                    .ramp_to(0.0, left.min(u64::from(len)) as u32, curve);
                self.auto_started = true;
            }
            let g = self.gain.next_value() * self.fade.next_value() * self.auto.next_value();
            let o = (at + k) * 2;
            bus[o] += scratch[k * 2] * g;
            bus[o + 1] += scratch[k * 2 + 1] * g;
        }
    }

    /// Render up to `n` frames additively into `bus`. RT-safe.
    pub(crate) fn render(
        &mut self,
        bus: &mut [f32],
        scratch: &mut [f32],
        n: usize,
        block_start: u64,
        ctx: &mut Ctx<'_>,
    ) -> Outcome {
        let out = self.render_inner(bus, scratch, n, block_start, ctx);
        if out == Outcome::Alive {
            self.publish_position();
        } else {
            self.state = State::Finished;
            self.shared.finished.store(true, Ordering::Release);
        }
        out
    }

    fn render_inner(
        &mut self,
        bus: &mut [f32],
        scratch: &mut [f32],
        n: usize,
        block_start: u64,
        ctx: &mut Ctx<'_>,
    ) -> Outcome {
        let mut i = 0usize;
        if self.state == State::Playing
            && self.after == After::None
            && self.pending.as_ref().is_some_and(|s| s.ready())
        {
            self.fade
                .ramp_to(0., self.p.micro_fade.max(1), Curve::Linear);
            self.after = After::Swap;
        }
        match self.state {
            State::Finished => return Outcome::Finished,
            State::Paused | State::AwaitSource => return Outcome::Alive,
            State::Waiting => {
                if self.source.failed() {
                    return Outcome::Failed;
                }
                if self.p.clock_locked && self.p.start_at.is_none() {
                    self.p.start_at = Some(block_start);
                }
                if !self.source.ready() {
                    return Outcome::Alive;
                }
                if let Some(at) = self.p.start_at {
                    if at >= block_start + n as u64 {
                        return Outcome::Alive;
                    }
                    if self.p.clock_locked && at < block_start {
                        match self.skip_late(at, block_start - at, scratch) {
                            Skip::Done => {}
                            Skip::Wait => return Outcome::Alive,
                            Skip::Ended => return Outcome::Finished,
                        }
                    }
                    i = at.saturating_sub(block_start) as usize;
                }
                self.begin();
            }
            State::Playing => {
                if self.p.clock_locked && self.late_frames > 0 && self.after == After::None {
                    let chunk = (scratch.len() / 2).max(1) as u64;
                    while self.late_frames > 0 {
                        let want = self.late_frames.min(chunk) as usize;
                        let got = self.source.read(&mut scratch[..want * 2]);
                        self.played += got as u64;
                        self.late_frames -= got as u64;
                        if got < want {
                            break;
                        }
                    }
                    if self.late_frames > 0 {
                        if self.source.exhausted() {
                            if self.pending.is_some() {
                                self.swap_now(ctx);
                                return Outcome::Alive;
                            }
                            return if self.source.failed() {
                                Outcome::Failed
                            } else {
                                Outcome::Finished
                            };
                        }
                        self.late_frames += (n - i) as u64;
                        ctx.shared.underruns.fetch_add(1, Ordering::Relaxed);
                        return Outcome::Alive;
                    }
                    // Entering mid-signal after an underrun gap: never resume with a click.
                    self.fade.set(0.0);
                    self.fade
                        .ramp_to(1.0, self.p.micro_fade.max(1), Curve::Linear);
                }
            }
        }
        while i < n {
            let mut want = n - i;
            if self.after != After::None {
                want = want.min(self.fade.remaining() as usize);
            }
            let got = if want == 0 {
                0
            } else {
                self.source.read(&mut scratch[..want * 2])
            };
            self.mix(bus, scratch, i, got);
            i += got;
            self.played += got as u64;
            if self.after != After::None && !self.fade.is_active() {
                return self.finish_fade(ctx);
            }
            if got < want {
                // Seek replaces the old feeder. If its ring runs dry before the
                // fade ends, waiting for more old samples can stall forever.
                if self.after == After::Swap
                    || (self.after == After::Pause && self.pending.is_some())
                {
                    return self.finish_fade(ctx);
                }
                if self.source.exhausted() {
                    if self.after == After::None && self.pending.is_some() {
                        self.swap_now(ctx);
                        return Outcome::Alive;
                    }
                    return if self.source.failed() {
                        Outcome::Failed
                    } else {
                        Outcome::Finished
                    };
                }
                if self.p.clock_locked && self.after == After::None {
                    self.late_frames += (n - i) as u64;
                }
                ctx.shared.underruns.fetch_add(1, Ordering::Relaxed);
                return Outcome::Alive;
            }
        }
        Outcome::Alive
    }

    /// Clock-locked voice that could not start at `at`: drop the `late` frames it should
    /// already have played (into the scratch buffer, no allocation) so it starts in sync.
    fn skip_late(&mut self, at: u64, late: u64, scratch: &mut [f32]) -> Skip {
        let chunk = (scratch.len() / 2).max(1) as u64;
        let mut left = late;
        while left > 0 {
            let want = left.min(chunk) as usize;
            let got = self.source.read(&mut scratch[..want * 2]);
            self.played += got as u64;
            left -= got as u64;
            if got < want {
                break;
            }
        }
        let skipped = late - left;
        if skipped > 0 && self.p.fade_in.0 < self.p.micro_fade {
            // Entering mid-signal: never start with a click.
            self.p.fade_in = (self.p.micro_fade, Curve::Linear);
        }
        if left == 0 {
            return Skip::Done;
        }
        if self.source.exhausted() {
            return Skip::Ended;
        }
        self.p.start_at = Some(at + skipped);
        Skip::Wait
    }

    fn finish_fade(&mut self, ctx: &mut Ctx<'_>) -> Outcome {
        let after = std::mem::replace(&mut self.after, After::None);
        match after {
            After::Stop => Outcome::Finished,
            After::Pause => {
                self.state = State::Paused;
                if self.pending.is_some() {
                    self.swap_now(ctx);
                }
                Outcome::Alive
            }
            After::Swap => {
                if self.pending.is_some() {
                    self.swap_now(ctx);
                } else {
                    self.state = State::AwaitSource;
                }
                Outcome::Alive
            }
            After::None => Outcome::Alive,
        }
    }
}

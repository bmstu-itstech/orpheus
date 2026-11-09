//! Feeder: decoder + resampler + trim/loop logic producing engine-rate stereo frames for one
//! voice source. Lives on an IO thread (RT-03); may allocate and block on disk.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::Producer;
use sd_core::engines::LoopMode;
use sd_model::TimeUs;

use crate::decode::{Decoder, StreamResampler, open_decoder};
use crate::error::AudioError;
use crate::rt::{SourceShared, UNKNOWN_FRAMES};

/// What to play: the file range and loop mode of a voice, plus where this source begins.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenRequest {
    pub path: PathBuf,
    pub start: TimeUs,
    pub end: Option<TimeUs>,
    pub looping: LoopMode,
    /// Offset of the source's first frame on the voice timeline (engine frames).
    pub origin: u64,
    /// Frames after `origin` already covered by a RAM head (not to be produced again).
    pub skip: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// Pushed something; more work may remain.
    Progress,
    /// Ring is full.
    Full,
    /// Everything was delivered.
    Done,
    /// Not attached to a ring yet.
    Idle,
}

pub struct Feeder {
    decoder: Box<dyn Decoder>,
    resampler: Option<StreamResampler>,
    file_rate: u32,
    out_rate: u32,
    start_in: u64,
    end_in: Option<u64>,
    /// Remaining additional loop iterations (`None` = forever).
    loops_left: Option<u32>,
    looping: bool,
    pos_in: u64,
    /// Timeline frames placed into `pending` (or delivered) so far.
    produced: u64,
    total: Option<u64>,
    pending: Vec<f32>,
    pending_pos: usize,
    decoded: Vec<f32>,
    input_done: bool,
    producer: Option<Producer<f32>>,
    shared: Option<Arc<SourceShared>>,
    source_origin: u64,
    pushed: u64,
    prime_frames: u64,
    duration: Option<TimeUs>,
}

impl std::fmt::Debug for Feeder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Feeder")
            .field("produced", &self.produced)
            .field("total", &self.total)
            .finish()
    }
}

fn convert(frames: u64, from: u32, to: u32) -> u64 {
    let num = u128::from(frames) * u128::from(to) + u128::from(from) / 2;
    (num / u128::from(from.max(1))) as u64
}

impl Feeder {
    /// Open the file and position the decoder at `origin + skip` on the voice timeline.
    pub fn open(req: &OpenRequest, out_rate: u32, prime_frames: u64) -> Result<Self, AudioError> {
        let mut decoder = open_decoder(&req.path)?;
        let fmt = decoder.format();
        let file_rate = fmt.sample_rate;
        let start_in = req.start.to_samples(file_rate);
        let mut end_in = req
            .end
            .map(|e| e.to_samples(file_rate))
            .or(fmt.total_frames);
        if let (Some(e), Some(t)) = (end_in, fmt.total_frames) {
            end_in = Some(e.min(t));
        }
        if end_in.is_some_and(|e| e <= start_in) {
            return Err(AudioError::Config(format!(
                "{}: empty play range (start beyond end)",
                req.path.display()
            )));
        }
        let iter_len = end_in.map(|e| convert(e - start_in, file_rate, out_rate));
        let plays = match req.looping {
            LoopMode::Once => Some(1u32),
            LoopMode::Times(n) => Some(n.max(1)),
            LoopMode::Forever => None,
        };
        let total = match (iter_len, plays) {
            (Some(l), Some(p)) => Some(l.saturating_mul(u64::from(p))),
            _ => None,
        };
        let offset = req.origin + req.skip;
        let (iter, within) = match iter_len {
            Some(l) if l > 0 => (offset / l, offset % l),
            _ => (0, offset),
        };
        let loops_left = plays.map(|p| p.saturating_sub(1).saturating_sub(iter as u32));
        let pos_in = start_in + convert(within, out_rate, file_rate);
        if pos_in > 0 {
            decoder.seek(pos_in)?;
        }
        let resampler = if file_rate == out_rate {
            None
        } else {
            Some(StreamResampler::new(file_rate, out_rate)?)
        };
        let input_done = total.is_some_and(|t| offset >= t);
        Ok(Self {
            decoder,
            resampler,
            file_rate,
            out_rate,
            start_in,
            end_in,
            loops_left,
            looping: plays != Some(1),
            pos_in,
            produced: offset,
            total,
            pending: Vec::new(),
            pending_pos: 0,
            decoded: Vec::new(),
            input_done,
            producer: None,
            shared: None,
            source_origin: req.origin,
            pushed: 0,
            prime_frames,
            duration: fmt.duration(),
        })
    }

    pub fn duration(&self) -> Option<TimeUs> {
        self.duration
    }

    /// Frames per loop iteration at the engine rate.
    pub fn iteration_frames(&self) -> Option<u64> {
        self.end_in
            .map(|e| convert(e - self.start_in, self.file_rate, self.out_rate))
    }

    /// Connect to a ring buffer. `source_origin` = timeline offset of the source's first frame.
    pub fn attach(
        &mut self,
        producer: Producer<f32>,
        shared: Arc<SourceShared>,
        source_origin: u64,
    ) {
        self.source_origin = source_origin;
        let total = self
            .total
            .map_or(UNKNOWN_FRAMES, |t| t.saturating_sub(source_origin));
        shared.total_frames.store(total, Ordering::Release);
        if self.looping {
            shared
                .loop_frames
                .store(self.iteration_frames().unwrap_or(0), Ordering::Release);
        }
        self.producer = Some(producer);
        self.shared = Some(shared);
        self.pushed = 0;
    }

    fn end_iteration(&mut self) -> Result<(), AudioError> {
        match self.loops_left {
            Some(0) => {
                self.input_done = true;
                if let Some(r) = self.resampler.as_mut() {
                    let mut tail = Vec::new();
                    r.flush(&mut tail)?;
                    self.append(&tail);
                }
            }
            left => {
                self.loops_left = left.map(|l| l - 1);
                self.decoder.seek(self.start_in)?;
                self.pos_in = self.start_in;
            }
        }
        Ok(())
    }

    /// Append engine-rate frames to `pending`, capped at the timeline total.
    fn append(&mut self, frames: &[f32]) {
        let mut n = frames.len() / 2;
        if let Some(t) = self.total {
            n = n.min(t.saturating_sub(self.produced) as usize);
            if self.produced + n as u64 >= t {
                self.input_done = true;
            }
        }
        self.pending.extend_from_slice(&frames[..n * 2]);
        self.produced += n as u64;
    }

    /// Decode until `pending` has data or the input is finished. Returns false at the end.
    fn produce(&mut self) -> Result<bool, AudioError> {
        let mut guard = 0;
        while self.pending_pos >= self.pending.len() {
            if self.input_done {
                return Ok(false);
            }
            self.pending.clear();
            self.pending_pos = 0;
            self.decoded.clear();
            let got = self.decoder.read(&mut self.decoded)? as u64;
            let mut frames = got;
            let mut reached_end = got == 0;
            if let Some(end) = self.end_in {
                let left = end.saturating_sub(self.pos_in);
                if frames >= left {
                    frames = left;
                    reached_end = true;
                }
            }
            self.pos_in += frames;
            let chunk = std::mem::take(&mut self.decoded);
            let slice = &chunk[..(frames as usize) * 2];
            match self.resampler.as_mut() {
                Some(r) => {
                    let mut out = Vec::with_capacity(slice.len() + 64);
                    r.push(slice, &mut out)?;
                    self.append(&out);
                }
                None => self.append(slice),
            }
            self.decoded = chunk;
            if reached_end {
                if got == 0 && frames == 0 {
                    guard += 1;
                    if guard > 2 {
                        // a file that yields nothing even after looping back
                        self.loops_left = Some(0);
                    }
                }
                self.end_iteration()?;
            }
        }
        Ok(true)
    }

    /// Copy up to `frames` frames into `out` (used to build a preload head).
    pub fn take_frames(&mut self, frames: u64, out: &mut Vec<f32>) -> Result<(), AudioError> {
        let mut left = frames as usize;
        while left > 0 && self.produce()? {
            let avail = (self.pending.len() - self.pending_pos) / 2;
            let k = avail.min(left);
            out.extend_from_slice(&self.pending[self.pending_pos..self.pending_pos + k * 2]);
            self.pending_pos += k * 2;
            left -= k;
        }
        Ok(())
    }

    fn mark_eof(&mut self) {
        if let Some(s) = &self.shared {
            s.primed.store(true, Ordering::Release);
            s.eof.store(true, Ordering::Release);
        }
    }

    /// Push up to `budget` frames into the ring. Errors leave the source marked failed.
    pub fn fill(&mut self, budget: usize) -> Result<Fill, AudioError> {
        if self.producer.is_none() {
            return Ok(Fill::Idle);
        }
        let mut pushed_now = 0usize;
        loop {
            if self.pending_pos >= self.pending.len() {
                let more = self.produce().inspect_err(|_| {
                    if let Some(s) = &self.shared {
                        s.fail();
                    }
                })?;
                if !more {
                    self.mark_eof();
                    return Ok(Fill::Done);
                }
            }
            let Some(prod) = self.producer.as_mut() else {
                return Ok(Fill::Idle);
            };
            let free = prod.slots() & !1;
            if free == 0 {
                return Ok(if pushed_now > 0 {
                    Fill::Progress
                } else {
                    Fill::Full
                });
            }
            let k = free.min(self.pending.len() - self.pending_pos);
            let slice = &self.pending[self.pending_pos..self.pending_pos + k];
            if prod.push_entire_slice(slice).is_err() {
                return Ok(Fill::Full);
            }
            self.pending_pos += k;
            self.pushed += (k / 2) as u64;
            pushed_now += k / 2;
            if let Some(s) = &self.shared {
                s.pushed.fetch_add((k / 2) as u64, Ordering::Release);
                let remaining = self
                    .total
                    .map_or(u64::MAX, |t| t.saturating_sub(self.source_origin));
                if self.pushed >= self.prime_frames.min(remaining) {
                    s.primed.store(true, Ordering::Release);
                }
            }
            if pushed_now >= budget {
                return Ok(Fill::Progress);
            }
        }
    }

    /// Mark the attached source as failed (e.g. on a decode error).
    pub fn fail(&self) {
        if let Some(s) = &self.shared {
            s.fail();
        }
    }
}

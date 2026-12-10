//! Bus graph (§11.1, AUD-40/41/65): sum → test signal → gain/mute/pan → limiter → meter tap
//! → parent. Built on the control thread, swapped in atomically via [`super::Cmd::SetGraph`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use sd_model::command::TestSignal;
use sd_model::entities::Curve;

use super::{MAX_BLOCK, MAX_BUS_SLOTS};
use crate::dsp::signal::{PinkNoise, Sine, TEST_LEVEL};
use crate::dsp::{DelayLine, DuckingProcessor, Env, GraphicEq10, Limiter, pan_gains};

/// Lock-free meter tap (AUD-55): the RT thread accumulates, the meter thread takes & resets.
#[derive(Debug, Default)]
pub struct MeterTap {
    peak: [AtomicU32; 2],
    sumsq: [AtomicU64; 2],
    frames: AtomicU64,
    clipped: AtomicBool,
}

/// Fixed-point scale of the sum of squares.
const SUMSQ_SCALE: f64 = 16_777_216.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TapSnapshot {
    pub peak: [f32; 2],
    /// Mean square per channel; `None` when no frames were recorded.
    pub mean_sq: Option<[f64; 2]>,
    pub clipped: bool,
}

impl MeterTap {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// RT side: record one block of interleaved stereo.
    #[inline]
    pub fn record(&self, buf: &[f32]) {
        let mut peak = [0.0f32; 2];
        let mut sq = [0.0f64; 2];
        for f in buf.chunks_exact(2) {
            for c in 0..2 {
                let v = f[c].abs().min(16.0);
                peak[c] = peak[c].max(v);
                sq[c] += f64::from(v * v);
            }
        }
        for c in 0..2 {
            // non-negative floats order like their bit patterns
            self.peak[c].fetch_max(peak[c].to_bits(), Ordering::Relaxed);
            self.sumsq[c].fetch_add((sq[c] * SUMSQ_SCALE) as u64, Ordering::Relaxed);
        }
        self.frames
            .fetch_add((buf.len() / 2) as u64, Ordering::Relaxed);
        if peak[0] >= 1.0 || peak[1] >= 1.0 {
            self.clipped.store(true, Ordering::Relaxed);
        }
    }

    /// Meter-thread side: read and reset.
    pub fn take(&self) -> TapSnapshot {
        let frames = self.frames.swap(0, Ordering::Relaxed);
        let peak = [0, 1].map(|c| f32::from_bits(self.peak[c].swap(0, Ordering::Relaxed)));
        let sums = [0, 1].map(|c| self.sumsq[c].swap(0, Ordering::Relaxed) as f64 / SUMSQ_SCALE);
        let mean_sq = (frames > 0).then(|| sums.map(|s| s / frames as f64));
        TapSnapshot {
            peak,
            mean_sq,
            clipped: self.clipped.swap(false, Ordering::Relaxed),
        }
    }
}

#[derive(Debug)]
pub struct BusRt {
    pub slot: u16,
    pub parent: Option<usize>,
    pub ducking_source: Option<usize>,
    buf: Vec<f32>,
    gain: Env,
    pan: Env,
    mute: Env,
    user_mute: bool,
    solo_mute: bool,
    pub eq: GraphicEq10,
    pub ducking: DuckingProcessor,
    limiter: Option<Limiter>,
    test: Option<TestSignal>,
    sine: Sine,
    pink: PinkNoise,
    pub tap: Arc<MeterTap>,
}

impl BusRt {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        slot: u16,
        parent: Option<usize>,
        ducking_source: Option<usize>,
        gain: f32,
        pan: f32,
        user_mute: bool,
        solo_mute: bool,
        eq_gains: &[f32],
        ducking_params: Option<(f32, f32, f32, f32)>,
        limiter: Option<Limiter>,
        rate: u32,
        tap: Arc<MeterTap>,
    ) -> Self {
        let audible = !(user_mute || solo_mute);
        let mut eq = GraphicEq10::new(rate);
        eq.set_gains(eq_gains);
        let mut ducking = DuckingProcessor::new(rate);
        if let Some((thresh, red, att, rel)) = ducking_params {
            ducking.set_params(thresh, red, att, rel);
            ducking.set_enabled(true);
        }
        Self {
            slot,
            parent,
            ducking_source,
            buf: vec![0.0; MAX_BLOCK * 2],
            gain: Env::new(gain),
            pan: Env::new(pan),
            mute: Env::new(if audible { 1.0 } else { 0.0 }),
            user_mute,
            solo_mute,
            eq,
            ducking,
            limiter,
            test: None,
            sine: Sine::new(1000.0, rate),
            pink: PinkNoise::new(0x9E37_79B9 ^ u32::from(slot)),
            tap,
        }
    }

    fn update_mute(&mut self, ramp: u32) {
        let target = if self.user_mute || self.solo_mute {
            0.0
        } else {
            1.0
        };
        if self.mute.target() != target {
            self.mute.ramp_to(target, ramp, Curve::Linear);
        }
    }

    pub fn set_gain(&mut self, gain: f32, frames: u32, curve: Curve) {
        self.gain.ramp_to(gain, frames, curve);
    }
    pub fn set_pan(&mut self, pan: f32, frames: u32) {
        self.pan.ramp_to(pan, frames, Curve::Linear);
    }
    pub fn set_mute(&mut self, mute: bool, ramp: u32) {
        self.user_mute = mute;
        self.update_mute(ramp);
    }
    pub fn set_solo_mute(&mut self, muted: bool, ramp: u32) {
        self.solo_mute = muted;
        self.update_mute(ramp);
    }
    pub fn set_test(&mut self, signal: Option<TestSignal>) {
        self.test = signal;
    }

    fn process(&mut self, n: usize, meters: bool) {
        let buf = &mut self.buf[..n * 2];
        match self.test {
            Some(TestSignal::Sine) => {
                for f in buf.chunks_exact_mut(2) {
                    let s = self.sine.next_sample() * TEST_LEVEL;
                    f[0] = s;
                    f[1] = s;
                }
            }
            Some(TestSignal::PinkNoise) => {
                for f in buf.chunks_exact_mut(2) {
                    let s = self.pink.next_sample() * TEST_LEVEL;
                    f[0] = s;
                    f[1] = s;
                }
            }
            None => {}
        }
        for f in buf.chunks_exact_mut(2) {
            let g = self.gain.next_value() * self.mute.next_value();
            let (gl, gr) = if self.pan.is_active() || self.pan.value() != 0.0 {
                pan_gains(self.pan.next_value())
            } else {
                (1.0, 1.0)
            };
            f[0] *= g * gl;
            f[1] *= g * gr;
        }
        self.eq.process(buf);
        if let Some(l) = self.limiter.as_mut() {
            l.process(buf);
        }
        if meters {
            self.tap.record(buf);
        }
    }

    /// Carry runtime state over from the previous graph's bus with the same slot.
    fn adopt(&mut self, old: &mut BusRt, ramp: u32) {
        let (g, p) = (self.gain.target(), self.pan.target());
        let m = self.mute.target();
        self.gain = Env::new(old.gain.value());
        self.gain.ramp_to(g, ramp, Curve::Linear);
        self.pan = Env::new(old.pan.value());
        self.pan.ramp_to(p, ramp, Curve::Linear);
        self.mute = Env::new(old.mute.value());
        self.mute.ramp_to(m, ramp, Curve::Linear);
        self.eq.adopt(&old.eq);
        self.ducking.adopt(&old.ducking);
        self.test = old.test;
        self.sine = old.sine;
        self.pink = old.pink;
        if let (Some(new), Some(prev)) = (self.limiter.as_mut(), old.limiter.as_mut()) {
            if new.same_shape(prev) && new.ceiling() == prev.ceiling() {
                std::mem::swap(new, prev);
            }
        }
    }
}

#[derive(Debug)]
pub struct Graph {
    buses: Vec<BusRt>,
    order: Vec<usize>,
    master: usize,
    slot_to_index: [u16; MAX_BUS_SLOTS],
    delay: DelayLine,
}

impl Graph {
    /// `buses[master]` must be the root. Parents must be valid indices.
    pub fn new(buses: Vec<BusRt>, master: usize, delay_frames: usize) -> Self {
        let mut slot_to_index = [u16::MAX; MAX_BUS_SLOTS];
        for (i, b) in buses.iter().enumerate() {
            if let Some(s) = slot_to_index.get_mut(usize::from(b.slot)) {
                *s = i as u16;
            }
        }
        let depth = |mut i: usize| {
            let mut d = 0usize;
            while let Some(p) = buses[i].parent {
                if d > buses.len() {
                    break; // cycle guard
                }
                d += 1;
                i = p;
            }
            d
        };
        let mut order: Vec<usize> = (0..buses.len()).filter(|&i| i != master).collect();
        // Children before parents; at the same depth, ducked buses after the others so a
        // ducking source has normally been processed first. A plain key keeps the order total
        // (a pairwise "a ducks b" comparator is not transitive and `sort` may panic on it).
        order.sort_by_key(|&i| {
            (
                std::cmp::Reverse(depth(i)),
                buses[i].ducking_source.is_some(),
                i,
            )
        });
        Self {
            buses,
            order,
            master,
            slot_to_index,
            delay: DelayLine::new(delay_frames),
        }
    }

    pub fn bus_count(&self) -> usize {
        self.buses.len()
    }

    #[inline]
    pub fn index_of_slot(&self, slot: u16) -> Option<usize> {
        match self.slot_to_index.get(usize::from(slot)) {
            Some(&i) if i != u16::MAX => Some(usize::from(i)),
            _ => None,
        }
    }

    #[inline]
    pub fn bus_mut(&mut self, slot: u16) -> Option<&mut BusRt> {
        let i = self.index_of_slot(slot)?;
        self.buses.get_mut(i)
    }

    /// Input buffer for voices routed to `slot` (master if the slot is unknown).
    #[inline]
    pub fn input(&mut self, slot: u16, n: usize) -> &mut [f32] {
        let i = self.index_of_slot(slot).unwrap_or(self.master);
        &mut self.buses[i].buf[..n * 2]
    }

    pub fn clear(&mut self, n: usize) {
        for b in &mut self.buses {
            b.buf[..n * 2].fill(0.0);
        }
    }

    /// Process all buses and write the master output (interleaved stereo) to `out`.
    pub fn process(&mut self, n: usize, out: &mut [f32], meters: bool) {
        for k in 0..self.order.len() {
            let b = self.order[k];
            if let Some(src) = self.buses[b].ducking_source {
                if src != b && src < self.buses.len() && self.buses[b].ducking.is_enabled() {
                    let (target, trigger) = if b < src {
                        let (left, right) = self.buses.split_at_mut(src);
                        (&mut left[b], &right[0])
                    } else {
                        let (left, right) = self.buses.split_at_mut(b);
                        (&mut right[0], &left[src])
                    };
                    target
                        .ducking
                        .process(&mut target.buf[..n * 2], &trigger.buf[..n * 2]);
                }
            }
            self.buses[b].process(n, meters);
            let parent = self.buses[b].parent.unwrap_or(self.master);
            let src = std::mem::take(&mut self.buses[b].buf);
            for (d, s) in self.buses[parent].buf[..n * 2]
                .iter_mut()
                .zip(&src[..n * 2])
            {
                *d += *s;
            }
            self.buses[b].buf = src;
        }
        let m = self.master;
        if let Some(src) = self.buses[m].ducking_source {
            if src != m && src < self.buses.len() && self.buses[m].ducking.is_enabled() {
                let (target, trigger) = if m < src {
                    let (left, right) = self.buses.split_at_mut(src);
                    (&mut left[m], &right[0])
                } else {
                    let (left, right) = self.buses.split_at_mut(m);
                    (&mut right[0], &left[src])
                };
                target
                    .ducking
                    .process(&mut target.buf[..n * 2], &trigger.buf[..n * 2]);
            }
        }
        self.buses[m].process(n, meters);
        out[..n * 2].copy_from_slice(&self.buses[m].buf[..n * 2]);
        self.delay.process(&mut out[..n * 2]);
    }

    /// Adopt runtime state of `old` (same slots keep gains, limiter and delay state).
    pub fn adopt(&mut self, old: &mut Graph, ramp: u32) {
        for b in &mut self.buses {
            if let Some(oi) = old.index_of_slot(b.slot) {
                b.adopt(&mut old.buses[oi], ramp);
            }
        }
        if self.delay.frames() == old.delay.frames() {
            std::mem::swap(&mut self.delay, &mut old.delay);
        }
    }
}

#[cfg(test)]
mod order_tests {
    use super::*;

    fn bus(slot: u16, parent: Option<usize>, ducked_by: Option<usize>) -> BusRt {
        BusRt::new(
            slot,
            parent,
            ducked_by,
            1.0,
            0.0,
            false,
            false,
            &[],
            ducked_by.map(|_| (-30.0, -12.0, 10.0, 200.0)),
            None,
            48_000,
            Arc::new(MeterTap::default()),
        )
    }

    #[test]
    fn processing_order_puts_ducking_sources_before_ducked_buses() {
        // Master, Music (ducked by Voice), SFX, Voice — all children of Master.
        let buses = vec![
            bus(0, None, None),
            bus(1, Some(0), Some(3)),
            bus(2, Some(0), None),
            bus(3, Some(0), None),
        ];
        let g = Graph::new(buses, 0, 0);
        assert_eq!(g.order, vec![2, 3, 1]);
    }
}

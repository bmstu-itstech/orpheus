//! Output-stage sample-rate adapter for devices that cannot run at the engine rate (e.g.
//! Bluetooth headsets fixed at 44.1 kHz). 4-point cubic Hermite interpolation; buffers are
//! allocated once, `fill` is allocation free (RT-01).

use crate::rt::RtCallback;

/// Engine frames rendered per refill.
const BLOCK: usize = 64;
/// History frames kept for the interpolator (x[-1]).
const HIST: usize = 1;
/// Look-ahead frames needed (x[1], x[2]).
const AHEAD: usize = 2;

#[derive(Debug)]
pub struct RateAdapter {
    /// Engine frames advanced per output frame (engine_rate / device_rate).
    step: f64,
    frac: f64,
    buf: Vec<f32>,
    /// Frames currently valid in `buf`.
    len: usize,
    /// Index of x[0] in `buf`.
    pos: usize,
}

#[inline]
fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
    let c0 = x0;
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * t + c2) * t + c1) * t + c0
}

impl RateAdapter {
    pub fn new(engine_rate: u32, device_rate: u32) -> Self {
        Self {
            step: f64::from(engine_rate) / f64::from(device_rate.max(1)),
            frac: 0.0,
            buf: vec![0.0; (HIST + AHEAD + BLOCK + 2) * 2],
            len: HIST,
            pos: HIST,
        }
    }

    /// Make sure x[-1]..x[2] are available, rendering more engine frames if needed.
    #[inline]
    fn ensure(&mut self, cb: &RtCallback) {
        while self.pos + AHEAD >= self.len {
            // keep frames from x[-1] on, move them to the front
            let keep_from = self.pos - HIST;
            let keep = self.len - keep_from;
            self.buf.copy_within(keep_from * 2..self.len * 2, 0);
            self.pos = HIST;
            self.len = keep;
            cb.process(&mut self.buf[self.len * 2..(self.len + BLOCK) * 2]);
            self.len += BLOCK;
        }
    }

    /// Fill interleaved stereo `out` at the device rate.
    pub fn fill(&mut self, cb: &RtCallback, out: &mut [f32]) {
        for frame in out.chunks_exact_mut(2) {
            self.ensure(cb);
            let i = self.pos;
            let t = self.frac as f32;
            for (c, o) in frame.iter_mut().enumerate() {
                let s = |k: usize| self.buf[k * 2 + c];
                *o = hermite(s(i - 1), s(i), s(i + 1), s(i + 2), t);
            }
            self.frac += self.step;
            let whole = self.frac.floor();
            self.frac -= whole;
            self.pos += whole as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests_support;
    use sd_core::engines::AudioEngine;
    use sd_model::command::TestSignal;
    use sd_model::entities::{Buses, Outputs};

    #[test]
    fn aud_04_output_rate_adapter_preserves_pitch_and_clock() {
        let (cb, mut engine) = tests_support::callback();
        let buses = Buses::default_set();
        engine.configure(&buses, &Outputs::default()).unwrap();
        let music = buses.by_name_or_id("Music").unwrap().id.clone();
        engine.test_signal(&music, Some(TestSignal::Sine)); // 1 kHz
        let mut ad = RateAdapter::new(48_000, 44_100);
        let mut out = vec![0.0f32; 44_100 * 2];
        for chunk in out.chunks_mut(512 * 2) {
            ad.fill(&cb, chunk);
        }
        // skip the first 0.1 s (graph swap + limiter latency), count zero crossings
        let l: Vec<f32> = out.chunks_exact(2).map(|f| f[0]).skip(4410).collect();
        let zc = l
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        let expected = 2.0 * 1000.0 * l.len() as f64 / 44_100.0;
        assert!(
            (zc as f64 - expected).abs() < 4.0,
            "zc {zc} expected {expected}"
        );
        // one second of device time consumed ≈ one second of engine clock
        let frames = cb
            .shared()
            .frames
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            (frames as i64 - 48_000).abs() < 200,
            "engine frames {frames}"
        );
    }
}

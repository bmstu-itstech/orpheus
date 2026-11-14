//! 10-band graphic equalizer (AUD-44).
//!
//! 10 octave bands: 31.25 Hz, 62.5 Hz, 125 Hz, 250 Hz, 500 Hz, 1 kHz, 2 kHz, 4 kHz, 8 kHz, 16 kHz.
//! Gain range: ±12 dB. Empty / all zeros = flat (zero overhead).
//! All processing is RT-safe (no allocation, no blocking).

use std::f32::consts::PI;

pub const EQ_BANDS: [f32; 10] = [
    31.25, 62.5, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

pub const MAX_EQ_GAIN_DB: f32 = 12.0;
pub const MIN_EQ_GAIN_DB: f32 = -12.0;

/// Direct Form II Transposed biquad filter for stereo audio.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    // State registers for Left and Right channels
    s1_l: f32,
    s2_l: f32,
    s1_r: f32,
    s2_r: f32,
}

impl Biquad {
    fn set_peaking(&mut self, f0: f32, gain_db: f32, q: f32, rate: f32) {
        if f0 >= rate * 0.49 {
            // Frequency above Nyquist -> bypass
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }

        let a = 10.0f32.powf(gain_db / 40.0);
        let omega = 2.0 * PI * (f0 / rate);
        let sin_w = omega.sin();
        let cos_w = omega.cos();
        let alpha = sin_w / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;

        let inv_a0 = 1.0 / a0;
        self.b0 = b0 * inv_a0;
        self.b1 = b1 * inv_a0;
        self.b2 = b2 * inv_a0;
        self.a1 = a1 * inv_a0;
        self.a2 = a2 * inv_a0;
    }

    #[inline(always)]
    fn process_stereo(&mut self, l: &mut f32, r: &mut f32) {
        let in_l = *l;
        let out_l = self.b0 * in_l + self.s1_l;
        self.s1_l = self.b1 * in_l - self.a1 * out_l + self.s2_l;
        self.s2_l = self.b2 * in_l - self.a2 * out_l;
        *l = out_l;

        let in_r = *r;
        let out_r = self.b0 * in_r + self.s1_r;
        self.s1_r = self.b1 * in_r - self.a1 * out_r + self.s2_r;
        self.s2_r = self.b2 * in_r - self.a2 * out_r;
        *r = out_r;
    }

    fn reset(&mut self) {
        self.s1_l = 0.0;
        self.s2_l = 0.0;
        self.s1_r = 0.0;
        self.s2_r = 0.0;
    }
}

/// 10-band graphic equalizer for one stereo bus.
#[derive(Debug, Clone)]
pub struct GraphicEq10 {
    rate: u32,
    gains: [f32; 10],
    filters: [Biquad; 10],
    is_flat: bool,
}

impl GraphicEq10 {
    pub fn new(rate: u32) -> Self {
        let mut eq = Self {
            rate: rate.max(8000),
            gains: [0.0; 10],
            filters: [Biquad::default(); 10],
            is_flat: true,
        };
        eq.recalculate();
        eq
    }

    /// Updates the gains of all 10 bands (dB, clamped to ±12 dB).
    pub fn set_gains(&mut self, gains: &[f32]) {
        self.is_flat = true;
        for i in 0..10 {
            let g = gains
                .get(i)
                .copied()
                .unwrap_or(0.0)
                .clamp(MIN_EQ_GAIN_DB, MAX_EQ_GAIN_DB);
            self.gains[i] = g;
            if g.abs() > 0.05 {
                self.is_flat = false;
            }
        }
        self.recalculate();
    }

    pub fn gains(&self) -> &[f32; 10] {
        &self.gains
    }

    pub fn is_flat(&self) -> bool {
        self.is_flat
    }

    pub fn reset(&mut self) {
        for f in &mut self.filters {
            f.reset();
        }
    }

    /// Adopt filter state from a previous instance (smooth transition without pops).
    pub fn adopt(&mut self, old: &Self) {
        if self.rate == old.rate {
            self.filters = old.filters;
            self.recalculate();
        }
    }

    fn recalculate(&mut self) {
        let rate_f = self.rate as f32;
        let q = 1.414; // ~1 octave bandwidth
        for (i, &f0) in EQ_BANDS.iter().enumerate() {
            self.filters[i].set_peaking(f0, self.gains[i], q, rate_f);
        }
    }

    /// Process interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        if self.is_flat {
            return;
        }

        for frame in buf.chunks_exact_mut(2) {
            let (first, second) = frame.split_at_mut(1);
            let (l, r) = (&mut first[0], &mut second[0]);
            for f in &mut self.filters {
                f.process_stereo(l, r);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_flat_is_passthrough() {
        let mut eq = GraphicEq10::new(48000);
        assert!(eq.is_flat());

        let mut buf = [1.0, -1.0, 0.5, -0.5];
        let original = buf;
        eq.process(&mut buf);
        assert_eq!(buf, original);
    }

    #[test]
    fn eq_boost_attenuate() {
        let mut eq = GraphicEq10::new(48000);
        // Boost 1 kHz by +12 dB
        let mut gains = [0.0; 10];
        gains[5] = 12.0; // 1000 Hz
        eq.set_gains(&gains);
        assert!(!eq.is_flat());

        // Generate 1 kHz sine wave
        let mut buf = vec![0.0f32; 960];
        for (i, f) in buf.chunks_exact_mut(2).enumerate() {
            let s = (2.0 * PI * 1000.0 * (i as f32) / 48000.0).sin();
            f[0] = s;
            f[1] = s;
        }

        let max_in = buf.iter().copied().fold(0.0f32, f32::max);
        eq.process(&mut buf);
        let max_out = buf[200..].iter().copied().fold(0.0f32, f32::max);

        // +12 dB is approx ~3.98x amplification
        assert!(
            max_out > max_in * 2.5,
            "max_out {max_out} should be boosted compared to {max_in}"
        );
    }
}

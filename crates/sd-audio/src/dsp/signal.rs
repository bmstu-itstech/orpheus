//! Test-signal generators (AUD-65): sine and pink noise. Allocation free.

use std::f32::consts::TAU;

/// Test signal level: −18 dBFS (EBU alignment level).
pub const TEST_LEVEL: f32 = 0.125_9;

#[derive(Debug, Clone, Copy)]
pub struct Sine {
    phase: f32,
    inc: f32,
}

impl Sine {
    pub fn new(freq: f32, rate: u32) -> Self {
        Self {
            phase: 0.0,
            inc: freq / rate.max(1) as f32,
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let s = (self.phase * TAU).sin();
        self.phase += self.inc;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        s
    }
}

/// Pink noise: xorshift32 white noise through Paul Kellet's economy filter (±0.5 dB from
/// 9.2 Hz to Nyquist at 44.1 kHz).
#[derive(Debug, Clone, Copy)]
pub struct PinkNoise {
    state: u32,
    b: [f32; 3],
}

impl PinkNoise {
    pub fn new(seed: u32) -> Self {
        Self {
            state: seed.max(1),
            b: [0.0; 3],
        }
    }

    #[inline]
    fn white(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        let w = self.white();
        self.b[0] = 0.997_65 * self.b[0] + w * 0.099_046;
        self.b[1] = 0.963 * self.b[1] + w * 0.296_516_4;
        self.b[2] = 0.57 * self.b[2] + w * 1.052_691_3;
        // normalise to roughly unit RMS
        (self.b[0] + self.b[1] + self.b[2] + w * 0.184_8) * 0.29
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_65_sine_has_expected_period() {
        let mut s = Sine::new(1000.0, 48_000);
        let v: Vec<f32> = (0..96).map(|_| s.next_sample()).collect();
        assert!(v[0].abs() < 1e-6);
        assert!((v[12] - 1.0).abs() < 1e-3);
        assert!(v[48].abs() < 1e-3);
    }

    #[test]
    fn aud_65_pink_noise_is_bounded_and_nonzero() {
        let mut p = PinkNoise::new(7);
        let mut sumsq = 0.0f64;
        for _ in 0..48_000 {
            let x = p.next_sample();
            assert!(x.abs() < 4.0);
            sumsq += f64::from(x * x);
        }
        let rms = (sumsq / 48_000.0).sqrt();
        assert!(rms > 0.2 && rms < 2.0, "rms {rms}");
    }
}

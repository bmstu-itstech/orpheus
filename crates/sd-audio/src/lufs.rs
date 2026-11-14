//! EBU R128 / ITU-R BS.1770 integrated loudness & true peak measurement (AUD-42).
//!
//! Provides K-weighting pre-filtering, 400 ms sliding gating blocks, relative and absolute
//! threshold gating, and integrated LUFS measurement.

use std::f32::consts::PI;

/// Target loudness standard for broadcast / live show audio (EBU R128 is -23 LUFS; streaming is -14 to -16 LUFS).
pub const DEFAULT_TARGET_LUFS: f32 = -23.0;

/// K-weighting filter state and coefficients for one channel.
#[derive(Debug, Clone, Copy, Default)]
struct KFilter {
    // Stage 1: High shelf (+4 dB around 1.6 kHz)
    b0_1: f32,
    b1_1: f32,
    b2_1: f32,
    a1_1: f32,
    a2_1: f32,
    s1_1: f32,
    s2_1: f32,

    // Stage 2: High pass (around 38 Hz)
    b0_2: f32,
    b1_2: f32,
    b2_2: f32,
    a1_2: f32,
    a2_2: f32,
    s1_2: f32,
    s2_2: f32,
}

impl KFilter {
    fn new(rate: f32) -> Self {
        let mut k = Self::default();

        // Stage 1: High shelf filter coefficients from ITU-R BS.1770
        let db = 3.999_843_8;
        let f0 = 1_681.974_5;
        let q = 0.707_175_25;

        let a = 10.0f32.powf(db / 40.0);
        let w0 = 2.0 * PI * f0 / rate;
        let alpha = w0.sin() / (2.0 * q);
        let cos_w = w0.cos();
        let sqrt_a = a.sqrt();

        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + 2.0 * sqrt_a * alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - 2.0 * sqrt_a * alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + 2.0 * sqrt_a * alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w - 2.0 * sqrt_a * alpha;

        let inv_a0 = 1.0 / a0;
        k.b0_1 = b0 * inv_a0;
        k.b1_1 = b1 * inv_a0;
        k.b2_1 = b2 * inv_a0;
        k.a1_1 = a1 * inv_a0;
        k.a2_1 = a2 * inv_a0;

        // Stage 2: High pass filter (2nd order Butterworth at ~38 Hz)
        let f0_hp = 38.135_47;
        let q_hp = 0.500_327_05;
        let w0_hp = 2.0 * PI * f0_hp / rate;
        let alpha_hp = w0_hp.sin() / (2.0 * q_hp);
        let cos_w_hp = w0_hp.cos();

        let b0_hp = (1.0 + cos_w_hp) / 2.0;
        let b1_hp = -(1.0 + cos_w_hp);
        let b2_hp = (1.0 + cos_w_hp) / 2.0;
        let a0_hp = 1.0 + alpha_hp;
        let a1_hp = -2.0 * cos_w_hp;
        let a2_hp = 1.0 - alpha_hp;

        let inv_a0_hp = 1.0 / a0_hp;
        k.b0_2 = b0_hp * inv_a0_hp;
        k.b1_2 = b1_hp * inv_a0_hp;
        k.b2_2 = b2_hp * inv_a0_hp;
        k.a1_2 = a1_hp * inv_a0_hp;
        k.a2_2 = a2_hp * inv_a0_hp;

        k
    }

    #[inline(always)]
    fn process_sample(&mut self, x: f32) -> f32 {
        // Stage 1
        let y1 = self.b0_1 * x + self.s1_1;
        self.s1_1 = self.b1_1 * x - self.a1_1 * y1 + self.s2_1;
        self.s2_1 = self.b2_1 * x - self.a2_1 * y1;

        // Stage 2
        let y2 = self.b0_2 * y1 + self.s1_2;
        self.s1_2 = self.b1_2 * y1 - self.a1_2 * y2 + self.s2_2;
        self.s2_2 = self.b2_2 * y1 - self.a2_2 * y2;

        y2
    }
}

/// Measurement result for an audio track or file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessResult {
    /// Integrated loudness in LUFS (LKFS).
    pub integrated_lufs: f32,
    /// Peak amplitude in dBFS.
    pub true_peak_dbfs: f32,
}

impl LoudnessResult {
    /// Computes the gain change (in dB) required to bring this audio to `target_lufs`.
    pub fn normalization_gain_db(&self, target_lufs: f32) -> f32 {
        target_lufs - self.integrated_lufs
    }
}

/// Measures integrated loudness (LUFS) and peak of stereo interleaved samples.
pub fn measure_lufs(interleaved: &[f32], rate: u32) -> LoudnessResult {
    if interleaved.is_empty() {
        return LoudnessResult {
            integrated_lufs: -70.0,
            true_peak_dbfs: -100.0,
        };
    }

    let rate_f = rate.max(8000) as f32;
    let mut k_l = KFilter::new(rate_f);
    let mut k_r = KFilter::new(rate_f);

    let frame_count = interleaved.len() / 2;
    let mut filtered_l = Vec::with_capacity(frame_count);
    let mut filtered_r = Vec::with_capacity(frame_count);
    let mut max_peak: f32 = 0.0;

    for frame in interleaved.chunks_exact(2) {
        let (l, r) = (frame[0], frame[1]);
        max_peak = max_peak.max(l.abs()).max(r.abs());
        filtered_l.push(k_l.process_sample(l));
        filtered_r.push(k_r.process_sample(r));
    }

    let block_len = (0.4 * rate_f).round() as usize; // 400 ms gating block
    let hop_len = (0.1 * rate_f).round() as usize; // 100 ms hop (75 % overlap)

    if frame_count < block_len {
        // Less than 400 ms: calculate simple un-gated power
        let mut sum_sq = 0.0f32;
        for i in 0..frame_count {
            sum_sq += filtered_l[i] * filtered_l[i] + filtered_r[i] * filtered_r[i];
        }
        let mean = (sum_sq / (frame_count as f32 * 2.0)).max(1e-12);
        let lufs = -0.691 + 10.0 * mean.log10();
        let peak_db = if max_peak > 0.0 {
            20.0 * max_peak.log10()
        } else {
            -100.0
        };
        return LoudnessResult {
            integrated_lufs: lufs.max(-70.0),
            true_peak_dbfs: peak_db,
        };
    }

    // Compute powers of 400 ms blocks
    let mut block_powers = Vec::new();
    let mut i = 0;
    while i + block_len <= frame_count {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;
        for j in 0..block_len {
            let idx = i + j;
            sum_l += filtered_l[idx] * filtered_l[idx];
            sum_r += filtered_r[idx] * filtered_r[idx];
        }
        let z = (sum_l + sum_r) / (block_len as f32);
        block_powers.push(z);
        i += hop_len;
    }

    // Absolute threshold: -70 LKFS -> power ~ 10^((-70 + 0.691) / 10)
    let abs_threshold = 10.0f32.powf((-70.0 + 0.691) / 10.0);
    let pass_abs: Vec<f32> = block_powers
        .into_iter()
        .filter(|&p| p > abs_threshold)
        .collect();

    if pass_abs.is_empty() {
        let peak_db = if max_peak > 0.0 {
            20.0 * max_peak.log10()
        } else {
            -100.0
        };
        return LoudnessResult {
            integrated_lufs: -70.0,
            true_peak_dbfs: peak_db,
        };
    }

    // Average of blocks above absolute threshold
    let avg_abs: f32 = pass_abs.iter().sum::<f32>() / (pass_abs.len() as f32);
    let rel_threshold_lufs = (-0.691 + 10.0 * avg_abs.log10()) - 10.0;
    let rel_threshold = 10.0f32.powf((rel_threshold_lufs + 0.691) / 10.0);

    // Relative gating: keep blocks above relative threshold
    let pass_rel: Vec<f32> = pass_abs
        .into_iter()
        .filter(|&p| p > rel_threshold)
        .collect();

    let final_lufs = if pass_rel.is_empty() {
        -70.0
    } else {
        let avg_final = pass_rel.iter().sum::<f32>() / (pass_rel.len() as f32);
        (-0.691 + 10.0 * avg_final.log10()).max(-70.0)
    };

    let peak_db = if max_peak > 0.0 {
        20.0 * max_peak.log10()
    } else {
        -100.0
    };

    LoudnessResult {
        integrated_lufs: final_lufs,
        true_peak_dbfs: peak_db,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lufs_silence() {
        let silence = vec![0.0f32; 48000 * 2]; // 1 sec silence
        let res = measure_lufs(&silence, 48000);
        assert_eq!(res.integrated_lufs, -70.0);
        assert!(res.true_peak_dbfs <= -90.0);
    }

    #[test]
    fn lufs_sine_wave() {
        // 1 kHz stereo sine at 0.5 amplitude (-6 dBFS peak)
        let rate = 48000;
        let mut buf = vec![0.0f32; rate * 2 * 2]; // 2 seconds
        for (i, f) in buf.chunks_exact_mut(2).enumerate() {
            let s = 0.5 * (2.0 * PI * 1000.0 * (i as f32) / rate as f32).sin();
            f[0] = s;
            f[1] = s;
        }
        let res = measure_lufs(&buf, rate as u32);
        // Stereo sine wave at 0.5 amplitude measures around -6 to -7 LUFS (power 0.25 across stereo -> -6.7 LUFS + K-filter)
        assert!(
            res.integrated_lufs > -7.5 && res.integrated_lufs < -5.5,
            "Expected around -6 to -7 LUFS, got {}",
            res.integrated_lufs
        );
        assert!((res.true_peak_dbfs - (-6.02)).abs() < 0.5);

        // Target -23 LUFS requires approx -16.7 dB gain
        let gain = res.normalization_gain_db(-23.0);
        assert!(gain < -15.0 && gain > -18.0);
    }
}

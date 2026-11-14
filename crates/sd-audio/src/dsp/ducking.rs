//! Bus ducking processor (AUD-36).
//!
//! Automatically reduces the volume of a target bus (e.g. Music) when a trigger bus (e.g. Speech)
//! exceeds a configurable threshold.
//! Parameters: threshold (dB), reduction depth (dB), attack (ms), release (ms).
//! All processing is RT-safe (no allocation, no blocking).

use crate::dsp::curve::db_to_lin;

#[derive(Debug, Clone)]
pub struct DuckingProcessor {
    rate: u32,
    threshold_linear: f32,
    reduction_linear: f32,
    attack_coeff: f32,
    release_coeff: f32,
    current_gain: f32,
    enabled: bool,
}

impl DuckingProcessor {
    pub fn new(rate: u32) -> Self {
        let mut d = Self {
            rate: rate.max(8000),
            threshold_linear: db_to_lin(-24.0),
            reduction_linear: db_to_lin(-12.0),
            attack_coeff: 0.0,
            release_coeff: 0.0,
            current_gain: 1.0,
            enabled: false,
        };
        d.set_times(50.0, 500.0);
        d
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.current_gain = 1.0;
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_params(
        &mut self,
        threshold_db: f32,
        reduction_db: f32,
        attack_ms: f32,
        release_ms: f32,
    ) {
        self.threshold_linear = db_to_lin(threshold_db.min(0.0));
        self.reduction_linear = db_to_lin(reduction_db.min(0.0));
        self.set_times(attack_ms, release_ms);
    }

    fn set_times(&mut self, attack_ms: f32, release_ms: f32) {
        let rate_f = self.rate as f32;
        let att_sec = (attack_ms.max(1.0) / 1000.0).max(0.001);
        let rel_sec = (release_ms.max(1.0) / 1000.0).max(0.001);

        self.attack_coeff = (-1.0 / (rate_f * att_sec)).exp();
        self.release_coeff = (-1.0 / (rate_f * rel_sec)).exp();
    }

    /// Process target bus buffer in-place using trigger bus signal.
    pub fn process(&mut self, target_buf: &mut [f32], trigger_buf: &[f32]) {
        if !self.enabled {
            return;
        }

        let n = target_buf.len().min(trigger_buf.len()) / 2;
        let t_target = &mut target_buf[..n * 2];
        let t_trigger = &trigger_buf[..n * 2];

        for (out_frame, trig_frame) in t_target.chunks_exact_mut(2).zip(t_trigger.chunks_exact(2)) {
            let trig_mag = trig_frame[0].abs().max(trig_frame[1].abs());
            let target_gain = if trig_mag > self.threshold_linear {
                self.reduction_linear
            } else {
                1.0
            };

            let coeff = if target_gain < self.current_gain {
                self.attack_coeff
            } else {
                self.release_coeff
            };

            self.current_gain = target_gain + coeff * (self.current_gain - target_gain);

            out_frame[0] *= self.current_gain;
            out_frame[1] *= self.current_gain;
        }
    }

    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }

    /// Adopt gain state from a previous instance.
    pub fn adopt(&mut self, old: &Self) {
        self.current_gain = old.current_gain;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ducking_attenuates_when_speech_is_active() {
        let mut d = DuckingProcessor::new(48000);
        d.set_enabled(true);
        d.set_params(-20.0, -12.0, 10.0, 100.0);

        let mut music = vec![1.0f32; 960]; // 10 ms block
        let silence = vec![0.0f32; 960];
        d.process(&mut music, &silence);

        // Without speech, music is untouched
        assert!((music[959] - 1.0).abs() < 0.05);

        // Now speech is loud (1.0 = 0 dBFS > -20 dBFS threshold)
        let loud_speech = vec![0.8f32; 4800]; // 50 ms loud speech
        let mut music_to_duck = vec![1.0f32; 4800];
        d.process(&mut music_to_duck, &loud_speech);

        // Music should be ducked significantly toward -12 dB (approx 0.25)
        let end_sample = music_to_duck[music_to_duck.len() - 1];
        assert!(end_sample < 0.4, "Music should be ducked, got {end_sample}");
    }
}

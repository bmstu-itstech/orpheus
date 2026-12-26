//! Engine configuration (AUD-60, AUD-66, NFR-02, RT-03).

use sd_model::TimeUs;

use crate::backend::{DEFAULT_BUFFER_FRAMES, clamp_buffer};
use crate::error::AudioError;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioConfig {
    /// Internal engine rate (§11.1, default 48 kHz).
    pub sample_rate: u32,
    /// Device buffer, 64–2048 frames (NFR-02, default 512).
    pub buffer_frames: u32,
    /// Output device id/name; `None` = system default. Overridden by the Master route in
    /// `configure()` when one is set.
    pub device: Option<String>,
    /// AUD-62: fall back to the default device when the chosen one disappears.
    pub fallback_to_default: bool,
    /// AUD-66 voice limit (default 64).
    pub max_voices: usize,
    /// Extra RT voice slots for voices fading out after being stolen.
    pub steal_headroom: usize,
    /// Fade used when stealing the oldest voice.
    pub steal_fade: TimeUs,
    /// AUD-55: meters on/off and publish rate (≈30 Hz).
    pub meters_enabled: bool,
    pub meter_rate_hz: f32,
    /// RT-03: seconds kept in RAM for preloaded (armed) voices.
    pub preload_seconds: f32,
    /// RT-03: ring buffer depth per voice (≥ 2 s ahead).
    pub ring_seconds: f32,
    /// Buffered audio required before a streamed (non-preloaded) voice may start.
    pub prime_seconds: f32,
    pub io_threads: usize,
    /// RT-02 minimum smoothing ramp for parameter changes (5–20 ms).
    pub param_ramp: TimeUs,
    /// AUD-23 micro fade for seek / hard stop (5–10 ms).
    pub micro_fade: TimeUs,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            buffer_frames: DEFAULT_BUFFER_FRAMES,
            device: None,
            fallback_to_default: true,
            max_voices: 64,
            steal_headroom: 16,
            steal_fade: TimeUs::from_millis(100),
            meters_enabled: true,
            meter_rate_hz: 30.0,
            preload_seconds: 10.0,
            ring_seconds: 2.5,
            prime_seconds: 0.04,
            io_threads: 2,
            param_ramp: TimeUs::from_millis(10),
            micro_fade: TimeUs::from_millis(5),
        }
    }
}

impl AudioConfig {
    /// Validate and normalise (clamps the buffer size into 64–2048).
    pub fn validated(mut self) -> Result<Self, AudioError> {
        if !(8_000..=384_000).contains(&self.sample_rate) {
            return Err(AudioError::Config(format!(
                "sample rate {} out of range",
                self.sample_rate
            )));
        }
        if self.max_voices == 0 {
            return Err(AudioError::Config("max_voices must be ≥ 1".into()));
        }
        self.buffer_frames = clamp_buffer(self.buffer_frames);
        self.ring_seconds = self.ring_seconds.max(2.0);
        self.preload_seconds = self.preload_seconds.clamp(0.0, 60.0);
        self.prime_seconds = self.prime_seconds.clamp(0.02, self.ring_seconds * 0.5);
        self.io_threads = self.io_threads.clamp(1, 16);
        Ok(self)
    }

    pub(crate) fn frames(&self, t: TimeUs) -> u32 {
        t.to_samples(self.sample_rate).min(u64::from(u32::MAX)) as u32
    }

    pub(crate) fn secs_to_frames(&self, s: f32) -> u64 {
        (f64::from(s.max(0.0)) * f64::from(self.sample_rate)).round() as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nfr_02_buffer_is_clamped_to_64_2048() {
        let c = AudioConfig {
            buffer_frames: 16,
            ..Default::default()
        }
        .validated()
        .unwrap();
        assert_eq!(c.buffer_frames, 64);
        let c = AudioConfig {
            buffer_frames: 9000,
            ..Default::default()
        }
        .validated()
        .unwrap();
        assert_eq!(c.buffer_frames, 2048);
        assert_eq!(AudioConfig::default().buffer_frames, 512);
        assert!(
            AudioConfig {
                sample_rate: 10,
                ..Default::default()
            }
            .validated()
            .is_err()
        );
    }
}

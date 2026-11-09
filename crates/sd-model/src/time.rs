//! Time types (CLK-01). Project files store integer microseconds; float accumulation of time
//! is forbidden. Conversions to nanoseconds (scheduler) and samples (audio) are explicit.

use std::ops::{Add, Neg, Sub};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Signed duration or timestamp in microseconds.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(transparent)]
pub struct TimeUs(pub i64);

impl TimeUs {
    pub const ZERO: Self = Self(0);
    pub const MAX: Self = Self(i64::MAX);

    pub const fn from_millis(ms: i64) -> Self {
        Self(ms.saturating_mul(1_000))
    }
    pub const fn from_secs(s: i64) -> Self {
        Self(s.saturating_mul(1_000_000))
    }
    pub const fn as_micros(self) -> i64 {
        self.0
    }
    pub const fn as_nanos(self) -> i64 {
        self.0.saturating_mul(1_000)
    }
    pub const fn from_nanos_floor(ns: i64) -> Self {
        Self(ns.div_euclid(1_000))
    }
    /// Seconds as `f64` — for display and DSP parameters only, never for accumulation.
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
    /// Converts to a sample index at `rate` Hz, rounding to nearest. Negative → 0.
    pub fn to_samples(self, rate: u32) -> u64 {
        if self.0 <= 0 {
            return 0;
        }
        let num = (self.0 as i128) * (rate as i128) + 500_000;
        (num / 1_000_000).min(u64::MAX as i128) as u64
    }
    /// Converts a sample count at `rate` Hz back to microseconds (floor).
    pub fn from_samples(samples: u64, rate: u32) -> Self {
        if rate == 0 {
            return Self::ZERO;
        }
        let us = (samples as i128) * 1_000_000 / rate as i128;
        Self(us.min(i64::MAX as i128) as i64)
    }
    pub fn saturating_add(self, o: Self) -> Self {
        Self(self.0.saturating_add(o.0))
    }
    pub fn saturating_sub(self, o: Self) -> Self {
        Self(self.0.saturating_sub(o.0))
    }
    pub fn clamp_non_negative(self) -> Self {
        Self(self.0.max(0))
    }
    /// `mm:ss.mmm` (or `h:mm:ss.mmm` when ≥ 1 h).
    pub fn display(self) -> String {
        let neg = self.0 < 0;
        let total_ms = self.0.unsigned_abs() / 1_000;
        let ms = total_ms % 1_000;
        let s = (total_ms / 1_000) % 60;
        let m = (total_ms / 60_000) % 60;
        let h = total_ms / 3_600_000;
        let sign = if neg { "-" } else { "" };
        if h > 0 {
            format!("{sign}{h}:{m:02}:{s:02}.{ms:03}")
        } else {
            format!("{sign}{m:02}:{s:02}.{ms:03}")
        }
    }
}

impl Add for TimeUs {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        self.saturating_add(o)
    }
}
impl Sub for TimeUs {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        self.saturating_sub(o)
    }
}
impl Neg for TimeUs {
    type Output = Self;
    fn neg(self) -> Self {
        Self(self.0.saturating_neg())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn clk_01_sample_conversion_is_exact_for_whole_seconds() {
        assert_eq!(TimeUs::from_secs(2).to_samples(48_000), 96_000);
        assert_eq!(TimeUs::from_samples(96_000, 48_000), TimeUs::from_secs(2));
        assert_eq!(TimeUs(-5).to_samples(48_000), 0);
    }

    #[test]
    fn display_formats() {
        assert_eq!(TimeUs::from_millis(192_000).display(), "03:12.000");
        assert_eq!(TimeUs::from_secs(3_725).display(), "1:02:05.000");
        assert_eq!(TimeUs::from_millis(-1_500).display(), "-00:01.500");
    }

    proptest! {
        #[test]
        fn clk_01_samples_round_trip_within_one_sample(us in 0i64..10_000_000_000, rate in prop::sample::select(vec![22_050u32, 44_100, 48_000, 96_000, 192_000])) {
            let t = TimeUs(us);
            let back = TimeUs::from_samples(t.to_samples(rate), rate);
            let one_sample_us = 1_000_000 / rate as i64 + 1;
            prop_assert!((back.0 - t.0).abs() <= one_sample_us);
        }
    }
}

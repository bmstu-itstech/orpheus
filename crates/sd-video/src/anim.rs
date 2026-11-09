//! Time-based animated values (opacity ramps, dissolves, blackout fades). Pure: the value is a
//! function of the clock time passed in, so tests can use virtual time.

use sd_core::engines::Ramp;
use sd_model::TimeUs;
use sd_model::entities::Curve;

/// Progress shape `t ∈ [0,1] → [0,1]`, monotonic, `f(0)=0`, `f(1)=1`. For video every curve is
/// used as an *easing* of a linear crossfade (weights always sum to 1), so `EqualPower` here is
/// the sine ease, not the audio constant-power law.
pub fn ease(curve: Curve, t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    if t >= 1.0 {
        return 1.0;
    }
    match curve {
        Curve::Linear => t,
        Curve::EqualPower => (t * std::f32::consts::FRAC_PI_2).sin(),
        Curve::SCurve => 0.5 - 0.5 * (t * std::f32::consts::PI).cos(),
        Curve::Log => (1000f32.powf(t) - 1.0) / 999.0,
    }
}

/// Linear progress of a ramp started at `t0` at time `now`.
pub fn progress(t0: TimeUs, duration: TimeUs, now: TimeUs) -> f32 {
    if duration.0 <= 0 {
        return 1.0;
    }
    let el = (now - t0).0.clamp(0, duration.0);
    el as f32 / duration.0 as f32
}

/// A scalar that ramps from `from` to `to` over `[t0, t0 + duration]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Animated {
    from: f32,
    to: f32,
    t0: TimeUs,
    duration: TimeUs,
    curve: Curve,
}

impl Animated {
    pub fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            t0: TimeUs::ZERO,
            duration: TimeUs::ZERO,
            curve: Curve::Linear,
        }
    }

    pub fn value(&self, now: TimeUs) -> f32 {
        let p = ease(self.curve, progress(self.t0, self.duration, now));
        self.from + (self.to - self.from) * p
    }

    /// Target value (where the ramp ends).
    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn is_animating(&self, now: TimeUs) -> bool {
        self.from != self.to && now < self.t0 + self.duration
    }

    /// Start a new ramp from the current value.
    pub fn ramp_to(&mut self, now: TimeUs, to: f32, ramp: Ramp) {
        self.from = self.value(now);
        self.to = to;
        self.t0 = now;
        self.duration = ramp.duration.clamp_non_negative();
        self.curve = ramp.curve;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Curve; 4] = [Curve::Linear, Curve::EqualPower, Curve::SCurve, Curve::Log];

    #[test]
    fn ease_endpoints_and_monotonic() {
        for c in ALL {
            assert_eq!(ease(c, 0.0), 0.0);
            assert_eq!(ease(c, 1.0), 1.0);
            let mut prev = 0.0;
            for i in 0..=100 {
                let v = ease(c, i as f32 / 100.0);
                assert!(v >= prev, "{c:?} not monotonic");
                prev = v;
            }
        }
    }

    #[test]
    fn animated_ramps_and_retargets() {
        let mut a = Animated::new(1.0);
        a.ramp_to(TimeUs(0), 0.0, Ramp::linear(TimeUs(1000)));
        assert!((a.value(TimeUs(500)) - 0.5).abs() < 1e-6);
        assert!(a.is_animating(TimeUs(500)));
        a.ramp_to(TimeUs(500), 1.0, Ramp::linear(TimeUs(500)));
        assert!((a.value(TimeUs(750)) - 0.75).abs() < 1e-6);
        assert_eq!(a.value(TimeUs(5000)), 1.0);
        a.ramp_to(TimeUs(6000), 0.25, Ramp::INSTANT);
        assert_eq!(a.value(TimeUs(6000)), 0.25);
    }
}

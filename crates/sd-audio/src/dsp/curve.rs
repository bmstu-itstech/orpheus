//! Fade curves (AUD-32) and dB helpers (AUD-40). Pure functions, allocation free, usable on
//! the RT thread.

use std::f32::consts::FRAC_PI_2;

use sd_model::entities::Curve;

/// Anything at or below this level is treated as silence (−∞ dB).
pub const MIN_DB: f32 = -120.0;
/// Bus fader maximum (AUD-40).
pub const MAX_BUS_DB: f32 = 12.0;

/// dB → linear amplitude. `-inf`, NaN and anything ≤ [`MIN_DB`] map to exactly `0.0`.
#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    if db.is_nan() || db <= MIN_DB {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

/// Linear amplitude → dB. `0.0` (or negative) maps to `-inf`.
#[inline]
pub fn lin_to_db(lin: f32) -> f32 {
    if lin <= 0.0 {
        f32::NEG_INFINITY
    } else {
        20.0 * lin.log10()
    }
}

/// Fade-in shape: maps progress `t ∈ [0, 1]` to gain `0 → 1`. Monotonic, `f(0) = 0`,
/// `f(1) = 1` exactly. Out-of-range `t` is clamped.
#[inline]
pub fn fade_in(curve: Curve, t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    if t >= 1.0 {
        return 1.0;
    }
    match curve {
        Curve::Linear => t,
        Curve::EqualPower => (t * FRAC_PI_2).sin(),
        Curve::SCurve => 0.5 - 0.5 * (t * std::f32::consts::PI).cos(),
        // Exponential in amplitude = linear in dB over a 60 dB range, pinned to 0 at t = 0.
        Curve::Log => (1000f32.powf(t) - 1.0) / 999.0,
    }
}

/// Fade-out shape: `1 → 0`; the time mirror of [`fade_in`]. For `EqualPower` this is
/// `cos(t·π/2)`, so `fade_in² + fade_out² = 1` (constant power crossfade).
#[inline]
pub fn fade_out(curve: Curve, t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    fade_in(curve, 1.0 - t)
}

/// Value of a ramp from `from` to `to` at progress `t`, shaped by `curve`. Rising ramps use the
/// fade-in shape, falling ramps the fade-out shape.
#[inline]
pub fn interpolate(curve: Curve, from: f32, to: f32, t: f32) -> f32 {
    if to >= from {
        from + (to - from) * fade_in(curve, t)
    } else {
        to + (from - to) * fade_out(curve, t)
    }
}

/// Balance-law pan for a stereo bus: centre = unity on both sides, hard left mutes the right
/// channel with an equal-power taper. Returns `(left_gain, right_gain)`.
#[inline]
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let p = if pan.is_nan() {
        0.0
    } else {
        pan.clamp(-1.0, 1.0)
    };
    if p >= 0.0 {
        ((p * FRAC_PI_2).cos(), 1.0)
    } else {
        (1.0, (-p * FRAC_PI_2).cos())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const ALL: [Curve; 4] = [Curve::Linear, Curve::EqualPower, Curve::SCurve, Curve::Log];

    #[test]
    fn aud_32_curves_hit_endpoints_exactly() {
        for c in ALL {
            assert_eq!(fade_in(c, 0.0), 0.0, "{c:?}");
            assert_eq!(fade_in(c, 1.0), 1.0, "{c:?}");
            assert_eq!(fade_out(c, 0.0), 1.0, "{c:?}");
            assert_eq!(fade_out(c, 1.0), 0.0, "{c:?}");
        }
    }

    #[test]
    fn aud_32_equal_power_keeps_power_constant() {
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let p = fade_in(Curve::EqualPower, t).powi(2) + fade_out(Curve::EqualPower, t).powi(2);
            assert!((p - 1.0).abs() < 1e-5, "t={t} p={p}");
        }
    }

    #[test]
    fn aud_32_curve_shapes() {
        // Linear is the identity, S-curve is symmetric around the midpoint, log starts slow.
        assert!((fade_in(Curve::Linear, 0.25) - 0.25).abs() < 1e-6);
        assert!((fade_in(Curve::SCurve, 0.5) - 0.5).abs() < 1e-6);
        assert!(fade_in(Curve::SCurve, 0.1) < 0.1);
        assert!(fade_in(Curve::Log, 0.5) < 0.05);
        assert!(fade_in(Curve::EqualPower, 0.5) > 0.7);
    }

    #[test]
    fn aud_40_db_conversions() {
        assert_eq!(db_to_lin(f32::NEG_INFINITY), 0.0);
        assert_eq!(db_to_lin(-200.0), 0.0);
        assert!((db_to_lin(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_lin(-6.0206) - 0.5).abs() < 1e-4);
        assert!((db_to_lin(12.0) - 3.981).abs() < 1e-3);
        assert_eq!(lin_to_db(0.0), f32::NEG_INFINITY);
        assert!((lin_to_db(0.5) + 6.0206).abs() < 1e-3);
    }

    #[test]
    fn pan_law() {
        assert_eq!(pan_gains(0.0), (1.0, 1.0));
        let (l, r) = pan_gains(1.0);
        assert!(l.abs() < 1e-6 && r == 1.0);
        let (l, r) = pan_gains(-1.0);
        assert!(r.abs() < 1e-6 && l == 1.0);
    }

    proptest! {
        #[test]
        fn aud_32_curves_are_monotonic(a in 0.0f32..1.0, b in 0.0f32..1.0, ci in 0usize..4) {
            let c = ALL[ci];
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            prop_assert!(fade_in(c, lo) <= fade_in(c, hi) + 1e-6);
            prop_assert!(fade_out(c, lo) + 1e-6 >= fade_out(c, hi));
            prop_assert!((0.0..=1.0).contains(&fade_in(c, a)));
        }

        #[test]
        fn interpolate_stays_between_endpoints(from in 0.0f32..4.0, to in 0.0f32..4.0, t in 0.0f32..1.0, ci in 0usize..4) {
            let v = interpolate(ALL[ci], from, to, t);
            prop_assert!(v >= from.min(to) - 1e-5 && v <= from.max(to) + 1e-5);
        }
    }
}

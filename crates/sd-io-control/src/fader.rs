//! Mixer fader law shared by MIDI value mappings (CTL-43) — the same curve as the on-screen
//! mixer strips (`sd-ui::fader`, AUD-52 UI), so a hardware fader and the UI fader agree on
//! what every position means. `sd-app` has a test that keeps the two copies identical.
//!
//! Power law `gain = (pos / 0.75)^4.8`: 0 dB at 75 % of the travel, +12 dB at the top; at
//! −90 dB and below (and at the very bottom) the fader is −∞.

/// Fader position of 0 dB.
pub const UNITY_POS: f64 = 0.75;
/// Maximum gain at the top of the travel.
pub const MAX_DB: f64 = 12.0;
/// Gains at or below this are −∞.
pub const FLOOR_DB: f64 = -90.0;
/// What −∞ is sent as (`bus.gain` takes a finite f32).
pub const SILENCE_DB: f64 = -144.0;

fn exponent() -> f64 {
    MAX_DB / (20.0 * (1.0 / UNITY_POS).log10())
}

/// Position `0…1` → dB (`f64::NEG_INFINITY` for silence).
pub fn pos_to_db(pos: f64) -> f64 {
    let pos = if pos.is_finite() {
        pos.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if pos <= 0.0 {
        return f64::NEG_INFINITY;
    }
    let db = 20.0 * exponent() * (pos / UNITY_POS).log10();
    if db <= FLOOR_DB {
        f64::NEG_INFINITY
    } else {
        db.min(MAX_DB)
    }
}

/// dB → position (−∞ and anything at or below the floor map to 0).
pub fn db_to_pos(db: f64) -> f64 {
    if !db.is_finite() || db <= FLOOR_DB {
        return 0.0;
    }
    let db = db.min(MAX_DB);
    (UNITY_POS * 10f64.powf(db / (20.0 * exponent()))).clamp(0.0, 1.0)
}

/// dB value to put into a `bus.gain` command.
pub fn db_for_command(db: f64) -> f32 {
    if db.is_finite() {
        db as f32
    } else {
        SILENCE_DB as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn law_points_and_round_trip() {
        assert_eq!(pos_to_db(0.0), f64::NEG_INFINITY);
        assert!(pos_to_db(UNITY_POS).abs() < 1e-9);
        assert!((pos_to_db(1.0) - MAX_DB).abs() < 1e-9);
        for i in 1..=100 {
            let p = f64::from(i) / 100.0;
            let db = pos_to_db(p);
            if db.is_finite() {
                assert!((db_to_pos(db) - p).abs() < 1e-9, "{p}");
            }
        }
        assert_eq!(db_for_command(f64::NEG_INFINITY), SILENCE_DB as f32);
        assert_eq!(db_to_pos(SILENCE_DB), 0.0);
        assert_eq!(pos_to_db(f64::NAN), f64::NEG_INFINITY);
    }
}

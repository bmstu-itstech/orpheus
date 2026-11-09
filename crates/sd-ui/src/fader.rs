//! Fader law for mixer strips (AUD-52 UI): position `0.0..=1.0` ↔ gain in dB, `−∞ … +12 dB`.
//!
//! Power law `gain = (pos / 0.75)^4.8`: 0 dB sits at 75 % of the travel, +12 dB at the top,
//! −20 dB around 46 %, −40 dB around 29 %; below −90 dB (and at the very bottom) the fader
//! reads −∞ (silence).

/// Fader position of 0 dB.
pub const UNITY_POS: f64 = 0.75;
/// Maximum gain at the top of the travel.
pub const MAX_DB: f64 = 12.0;
/// Gains at or below this are shown/sent as −∞.
pub const FLOOR_DB: f64 = -90.0;
/// What −∞ is sent as (`bus.gain` takes a finite f32).
pub const SILENCE_DB: f64 = -144.0;

/// 20 · k · log10(1 / 0.75) = 12 dB at the top  ⇒  k ≈ 4.8.
fn exponent() -> f64 {
    MAX_DB / (20.0 * (1.0 / UNITY_POS).log10())
}

/// Position → dB (`f64::NEG_INFINITY` for silence).
pub fn pos_to_db(pos: f64) -> f64 {
    let pos = pos.clamp(0.0, 1.0);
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

/// Human label: `+3.0`, `0.0`, `−12.5`, `−∞`.
pub fn db_label(db: f64) -> String {
    if !db.is_finite() || db <= FLOOR_DB {
        return "−∞".to_owned();
    }
    if db > 0.05 {
        format!("+{db:.1}")
    } else if db < -0.05 {
        format!("−{:.1}", -db)
    } else {
        "0.0".to_owned()
    }
}

/// Linear amplitude (meter reading) → meter position `0..=1` over a −60…+6 dBFS scale.
pub fn meter_pos(amplitude: f32) -> f64 {
    if amplitude <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * f64::from(amplitude).log10();
    ((db + 60.0) / 66.0).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_52_fader_unity_top_and_bottom() {
        assert!((pos_to_db(UNITY_POS)).abs() < 1e-9);
        assert!((pos_to_db(1.0) - MAX_DB).abs() < 1e-9);
        assert_eq!(pos_to_db(0.0), f64::NEG_INFINITY);
        assert_eq!(db_to_pos(f64::NEG_INFINITY), 0.0);
        assert_eq!(db_to_pos(SILENCE_DB), 0.0);
        assert!((db_to_pos(0.0) - UNITY_POS).abs() < 1e-9);
        assert!((db_to_pos(40.0) - 1.0).abs() < 1e-9, "clamped to +12");
    }

    #[test]
    fn aud_52_fader_round_trip_and_monotonic() {
        let mut last = f64::NEG_INFINITY;
        for i in 1..=100 {
            let p = f64::from(i) / 100.0;
            let db = pos_to_db(p);
            assert!(db >= last, "monotonic at {p}");
            last = db;
            if db.is_finite() {
                assert!((db_to_pos(db) - p).abs() < 1e-9, "round trip at {p}");
            }
        }
        // the law is "log": −20 dB is far below the middle of the travel's upper part
        assert!(db_to_pos(-20.0) > 0.4 && db_to_pos(-20.0) < 0.5);
    }

    #[test]
    fn labels_and_command_values() {
        assert_eq!(db_label(f64::NEG_INFINITY), "−∞");
        assert_eq!(db_label(0.0), "0.0");
        assert_eq!(db_label(3.04), "+3.0");
        assert_eq!(db_label(-12.5), "−12.5");
        assert_eq!(db_for_command(f64::NEG_INFINITY), SILENCE_DB as f32);
        assert_eq!(meter_pos(0.0), 0.0);
        assert!((meter_pos(1.0) - 60.0 / 66.0).abs() < 1e-9);
    }
}

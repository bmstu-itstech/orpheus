//! SAFE-02: PANIC only by holding the button ≥ `hold` (default 0.5 s, project setting
//! `panic_hold_us`) or by a double click within `double_click`. A single short click never
//! fires; `Esc` is Stop, not Panic (handled in [`crate::keys`]).
//!
//! Pure state machine driven by monotonic milliseconds so it is unit-testable; the Qt side
//! calls `press`/`release` from the button and `poll` from a ~30 Hz timer while pressed.

#[derive(Debug, Clone)]
pub struct PanicGesture {
    hold_ms: u64,
    double_click_ms: u64,
    pressed_at: Option<u64>,
    last_click_at: Option<u64>,
    fired_this_press: bool,
}

/// Result of feeding an input into the gesture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestureState {
    /// Hold progress `0..=1` for the progress ring (0 when not pressed).
    pub progress: f64,
    /// `true` exactly once when PANIC must be sent.
    pub fire: bool,
}

impl PanicGesture {
    pub fn new(hold_ms: u64, double_click_ms: u64) -> Self {
        Self {
            hold_ms: hold_ms.max(1),
            double_click_ms,
            pressed_at: None,
            last_click_at: None,
            fired_this_press: false,
        }
    }

    pub fn set_hold_ms(&mut self, ms: u64) {
        self.hold_ms = ms.max(1);
    }

    pub fn hold_ms(&self) -> u64 {
        self.hold_ms
    }

    pub fn press(&mut self, now: u64) -> GestureState {
        self.pressed_at = Some(now);
        self.fired_this_press = false;
        let double = self
            .last_click_at
            .is_some_and(|t| now.saturating_sub(t) <= self.double_click_ms);
        if double {
            self.last_click_at = None;
            self.fired_this_press = true;
            return GestureState {
                progress: 1.0,
                fire: true,
            };
        }
        GestureState {
            progress: 0.0,
            fire: false,
        }
    }

    pub fn poll(&mut self, now: u64) -> GestureState {
        let Some(t0) = self.pressed_at else {
            return GestureState {
                progress: 0.0,
                fire: false,
            };
        };
        let progress = (now.saturating_sub(t0) as f64 / self.hold_ms as f64).min(1.0);
        let fire = progress >= 1.0 && !self.fired_this_press;
        if fire {
            self.fired_this_press = true;
            self.last_click_at = None;
        }
        GestureState { progress, fire }
    }

    pub fn release(&mut self, now: u64) -> GestureState {
        let st = self.poll(now);
        let fired = self.fired_this_press;
        self.pressed_at = None;
        self.fired_this_press = false;
        // A short click arms the double-click window; a click that already fired does not.
        self.last_click_at = if fired || st.fire { None } else { Some(now) };
        GestureState {
            progress: 0.0,
            fire: st.fire,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_02_short_click_never_fires() {
        let mut g = PanicGesture::new(500, 400);
        assert!(!g.press(0).fire);
        assert!(!g.poll(200).fire);
        assert!(!g.release(250).fire);
        // a second click long after is again just a click
        assert!(!g.press(2_000).fire);
        assert!(!g.release(2_100).fire);
    }

    #[test]
    fn safe_02_hold_fires_once_at_threshold() {
        let mut g = PanicGesture::new(500, 400);
        g.press(1_000);
        let s = g.poll(1_250);
        assert!(!s.fire);
        assert!((s.progress - 0.5).abs() < 1e-9);
        assert!(g.poll(1_500).fire);
        assert!(!g.poll(1_600).fire, "fires once per press");
        assert!(!g.release(1_700).fire);
        // release after a fired hold does not arm a double click
        assert!(!g.press(1_800).fire);
    }

    #[test]
    fn safe_02_double_click_fires() {
        let mut g = PanicGesture::new(500, 400);
        g.press(0);
        g.release(80);
        assert!(g.press(300).fire);
        assert!(
            !g.poll(900).fire,
            "the double-click press does not fire again on hold"
        );
        g.release(950);
        // too slow second click
        g.press(5_000);
        g.release(5_050);
        assert!(!g.press(5_600).fire);
    }

    #[test]
    fn safe_02_release_exactly_at_threshold_fires() {
        let mut g = PanicGesture::new(500, 400);
        g.press(0);
        assert!(g.release(500).fire);
    }
}

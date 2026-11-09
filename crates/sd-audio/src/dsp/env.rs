//! Per-sample parameter envelope (RT-02, AUD-37): every gain, pan, mute and fade change is a
//! ramp over N frames shaped by a [`Curve`]. `Copy`, allocation free.

use sd_model::entities::Curve;

use super::curve::interpolate;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Env {
    from: f32,
    to: f32,
    curve: Curve,
    pos: u32,
    len: u32,
    value: f32,
}

impl Env {
    pub const fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            curve: Curve::Linear,
            pos: 0,
            len: 0,
            value,
        }
    }

    #[inline]
    pub fn value(&self) -> f32 {
        self.value
    }

    #[inline]
    pub fn target(&self) -> f32 {
        self.to
    }

    #[inline]
    pub fn is_active(&self) -> bool {
        self.pos < self.len
    }

    /// Frames left until the ramp reaches its target.
    #[inline]
    pub fn remaining(&self) -> u32 {
        self.len - self.pos
    }

    /// Jump immediately (no ramp).
    pub fn set(&mut self, v: f32) {
        *self = Self::new(v);
    }

    /// Start a ramp from the current value to `to` over `frames` frames.
    pub fn ramp_to(&mut self, to: f32, frames: u32, curve: Curve) {
        if frames == 0 {
            self.set(to);
            return;
        }
        *self = Self {
            from: self.value,
            to,
            curve,
            pos: 0,
            len: frames,
            value: self.value,
        };
    }

    /// Advance one frame and return the new value.
    #[inline]
    pub fn next_value(&mut self) -> f32 {
        if self.pos < self.len {
            self.pos += 1;
            self.value = if self.pos == self.len {
                self.to
            } else {
                interpolate(
                    self.curve,
                    self.from,
                    self.to,
                    self.pos as f32 / self.len as f32,
                )
            };
        }
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rt_02_ramp_reaches_target_exactly_and_is_smooth() {
        let mut e = Env::new(1.0);
        e.ramp_to(0.0, 480, Curve::EqualPower);
        let mut prev = e.value();
        let mut max_step = 0.0f32;
        for _ in 0..480 {
            let v = e.next_value();
            max_step = max_step.max((v - prev).abs());
            prev = v;
        }
        assert_eq!(e.value(), 0.0);
        assert!(!e.is_active());
        assert!(max_step < 0.01, "max step {max_step}");
    }

    #[test]
    fn zero_length_ramp_jumps() {
        let mut e = Env::new(0.2);
        e.ramp_to(0.9, 0, Curve::Linear);
        assert_eq!(e.value(), 0.9);
        assert_eq!(e.next_value(), 0.9);
    }

    #[test]
    fn retarget_mid_ramp_starts_from_current_value() {
        let mut e = Env::new(0.0);
        e.ramp_to(1.0, 100, Curve::Linear);
        for _ in 0..50 {
            e.next_value();
        }
        let mid = e.value();
        e.ramp_to(0.0, 100, Curve::Linear);
        let first = e.next_value();
        assert!((first - mid).abs() < 0.02);
    }
}

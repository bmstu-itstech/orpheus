//! Token bucket used to bound how fast a plugin may talk to the host (PLG-21).

use std::time::Instant;

/// Classic token bucket: `capacity` burst, refilled at `per_sec` tokens per second.
#[derive(Debug, Clone)]
pub struct TokenBucket {
    capacity: f64,
    per_sec: f64,
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    pub fn new(capacity: u32, per_sec: u32) -> Self {
        Self {
            capacity: f64::from(capacity),
            per_sec: f64::from(per_sec),
            tokens: f64::from(capacity),
            last: Instant::now(),
        }
    }

    /// Takes one token; `false` = over the limit.
    pub fn try_take(&mut self) -> bool {
        self.try_take_at(Instant::now())
    }

    pub(crate) fn try_take_at(&mut self, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * self.per_sec).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn plg_21_burst_then_refill() {
        let t0 = Instant::now();
        let mut b = TokenBucket::new(3, 10);
        b.last = t0;
        assert!(b.try_take_at(t0));
        assert!(b.try_take_at(t0));
        assert!(b.try_take_at(t0));
        assert!(!b.try_take_at(t0));
        assert!(b.try_take_at(t0 + Duration::from_millis(150)));
        assert!(!b.try_take_at(t0 + Duration::from_millis(150)));
    }
}

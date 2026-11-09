//! Time sources (CLK-02). The audio engine provides the master clock when active; otherwise
//! the OS monotonic clock is used. External timecode (LTC/MTC, P2) plugs in here.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

use sd_model::TimeUs;

pub trait TimeSource: Send + Sync + std::fmt::Debug {
    /// Monotonic "now" in µs since an arbitrary epoch fixed for the process lifetime.
    fn now(&self) -> TimeUs;
}

#[derive(Debug, Clone)]
pub struct MonotonicClock {
    origin: Instant,
}

impl MonotonicClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeSource for MonotonicClock {
    fn now(&self) -> TimeUs {
        let us = self.origin.elapsed().as_micros();
        TimeUs(i64::try_from(us).unwrap_or(i64::MAX))
    }
}

/// Manually advanced clock for deterministic tests (virtual time).
#[derive(Debug, Clone, Default)]
pub struct ManualClock {
    now: Arc<AtomicI64>,
}

impl ManualClock {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set(&self, t: TimeUs) {
        self.now.store(t.0, Ordering::SeqCst);
    }
    pub fn advance(&self, d: TimeUs) {
        self.now.fetch_add(d.0, Ordering::SeqCst);
    }
}

impl TimeSource for ManualClock {
    fn now(&self) -> TimeUs {
        TimeUs(self.now.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clock_advances() {
        let c = ManualClock::new();
        c.advance(TimeUs::from_millis(5));
        assert_eq!(c.now(), TimeUs(5_000));
    }

    #[test]
    fn monotonic_never_goes_back() {
        let c = MonotonicClock::new();
        let a = c.now();
        let b = c.now();
        assert!(b >= a);
    }
}

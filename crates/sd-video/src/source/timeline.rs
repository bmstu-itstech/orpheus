//! Pure playback timeline: maps clock time to (loop iteration, media position) honouring
//! play/pause/seek, in/out points (VID-14) and loop modes (VID-12).
//!
//! `LoopMode::Times(n)` means the segment is played `n` times in total (`Times(0)` and
//! `Times(1)` both play once).

use sd_core::engines::LoopMode;
use sd_model::TimeUs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Not started yet / paused: `elapsed` play time accumulated so far.
    Held { elapsed: TimeUs },
    /// Playing: elapsed play time = `now - origin`.
    Running { origin: TimeUs },
}

/// Where playback is at a given clock time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Located {
    /// 0-based loop iteration.
    pub iteration: u32,
    /// Media position (absolute, i.e. including the in point).
    pub position: TimeUs,
    /// The last iteration reached its end.
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    in_point: TimeUs,
    out_point: Option<TimeUs>,
    duration: Option<TimeUs>,
    looping: LoopMode,
    state: State,
}

impl Timeline {
    pub fn new(in_point: TimeUs, out_point: Option<TimeUs>, looping: LoopMode) -> Self {
        Self {
            in_point: in_point.clamp_non_negative(),
            out_point,
            duration: None,
            looping,
            state: State::Held {
                elapsed: TimeUs::ZERO,
            },
        }
    }

    /// Media duration, once known (from the probe).
    pub fn set_duration(&mut self, d: Option<TimeUs>) {
        self.duration = d;
    }

    pub fn in_point(&self) -> TimeUs {
        self.in_point
    }

    /// Effective end position: `min(out, duration)`.
    pub fn end_point(&self) -> Option<TimeUs> {
        match (self.out_point, self.duration) {
            (Some(o), Some(d)) => Some(o.min(d)),
            (o, d) => o.or(d),
        }
    }

    /// Length of one iteration.
    pub fn segment(&self) -> Option<TimeUs> {
        self.end_point()
            .map(|e| (e - self.in_point).clamp_non_negative())
    }

    pub fn total_plays(&self) -> Option<u32> {
        match self.looping {
            LoopMode::Once => Some(1),
            LoopMode::Times(n) => Some(n.max(1)),
            LoopMode::Forever => None,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, State::Running { .. })
    }

    /// Total play time (all iterations, pauses excluded).
    pub fn elapsed(&self, now: TimeUs) -> TimeUs {
        match self.state {
            State::Held { elapsed } => elapsed,
            State::Running { origin } => (now - origin).clamp_non_negative(),
        }
    }

    pub fn play(&mut self, now: TimeUs) {
        if let State::Held { elapsed } = self.state {
            self.state = State::Running {
                origin: now - elapsed,
            };
        }
    }

    pub fn pause(&mut self, now: TimeUs) {
        let elapsed = self.elapsed(now);
        self.state = State::Held { elapsed };
    }

    /// Seek to a media position within the current iteration (clamped to the segment).
    pub fn seek(&mut self, position: TimeUs, now: TimeUs) {
        let loc = self.locate(now);
        let mut rel = (position - self.in_point).clamp_non_negative();
        if let Some(seg) = self.segment() {
            rel = rel.min(seg);
        }
        let base = self.segment().map_or(TimeUs::ZERO, |s| {
            TimeUs(s.0.saturating_mul(i64::from(loc.iteration)))
        });
        let elapsed = base + rel;
        self.state = match self.state {
            State::Held { .. } => State::Held { elapsed },
            State::Running { .. } => State::Running {
                origin: now - elapsed,
            },
        };
    }

    pub fn locate(&self, now: TimeUs) -> Located {
        let el = self.elapsed(now);
        let Some(seg) = self.segment().filter(|s| s.0 > 0) else {
            return Located {
                iteration: 0,
                position: self.in_point + el,
                finished: self.segment().is_some(),
            };
        };
        let iter = el.0 / seg.0;
        match self.total_plays() {
            Some(n) if iter >= i64::from(n) => Located {
                iteration: n - 1,
                position: self.in_point + seg,
                finished: true,
            },
            _ => Located {
                iteration: u32::try_from(iter).unwrap_or(u32::MAX),
                position: self.in_point + TimeUs(el.0 % seg.0),
                finished: false,
            },
        }
    }

    /// Remaining play time over all pending iterations; `None` = forever or unknown.
    pub fn remaining(&self, now: TimeUs) -> Option<TimeUs> {
        let total = TimeUs(
            self.segment()?
                .0
                .saturating_mul(i64::from(self.total_plays()?)),
        );
        Some((total - self.elapsed(now)).clamp_non_negative())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: i64) -> TimeUs {
        TimeUs::from_millis(v)
    }

    #[test]
    fn vid_14_in_out_points() {
        let mut t = Timeline::new(ms(500), Some(ms(1500)), LoopMode::Once);
        t.set_duration(Some(ms(10_000)));
        assert_eq!(t.segment(), Some(ms(1000)));
        t.play(ms(100));
        assert_eq!(t.locate(ms(100)).position, ms(500));
        assert_eq!(t.locate(ms(600)).position, ms(1000));
        let end = t.locate(ms(1100));
        assert!(end.finished);
        assert_eq!(end.position, ms(1500));
        assert_eq!(t.remaining(ms(600)), Some(ms(500)));
    }

    #[test]
    fn vid_12_loop_modes() {
        let mut t = Timeline::new(TimeUs::ZERO, None, LoopMode::Times(3));
        t.set_duration(Some(ms(1000)));
        t.play(TimeUs::ZERO);
        let l = t.locate(ms(2500));
        assert_eq!((l.iteration, l.position, l.finished), (2, ms(500), false));
        assert!(t.locate(ms(3000)).finished);
        assert_eq!(t.remaining(ms(2500)), Some(ms(500)));

        let mut f = Timeline::new(TimeUs::ZERO, None, LoopMode::Forever);
        f.set_duration(Some(ms(1000)));
        f.play(TimeUs::ZERO);
        let l = f.locate(ms(123_456));
        assert_eq!((l.iteration, l.position, l.finished), (123, ms(456), false));
        assert_eq!(f.remaining(ms(1)), None);

        let once = Timeline::new(TimeUs::ZERO, None, LoopMode::Times(0));
        assert_eq!(once.total_plays(), Some(1));
    }

    #[test]
    fn pause_resume_and_seek() {
        let mut t = Timeline::new(TimeUs::ZERO, None, LoopMode::Once);
        t.set_duration(Some(ms(10_000)));
        assert_eq!(t.locate(ms(5000)).position, TimeUs::ZERO, "not started");
        t.play(ms(1000));
        t.pause(ms(2000));
        assert_eq!(t.locate(ms(9000)).position, ms(1000));
        t.play(ms(9000));
        assert_eq!(t.locate(ms(9500)).position, ms(1500));
        t.seek(ms(7000), ms(9500));
        assert_eq!(t.locate(ms(9600)).position, ms(7100));
        assert!(t.is_running());
    }

    #[test]
    fn unknown_duration_never_finishes() {
        let mut t = Timeline::new(ms(10), None, LoopMode::Once);
        t.play(TimeUs::ZERO);
        let l = t.locate(ms(99_000));
        assert!(!l.finished);
        assert_eq!(l.position, ms(99_010));
        assert_eq!(t.remaining(TimeUs::ZERO), None);
    }
}

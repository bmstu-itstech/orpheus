//! Cue triggers driven by the runner itself (TRG-01): **time of day / date** and **show
//! start**. `cue_finished` lives next to `finish_cue`, timeline markers in [`crate::timeline`];
//! hotkey / MIDI / OSC triggers become mappings in `sd-io-control` (one input path, CTL-01).
//!
//! * A time-of-day trigger fires when the local wall clock **crosses** `HH:MM[:SS]` (on the
//!   given `YYYY-MM-DD` only, if set) while the show is open — opening a project after the
//!   time does not fire it retroactively. Each trigger fires at most once per day.
//! * "Show start" = the first GO of the session (assumption: entering Show mode is still
//!   preparation; the first GO is what the audience sees).
//! * In the Manual run mode (RUN-01) neither fires — only manual triggers run.

use std::collections::HashSet;

use sd_model::TimeUs;
use sd_model::cue::{Cue, Trigger};
use sd_model::entities::RunMode;
use sd_model::ids::{CueId, SequenceId};

use crate::ShowRunner;

/// Local calendar date and time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime {
    /// `(year, month, day)`.
    pub date: (i32, u8, u8),
    /// Seconds since local midnight (0..86_400).
    pub secs: u32,
}

/// Source of local wall-clock time (the app injects a time-zone aware one).
pub trait WallClock: Send {
    fn now(&self) -> LocalTime;
}

/// Fallback wall clock: UTC from the system clock (no time-zone database in this crate).
#[derive(Debug, Default, Clone, Copy)]
pub struct UtcWallClock;

impl WallClock for UtcWallClock {
    fn now(&self) -> LocalTime {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        local_from_unix(secs as i64, 0)
    }
}

/// Civil date/time for `unix` seconds shifted by `offset_secs` (Howard Hinnant's algorithm).
pub fn local_from_unix(unix: i64, offset_secs: i64) -> LocalTime {
    let t = unix + offset_secs;
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400) as u32;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    LocalTime {
        date: (y, m, d),
        secs,
    }
}

/// `HH:MM` or `HH:MM:SS` → seconds since midnight.
pub fn parse_time_of_day(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let num = |p: &str, max: u32| p.parse::<u32>().ok().filter(|v| *v <= max);
    let h = num(parts[0], 23)?;
    let m = num(parts[1], 59)?;
    let sec = match parts.get(2) {
        Some(p) => num(p, 59)?,
        None => 0,
    };
    Some(h * 3600 + m * 60 + sec)
}

/// `YYYY-MM-DD` → `(year, month, day)`.
pub fn parse_date(s: &str) -> Option<(i32, u8, u8)> {
    let parts: Vec<&str> = s.trim().split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let y = parts[0].parse::<i32>().ok()?;
    let m = parts[1]
        .parse::<u8>()
        .ok()
        .filter(|m| (1..=12).contains(m))?;
    let d = parts[2]
        .parse::<u8>()
        .ok()
        .filter(|d| (1..=31).contains(d))?;
    Some((y, m, d))
}

/// Did the clock pass `at` (on `date`, if given) in the interval `(prev, now]`?
pub fn crossed(prev: LocalTime, now: LocalTime, at: u32, date: Option<(i32, u8, u8)>) -> bool {
    let hit = |day: (i32, u8, u8), from_excl: Option<u32>, to_incl: u32| {
        date.is_none_or(|d| d == day) && from_excl.is_none_or(|f| f < at) && at <= to_incl
    };
    if now < prev {
        return false; // clock went backwards (time-zone / manual change): never fire twice
    }
    if prev.date == now.date {
        return hit(now.date, Some(prev.secs), now.secs);
    }
    // Midnight passed between checks: the rest of the previous day, then today so far.
    hit(prev.date, Some(prev.secs), 86_399) || hit(now.date, None, now.secs)
}

/// How often the wall clock is looked at (runner clock).
const CHECK_EVERY: TimeUs = TimeUs::from_millis(200);

pub(crate) struct TriggerState {
    clock: Box<dyn WallClock>,
    last: Option<LocalTime>,
    next_check: TimeUs,
    show_started: bool,
    /// `(cue, date)` pairs already fired (at most once per day).
    fired: HashSet<(CueId, (i32, u8, u8))>,
}

impl Default for TriggerState {
    fn default() -> Self {
        Self {
            clock: Box::new(UtcWallClock),
            last: None,
            next_check: TimeUs::ZERO,
            show_started: false,
            fired: HashSet::new(),
        }
    }
}

impl std::fmt::Debug for TriggerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TriggerState")
            .field("last", &self.last)
            .field("show_started", &self.show_started)
            .finish_non_exhaustive()
    }
}

impl ShowRunner {
    /// Use a time-zone aware wall clock for time-of-day triggers (TRG-01). The default is UTC.
    pub fn set_wall_clock(&mut self, clock: Box<dyn WallClock>) {
        self.triggers.clock = clock;
        self.triggers.last = None;
    }

    fn cues_with(&self, pred: impl Fn(&Trigger) -> bool) -> Vec<(SequenceId, Cue)> {
        self.doc
            .sequences
            .iter()
            .flat_map(|s| {
                s.all_cues()
                    .into_iter()
                    .filter(|c| c.enabled && c.triggers.iter().any(&pred))
                    .map(move |c| (s.id.clone(), c.clone()))
            })
            .collect()
    }

    /// TRG-01 "when the show starts": called on every GO, fires once per session.
    pub(crate) fn fire_show_start_triggers(&mut self) {
        if self.triggers.show_started {
            return;
        }
        self.triggers.show_started = true;
        if self.run_mode == RunMode::Manual {
            return;
        }
        for (seq, c) in self.cues_with(|t| matches!(t, Trigger::ShowStart)) {
            self.record(
                &sd_model::CommandSource::Internal,
                format!("trigger: show start → {} «{}»", c.number, c.name),
            );
            self.start_cue(&c, Some(seq), None);
        }
    }

    /// TRG-01 time-of-day triggers; cheap no-op between checks.
    pub(crate) fn tick_time_triggers(&mut self) {
        let now_rt = self.now();
        if now_rt < self.triggers.next_check {
            return;
        }
        self.triggers.next_check = now_rt + CHECK_EVERY;
        let now = self.triggers.clock.now();
        let Some(prev) = self.triggers.last.replace(now) else {
            return;
        };
        if self.run_mode == RunMode::Manual {
            return;
        }
        let due: Vec<(SequenceId, Cue)> = self
            .cues_with(|t| matches!(t, Trigger::TimeOfDay { .. }))
            .into_iter()
            .filter(|(_, c)| {
                c.triggers.iter().any(|t| match t {
                    Trigger::TimeOfDay { time, date } => {
                        let Some(at) = parse_time_of_day(time) else {
                            return false;
                        };
                        let date = match date.as_deref().filter(|d| !d.trim().is_empty()) {
                            Some(d) => match parse_date(d) {
                                Some(d) => Some(d),
                                None => return false,
                            },
                            None => None,
                        };
                        crossed(prev, now, at, date)
                    }
                    _ => false,
                })
            })
            .collect();
        for (seq, c) in due {
            if !self.triggers.fired.insert((c.id.clone(), now.date)) {
                continue;
            }
            self.record(
                &sd_model::CommandSource::Internal,
                format!("trigger: time of day → {} «{}»", c.number, c.name),
            );
            self.start_cue(&c, Some(seq), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(date: (i32, u8, u8), h: u32, m: u32, s: u32) -> LocalTime {
        LocalTime {
            date,
            secs: h * 3600 + m * 60 + s,
        }
    }

    #[test]
    fn trg_01_time_of_day_parsing() {
        assert_eq!(parse_time_of_day("19:30"), Some(19 * 3600 + 30 * 60));
        assert_eq!(parse_time_of_day("07:05:09"), Some(7 * 3600 + 5 * 60 + 9));
        assert_eq!(parse_time_of_day("24:00"), None);
        assert_eq!(parse_time_of_day("12"), None);
        assert_eq!(parse_time_of_day("ab:cd"), None);
        assert_eq!(parse_date("2026-11-10"), Some((2026, 11, 10)));
        assert_eq!(parse_date("2026-13-10"), None);
        assert_eq!(local_from_unix(0, 0), t((1970, 1, 1), 0, 0, 0));
        // 2026-11-10T21:30:00Z, local UTC+3 → 2026-11-11 00:30
        assert_eq!(
            local_from_unix(1_794_346_200, 3 * 3600),
            t((2026, 11, 11), 0, 30, 0)
        );
    }

    #[test]
    fn trg_01_crossing_rules() {
        let d = (2026, 11, 10);
        let at = 19 * 3600;
        assert!(crossed(t(d, 18, 59, 59), t(d, 19, 0, 0), at, None));
        assert!(!crossed(t(d, 19, 0, 0), t(d, 19, 0, 1), at, None), "once");
        assert!(!crossed(t(d, 18, 0, 0), t(d, 18, 59, 0), at, None));
        assert!(!crossed(
            t(d, 18, 59, 59),
            t(d, 19, 0, 0),
            at,
            Some((2026, 11, 11))
        ));
        assert!(crossed(t(d, 18, 59, 59), t(d, 19, 0, 0), at, Some(d)));
        // across midnight
        let n = (2026, 11, 11);
        assert!(crossed(t(d, 23, 59, 59), t(n, 0, 0, 1), 0, None));
        assert!(crossed(
            t(d, 23, 59, 0),
            t(n, 0, 0, 1),
            23 * 3600 + 59 * 60 + 30,
            None
        ));
        // backwards clock never fires
        assert!(!crossed(t(d, 19, 0, 5), t(d, 18, 59, 0), at, None));
    }
}

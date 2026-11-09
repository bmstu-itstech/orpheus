//! Engine-independent document navigation (DOC-12, DOC-14, DOC-16) and the clicker debounce
//! helper (DOC-32). Pure state machines: no I/O, no clocks — time is passed in explicitly.

use serde::{Deserialize, Serialize};

use sd_model::TimeUs;

/// DOC-14: what `next()` does on the last page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndBehavior {
    /// The document cue finishes (the runner stops it).
    #[default]
    Stop,
    /// Stay on the last page; the cue keeps running.
    Hold,
    /// Wrap around to page 1 (and `prev()` on page 1 wraps to the last page).
    Loop,
    /// Stay on the last page and ask the runner to GO the next cue.
    ContinueToNextCue,
}

/// DOC-12: black / white screen (PowerPoint `B` / `W`). Mutually exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blank {
    #[default]
    None,
    Black,
    White,
}

/// Result of a navigation command, for the runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavOutcome {
    /// The visible state (page and/or blank) changed: re-render / re-publish.
    Changed,
    /// Nothing changed (e.g. `prev()` on page 1).
    NoChange,
    /// `next()` on the last page with [`EndBehavior::Stop`]: the cue should finish.
    Stopped,
    /// `next()` on the last page with [`EndBehavior::Hold`].
    Held,
    /// Wrapped around ([`EndBehavior::Loop`]); the page changed.
    Looped,
    /// `next()` on the last page with [`EndBehavior::ContinueToNextCue`].
    ContinueToNextCue,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NavError {
    #[error("page {page} out of range 1..={pages}")]
    OutOfRange { page: u32, pages: u32 },
}

/// DOC-16: serializable navigator state (part of RuntimeState; used by Chase and crash
/// recovery). `page` is 1-based; `0` only when `pages == 0`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigatorState {
    pub page: u32,
    pub pages: u32,
    #[serde(default)]
    pub blank: Blank,
    #[serde(default)]
    pub end_behavior: EndBehavior,
}

/// Navigation over one document. Rule: while the screen is blanked, `next()`/`prev()` only
/// un-blank (the press is consumed, the page does not move — like PowerPoint); `first()`,
/// `last()` and `goto()` un-blank and move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentNavigator {
    state: NavigatorState,
}

// `next()` mirrors the DOC-12 command vocabulary; the navigator is not an iterator.
#[allow(clippy::should_implement_trait)]
impl DocumentNavigator {
    pub fn new(pages: u32, end_behavior: EndBehavior) -> Self {
        Self {
            state: NavigatorState {
                page: u32::from(pages > 0),
                pages,
                blank: Blank::None,
                end_behavior,
            },
        }
    }

    /// Restore from a saved state; an out-of-range page is clamped.
    pub fn from_state(mut state: NavigatorState) -> Self {
        state.page = clamp_page(state.page, state.pages);
        Self { state }
    }

    pub fn state(&self) -> &NavigatorState {
        &self.state
    }
    pub fn page(&self) -> u32 {
        self.state.page
    }
    pub fn pages(&self) -> u32 {
        self.state.pages
    }
    pub fn blank(&self) -> Blank {
        self.state.blank
    }
    pub fn is_black(&self) -> bool {
        self.state.blank == Blank::Black
    }
    pub fn is_white(&self) -> bool {
        self.state.blank == Blank::White
    }
    pub fn end_behavior(&self) -> EndBehavior {
        self.state.end_behavior
    }
    pub fn set_end_behavior(&mut self, b: EndBehavior) {
        self.state.end_behavior = b;
    }
    pub fn is_last(&self) -> bool {
        self.state.page == self.state.pages
    }

    /// The page count changed (document replaced, DOC-09): keep the page, clamped.
    pub fn set_page_count(&mut self, pages: u32) -> NavOutcome {
        let before = self.state.clone();
        self.state.pages = pages;
        self.state.page = clamp_page(
            if self.state.page == 0 {
                1
            } else {
                self.state.page
            },
            pages,
        );
        self.outcome(&before)
    }

    pub fn next(&mut self) -> NavOutcome {
        if self.state.pages == 0 {
            return NavOutcome::NoChange;
        }
        if self.unblank() {
            return NavOutcome::Changed;
        }
        if self.state.page < self.state.pages {
            self.state.page += 1;
            return NavOutcome::Changed;
        }
        match self.state.end_behavior {
            EndBehavior::Stop => NavOutcome::Stopped,
            EndBehavior::Hold => NavOutcome::Held,
            EndBehavior::ContinueToNextCue => NavOutcome::ContinueToNextCue,
            EndBehavior::Loop if self.state.pages > 1 => {
                self.state.page = 1;
                NavOutcome::Looped
            }
            EndBehavior::Loop => NavOutcome::NoChange,
        }
    }

    pub fn prev(&mut self) -> NavOutcome {
        if self.state.pages == 0 {
            return NavOutcome::NoChange;
        }
        if self.unblank() {
            return NavOutcome::Changed;
        }
        if self.state.page > 1 {
            self.state.page -= 1;
            NavOutcome::Changed
        } else if self.state.end_behavior == EndBehavior::Loop && self.state.pages > 1 {
            self.state.page = self.state.pages;
            NavOutcome::Looped
        } else {
            NavOutcome::NoChange
        }
    }

    pub fn first(&mut self) -> NavOutcome {
        self.jump(1)
    }

    pub fn last(&mut self) -> NavOutcome {
        self.jump(self.state.pages)
    }

    pub fn goto(&mut self, page: u32) -> Result<NavOutcome, NavError> {
        if page == 0 || page > self.state.pages {
            return Err(NavError::OutOfRange {
                page,
                pages: self.state.pages,
            });
        }
        Ok(self.jump(page))
    }

    /// `on = None` toggles. Turning black on turns white off.
    pub fn black(&mut self, on: Option<bool>) -> NavOutcome {
        self.set_blank(Blank::Black, on)
    }

    /// `on = None` toggles. Turning white on turns black off.
    pub fn white(&mut self, on: Option<bool>) -> NavOutcome {
        self.set_blank(Blank::White, on)
    }

    fn set_blank(&mut self, which: Blank, on: Option<bool>) -> NavOutcome {
        let before = self.state.clone();
        let currently = self.state.blank == which;
        let want = on.unwrap_or(!currently);
        if want {
            self.state.blank = which;
        } else if currently {
            self.state.blank = Blank::None;
        }
        self.outcome(&before)
    }

    fn jump(&mut self, page: u32) -> NavOutcome {
        if self.state.pages == 0 {
            return NavOutcome::NoChange;
        }
        let before = self.state.clone();
        self.state.blank = Blank::None;
        self.state.page = clamp_page(page, self.state.pages);
        self.outcome(&before)
    }

    fn unblank(&mut self) -> bool {
        if self.state.blank != Blank::None {
            self.state.blank = Blank::None;
            true
        } else {
            false
        }
    }

    fn outcome(&self, before: &NavigatorState) -> NavOutcome {
        if *before == self.state {
            NavOutcome::NoChange
        } else {
            NavOutcome::Changed
        }
    }
}

fn clamp_page(page: u32, pages: u32) -> u32 {
    if pages == 0 { 0 } else { page.clamp(1, pages) }
}

/// DOC-32: ignores repeats of the same action within a window measured from the last
/// *accepted* press. Different actions are never suppressed by each other.
#[derive(Debug, Clone)]
pub struct ClickDebouncer<K> {
    window: TimeUs,
    last: Option<(K, TimeUs)>,
}

impl<K: PartialEq + Clone> ClickDebouncer<K> {
    pub const DEFAULT_WINDOW: TimeUs = TimeUs::from_millis(150);

    pub fn new(window: TimeUs) -> Self {
        Self { window, last: None }
    }

    pub fn window(&self) -> TimeUs {
        self.window
    }

    pub fn set_window(&mut self, window: TimeUs) {
        self.window = window;
    }

    /// `true` if the press at `now` should be executed.
    pub fn accept(&mut self, action: &K, now: TimeUs) -> bool {
        if let Some((prev, at)) = &self.last {
            // time going backwards (clock reset) → accept
            if prev == action && now >= *at && now.saturating_sub(*at) < self.window {
                return false;
            }
        }
        self.last = Some((action.clone(), now));
        true
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

impl<K: PartialEq + Clone> Default for ClickDebouncer<K> {
    fn default() -> Self {
        Self::new(Self::DEFAULT_WINDOW)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_12_next_prev_first_last_goto() {
        let mut n = DocumentNavigator::new(5, EndBehavior::Hold);
        assert_eq!(n.page(), 1);
        assert_eq!(n.prev(), NavOutcome::NoChange);
        assert_eq!(n.next(), NavOutcome::Changed);
        assert_eq!(n.page(), 2);
        assert_eq!(n.last(), NavOutcome::Changed);
        assert_eq!(n.page(), 5);
        assert_eq!(n.last(), NavOutcome::NoChange);
        assert_eq!(n.first(), NavOutcome::Changed);
        assert_eq!(n.page(), 1);
        assert_eq!(n.goto(4), Ok(NavOutcome::Changed));
        assert_eq!(n.goto(4), Ok(NavOutcome::NoChange));
        assert_eq!(n.goto(0), Err(NavError::OutOfRange { page: 0, pages: 5 }));
        assert_eq!(n.goto(6), Err(NavError::OutOfRange { page: 6, pages: 5 }));
        assert_eq!(n.page(), 4);
        assert_eq!(n.prev(), NavOutcome::Changed);
        assert_eq!(n.page(), 3);
    }

    #[test]
    fn doc_12_black_white_toggles_are_exclusive_and_navigation_unblanks() {
        let mut n = DocumentNavigator::new(3, EndBehavior::Hold);
        assert_eq!(n.black(None), NavOutcome::Changed);
        assert!(n.is_black());
        assert_eq!(n.white(Some(true)), NavOutcome::Changed);
        assert!(n.is_white() && !n.is_black());
        assert_eq!(n.white(Some(true)), NavOutcome::NoChange);
        assert_eq!(n.black(Some(false)), NavOutcome::NoChange);
        assert!(n.is_white());
        // next while blanked: only un-blanks
        assert_eq!(n.next(), NavOutcome::Changed);
        assert_eq!(n.blank(), Blank::None);
        assert_eq!(n.page(), 1);
        // goto while blanked: un-blanks and moves
        n.black(Some(true));
        assert_eq!(n.goto(3), Ok(NavOutcome::Changed));
        assert_eq!((n.page(), n.blank()), (3, Blank::None));
        // toggle off
        n.black(None);
        assert_eq!(n.black(None), NavOutcome::Changed);
        assert!(!n.is_black());
    }

    #[test]
    fn doc_14_end_of_document_behaviours() {
        let at_end = |b| {
            let mut n = DocumentNavigator::new(2, b);
            n.last();
            let out = n.next();
            (out, n.page())
        };
        assert_eq!(at_end(EndBehavior::Stop), (NavOutcome::Stopped, 2));
        assert_eq!(at_end(EndBehavior::Hold), (NavOutcome::Held, 2));
        assert_eq!(at_end(EndBehavior::Loop), (NavOutcome::Looped, 1));
        assert_eq!(
            at_end(EndBehavior::ContinueToNextCue),
            (NavOutcome::ContinueToNextCue, 2)
        );

        let mut n = DocumentNavigator::new(3, EndBehavior::Loop);
        assert_eq!(n.prev(), NavOutcome::Looped);
        assert_eq!(n.page(), 3);
        let mut one = DocumentNavigator::new(1, EndBehavior::Loop);
        assert_eq!(one.next(), NavOutcome::NoChange);
    }

    #[test]
    fn empty_document_is_inert() {
        let mut n = DocumentNavigator::new(0, EndBehavior::Stop);
        assert_eq!(n.page(), 0);
        assert_eq!(n.next(), NavOutcome::NoChange);
        assert_eq!(n.prev(), NavOutcome::NoChange);
        assert_eq!(n.last(), NavOutcome::NoChange);
        assert!(n.goto(1).is_err());
    }

    #[test]
    fn doc_16_state_round_trips_through_json_and_is_clamped_on_restore() {
        let mut n = DocumentNavigator::new(10, EndBehavior::ContinueToNextCue);
        n.goto(7).unwrap();
        n.white(Some(true));
        let json = serde_json::to_string(n.state()).unwrap();
        assert!(json.contains("\"continue_to_next_cue\"") && json.contains("\"white\""));
        let back: NavigatorState = serde_json::from_str(&json).unwrap();
        let r = DocumentNavigator::from_state(back);
        assert_eq!(r, n);

        let stale = NavigatorState {
            page: 40,
            pages: 12,
            blank: Blank::None,
            end_behavior: EndBehavior::Stop,
        };
        assert_eq!(DocumentNavigator::from_state(stale).page(), 12);
        // missing optional fields default
        let minimal: NavigatorState = serde_json::from_str(r#"{"page":2,"pages":3}"#).unwrap();
        assert_eq!(minimal.end_behavior, EndBehavior::Stop);
    }

    #[test]
    fn doc_09_page_count_change_keeps_page_clamped() {
        let mut n = DocumentNavigator::new(10, EndBehavior::Stop);
        n.goto(8).unwrap();
        assert_eq!(n.set_page_count(12), NavOutcome::Changed);
        assert_eq!(n.page(), 8);
        n.set_page_count(5);
        assert_eq!(n.page(), 5);
        n.set_page_count(0);
        assert_eq!(n.page(), 0);
        n.set_page_count(3);
        assert_eq!(n.page(), 1);
    }

    #[test]
    fn doc_32_debounce_ignores_repeats_within_window() {
        let ms = TimeUs::from_millis;
        let mut d: ClickDebouncer<&str> = ClickDebouncer::default();
        assert_eq!(d.window(), ms(150));
        assert!(d.accept(&"next", ms(1000)));
        assert!(!d.accept(&"next", ms(1050)));
        assert!(!d.accept(&"next", ms(1149)));
        assert!(d.accept(&"next", ms(1150)));
        // a different action is not suppressed
        assert!(d.accept(&"prev", ms(1160)));
        assert!(d.accept(&"next", ms(1170)));
        // clock went backwards → accept
        assert!(d.accept(&"next", ms(10)));
        d.set_window(TimeUs::ZERO);
        assert!(d.accept(&"next", ms(10)));
        d.reset();
        assert!(d.accept(&"next", ms(10)));
    }
}

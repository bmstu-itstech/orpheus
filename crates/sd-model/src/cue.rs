//! Cues and sequences (§14.1–14.3). A cue's `kind` is an open string resolved through the
//! `CueKindRegistry` in `sd-core`; its `params` stay raw JSON so that cues of unknown kinds
//! (missing plugin) round-trip without data loss (§8.6).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Extra;
use crate::command::CommandPayload;
use crate::ids::{CueId, SequenceId};
use crate::time::TimeUs;

fn yes() -> bool {
    true
}
fn is_false(b: &bool) -> bool {
    !*b
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Built-in cue kinds (P0). Plugins add `"<plugin>.<kind>"` strings.
pub mod kinds {
    pub const AUDIO: &str = "audio";
    pub const PLAYER: &str = "player";
    pub const MEDIA: &str = "media";
    pub const DOCUMENT: &str = "document";
    pub const FADE: &str = "fade";
    pub const SCREEN: &str = "screen";
    pub const CONTROL: &str = "control";
    pub const TRANSPORT: &str = "transport";
    pub const GROUP: &str = "group";
    pub const WAIT: &str = "wait";
    pub const MEMO: &str = "memo";
    pub const SCRIPT: &str = "script";
    pub const TIMELINE: &str = "timeline";
    pub const BOARD_COLUMN: &str = "board_column";
    pub const QUIZ_TIMER: &str = "quiz.timer";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContinueMode {
    /// Wait for the next GO.
    #[default]
    None,
    /// Start the next cue `post_wait` after this one starts.
    AutoContinue,
    /// Start the next cue when this one finishes (+ `post_wait`).
    AutoFollow,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Timing {
    #[serde(default)]
    pub pre_wait_us: TimeUs,
    /// Fixed duration; `None` = derived from media / params.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_us: Option<TimeUs>,
    #[serde(default)]
    pub post_wait_us: TimeUs,
}

/// Trigger that starts a cue or runs a command (TRG-01/02).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Trigger {
    Manual,
    Hotkey {
        key: String,
    },
    Midi {
        channel: Option<u8>,
        note: Option<u8>,
        controller: Option<u8>,
    },
    Osc {
        address: String,
    },
    Http {
        path: String,
    },
    /// Time of day `HH:MM[:SS]`, optional ISO date `YYYY-MM-DD`.
    TimeOfDay {
        time: String,
        date: Option<String>,
    },
    CueFinished {
        cue: CueId,
    },
    ShowStart,
    /// TRG-01 (P1): the playhead of a timeline passes a marker.
    TimelineMarker {
        timeline: crate::timeline::TimelineId,
        marker: crate::timeline::MarkerId,
    },
    /// TRG-03: Fired when presentation reaches a specific slide.
    Slide {
        slide: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<crate::ids::AssetId>,
    },
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

/// Group behaviour (§14.1 `group`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GroupMode {
    #[default]
    StartAll,
    Sequential,
    Random,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cue {
    pub id: CueId,
    /// User-visible number, e.g. `"1"`, `"1.5"` (CUE-04). May be empty.
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub name: String,
    pub kind: String,
    #[serde(default = "empty_object")]
    pub params: serde_json::Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<Trigger>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub timing: Timing,
    #[serde(default)]
    pub continue_mode: ContinueMode,
    /// CUE-03: semi-auto stops before this cue.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hold: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Children of a `group` cue.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Cue>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn empty_object() -> serde_json::Value {
    serde_json::Value::Object(Default::default())
}

impl Cue {
    pub fn new(kind: &str, name: &str) -> Self {
        Self {
            id: CueId::new(),
            number: String::new(),
            name: name.to_owned(),
            kind: kind.to_owned(),
            params: empty_object(),
            triggers: Vec::new(),
            timing: Timing::default(),
            continue_mode: ContinueMode::None,
            hold: false,
            color: None,
            notes: String::new(),
            enabled: true,
            children: Vec::new(),
            extra: Extra::new(),
        }
    }

    pub fn with_params(mut self, params: serde_json::Value) -> Self {
        self.params = params;
        self
    }

    pub fn with_number(mut self, n: &str) -> Self {
        self.number = n.to_owned();
        self
    }

    /// Depth-first iterator over this cue and all nested children.
    pub fn walk(&self) -> Vec<&Cue> {
        let mut out = vec![self];
        for c in &self.children {
            out.extend(c.walk());
        }
        out
    }
}

/// CUE-06 state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CueState {
    #[default]
    Idle,
    Arming,
    Armed,
    Running,
    Paused,
    Finished,
    Stopped,
    Failed,
    /// Media missing / unknown kind: skipped with an alert.
    Broken,
}

impl CueState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
    /// UI-03 / NFR-12: symbol accompanying the colour.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Idle => "○",
            Self::Arming => "◌",
            Self::Armed => "●",
            Self::Running => "▶",
            Self::Paused => "⏸",
            Self::Finished => "✓",
            Self::Stopped => "■",
            Self::Failed | Self::Broken => "⚠",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SequenceKind {
    #[default]
    CueList,
    Board,
    Timeline,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Sequence {
    pub id: SequenceId,
    #[serde(default)]
    pub kind: SequenceKind,
    pub name: String,
    #[serde(default)]
    pub children: Vec<Cue>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Sequence {
    pub fn new(name: &str, kind: SequenceKind) -> Self {
        Self {
            id: SequenceId::new(),
            kind,
            name: name.to_owned(),
            children: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// All cues, depth first.
    pub fn all_cues(&self) -> Vec<&Cue> {
        self.children.iter().flat_map(Cue::walk).collect()
    }

    pub fn find(&self, id: &CueId) -> Option<&Cue> {
        self.all_cues().into_iter().find(|c| &c.id == id)
    }

    pub fn find_by_number(&self, number: &str) -> Option<&Cue> {
        self.all_cues().into_iter().find(|c| c.number == number)
    }

    /// Returns the cell for a specific layer/row in a column (if directly defined).
    pub fn board_cell_for_layer(&self, col_idx: usize, layer_name_or_num: &str) -> Option<&Cue> {
        let col = self.children.get(col_idx)?;
        col.children.iter().find(|cell| {
            cell.params.get("layer").is_some_and(|l| {
                if let Some(s) = l.as_str() {
                    s == layer_name_or_num
                } else if let Some(n) = l.as_u64() {
                    n.to_string() == layer_name_or_num
                } else {
                    false
                }
            })
        })
    }

    /// BRD-04: Resolves the effective cell for a layer at `col_idx`.
    /// If the column does not define a cell on this layer, looks backwards to find the last active cell.
    /// Returns `(cell, is_inherited)`.
    pub fn board_effective_cell(
        &self,
        col_idx: usize,
        layer_name_or_num: &str,
    ) -> Option<(&Cue, bool)> {
        self.board_effective_cell_where(col_idx, |cell| {
            cell.params.get("layer").is_some_and(|l| {
                if let Some(s) = l.as_str() {
                    s == layer_name_or_num
                        || (s.parse::<usize>().is_ok()
                            && s.parse::<usize>().ok() == layer_name_or_num.parse::<usize>().ok())
                } else if let Some(n) = l.as_u64() {
                    n.to_string() == layer_name_or_num
                        || (layer_name_or_num.parse::<u64>().ok() == Some(n))
                } else {
                    false
                }
            })
        })
    }

    /// BRD-04 with a caller-defined row test: the cell of column `col_idx` for which `is_row`
    /// holds, else the nearest one from an earlier column. Returns `(cell, is_inherited)`.
    /// Multi-screen boards key rows by (screen, layer) — see `Document::layer_slot_of`.
    pub fn board_effective_cell_where(
        &self,
        col_idx: usize,
        is_row: impl Fn(&Cue) -> bool,
    ) -> Option<(&Cue, bool)> {
        if col_idx >= self.children.len() {
            return None;
        }
        for (i, col) in self.children[..=col_idx].iter().enumerate().rev() {
            if let Some(cell) = col.children.iter().find(|cell| is_row(cell)) {
                return Some((cell, i != col_idx));
            }
        }
        None
    }
}

/// Mutable lookup of a cue anywhere in a tree.
pub fn find_cue_mut<'a>(cues: &'a mut [Cue], id: &CueId) -> Option<&'a mut Cue> {
    for c in cues.iter_mut() {
        if &c.id == id {
            return Some(c);
        }
        if let Some(found) = find_cue_mut(&mut c.children, id) {
            return Some(found);
        }
    }
    None
}

/// Removes a cue anywhere in a tree; returns it with its former parent id and index.
pub fn remove_cue(cues: &mut Vec<Cue>, id: &CueId) -> Option<(Option<CueId>, usize, Cue)> {
    if let Some(pos) = cues.iter().position(|c| &c.id == id) {
        return Some((None, pos, cues.remove(pos)));
    }
    for c in cues.iter_mut() {
        let parent = c.id.clone();
        if let Some((p, i, cue)) = remove_cue(&mut c.children, id) {
            return Some((p.or(Some(parent)), i, cue));
        }
    }
    None
}

/// CUE-04: a number strictly between `prev` and `next` without renumbering others.
///
/// Numbers are compared as decimal values; non-numeric numbers fall back to `prev` + `.1`.
pub fn number_between(prev: Option<&str>, next: Option<&str>) -> String {
    let p = prev.and_then(|s| s.parse::<f64>().ok());
    let n = next.and_then(|s| s.parse::<f64>().ok());
    match (p, n) {
        (None, None) => "1".to_owned(),
        (Some(p), None) => format_number(p.floor() + 1.0),
        (None, Some(_)) => number_between(Some("0"), next),
        (Some(p), Some(n)) if n > p => {
            // Prefer the shortest decimal strictly between p and n.
            for decimals in 0..6 {
                let step = 10f64.powi(-decimals);
                let candidate = ((p / step).floor() + 1.0) * step;
                if candidate < n - 1e-9 && candidate > p + 1e-9 {
                    return format_number(candidate);
                }
            }
            format_number((p + n) / 2.0)
        }
        (Some(p), Some(_)) => format_number(p + 0.1),
    }
}

fn format_number(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_owned()
}

/// A command bound to a cue trigger (TRG-02). Kept here to avoid a cycle with `command`.
pub type TriggerCommand = CommandPayload;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cue_04_number_between() {
        assert_eq!(number_between(Some("1"), Some("2")), "1.1");
        assert_eq!(number_between(None, Some("2")), "1");
        assert_eq!(number_between(None, Some("1")), "0.1");
        assert_eq!(number_between(Some("1"), Some("3")), "2");
        assert_eq!(number_between(Some("1.5"), Some("2")), "1.6");
        assert_eq!(number_between(Some("3"), None), "4");
        assert_eq!(number_between(None, None), "1");
        let n = number_between(Some("1.1"), Some("1.2"));
        let v: f64 = n.parse().unwrap();
        assert!(v > 1.1 && v < 1.2, "{n}");
    }

    #[test]
    fn unknown_trigger_preserved() {
        let t: Trigger = serde_json::from_str(r#"{"kind":"dmx","universe":1}"#).unwrap();
        assert!(matches!(t, Trigger::Unknown(_)));
        let back = serde_json::to_value(&t).unwrap();
        assert_eq!(back["universe"], 1);
    }

    #[test]
    fn remove_nested_cue() {
        let mut g = Cue::new(kinds::GROUP, "g");
        let child = Cue::new(kinds::WAIT, "w");
        let cid = child.id.clone();
        g.children.push(child);
        let gid = g.id.clone();
        let mut list = vec![g];
        let (parent, idx, cue) = remove_cue(&mut list, &cid).unwrap();
        assert_eq!(parent, Some(gid));
        assert_eq!(idx, 0);
        assert_eq!(cue.name, "w");
    }
}

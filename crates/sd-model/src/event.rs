//! Events published by the core (ARC-14). High-frequency telemetry (meters, positions,
//! preview frames) does **not** go here — see `sd-core::telemetry`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::AppMode;
use crate::cue::CueState;
use crate::entities::RunMode;
use crate::ids::*;

/// Revisions for the still in the operator's NOW pane and the deck used for navigation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocEdition {
    /// Next advances to the replacement at this position when the live slide was deleted.
    #[serde(default)]
    pub next_at_cursor: bool,
    pub shown: String,
    pub shown_page: u32,
    pub ready: String,
    pub loading: bool,
}

/// Which part of the document changed. Enough for UI models to refresh selectively.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "scope", content = "id", rename_all = "snake_case")]
pub enum DocChange {
    Project,
    Library(Option<AssetId>),
    Buses,
    Player(PlayerId),
    Players,
    Outputs,
    Screen(ScreenId),
    Screens,
    Sequence(SequenceId),
    Sequences,
    Timeline(crate::timeline::TimelineId),
    Timelines,
    Mappings,
    Plugins,
    /// Whole document replaced (open, undo across many scopes).
    All,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AlertLevel {
    Info,
    Warning,
    Error,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Alert {
    pub level: AlertLevel,
    /// Stable machine code, e.g. `audio.device_lost`.
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub hint: String,
    /// Subsystem or plugin id that raised it.
    #[serde(default)]
    pub source: String,
}

impl Alert {
    pub fn new(
        level: AlertLevel,
        code: &str,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            level,
            code: code.to_owned(),
            message: message.into(),
            hint: hint.into(),
            source: String::new(),
        }
    }
    pub fn with_source(mut self, s: &str) -> Self {
        self.source = s.to_owned();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceStatus {
    Ok,
    Missing,
    Fallback,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuntimeEvent {
    CueState {
        cue: CueId,
        state: CueState,
    },
    Standby {
        sequence: SequenceId,
        cue: Option<CueId>,
    },
    /// The Cue List GO acts on (`transport.list`); `None` when the project has none.
    ActiveCueList {
        sequence: Option<SequenceId>,
    },
    RunMode {
        mode: RunMode,
    },
    AppMode {
        mode: AppMode,
    },
    GlobalPause {
        paused: bool,
    },
    Panic {
        hard: bool,
    },
    PlayerTrack {
        player: PlayerId,
        playlist: Option<PlaylistId>,
        item: Option<PlaylistItemId>,
        playing: bool,
    },
    PlayerQueue {
        player: PlayerId,
        queue: Vec<PlaylistItemId>,
    },
    DocPage {
        #[serde(default)]
        edition: DocEdition,
        target: String,
        asset: Option<AssetId>,
        page: u32,
        total: u32,
        black: bool,
        white: bool,
    },
    OutputStatus {
        output: OutputId,
        status: DeviceStatus,
    },
    ScreenState {
        screen: ScreenId,
        blackout: bool,
        freeze: bool,
        test_pattern: bool,
    },
    UndoState {
        can_undo: bool,
        can_redo: bool,
        undo_label: Option<String>,
        redo_label: Option<String>,
    },
    Saved {
        dirty: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    DocumentChanged {
        changes: Vec<DocChange>,
    },
    RuntimeChanged(RuntimeEvent),
    JobProgress {
        job: JobId,
        label: String,
        /// 0.0 ..= 1.0, or negative if indeterminate.
        progress: f32,
        done: bool,
        error: Option<String>,
    },
    Alert(Alert),
}

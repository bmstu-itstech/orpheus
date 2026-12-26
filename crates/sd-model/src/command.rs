//! Commands — the single entry point for every state change (ARC-10, ARC-11, P-4).
//!
//! The JSON form is `{"kind": "<domain>.<verb>", ...fields}`; the same shape is used by OSC
//! (after address translation), HTTP `POST /api/v1/commands`, mappings and plugins.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cue::Cue;
use crate::entities::*;
use crate::ids::*;
use crate::time::TimeUs;

/// Who issued a command (ARC-10).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum CommandSource {
    #[default]
    Ui,
    Osc,
    Midi,
    Http,
    Script,
    Plugin(String),
    Internal,
}

impl fmt::Display for CommandSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ui => f.write_str("ui"),
            Self::Osc => f.write_str("osc"),
            Self::Midi => f.write_str("midi"),
            Self::Http => f.write_str("http"),
            Self::Script => f.write_str("script"),
            Self::Plugin(id) => write!(f, "plugin:{id}"),
            Self::Internal => f.write_str("internal"),
        }
    }
}

impl std::str::FromStr for CommandSource {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "ui" => Self::Ui,
            "osc" => Self::Osc,
            "midi" => Self::Midi,
            "http" => Self::Http,
            "script" => Self::Script,
            "internal" => Self::Internal,
            other => match other.strip_prefix("plugin:") {
                Some(id) if !id.is_empty() => Self::Plugin(id.to_owned()),
                _ => return Err(format!("unknown command source `{other}`")),
            },
        })
    }
}

impl Serialize for CommandSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for CommandSource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}
impl JsonSchema for CommandSource {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "CommandSource".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": "^(ui|osc|midi|http|script|internal|plugin:.+)$"
        })
    }
}

/// A command envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Command {
    #[serde(default)]
    pub id: CommandId,
    #[serde(default)]
    pub source: CommandSource,
    /// Issue time, µs on the core's monotonic clock (0 if unknown).
    #[serde(default)]
    pub ts: TimeUs,
    pub payload: CommandPayload,
}

impl Command {
    pub fn new(source: CommandSource, payload: CommandPayload) -> Self {
        Self {
            id: CommandId::new(),
            source,
            ts: TimeUs::ZERO,
            payload,
        }
    }
    pub fn ui(payload: CommandPayload) -> Self {
        Self::new(CommandSource::Ui, payload)
    }
}

/// ARC-11 classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommandClass {
    /// Changes the project document; undoable; blocked in Show mode by default.
    Edit,
    /// Controls playback; not undoable; must complete in ≤ 1 ms.
    Runtime,
    /// Undo / redo and similar bookkeeping.
    Meta,
}

/// Reference to a cue by id or by number (CTL-11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CueRef {
    Id { id: CueId },
    Number { number: String },
}

impl CueRef {
    pub fn id(id: CueId) -> Self {
        Self::Id { id }
    }
    pub fn number(n: &str) -> Self {
        Self::Number {
            number: n.to_owned(),
        }
    }
}

/// App-level mode (SAFE-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppMode {
    #[default]
    Edit,
    Show,
}

/// Test signal for "check output" (AUD-65).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TestSignal {
    #[default]
    Sine,
    PinkNoise,
}

/// All commands. Field names are part of the public API (OSC, HTTP, plugins) — changes need a
/// new `api_version` major (PLG-20).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind")]
pub enum CommandPayload {
    // ─── meta ───
    #[serde(rename = "edit.undo")]
    Undo,
    #[serde(rename = "edit.redo")]
    Redo,

    // ─── edit: project ───
    #[serde(rename = "project.rename")]
    ProjectRename { name: String },
    #[serde(rename = "project.settings")]
    ProjectSettingsSet { settings: ProjectSettings },
    /// Several edits as one undo step (ARC-17).
    #[serde(rename = "edit.batch")]
    Batch {
        label: String,
        commands: Vec<CommandPayload>,
    },

    // ─── edit: library ───
    #[serde(rename = "asset.add")]
    AssetAdd { asset: Asset },
    #[serde(rename = "asset.update")]
    AssetUpdate { asset: Asset },
    #[serde(rename = "asset.remove")]
    AssetRemove { id: AssetId },

    // ─── edit: buses / players / playlists ───
    #[serde(rename = "bus.add")]
    BusAdd { bus: Bus },
    #[serde(rename = "bus.update")]
    BusUpdate { bus: Bus },
    #[serde(rename = "bus.remove")]
    BusRemove { id: BusId },
    #[serde(rename = "player.add")]
    PlayerAdd { player: Player },
    #[serde(rename = "player.update")]
    PlayerUpdate { player: Player },
    #[serde(rename = "player.remove")]
    PlayerRemove { id: PlayerId },
    #[serde(rename = "playlist.add")]
    PlaylistAdd {
        player: PlayerId,
        playlist: Playlist,
        index: Option<usize>,
    },
    /// Replaces playlist metadata (name, mode, crossfade, …); `items` are ignored.
    #[serde(rename = "playlist.update")]
    PlaylistUpdate {
        player: PlayerId,
        playlist: Playlist,
    },
    #[serde(rename = "playlist.remove")]
    PlaylistRemove { player: PlayerId, id: PlaylistId },
    /// Move an existing tab before another one, or to the end.
    #[serde(rename = "playlist.move")]
    PlaylistMove {
        player: PlayerId,
        id: PlaylistId,
        before: Option<PlaylistId>,
    },
    #[serde(rename = "playlist.items.insert")]
    PlaylistItemsInsert {
        player: PlayerId,
        playlist: PlaylistId,
        index: Option<usize>,
        items: Vec<PlaylistItem>,
    },
    #[serde(rename = "playlist.items.remove")]
    PlaylistItemsRemove {
        player: PlayerId,
        playlist: PlaylistId,
        ids: Vec<PlaylistItemId>,
    },
    /// Move items (possibly to another playlist of the same player).
    #[serde(rename = "playlist.items.move")]
    PlaylistItemsMove {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort_mode: Option<PlaylistSort>,
        player: PlayerId,
        ids: Vec<PlaylistItemId>,
        to_playlist: PlaylistId,
        index: Option<usize>,
    },
    #[serde(rename = "playlist.item.update")]
    PlaylistItemUpdate {
        player: PlayerId,
        playlist: PlaylistId,
        item: PlaylistItem,
    },

    // ─── edit: outputs / screens ───
    #[serde(rename = "output.add")]
    OutputAdd { output: Output },
    #[serde(rename = "output.update")]
    OutputUpdate { output: Output },
    #[serde(rename = "output.remove")]
    OutputRemove { id: OutputId },
    #[serde(rename = "screen.add")]
    ScreenAdd { screen: Screen },
    #[serde(rename = "screen.update")]
    ScreenUpdate { screen: Screen },
    #[serde(rename = "screen.remove")]
    ScreenRemove { id: ScreenId },

    // ─── edit: sequences / cues ───
    #[serde(rename = "sequence.add")]
    SequenceAdd { sequence: crate::cue::Sequence },
    #[serde(rename = "sequence.rename")]
    SequenceRename { id: SequenceId, name: String },
    #[serde(rename = "sequence.remove")]
    SequenceRemove { id: SequenceId },
    /// Reorder: move the sequence to `index` among all sequences (UI tab order).
    #[serde(rename = "sequence.move")]
    SequenceMove { id: SequenceId, index: usize },
    #[serde(rename = "cue.insert")]
    CueInsert {
        sequence: SequenceId,
        parent: Option<CueId>,
        index: Option<usize>,
        cue: Cue,
    },
    /// Replaces a cue's fields; its existing `children` are kept.
    #[serde(rename = "cue.update")]
    CueUpdate { sequence: SequenceId, cue: Cue },
    #[serde(rename = "cue.remove")]
    CueRemove { sequence: SequenceId, id: CueId },
    #[serde(rename = "cue.move")]
    CueMove {
        sequence: SequenceId,
        id: CueId,
        parent: Option<CueId>,
        index: usize,
    },

    // ─── edit: mappings / plugins ───
    #[serde(rename = "mapping.add")]
    MappingAdd { mapping: Mapping },
    #[serde(rename = "mapping.remove")]
    MappingRemove { id: MappingId },
    /// Replace the mapping with the same id (CTL-42).
    #[serde(rename = "mapping.update")]
    MappingUpdate { mapping: Mapping },
    #[serde(rename = "plugin.set")]
    PluginSet { plugin: PluginRef },
    #[serde(rename = "plugin.remove")]
    PluginRemove { id: String },
    #[serde(rename = "plugin.settings")]
    PluginSettingsSet {
        id: String,
        value: serde_json::Value,
    },

    // ─── runtime: transport / show ───
    #[serde(rename = "transport.go")]
    Go,
    #[serde(rename = "transport.pause")]
    PauseAll,
    #[serde(rename = "transport.resume")]
    ResumeAll,
    #[serde(rename = "transport.stop")]
    StopAll { fade_us: Option<TimeUs> },
    #[serde(rename = "transport.panic")]
    Panic {
        #[serde(default)]
        hard: bool,
    },
    #[serde(rename = "transport.next")]
    StandbyNext,
    #[serde(rename = "transport.prev")]
    StandbyPrev,
    #[serde(rename = "transport.standby")]
    SetStandby {
        sequence: Option<SequenceId>,
        cue: CueRef,
    },
    /// Make a Cue List the active one: GO / next / prev act on it (runtime, not saved).
    #[serde(rename = "transport.list")]
    SetActiveCueList { sequence: SequenceId },
    #[serde(rename = "show.mode")]
    SetRunMode { mode: RunMode },
    #[serde(rename = "app.mode")]
    SetAppMode { mode: AppMode },

    // ─── runtime: cues ───
    #[serde(rename = "cue.start")]
    CueStart { cue: CueRef },
    #[serde(rename = "cue.stop")]
    CueStop {
        cue: CueRef,
        fade_us: Option<TimeUs>,
        #[serde(default)]
        hard: bool,
    },
    #[serde(rename = "cue.pause")]
    CuePause { cue: CueRef },
    #[serde(rename = "cue.resume")]
    CueResume { cue: CueRef },
    #[serde(rename = "cue.arm")]
    CueArm { cue: CueRef },
    #[serde(rename = "cue.disarm")]
    CueDisarm { cue: CueRef },
    /// Jump with chase (RUN-06).
    #[serde(rename = "cue.goto")]
    CueGoto { cue: CueRef },

    // ─── runtime: board (BRD-*) ───
    #[serde(rename = "board.column.launch")]
    BoardColumnLaunch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<SequenceId>,
        column: usize,
    },

    // ─── runtime: player ───
    #[serde(rename = "player.play")]
    PlayerPlay {
        target: String,
        playlist: Option<String>,
        item: Option<PlaylistItemId>,
    },
    #[serde(rename = "player.pause")]
    PlayerPause {
        target: String,
        fade_us: Option<TimeUs>,
    },
    #[serde(rename = "player.resume")]
    PlayerResume { target: String },
    #[serde(rename = "player.stop")]
    PlayerStop {
        target: String,
        fade_us: Option<TimeUs>,
        #[serde(default)]
        hard: bool,
    },
    #[serde(rename = "player.next")]
    PlayerNext {
        target: String,
        mode: Option<SwitchMode>,
    },
    #[serde(rename = "player.prev")]
    PlayerPrev {
        target: String,
        mode: Option<SwitchMode>,
    },
    #[serde(rename = "player.seek")]
    PlayerSeek { target: String, position_us: TimeUs },
    #[serde(rename = "player.mode")]
    PlayerMode {
        target: String,
        playlist: Option<String>,
        mode: PlaylistMode,
    },
    #[serde(rename = "player.queue.add")]
    QueueAdd {
        target: String,
        item: PlaylistItemId,
        /// `true` = play next (front), `false` = append.
        #[serde(default)]
        next: bool,
    },
    #[serde(rename = "player.queue.remove")]
    QueueRemove { target: String, index: usize },
    /// Insert one drop in source order. No index means append to the current tail.
    #[serde(rename = "player.queue.insert")]
    QueueInsert {
        target: String,
        items: Vec<PlaylistItemId>,
        index: Option<usize>,
    },
    #[serde(rename = "player.queue.move")]
    QueueMove {
        target: String,
        from: usize,
        to: usize,
    },
    #[serde(rename = "player.queue.clear")]
    QueueClear { target: String },
    #[serde(rename = "player.stop_after_current")]
    StopAfterCurrent { target: String, enabled: bool },

    // ─── runtime: buses ───
    #[serde(rename = "bus.gain")]
    BusGain {
        target: String,
        db: f32,
        ramp_us: Option<TimeUs>,
    },
    #[serde(rename = "bus.mute")]
    BusMute { target: String, on: bool },
    #[serde(rename = "bus.solo")]
    BusSolo { target: String, on: bool },
    #[serde(rename = "bus.test_signal")]
    BusTestSignal {
        target: String,
        on: bool,
        #[serde(default)]
        signal: TestSignal,
    },

    // ─── runtime: screens ───
    #[serde(rename = "screen.blackout")]
    ScreenBlackout {
        target: String,
        on: bool,
        fade_us: Option<TimeUs>,
    },
    #[serde(rename = "screen.freeze")]
    ScreenFreeze { target: String, on: bool },
    #[serde(rename = "screen.test_pattern")]
    ScreenTestPattern { target: String, on: bool },
    #[serde(rename = "layer.opacity")]
    LayerOpacity {
        screen: String,
        layer: String,
        value: f32,
        fade_us: Option<TimeUs>,
    },

    // ─── runtime: media on layers (VID-11/12/14, Screens workspace) ───
    // `screen` = screen id / name / slug; `layer` = layer id, name or 1-based number.
    /// Show an asset on a layer now (same engine path as a `media` cue).
    #[serde(rename = "layer.play")]
    LayerPlay {
        screen: String,
        layer: String,
        asset: AssetId,
        #[serde(default, rename = "loop")]
        looping: bool,
        /// Dissolve duration; `None`/0 = cut.
        fade_us: Option<TimeUs>,
    },
    #[serde(rename = "layer.pause")]
    LayerPause { screen: String, layer: String },
    #[serde(rename = "layer.resume")]
    LayerResume { screen: String, layer: String },
    /// Clear the layer (fade out when `fade_us` > 0).
    #[serde(rename = "layer.clear")]
    LayerClear {
        screen: String,
        layer: String,
        fade_us: Option<TimeUs>,
    },
    #[serde(rename = "layer.seek")]
    LayerSeek {
        screen: String,
        layer: String,
        position_us: TimeUs,
    },
    /// Loop the video on the layer (on) or let it end (off).
    #[serde(rename = "layer.loop")]
    LayerLoop {
        screen: String,
        layer: String,
        on: bool,
    },
    /// Start a quiz timer countdown on a layer.
    #[serde(rename = "layer.timer")]
    LayerTimer {
        screen: String,
        layer: String,
        duration_sec: u32,
    },

    // ─── runtime: documents (DOC-12) — target `presenter` = document under control ───
    #[serde(rename = "doc.next")]
    DocNext { target: String },
    #[serde(rename = "doc.reload")]
    DocReload { target: String },
    #[serde(rename = "doc.prev")]
    DocPrev { target: String },
    #[serde(rename = "doc.first")]
    DocFirst { target: String },
    #[serde(rename = "doc.last")]
    DocLast { target: String },
    #[serde(rename = "doc.goto")]
    DocGoto { target: String, page: u32 },
    #[serde(rename = "doc.black")]
    DocBlack { target: String, on: Option<bool> },
    #[serde(rename = "doc.white")]
    DocWhite { target: String, on: Option<bool> },

    // ─── extension point: named actions from ActionRegistry (TRG-02, plugins) ───
    #[serde(rename = "action")]
    Action {
        name: String,
        #[serde(default)]
        args: serde_json::Value,
    },

    // ─── timelines (TL-*): `timeline.*` kinds, defined in `crate::timeline` ───
    #[serde(untagged)]
    TimelineEdit(crate::timeline::TimelineEdit),
    #[serde(untagged)]
    TimelineRuntime(crate::timeline::TimelineRuntime),
}

impl CommandPayload {
    pub fn class(&self) -> CommandClass {
        use CommandPayload::*;
        match self {
            Undo | Redo => CommandClass::Meta,
            ProjectRename { .. }
            | ProjectSettingsSet { .. }
            | Batch { .. }
            | AssetAdd { .. }
            | AssetUpdate { .. }
            | AssetRemove { .. }
            | BusAdd { .. }
            | BusUpdate { .. }
            | BusRemove { .. }
            | PlayerAdd { .. }
            | PlayerUpdate { .. }
            | PlayerRemove { .. }
            | PlaylistAdd { .. }
            | PlaylistUpdate { .. }
            | PlaylistRemove { .. }
            | PlaylistMove { .. }
            | PlaylistItemsInsert { .. }
            | PlaylistItemsRemove { .. }
            | PlaylistItemsMove { .. }
            | PlaylistItemUpdate { .. }
            | OutputAdd { .. }
            | OutputUpdate { .. }
            | OutputRemove { .. }
            | ScreenAdd { .. }
            | ScreenUpdate { .. }
            | ScreenRemove { .. }
            | SequenceAdd { .. }
            | SequenceRename { .. }
            | SequenceRemove { .. }
            | SequenceMove { .. }
            | CueInsert { .. }
            | CueUpdate { .. }
            | CueRemove { .. }
            | CueMove { .. }
            | MappingAdd { .. }
            | MappingRemove { .. }
            | MappingUpdate { .. }
            | PluginSet { .. }
            | PluginRemove { .. }
            | PluginSettingsSet { .. }
            | TimelineEdit(_) => CommandClass::Edit,
            _ => CommandClass::Runtime,
        }
    }

    /// The `kind` string, e.g. `"transport.go"`.
    pub fn kind(&self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_owned))
            .unwrap_or_default()
    }

    /// Commands that stay allowed in Show mode although they are `Edit` (SAFE-01).
    pub fn allowed_in_show(&self) -> bool {
        match self.class() {
            CommandClass::Runtime => true,
            CommandClass::Meta => false,
            CommandClass::Edit => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_10_command_json_shape() {
        let c = Command::new(CommandSource::Plugin("org.x".into()), CommandPayload::Go);
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["source"], "plugin:org.x");
        assert_eq!(v["payload"]["kind"], "transport.go");
        let back: Command = serde_json::from_value(v).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn arc_11_classification() {
        assert_eq!(CommandPayload::Go.class(), CommandClass::Runtime);
        assert_eq!(
            CommandPayload::ProjectRename { name: "x".into() }.class(),
            CommandClass::Edit
        );
        assert_eq!(CommandPayload::Undo.class(), CommandClass::Meta);
    }

    #[test]
    fn appendix_a4_mapping_commands_parse() {
        let v: CommandPayload =
            serde_json::from_str(r#"{"kind":"doc.next","target":"presenter"}"#).unwrap();
        assert_eq!(
            v,
            CommandPayload::DocNext {
                target: "presenter".into()
            }
        );
        let v: CommandPayload = serde_json::from_str(r#"{"kind":"transport.panic"}"#).unwrap();
        assert_eq!(v, CommandPayload::Panic { hard: false });
        let v: CommandPayload =
            serde_json::from_str(r#"{"kind":"cue.start","cue":{"number":"12"}}"#).unwrap();
        assert_eq!(
            v,
            CommandPayload::CueStart {
                cue: CueRef::number("12")
            }
        );
    }

    #[test]
    fn vid_11_layer_runtime_commands_parse() {
        let v: CommandPayload = serde_json::from_str(
            r#"{"kind":"layer.play","screen":"Main","layer":"2","asset":"a1","loop":true}"#,
        )
        .unwrap();
        assert_eq!(
            v,
            CommandPayload::LayerPlay {
                screen: "Main".into(),
                layer: "2".into(),
                asset: AssetId::from_raw("a1"),
                looping: true,
                fade_us: None,
            }
        );
        assert_eq!(v.class(), CommandClass::Runtime);
        assert!(v.allowed_in_show());
        let v: CommandPayload = serde_json::from_str(
            r#"{"kind":"layer.seek","screen":"s","layer":"l","position_us":5}"#,
        )
        .unwrap();
        assert_eq!(v.kind(), "layer.seek");
    }

    #[test]
    fn kind_string() {
        assert_eq!(CommandPayload::StandbyNext.kind(), "transport.next");
    }

    #[test]
    fn source_parse() {
        assert!("plugin:".parse::<CommandSource>().is_err());
        assert_eq!("osc".parse::<CommandSource>().unwrap(), CommandSource::Osc);
    }
}

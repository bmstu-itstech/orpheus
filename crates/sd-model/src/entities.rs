//! Project entities (§10.1). Every struct keeps unknown fields in `extra` (DAT-04).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Extra;
use crate::command::CommandPayload;
use crate::ids::*;
use crate::time::TimeUs;

fn is_false(b: &bool) -> bool {
    !*b
}
fn yes() -> bool {
    true
}
fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}
fn is_zero_time(t: &TimeUs) -> bool {
    *t == TimeUs::ZERO
}

// ───────────────────────────── Project ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub schema_version: u32,
    pub id: ProjectId,
    pub name: String,
    /// RFC 3339 UTC timestamp.
    pub created: String,
    pub app_version: String,
    #[serde(default)]
    pub plugins: Vec<PluginRef>,
    #[serde(default)]
    pub settings: ProjectSettings,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Project {
    pub fn new(name: impl Into<String>, created: impl Into<String>, app_version: &str) -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            id: ProjectId::new(),
            name: name.into(),
            created: created.into(),
            app_version: app_version.to_owned(),
            plugins: Vec::new(),
            settings: ProjectSettings::default(),
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunMode {
    /// RUN-01: only manual triggers fire.
    Manual,
    /// RUN-02: auto-continue/follow active, stops at holds.
    #[default]
    SemiAuto,
    /// RUN-03: runs to the end without intervention.
    Auto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectSettings {
    /// CUE-05 / VID-30: how many upcoming cues are armed automatically.
    #[serde(default = "default_arm_lookahead")]
    pub arm_lookahead: u32,
    /// AUD-23: default fade for Pause/Stop/Next.
    #[serde(default = "default_fade_us")]
    pub default_fade_us: TimeUs,
    #[serde(default)]
    pub run_mode: RunMode,
    /// DOC-32: clicker debounce window.
    #[serde(default = "default_debounce_us")]
    pub clicker_debounce_us: TimeUs,
    /// SAFE-02: panic hold duration.
    #[serde(default = "default_panic_hold_us")]
    pub panic_hold_us: TimeUs,
    #[serde(flatten)]
    pub extra: Extra,
}

fn default_arm_lookahead() -> u32 {
    3
}
fn default_fade_us() -> TimeUs {
    TimeUs::from_millis(1_500)
}
fn default_debounce_us() -> TimeUs {
    TimeUs::from_millis(150)
}
fn default_panic_hold_us() -> TimeUs {
    TimeUs::from_millis(500)
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            arm_lookahead: default_arm_lookahead(),
            default_fade_us: default_fade_us(),
            run_mode: RunMode::default(),
            clicker_debounce_us: default_debounce_us(),
            panic_hold_us: default_panic_hold_us(),
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PluginRef {
    pub id: String,
    #[serde(default = "any_version")]
    pub version_req: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub config: serde_json::Value,
    /// PLG-01: capabilities the user approved for this project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub granted: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn any_version() -> String {
    "*".to_owned()
}

// ───────────────────────────── Library ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Audio,
    Video,
    Image,
    Pdf,
    Pptx,
    Other,
}

impl AssetKind {
    /// Guess from a file extension (case-insensitive).
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "mp3" | "m4a" | "aac" | "flac" | "wav" | "ogg" | "oga" | "opus" | "aif" | "aiff"
            | "wma" | "alac" => Self::Audio,
            "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "mxf" => Self::Video,
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "apng" | "tif" | "tiff" => {
                Self::Image
            }
            "pdf" => Self::Pdf,
            "pptx" | "ppt" | "odp" => Self::Pptx,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Library {
    #[serde(default)]
    pub assets: Vec<Asset>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Library {
    pub fn get(&self, id: &AssetId) -> Option<&Asset> {
        self.assets.iter().find(|a| &a.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Asset {
    pub id: AssetId,
    pub kind: AssetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub media_ref: MediaRef,
    #[serde(default)]
    pub probe: Probe,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Asset {
    /// Display name: explicit name or the file name of `path_rel`.
    pub fn display_name(&self) -> &str {
        if let Some(n) = &self.name {
            return n;
        }
        self.media_ref
            .path_rel
            .rsplit('/')
            .next()
            .unwrap_or(&self.media_ref.path_rel)
    }
}

/// Reference to a media file (DAT-05/06). `path_rel` always uses forward slashes and is either
/// relative to the project folder or starts with `{MEDIA}/`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct MediaRef {
    pub path_rel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_abs_hint: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

pub const MEDIA_ROOT_PREFIX: &str = "{MEDIA}/";

/// Result of probing a media file. All fields optional; unknown ones kept in `extra`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Probe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_us: Option<TimeUs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    /// AUD-42: integrated loudness, if analysed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lufs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_gain_db: Option<f64>,
    #[serde(flatten)]
    pub extra: Extra,
}

// ───────────────────────────── Audio ─────────────────────────────

/// Fade / crossfade curve (AUD-32). Shared by audio engine, fade cues and transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    Linear,
    #[default]
    EqualPower,
    SCurve,
    Log,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Buses {
    #[serde(default)]
    pub buses: Vec<Bus>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Buses {
    pub const YM_PLUGIN: &'static str = "org.orpheus.yandex-music";
    pub const MASTER: &'static str = "Master";
    pub const PRESENTATION: &'static str = "Presentation";
    pub fn ensure_presentation(&mut self) {
        if self
            .buses
            .iter()
            .any(|b| b.parent.is_some() && b.name.eq_ignore_ascii_case(Self::PRESENTATION))
        {
            return;
        }
        if let Some(master) = self.master() {
            let mut strip = Bus::new(Self::PRESENTATION, Some(master.id.clone()));
            let mut key = "orpheus-presentation".to_string();
            while self.buses.iter().any(|b| b.id.as_str() == key) {
                key.push('_');
            }
            strip.id = BusId::from_raw(key);
            self.buses.push(strip);
        }
    }

    /// Dedicated music and presentation strips feed Master.
    pub fn default_set() -> Self {
        let master = Bus::new(Self::MASTER, None);
        let parent = Some(master.id.clone());
        let mut buses = vec![master];
        for n in ["Music", Self::PRESENTATION] {
            buses.push(Bus::new(n, parent.clone()));
        }
        Self {
            buses,
            extra: Extra::new(),
        }
    }
    pub fn master(&self) -> Option<&Bus> {
        self.buses.iter().find(|b| b.parent.is_none())
    }
    pub fn by_name_or_id(&self, key: &str) -> Option<&Bus> {
        self.buses.iter().find(|b| {
            b.id.as_str() == key || b.name.eq_ignore_ascii_case(key) || slug(&b.name) == key
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bus {
    pub id: BusId,
    pub name: String,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub gain_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub mute: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    /// AUD-44: 10 band gains (dB), 31 Hz … 16 kHz. Empty = flat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub eq: Vec<f32>,
    /// AUD-36: bus ducking triggered by another bus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ducking: Option<DuckingSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limiter: Option<LimiterSettings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<AudioRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<BusId>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Bus {
    pub fn new(name: &str, parent: Option<BusId>) -> Self {
        let limiter = parent.is_none().then(LimiterSettings::default);
        Self {
            id: BusId::new(),
            name: name.to_owned(),
            gain_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            eq: Vec::new(),
            ducking: None,
            limiter,
            route: None,
            parent,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DuckingSettings {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Bus id of the trigger bus (e.g. speech bus).
    pub source: BusId,
    /// Threshold in dBFS (-60..0) above which ducking triggers.
    #[serde(default = "default_ducking_threshold")]
    pub threshold_db: f32,
    /// Reduction depth in dB (-60..0).
    #[serde(default = "default_ducking_reduction")]
    pub reduction_db: f32,
    /// Attack time in ms.
    #[serde(default = "default_ducking_attack")]
    pub attack_ms: f32,
    /// Release time in ms.
    #[serde(default = "default_ducking_release")]
    pub release_ms: f32,
}

fn default_ducking_threshold() -> f32 {
    -24.0
}
fn default_ducking_reduction() -> f32 {
    -12.0
}
fn default_ducking_attack() -> f32 {
    50.0
}
fn default_ducking_release() -> f32 {
    500.0
}

impl Default for DuckingSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            source: BusId::new(),
            threshold_db: default_ducking_threshold(),
            reduction_db: default_ducking_reduction(),
            attack_ms: default_ducking_attack(),
            release_ms: default_ducking_release(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LimiterSettings {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "default_ceiling")]
    pub ceiling_db: f32,
    #[serde(default = "default_lookahead_us")]
    pub lookahead_us: TimeUs,
    #[serde(default = "default_release_us")]
    pub release_us: TimeUs,
}

fn default_ceiling() -> f32 {
    -1.0
}
fn default_lookahead_us() -> TimeUs {
    TimeUs::from_millis(5)
}
fn default_release_us() -> TimeUs {
    TimeUs::from_millis(100)
}

impl Default for LimiterSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            ceiling_db: default_ceiling(),
            lookahead_us: default_lookahead_us(),
            release_us: default_release_us(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioRoute {
    /// Audio output id (see `outputs.json`).
    pub output: OutputId,
    /// First channel (0-based) of the stereo pair on that device (AUD-64).
    #[serde(default)]
    pub first_channel: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistMode {
    #[default]
    Sequential,
    RepeatOne,
    RepeatAll,
    Shuffle,
}

/// AUD-22: what happens when the end of a playlist is reached.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EndAction {
    #[default]
    Stop,
    NextPlaylist,
    Repeat,
    Cue {
        cue: CueId,
    },
}

/// AUD-33: how manual track switches sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchMode {
    Cut,
    FadeThenNext,
    #[default]
    Crossfade,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlayerSettings {
    #[serde(default = "default_fade_us")]
    pub fade_us: TimeUs,
    #[serde(default)]
    pub switch_mode: SwitchMode,
    #[serde(default)]
    pub fade_in_us: TimeUs,
    #[serde(default)]
    pub fade_out_us: TimeUs,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for PlayerSettings {
    fn default() -> Self {
        Self {
            fade_us: default_fade_us(),
            switch_mode: SwitchMode::default(),
            fade_in_us: TimeUs::ZERO,
            fade_out_us: TimeUs::ZERO,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    /// Bus id (or name for hand-written projects).
    pub bus: String,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_playlist: Option<PlaylistId>,
    /// AUD-14: persisted queue (items referenced by playlist item id).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<PlaylistItemId>,
    #[serde(default)]
    pub settings: PlayerSettings,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Player {
    pub fn new(name: &str, bus: &str) -> Self {
        Self {
            id: PlayerId::new(),
            name: name.to_owned(),
            bus: bus.to_owned(),
            playlists: Vec::new(),
            active_playlist: None,
            queue: Vec::new(),
            settings: PlayerSettings::default(),
            extra: Extra::new(),
        }
    }
    pub fn playlist(&self, key: &str) -> Option<&Playlist> {
        self.playlists
            .iter()
            .find(|p| p.id.as_str() == key || p.name == key || slug(&p.name) == key)
    }
    pub fn find_item(&self, id: &PlaylistItemId) -> Option<(&Playlist, &PlaylistItem)> {
        self.playlists
            .iter()
            .find_map(|p| p.items.iter().find(|i| &i.id == id).map(|i| (p, i)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum PlaylistSort {
    FileAsc,
    FileDesc,
    TitleAsc,
    TitleDesc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Playlist {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_mode: Option<PlaylistSort>,
    pub id: PlaylistId,
    pub name: String,
    #[serde(default)]
    pub items: Vec<PlaylistItem>,
    #[serde(default)]
    pub mode: PlaylistMode,
    #[serde(default)]
    pub end_action: EndAction,
    /// AUD-31: crossfade length; 0 = gapless.
    #[serde(default)]
    pub crossfade_us: TimeUs,
    #[serde(default)]
    pub crossfade_curve: Curve,
    /// AUD-34: silence between tracks.
    #[serde(default, skip_serializing_if = "is_zero_time")]
    pub gap_us: TimeUs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_us: Option<TimeUs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_us: Option<TimeUs>,
    /// AUD-16
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Playlist {
    pub fn new(name: &str) -> Self {
        Self {
            id: PlaylistId::new(),
            sort_mode: None,
            name: name.to_owned(),
            items: Vec::new(),
            mode: PlaylistMode::default(),
            end_action: EndAction::default(),
            crossfade_us: TimeUs::ZERO,
            crossfade_curve: Curve::EqualPower,
            gap_us: TimeUs::ZERO,
            fade_in_us: None,
            fade_out_us: None,
            locked: false,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    pub name: String,
    pub at_us: TimeUs,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaylistItem {
    pub id: PlaylistItemId,
    pub asset: AssetId,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub gain_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_time")]
    pub start_us: TimeUs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_us: Option<TimeUs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_us: Option<TimeUs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_us: Option<TimeUs>,
    /// AUD-19: stop after this track.
    #[serde(default, skip_serializing_if = "is_false")]
    pub stop_after: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl PlaylistItem {
    pub fn new(asset: AssetId) -> Self {
        Self {
            id: PlaylistItemId::new(),
            asset,
            gain_db: 0.0,
            start_us: TimeUs::ZERO,
            end_us: None,
            fade_in_us: None,
            fade_out_us: None,
            stop_after: false,
            markers: Vec::new(),
            extra: Extra::new(),
        }
    }
}

// ───────────────────────────── Outputs & screens ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    Display,
    Audio,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Outputs {
    #[serde(default)]
    pub outputs: Vec<Output>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Output {
    pub id: OutputId,
    pub kind: OutputKind,
    /// Platform device identifier (monitor name+position / audio device name). Empty = default.
    #[serde(default)]
    pub device_id: String,
    pub name: String,
    /// CLK-04 latency compensation.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub latency_ms: f32,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// AUD-62: fall back to the system default device if this one disappears.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fallback_to_default: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const UNIT: Self = Self {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    #[default]
    Fit,
    Fill,
    Stretch,
    Original,
}

/// VID-04: Screen → Output with source/destination rectangles (normalised 0..1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenMapping {
    pub output: OutputId,
    #[serde(default = "unit_rect")]
    pub src: Rect,
    #[serde(default = "unit_rect")]
    pub dst: Rect,
    #[serde(default)]
    pub fit: FitMode,
    /// VID-08 (P2): corner-pin / mesh warp data, opaque for now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp: Option<serde_json::Value>,
}

fn unit_rect() -> Rect {
    Rect::UNIT
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Screen {
    pub id: ScreenId,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// `#rrggbb`
    #[serde(default = "black")]
    pub background: String,
    #[serde(default)]
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub mappings: Vec<ScreenMapping>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn black() -> String {
    "#000000".to_owned()
}

impl Screen {
    pub fn new(name: &str, width: u32, height: u32, fps: u32) -> Self {
        Self {
            id: ScreenId::new(),
            name: name.to_owned(),
            width,
            height,
            fps,
            background: black(),
            layers: Vec::new(),
            mappings: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// Where each layer of `self` ended up in `new` (matched by layer id): `moves[i]` is the
    /// new index of old layer `i`, `None` if it was removed. Used to keep runtime content on
    /// its layer when layers are reordered or removed (VID-10).
    pub fn layer_moves(&self, new: &Screen) -> Vec<Option<usize>> {
        self.layers
            .iter()
            .map(|l| new.layers.iter().position(|n| n.id == l.id))
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transform {
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default = "one")]
    pub scale_x: f32,
    #[serde(default = "one")]
    pub scale_y: f32,
    #[serde(default)]
    pub rotation_deg: f32,
    #[serde(default = "half")]
    pub anchor_x: f32,
    #[serde(default = "half")]
    pub anchor_y: f32,
    #[serde(default)]
    pub fit: FitMode,
}

fn one() -> f32 {
    1.0
}
fn half() -> f32 {
    0.5
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            anchor_x: 0.5,
            anchor_y: 0.5,
            fit: FitMode::Fit,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    #[serde(default)]
    pub blend: BlendMode,
    #[serde(default = "one")]
    pub opacity: f32,
    #[serde(default)]
    pub transform: Transform,
    /// VID-16: does not follow Board columns.
    #[serde(default, skip_serializing_if = "is_false")]
    pub independent: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Layer {
    pub fn new(name: &str) -> Self {
        Self {
            id: LayerId::new(),
            name: name.to_owned(),
            blend: BlendMode::Normal,
            opacity: 1.0,
            transform: Transform::default(),
            independent: false,
            extra: Extra::new(),
        }
    }
}

// ───────────────────────────── Control mappings ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Mappings {
    #[serde(default)]
    pub mappings: Vec<Mapping>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Where an input comes from (TRG-01, CTL-20, CTL-40).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControlSource {
    Key {
        key: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        modifiers: Vec<String>,
    },
    Midi {
        #[serde(rename = "type")]
        msg: MidiMessageKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        controller: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        program: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
    },
    Osc {
        address: String,
    },
    Http {
        path: String,
    },
    /// Not assigned yet (templates: "learn" fills it). Never matches any input.
    #[serde(rename = "none")]
    Unassigned,
}

impl ControlSource {
    pub fn is_unassigned(&self) -> bool {
        matches!(self, Self::Unassigned)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MidiMessageKind {
    NoteOn,
    NoteOff,
    ControlChange,
    ProgramChange,
    /// 14-bit pitch bend (motorised faders); value 0…16383. Matched by channel only.
    PitchBend,
}

/// How a trigger mapping reacts to its input (CTL-42). Ignored for value mappings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerMode {
    /// Fire the command on press (Note On, CC rising through 64, Program Change).
    #[default]
    Press,
    /// On/off commands (mute, blackout, pause…): each press flips the state.
    Toggle,
    /// On/off commands: on while held, off on release (Note Off / CC below 64).
    Momentary,
}

impl TriggerMode {
    fn is_press(&self) -> bool {
        *self == Self::Press
    }
}

/// How an incoming CC / pitch-bend value is read (CTL-43).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValueEncoding {
    /// 0…127 (CC, velocity) or 0…16383 (pitch bend).
    #[default]
    Absolute,
    /// Endless encoder, two's complement: 1…63 = +n, 65…127 = −(128 − n).
    RelativeTwos,
    /// Endless encoder, binary offset: 64 = no change, 65 = +1, 63 = −1.
    RelativeOffset,
    /// Endless encoder, sign bit: 1…63 = +n, 65…127 = −(n − 64).
    RelativeSign,
}

impl ValueEncoding {
    fn is_absolute(&self) -> bool {
        *self == Self::Absolute
    }
}

fn one_f32() -> f32 {
    1.0
}
fn is_one_f32(v: &f32) -> bool {
    *v == 1.0
}

/// Continuous ("fader") mapping (CTL-43): the input value drives the value of the mapping's
/// command (`bus.gain` → volume along the mixer fader law, `layer.opacity` → opacity).
/// `min` / `max` are positions of the target's travel, `0.0…1.0` (fader position for
/// volume — the same travel as the on-screen mixer fader; opacity for layers).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ValueParams {
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub min: f32,
    #[serde(default = "one_f32", skip_serializing_if = "is_one_f32")]
    pub max: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub invert: bool,
    /// Soft takeover: ignore the control until it reaches the current value of the target
    /// (no jumps when the target was changed elsewhere).
    #[serde(default, skip_serializing_if = "is_false")]
    pub pickup: bool,
    #[serde(default, skip_serializing_if = "ValueEncoding::is_absolute")]
    pub encoding: ValueEncoding,
}

impl Default for ValueParams {
    fn default() -> Self {
        Self {
            min: 0.0,
            max: 1.0,
            invert: false,
            pickup: false,
            encoding: ValueEncoding::Absolute,
        }
    }
}

/// CTL-40 contexts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingContext {
    #[default]
    Global,
    CueList,
    Presenter,
    Player,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Mapping {
    pub id: MappingId,
    pub source: ControlSource,
    #[serde(default)]
    pub context: MappingContext,
    /// What to run. For value mappings this is the *target* (its value field is replaced by
    /// the control's value).
    pub command: Box<CommandPayload>,
    /// User label (optional).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "TriggerMode::is_press")]
    pub mode: TriggerMode,
    /// `Some` = continuous (fader / knob) mapping (CTL-43).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<ValueParams>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Mapping {
    /// A trigger mapping (press, no label).
    pub fn new(
        id: MappingId,
        source: ControlSource,
        context: MappingContext,
        command: CommandPayload,
    ) -> Self {
        Self {
            id,
            source,
            context,
            command: Box::new(command),
            name: String::new(),
            mode: TriggerMode::Press,
            value: None,
            extra: Extra::new(),
        }
    }
}

/// Slug used for OSC/HTTP addressing: lowercase latin letters, digits and dashes.
pub fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vid_10_layer_moves_follow_ids() {
        let mut a = Screen::new("S", 10, 10, 30);
        a.layers = vec![Layer::new("A"), Layer::new("B"), Layer::new("C")];
        let mut b = a.clone();
        b.layers.rotate_left(1); // B C A
        b.layers.remove(0); // C A
        assert_eq!(a.layer_moves(&b), vec![Some(1), None, Some(0)]);
        assert_eq!(a.layer_moves(&a), vec![Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn ctl_43_old_mappings_load_and_new_fields_roundtrip() {
        // A mappings.json written before value mappings existed.
        let old = r#"{"mappings":[{"id":"m1","source":{"kind":"midi","type":"note_on","channel":1,"note":60},"command":{"kind":"transport.go"}}]}"#;
        let m: Mappings = serde_json::from_str(old).unwrap();
        let m1 = &m.mappings[0];
        assert_eq!(m1.mode, TriggerMode::Press);
        assert_eq!(m1.value, None);
        assert!(m1.name.is_empty());
        // The new defaults are not written back.
        let back = serde_json::to_value(&m).unwrap();
        for k in ["name", "mode", "value"] {
            assert!(back["mappings"][0].get(k).is_none(), "{k}");
        }

        let mut v = Mapping::new(
            MappingId::from_raw("f1"),
            ControlSource::Midi {
                msg: MidiMessageKind::PitchBend,
                channel: Some(1),
                note: None,
                controller: None,
                program: None,
                device: None,
            },
            MappingContext::Global,
            CommandPayload::BusGain {
                target: "music".into(),
                db: 0.0,
                ramp_us: None,
            },
        );
        v.name = "Fader 1".into();
        v.value = Some(ValueParams {
            min: 0.1,
            invert: true,
            pickup: true,
            encoding: ValueEncoding::RelativeTwos,
            ..ValueParams::default()
        });
        let j = serde_json::to_value(&v).unwrap();
        assert_eq!(j["source"]["type"], "pitch_bend");
        assert_eq!(j["value"]["encoding"], "relative_twos");
        assert!(j["value"].get("max").is_none(), "default max not written");
        let back: Mapping = serde_json::from_value(j).unwrap();
        assert_eq!(back, v);
        assert_eq!(back.value.unwrap().max, 1.0);

        let mut t = Mapping::new(
            MappingId::from_raw("t"),
            ControlSource::Unassigned,
            MappingContext::CueList,
            CommandPayload::Go,
        );
        t.mode = TriggerMode::Toggle;
        let j = serde_json::to_value(&t).unwrap();
        assert_eq!(j["source"]["kind"], "none");
        assert_eq!(j["mode"], "toggle");
        assert_eq!(serde_json::from_value::<Mapping>(j).unwrap(), t);
    }

    #[test]
    fn slug_basic() {
        assert_eq!(slug("Music Bus #2"), "music-bus-2");
        assert_eq!(slug("  SFX  "), "sfx");
    }

    #[test]
    fn dat_04_unknown_fields_are_preserved() {
        let json = r#"{"id":"b","name":"Music","future_field":{"x":1}}"#;
        let bus: Bus = serde_json::from_str(json).unwrap();
        assert!(bus.extra.contains_key("future_field"));
        let out = serde_json::to_value(&bus).unwrap();
        assert_eq!(out["future_field"]["x"], 1);
    }

    #[test]
    fn default_buses_have_master_with_limiter() {
        let b = Buses::default_set();
        let m = b.master().unwrap();
        assert_eq!(m.name, "Master");
        assert!(
            m.limiter.as_ref().is_some_and(|l| l.enabled),
            "AUD-41 limiter on by default"
        );
        assert_eq!(b.buses.len(), 3);
        assert_eq!(
            b.by_name_or_id(Buses::PRESENTATION)
                .unwrap()
                .parent
                .as_ref(),
            Some(&m.id)
        );
        assert!(b.by_name_or_id("music").is_some());
    }

    #[test]
    fn asset_kind_from_extension() {
        assert_eq!(AssetKind::from_extension("FLAC"), AssetKind::Audio);
        assert_eq!(AssetKind::from_extension("mov"), AssetKind::Video);
        assert_eq!(AssetKind::from_extension("pptx"), AssetKind::Pptx);
    }
}

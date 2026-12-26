//! Engine interfaces (§8.8 rule 3). `sd-engine` (Show Runner) drives media exclusively through
//! these traits; `sd-audio`, `sd-video` and `sd-docs` implement them; tests use fakes.
//!
//! All calls are **non-blocking** and must return quickly (ARC-12: runtime command ≤ 1 ms).
//! Anything slow (opening decoders, converting PPTX) happens inside the engine on its own
//! threads; completion is reported through `poll()`.

use std::path::PathBuf;
use std::sync::Arc;

use sd_model::TimeUs;
use sd_model::command::TestSignal;
use sd_model::entities::{BlendMode, Buses, Curve, FitMode, Outputs, Screen, Transform};
use sd_model::event::DeviceStatus;
use sd_model::ids::{AssetId, BusId, OutputId, ScreenId};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EngineError {
    #[error("file not found: {0}")]
    NotFound(PathBuf),
    #[error("unsupported media: {0}")]
    Unsupported(String),
    #[error("decode error: {0}")]
    Decode(String),
    #[error("device error: {0}")]
    Device(String),
    #[error("unknown handle")]
    UnknownHandle,
    #[error("limit reached: {0}")]
    Limit(String),
    #[error("{0}")]
    Other(String),
}

/// A fade/ramp description.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    pub duration: TimeUs,
    pub curve: Curve,
}

impl Ramp {
    pub const INSTANT: Self = Self {
        duration: TimeUs::ZERO,
        curve: Curve::Linear,
    };
    pub fn new(duration: TimeUs, curve: Curve) -> Self {
        Self { duration, curve }
    }
    pub fn linear(duration: TimeUs) -> Self {
        Self {
            duration,
            curve: Curve::Linear,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopMode {
    #[default]
    Once,
    Forever,
    Times(u32),
}

// ───────────────────────────── Audio ─────────────────────────────

/// Opaque voice handle, unique for the engine lifetime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VoiceId(pub u64);

/// Everything needed to play one file instance (§11.1 "Voice").
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceSpec {
    pub path: PathBuf,
    pub bus: BusId,
    pub gain_db: f32,
    /// Trim start (also the arm/preload point).
    pub start: TimeUs,
    /// Trim end; `None` = end of file.
    pub end: Option<TimeUs>,
    pub fade_in: Ramp,
    /// Automatic fade-out before `end` (playlist item fade_out).
    pub fade_out: Ramp,
    pub looping: LoopMode,
    /// Start at this master-clock time (sample accurate, CLK-03); `None` = as soon as possible.
    pub at: Option<TimeUs>,
    /// Keep the voice locked to the master clock (video sound, VID-40): when its data is not
    /// ready at `at` (or right after a seek), the late part is skipped instead of starting
    /// late, so the sound stays where the picture is. `false` (default) = start late, never
    /// skip audio (gapless playlists, AUD-31).
    pub clock_locked: bool,
}

impl VoiceSpec {
    pub fn new(path: impl Into<PathBuf>, bus: BusId) -> Self {
        Self {
            path: path.into(),
            bus,
            gain_db: 0.0,
            start: TimeUs::ZERO,
            end: None,
            fade_in: Ramp::INSTANT,
            fade_out: Ramp::INSTANT,
            looping: LoopMode::Once,
            at: None,
            clock_locked: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AudioEvent {
    /// The voice reached its end (or finished its fade-out stop) and was released.
    VoiceFinished(VoiceId),
    VoiceFailed(VoiceId, String),
    /// Preload of `path` completed (P-5 / CUE-05).
    Preloaded {
        path: PathBuf,
        ok: bool,
        error: Option<String>,
    },
    Device {
        output: Option<OutputId>,
        status: DeviceStatus,
        message: String,
    },
    Xrun {
        count: u64,
    },
    VoiceLimit {
        stolen: VoiceId,
    },
}

/// AUD-* engine. Implemented by `sd-audio`.
pub trait AudioEngine: Send {
    /// (Re)build the bus graph and device routing. Called on start and when buses/outputs
    /// change. Must not interrupt voices on unchanged buses.
    fn configure(&mut self, buses: &Buses, outputs: &Outputs) -> Result<(), EngineError>;
    /// Prepare a file for instant start: open decoder, buffer the first seconds (RT-03).
    fn preload(&mut self, spec: &VoiceSpec) -> Result<(), EngineError>;
    /// Drop a preload if unused.
    fn unload(&mut self, path: &std::path::Path);
    fn start(&mut self, spec: VoiceSpec) -> Result<VoiceId, EngineError>;
    /// Stop with a fade (`Ramp::INSTANT` = hard stop, still with a 5 ms anti-click micro fade).
    fn stop(&mut self, voice: VoiceId, fade: Ramp);
    fn pause(&mut self, voice: VoiceId, fade: Ramp);
    fn resume(&mut self, voice: VoiceId, fade: Ramp);
    /// Seek within the voice (micro-fade, AUD-23).
    fn seek(&mut self, voice: VoiceId, position: TimeUs);
    fn set_voice_gain(&mut self, voice: VoiceId, gain_db: f32, ramp: Ramp);
    fn set_bus_gain(&mut self, bus: &BusId, gain_db: f32, ramp: Ramp);
    fn set_bus_mute(&mut self, bus: &BusId, mute: bool);
    fn set_bus_solo(&mut self, bus: &BusId, solo: bool);
    fn test_signal(&mut self, bus: &BusId, signal: Option<TestSignal>);
    /// Playback position of a voice (relative to file start), if alive.
    fn position(&self, voice: VoiceId) -> Option<TimeUs>;
    /// The reported position still belongs to the source before a transport change.
    fn position_pending(&self, _voice: VoiceId) -> bool {
        false
    }
    /// Duration of the file behind the voice, if known.
    fn duration(&self, voice: VoiceId) -> Option<TimeUs>;
    fn is_alive(&self, voice: VoiceId) -> bool;
    /// Drain engine events. Called by the runner every tick.
    fn poll(&mut self) -> Vec<AudioEvent>;
    /// Master clock in µs (CLK-02). Monotonic.
    fn clock(&self) -> TimeUs;
}

// ───────────────────────────── Video ─────────────────────────────

/// A layer on a screen.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LayerSlot {
    pub screen: ScreenId,
    /// Layer index (0 = bottom) — stable within a screen.
    pub layer: usize,
}

/// An RGBA8 raster (premultiplied = false), e.g. a rendered PDF page.
#[derive(Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

impl std::fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RgbaImage({}x{})", self.width, self.height)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnEnd {
    #[default]
    Hold,
    Clear,
    FadeOut,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LayerContent {
    Video {
        path: PathBuf,
        in_point: TimeUs,
        out_point: Option<TimeUs>,
        looping: LoopMode,
        on_end: OnEnd,
        volume_db: f32,
        mute: bool,
    },
    Image {
        path: PathBuf,
    },
    Raster {
        image: RgbaImage,
        key: String,
    },
    /// `#rrggbb` or `#rrggbbaa`
    Color {
        rgba: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Transition {
    #[default]
    Cut,
    Dissolve(Ramp),
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerProps {
    pub opacity: f32,
    pub blend: BlendMode,
    pub transform: Transform,
    pub fit: FitMode,
}

impl Default for LayerProps {
    fn default() -> Self {
        Self {
            opacity: 1.0,
            blend: BlendMode::Normal,
            transform: Transform::default(),
            fit: FitMode::Fit,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum VideoEvent {
    /// Content on the slot finished (non-looping video reached its out point).
    ContentFinished {
        slot: LayerSlot,
    },
    ContentFailed {
        slot: LayerSlot,
        error: String,
    },
    Prepared {
        slot: LayerSlot,
        ok: bool,
    },
    Output {
        output: OutputId,
        status: DeviceStatus,
        message: String,
    },
    DroppedFrames {
        output: OutputId,
        total: u64,
    },
}

/// VID-* engine. Implemented by `sd-video`.
pub trait VideoEngine: Send {
    fn configure(&mut self, screens: &[Arc<Screen>], outputs: &Outputs) -> Result<(), EngineError>;
    /// Arm: decode and upload the first frame without showing it (VID-30).
    fn prepare(&mut self, slot: &LayerSlot, content: &LayerContent) -> Result<(), EngineError>;
    fn show(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        transition: Transition,
    ) -> Result<(), EngineError>;
    /// Like [`show`](Self::show), but playback of the new content is anchored `start_in`
    /// after this call (CLK-03: the runner plans "start at T", the engine translates T into
    /// its own clock). Content that becomes ready later than that starts at the position it
    /// should have reached, so it stays in sync with sound scheduled for the same T (VID-40).
    /// Default: plain `show` (no anchoring).
    fn show_at(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        transition: Transition,
        start_in: TimeUs,
    ) -> Result<(), EngineError> {
        let _ = start_in;
        self.show(slot, content, transition)
    }
    fn clear(&mut self, slot: &LayerSlot, transition: Transition);
    fn pause(&mut self, slot: &LayerSlot);
    fn resume(&mut self, slot: &LayerSlot);
    fn set_props(&mut self, slot: &LayerSlot, props: &LayerProps, ramp: Ramp);
    fn set_opacity(&mut self, slot: &LayerSlot, opacity: f32, ramp: Ramp);
    fn set_volume(&mut self, slot: &LayerSlot, volume_db: f32, ramp: Ramp);
    fn blackout(&mut self, screen: &ScreenId, on: bool, ramp: Ramp);
    fn freeze(&mut self, screen: &ScreenId, on: bool);
    fn test_pattern(&mut self, screen: &ScreenId, on: bool);
    fn position(&self, slot: &LayerSlot) -> Option<TimeUs>;
    /// Seek the current content of the slot to a media position (VID-14, Screens transport).
    /// Default: unsupported, ignored.
    fn seek(&mut self, _slot: &LayerSlot, _position: TimeUs) {}
    /// Duration of the current content of the slot, if known (default: unknown).
    fn duration(&self, _slot: &LayerSlot) -> Option<TimeUs> {
        None
    }
    fn poll(&mut self) -> Vec<VideoEvent>;
}

// ───────────────────────────── Documents ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct DocInfo {
    /// Persistent PowerPoint slide IDs in visible/exported order (empty if unavailable).
    pub slide_ids: Vec<u32>,
    pub pages: u32,
    /// Page sizes in points (w, h), one per page (DOC-11: mixed aspect ratios).
    pub page_sizes: Vec<(f32, f32)>,
    /// Speaker notes per page (DOC-21); empty strings when absent.
    pub notes: Vec<String>,
    /// Non-fatal warnings to show the operator (DOC-06/07).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DocEvent {
    /// Static PDF pages are available; embedded media is still being prepared.
    StillsReady {
        asset: AssetId,
        info: DocInfo,
    },
    Reloaded {
        asset: AssetId,
        previous_ids: Vec<u32>,
        info: DocInfo,
    },
    /// Document became ready (after PPTX conversion etc.).
    Opened {
        asset: AssetId,
        info: DocInfo,
    },
    Failed {
        asset: AssetId,
        error: String,
        hint: String,
    },
    /// Background conversion progress 0..1.
    Progress {
        asset: AssetId,
        progress: f32,
    },
    PageReady {
        asset: AssetId,
        page: u32,
    },
}

/// DOC-* engine. Implemented by `sd-docs`. Pages are 1-based.
pub trait DocumentEngine: Send {
    fn reload(&mut self, _asset: &AssetId, _path: &std::path::Path) -> Result<(), EngineError> {
        Err(EngineError::Unsupported("presentation reload".into()))
    }
    fn revision(&self, _asset: &AssetId) -> Option<String> {
        None
    }
    /// Start opening (PDF: fast; PPTX: background conversion). Result via `poll()`; returns
    /// `Some(info)` immediately if cached.
    fn open(
        &mut self,
        asset: &AssetId,
        path: &std::path::Path,
    ) -> Result<Option<DocInfo>, EngineError>;
    fn close(&mut self, asset: &AssetId);
    fn info(&self, asset: &AssetId) -> Option<DocInfo>;
    /// Prepared audience movie for an embedded-media slide; previews remain still.
    /// The flag means repeat (GIF-only slide).
    fn page_movie(&self, _asset: &AssetId, _page: u32) -> Option<(PathBuf, bool)> {
        None
    }
    /// Render (or fetch from cache) a page fitted inside `max_w × max_h` pixels.
    fn render_page(
        &mut self,
        asset: &AssetId,
        page: u32,
        max_w: u32,
        max_h: u32,
    ) -> Result<RgbaImage, EngineError>;
    /// Hint: render these pages in the background (DOC-10 ±3 prefetch).
    fn prefetch(&mut self, asset: &AssetId, pages: &[u32], max_w: u32, max_h: u32);
    fn poll(&mut self) -> Vec<DocEvent>;
}

// ───────────────────────────── Plugin cues ─────────────────────────────

/// Asynchronous state of a plugin-provided cue (PLG-23).
#[derive(Debug, Clone, PartialEq)]
pub enum PluginCueEvent {
    Running(sd_model::ids::CueId),
    Finished(sd_model::ids::CueId),
    Failed(sd_model::ids::CueId, String),
    Progress(sd_model::ids::CueId, f32),
}

/// Executes cues of kinds contributed by plugins (§15.6). Implemented in the app by an
/// adapter over `sd-plugin-host`. All calls are non-blocking.
pub trait PluginCueEngine: Send + Sync {
    fn handles(&self, kind: &str) -> bool;
    fn arm(
        &self,
        cue: &sd_model::ids::CueId,
        kind: &str,
        params: &serde_json::Value,
    ) -> Result<(), EngineError>;
    fn start(
        &self,
        cue: &sd_model::ids::CueId,
        kind: &str,
        params: &serde_json::Value,
        at: Option<TimeUs>,
    ) -> Result<(), EngineError>;
    fn stop(&self, cue: &sd_model::ids::CueId);
    fn pause(&self, cue: &sd_model::ids::CueId);
    fn resume(&self, cue: &sd_model::ids::CueId);
    fn poll(&self) -> Vec<PluginCueEvent>;
}

// ───────────────────────────── Video outputs (UI side) ─────────────────────────────

/// A finished frame for one output window (§12.2).
#[derive(Debug, Clone)]
pub struct OutputFrame {
    pub image: RgbaImage,
    pub screen: ScreenId,
    /// Frame number of the screen.
    pub seq: u64,
    /// Render clock time the frame was composed for.
    pub time: TimeUs,
}

/// Implemented by the window owner (UI). Called from render threads: must not block —
/// store the frame in a "latest wins" slot and request a repaint.
pub trait OutputSink: Send + Sync {
    fn present(&self, output: &OutputId, frame: OutputFrame);
}

/// Sink that drops everything (headless runs).
#[derive(Debug, Default, Clone, Copy)]
pub struct NullSink;

impl OutputSink for NullSink {
    fn present(&self, _output: &OutputId, _frame: OutputFrame) {}
}

/// UI-facing handle of the video engine: report monitors appearing/disappearing and window
/// sizes (VID-03/04), read downscaled previews (VID-06). Cloneable, thread-safe, non-blocking.
pub trait VideoOutputs: Send + Sync {
    fn set_output_present(&self, output: &OutputId, present: bool, message: &str);
    fn set_output_size(&self, output: &OutputId, width: u32, height: u32);
    /// Latest downscaled preview of a screen.
    fn preview(&self, screen: &ScreenId) -> Option<RgbaImage>;
}

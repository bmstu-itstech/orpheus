//! Things the UI needs from crates it must not depend on (§8.8): storage, engines, io-control,
//! plugin host. `sd-app` implements [`UiServices`] and injects it through
//! [`crate::UiContext`]. Every method may block (file I/O, probing, rendering): the UI calls
//! them only from background threads, never from the Qt thread (UI-01).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use sd_core::engines::RgbaImage;
use sd_model::CommandPayload;
use sd_model::entities::{Asset, ControlSource, MappingContext};
use sd_model::ids::AssetId;

/// A physical display as seen by Qt (for the pre-show checklist, PRE-03).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplayFact {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

/// One pre-show checklist line (§14.8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckRow {
    pub id: String,
    /// `ok` | `warning` | `error`
    pub status: String,
    pub title: String,
    pub detail: String,
    pub fix: Option<String>,
}

/// Plugins window row (PLG-30).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: String,
    /// `active` | `disabled` | `loading` | `failed` | `incompatible` | `missing` | `needs_approval`
    pub state: String,
    pub detail: String,
    pub enabled: bool,
    pub requested: Vec<String>,
    pub granted: Vec<String>,
    /// PLG-03 etc.
    pub warnings: Vec<String>,
}

/// Application settings editable in the Settings dialog.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiSettings {
    #[serde(default)]
    pub poppler_path: String,
    /// `ru` | `en` | empty = follow the OS.
    pub language: String,
    /// Output device name; empty = system default.
    pub audio_device: String,
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// Path to `soffice`; empty = auto-detect.
    pub libreoffice_path: String,
}

/// App-level MIDI settings as edited in the MIDI controllers dialog (CTL-44).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSettingsUi {
    pub enabled: bool,
    /// Input ports to listen to; empty = all.
    pub devices: Vec<String>,
    /// Channels 1…16; empty = all.
    pub channels: Vec<u8>,
    /// Feedback output port; empty = off.
    pub feedback_output: String,
}

impl Default for MidiSettingsUi {
    fn default() -> Self {
        Self {
            enabled: true,
            devices: Vec::new(),
            channels: Vec::new(),
            feedback_output: String::new(),
        }
    }
}

/// A MIDI input port and whether Orpheus listens to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MidiPortRow {
    pub name: String,
    /// Connected right now (hot-plug).
    pub connected: bool,
    /// Passes the device filter.
    pub enabled: bool,
}

/// One received MIDI message (monitor).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MidiMonitorRow {
    pub seq: u64,
    pub device: String,
    pub channel: u8,
    /// `note_on` | `note_off` | `control_change` | `program_change` | `pitch_bend`
    #[serde(rename = "type")]
    pub kind: String,
    pub number: u8,
    pub value: u16,
    /// Mapping id it triggered, `learn`, or empty.
    pub mapping: String,
    pub age_ms: u64,
}

/// Last input of a mapping (activity column).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MidiActivityRow {
    pub id: String,
    pub value: u16,
    pub age_ms: u64,
    /// Soft takeover is waiting for the control.
    pub waiting: bool,
}

/// Everything the MIDI controllers dialog shows about the MIDI subsystem.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MidiStatus {
    pub settings: MidiSettingsUi,
    /// The MIDI surface runs (OS MIDI available).
    pub running: bool,
    /// Last error (subsystem unavailable, port failed…); empty = none.
    pub error: String,
    /// Inputs connected right now (always filled).
    pub connected: Vec<String>,
    /// `inputs` / `outputs` were enumerated in this answer.
    pub ports: bool,
    /// Input ports (only filled when ports were asked for).
    pub inputs: Vec<MidiPortRow>,
    pub outputs: Vec<String>,
    pub monitor: Vec<MidiMonitorRow>,
    pub activity: Vec<MidiActivityRow>,
    pub received: u64,
    pub errors: u64,
}

/// Page count and speaker notes of a document (DOC-21).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocSummary {
    pub handle: String,
    pub source: String,
    pub pages: u32,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

/// Unsaved work from a previous session (NFR-06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoveryInfo {
    pub message: String,
}

/// A named action from the `ActionRegistry` (command palette, §17.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionRow {
    pub id: String,
    pub title: String,
}

/// A recently opened project (File → Open recent, welcome screen).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecentProject {
    pub path: String,
    pub name: String,
    /// The folder still looks like a project.
    pub exists: bool,
}

/// What the first-run wizard reports about LibreOffice (UI-13, DOC-02).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LibreOfficeInfo {
    pub found: bool,
    /// Version line, or why it was not found.
    pub detail: String,
}

/// App-level services that work without an open project: the first-run wizard (UI-13), the
/// welcome screen and File → New / Open / Recent. Implemented by `sd-app`; every method may
/// block and is called from background threads only.
pub trait ShellServices: Send + Sync {
    fn settings(&self) -> UiSettings;
    fn set_settings(&self, settings: UiSettings) -> Result<(), String>;
    fn audio_devices(&self) -> Vec<String>;
    /// Play a ~1 s test tone on `device` (empty = system default).
    fn test_tone(&self, device: &str) -> Result<(), String>;
    /// Look for LibreOffice (`path` empty = auto-detect).
    fn libreoffice(&self, path: &str) -> LibreOfficeInfo;
    /// Which PDF renderer draws PDF/PPTX pages: PDFium, or the poppler CLI fallback (About,
    /// diagnostics). `found = false` → `detail` says why none is available.
    fn pdf_renderer(&self) -> LibreOfficeInfo {
        LibreOfficeInfo::default()
    }
    fn recent_projects(&self) -> Vec<RecentProject>;
    /// Validate a folder picked in "Open…"; returns the project folder.
    fn check_project(&self, path: &Path) -> Result<PathBuf, String>;
    /// Create an empty project (`.sdshow` is appended when missing); returns its folder.
    fn create_project(&self, path: &Path) -> Result<PathBuf, String>;
    /// Create the demo project (or reuse an existing one); returns its folder.
    fn create_demo(&self) -> Result<PathBuf, String>;
    /// Where new projects go by default (the save dialog starts there).
    fn projects_folder(&self) -> PathBuf;
    /// The wizard was completed or skipped: do not show it again.
    fn set_first_run_done(&self) -> Result<(), String>;
}

pub trait UiServices: Send + Sync {
    fn music_downloads(&self) -> Vec<serde_json::Value> {
        vec![]
    }
    fn import_yandex_many(&self, links: &[String]) -> Vec<Result<Asset, String>> {
        links.iter().map(|u| self.import_yandex(u)).collect()
    }
    fn music_catalog(&self, _: &str, _: &str, _: usize) -> Result<Vec<serde_json::Value>, String> {
        Err("Каталог недоступен".into())
    }
    fn music_prepare(&self, _: &str, _: &str, _: &str) -> Result<serde_json::Value, String> {
        Err("Плеер недоступен".into())
    }
    fn yandex_token(&self, _: String) {}
    fn import_yandex(&self, _: &str) -> Result<Asset, String> {
        Err("Яндекс Музыка недоступна".into())
    }
    fn phone_remote(&self, _player: &str, _stop: bool) -> serde_json::Value {
        serde_json::json!({"error":"Пульт недоступен"})
    }
    fn entry_enabled(&self) -> bool {
        false
    }
    fn reserve_audio_job(&self, _key: &str) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        Default::default()
    }
    fn analysis_job(
        &self,
        player: &str,
        item: &str,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> Vec<[u8; 3]> {
        self.highlights(player, item)
    }
    fn waveform_job(
        &self,
        player: &str,
        item: &str,
        _cancel: &std::sync::atomic::AtomicBool,
        preview: &mut dyn FnMut(Vec<u8>),
    ) -> Vec<u8> {
        self.waveform_progress(player, item, preview)
    }
    fn highlights_enabled(&self) -> bool {
        false
    }
    fn highlights(&self, _player: &str, _item: &str) -> Vec<[u8; 3]> {
        vec![]
    }
    /// Probe files and build library assets (kind by probe/extension). One result per path;
    /// `Err` carries a "what happened → what to do" message.
    fn import_files(&self, paths: &[PathBuf]) -> Vec<Result<Asset, String>>;
    /// Render a document page fitted into `max_px × max_px` (Presenter View, thumbnails).
    fn page_image(&self, asset: &AssetId, page: u32, max_px: u32) -> Option<RgbaImage>;
    /// Page count and notes of a document asset (may start a conversion; `None` until ready).
    fn doc_summary(&self, asset: &AssetId) -> Option<DocSummary>;
    fn waveform(&self, _player: &str, _item: &str) -> Vec<u8> {
        Vec::new()
    }
    fn waveform_progress(
        &self,
        player: &str,
        item: &str,
        _preview: &mut dyn FnMut(Vec<u8>),
    ) -> Vec<u8> {
        self.waveform(player, item)
    }
    /// Save the project (DAT-02); `Ok` carries a short status line.
    fn save(&self) -> Result<String, String>;
    /// Run the pre-show checklist with the displays Qt sees (in Qt's order, main display
    /// first); `windowed_outputs` = outputs are ordinary windows (`--windowed-outputs`).
    fn preshow(&self, displays: &[DisplayFact], windowed_outputs: bool) -> Vec<CheckRow>;
    fn plugins(&self) -> Vec<PluginRow>;
    fn audio_devices(&self) -> Vec<String>;
    fn settings(&self) -> UiSettings;
    fn set_settings(&self, settings: UiSettings) -> Result<(), String>;
    /// Key → command through project mappings + default profiles (CTL-40).
    fn resolve_key(
        &self,
        key: &str,
        modifiers: &[String],
        context: MappingContext,
    ) -> Option<CommandPayload>;
    /// Non-fatal warnings collected while opening the project.
    fn warnings(&self) -> Vec<String>;
    /// Unsaved work from a previous session that can be restored.
    fn recovery(&self) -> Option<RecoveryInfo>;
    /// Restore it (replaces the open document; marks it dirty).
    fn recover(&self) -> Result<(), String>;
    /// Named actions registered by built-ins and plugins (command palette).
    fn actions(&self) -> Vec<ActionRow> {
        Vec::new()
    }
    /// Embedded cover art of an audio file: `(mime type, bytes)` (player view).
    fn cover_art(&self, _player: &str, _item: &str) -> Option<(String, Vec<u8>)> {
        None
    }
    /// MIDI subsystem state (CTL-44); `ports` = also enumerate the OS ports (slower).
    fn midi_status(&self, _ports: bool) -> MidiStatus {
        MidiStatus {
            error: "MIDI is not available".into(),
            ..MidiStatus::default()
        }
    }
    /// Save the MIDI settings and apply them live (restarts the MIDI inputs).
    fn set_midi_settings(&self, _settings: MidiSettingsUi) -> Result<(), String> {
        Err("MIDI is not available".into())
    }
    /// Learn: the next MIDI control received (Note On, CC, Program Change, pitch bend);
    /// `None` after `timeout_ms` or when cancelled. Blocks.
    fn midi_learn(&self, _timeout_ms: u64) -> Option<ControlSource> {
        None
    }
    fn midi_cancel_learn(&self) {}
    /// Which panel has the user's attention: context-specific mappings of external surfaces
    /// (MIDI) follow it (CTL-40).
    fn set_control_context(&self, _context: MappingContext) {}
    /// Open the OS tool that pairs Bluetooth LE MIDI / network MIDI devices; `Ok` = a hint
    /// what to do there.
    fn open_midi_setup(&self) -> Result<String, String> {
        Err("not available".into())
    }
}

/// Inert implementation (tests, QML tooling).
#[derive(Debug, Default, Clone, Copy)]
pub struct NullServices;

impl UiServices for NullServices {
    fn import_files(&self, paths: &[PathBuf]) -> Vec<Result<Asset, String>> {
        paths
            .iter()
            .map(|_| Err("import is not available".to_owned()))
            .collect()
    }
    fn page_image(&self, _: &AssetId, _: u32, _: u32) -> Option<RgbaImage> {
        None
    }
    fn doc_summary(&self, _: &AssetId) -> Option<DocSummary> {
        None
    }
    fn save(&self) -> Result<String, String> {
        Err("saving is not available".to_owned())
    }
    fn preshow(&self, _: &[DisplayFact], _: bool) -> Vec<CheckRow> {
        Vec::new()
    }
    fn plugins(&self) -> Vec<PluginRow> {
        Vec::new()
    }
    fn audio_devices(&self) -> Vec<String> {
        Vec::new()
    }
    fn settings(&self) -> UiSettings {
        UiSettings::default()
    }
    fn set_settings(&self, _: UiSettings) -> Result<(), String> {
        Err("settings are not available".to_owned())
    }
    fn resolve_key(&self, _: &str, _: &[String], _: MappingContext) -> Option<CommandPayload> {
        None
    }
    fn warnings(&self) -> Vec<String> {
        Vec::new()
    }
    fn recovery(&self) -> Option<RecoveryInfo> {
        None
    }
    fn recover(&self) -> Result<(), String> {
        Err("nothing to recover".to_owned())
    }
}

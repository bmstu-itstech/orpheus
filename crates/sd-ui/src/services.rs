//! Things the UI needs from crates it must not depend on (§8.8): storage, engines, io-control,
//! plugin host. `sd-app` implements [`UiServices`] and injects it through
//! [`crate::UiContext`]. Every method may block (file I/O, probing, rendering): the UI calls
//! them only from background threads, never from the Qt thread (UI-01).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use sd_core::engines::RgbaImage;
use sd_model::CommandPayload;
use sd_model::entities::{Asset, MappingContext};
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
    /// `ru` | `en` | empty = follow the OS.
    pub language: String,
    /// Output device name; empty = system default.
    pub audio_device: String,
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// Path to `soffice`; empty = auto-detect.
    pub libreoffice_path: String,
}

/// Page count and speaker notes of a document (DOC-21).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DocSummary {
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
    /// Probe files and build library assets (kind by probe/extension). One result per path;
    /// `Err` carries a "what happened → what to do" message.
    fn import_files(&self, paths: &[PathBuf]) -> Vec<Result<Asset, String>>;
    /// Render a document page fitted into `max_px × max_px` (Presenter View, thumbnails).
    fn page_image(&self, asset: &AssetId, page: u32, max_px: u32) -> Option<RgbaImage>;
    /// Page count and notes of a document asset (may start a conversion; `None` until ready).
    fn doc_summary(&self, asset: &AssetId) -> Option<DocSummary>;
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

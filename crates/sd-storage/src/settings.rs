//! DAT-10: application settings — `settings.toml` in the OS configuration directory, separate
//! from projects (devices and paths differ per computer).
//!
//! | OS | path |
//! |---|---|
//! | Linux | `$XDG_CONFIG_HOME/orpheus/settings.toml` (`~/.config/orpheus/…`) |
//! | macOS | `~/Library/Application Support/org.orpheus-show.Orpheus/settings.toml` |
//! | Windows | `%APPDATA%\orpheus-show\Orpheus\config\settings.toml` |
//!
//! Missing file → defaults. Missing keys → defaults. Unknown keys are preserved on save
//! (settings written by a newer version survive).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cache::DEFAULT_CACHE_LIMIT;
use crate::error::{Result, StorageError};
use crate::fsutil::{read_optional, write_atomic};
use crate::media::MediaRoots;

pub const SETTINGS_FILE: &str = "settings.toml";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Output device name; `None` = system default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    pub sample_rate: u32,
    /// Frames per buffer.
    pub buffer_size: u32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            device: None,
            sample_rate: 48_000,
            buffer_size: 512,
        }
    }
}

/// MIDI controllers (CTL-20/22/44): app-level because devices differ per computer; the
/// mappings themselves live in the project (`mappings.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSettings {
    /// Listen to MIDI inputs while the UI runs.
    pub enabled: bool,
    /// Input ports to listen to (exact port names or case-insensitive substrings); empty = all.
    pub devices: Vec<String>,
    /// MIDI channels 1…16 to accept; empty = all.
    pub channels: Vec<u8>,
    /// Output port for value feedback (motorised faders / LED rings); `None` = off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback_output: Option<String>,
}

impl Default for MidiSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            devices: Vec::new(),
            channels: Vec::new(),
            feedback_output: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// UI language (`"ru"`, `"en"`); empty = follow the OS.
    pub language: String,
    /// Hotkey profile name (CTL-40).
    pub hotkey_profile: String,
    /// LibreOffice `soffice` binary (DOC-02); `None` = auto-detect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub libreoffice_path: Option<PathBuf>,
    /// Folder of poppler's `pdfinfo` / `pdftoppm` (fallback PDF renderer when PDFium is not
    /// available, ADR 0010); `None` = auto-detect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poppler_path: Option<PathBuf>,
    /// Extra plugin search folders.
    pub plugin_dirs: Vec<PathBuf>,
    /// DAT-05 media roots, searched in order for `{MEDIA}/…`.
    pub media_roots: Vec<PathBuf>,
    /// DAT-09 cache size limit in bytes.
    pub cache_limit_bytes: u64,
    /// Recently opened projects, most recent first (File → Open recent; the app reopens the
    /// first one when started without a project).
    pub recent_projects: Vec<PathBuf>,
    /// UI-13: the first-run wizard was completed or skipped.
    pub first_run_done: bool,
    pub audio: AudioSettings,
    pub midi: MidiSettings,
    /// Unknown keys (forward compatibility).
    #[serde(flatten)]
    pub extra: BTreeMap<String, toml::Value>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: String::new(),
            hotkey_profile: "default".into(),
            libreoffice_path: None,
            poppler_path: None,
            plugin_dirs: Vec::new(),
            media_roots: Vec::new(),
            cache_limit_bytes: DEFAULT_CACHE_LIMIT,
            recent_projects: Vec::new(),
            first_run_done: false,
            audio: AudioSettings::default(),
            midi: MidiSettings::default(),
            extra: BTreeMap::new(),
        }
    }
}

impl AppSettings {
    /// `<OS config dir>/settings.toml`, or `None` if the OS has no home directory.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(root) = std::env::var_os("ORPHEUS_PORTABLE_ROOT") {
            return Some(PathBuf::from(root).join("config").join(SETTINGS_FILE));
        }
        directories::ProjectDirs::from("org", "orpheus-show", "Orpheus")
            .map(|d| d.config_dir().join(SETTINGS_FILE))
    }

    /// OBS-01: the OS log directory — `~/Library/Logs/Orpheus` (macOS),
    /// `$XDG_STATE_HOME/orpheus/logs` (Linux), `%LOCALAPPDATA%\orpheus-show\Orpheus\data\logs`
    /// (Windows). `None` without a home directory.
    pub fn default_log_dir() -> Option<PathBuf> {
        if let Some(root) = std::env::var_os("ORPHEUS_PORTABLE_ROOT") {
            return Some(PathBuf::from(root).join("logs"));
        }
        if cfg!(target_os = "macos") {
            return directories::BaseDirs::new()
                .map(|b| b.home_dir().join("Library").join("Logs").join("Orpheus"));
        }
        directories::ProjectDirs::from("org", "orpheus-show", "Orpheus").map(|d| {
            d.state_dir()
                .unwrap_or_else(|| d.data_local_dir())
                .join("logs")
        })
    }

    /// Loads settings; a missing file yields defaults.
    pub fn load(path: &Path) -> Result<Self> {
        let Some(bytes) = read_optional(path)? else {
            return Ok(Self::default());
        };
        let text = String::from_utf8(bytes).map_err(|e| StorageError::Toml {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        toml::from_str(&text).map_err(|e| StorageError::Toml {
            path: path.to_path_buf(),
            message: e.to_string(),
        })
    }

    /// Like [`load`](Self::load), but a broken file yields defaults plus the error as a warning
    /// (the app must still start).
    pub fn load_or_default(path: &Path) -> (Self, Option<StorageError>) {
        match Self::load(path) {
            Ok(s) => (s, None),
            Err(e) => (Self::default(), Some(e)),
        }
    }

    /// Saves atomically (DAT-02), creating the config directory if needed.
    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| StorageError::Toml {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        write_atomic(path, text.as_bytes())
    }

    pub fn media_roots(&self) -> MediaRoots {
        MediaRoots::new(self.media_roots.iter().cloned())
    }

    /// Put `project` first in the recent list (no duplicates, at most [`MAX_RECENT`]).
    pub fn note_recent(&mut self, project: &Path) {
        self.recent_projects.retain(|p| p != project);
        self.recent_projects.insert(0, project.to_path_buf());
        self.recent_projects.truncate(MAX_RECENT);
    }
}

/// Length of the recent-projects list.
pub const MAX_RECENT: usize = 10;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dat_10_missing_file_gives_defaults() {
        let d = tempfile::tempdir().unwrap();
        let s = AppSettings::load(&d.path().join("nope.toml")).unwrap();
        assert_eq!(s, AppSettings::default());
        assert_eq!(s.cache_limit_bytes, 5 * 1024 * 1024 * 1024);
        assert_eq!(s.audio.sample_rate, 48_000);
    }

    #[test]
    fn dat_10_recent_projects_and_first_run_flag() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(SETTINGS_FILE);
        // Files written before these keys existed still load.
        std::fs::write(&p, "language = \"en\"\n").unwrap();
        let mut s = AppSettings::load(&p).unwrap();
        assert!(s.recent_projects.is_empty() && !s.first_run_done);
        for i in 0..12 {
            s.note_recent(Path::new(&format!("/shows/{i}.sdshow")));
        }
        s.note_recent(Path::new("/shows/5.sdshow"));
        assert_eq!(s.recent_projects.len(), MAX_RECENT);
        assert_eq!(s.recent_projects[0], PathBuf::from("/shows/5.sdshow"));
        assert_eq!(
            s.recent_projects
                .iter()
                .filter(|p| p.ends_with("5.sdshow"))
                .count(),
            1
        );
        s.first_run_done = true;
        s.save(&p).unwrap();
        assert_eq!(AppSettings::load(&p).unwrap(), s);
    }

    #[test]
    fn dat_10_round_trip_partial_and_unknown_keys() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("cfg").join(SETTINGS_FILE);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            &p,
            "language = \"ru\"\nfuture_key = 42\n[audio]\nbuffer_size = 512\n",
        )
        .unwrap();
        let mut s = AppSettings::load(&p).unwrap();
        assert_eq!(s.language, "ru");
        assert_eq!(s.audio.buffer_size, 512);
        assert_eq!(s.audio.sample_rate, 48_000, "missing keys use defaults");
        s.media_roots.push(PathBuf::from("/data/media"));
        s.libreoffice_path = Some(PathBuf::from("/usr/bin/soffice"));
        s.save(&p).unwrap();
        let back = AppSettings::load(&p).unwrap();
        assert_eq!(back, s);
        assert_eq!(
            back.extra.get("future_key").and_then(|v| v.as_integer()),
            Some(42)
        );
        assert_eq!(back.media_roots().roots, vec![PathBuf::from("/data/media")]);
    }

    #[test]
    fn ctl_44_midi_settings_round_trip_and_defaults() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(SETTINGS_FILE);
        // Older files without a [midi] table: MIDI is on, all devices, all channels.
        std::fs::write(&p, "language = \"ru\"\n[audio]\nbuffer_size = 512\n").unwrap();
        let mut s = AppSettings::load(&p).unwrap();
        assert_eq!(s.midi, MidiSettings::default());
        assert!(s.midi.enabled && s.midi.devices.is_empty() && s.midi.channels.is_empty());
        s.midi.enabled = false;
        s.midi.devices = vec!["nanoKONTROL2".into(), "Bluetooth".into()];
        s.midi.channels = vec![1, 10];
        s.midi.feedback_output = Some("X-Touch".into());
        s.save(&p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("[midi]"), "{text}");
        assert_eq!(AppSettings::load(&p).unwrap(), s);
        // A partial table keeps the other defaults.
        std::fs::write(&p, "[midi]\nchannels = [2]\n").unwrap();
        let s = AppSettings::load(&p).unwrap();
        assert!(s.midi.enabled);
        assert_eq!(s.midi.channels, vec![2]);
    }

    #[test]
    fn dat_10_broken_file_reports_error_with_hint_and_defaults() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(SETTINGS_FILE);
        std::fs::write(&p, "language = [").unwrap();
        let (s, err) = AppSettings::load_or_default(&p);
        assert_eq!(s, AppSettings::default());
        let err = err.unwrap();
        assert!(matches!(err, StorageError::Toml { .. }));
        assert!(!err.hint().is_empty());
    }

    #[test]
    fn dat_10_default_path_is_settings_toml() {
        if let Some(p) = AppSettings::default_path() {
            assert!(p.ends_with(SETTINGS_FILE));
        }
    }
}

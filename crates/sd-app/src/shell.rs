//! [`sd_ui::ShellServices`]: what the UI needs before (and between) projects — settings,
//! recent projects, creating/opening projects and the demo, the first-run wizard's audio test
//! and LibreOffice lookup (UI-13). All methods may block; the UI calls them from background
//! threads.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sd_core::engines::AudioEngine;
use sd_core::telemetry::TelemetryHub;
use sd_model::command::TestSignal;
use sd_model::entities::{Buses, Outputs};
use sd_storage::AppSettings;
use sd_storage::project::{LEGACY_PROJECT_EXTENSION, PROJECT_EXTENSION, SHOW_FILE};
use sd_ui::{LibreOfficeInfo, RecentProject, ShellServices, UiSettings};

/// Name of the demo project created from the wizard / welcome screen.
pub const DEMO_NAME: &str = "Демо-собрание";

/// Settings file location (`None`: the OS has no home/config directory).
pub fn settings_path() -> Option<PathBuf> {
    AppSettings::default_path()
}

/// Current settings (defaults when the file is missing or broken).
pub fn load_settings() -> AppSettings {
    let mut settings: AppSettings = settings_path()
        .map(|p| AppSettings::load_or_default(&p).0)
        .unwrap_or_default();
    if let Some(root) = std::env::var_os("ORPHEUS_PORTABLE_ROOT") {
        for path in &mut settings.recent_projects {
            // Older versions recorded absolute paths, including the previous drive
            // letter or the mount point on a different OS.
            let text = path.to_string_lossy().replace('\\', "/");
            let parts: Vec<_> = text.split('/').collect();
            if let Some(i) = parts
                .windows(2)
                .rposition(|p| p == ["OrpheusData", "Shows"])
            {
                let suffix = &parts[i + 2..];
                if !suffix.is_empty()
                    && suffix
                        .iter()
                        .all(|c| !c.is_empty() && *c != "." && *c != ".." && !c.contains(':'))
                {
                    let candidate = Path::new(&root).join("Shows").join(suffix.join("/"));
                    if is_project(&candidate) {
                        *path = candidate;
                    }
                }
            }
        }
    }
    settings
}

pub(crate) fn save_settings(s: &AppSettings) -> Result<(), String> {
    let path = settings_path().ok_or("no settings folder on this system")?;
    s.save(&path).map_err(|e| e.to_string())
}

/// Application settings → the Settings dialog's view.
pub fn ui_settings(s: &AppSettings) -> UiSettings {
    UiSettings {
        language: s.language.clone(),
        audio_device: s.audio.device.clone().unwrap_or_default(),
        sample_rate: s.audio.sample_rate,
        poppler_path: s
            .poppler_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        buffer_size: s.audio.buffer_size,
        libreoffice_path: s
            .libreoffice_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    }
}

/// Apply the Settings dialog's values and save (other keys are kept).
pub fn store_ui_settings(ui: UiSettings) -> Result<(), String> {
    let mut s = load_settings();
    s.language = ui.language;
    s.poppler_path = Some(PathBuf::from(ui.poppler_path)).filter(|p| !p.as_os_str().is_empty());
    s.audio.device = Some(ui.audio_device).filter(|d| !d.is_empty());
    if ui.sample_rate > 0 {
        s.audio.sample_rate = ui.sample_rate;
    }
    if ui.buffer_size > 0 {
        s.audio.buffer_size = ui.buffer_size;
    }
    s.libreoffice_path =
        Some(PathBuf::from(ui.libreoffice_path)).filter(|p| !p.as_os_str().is_empty());
    save_settings(&s)
}

/// Does `path` look like an Orpheus project folder?
pub fn is_project(path: &Path) -> bool {
    path.join(SHOW_FILE).is_file()
}

/// `path` with the `.orpheus` extension (added when missing, preserves `.sdshow` / `.orpheusshow`).
pub fn with_project_extension(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|e| {
        e == PROJECT_EXTENSION || e == LEGACY_PROJECT_EXTENSION || e == "orpheusshow"
    }) {
        path.to_path_buf()
    } else {
        let mut s = path.as_os_str().to_owned();
        s.push(".");
        s.push(PROJECT_EXTENSION);
        PathBuf::from(s)
    }
}

/// The project to open when the app starts without one: the most recent that still exists.
pub fn last_project() -> Option<PathBuf> {
    load_settings()
        .recent_projects
        .into_iter()
        .find(|p| is_project(p))
}

/// Remember `project` as the most recently opened one.
pub fn note_recent(project: &Path) {
    let mut s = load_settings();
    let p = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    s.note_recent(&p);
    if let Err(e) = save_settings(&s) {
        tracing::warn!("cannot update recent projects: {e}");
    }
}

/// `~/Documents/Orpheus` (or the current folder when there is no home directory).
pub fn default_projects_folder() -> PathBuf {
    if let Some(root) = std::env::var_os("ORPHEUS_PORTABLE_ROOT") {
        return PathBuf::from(root).join("Shows");
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| PathBuf::from(h).join("Documents").join("Orpheus"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Create an empty project at `path` (`.sdshow` appended when missing).
pub fn create_project(path: &Path) -> Result<PathBuf, String> {
    let root = with_project_extension(path);
    if root.exists() && is_project(&root) {
        return Err(format!("{} already exists", root.display()));
    }
    let name = root
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into());
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create the project: {}: {e}", parent.display()))?;
    }
    sd_storage::create_project(&root, &name)
        .map_err(|e| format!("cannot create the project: {e}"))?;
    Ok(root)
}

/// Create the demo project in `folder` (reuse it when it already exists).
pub fn create_demo_in(folder: &Path) -> Result<PathBuf, String> {
    let root = with_project_extension(&folder.join(DEMO_NAME));
    if is_project(&root) {
        return Ok(root);
    }
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("cannot create the project: {}: {e}", folder.display()))?;
    crate::demo::create_demo(&root, DEMO_NAME)
        .map_err(|e| format!("cannot create the project: {e:#}"))?;
    Ok(root)
}

/// The application-level services.
#[derive(Debug, Default, Clone, Copy)]
pub struct AppShell;

impl ShellServices for AppShell {
    fn settings(&self) -> UiSettings {
        ui_settings(&load_settings())
    }

    fn set_settings(&self, settings: UiSettings) -> Result<(), String> {
        store_ui_settings(settings)
    }

    fn audio_devices(&self) -> Vec<String> {
        use sd_audio::AudioBackend;
        sd_audio::CpalBackend::new()
            .devices()
            .map(|v| v.into_iter().map(|d| d.name).collect())
            .unwrap_or_default()
    }

    fn test_tone(&self, device: &str) -> Result<(), String> {
        let s = load_settings();
        let cfg = sd_audio::AudioConfig {
            sample_rate: s.audio.sample_rate,
            buffer_frames: s.audio.buffer_size,
            device: Some(device.to_owned()).filter(|d| !d.is_empty()),
            ..Default::default()
        };
        let mut engine = sd_audio::Engine::with_cpal(cfg, TelemetryHub::new())
            .map_err(|e| format!("audio device unavailable ({e}); running silent"))?;
        let buses = Buses::default_set();
        engine
            .configure(&buses, &Outputs::default())
            .map_err(|e| e.to_string())?;
        let master = buses
            .master()
            .map(|b| b.id.clone())
            .ok_or("no master bus")?;
        engine.test_signal(&master, Some(TestSignal::Sine));
        std::thread::sleep(Duration::from_millis(1200));
        engine.test_signal(&master, None);
        std::thread::sleep(Duration::from_millis(100));
        Ok(())
    }

    fn libreoffice(&self, path: &str) -> LibreOfficeInfo {
        let profile = std::env::temp_dir().join("orpheus-lo-profile");
        let over = Some(Path::new(path)).filter(|p| !p.as_os_str().is_empty());
        match sd_docs::libreoffice::locate(over, &profile) {
            Ok(i) => LibreOfficeInfo {
                found: true,
                detail: i.version_line,
            },
            Err(e) => LibreOfficeInfo {
                found: false,
                detail: e.to_string(),
            },
        }
    }

    fn pdf_renderer(&self) -> LibreOfficeInfo {
        let mut cfg = sd_docs::DocsConfig::new(std::env::temp_dir().join("orpheus-docs"));
        cfg.poppler_path = load_settings().poppler_path;
        match sd_docs::detect_pdf_renderer(&cfg) {
            Ok(r) => LibreOfficeInfo {
                found: true,
                detail: r.detail,
            },
            Err(e) => LibreOfficeInfo {
                found: false,
                detail: e.to_string(),
            },
        }
    }

    fn recent_projects(&self) -> Vec<RecentProject> {
        load_settings()
            .recent_projects
            .into_iter()
            .map(|p| RecentProject {
                name: p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                exists: is_project(&p),
                path: p.display().to_string(),
            })
            .collect()
    }

    fn check_project(&self, path: &Path) -> Result<PathBuf, String> {
        // Accept the folder itself or any file inside it (e.g. show.json picked in a dialog).
        let dir = if path.is_file() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        if is_project(dir) {
            Ok(dir.to_path_buf())
        } else {
            Err(format!("{} is not an Orpheus project", path.display()))
        }
    }

    fn create_project(&self, path: &Path) -> Result<PathBuf, String> {
        create_project(path)
    }

    fn create_demo(&self) -> Result<PathBuf, String> {
        create_demo_in(&default_projects_folder())
    }

    fn projects_folder(&self) -> PathBuf {
        default_projects_folder()
    }

    fn set_first_run_done(&self) -> Result<(), String> {
        let mut s = load_settings();
        if s.first_run_done {
            return Ok(());
        }
        s.first_run_done = true;
        save_settings(&s)
    }
}

/// Wrap as the trait object the UI takes.
pub fn shell() -> Arc<dyn ShellServices> {
    Arc::new(AppShell)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

    #[test]
    fn ui_13_new_project_and_demo_and_check() {
        let d = tempfile::tempdir().unwrap();
        let p = create_project(&d.path().join("Concert")).unwrap();
        assert!(
            (p.ends_with("Concert.orpheus") || p.ends_with("Concert.sdshow")) && is_project(&p)
        );
        assert!(create_project(&p).is_err(), "never overwrite a project");
        let sh = AppShell;
        assert_eq!(sh.check_project(&p).unwrap(), p);
        assert_eq!(sh.check_project(&p.join(SHOW_FILE)).unwrap(), p);
        assert!(sh.check_project(d.path()).is_err());
        let demo = create_demo_in(d.path()).unwrap();
        assert!(is_project(&demo));
        // Second time: reused, not recreated.
        let mtime = std::fs::metadata(demo.join(SHOW_FILE))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(create_demo_in(d.path()).unwrap(), demo);
        assert_eq!(
            std::fs::metadata(demo.join(SHOW_FILE))
                .unwrap()
                .modified()
                .unwrap(),
            mtime
        );
        assert_eq!(
            with_project_extension(Path::new("/a/b.orpheus")),
            PathBuf::from("/a/b.orpheus")
        );
        assert_eq!(
            with_project_extension(Path::new("/a/b.sdshow")),
            PathBuf::from("/a/b.sdshow")
        );
    }
}

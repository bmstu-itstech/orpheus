//! The injected context (composition root → UI) and the process-wide slots QML objects read it
//! from. The project context is replaced when another project is opened (File → Open…): each
//! project gets a fresh QML engine whose `Backend` reads the context current at creation.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use sd_core::CoreHandle;
use sd_core::engines::VideoOutputs;
use sd_core::telemetry::TelemetryHub;

use crate::services::{ShellServices, UiServices};

/// Start-up options of the UI (from the command line).
#[derive(Debug, Clone, Default)]
pub struct UiOptions {
    /// Grab the window to this PNG after ~1.5 s and quit (`--screenshot`).
    pub screenshot: Option<PathBuf>,
    /// `main` | `show` | `presenter` (`--screenshot-view`).
    pub screenshot_view: String,
    /// Output windows as normal resizable windows (development with one monitor).
    pub windowed_outputs: bool,
    /// Forced UI language (`--lang`), overrides settings and the OS.
    pub language: Option<String>,
    /// Project folder, shown in the title bar.
    pub project_path: String,
}

/// Everything the UI gets from `sd-app`.
pub struct UiContext {
    pub core: CoreHandle,
    pub telemetry: Arc<TelemetryHub>,
    /// Video engine UI handle (presence, sizes, previews); `None` when video is disabled.
    pub video_outputs: Option<Arc<dyn VideoOutputs>>,
    pub services: Arc<dyn UiServices>,
    pub options: UiOptions,
}

impl std::fmt::Debug for UiContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiContext")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

/// Which screen the start phase shows (no project open yet).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartMode {
    /// First-run wizard (UI-13).
    Wizard,
    /// "Open or create a project" screen.
    #[default]
    Welcome,
}

/// Options of the start phase (`Ui::run_start`).
#[derive(Debug, Clone, Default)]
pub struct StartOptions {
    pub mode: StartMode,
    /// Grab the window to this PNG after ~1.5 s and quit (`--screenshot`).
    pub screenshot: Option<PathBuf>,
    /// Project given on the command line: the wizard opens it at the end instead of offering
    /// the project step.
    pub project_hint: Option<PathBuf>,
    /// Why the previous project could not be opened (shown on the welcome screen).
    pub error: String,
    /// Screenshot view (`wizard`, `wizard-audio`, `wizard-displays`, `wizard-office`,
    /// `wizard-project`, `welcome`).
    pub view: String,
}

static CONTEXT: RwLock<Option<Arc<UiContext>>> = RwLock::new(None);
static SHELL: RwLock<Option<Arc<dyn ShellServices>>> = RwLock::new(None);
static START: RwLock<Option<StartOptions>> = RwLock::new(None);
static NEXT_PROJECT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Install (or replace, or clear) the project context.
pub fn set(ctx: Option<UiContext>) {
    *CONTEXT.write().unwrap_or_else(|e| e.into_inner()) = ctx.map(Arc::new);
}

/// The installed project context, if any (start phase, QML tooling and tests run without).
pub fn get() -> Option<Arc<UiContext>> {
    CONTEXT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn set_shell(shell: Option<Arc<dyn ShellServices>>) {
    *SHELL.write().unwrap_or_else(|e| e.into_inner()) = shell;
}

/// App-level services (work without a project).
pub fn shell() -> Option<Arc<dyn ShellServices>> {
    SHELL.read().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn set_start(opts: Option<StartOptions>) {
    *START.write().unwrap_or_else(|e| e.into_inner()) = opts;
}

pub fn start() -> Option<StartOptions> {
    START.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Ask the composition root to open `path` once the current event loop has finished.
pub fn request_project(path: PathBuf) {
    *NEXT_PROJECT.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
}

pub fn take_requested_project() -> Option<PathBuf> {
    NEXT_PROJECT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

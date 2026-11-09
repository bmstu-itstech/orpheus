//! The injected context (composition root → UI) and the process-wide slot QML objects read it
//! from (set once before QML loads).

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use sd_core::CoreHandle;
use sd_core::engines::VideoOutputs;
use sd_core::telemetry::TelemetryHub;

use crate::services::UiServices;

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

static CONTEXT: OnceLock<UiContext> = OnceLock::new();

/// Install the context (first call wins). Returns `false` if one was already set.
pub fn install(ctx: UiContext) -> bool {
    CONTEXT.set(ctx).is_ok()
}

/// The installed context, if any (QML tooling and tests run without one).
pub fn get() -> Option<&'static UiContext> {
    CONTEXT.get()
}

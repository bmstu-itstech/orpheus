//! # sd-ui — Qt 6 / QML user interface (cxx-qt)
//!
//! See README.md. Entry points for the composition root (`sd-app`):
//! * [`output_sink`] — the [`sd_core::engines::OutputSink`] to hand to the video engine
//!   *before* the core starts (frames for Output windows);
//! * [`run`] — install the [`UiContext`], start Qt and block until the last window closes.
//!
//! Only `sd-core` and `sd-model` are used (§8.8); everything else arrives through
//! [`UiServices`] (implemented in `sd-app`).

pub mod actions;
mod bridge;
pub mod clipboard;
pub mod context;
pub mod cue_lists;
pub mod fader;
pub mod frames;
pub mod fsbrowse;
pub mod i18n;
pub mod keys;
pub mod messages;
pub mod midi_map;
pub mod model;
pub mod palette;
pub mod panic_gesture;
pub mod rows;
pub mod runtime_view;
pub mod screen_actions;
pub mod services;
pub mod sysload;
pub mod theme;
pub mod timeline_view;
pub mod transform_edit;

use std::path::PathBuf;
use std::sync::Arc;

use cxx::UniquePtr;
use cxx_qt_lib::QGuiApplication;

pub use context::{StartMode, StartOptions, UiContext, UiOptions};
pub use frames::output_sink;
pub use services::{
    ActionRow, CheckRow, DisplayFact, DocSummary, LibreOfficeInfo, MidiActivityRow, MidiMonitorRow,
    MidiPortRow, MidiSettingsUi, MidiStatus, NullServices, PluginRow, RecentProject, RecoveryInfo,
    ShellServices, UiServices, UiSettings,
};

/// UI language in use (`ru` / `en`).
pub fn current_language() -> &'static str {
    i18n::current()
}

/// Main QML document inside the module resources.
pub const MAIN_QML: &str = "qrc:/qt/qml/org/orpheus/ui/qml/Main.qml";
/// Start phase (first-run wizard, welcome screen).
pub const START_QML: &str = "qrc:/qt/qml/org/orpheus/ui/qml/Start.qml";

/// What the composition root should do after a UI phase ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// The user closed the application (or the QML failed to load: `code` ≠ 0).
    Quit { code: i32 },
    /// Open this project (welcome screen, wizard, File → Open / New / Recent).
    Open(PathBuf),
}

/// The Qt application. One per process; it runs several phases in turn — the start phase
/// (no project) and one phase per opened project — each with a fresh QML engine.
pub struct Ui {
    /// Kept alive for all phases (dropped last).
    _app: UniquePtr<QGuiApplication>,
}

impl std::fmt::Debug for Ui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ui").finish_non_exhaustive()
    }
}

impl Ui {
    /// Start Qt, choose the language (`--lang` > settings > OS, UI-07) and install it.
    pub fn new(shell: Arc<dyn ShellServices>, forced_language: Option<&str>) -> Option<Self> {
        bridge::native::init_qml_module();
        bridge::native::prepare_application();
        let app = QGuiApplication::new();
        if app.is_null() {
            return None;
        }
        let setting = shell.settings().language;
        context::set_shell(Some(shell));
        let lang = i18n::choose_language(
            forced_language,
            &setting,
            &bridge::native::system_languages(),
        );
        set_language(lang);
        Some(Self { _app: app })
    }

    /// Start phase: first-run wizard or welcome screen. Blocks until a project is chosen or
    /// the window is closed.
    pub fn run_start(&mut self, opts: StartOptions) -> Next {
        context::set(None);
        context::set_start(Some(opts));
        let _ = context::take_requested_project();
        let code = bridge::native::exec(START_QML);
        context::set_start(None);
        self.next(code)
    }

    /// Project phase: the main window for `ctx`. Blocks until the window is closed or another
    /// project is requested.
    pub fn run_project(&mut self, ctx: UiContext) -> Next {
        let store = frames::store();
        store.reset();
        if let Some(v) = &ctx.video_outputs {
            let v = Arc::clone(v);
            store.set_preview_source(Arc::new(move |s| v.preview(s)));
        }
        let services = Arc::clone(&ctx.services);
        store.set_page_source(Arc::new(move |a, p, px| services.page_image(a, p, px)));
        context::set(Some(ctx));
        let _ = context::take_requested_project();
        let code = bridge::native::exec(MAIN_QML);
        // Drop the project's services (they own the runtime until sd-app takes it back).
        context::set(None);
        self.next(code)
    }

    fn next(&mut self, code: i32) -> Next {
        if code == 2 {
            tracing::error!("the QML user interface failed to load (see messages above)");
        }
        match context::take_requested_project() {
            Some(p) if code == 0 => Next::Open(p),
            _ => Next::Quit { code },
        }
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        context::set(None);
        context::set_shell(None);
    }
}

/// Switch the UI language at runtime (`ru` / `en`): installs the catalogue and re-evaluates
/// every `qsTr` binding of the running QML engine.
pub fn set_language(lang: &'static str) {
    i18n::set_current(lang);
    let ok = bridge::native::install_translation(i18n::catalogue(lang));
    if lang != "en" && !ok {
        tracing::warn!("translation `{lang}` not available; showing English");
    }
    bridge::native::retranslate();
}

/// Start the Qt application with `ctx` and run its event loop (single project, no project
/// switching). Returns the exit code.
pub fn run(ctx: UiContext, shell: Arc<dyn ShellServices>) -> i32 {
    let forced = ctx.options.language.clone();
    let Some(mut ui) = Ui::new(shell, forced.as_deref()) else {
        return 1;
    };
    match ui.run_project(ctx) {
        Next::Quit { code } => code,
        Next::Open(_) => 0,
    }
}

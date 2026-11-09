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
pub mod context;
pub mod fader;
pub mod frames;
pub mod i18n;
pub mod keys;
pub mod model;
pub mod panic_gesture;
pub mod rows;
pub mod runtime_view;
pub mod services;
pub mod theme;

use std::sync::{Arc, OnceLock};

pub use context::{UiContext, UiOptions};
pub use frames::output_sink;
pub use services::{
    CheckRow, DisplayFact, DocSummary, NullServices, PluginRow, RecoveryInfo, UiServices,
    UiSettings,
};

static LANGUAGE: OnceLock<&'static str> = OnceLock::new();

/// Language chosen at start-up (`ru` / `en`).
pub fn current_language() -> &'static str {
    LANGUAGE.get().copied().unwrap_or("ru")
}

/// Main QML document inside the module resources.
pub const MAIN_QML: &str = "qrc:/qt/qml/org/orpheus/ui/qml/Main.qml";

/// Start the Qt application with `ctx` and run its event loop. Returns the exit code.
pub fn run(ctx: UiContext) -> i32 {
    use cxx_qt_lib::QGuiApplication;

    bridge::native::init_qml_module();
    bridge::native::prepare_application();
    let app = QGuiApplication::new();

    // Language: --lang > settings > OS (UI-07).
    let setting = ctx.services.settings().language;
    let lang = i18n::choose_language(
        ctx.options.language.as_deref(),
        &setting,
        &bridge::native::system_languages(),
    );
    let _ = LANGUAGE.set(lang);
    if lang != "en" && !bridge::native::install_translation(i18n::catalogue(lang)) {
        tracing::warn!("translation `{lang}` not available; showing English");
    }

    // Frame sources for previews and document pages.
    let store = frames::store();
    if let Some(v) = &ctx.video_outputs {
        let v = Arc::clone(v);
        store.set_preview_source(Arc::new(move |s| v.preview(s)));
    }
    let services = Arc::clone(&ctx.services);
    store.set_page_source(Arc::new(move |a, p, px| services.page_image(a, p, px)));

    if !context::install(ctx) {
        tracing::warn!("UI context was already installed");
    }

    if app.is_null() {
        return 1;
    }
    let code = bridge::native::exec(MAIN_QML);
    if code == 2 {
        tracing::error!("the QML user interface failed to load (see messages above)");
    }
    drop(app);
    code
}

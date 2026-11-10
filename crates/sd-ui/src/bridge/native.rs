//! FFI with the hand-written C++ helpers: frame access for `FrameItem` (Rust → C++) and the
//! translator/application helpers (C++ → Rust).
//!
//! `unsafe` is allowed in this module only (see `bridge/mod.rs`): cxx requires
//! `unsafe extern "C++"` blocks; the declared C++ functions take plain values/slices and are
//! implemented in `cpp/helpers.cpp`.

#[cxx_qt::bridge]
pub mod ffi {
    extern "Rust" {
        type FrameRef;
        fn frame_seq(key: &str) -> u64;
        fn frame_take(key: &str) -> Box<FrameRef>;
        fn valid(self: &FrameRef) -> bool;
        fn width(self: &FrameRef) -> u32;
        fn height(self: &FrameRef) -> u32;
        fn seq(self: &FrameRef) -> u64;
        fn pixels(self: &FrameRef) -> &[u8];
    }

    unsafe extern "C++" {
        include!("cpp/helpers.h");
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;

        fn orpheus_install_translation(data: &[u8]) -> bool;
        fn orpheus_prepare_application();
        fn orpheus_system_languages() -> QString;
        fn orpheus_exec(url: &QString, icon_png: &[u8]) -> i32;
        fn orpheus_retranslate();
        fn orpheus_process_cpu_seconds() -> f64;
    }
}

pub use crate::frames::FrameRef;

fn frame_seq(key: &str) -> u64 {
    crate::frames::seq(key)
}

fn frame_take(key: &str) -> Box<FrameRef> {
    crate::frames::take(key)
}

/// Install a compiled translation catalogue ('static bytes, see `crate::i18n`).
pub fn install_translation(data: &'static [u8]) -> bool {
    ffi::orpheus_install_translation(data)
}

/// Application/window icon (the project's own asset, see assets/README.md).
static APP_ICON_PNG: &[u8] = include_bytes!("../../../../assets/icons/orpheus-256.png");

/// Load `url` and run the Qt event loop (2 = the QML failed to load).
pub fn exec(url: &str) -> i32 {
    ffi::orpheus_exec(&cxx_qt_lib::QString::from(url), APP_ICON_PNG)
}

/// Re-evaluate `qsTr` bindings after a language change.
pub fn retranslate() {
    ffi::orpheus_retranslate();
}

/// CPU time used by the process so far (seconds), `None` if the OS does not tell.
pub fn process_cpu_seconds() -> Option<f64> {
    let v = ffi::orpheus_process_cpu_seconds();
    (v >= 0.0).then_some(v)
}

pub fn prepare_application() {
    ffi::orpheus_prepare_application();
}

pub fn system_languages() -> Vec<String> {
    String::from(&ffi::orpheus_system_languages())
        .split(',')
        .map(str::to_owned)
        .collect()
}

/// Force-link the static QML module of this crate (its registration lives in C++ static
/// initialisers that the linker could otherwise drop).
pub fn init_qml_module() {
    cxx_qt::init_crate!(sd_ui);
    cxx_qt::init_qml_module!("org.orpheus.ui");
}

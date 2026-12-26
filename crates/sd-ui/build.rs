//! Builds the Qt/QML side of sd-ui with cxx-qt (ADR 0006):
//! * checks that `QMAKE` (or `qmake6`/`qmake` on PATH) is a Qt 6 for the target architecture
//!   and prints a clear hint otherwise;
//! * compiles `i18n/*.ts` with `lrelease` (UI-07) into `$OUT_DIR` (embedded by `src/i18n.rs`);
//! * registers the QML module `org.orpheus.ui` from the workspace `qml/` folder, the cxx-qt
//!   bridges and the small C++ helpers (`cpp/`).

#![allow(clippy::panic)] // build script: a panic is how cargo reports a fatal configuration error

use std::path::{Path, PathBuf};
use std::process::Command;

use cxx_qt_build::{CxxQtBuilder, QmlModule};

fn qmake_path() -> PathBuf {
    if let Some(q) = std::env::var_os("QMAKE") {
        return PathBuf::from(q);
    }
    for c in ["qmake6", "qmake"] {
        if Command::new(c).arg("-v").output().is_ok() {
            return PathBuf::from(c);
        }
    }
    PathBuf::from("qmake")
}

fn hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "On macOS (Apple Silicon) install Qt with `brew install qt` and build with\n    \
         export QMAKE=/opt/homebrew/opt/qt/bin/qmake6\n  \
         (`cargo xtask build` sets this automatically). Do not use an x86_64 Qt under /usr/local."
    } else {
        "Install Qt 6 (see `cargo xtask bootstrap`) and set QMAKE to its qmake, e.g.\n    \
         export QMAKE=$HOME/Qt/6.8.3/gcc_64/bin/qmake"
    }
}

fn query(qmake: &Path, var: &str) -> Option<String> {
    let out = Command::new(qmake).args(["-query", var]).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Fail early with an actionable message instead of a wall of linker errors.
fn check_qt() -> PathBuf {
    let qmake = qmake_path();
    println!("cargo:rerun-if-env-changed=QMAKE");
    let Some(version) = query(&qmake, "QT_VERSION") else {
        panic!(
            "\n\nsd-ui: Qt 6 not found (tried `{}`).\n  {}\n\n",
            qmake.display(),
            hint()
        );
    };
    if !version.starts_with('6') {
        panic!(
            "\n\nsd-ui: `{}` is Qt {version}; Qt 6 is required.\n  {}\n\n",
            qmake.display(),
            hint()
        );
    }
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if let Some(libs) = query(&qmake, "QT_INSTALL_LIBS") {
        if cfg!(target_os = "macos") {
            // `lipo -archs` on the QtCore framework binary tells us its architecture.
            let core = Path::new(&libs).join("QtCore.framework/QtCore");
            if let Ok(out) = Command::new("lipo").arg("-archs").arg(&core).output() {
                let archs = String::from_utf8_lossy(&out.stdout);
                let want = if target_arch == "aarch64" {
                    "arm64"
                } else {
                    target_arch.as_str()
                };
                if out.status.success() && !archs.split_whitespace().any(|a| a == want) {
                    panic!(
                        "\n\nsd-ui: Qt at {libs} is built for `{}` but the target is `{want}`.\n  {}\n\n",
                        archs.trim(),
                        hint()
                    );
                }
            }
        }
    }
    // lrelease lives next to qmake in Homebrew/installer layouts; QT_HOST_BINS otherwise.
    match qmake.parent().filter(|p| {
        p.join(format!("lrelease{}", std::env::consts::EXE_SUFFIX))
            .is_file()
    }) {
        Some(dir) => dir.to_path_buf(),
        None => query(&qmake, "QT_HOST_BINS")
            .map(PathBuf::from)
            .unwrap_or_default(),
    }
}

fn compile_translations(bins: &Path, root: &Path, out: &Path) {
    let lrelease = ["lrelease", "lrelease6"]
        .iter()
        .map(|n| bins.join(format!("{n}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| p.exists());
    for lang in ["ru", "en"] {
        let ts = root.join(format!("i18n/orpheus_{lang}.ts"));
        let qm = out.join(format!("orpheus_{lang}.qm"));
        println!("cargo:rerun-if-changed={}", ts.display());
        let ok = match &lrelease {
            Some(l) if ts.exists() => Command::new(l)
                .arg("-silent")
                .arg(&ts)
                .arg("-qm")
                .arg(&qm)
                .status()
                .map(|s| s.success())
                .unwrap_or(false),
            _ => false,
        };
        if !ok {
            println!(
                "cargo:warning=sd-ui: could not compile {} (lrelease missing?) — UI falls back to English",
                ts.display()
            );
            let _ = std::fs::write(&qm, b"");
        }
    }
}

fn qml_files(dir: &Path, base: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            qml_files(&p, base, out);
        } else if p.extension().is_some_and(|x| x == "qml") {
            println!("cargo:rerun-if-changed={}", p.display());
            if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
}

fn main() {
    let bins = check_qt();
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let root = manifest.join("../..");
    let root = root.canonicalize().unwrap_or(root);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    compile_translations(&bins, &root, &out);

    // QML lives in the workspace `qml/` folder; cxx-qt registers files under the path given,
    // so build from the workspace root to get `qrc:/qt/qml/org/orpheus/ui/qml/...`.
    let mut files = Vec::new();
    qml_files(&root.join("qml"), &root, &mut files);
    println!("cargo:rerun-if-changed={}", root.join("qml").display());
    let qml = files;
    if std::env::set_current_dir(&root).is_err() {
        panic!("sd-ui: cannot enter workspace root {}", root.display());
    }
    let m = |p: &str| manifest.join(p);
    for f in [
        "cpp/frameitem.h",
        "cpp/frameitem.cpp",
        "cpp/helpers.h",
        "cpp/helpers.cpp",
        "cpp/timelinecanvas.h",
        "cpp/timelinecanvas.cpp",
    ] {
        println!("cargo:rerun-if-changed={}", m(f).display());
    }
    let mut module = QmlModule::new("org.orpheus.ui").depend("QtQuick");
    for f in &qml {
        let singleton = f.ends_with("/Theme.qml") || f.ends_with("/Labels.qml");
        module = module.qml_file(cxx_qt_build::QmlFile::from(f.as_str()).singleton(singleton));
    }
    let audience_impl = if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=WebKit");
        println!("cargo:rustc-link-lib=framework=MediaPlayer");
        "cpp/audiencewindow_mac.mm"
    } else {
        "cpp/audiencewindow.cpp"
    };
    CxxQtBuilder::new_qml_module(module)
        .qt_module("Quick")
        .files([
            "src/bridge/backend.rs",
            "src/bridge/fsbrowse.rs",
            "src/bridge/midi.rs",
            "src/bridge/native.rs",
            "src/bridge/screen_transform.rs",
            "src/bridge/timeline.rs",
        ])
        .cpp_file(m("cpp/frameitem.h"))
        .cpp_file(m("cpp/audiencewindow.h"))
        .cpp_file(m(audience_impl))
        .cpp_file(m("cpp/musicwindow.h"))
        .cpp_file(m("cpp/systemmedia.h"))
        .cpp_file(m(if audience_impl.ends_with(".mm") {
            "cpp/systemmedia_mac.mm"
        } else {
            "cpp/systemmedia.cpp"
        }))
        .cpp_file(m(if audience_impl.ends_with(".mm") {
            "cpp/musicwindow_mac.mm"
        } else {
            "cpp/musicwindow.cpp"
        }))
        .cpp_file(m("cpp/frameitem.cpp"))
        .cpp_file(m("cpp/helpers.cpp"))
        .cpp_file(m("cpp/timelinecanvas.h"))
        .cpp_file(m("cpp/timelinecanvas.cpp"))
        .include_dir(&manifest)
        .build();
}

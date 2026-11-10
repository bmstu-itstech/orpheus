//! Qt 6 discovery (used by `bootstrap` and by `check` to locate `qmllint`).
//!
//! cxx-qt finds Qt through the `QMAKE` environment variable or, failing that, the first
//! `qmake6`/`qmake` on `PATH`. We mirror that order to report what the build would pick, and
//! additionally scan well-known install locations to give useful hints.

use std::path::{Path, PathBuf};

use crate::util::{binary_archs, capture, executable_in, host_arch, parse_version, which};

#[derive(Debug, Clone)]
pub struct QtInstall {
    pub qmake: PathBuf,
    pub version: (u32, u32, u32),
    /// Architectures of the `qmake` binary (`x64`, `arm64`); empty if unknown (e.g. Windows).
    pub archs: Vec<&'static str>,
    /// `QT_INSTALL_BINS`.
    pub bins: Option<PathBuf>,
    /// How it was found: `QMAKE`, `PATH` or `well-known location`.
    pub origin: &'static str,
}

impl QtInstall {
    pub fn version_string(&self) -> String {
        let (a, b, c) = self.version;
        format!("{a}.{b}.{c}")
    }

    /// `true` if the binary architecture matches the host (or cannot be determined).
    pub fn arch_matches_host(&self) -> bool {
        self.archs.is_empty() || self.archs.contains(&host_arch())
    }

    pub fn archs_string(&self) -> String {
        if self.archs.is_empty() {
            "arch ?".to_owned()
        } else {
            self.archs.join("+")
        }
    }
}

fn probe(qmake: &Path, origin: &'static str) -> Option<QtInstall> {
    let version = parse_version(&capture(qmake, ["-query", "QT_VERSION"])?)?;
    let bins = capture(qmake, ["-query", "QT_INSTALL_BINS"]).map(PathBuf::from);
    Some(QtInstall {
        qmake: qmake.to_path_buf(),
        version,
        archs: binary_archs(qmake),
        bins,
        origin,
    })
}

/// Well-known directories that may contain `qmake6`/`qmake`.
fn well_known_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for var in ["QTDIR", "QT_DIR", "Qt6_DIR"] {
        if let Some(v) = std::env::var_os(var) {
            let p = PathBuf::from(v);
            dirs.push(p.join("bin"));
            dirs.push(p);
        }
    }
    if cfg!(target_os = "macos") {
        for d in [
            "/opt/homebrew/opt/qt/bin",
            "/opt/homebrew/bin",
            "/usr/local/opt/qt/bin",
            "/usr/local/bin",
        ] {
            dirs.push(PathBuf::from(d));
        }
        if let Some(home) = crate::util::home_dir() {
            dirs.extend(versioned_qt_dirs(&home.join("Qt"), &["macos", "clang_64"]));
        }
    } else if cfg!(target_os = "linux") {
        for d in [
            "/usr/lib/qt6/bin",
            "/usr/lib/x86_64-linux-gnu/qt6/bin",
            "/usr/lib/aarch64-linux-gnu/qt6/bin",
            "/usr/lib64/qt6/bin",
            "/usr/bin",
        ] {
            dirs.push(PathBuf::from(d));
        }
        if let Some(home) = crate::util::home_dir() {
            dirs.extend(versioned_qt_dirs(
                &home.join("Qt"),
                &["gcc_64", "linux_gcc_64"],
            ));
        }
    } else if cfg!(windows) {
        dirs.extend(versioned_qt_dirs(
            Path::new("C:\\Qt"),
            &["msvc2022_64", "msvc2019_64"],
        ));
    }
    dirs
}

/// `<root>/<6.x.y>/<kit>/bin` for the official online-installer / aqtinstall layout.
fn versioned_qt_dirs(root: &Path, kits: &[&str]) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('6') {
            for kit in kits {
                out.push(e.path().join(kit).join("bin"));
            }
        }
    }
    out.sort();
    out.reverse(); // newest first
    out
}

/// All Qt installations we can find, deduplicated by canonical path of `qmake`.
pub fn discover() -> Vec<QtInstall> {
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(q) = std::env::var_os("QMAKE") {
        candidates.push((PathBuf::from(q), "QMAKE"));
    } else if let Some(q) = crate::util::default_qmake() {
        // `cargo xtask` exports this QMAKE for its cargo calls (see util::cargo).
        candidates.push((q, "QMAKE"));
    }
    for name in ["qmake6", "qmake"] {
        if let Some(p) = which(name) {
            candidates.push((p, "PATH"));
        }
    }
    for dir in well_known_dirs() {
        for name in ["qmake6", "qmake"] {
            if let Some(p) = executable_in(&dir, name) {
                candidates.push((p, "well-known location"));
            }
        }
    }
    // Deduplicate: by canonical qmake path, then by install (bins dir + version), so that
    // `qmake` and `qmake6` of the same Qt are reported once.
    let mut seen_paths = Vec::new();
    let mut out: Vec<QtInstall> = Vec::new();
    for (path, origin) in candidates {
        let key = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if seen_paths.contains(&key) {
            continue;
        }
        seen_paths.push(key);
        if let Some(q) = probe(&path, origin) {
            let dup = out
                .iter()
                .any(|o| o.version == q.version && o.bins.is_some() && o.bins == q.bins);
            if !dup {
                out.push(q);
            }
        }
    }
    out
}

/// The Qt 6 the build would use: `QMAKE`, else the first Qt 6 found on `PATH`.
pub fn selected(all: &[QtInstall]) -> Option<&QtInstall> {
    all.iter()
        .find(|q| q.origin == "QMAKE")
        .or_else(|| all.iter().find(|q| q.origin == "PATH" && q.version.0 == 6))
}

/// Locate `qmllint`: next to the selected Qt first, then any Qt 6, then `PATH`.
pub fn find_qmllint() -> Option<PathBuf> {
    let all = discover();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(q) = selected(&all).filter(|q| q.arch_matches_host()) {
        dirs.extend(q.bins.clone());
    }
    dirs.extend(
        all.iter()
            .filter(|q| q.version.0 == 6 && q.arch_matches_host())
            .filter_map(|q| q.bins.clone()),
    );
    for d in dirs {
        if let Some(p) = executable_in(&d, "qmllint") {
            return Some(p);
        }
    }
    which("qmllint").or_else(|| which("qmllint6"))
}

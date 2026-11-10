use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub(super) const SOFFICE_PATH_NAMES: &[&str] = &["soffice", "libreoffice"];

pub(super) fn soffice_standard_paths() -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from(
        "/Applications/LibreOffice.app/Contents/MacOS/soffice",
    )];
    if let Some(home) = std::env::var_os("HOME") {
        v.push(PathBuf::from(home).join("Applications/LibreOffice.app/Contents/MacOS/soffice"));
    }
    v
}

/// Homebrew (Apple Silicon and Intel), MacPorts and the system folder, for poppler tools.
pub(super) fn tool_dirs() -> Vec<PathBuf> {
    [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/opt/local/bin",
        "/usr/bin",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

pub(super) fn bundled_lib_dirs(exe_dir: &Path) -> Vec<PathBuf> {
    vec![exe_dir.join("../Frameworks"), exe_dir.join("../lib")]
}

pub(super) fn configure_child(cmd: &mut Command) {
    super::unix::configure_child(cmd);
}

pub(super) fn kill_tree(child: &mut Child) {
    super::unix::kill_tree(child);
}

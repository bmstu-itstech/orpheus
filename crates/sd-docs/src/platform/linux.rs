use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub(super) const SOFFICE_PATH_NAMES: &[&str] = &["soffice", "libreoffice"];

pub(super) fn soffice_standard_paths() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = [
        "/usr/bin/soffice",
        "/usr/lib/libreoffice/program/soffice",
        "/usr/lib64/libreoffice/program/soffice",
        "/usr/local/bin/soffice",
        "/snap/bin/libreoffice",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    // Upstream .deb/.rpm packages install to /opt/libreofficeX.Y
    if let Ok(rd) = std::fs::read_dir("/opt") {
        let mut opt: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("libreoffice"))
            })
            .map(|p| p.join("program/soffice"))
            .collect();
        opt.sort();
        opt.reverse(); // newest version first
        v.extend(opt);
    }
    v
}

/// Distribution packages (`poppler-utils`), local builds and Linuxbrew, for poppler tools.
pub(super) fn tool_dirs() -> Vec<PathBuf> {
    [
        "/usr/bin",
        "/usr/local/bin",
        "/home/linuxbrew/.linuxbrew/bin",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect()
}

pub(super) fn bundled_lib_dirs(exe_dir: &Path) -> Vec<PathBuf> {
    vec![exe_dir.join("../lib"), exe_dir.join("lib")]
}

pub(super) fn configure_child(cmd: &mut Command) {
    super::unix::configure_child(cmd);
}

pub(super) fn kill_tree(child: &mut Child) {
    super::unix::kill_tree(child);
}

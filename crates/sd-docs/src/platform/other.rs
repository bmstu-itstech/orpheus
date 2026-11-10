use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub(super) const SOFFICE_PATH_NAMES: &[&str] = &["soffice", "libreoffice"];

pub(super) fn soffice_standard_paths() -> Vec<PathBuf> {
    vec![PathBuf::from("/usr/local/bin/soffice")]
}

pub(super) fn tool_dirs() -> Vec<PathBuf> {
    ["/usr/local/bin", "/usr/bin"]
        .into_iter()
        .map(PathBuf::from)
        .collect()
}

pub(super) fn bundled_lib_dirs(_exe_dir: &Path) -> Vec<PathBuf> {
    Vec::new()
}

pub(super) fn configure_child(cmd: &mut Command) {
    #[cfg(unix)]
    super::unix::configure_child(cmd);
    #[cfg(not(unix))]
    let _ = cmd;
}

pub(super) fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    super::unix::kill_tree(child);
    #[cfg(not(unix))]
    let _ = child;
}

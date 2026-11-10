//! Platform-specific bits (§8.8 rule 6): standard LibreOffice locations, PDFium platform
//! directory names, poppler tool folders, and child-process tree handling. Everything else is portable.

use std::path::PathBuf;
use std::process::{Child, Command};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod other;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
use other as imp;

/// Standard install locations of the `soffice` executable (checked before `PATH`).
pub(crate) fn soffice_standard_paths() -> Vec<PathBuf> {
    imp::soffice_standard_paths()
}

/// Executable names looked up on `PATH`.
pub(crate) fn soffice_path_names() -> &'static [&'static str] {
    imp::SOFFICE_PATH_NAMES
}

/// Platform directory name used by bblanchon/pdfium-binaries and `third_party/pdfium/<dir>`.
pub(crate) fn pdfium_platform_dir() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("mac-arm64"),
        ("macos", "x86_64") => Some("mac-x64"),
        ("linux", "x86_64") => Some("linux-x64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        ("windows", "x86_64") => Some("win-x64"),
        ("windows", "aarch64") => Some("win-arm64"),
        ("windows", "x86") => Some("win-x86"),
        _ => None,
    }
}

/// Well-known folders of command-line tools (poppler's `pdfinfo` / `pdftoppm`), searched
/// after `PATH`.
pub(crate) fn tool_dirs() -> Vec<PathBuf> {
    imp::tool_dirs()
}

/// `name` with the platform executable suffix (`.exe` on Windows).
pub(crate) fn exe_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Extra directories next to the executable where a bundled PDFium may live
/// (e.g. `Contents/Frameworks` in a macOS bundle).
pub(crate) fn bundled_lib_dirs(exe_dir: &std::path::Path) -> Vec<PathBuf> {
    imp::bundled_lib_dirs(exe_dir)
}

/// Prepare a command so that its whole process tree can be killed later
/// (own process group on Unix, no console window on Windows).
pub(crate) fn configure_child(cmd: &mut Command) {
    imp::configure_child(cmd);
}

/// Kill the child and its descendants (LibreOffice's launcher spawns `soffice.bin`), then
/// reap it. Best effort; never panics.
pub(crate) fn kill_tree(child: &mut Child) {
    imp::kill_tree(child);
    let _ = child.kill();
    let _ = child.wait();
}

/// Shared Unix implementation pieces.
#[cfg(unix)]
pub(crate) mod unix {
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    pub(crate) fn configure_child(cmd: &mut Command) {
        cmd.process_group(0);
    }

    pub(crate) fn kill_tree(child: &mut Child) {
        // The child leads its own process group (configure_child): kill the group.
        let _ = Command::new("kill")
            .arg("-KILL")
            .arg("--")
            .arg(format!("-{}", child.id()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

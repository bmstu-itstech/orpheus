//! Platform-specific bits (§8.8 rule 6). Only search paths for external tools so far; output
//! windows are owned by the UI layer (see README "Platform notes", VID-09).

use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(target_os = "windows")]
use windows as imp;

/// Executable file name for a tool (`ffmpeg` → `ffmpeg.exe` on Windows).
pub fn exe_name(tool: &str) -> String {
    format!("{tool}{}", std::env::consts::EXE_SUFFIX)
}

/// Well-known install folders checked after `PATH`.
#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub fn tool_dirs() -> Vec<PathBuf> {
    imp::tool_dirs()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn tool_dirs() -> Vec<PathBuf> {
    Vec::new()
}

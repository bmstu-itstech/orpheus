use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

pub(super) const SOFFICE_PATH_NAMES: &[&str] = &["soffice.exe", "soffice.com"];

/// `CREATE_NO_WINDOW` from the Win32 API.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) fn soffice_standard_paths() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Some(pf) = std::env::var_os(var) {
            let p = PathBuf::from(pf)
                .join("LibreOffice")
                .join("program")
                .join("soffice.exe");
            if !v.contains(&p) {
                v.push(p);
            }
        }
    }
    for fallback in [
        r"C:\Program Files\LibreOffice\program\soffice.exe",
        r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
    ] {
        let p = PathBuf::from(fallback);
        if !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

pub(super) fn bundled_lib_dirs(exe_dir: &Path) -> Vec<PathBuf> {
    vec![exe_dir.join("bin")]
}

pub(super) fn configure_child(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub(super) fn kill_tree(child: &mut Child) {
    let _ = Command::new("taskkill")
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

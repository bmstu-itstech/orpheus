//! Windows only: embed `assets/icons/orpheus.ico` into `orpheus.exe` (Explorer icon, taskbar,
//! Start Menu) by compiling a one-line `.rc` with `rc.exe` — no extra crate (Appendix D rule 6).
//! No effect on other targets. UNVERIFIED on Windows (written on macOS).

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    if let Some(p) = std::env::split_paths(&path)
        .map(|d| d.join("rc.exe"))
        .find(|p| p.is_file())
    {
        return Some(p);
    }
    // Windows SDK: <kits>\bin\<version>\x64\rc.exe, newest version first.
    let kits = PathBuf::from(std::env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    versions.sort();
    versions
        .into_iter()
        .rev()
        .map(|v| v.join("x64/rc.exe"))
        .find(|p| p.is_file())
}

fn embed_icon(manifest: &Path) -> Result<(), String> {
    let icon = manifest.join("../../assets/icons/orpheus.ico");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let rc_file = out.join("orpheus.rc");
    let res = out.join("orpheus.res");
    let icon = icon
        .canonicalize()
        .map_err(|e| format!("icon not found: {e}"))?;
    // rc.exe wants forward slashes (or doubled backslashes) in string literals.
    let icon_str = icon.display().to_string().replace('\\', "/");
    let icon_str = icon_str.trim_start_matches("//?/");
    std::fs::write(&rc_file, format!("1 ICON \"{icon_str}\"\n")).map_err(|e| e.to_string())?;
    let rc = find_rc().ok_or("rc.exe not found (install the Windows SDK)")?;
    let status = Command::new(rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg(&rc_file)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("rc.exe failed: {status}"));
    }
    println!("cargo:rustc-link-arg-bins={}", res.display());
    println!("cargo:rerun-if-changed={}", icon.display());
    Ok(())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|v| v == "windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|v| v == "msvc");
    if !windows || !msvc {
        return;
    }
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    if let Err(e) = embed_icon(&manifest) {
        println!("cargo:warning=orpheus.exe will have no icon: {e}");
    }
}

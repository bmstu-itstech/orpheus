//! Windows part of `cargo xtask package` / `install` (§18.3): `windeployqt`, the Inno Setup
//! installer (`packaging/windows/orpheus.iss`, compiled with `ISCC`) and a portable ZIP.
//!
//! UNVERIFIED on a real Windows machine (developed on macOS).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::util::{default_qmake, run, which, workspace_root};

/// Arguments for `ISCC` (defines consumed by `orpheus.iss`).
pub fn iscc_args(version: &str, source: &Path, out: &Path, icon: &Path, iss: &Path) -> Vec<String> {
    let (arch_suffix, arch_allowed) = match std::env::consts::ARCH {
        "aarch64" => ("arm64", "arm64"),
        _ => ("x64", "x64compatible"),
    };
    vec![
        format!("/DAppVersion={version}"),
        format!("/DArchSuffix={arch_suffix}"),
        format!("/DArchAllowed={arch_allowed}"),
        format!("/DSourceDir={}", source.display()),
        format!("/DOutputDir={}", out.display()),
        format!("/DIconFile={}", icon.display()),
        iss.display().to_string(),
    ]
}

/// File name of the installer produced by `orpheus.iss`.
pub fn setup_name(version: &str) -> String {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    format!("Orpheus-{version}-windows-{arch}-setup.exe")
}

pub fn find_windeployqt() -> Option<PathBuf> {
    find_tool(&["windeployqt", "windeployqt6"])
}

fn find_tool(names: &[&str]) -> Option<PathBuf> {
    let qt_bin = std::env::var_os("QMAKE")
        .map(PathBuf::from)
        .or_else(default_qmake)
        .and_then(|q| q.parent().map(Path::to_path_buf));
    for n in names {
        if let Some(d) = &qt_bin {
            if let Some(p) = crate::util::executable_in(d, n) {
                return Some(p);
            }
        }
        if let Some(p) = which(n) {
            return Some(p);
        }
    }
    None
}

/// ISCC on PATH or in the usual Inno Setup install directories.
fn find_iscc() -> Option<PathBuf> {
    which("ISCC").or_else(|| {
        ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
            .iter()
            .filter_map(std::env::var_os)
            .flat_map(|d| {
                let d = PathBuf::from(d);
                [
                    d.join("Inno Setup 6/ISCC.exe"),
                    d.join("Programs/Inno Setup 6/ISCC.exe"),
                ]
            })
            .find(|p| p.is_file())
    })
}

/// windeployqt, installer and ZIP for `dist` (which holds `bin\orpheus.exe`).
pub fn package(dist: &Path, version: &str, deploy: bool) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let root = workspace_root();
    if deploy {
        if let Some(w) = find_tool(&["windeployqt", "windeployqt6"]) {
            run(Command::new(w)
                .arg("--release")
                .arg("--qmldir")
                .arg(root.join("qml"))
                .arg(dist.join("bin/orpheus.exe")))
            .context("windeployqt failed")?;
        } else {
            notes.push(
                "windeployqt not found (put Qt's bin on PATH or set QMAKE): Qt DLLs not bundled"
                    .into(),
            );
        }
    }
    let out = dist.parent().context("dist has no parent")?;
    if let Some(iscc) = find_iscc() {
        run(Command::new(iscc).args(iscc_args(
            version,
            dist,
            out,
            &root.join("assets/icons/orpheus.ico"),
            &root.join("packaging/windows/orpheus.iss"),
        )))
        .context("ISCC failed")?;
        notes.push(format!(
            "installer: {}",
            out.join(setup_name(version)).display()
        ));
    } else {
        notes.push("ISCC (Inno Setup 6) not found: installer not built".into());
    }
    // bsdtar ships with Windows 10+; `-a` picks the zip format from the extension.
    let name = dist.file_name().context("dist has no name")?;
    let mut zip_name = name.to_os_string();
    zip_name.push(".zip");
    let zip = dist.with_file_name(zip_name);
    if run(Command::new("tar")
        .args(["-a", "-c", "-f"])
        .arg(&zip)
        .arg("-C")
        .arg(out)
        .arg(name))
    .is_ok()
    {
        notes.push(format!("portable zip: {}", zip.display()));
    }
    notes.push("UNVERIFIED: the Windows packaging path was not run on Windows".into());
    Ok(notes)
}

/// `cargo xtask install` on Windows: run the per-user silent installer if it was built, else
/// copy the staged folder into `%LOCALAPPDATA%\Programs\Orpheus` and add a Start Menu shortcut.
pub fn install(dist: &Path, version: &str) -> Result<()> {
    let setup = dist
        .parent()
        .context("dist has no parent")?
        .join(setup_name(version));
    if setup.is_file() {
        return run(Command::new(setup).args(["/SILENT", "/CURRENTUSER", "/TASKS=assoc"]));
    }
    let local = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?;
    let dest = PathBuf::from(&local).join("Programs/Orpheus");
    let _ = std::fs::remove_dir_all(&dest);
    run(Command::new("robocopy")
        .arg(dist)
        .arg(&dest)
        .args(["/E", "/NFL", "/NDL", "/NJH", "/NJS"]))
    .or_else(|e| {
        // robocopy exits with 1..=7 on success; `run` reports those as failures.
        if dest.join("bin/orpheus.exe").is_file() {
            Ok(())
        } else {
            Err(e)
        }
    })?;
    let appdata = std::env::var_os("APPDATA").context("APPDATA is not set")?;
    let lnk = PathBuf::from(appdata).join("Microsoft/Windows/Start Menu/Programs/Orpheus.lnk");
    let exe = dest.join("bin/orpheus.exe");
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Save()",
        lnk.display(),
        exe.display()
    );
    run(Command::new("powershell").args(["-NoProfile", "-Command", &ps]))?;
    println!("installed to {} (Start Menu: Orpheus)", dest.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bld_23_iscc_args_define_everything_the_script_needs() {
        let a = iscc_args(
            "0.1.0",
            Path::new("dist/x"),
            Path::new("dist"),
            Path::new("i.ico"),
            Path::new("o.iss"),
        );
        assert_eq!(a[0], "/DAppVersion=0.1.0");
        assert!(a.iter().any(|s| s.starts_with("/DArchSuffix=")));
        assert!(a.iter().any(|s| s.starts_with("/DSourceDir=")));
        assert!(a.iter().any(|s| s.starts_with("/DIconFile=")));
        assert_eq!(a.last().map(String::as_str), Some("o.iss"));
        let expected_arch = if std::env::consts::ARCH == "aarch64" {
            "arm64"
        } else {
            "x64"
        };
        assert_eq!(
            setup_name("0.1.0"),
            format!("Orpheus-0.1.0-windows-{expected_arch}-setup.exe")
        );
    }

    #[test]
    fn bld_23_iss_script_matches_the_xtask_contract() {
        let iss = std::fs::read_to_string(workspace_root().join("packaging/windows/orpheus.iss"))
            .unwrap();
        assert!(
            iss.contains("OutputBaseFilename=Orpheus-{#AppVersion}-windows-{#ArchSuffix}-setup")
        );
        for d in [
            "AppVersion",
            "ArchSuffix",
            "ArchAllowed",
            "SourceDir",
            "OutputDir",
            "IconFile",
        ] {
            assert!(iss.contains(d), "script lacks {d}");
        }
        assert!(
            iss.contains(".sdshow") && iss.contains("[Icons]") && iss.contains("{uninstallexe}")
        );
    }
}

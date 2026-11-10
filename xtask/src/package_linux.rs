//! Linux part of `cargo xtask package` / `install` (§18.3): AppDir with `.desktop`, hicolor
//! icons and mime type, optional AppImage through linuxdeploy, `.tar.gz`, and a per-user
//! install into `~/.local`.
//!
//! UNVERIFIED on a real Linux machine (developed on macOS).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::icons::{PNG_SIZES, png_path};
use crate::util::{run, which, workspace_root};

/// Freedesktop application id / desktop file stem.
pub const APP_ID: &str = "orpheus";
/// Mime type of a `<Name>.sdshow` project.
pub const SHOW_MIME: &str = "application/x-orpheus-show";

/// Contents of `orpheus.desktop`. `exec` is the command (a bare name inside an AppDir,
/// an absolute path for the per-user install).
pub fn desktop_entry(exec: &str, version: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=Orpheus\n\
         GenericName=Show control\n\
         Comment=Cue-based audio, video and slide playback for live shows ({version})\n\
         Exec={exec} %f\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=AudioVideo;Audio;Video;\n\
         MimeType={SHOW_MIME};\n\
         StartupWMClass=orpheus\n\
         StartupNotify=true\n"
    )
}

/// Shared-mime-info package declaring `*.sdshow`.
pub fn mime_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n\
         \x20 <mime-type type=\"{SHOW_MIME}\">\n\
         \x20   <comment>Orpheus show</comment>\n\
         \x20   <glob pattern=\"*.sdshow\"/>\n\
         \x20   <icon name=\"{APP_ID}\"/>\n\
         \x20 </mime-type>\n\
         </mime-info>\n"
    )
}

/// `AppRun` for an AppDir (linuxdeploy replaces it when it runs).
pub fn apprun() -> &'static str {
    "#!/bin/sh\nHERE=\"$(dirname \"$(readlink -f \"$0\")\")\"\nexport PATH=\"$HERE/usr/bin:$PATH\"\nexec \"$HERE/usr/bin/orpheus\" \"$@\"\n"
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

/// Copy icons, desktop file and mime XML under `prefix` (`…/usr` or `~/.local`).
fn install_data(prefix: &Path, exec: &str, version: &str) -> Result<()> {
    for size in PNG_SIZES.iter().filter(|s| **s <= 512) {
        let dst = prefix.join(format!(
            "share/icons/hicolor/{size}x{size}/apps/{APP_ID}.png"
        ));
        std::fs::create_dir_all(dst.parent().context("no parent")?)?;
        std::fs::copy(png_path(*size), &dst)
            .with_context(|| format!("copying icon {size} (run `cargo xtask icons`?)"))?;
    }
    write(
        &prefix.join(format!("share/applications/{APP_ID}.desktop")),
        &desktop_entry(exec, version),
    )?;
    write(
        &prefix.join(format!("share/mime/packages/{APP_ID}.xml")),
        &mime_xml(),
    )
}

/// Build `dist/<name>/AppDir`, optionally an AppImage, and `dist/<name>.tar.gz`.
pub fn package(dist: &Path, bin_dir: &Path, version: &str, deploy: bool) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let appdir = dist.join("AppDir");
    let usr = appdir.join("usr");
    std::fs::create_dir_all(usr.join("bin"))?;
    for entry in std::fs::read_dir(bin_dir)? {
        let p = entry?.path();
        if let Some(n) = p.file_name() {
            std::fs::copy(&p, usr.join("bin").join(n))?;
        }
    }
    install_data(&usr, APP_ID, version)?;
    write(
        &appdir.join(format!("{APP_ID}.desktop")),
        &desktop_entry(APP_ID, version),
    )?;
    std::fs::copy(png_path(256), appdir.join(format!("{APP_ID}.png")))?;
    write(&appdir.join("AppRun"), apprun())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            appdir.join("AppRun"),
            std::fs::Permissions::from_mode(0o755),
        )?;
    }

    match (deploy, which("linuxdeploy")) {
        (true, Some(ld)) => {
            let mut cmd = Command::new(ld);
            cmd.current_dir(dist)
                .env("QML_SOURCES_PATHS", workspace_root().join("qml"))
                .env("VERSION", version)
                .arg("--appdir")
                .arg(&appdir)
                .args(["--plugin", "qt", "--output", "appimage"]);
            run(&mut cmd).context("linuxdeploy failed (needs linuxdeploy-plugin-qt on PATH)")?;
        }
        (true, None) => notes.push(
            "linuxdeploy not on PATH: AppDir holds plain copies, Qt is NOT bundled (the app uses \
             the system Qt 6) and no AppImage was built"
                .into(),
        ),
        (false, _) => notes.push("--no-deploy: no linuxdeploy / AppImage".into()),
    }

    if which("tar").is_some() {
        let name = dist.file_name().context("dist has no name")?;
        let tgz = dist.with_extension("tar.gz");
        run(Command::new("tar")
            .arg("-czf")
            .arg(&tgz)
            .arg("-C")
            .arg(dist.parent().context("dist has no parent")?)
            .arg(name))?;
        notes.push(format!("archive: {}", tgz.display()));
    }
    notes.push("UNVERIFIED: the Linux packaging path was not run on Linux".into());
    Ok(notes)
}

/// `cargo xtask install` on Linux: binaries to `~/.local/bin`, desktop entry, icons, mime type.
pub fn install(dist: &Path, version: &str) -> Result<()> {
    let home = std::env::var_os("HOME").context("HOME is not set")?;
    let prefix = PathBuf::from(home).join(".local");
    let bin = prefix.join("bin");
    std::fs::create_dir_all(&bin)?;
    for entry in std::fs::read_dir(dist.join("bin"))? {
        let p = entry?.path();
        if let Some(n) = p.file_name() {
            // Replace via remove so a running binary does not give ETXTBSY.
            let _ = std::fs::remove_file(bin.join(n));
            std::fs::copy(&p, bin.join(n))?;
        }
    }
    let exec = bin.join("orpheus");
    install_data(&prefix, &exec.display().to_string(), version)?;
    // Best effort cache refreshes; absent tools are fine.
    let share = prefix.join("share");
    let _ = Command::new("update-desktop-database")
        .arg(share.join("applications"))
        .status();
    let _ = Command::new("update-mime-database")
        .arg(share.join("mime"))
        .status();
    let _ = Command::new("gtk-update-icon-cache")
        .args(["-f", "-t"])
        .arg(share.join("icons/hicolor"))
        .status();
    println!(
        "installed to {} (make sure ~/.local/bin is on PATH)",
        prefix.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bld_22_desktop_entry_has_required_keys() {
        let d = desktop_entry("/home/u/.local/bin/orpheus", "0.1.0");
        assert!(d.starts_with("[Desktop Entry]\n"));
        for k in [
            "Type=Application",
            "Name=Orpheus",
            "Exec=/home/u/.local/bin/orpheus %f",
            "Icon=orpheus",
            "Terminal=false",
            "MimeType=application/x-orpheus-show;",
        ] {
            assert!(d.lines().any(|l| l == k), "missing {k}");
        }
        assert!(d.contains("Categories=") && d.contains(";\n"));
    }

    #[test]
    fn bld_22_mime_xml_declares_sdshow_glob() {
        let m = mime_xml();
        assert!(m.contains("type=\"application/x-orpheus-show\""));
        assert!(m.contains("<glob pattern=\"*.sdshow\"/>"));
        assert!(m.contains("<mime-info"));
    }

    #[test]
    fn bld_22_apprun_execs_the_bundled_binary() {
        assert!(apprun().starts_with("#!/bin/sh"));
        assert!(apprun().contains("usr/bin/orpheus"));
    }
}

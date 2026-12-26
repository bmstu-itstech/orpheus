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

/// `install.sh` bundled inside the Linux `.tar.gz` archive for non-Debian distros.
pub fn install_script() -> &'static str {
    "#!/usr/bin/env bash\n\
     set -euo pipefail\n\
     DIR=\"$(cd \"$(dirname \"${BASH_SOURCE[0]}\")\" && pwd)\"\n\
     PREFIX=\"${PREFIX:-$HOME/.local}\"\n\
     mkdir -p \"$PREFIX/opt/orpheus\" \"$PREFIX/bin\" \"$PREFIX/share/applications\" \"$PREFIX/share/mime/packages\"\n\
     cp -a \"$DIR/AppDir/.\" \"$PREFIX/opt/orpheus/\"\n\
     ln -sf \"$PREFIX/opt/orpheus/AppRun\" \"$PREFIX/bin/orpheus\"\n\
     if [ -d \"$DIR/AppDir/usr/share/icons\" ]; then\n\
       mkdir -p \"$PREFIX/share/icons\"\n\
       cp -a \"$DIR/AppDir/usr/share/icons/.\" \"$PREFIX/share/icons/\"\n\
     fi\n\
     sed \"s|^Exec=.*|Exec=$PREFIX/bin/orpheus %f|\" \"$DIR/AppDir/orpheus.desktop\" > \"$PREFIX/share/applications/orpheus.desktop\"\n\
     if [ -f \"$DIR/AppDir/usr/share/mime/packages/orpheus.xml\" ]; then\n\
       cp \"$DIR/AppDir/usr/share/mime/packages/orpheus.xml\" \"$PREFIX/share/mime/packages/orpheus.xml\"\n\
     fi\n\
     command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database \"$PREFIX/share/applications\" || true\n\
     command -v update-mime-database >/dev/null 2>&1 && update-mime-database \"$PREFIX/share/mime\" || true\n\
     echo \"Orpheus installed to $PREFIX (launch from your application menu or run $PREFIX/bin/orpheus)\"\n"
}

fn deb_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => other,
    }
}

/// Build a `.deb` package from `AppDir` installing into `/opt/orpheus` + `/usr/bin/orpheus`.
fn build_deb(dist: &Path, appdir: &Path, version: &str) -> Result<Option<PathBuf>> {
    let Some(dpkg_deb) = which("dpkg-deb") else {
        return Ok(None);
    };
    let arch = deb_arch();
    // Debian version replaces `-beta.1` with `~beta.1` so 1.0.0~beta.1 sorts before 1.0.0.
    let deb_ver = version.replace('-', "~");
    let staging = dist.join(".deb-root");
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    let opt = staging.join("opt/orpheus");
    let usr = staging.join("usr");
    std::fs::create_dir_all(staging.join("DEBIAN"))?;
    std::fs::create_dir_all(&opt)?;
    std::fs::create_dir_all(usr.join("bin"))?;
    copy_dir_all(appdir, &opt)?;
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/opt/orpheus/AppRun", usr.join("bin/orpheus"))?;
    }
    install_data(&usr, "/usr/bin/orpheus", version)?;
    let control = format!(
        "Package: orpheus\n\
         Version: {deb_ver}\n\
         Section: sound\n\
         Priority: optional\n\
         Architecture: {arch}\n\
         Maintainer: Orpheus contributors <https://github.com/bmstu-itstech/orpheus>\n\
         Description: Open-source show controller for audio, video, and presentations\n\
         \x20 Cue-based audio, multi-screen video, PDF/PPTX presentation playback,\n\
         \x20 boards, timelines, and OSC/MIDI/HTTP control for live events.\n"
    );
    write(&staging.join("DEBIAN/control"), &control)?;
    let out_dir = dist.parent().unwrap_or(dist);
    let deb_path = out_dir.join(format!(
        "Orpheus-{version}-linux-{}.deb",
        if arch == "amd64" { "x64" } else { arch }
    ));
    run(Command::new(dpkg_deb)
        .args(["--build", "--root-owner-group"])
        .arg(&staging)
        .arg(&deb_path))
    .context("dpkg-deb failed")?;
    let _ = std::fs::remove_dir_all(&staging);
    Ok(Some(deb_path))
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_symlink() {
            #[cfg(unix)]
            {
                let target = std::fs::read_link(&from)?;
                std::os::unix::fs::symlink(target, &to)?;
            }
        } else if ty.is_dir() {
            copy_dir_all(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Build `dist/<name>/AppDir`, `.deb` (when `dpkg-deb` is available), and `dist/<name>.tar.gz`.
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
                .env("NO_STRIP", "true")
                .arg("--appdir")
                .arg(&appdir)
                .args(["--plugin", "qt"]);
            run(&mut cmd).context("linuxdeploy failed (needs linuxdeploy-plugin-qt on PATH)")?;
        }
        (true, None) => notes.push(
            "linuxdeploy not on PATH: AppDir holds plain copies, Qt is NOT bundled (the app uses \
             the system Qt 6)"
                .into(),
        ),
        (false, _) => notes.push("--no-deploy: skipped linuxdeploy".into()),
    }

    write(&dist.join("install.sh"), install_script())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            dist.join("install.sh"),
            std::fs::Permissions::from_mode(0o755),
        )?;
    }

    if let Some(deb) = build_deb(dist, &appdir, version)? {
        notes.push(format!("deb: {}", deb.display()));
    }

    if which("tar").is_some() {
        let name = dist.file_name().context("dist has no name")?;
        let mut tgz_name = name.to_os_string();
        tgz_name.push(".tar.gz");
        let tgz = dist.with_file_name(tgz_name);
        run(Command::new("tar")
            .arg("-czf")
            .arg(&tgz)
            .arg("-C")
            .arg(dist.parent().context("dist has no parent")?)
            .arg(name))?;
        notes.push(format!("archive: {}", tgz.display()));
    }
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

//! macOS part of `cargo xtask package` (§18.3): assemble `Orpheus.app` around the release
//! binary and deploy Qt into it with `macdeployqt`.
//!
//! Also: icon (`Orpheus.icns`), `.sdshow` document type, `.dmg` (hdiutil) and `install`.
//!
//! Not automated yet: code signing / notarization (Q-3), bundling libmpv / PDFium.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::util::{default_qmake, run, workspace_root};

/// Bundle identifier of the application.
pub const BUNDLE_ID: &str = "show.orpheus.Orpheus";
/// Uniform type identifier of a `<Name>.sdshow` project folder (a package for Finder).
pub const SHOW_UTI: &str = "show.orpheus.sdshow";

/// What [`assemble_app`] produced.
#[derive(Debug)]
pub struct AppBundle {
    pub path: PathBuf,
    /// `true` when macdeployqt ran successfully (Qt frameworks are inside the bundle).
    pub qt_deployed: bool,
    pub notes: Vec<String>,
}

/// `Info.plist` for the bundle. `version` is the Cargo version (`0.1.0-dev` → short `0.1.0`).
pub fn info_plist(executable: &str, version: &str) -> String {
    let short = version.split(['-', '+']).next().unwrap_or(version);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>Orpheus</string>
	<key>CFBundleExecutable</key>
	<string>{executable}</string>
	<key>CFBundleIdentifier</key>
	<string>{BUNDLE_ID}</string>
	<key>CFBundleIconFile</key>
	<string>Orpheus</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>Orpheus</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>{short}</string>
	<key>CFBundleVersion</key>
	<string>{version}</string>
	<key>CFBundleDocumentTypes</key>
	<array>
		<dict>
			<key>CFBundleTypeName</key>
			<string>Orpheus Show</string>
			<key>CFBundleTypeRole</key>
			<string>Editor</string>
			<key>LSHandlerRank</key>
			<string>Owner</string>
			<key>LSItemContentTypes</key>
			<array>
				<string>{SHOW_UTI}</string>
			</array>
			<key>LSTypeIsPackage</key>
			<true/>
		</dict>
	</array>
	<key>UTExportedTypeDeclarations</key>
	<array>
		<dict>
			<key>UTTypeConformsTo</key>
			<array>
				<string>com.apple.package</string>
			</array>
			<key>UTTypeDescription</key>
			<string>Orpheus Show</string>
			<key>UTTypeIdentifier</key>
			<string>{SHOW_UTI}</string>
			<key>UTTypeTagSpecification</key>
			<dict>
				<key>public.filename-extension</key>
				<array>
					<string>orpheus</string>
					<string>orpheusshow</string>
					<string>sdshow</string>
				</array>
			</dict>
		</dict>
	</array>
	<key>LSMinimumSystemVersion</key>
	<string>12.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSLocalNetworkUsageDescription</key>
	<string>Orpheus использует локальную сеть, чтобы телефон мог подключиться к пульту плеера и презентации.</string>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
	<key>NSSupportsAutomaticGraphicsSwitching</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// Bundle identifier stored in an `.app`'s Info.plist (`plutil`), if readable.
fn bundle_id_of(app: &Path) -> Option<String> {
    crate::util::capture(
        "plutil",
        [
            std::ffi::OsStr::new("-extract"),
            "CFBundleIdentifier".as_ref(),
            "raw".as_ref(),
            "-o".as_ref(),
            "-".as_ref(),
            app.join("Contents/Info.plist").as_os_str(),
        ],
    )
}

/// May `existing` be replaced by our bundle? Only a bundle with our identifier may.
pub fn may_overwrite(existing_bundle_id: Option<&str>) -> bool {
    existing_bundle_id == Some(BUNDLE_ID)
}

/// `.dmg` with the drag-to-Applications layout: `Orpheus.app` + a symlink to `/Applications`.
pub fn make_dmg(app: &Path, dmg: &Path) -> Result<()> {
    let mut stage_name = dmg.file_name().unwrap_or_default().to_os_string();
    stage_name.push(".staging");
    let stage = dmg.with_file_name(stage_name);
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    std::fs::create_dir_all(&stage)?;
    run(Command::new("ditto")
        .arg(app)
        .arg(stage.join("Orpheus.app")))?;
    run(Command::new("ln")
        .args(["-s", "/Applications"])
        .arg(stage.join("Applications")))?;
    if dmg.exists() {
        std::fs::remove_file(dmg)?;
    }
    let res = run(Command::new("hdiutil")
        .args([
            "create", "-volname", "Orpheus", "-fs", "HFS+", "-format", "UDZO", "-ov",
        ])
        .arg("-srcfolder")
        .arg(&stage)
        .arg(dmg));
    let _ = std::fs::remove_dir_all(&stage);
    res
}

/// Copy `app` to `<apps_dir>/Orpheus.app`, replacing an older Orpheus (same bundle id) only.
pub fn install_app(app: &Path, apps_dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(apps_dir)
        .with_context(|| format!("creating {}", apps_dir.display()))?;
    let dest = apps_dir.join("Orpheus.app");
    if dest.exists() {
        let id = bundle_id_of(&dest);
        if !may_overwrite(id.as_deref()) {
            anyhow::bail!(
                "{} exists and is not Orpheus (bundle id {:?}); not overwriting",
                dest.display(),
                id
            );
        }
        std::fs::remove_dir_all(&dest)
            .with_context(|| format!("removing the old {}", dest.display()))?;
    }
    run(Command::new("ditto").arg(app).arg(&dest))?;
    // Let Launch Services pick up the icon and the .sdshow type right away (best effort).
    let lsregister = "/System/Library/Frameworks/CoreServices.framework/Frameworks/\
                      LaunchServices.framework/Support/lsregister";
    let _ = Command::new(lsregister).arg("-f").arg(&dest).status();
    let _ = Command::new("touch").arg(&dest).status();
    Ok(dest)
}

/// `macdeployqt` next to `$QMAKE`, else the Homebrew default, else `PATH`.
fn find_macdeployqt() -> Option<PathBuf> {
    let from_qmake = std::env::var_os("QMAKE")
        .map(PathBuf::from)
        .or_else(default_qmake)
        .and_then(|q| q.parent().map(Path::to_path_buf));
    let mut dirs: Vec<PathBuf> = from_qmake.into_iter().collect();
    dirs.push(PathBuf::from("/opt/homebrew/opt/qt/bin"));
    for d in dirs {
        for name in ["macdeployqt", "macdeployqt6"] {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    crate::util::which("macdeployqt").or_else(|| crate::util::which("macdeployqt6"))
}

/// Build `<dist>/Orpheus.app` from `app_binary`; run macdeployqt unless `deploy` is false.
pub fn assemble_app(
    dist: &Path,
    app_binary: &Path,
    version: &str,
    deploy: bool,
) -> Result<AppBundle> {
    let app = dist.join("Orpheus.app");
    let contents = app.join("Contents");
    let macos = contents.join("MacOS");
    std::fs::create_dir_all(&macos)?;
    std::fs::create_dir_all(contents.join("Resources"))?;
    let exe = app_binary
        .file_name()
        .and_then(|n| n.to_str())
        .context("app binary has no file name")?
        .to_owned();
    std::fs::copy(app_binary, macos.join(&exe))
        .with_context(|| format!("copying {}", app_binary.display()))?;
    std::fs::write(contents.join("Info.plist"), info_plist(&exe, version))?;
    std::fs::write(contents.join("PkgInfo"), "APPL????")?;
    let icon = workspace_root().join("assets/icons/orpheus.icns");
    let mut notes = Vec::new();
    if icon.is_file() {
        std::fs::copy(&icon, contents.join("Resources/Orpheus.icns"))?;
    } else {
        notes.push("no assets/icons/orpheus.icns (run `cargo xtask icons`) — the bundle uses the generic icon".into());
    }

    let mut qt_deployed = false;
    if !deploy {
        notes.push(
            "--no-deploy: Qt was not copied into the bundle (runs only where Qt is installed)"
                .into(),
        );
    } else if let Some(mdq) = find_macdeployqt() {
        let qmldir = workspace_root().join("qml");
        run(Command::new(&mdq)
            .arg(&app)
            .arg(format!("-qmldir={}", qmldir.display()))
            .arg("-always-overwrite"))
        .context("macdeployqt failed")?;
        let fixed = fix_dylib_links(&contents)?;
        remove_dangling_links(&contents)?;
        if fixed > 0 {
            println!("package: fixed {fixed} library link(s)/plugin(s) macdeployqt left broken");
        }
        ensure_rpath(&macos.join(&exe), "@executable_path/../Frameworks")?;
        // install_name_tool invalidates signatures; Apple Silicon refuses to load unsigned
        // or broken-signature code, so re-sign ad hoc (no identity, no notarization).
        run(Command::new("codesign")
            .args(["--force", "--deep", "--sign", "-"])
            .arg(&app))
        .context("ad-hoc codesign failed")?;
        run(Command::new("codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app))?;
        qt_deployed = true;
    } else {
        notes.push(
            "macdeployqt not found (set QMAKE to a Qt 6 qmake): the bundle links to the \
             system Qt and is not portable"
                .into(),
        );
    }
    notes.push("not done: code signing/notarization (Q-3), libmpv and PDFium bundling".into());
    Ok(AppBundle {
        path: app,
        qt_deployed,
        notes,
    })
}

/// Ensure `bin` has `rpath` in its `LC_RPATH` list so `@rpath/Qt*.framework/...` resolves
/// inside `Orpheus.app/Contents/Frameworks` even when `macdeployqt` does not add it.
fn ensure_rpath(bin: &Path, rpath: &str) -> Result<()> {
    let want = format!("path {rpath} ");
    let has = crate::util::capture("otool", [std::ffi::OsStr::new("-l"), bin.as_os_str()])
        .is_some_and(|out| out.lines().any(|l| l.trim().starts_with(&want)));
    if !has {
        run(Command::new("install_name_tool")
            .args(["-add_rpath", rpath])
            .arg(bin))
        .context("install_name_tool -add_rpath failed")?;
    }
    Ok(())
}

/// Dependency of a Mach-O file that should point into `Contents/Frameworks/` but does not:
/// `@rpath/libX.dylib` (macdeployqt keeps Homebrew's `@loader_path/../lib` rpath, which does
/// not exist in the bundle) or an absolute path outside the system locations.
pub fn needs_rewrite(dep: &str) -> bool {
    if dep.contains(".framework/") {
        return false;
    }
    if dep.starts_with("@rpath/") {
        return true;
    }
    dep.starts_with('/') && !dep.starts_with("/usr/lib/") && !dep.starts_with("/System/")
}

/// Rewrite links macdeployqt missed (seen with Homebrew brotli/webp) to
/// `@executable_path/../Frameworks/<name>`; also fix bundled dylib install names.
/// Returns how many links were changed.
fn fix_dylib_links(contents: &Path) -> Result<usize> {
    let frameworks = contents.join("Frameworks");
    let mut files = Vec::new();
    collect_files(contents, &mut files);
    let mut changed = 0;
    for f in files {
        let Some(out) = crate::util::capture("otool", [std::ffi::OsStr::new("-L"), f.as_os_str()])
        else {
            continue;
        };
        if f.starts_with(contents.join("PlugIns")) {
            if let Some(missing) = missing_framework(&out, &frameworks) {
                // An optional Qt plugin whose framework macdeployqt could not deploy
                // (virtual keyboard, Qt3D scene2d): it could never load, so drop it.
                println!(
                    "package: removing {} (needs {missing}, not in the bundle)",
                    f.display()
                );
                std::fs::remove_file(&f).with_context(|| format!("removing {}", f.display()))?;
                changed += 1;
                continue;
            }
        }
        let is_bundled_dylib =
            f.parent() == Some(frameworks.as_path()) && f.extension().is_some_and(|e| e == "dylib");
        for (i, line) in out.lines().skip(1).enumerate() {
            let dep = line.trim().split(" (").next().unwrap_or_default();
            if !needs_rewrite(dep) {
                continue;
            }
            let Some(name) = Path::new(dep).file_name() else {
                continue;
            };
            if !frameworks.join(name).is_file() {
                continue;
            }
            let new = format!("@executable_path/../Frameworks/{}", name.to_string_lossy());
            let mut cmd = Command::new("install_name_tool");
            if i == 0 && is_bundled_dylib && f.file_name() == Some(name) {
                cmd.arg("-id").arg(&new);
            } else {
                cmd.arg("-change").arg(dep).arg(&new);
            }
            run(cmd.arg(&f))?;
            changed += 1;
        }
    }
    Ok(changed)
}

fn remove_dangling_links(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let e = entry?;
        let ty = e.file_type()?;
        if ty.is_symlink() && !e.path().exists() {
            std::fs::remove_file(e.path())?;
        } else if ty.is_dir() {
            remove_dangling_links(&e.path())?;
        }
    }
    Ok(())
}

/// First `@rpath/<Name>.framework/...` dependency in `otool -L` output whose framework is not
/// in `frameworks`.
fn missing_framework(otool_out: &str, frameworks: &Path) -> Option<String> {
    otool_out.lines().skip(1).find_map(|line| {
        let dep = line.trim().strip_prefix("@rpath/")?;
        let fw = dep.split('/').next()?;
        (fw.ends_with(".framework") && !frameworks.join(fw).exists()).then(|| fw.to_owned())
    })
}

/// Regular files under `dir` that look like Mach-O binaries (dylibs, executables).
fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_files(&p, out);
        } else if is_macho(&p) {
            out.push(p);
        }
    }
}

fn is_macho(p: &Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 4];
    std::fs::File::open(p)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && matches!(
            u32::from_le_bytes(magic),
            0xfeed_facf | 0xfeed_face | 0xbeba_feca | 0xcafe_babe
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bld_02_info_plist_has_bundle_keys_and_short_version() {
        let p = info_plist("orpheus", "0.1.0-dev");
        assert!(p.contains("<key>CFBundleExecutable</key>\n\t<string>orpheus</string>"));
        assert!(p.contains(BUNDLE_ID));
        assert!(p.contains("<key>CFBundleShortVersionString</key>\n\t<string>0.1.0</string>"));
        assert!(p.contains("<key>CFBundleVersion</key>\n\t<string>0.1.0-dev</string>"));
        assert!(p.contains("NSHighResolutionCapable"));
    }

    #[test]
    fn bld_21_info_plist_has_icon_and_sdshow_type() {
        let p = info_plist("orpheus", "0.1.0");
        assert!(p.contains("<key>CFBundleIconFile</key>\n\t<string>Orpheus</string>"));
        assert!(p.contains("<key>CFBundleDocumentTypes</key>"));
        assert!(p.contains("<key>UTExportedTypeDeclarations</key>"));
        assert!(p.contains("<string>sdshow</string>"));
        assert_eq!(p.matches(SHOW_UTI).count(), 2);
        assert!(!p.contains("{SHOW_UTI}"));
    }

    #[test]
    fn bld_21_only_our_bundle_id_may_be_overwritten() {
        assert!(may_overwrite(Some("show.orpheus.Orpheus")));
        assert!(!may_overwrite(Some("com.example.Other")));
        assert!(!may_overwrite(None));
    }

    #[test]
    fn bld_02_only_out_of_bundle_dylib_links_are_rewritten() {
        assert!(needs_rewrite("@rpath/libbrotlicommon.1.dylib"));
        assert!(needs_rewrite(
            "/opt/homebrew/opt/brotli/lib/libbrotlicommon.1.dylib"
        ));
        assert!(!needs_rewrite("@rpath/QtCore.framework/Versions/A/QtCore"));
        assert!(!needs_rewrite("/usr/lib/libSystem.B.dylib"));
        assert!(!needs_rewrite(
            "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"
        ));
        assert!(!needs_rewrite(
            "@executable_path/../Frameworks/libpng16.16.dylib"
        ));
    }
}

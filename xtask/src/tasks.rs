//! `build`, `run`, `test`, `check`, `gen-schemas`, `package` (BLD-02, QA-01, BLD-11).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::util::{
    cargo, cargo_subcommand_available, host_platform, metadata, package, run, target_names,
    workspace_root,
};

/// Split `args` at the first `--`: (our args, passthrough args).
pub fn split_passthrough(args: &[String]) -> (Vec<String>, Vec<String>) {
    match args.iter().position(|a| a == "--") {
        Some(i) => (args[..i].to_vec(), args[i + 1..].to_vec()),
        None => (args.to_vec(), Vec::new()),
    }
}

/// `cargo xtask build [--release] [extra cargo args]`
pub fn build(args: &[String]) -> Result<()> {
    run(cargo().arg("build").args(args))
}

/// Where `cargo xtask demo` / `run` put the generated demo show.
fn demo_path() -> PathBuf {
    workspace_root()
        .join("target")
        .join("demo")
        .join("Demo.sdshow")
}

/// `cargo xtask demo [--force]` — generate the demo show (via `sd-cli demo`).
pub fn demo(args: &[String]) -> Result<()> {
    let path = demo_path();
    run(cargo()
        .args([
            "run",
            "--quiet",
            "-p",
            "sd-cli",
            "--bin",
            "orpheus-cli",
            "--",
            "demo",
        ])
        .arg(&path)
        .args(args))
}

/// `cargo xtask run [--release] [-- app args]` — runs the `sd-app` binary. Without app args
/// it opens the demo show, generating it on first use.
pub fn run_app(args: &[String]) -> Result<()> {
    let (ours, mut app) = split_passthrough(args);
    let names_project = |a: &String| a.ends_with(".sdshow") || Path::new(a).is_dir();
    if !app.iter().any(names_project) {
        let path = demo_path();
        if !path.join("show.json").is_file() {
            demo(&[])?;
        }
        app.insert(0, path.display().to_string());
    }
    let mut cmd = cargo();
    cmd.args(["run", "-p", "sd-app"]).args(&ours);
    if !app.is_empty() {
        cmd.arg("--").args(&app);
    }
    run(&mut cmd)
}

/// `cargo xtask test [extra cargo args]`
pub fn test(args: &[String]) -> Result<()> {
    run(cargo().args(["test", "--workspace"]).args(args))
}

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Passed,
    Failed(String),
    Skipped(String),
}

fn step(name: &str, f: impl FnOnce() -> Result<Outcome>) -> (String, Outcome) {
    println!("\n━━ {name} ━━");
    let outcome = f().unwrap_or_else(|e| Outcome::Failed(format!("{e:#}")));
    (name.to_owned(), outcome)
}

fn cmd_outcome(cmd: &mut Command) -> Result<Outcome> {
    Ok(match run(cmd) {
        Ok(()) => Outcome::Passed,
        Err(e) => Outcome::Failed(format!("{e:#}")),
    })
}

/// All `*.qml` files under `dir` (recursive).
fn qml_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(qml_files(&p));
        } else if p.extension().is_some_and(|x| x == "qml") {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// `cargo xtask check [--strict]` — everything CI runs (QA-01). Missing optional tools are
/// reported as skipped unless `--strict`.
pub fn check(args: &[String]) -> Result<()> {
    let strict = args.iter().any(|a| a == "--strict");
    if let Some(bad) = args.iter().find(|a| a.as_str() != "--strict") {
        bail!("unknown check option `{bad}` (expected --strict)");
    }
    let mut results = vec![
        step("rustfmt", || {
            cmd_outcome(cargo().args(["fmt", "--all", "--", "--check"]))
        }),
        step("clippy", || {
            cmd_outcome(cargo().args([
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ]))
        }),
        step("tests", || {
            cmd_outcome(cargo().args(["test", "--workspace"]))
        }),
        step("check-deps", || {
            crate::deps::run()?;
            Ok(Outcome::Passed)
        }),
    ];
    results.push(step("cargo deny", || {
        if !cargo_subcommand_available("deny") {
            return Ok(Outcome::Skipped(
                "cargo-deny not installed (cargo install --locked cargo-deny)".into(),
            ));
        }
        cmd_outcome(cargo().args(["deny", "check"]))
    }));
    results.push(step("cargo audit", || {
        if !cargo_subcommand_available("audit") {
            return Ok(Outcome::Skipped(
                "cargo-audit not installed (cargo install --locked cargo-audit)".into(),
            ));
        }
        cmd_outcome(cargo().arg("audit"))
    }));
    results.push(step("qmllint", || {
        let files = qml_files(&workspace_root().join("qml"));
        if files.is_empty() {
            return Ok(Outcome::Passed); // nothing to lint yet — not a skip
        }
        let Some(qmllint) = crate::qt::find_qmllint() else {
            return Ok(Outcome::Skipped(
                "qmllint not found (part of Qt 6 declarative tools)".into(),
            ));
        };
        cmd_outcome(
            Command::new(qmllint)
                .arg("-I")
                .arg(
                    Path::new(
                        metadata()?["target_directory"]
                            .as_str()
                            .context("missing target directory")?,
                    )
                    .join("cxxqt/qml_modules"),
                )
                .args(&files)
                .current_dir(workspace_root()),
        )
    }));

    println!("\n━━ summary ━━");
    let mut failed = Vec::new();
    for (name, outcome) in &results {
        match outcome {
            Outcome::Passed => println!("  [pass] {name}"),
            Outcome::Skipped(why) => {
                println!("  [skip] {name}: {why}");
                if strict {
                    failed.push(format!("{name} (skipped under --strict)"));
                }
            }
            Outcome::Failed(why) => {
                println!("  [FAIL] {name}: {why}");
                failed.push(name.clone());
            }
        }
    }
    if failed.is_empty() {
        println!("check: OK");
        Ok(())
    } else {
        bail!("check failed: {}", failed.join(", "))
    }
}

/// `cargo xtask gen-schemas` — ARC-16, PLG-24. Runs `gen-schemas` in sd-model and
/// `gen-plugin-schemas` in sd-plugin-api to populate `docs/api` and `sdk/schemas`.
pub fn gen_schemas(args: &[String]) -> Result<()> {
    let meta = metadata()?;
    let out = workspace_root().join("docs").join("api");
    std::fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;

    let has_model = package(&meta, "sd-model").is_some_and(|p| {
        target_names(p, "example")
            .iter()
            .any(|n| n == "gen-schemas")
    });
    if has_model {
        run(cargo()
            .args(["run", "-p", "sd-model", "--example", "gen-schemas", "--"])
            .arg(&out)
            .args(args))?;
    }

    let has_plugin_api = package(&meta, "sd-plugin-api").is_some_and(|p| {
        target_names(p, "example")
            .iter()
            .any(|n| n == "gen-plugin-schemas")
    });
    if has_plugin_api {
        let sdk_schemas = workspace_root().join("sdk").join("schemas");
        std::fs::create_dir_all(&sdk_schemas)
            .with_context(|| format!("creating {}", sdk_schemas.display()))?;

        run(cargo()
            .args([
                "run",
                "-p",
                "sd-plugin-api",
                "--example",
                "gen-plugin-schemas",
                "--",
            ])
            .arg(&out)
            .args(args))?;

        for entry in std::fs::read_dir(&out)? {
            let entry = entry?;
            let name = entry.file_name();
            let s = name.to_string_lossy();
            if s.starts_with("plugin-") && s.ends_with(".schema.json") {
                std::fs::copy(entry.path(), sdk_schemas.join(&name))?;
            }
        }
    }

    Ok(())
}

/// `cargo xtask portable [--output PATH]` — build a single self-contained portable executable
/// in `dist/Orpheus-<ver>-<platform>-portable[.exe]` via `packaging/portable/pack.py`.
pub fn portable(args: &[String]) -> Result<()> {
    let mut output: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--output" | "-o" => {
                i += 1;
                let p = args.get(i).context("--output requires a path")?;
                output = Some(PathBuf::from(p));
            }
            bad => bail!("unknown portable option `{bad}` (expected --output PATH)"),
        }
        i += 1;
    }
    let meta = metadata()?;
    let version = package(&meta, "sd-app")
        .and_then(|p| p["version"].as_str())
        .context("no version")?;
    let root = workspace_root();
    let dist = root.join("dist");
    std::fs::create_dir_all(&dist)?;
    let out = output.unwrap_or_else(|| {
        dist.join(format!(
            "Orpheus-{version}-{}-portable{}",
            host_platform(),
            std::env::consts::EXE_SUFFIX
        ))
    });
    let stage = dist.join(format!(".portable-stage-{}", host_platform()));
    if stage.exists() {
        std::fs::remove_dir_all(&stage)?;
    }
    portable_stage(&[stage.display().to_string()])?;
    for doc in ["LICENSE", "THIRD_PARTY_NOTICES.md"] {
        std::fs::copy(root.join(doc), stage.join(doc))
            .with_context(|| format!("copying {doc} into portable stage"))?;
    }
    let python = crate::util::which("python3")
        .or_else(|| crate::util::which("python"))
        .context("python3 is required to pack the portable launcher")?;
    if crate::util::which("go").is_none() {
        bail!("Go 1.24+ is required to compile the portable launcher");
    }
    let res = run(Command::new(python)
        .arg(root.join("packaging/portable/pack.py"))
        .arg("--allow-partial")
        .arg(&stage)
        .arg(&out));
    let _ = std::fs::remove_dir_all(&stage);
    res?;
    println!("\nportable: {}", out.display());
    Ok(())
}

/// `cargo xtask portable-stage DIR` — release build + Qt deploy into a new staging directory.
pub fn portable_stage(args: &[String]) -> Result<()> {
    let [dir] = args else {
        bail!("portable-stage needs a new staging directory");
    };
    let stage = PathBuf::from(dir);
    std::fs::create_dir(&stage).context("portable staging directory must be new")?;
    let stage = stage.canonicalize()?;
    run(cargo().args(["build", "--release", "--locked", "-p", "sd-app"]))?;
    let meta = metadata()?;
    let exe = Path::new(
        meta["target_directory"]
            .as_str()
            .context("missing target directory")?,
    )
    .join("release")
    .join(format!("orpheus{}", std::env::consts::EXE_SUFFIX));
    let version = package(&meta, "sd-app")
        .and_then(|p| p["version"].as_str())
        .context("no version")?;
    match std::env::consts::OS {
        "macos" => {
            if !crate::package_macos::assemble_app(&stage, &exe, version, true)?.qt_deployed {
                bail!("portable release requires macdeployqt");
            }
        }
        "windows" => {
            let bin = stage.join("bin");
            std::fs::create_dir(&bin)?;
            let app = bin.join("orpheus.exe");
            std::fs::copy(exe, &app)?;
            let windeployqt = crate::package_windows::find_windeployqt()
                .context("portable release requires windeployqt on PATH or next to QMAKE")?;
            run(Command::new(windeployqt)
                .args(["--release", "--compiler-runtime", "--qmldir"])
                .arg(workspace_root().join("qml"))
                .arg(app))?;
        }
        "linux" => {
            let bin = stage.join("bin");
            std::fs::create_dir(&bin)?;
            std::fs::copy(exe, bin.join("orpheus"))?;
            let has_ld = crate::util::which("linuxdeploy").is_some();
            crate::package_linux::package(&stage, &bin, version, has_ld)?;
            std::fs::remove_dir_all(bin)?;
            for entry in std::fs::read_dir(&stage)? {
                let path = entry?.path();
                if path
                    .extension()
                    .is_some_and(|e| e == "AppImage" || e == "deb" || e == "gz")
                {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        other => bail!("unsupported platform {other}"),
    }
    Ok(())
}

pub fn package_dist(args: &[String]) -> Result<()> {
    let mut deploy = true;
    let mut dmg = true;
    for a in args {
        match a.as_str() {
            "--no-deploy" => deploy = false,
            "--no-dmg" => dmg = false,
            bad => bail!("unknown package option `{bad}`"),
        }
    }
    stage_package(deploy, dmg).map(|_| ())
}

/// `cargo xtask install [--user] [--no-deploy]`: package, then install for this OS
/// (macOS: Orpheus.app → /Applications or ~/Applications; Linux: ~/.local; Windows: installer).
pub fn install(args: &[String]) -> Result<()> {
    let mut deploy = true;
    let mut user = false;
    for a in args {
        match a.as_str() {
            "--no-deploy" => deploy = false,
            "--user" => user = true,
            bad => bail!("unknown install option `{bad}`"),
        }
    }
    let staged = stage_package(deploy, false)?;
    match std::env::consts::OS {
        "macos" => {
            let apps = if user {
                PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?)
                    .join("Applications")
            } else {
                PathBuf::from("/Applications")
            };
            let dest = crate::package_macos::install_app(&staged.dist.join("Orpheus.app"), &apps)?;
            println!("\ninstalled: {}", dest.display());
            println!("launch: open '{}'", dest.display());
            Ok(())
        }
        "windows" => crate::package_windows::install(&staged.dist, &staged.version),
        _ => crate::package_linux::install(&staged.dist, &staged.version),
    }
}

/// Result of [`stage_package`].
pub struct Staged {
    pub dist: PathBuf,
    pub version: String,
}

fn stage_package(deploy: bool, dmg: bool) -> Result<Staged> {
    run(cargo().args(["build", "--release"]))?;

    let meta = metadata()?;
    let target_dir = meta["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .context("cargo metadata has no target_directory")?;
    let version = package(&meta, "sd-app")
        .and_then(|p| p["version"].as_str())
        .unwrap_or("0.0.0")
        .to_owned();
    let root = workspace_root();
    let name = format!("orpheus-{version}-{}", host_platform());
    let dist = root.join("dist").join(&name);
    if dist.exists() {
        std::fs::remove_dir_all(&dist).with_context(|| format!("cleaning {}", dist.display()))?;
    }
    std::fs::create_dir_all(dist.join("bin"))?;

    let mut copied = Vec::new();
    let mut app_binary = None;
    for pkg_name in ["sd-app", "sd-cli"] {
        let Some(pkg) = package(&meta, pkg_name) else {
            continue;
        };
        for bin in target_names(pkg, "bin") {
            let file = format!("{bin}{}", std::env::consts::EXE_SUFFIX);
            let src = target_dir.join("release").join(&file);
            if !src.is_file() {
                bail!("expected binary not found: {}", src.display());
            }
            std::fs::copy(&src, dist.join("bin").join(&file))
                .with_context(|| format!("copying {}", src.display()))?;
            copied.push(format!("bin/{file}"));
            if pkg_name == "sd-app" {
                app_binary = Some(src);
            }
        }
    }
    for doc in [
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "README.md",
        "CHANGELOG.md",
    ] {
        let src = root.join(doc);
        if src.is_file() {
            std::fs::copy(&src, dist.join(doc)).with_context(|| format!("copying {doc}"))?;
            copied.push(doc.to_owned());
        } else if doc == "LICENSE" || doc == "THIRD_PARTY_NOTICES.md" {
            bail!("{doc} is required in every package (§18.5) but is missing");
        }
    }
    let mut bundle = None;
    if std::env::consts::OS == "macos" {
        let bin = app_binary.context("sd-app has no binary target")?;
        let b = crate::package_macos::assemble_app(&dist, &bin, &version, deploy)?;
        // The GUI lives in the bundle; keep only the CLI tools in bin/.
        let file = bin
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        std::fs::remove_file(dist.join("bin").join(&file))
            .with_context(|| format!("removing bin/{file}"))?;
        copied.retain(|c| *c != format!("bin/{file}"));
        copied.push("Orpheus.app".into());
        if dmg {
            // Not `with_extension`: the folder name contains dots ("orpheus-0.1.0-…").
            let mut dmg_name = dist.file_name().unwrap_or_default().to_os_string();
            dmg_name.push(".dmg");
            let dmg_path = dist.with_file_name(dmg_name);
            crate::package_macos::make_dmg(&b.path, &dmg_path)?;
            println!("package: disk image {}", dmg_path.display());
        }
        bundle = Some(b);
    }
    let mut platform_notes = Vec::new();
    match std::env::consts::OS {
        "linux" => {
            platform_notes =
                crate::package_linux::package(&dist, &dist.join("bin"), &version, deploy)?;
        }
        "windows" => platform_notes = crate::package_windows::package(&dist, &version, deploy)?,
        _ => {}
    }

    println!(
        "\npackage: staged {} → {}",
        copied.join(", "),
        dist.display()
    );
    println!("\nplatform steps (§18.3):");
    if let Some(b) = &bundle {
        println!(
            "  - Orpheus.app: {} (Qt deployed: {})",
            b.path.display(),
            if b.qt_deployed { "yes" } else { "no" }
        );
        for n in &b.notes {
            println!("  - {n}");
        }
    }
    for n in &platform_notes {
        println!("  - {n}");
    }
    println!("  - not automated: code signing, libmpv/PDFium bundling, .deb, Flatpak");
    println!(
        "  (archives, SHA-256 checksums and the SBOM are produced by .github/workflows/release.yml)"
    );
    Ok(Staged { dist, version })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_passthrough_args() {
        let v = |s: &[&str]| s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            split_passthrough(&v(&["--release", "--", "show.sdshow"])),
            (v(&["--release"]), v(&["show.sdshow"]))
        );
        assert_eq!(
            split_passthrough(&v(&["--release"])),
            (v(&["--release"]), vec![])
        );
        assert_eq!(
            split_passthrough(&v(&["--", "--", "x"])),
            (vec![], v(&["--", "x"]))
        );
    }
}

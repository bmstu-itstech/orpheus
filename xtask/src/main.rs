//! `cargo xtask <command>` — one implementation of the project's automation for all three
//! operating systems (§7.1, BLD-01/02, §8.8 rule 7). Dependency-light on purpose:
//! std + anyhow + serde_json, no argument-parsing crate.

mod bootstrap;
mod deps;
mod icons;
mod package_linux;
mod package_macos;
mod package_windows;
mod qt;
mod tasks;
mod util;

use std::process::ExitCode;

use anyhow::Result;

const HELP: &str = "\
Orpheus build automation

USAGE:
    cargo xtask <COMMAND> [OPTIONS]

COMMANDS:
    bootstrap [--yes] [--strict]   Check prerequisites (Rust, C++ compiler, CMake, Ninja, Qt 6,
                                   libmpv, PDFium or poppler; optional LibreOffice, cargo-deny/audit,
                                   qmllint, mdBook) and print per-OS instructions. Installs
                                   nothing unless --yes is given.
    build [--release] [ARGS]       cargo build of the application crates
    run [--release] [-- ARGS]      Build and run the app (no project given: opens the demo show)
    demo [--force]                 Generate the demo show in target/demo/Demo.sdshow
    test [ARGS]                    cargo test --workspace
    check [--strict]               fmt --check, clippy -D warnings, tests, check-deps,
                                   cargo deny, cargo audit, qmllint (missing tools = skipped,
                                   or failures with --strict)
    check-deps                     Enforce module dependency rules (§8.8)
    gen-schemas                    Generate JSON schemas into docs/api (ARC-16)
    package [--no-deploy] [--no-dmg]
                                   Release build staged into dist/orpheus-<ver>-<platform>/
                                   macOS: Orpheus.app (+ .dmg), Linux: AppDir + .tar.gz,
                                   Windows: windeployqt + Inno Setup installer + zip
                                   (--no-deploy skips bundling Qt)
    install [--user] [--no-deploy] Package, then install: macOS → /Applications (--user:
                                   ~/Applications), Linux → ~/.local (app menu entry),
                                   Windows → per-user installer
    portable [--output PATH]       Build a single self-contained portable executable into dist/
    portable-stage DIR             Deploy the release GUI with Qt into a new staging folder
    icons                          Regenerate PNG sizes, orpheus.ico, orpheus.icns from
                                   assets/icons/orpheus-1024.png
    help                           Show this message
";

fn dispatch(args: &[String]) -> Result<()> {
    let Some((cmd, rest)) = args.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    match cmd.as_str() {
        "bootstrap" => bootstrap::run_bootstrap(rest),
        "build" => tasks::build(rest),
        "run" => tasks::run_app(rest),
        "demo" => tasks::demo(rest),
        "test" => tasks::test(rest),
        "check" => tasks::check(rest),
        "check-deps" => {
            if let Some(bad) = rest.first() {
                anyhow::bail!("check-deps takes no options (got `{bad}`)");
            }
            deps::run()
        }
        "gen-schemas" => tasks::gen_schemas(rest),
        "package" => tasks::package_dist(rest),
        "portable" => tasks::portable(rest),
        "portable-stage" => tasks::portable_stage(rest),
        "install" => tasks::install(rest),
        "icons" => icons::regenerate(rest),
        "help" | "-h" | "--help" => {
            print!("{HELP}");
            Ok(())
        }
        other => anyhow::bail!("unknown command `{other}`; run `cargo xtask help`"),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

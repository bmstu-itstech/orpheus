//! `sd-cli` — Orpheus command-line tool. See README.md.
//!
//! Exit codes: 0 = ok, 1 = validation errors found, 2 = could not run (I/O, bad project, …).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use sd_core::registry::Registries;
use sd_model::validate::{Severity, validate};
use sd_storage::project::PROJECT_EXTENSION;
use sd_storage::{LoadOptions, LoadedProject, StorageError, load_project};

#[derive(Debug, Parser)]
#[command(
    name = "sd-cli",
    version,
    about = "Orpheus stage-show controller: command-line tools"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Create a new project folder (`<path>.sdshow`) with default buses, player, screen and Cue List.
    New {
        path: PathBuf,
        /// Project name (default: folder name without extension).
        #[arg(long)]
        name: Option<String>,
    },
    /// Load a project and check it; exits with 1 if there are errors.
    Validate {
        path: PathBuf,
        /// Print issues as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print a summary of a project.
    Info { path: PathBuf },
    /// Run a show headless (not implemented yet).
    Run {
        path: PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<String>,
    },
    /// Render a project's audio offline into a file (not implemented yet).
    RenderAudio {
        path: PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<String>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            if let Some(se) = e.downcast_ref::<StorageError>() {
                eprintln!("hint: {}", se.hint());
            }
            ExitCode::from(2)
        }
    }
}

fn run(cmd: Cmd) -> Result<ExitCode> {
    match cmd {
        Cmd::New { path, name } => cmd_new(&path, name.as_deref()),
        Cmd::Validate { path, json } => cmd_validate(&path, json),
        Cmd::Info { path } => cmd_info(&path),
        Cmd::Run { .. } => not_implemented("run"),
        Cmd::RenderAudio { .. } => not_implemented("render-audio"),
    }
}

fn not_implemented(what: &str) -> Result<ExitCode> {
    eprintln!("`sd-cli {what}` is not implemented yet");
    Ok(ExitCode::from(2))
}

fn with_extension(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|e| e == PROJECT_EXTENSION) {
        path.to_path_buf()
    } else {
        let mut s = path.as_os_str().to_owned();
        s.push(".");
        s.push(PROJECT_EXTENSION);
        PathBuf::from(s)
    }
}

fn cmd_new(path: &Path, name: Option<&str>) -> Result<ExitCode> {
    let root = with_extension(path);
    let name = match name {
        Some(n) => n.to_owned(),
        None => root
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into()),
    };
    sd_storage::create_project(&root, &name)
        .with_context(|| format!("creating {}", root.display()))?;
    println!("created {}", root.display());
    Ok(ExitCode::SUCCESS)
}

fn open(path: &Path) -> Result<LoadedProject> {
    let loaded = load_project(path, &LoadOptions::new())
        .with_context(|| format!("opening {}", path.display()))?;
    for w in &loaded.warnings {
        eprintln!("warning: {w}");
    }
    Ok(loaded)
}

fn cmd_validate(path: &Path, as_json: bool) -> Result<ExitCode> {
    let loaded = open(path)?;
    let reg = Registries::with_builtins();
    let issues = validate(&loaded.document, &|k| reg.cue_kinds.contains(k));
    let errors = issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    if as_json {
        println!("{}", serde_json::to_string_pretty(&issues)?);
    } else {
        for i in &issues {
            let sev = match i.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            };
            println!("{sev}: {}: {}", i.location, i.message);
        }
        println!("{} error(s), {} warning(s)", errors, issues.len() - errors);
    }
    Ok(if errors > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn cmd_info(path: &Path) -> Result<ExitCode> {
    let loaded = open(path)?;
    let d = &loaded.document;
    println!("name:        {}", d.project.name);
    println!("id:          {}", d.project.id);
    println!(
        "schema:      v{}{}",
        d.project.schema_version,
        if loaded.read_only {
            " (newer than this app: read-only)"
        } else {
            ""
        }
    );
    println!(
        "created:     {} (app {})",
        d.project.created, d.project.app_version
    );
    println!("assets:      {}", d.library.assets.len());
    println!(
        "buses:       {}",
        d.buses
            .buses
            .iter()
            .map(|b| b.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    for p in &d.players {
        let items: usize = p.playlists.iter().map(|pl| pl.items.len()).sum();
        println!(
            "player:      {} ({} playlist(s), {} item(s))",
            p.name,
            p.playlists.len(),
            items
        );
    }
    for s in &d.screens {
        println!(
            "screen:      {} {}x{}@{} ({} layer(s))",
            s.name,
            s.width,
            s.height,
            s.fps,
            s.layers.len()
        );
    }
    println!("outputs:     {}", d.outputs.outputs.len());
    for s in &d.sequences {
        println!(
            "sequence:    {} [{:?}] ({} cue(s))",
            s.name,
            s.kind,
            s.all_cues().len()
        );
    }
    println!("mappings:    {}", d.mappings.mappings.len());
    println!(
        "plugins:     {}",
        d.project
            .plugins
            .iter()
            .map(|p| p.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_extension() {
        assert_eq!(
            with_extension(Path::new("a/Show")),
            PathBuf::from("a/Show.sdshow")
        );
        assert_eq!(
            with_extension(Path::new("a/Show.sdshow")),
            PathBuf::from("a/Show.sdshow")
        );
    }

    #[test]
    fn cli_parses_subcommands() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
        let c = Cli::try_parse_from(["sd-cli", "new", "x", "--name", "My show"]).unwrap();
        assert!(matches!(c.command, Cmd::New { name: Some(_), .. }));
        let c = Cli::try_parse_from(["sd-cli", "render-audio", "p", "--out", "a.wav"]).unwrap();
        assert!(matches!(c.command, Cmd::RenderAudio { .. }));
    }
}

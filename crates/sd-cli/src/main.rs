// `sd-cli` — Orpheus command-line tool. See README.md.
//
// Exit codes: 0 = ok, 1 = validation errors found, 2 = could not run (I/O, bad project, …).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use sd_core::registry::Registries;
use sd_model::validate::{Severity, validate};
use sd_storage::project::{LEGACY_PROJECT_EXTENSION, PROJECT_EXTENSION};
use sd_storage::{LoadOptions, LoadedProject, StorageError, load_project};

#[derive(Debug, Parser)]
#[command(
    name = "orpheus-cli",
    version,
    about = "Orpheus stage-show controller: command-line tools"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Create a new project folder (`<path>.orpheus`) with default buses, player, screen and Cue List.
    New {
        path: PathBuf,
        /// Project name (default: folder name without extension).
        #[arg(long)]
        name: Option<String>,
    },
    /// Create a ready-to-run demo show (tone WAVs, playlist, Cue List; test video if ffmpeg is on PATH).
    Demo {
        path: PathBuf,
        /// Replace an existing demo folder.
        #[arg(long)]
        force: bool,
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
    /// Run a show headless (ARC-03): GO in Auto mode, run for `--seconds N` (default: until the cue list ends).
    Run {
        path: PathBuf,
        #[arg(long, value_parser = positive_seconds)]
        seconds: Option<f64>,
        #[arg(long)]
        no_audio: bool,
        /// Explicitly continue despite project validation errors.
        #[arg(long)]
        confirm_errors: bool,
    },
    /// Render a project's audio offline into a WAV: `render-audio <project> --out x.wav --seconds N`.
    RenderAudio {
        path: PathBuf,
        #[arg(long, value_parser = positive_seconds, default_value = "10")]
        seconds: f64,
        #[arg(long, default_value = "render.wav")]
        out: PathBuf,
    },
    /// Collect / Package (DAT-08, S6): copy the project with all used media and local plugins
    /// into a new self-contained folder. Missing media are reported (exit 1).
    Collect {
        path: PathBuf,
        /// Destination folder (must not exist or be empty).
        dest: PathBuf,
        /// Extra media roots (`{MEDIA}/…` references), may repeat.
        #[arg(long = "media-root")]
        media_roots: Vec<PathBuf>,
    },
    /// Relink missing media (DAT-06): search by path, absolute hint, name+size, SHA-256 under
    /// the project folder, the media roots and `--search` folders. `--save` writes the fixed
    /// references back (exit 1 while something is still missing).
    Relink {
        path: PathBuf,
        /// Additional folders to search, may repeat.
        #[arg(long)]
        search: Vec<PathBuf>,
        /// Extra media roots, may repeat.
        #[arg(long = "media-root")]
        media_roots: Vec<PathBuf>,
        /// Save the project with the updated references.
        #[arg(long)]
        save: bool,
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
        Cmd::Demo { path, force } => cmd_demo(&path, force),
        Cmd::Validate { path, json } => cmd_validate(&path, json),
        Cmd::Info { path } => cmd_info(&path),
        Cmd::Run {
            path,
            seconds,
            no_audio,
            confirm_errors,
        } => cmd_run(&path, seconds, no_audio, confirm_errors),
        Cmd::RenderAudio { path, out, seconds } => cmd_render(&path, &out, seconds),
        Cmd::Collect {
            path,
            dest,
            media_roots,
        } => cmd_collect(&path, &dest, media_roots),
        Cmd::Relink {
            path,
            search,
            media_roots,
            save,
        } => cmd_relink(&path, search, media_roots, save),
    }
}

/// Media roots: settings first, then the command line.
fn media_roots(extra: Vec<PathBuf>) -> sd_storage::MediaRoots {
    let mut roots = sd_storage::AppSettings::default_path()
        .map(|p| sd_storage::AppSettings::load_or_default(&p).0.media_roots)
        .unwrap_or_default();
    roots.extend(extra);
    sd_storage::MediaRoots::new(roots)
}

fn cmd_collect(path: &Path, dest: &Path, extra_roots: Vec<PathBuf>) -> Result<ExitCode> {
    let loaded = open(path)?;
    let roots = media_roots(extra_roots);
    let dest = with_extension(dest);
    let report = sd_storage::package::collect(&loaded.document, path, &roots, &dest)
        .with_context(|| format!("collecting into {}", dest.display()))?;
    println!(
        "collected {} → {} ({} file(s), {} bytes)",
        path.display(),
        dest.display(),
        report.copied.len(),
        report.bytes_copied
    );
    for id in &report.missing {
        let name = loaded
            .document
            .asset(id)
            .map_or_else(|| id.to_string(), |a| a.display_name().to_owned());
        println!("missing: {name} ({id})");
    }
    Ok(if report.missing.is_empty() {
        ExitCode::SUCCESS
    } else {
        println!("hint: relink the missing files on this or the target computer (`sd-cli relink`)");
        ExitCode::from(1)
    })
}

fn cmd_relink(
    path: &Path,
    search: Vec<PathBuf>,
    extra_roots: Vec<PathBuf>,
    save: bool,
) -> Result<ExitCode> {
    use sd_storage::relink::{RelinkMethod, RelinkStatus};
    let mut loaded = open(path)?;
    let roots = media_roots(extra_roots);
    let mut ctx = sd_storage::RelinkContext::new(path, &roots);
    ctx.extra_dirs = search;
    let report = sd_storage::relink(&loaded.document, &ctx)?;
    let mut missing = 0;
    let mut changed = 0;
    for e in &report.entries {
        let name = loaded
            .document
            .asset(&e.asset)
            .map_or_else(|| e.asset.to_string(), |a| a.display_name().to_owned());
        match &e.status {
            RelinkStatus::Found {
                changed: false,
                method: RelinkMethod::StoredPath,
                ..
            } => {}
            RelinkStatus::Found {
                path: p, method, ..
            } => {
                changed += 1;
                println!("found:   {name} → {} ({method:?})", p.display());
            }
            RelinkStatus::Missing => {
                missing += 1;
                println!("missing: {name}");
            }
        }
    }
    println!("{changed} relinked, {missing} missing");
    if save && changed > 0 {
        report.apply(&mut loaded.document);
        sd_storage::save_project(
            path,
            &loaded.document,
            &mut loaded.files,
            &Default::default(),
        )
        .with_context(|| format!("saving {}", path.display()))?;
        println!("saved {}", path.display());
    } else if changed > 0 {
        println!("hint: add --save to write the new references into the project");
    }
    Ok(if missing > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn with_extension(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|e| {
        e == PROJECT_EXTENSION || e == LEGACY_PROJECT_EXTENSION || e == "orpheusshow"
    }) {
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

fn cmd_demo(path: &Path, force: bool) -> Result<ExitCode> {
    let root = with_extension(path);
    if force && root.exists() {
        anyhow::ensure!(
            !root.is_symlink()
                && std::fs::read(root.join(".orpheus-demo")).ok().as_deref()
                    == Some(b"Orpheus generated demo v1\n")
                && !root.join(".lock").exists(),
            "refusing to replace an open or unmarked project: {}",
            root.display()
        );
        std::fs::remove_dir_all(&root).with_context(|| format!("removing {}", root.display()))?;
    }
    let video = sd_app::demo::create_demo(&root, "Демо-собрание")?;
    println!("created demo {}", root.display());
    if !video {
        println!("note: ffmpeg not found — the demo has no video cue");
    }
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
    let mut issues = validate(&loaded.document, &|k| reg.cue_kinds.contains(k));
    issues.extend(sd_app::resolver::media_issues(
        &loaded.document,
        &sd_app::resolver::ProjectResolver::new(path, media_roots(vec![])),
    ));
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

fn positive_seconds(raw: &str) -> Result<f64, String> {
    raw.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or_else(|| "seconds must be finite and positive".into())
}

fn cmd_run(
    path: &std::path::Path,
    seconds: Option<f64>,
    no_audio: bool,
    confirm_errors: bool,
) -> anyhow::Result<ExitCode> {
    use sd_model::{Command, CommandPayload};
    if !confirm_errors && cmd_validate(path, false)? != ExitCode::SUCCESS {
        anyhow::bail!("preflight failed; fix the project or explicitly pass --confirm-errors");
    }
    let seconds = seconds.unwrap_or(f64::INFINITY);
    let audio = if no_audio {
        sd_app::AudioMode::Null
    } else {
        sd_app::AudioMode::Device
    };
    let rt = sd_app::AppRuntime::open(
        path,
        sd_app::RuntimeOptions {
            audio,
            ..Default::default()
        },
    )?;
    for w in &rt.warnings {
        eprintln!("warning: {w}");
    }
    rt.core
        .request(Command::ui(CommandPayload::SetRunMode {
            mode: sd_model::entities::RunMode::Auto,
        }))
        .map_err(|e| anyhow::anyhow!(e.message))?;
    rt.core
        .request(Command::ui(CommandPayload::Go))
        .map_err(|e| anyhow::anyhow!("{} — {}", e.message, e.hint))?;
    let start = std::time::Instant::now();
    let events = rt.core.subscribe();
    let mut last_event = std::time::Instant::now();
    loop {
        if start.elapsed().as_secs_f64() >= seconds {
            break;
        }
        match events.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok(ev) => {
                if let sd_model::Event::Alert(a) = &*ev {
                    eprintln!("[{:?}] {}", a.level, a.message);
                }
                if let sd_model::Event::RuntimeChanged(sd_model::RuntimeEvent::CueState {
                    cue,
                    state,
                }) = &*ev
                {
                    println!("{cue}: {state:?}");
                }
            }
            Err(_) => {
                // Without a time limit, stop once the show has been quiet for 3 s.
                if seconds.is_infinite() && last_event.elapsed().as_secs() >= 3 {
                    break;
                }
                continue;
            }
        }
        last_event = std::time::Instant::now();
    }
    rt.shutdown();
    Ok(ExitCode::SUCCESS)
}

fn cmd_render(path: &std::path::Path, out: &Path, seconds: f64) -> anyhow::Result<ExitCode> {
    let r = sd_app::offline::render_audio(path, out, seconds)?;
    println!(
        "wrote {} ({} frames @ {} Hz, peak {:.3}, max step {:.4})",
        out.display(),
        r.frames,
        r.sample_rate,
        r.peak,
        r.max_step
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
            PathBuf::from("a/Show.orpheus")
        );
        assert_eq!(
            with_extension(Path::new("a/Show.sdshow")),
            PathBuf::from("a/Show.sdshow")
        );
        assert_eq!(
            with_extension(Path::new("a/Show.orpheus")),
            PathBuf::from("a/Show.orpheus")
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

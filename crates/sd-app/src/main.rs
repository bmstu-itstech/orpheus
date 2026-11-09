//! `orpheus` — main binary. Until the Qt UI (sd-ui) lands this runs the show headless with an
//! interactive console: `go`, `stop`, `panic`, `pause`, `resume`, `next`, `prev`, `save`, `quit`.

use std::io::BufRead;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use sd_app::{AppRuntime, AudioMode, RuntimeOptions, diagnostics};
use sd_model::{Command, CommandPayload as C, Event};

struct Args {
    project: PathBuf,
    safe_mode: bool,
    osc: bool,
    midi: bool,
    http: bool,
    null_audio: bool,
    recover: bool,
}

fn parse_args() -> Result<Args> {
    let mut a = Args {
        project: PathBuf::new(),
        safe_mode: false,
        osc: false,
        midi: false,
        http: false,
        null_audio: false,
        recover: false,
    };
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--safe-mode" => a.safe_mode = true,
            "--osc" => a.osc = true,
            "--midi" => a.midi = true,
            "--http" => a.http = true,
            "--no-audio" => a.null_audio = true,
            "--recover" => a.recover = true,
            "-h" | "--help" => {
                println!(
                    "usage: orpheus <project.sdshow> [--osc] [--midi] [--http] [--no-audio] [--recover] [--safe-mode]"
                );
                std::process::exit(0);
            }
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => a.project = PathBuf::from(other),
        }
    }
    if a.project.as_os_str().is_empty() {
        bail!("no project given; create one with `sd-cli new <path>`");
    }
    Ok(a)
}

fn main() -> Result<()> {
    let args = parse_args()?;
    diagnostics::init_logging(None);
    diagnostics::install_crash_hook(
        args.project.join("crash"),
        args.project.display().to_string(),
    );
    if args.safe_mode {
        tracing::info!("safe mode: plugins disabled (PLG-12)");
    }
    let opts = RuntimeOptions {
        audio: if args.null_audio {
            AudioMode::Null
        } else {
            AudioMode::Device
        },
        auto_recover: args.recover,
        ..Default::default()
    };
    let mut rt = AppRuntime::open(&args.project, opts).context("cannot open project")?;
    for w in &rt.warnings {
        eprintln!("warning: {w}");
    }
    for e in rt.start_surfaces(args.osc, args.midi, args.http.then(Default::default)) {
        eprintln!("control: {e}");
    }
    for s in rt.surface_statuses() {
        eprintln!("control: {s:?}");
    }
    let events = rt.core.subscribe();
    std::thread::spawn(move || {
        for ev in events {
            match &*ev {
                Event::Alert(a) => eprintln!("[{:?}] {} — {}", a.level, a.message, a.hint),
                Event::RuntimeChanged(r) => tracing::debug!(?r),
                _ => {}
            }
        }
    });
    println!(
        "Orpheus — «{}». Commands: go stop panic pause resume next prev save quit",
        rt.core.snapshot().project.name
    );
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap_or_default();
        let payload = match line.trim() {
            "go" | "" => C::Go,
            "stop" => C::StopAll { fade_us: None },
            "panic" => C::Panic { hard: false },
            "pause" => C::PauseAll,
            "resume" => C::ResumeAll,
            "next" => C::StandbyNext,
            "prev" => C::StandbyPrev,
            "save" => {
                match rt.save() {
                    Ok(r) => println!("saved ({} files written)", r.written.len()),
                    Err(e) => eprintln!("save failed: {e:#}"),
                }
                continue;
            }
            "quit" | "q" => break,
            other => {
                eprintln!("unknown command `{other}`");
                continue;
            }
        };
        if let Err(e) = rt.core.request(Command::ui(payload)) {
            eprintln!("{} — {}", e.message, e.hint);
        }
    }
    if rt.is_dirty() {
        eprintln!("note: unsaved changes are kept in the journal and will be offered for recovery");
    }
    rt.shutdown();
    Ok(())
}

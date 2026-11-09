//! `orpheus` — main binary. Starts the Qt UI (sd-ui) by default; `--headless` runs the show
//! with an interactive console instead: `go`, `stop`, `panic`, `pause`, `resume`, `next`,
//! `prev`, `save`, `quit`.

use std::io::BufRead;
use std::path::PathBuf;
use std::sync::Arc;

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
    headless: bool,
    ui: sd_ui::UiOptions,
}

const USAGE: &str = "usage: orpheus <project.sdshow> [--headless] [--osc] [--midi] [--http] [--no-audio] \
[--recover] [--safe-mode] [--lang ru|en] [--windowed-outputs] \
[--screenshot <file.png> [--screenshot-view main|show|presenter]]";

fn parse_args() -> Result<Args> {
    let mut a = Args {
        project: PathBuf::new(),
        safe_mode: false,
        osc: false,
        midi: false,
        http: false,
        null_audio: false,
        recover: false,
        headless: false,
        ui: sd_ui::UiOptions {
            screenshot_view: "main".into(),
            ..Default::default()
        },
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().with_context(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--headless" => a.headless = true,
            "--windowed-outputs" => a.ui.windowed_outputs = true,
            "--lang" => a.ui.language = Some(value("--lang")?),
            "--screenshot" => a.ui.screenshot = Some(PathBuf::from(value("--screenshot")?)),
            "--screenshot-view" => a.ui.screenshot_view = value("--screenshot-view")?,
            "--safe-mode" => a.safe_mode = true,
            "--osc" => a.osc = true,
            "--midi" => a.midi = true,
            "--http" => a.http = true,
            "--no-audio" => a.null_audio = true,
            "--recover" => a.recover = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other if other.starts_with('-') => bail!("unknown option {other}\n{USAGE}"),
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
        safe_mode: args.safe_mode,
        ..Default::default()
    };
    if !args.headless {
        return run_ui(args, opts);
    }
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

/// Qt UI mode: real video engine whose output frames go to the UI's windows (VID-02).
fn run_ui(args: Args, mut opts: RuntimeOptions) -> Result<()> {
    let telemetry = sd_core::telemetry::TelemetryHub::new();
    let video_cfg = sd_video::VideoEngineConfig {
        telemetry: Some(Arc::clone(&telemetry)),
        ..Default::default()
    };
    let video = sd_video::SdVideoEngine::new(video_cfg, sd_ui::output_sink());
    let outputs = video.outputs_handle();
    opts.telemetry = Some(Arc::clone(&telemetry));
    let mut rt = AppRuntime::open_with_video(&args.project, opts, Box::new(video))
        .context("cannot open project")?;
    for w in &rt.warnings {
        eprintln!("warning: {w}");
    }
    for e in rt.start_surfaces(args.osc, args.midi, args.http.then(Default::default)) {
        eprintln!("control: {e}");
    }
    let core = rt.core.clone();
    let services = Arc::new(sd_app::ui_services::AppServices::new(rt));
    let mut ui = args.ui;
    ui.project_path = args.project.display().to_string();
    let ctx = sd_ui::UiContext {
        core,
        telemetry,
        video_outputs: Some(outputs),
        services: Arc::clone(&services) as Arc<dyn sd_ui::UiServices>,
        options: ui,
    };
    let code = sd_ui::run(ctx);
    if let Some(rt) = services.take_runtime() {
        if rt.is_dirty() {
            eprintln!(
                "note: unsaved changes are kept in the journal and will be offered for recovery"
            );
        }
        rt.shutdown();
    }
    if code != 0 {
        bail!("UI exited with code {code}");
    }
    Ok(())
}

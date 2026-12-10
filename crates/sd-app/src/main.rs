//! `orpheus` — main binary. Starts the Qt UI (sd-ui) by default; `--headless` runs the show
//! with an interactive console instead: `go`, `stop`, `panic`, `pause`, `resume`, `next`,
//! `prev`, `save`, `quit`.
//!
//! UI without a project argument: the most recent project from the settings is opened; on
//! the very first launch the first-run wizard (UI-13) comes first, and with no usable recent
//! project the welcome screen ("open or create") is shown. File → New / Open / Recent end the
//! current project's UI phase and the loop in [`run_ui`] opens the chosen project.

use std::io::BufRead;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use sd_app::{AppRuntime, AudioMode, RuntimeOptions, diagnostics};
use sd_model::{Command, CommandPayload as C, Event};

struct Args {
    project: Option<PathBuf>,
    safe_mode: bool,
    osc: bool,
    midi: bool,
    http: bool,
    null_audio: bool,
    recover: bool,
    headless: bool,
    ui: sd_ui::UiOptions,
}

const USAGE: &str = "usage: orpheus [<project.orpheus>] [--headless] [--osc] [--midi] [--http] [--no-audio] \
[--recover] [--safe-mode] [--lang ru|en] [--windowed-outputs] \
[--screenshot <file.png> [--screenshot-view main|player|screens|inspector|show|presenter|preshow|\
alerts|perf|palette|midi|wizard[-audio|-displays|-office|-project]|welcome]]\n\
Without a project the UI reopens the most recent one (or shows the welcome screen); \
--headless needs a project.";

fn parse_args() -> Result<Args> {
    let mut a = Args {
        project: None,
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
            other => a.project = Some(PathBuf::from(other)),
        }
    }
    if a.headless && a.project.is_none() {
        bail!("--headless needs a project; create one with `sd-cli new <path>`\n{USAGE}");
    }
    Ok(a)
}

fn main() -> Result<()> {
    let args = parse_args()?;
    // OBS-01: daily log files in the OS log directory (+ stderr).
    if let Some(path) =
        diagnostics::init_logging(sd_storage::AppSettings::default_log_dir().as_deref())
    {
        tracing::info!("log file: {}", path.display());
    }
    let crash_dir = match &args.project {
        Some(p) => p.join("crash"),
        None => sd_app::shell::settings_path()
            .and_then(|p| p.parent().map(|d| d.join("crash")))
            .unwrap_or_else(|| PathBuf::from("crash")),
    };
    diagnostics::install_crash_hook(
        crash_dir,
        args.project
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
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
    let Some(project) = args.project.clone().filter(|_| args.headless) else {
        return run_ui(args, opts);
    };
    let mut rt = AppRuntime::open(&project, opts).context("cannot open project")?;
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

fn exit_code(code: i32) -> Result<()> {
    if code != 0 {
        bail!("UI exited with code {code}");
    }
    Ok(())
}

/// Qt UI mode: start phase (wizard / welcome) when needed, then one phase per opened project.
fn run_ui(args: Args, opts: RuntimeOptions) -> Result<()> {
    use sd_ui::{Next, StartMode, StartOptions};
    let shell = sd_app::shell::shell();
    let mut ui = sd_ui::Ui::new(Arc::clone(&shell), args.ui.language.as_deref())
        .context("cannot start the Qt application")?;
    let shot = args.ui.screenshot.clone();
    let view = args.ui.screenshot_view.clone();
    let start_shot = |v: &str| shot.clone().filter(|_| view.starts_with(v));
    let first_run = !sd_app::shell::load_settings().first_run_done;
    let mut next = match (&args.project, view.as_str()) {
        (_, v) if shot.is_some() && (v.starts_with("wizard") || v == "welcome") => None,
        (Some(p), _) => Some(p.clone()),
        (None, _) => sd_app::shell::last_project(),
    };
    // UI-13: first-run wizard (not in screenshot mode unless asked for).
    if start_shot("wizard").is_some() || (first_run && shot.is_none()) {
        let opts = StartOptions {
            mode: StartMode::Wizard,
            screenshot: start_shot("wizard"),
            project_hint: next.clone(),
            error: String::new(),
            view: view.clone(),
        };
        match ui.run_start(opts) {
            Next::Open(p) => next = Some(p),
            Next::Quit { code } => return exit_code(code),
        }
    }
    let mut error = String::new();
    loop {
        let path = match next.take() {
            Some(p) => p,
            None => {
                let opts = StartOptions {
                    mode: StartMode::Welcome,
                    screenshot: start_shot("welcome"),
                    project_hint: None,
                    error: std::mem::take(&mut error),
                    view: view.clone(),
                };
                match ui.run_start(opts) {
                    Next::Open(p) => p,
                    Next::Quit { code } => return exit_code(code),
                }
            }
        };
        match run_project(&mut ui, &path, &args, &opts) {
            Ok(Next::Open(p)) => next = Some(p),
            Ok(Next::Quit { code }) => return exit_code(code),
            Err(e) if shot.is_some() => return Err(e),
            Err(e) => {
                eprintln!("error: {e:#}");
                error = format!("cannot open the project: {e:#}");
            }
        }
    }
}

/// One project phase: real video engine whose output frames go to the UI's windows (VID-02).
fn run_project(
    ui: &mut sd_ui::Ui,
    project: &std::path::Path,
    args: &Args,
    opts: &RuntimeOptions,
) -> Result<sd_ui::Next> {
    let telemetry = sd_core::telemetry::TelemetryHub::new();
    let video_cfg = sd_video::VideoEngineConfig {
        telemetry: Some(Arc::clone(&telemetry)),
        ..Default::default()
    };
    let video = sd_video::SdVideoEngine::new(video_cfg, sd_ui::output_sink());
    let outputs = video.outputs_handle();
    let mut opts = opts.clone();
    opts.telemetry = Some(Arc::clone(&telemetry));
    let mut rt = AppRuntime::open_with_video(project, opts, Box::new(video))
        .with_context(|| format!("cannot open project {}", project.display()))?;
    if args.ui.screenshot.is_none() {
        sd_app::shell::note_recent(project);
    }
    for w in &rt.warnings {
        eprintln!("warning: {w}");
    }
    for e in rt.start_surfaces(args.osc, false, args.http.then(Default::default)) {
        eprintln!("control: {e}");
    }
    // MIDI controllers: on per the settings (or `--midi`), started off the UI thread so a
    // slow or missing MIDI subsystem never delays the window (CTL-44).
    rt.midi.start_async(args.midi);
    let core = rt.core.clone();
    let services = Arc::new(sd_app::ui_services::AppServices::new(rt));
    let mut ui_opts = args.ui.clone();
    ui_opts.project_path = project.display().to_string();
    let ctx = sd_ui::UiContext {
        core,
        telemetry,
        video_outputs: Some(outputs),
        services: Arc::clone(&services) as Arc<dyn sd_ui::UiServices>,
        options: ui_opts,
    };
    let next = ui.run_project(ctx);
    if let Some(rt) = services.take_runtime() {
        if rt.is_dirty() {
            eprintln!(
                "note: unsaved changes are kept in the journal and will be offered for recovery"
            );
        }
        rt.shutdown();
    }
    Ok(next)
}

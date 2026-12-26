//! Application runtime lifecycle: open → run → save → shut down (§8.2, §10.3, §8.7).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};
use sd_core::engines::{AudioEngine, VideoEngine};
use sd_core::telemetry::TelemetryHub;
use sd_core::{Core, CoreHandle, EventBus};
use sd_engine::{EngineSet, ShowRunner};
use sd_storage::lock::ProjectLock;
use sd_storage::{
    AppSettings, Autosaver, FileMap, JournalWriter, LoadOptions, MediaRoots, SaveOptions,
};

use crate::control_out::IoControlOut;
use crate::null_video::NullVideo;
use crate::resolver::ProjectResolver;

/// How audio is produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioMode {
    /// Real device via cpal (falls back to silence with an alert if unavailable).
    #[default]
    Device,
    /// No device: silent null backend (CI, headless validation).
    Null,
}

#[derive(Debug, Clone)]
pub struct RuntimeOptions {
    pub audio: AudioMode,
    /// Recover unsaved work automatically if found (UI asks instead; headless decides here).
    pub auto_recover: bool,
    /// Break a stale project lock (DAT-11).
    pub force_lock: bool,
    /// Core tick period (drives the Show Runner scheduler, RT-06).
    pub tick: Duration,
    /// Directory for `.cache/` style data (default: `<project>/.cache`).
    pub cache_dir: Option<PathBuf>,
    /// PLG-12: start with all plugins disabled.
    pub safe_mode: bool,
    /// Telemetry hub to use (the UI creates it first so the video engine can publish into
    /// it); `None` = create one.
    pub telemetry: Option<Arc<TelemetryHub>>,
}

impl Default for RuntimeOptions {
    fn default() -> Self {
        Self {
            audio: AudioMode::Device,
            auto_recover: false,
            force_lock: false,
            tick: Duration::from_millis(2),
            cache_dir: None,
            safe_mode: false,
            telemetry: None,
        }
    }
}

/// A running show: core thread + engines + journal/autosave.
pub struct AppRuntime {
    pub root: PathBuf,
    pub core: CoreHandle,
    pub telemetry: Arc<TelemetryHub>,
    pub settings: AppSettings,
    pub warnings: Vec<String>,
    files: FileMap,
    journal: JournalWriter,
    stop: Arc<AtomicBool>,
    autosave_thread: Option<JoinHandle<()>>,
    surfaces: sd_io_control::SurfaceManager,
    /// Mappings shared by every control surface (refreshed when the document changes).
    mappings: Arc<sd_io_control::SharedMappings>,
    /// MIDI controllers (CTL-20/22, CTL-42…45); started by [`start_surfaces`] (`--midi`) or
    /// by the GUI from the settings.
    pub midi: Arc<crate::midi::MidiControl>,
    pub plugins: Option<Arc<sd_plugin_host::PluginHost>>,
    pub registries: Arc<sd_core::registry::Registries>,
    /// Unsaved work from a previous session exists and was *not* restored (the UI offers it).
    pub recovery_pending: bool,
    _lock: Option<ProjectLock>,
    _bundled_plugins: tempfile::TempDir,
}

impl std::fmt::Debug for AppRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppRuntime")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

fn build_audio(
    mode: AudioMode,
    settings: &AppSettings,
    telemetry: &Arc<TelemetryHub>,
    warnings: &mut Vec<String>,
) -> Result<Box<dyn AudioEngine>> {
    let cfg = sd_audio::AudioConfig {
        sample_rate: settings.audio.sample_rate,
        buffer_frames: settings.audio.buffer_size,
        device: settings.audio.device.clone(),
        ..Default::default()
    };
    if mode == AudioMode::Device {
        match sd_audio::Engine::with_cpal(cfg.clone(), Arc::clone(telemetry)) {
            Ok(e) => return Ok(Box::new(e)),
            Err(e) => warnings.push(format!("audio device unavailable ({e}); running silent")),
        }
    }
    if mode == AudioMode::Null {
        warnings.push("audio device unavailable: silent mode requested".into());
    }
    let e =
        sd_audio::Engine::with_backend(cfg, Box::new(sd_audio::NullBackend), Arc::clone(telemetry))
            .context("cannot start the null audio backend")?;
    Ok(Box::new(e))
}

impl AppRuntime {
    /// Open the project at `root` and start the core with a Show Runner.
    pub fn open(root: &Path, opts: RuntimeOptions) -> Result<Self> {
        Self::open_with_video(root, opts, Box::new(NullVideo::default()))
    }

    /// Same as [`open`](Self::open) but with a concrete video engine (the UI passes sd-video).
    pub fn open_with_video(
        root: &Path,
        opts: RuntimeOptions,
        video: Box<dyn VideoEngine>,
    ) -> Result<Self> {
        Self::open_with(root, opts, video, None)
    }

    /// Like [`open_with_video`](Self::open_with_video), optionally with a ready audio engine
    /// instead of the one chosen by `opts.audio` (tests inject failing devices, S5).
    pub fn open_with(
        root: &Path,
        opts: RuntimeOptions,
        video: Box<dyn VideoEngine>,
        audio: Option<Box<dyn AudioEngine>>,
    ) -> Result<Self> {
        let settings_path = AppSettings::default_path();
        let (settings, settings_err) = match &settings_path {
            Some(p) => AppSettings::load_or_default(p),
            None => (AppSettings::default(), None),
        };
        let mut warnings: Vec<String> = settings_err
            .into_iter()
            .map(|e| format!("settings: {e}"))
            .collect();
        let lock = if opts.force_lock {
            ProjectLock::acquire_force(root)
        } else {
            ProjectLock::acquire(root)
        }
        .with_context(|| format!("project {} is open elsewhere", root.display()))?;

        let load_opts = LoadOptions::new();
        let info = sd_storage::detect_recovery(root)?;
        let (loaded, recovered) = if info.needed() && opts.auto_recover {
            let r = sd_storage::recover(root, &load_opts)?;
            warnings.extend(r.warnings);
            warnings.push(format!("recovered unsaved changes ({:?})", r.source));
            (r.project, true)
        } else {
            if info.needed() {
                warnings.push("unsaved changes from a previous session were found; open with recovery to restore them".into());
            }
            (sd_storage::load_project(root, &load_opts)?, false)
        };
        warnings.extend(loaded.warnings.iter().cloned());

        let recovery_pending = info.needed() && !recovered;
        // Starting a new command journal must not destroy the only copy of the
        // previous session's edits before the operator can answer the recovery dialog.
        if info.needed() {
            let pending = if recovered {
                loaded.document.clone()
            } else {
                sd_storage::recover(root, &load_opts)?.project.document
            };
            Autosaver::new(root).write_now(&pending)?;
        }
        let bus = EventBus::new();
        let telemetry = opts.telemetry.clone().unwrap_or_default();
        let doc = Arc::new(loaded.document.clone());
        let resolver = ProjectResolver::new(root, MediaRoots::new(settings.media_roots.clone()));
        let cache = opts
            .cache_dir
            .clone()
            .unwrap_or_else(|| root.join(".cache"));
        let mut docs_cfg = sd_docs::DocsConfig::new(cache.join("docs"));
        docs_cfg.soffice_path = settings.libreoffice_path.clone();
        docs_cfg.poppler_path = settings.poppler_path.clone();
        let docs =
            sd_docs::DocsEngine::new(docs_cfg).context("cannot start the document engine")?;
        let plugin_cues = crate::plugins::PluginCues::new();
        let engines = EngineSet {
            audio: match audio {
                Some(a) => a,
                None => build_audio(opts.audio, &settings, &telemetry, &mut warnings)?,
            },
            video,
            docs: Box::new(docs),
            control: Box::new(IoControlOut::new()),
            plugins: Some(plugin_cues.clone()),
        };
        let mut runner = ShowRunner::new(engines, Box::new(resolver), Arc::clone(&doc));
        runner.set_telemetry(Arc::clone(&telemetry));
        runner.set_wall_clock(Box::new(LocalWallClock));

        let mut core = Core::new(loaded.document.clone(), bus);
        core.set_read_only(loaded.read_only);
        let journal = JournalWriter::start(root, &loaded.fingerprint)?;
        core.set_observer(Box::new(journal.clone()));
        core.set_runtime(Box::new(runner));
        let handle = CoreHandle::spawn(core, opts.tick).context("cannot start the core thread")?;
        if recovered {
            // Recovered work is unsaved: mark dirty so autosave/save pick it up.
            handle.with_core(|c| c.mark_dirty());
        }

        // M7: plugin host (after the core thread exists — it submits commands through it).
        let registries = Arc::new(sd_core::registry::Registries::with_builtins());
        let mut host_cfg = sd_plugin_host::HostConfig::new(cache.join("plugins"));
        host_cfg.user_dirs = settings.plugin_dirs.clone();
        let bundled = tempfile::Builder::new()
            .prefix("orpheus-plugins-")
            .tempdir()?;
        for (dir, manifest, script) in [
            (
                "yandex-music",
                include_str!("../../../plugins/yandex-music/plugin.toml"),
                include_str!("../../../plugins/yandex-music/main.luau"),
            ),
            (
                "track-highlights",
                include_str!("../../../plugins/track-highlights/plugin.toml"),
                include_str!("../../../plugins/track-highlights/main.luau"),
            ),
            (
                "best-entry",
                include_str!("../../../plugins/best-entry/plugin.toml"),
                include_str!("../../../plugins/best-entry/main.luau"),
            ),
        ] {
            let plugin = bundled.path().join(dir);
            std::fs::create_dir(&plugin)?;
            std::fs::write(plugin.join("plugin.toml"), manifest)?;
            std::fs::write(plugin.join("main.luau"), script)?;
        }
        host_cfg.user_dirs.push(bundled.path().to_owned());
        host_cfg.safe_mode = opts.safe_mode;
        host_cfg.host_version = env!("CARGO_PKG_VERSION").to_owned();
        let plugin_host = match sd_plugin_host::PluginHost::new(
            host_cfg,
            Arc::new(handle.clone()),
            Arc::clone(&registries),
        ) {
            Ok(h) => {
                let h = Arc::new(h);
                let statuses = h.load_project(&handle.snapshot(), Some(root));
                plugin_cues.attach(Arc::clone(&h));
                // Script plugins register their cue kinds asynchronously: give them a moment,
                // then let the runner re-arm upcoming cues.
                for st in &statuses {
                    h.wait_for(&st.id, Duration::from_secs(3), |s| {
                        !matches!(s, sd_plugin_host::PluginState::Loading)
                    });
                    if let Some(s) = h.state(&st.id) {
                        tracing::info!(plugin = %st.id, state = ?s, "plugin");
                    }
                }
                std::thread::sleep(Duration::from_millis(if statuses.is_empty() {
                    0
                } else {
                    100
                }));
                handle.with_core(|c| c.refresh_runtime());
                Some(h)
            }
            Err(e) => {
                warnings.push(format!("plugin host unavailable: {e}"));
                None
            }
        };

        let stop = Arc::new(AtomicBool::new(false));
        let autosave_thread = Some(spawn_autosave(root, handle.clone(), Arc::clone(&stop)));
        let mappings = sd_io_control::SharedMappings::new(
            sd_io_control::MappingResolver::for_document(&handle.snapshot()),
        );
        spawn_mapping_refresh(
            &handle,
            Arc::clone(&mappings),
            Arc::clone(&stop),
            plugin_host.clone(),
        );
        let midi = Arc::new(crate::midi::MidiControl::new(
            handle.clone(),
            Arc::clone(&mappings),
            settings.midi.clone(),
        ));
        Ok(Self {
            root: root.to_path_buf(),
            core: handle,
            telemetry,
            settings,
            warnings,
            files: loaded.files,
            journal,
            stop,
            autosave_thread,
            surfaces: sd_io_control::SurfaceManager::new(),
            mappings,
            midi,
            plugins: plugin_host,
            registries,
            recovery_pending,
            _lock: Some(lock),
            _bundled_plugins: bundled,
        })
    }

    /// DAT-02: atomic save; resets the journal and clears the dirty flag.
    pub fn save(&mut self) -> Result<sd_storage::SaveReport> {
        let journal = self.journal.clone();
        let (doc, offset) = self
            .core
            .with_core(move |c| (Arc::clone(c.document()), journal.checkpoint()))
            .context("core stopped before save")?;
        let offset = offset?;
        let report =
            sd_storage::save_project(&self.root, &doc, &mut self.files, &SaveOptions::default())?;
        let journal = self.journal.clone();
        let base = report.fingerprint.clone();
        self.core
            .with_core(move |c| -> sd_storage::Result<()> {
                journal.rebase(&base, Some(offset))?;
                if Arc::ptr_eq(&doc, c.document()) {
                    c.mark_saved();
                }
                Ok(())
            })
            .context("core stopped during save")??;
        Ok(report)
    }

    /// NFR-06: restore unsaved work found at open time (the UI asks first). Replaces the open
    /// document (undo history is cleared) and marks it dirty so it gets saved.
    pub fn recover_now(&mut self) -> Result<Vec<String>> {
        let r = sd_storage::recover(&self.root, &LoadOptions::new())?;
        let doc = r.project.document;
        self.files = r.project.files;
        self.core.with_core(move |c| {
            c.replace_document(doc);
            c.mark_dirty();
        });
        self.recovery_pending = false;
        Ok(r.warnings)
    }

    /// Start control surfaces (CTL-02/03: off by default, loopback only unless configured).
    /// `midi` = `--midi`: start MIDI now even if it is disabled in the settings (the GUI
    /// starts MIDI from the settings with [`crate::midi::MidiControl::start_async`]).
    pub fn start_surfaces(
        &mut self,
        osc: bool,
        midi: bool,
        http: Option<sd_io_control::http::HttpConfig>,
    ) -> Vec<String> {
        let mappings = Arc::clone(&self.mappings);
        let sink: Arc<dyn sd_io_control::CommandSink> = Arc::new(self.core.clone());
        let mut errors = Vec::new();
        if osc {
            let s = sd_io_control::osc::OscSurface::new(
                Default::default(),
                Arc::clone(&sink),
                Arc::clone(&mappings),
            );
            self.surfaces.add(Box::new(s));
            if let Err(e) = self.surfaces.start(sd_io_control::osc::OscSurface::ID) {
                errors.push(format!("OSC: {e}"));
            }
        }
        if midi {
            if let Err(e) = self.midi.start(true) {
                errors.push(format!("MIDI: {e}"));
            }
        }
        if let Some(cfg) = http {
            let deps = sd_io_control::http::HttpDeps::from_core(
                &self.core,
                Some(Arc::clone(&self.telemetry)),
                Arc::clone(&mappings),
            );
            self.surfaces
                .add(Box::new(sd_io_control::http::HttpSurface::new(cfg, deps)));
            if let Err(e) = self.surfaces.start(sd_io_control::http::HttpSurface::ID) {
                errors.push(format!("HTTP: {e}"));
            }
        }
        errors
    }

    pub fn surface_statuses(&self) -> Vec<sd_io_control::SurfaceStatus> {
        let mut v = self.surfaces.statuses();
        v.extend(self.midi.status());
        v
    }

    pub fn is_dirty(&self) -> bool {
        self.core.with_core(|c| c.is_dirty()).unwrap_or(false)
    }

    pub fn shutdown(mut self) {
        self.surfaces.stop_all();
        self.midi.stop();
        if let Some(p) = &self.plugins {
            p.shutdown();
        }
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.autosave_thread.take() {
            let _ = t.join();
        }
        self.core.shutdown();
    }
}

/// Local time (system time zone) for time-of-day cue triggers (TRG-01).
#[derive(Debug, Clone, Copy)]
pub struct LocalWallClock;

impl sd_engine::triggers::WallClock for LocalWallClock {
    fn now(&self) -> sd_engine::triggers::LocalTime {
        let now = chrono::Local::now();
        let offset = i64::from(now.offset().local_minus_utc());
        sd_engine::triggers::local_from_unix(now.timestamp(), offset)
    }
}

/// Keep the surfaces' mappings in sync with the document: edits of `mappings.json` and of
/// cue triggers (TRG-01) apply without restarting OSC / MIDI / HTTP (CTL-40).
fn spawn_mapping_refresh(
    core: &CoreHandle,
    mappings: Arc<sd_io_control::SharedMappings>,
    stop: Arc<AtomicBool>,
    plugins: Option<Arc<sd_plugin_host::PluginHost>>,
) {
    let events = core.subscribe();
    let core = core.clone();
    let mut refs = core.snapshot().project.plugins.clone();
    let spawned = std::thread::Builder::new()
        .name("orpheus-mappings".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match events.recv_timeout(Duration::from_millis(250)) {
                    Ok(ev) if matches!(&*ev, sd_model::Event::DocumentChanged { .. }) => {
                        let doc = core.snapshot();
                        mappings.set_resolver(sd_io_control::MappingResolver::for_document(&doc));
                        if let Some(host) = &plugins
                            && refs != doc.project.plugins
                        {
                            for r in &doc.project.plugins {
                                if !refs.contains(r) {
                                    host.apply_plugin_ref(r, &doc);
                                }
                            }
                            for old in &refs {
                                if !doc.project.plugins.iter().any(|r| r.id == old.id) {
                                    let mut disabled = old.clone();
                                    disabled.enabled = false;
                                    host.apply_plugin_ref(&disabled, &doc);
                                }
                            }
                            refs = doc.project.plugins.clone();
                        }
                    }
                    Ok(_) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("cannot start the mapping refresh thread: {e}");
    }
}

/// DAT-07: autosave every ~10 s when dirty (the `Autosaver` enforces the interval).
fn spawn_autosave(root: &Path, core: CoreHandle, stop: Arc<AtomicBool>) -> JoinHandle<()> {
    let root = root.to_path_buf();
    std::thread::Builder::new()
        .name("orpheus-autosave".into())
        .spawn(move || {
            let mut saver = Autosaver::new(&root);
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(250));
                let dirty = core.with_core(|c| c.is_dirty()).unwrap_or(false);
                if let Err(e) = saver.tick(&core.snapshot(), dirty) {
                    tracing::warn!("autosave failed: {e}");
                }
            }
        })
        .unwrap_or_else(|_| std::thread::spawn(|| {}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::{Command, CommandPayload};

    fn opts() -> RuntimeOptions {
        RuntimeOptions {
            audio: AudioMode::Null,
            ..Default::default()
        }
    }

    #[test]
    fn arc_03_open_edit_save_reopen_headless() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Show.sdshow");
        sd_storage::create_project(&root, "Show").unwrap();
        let mut rt = AppRuntime::open(&root, opts()).unwrap();
        rt.core
            .request(Command::ui(CommandPayload::ProjectRename {
                name: "Renamed".into(),
            }))
            .unwrap();
        assert!(rt.is_dirty());
        rt.save().unwrap();
        assert!(!rt.is_dirty());
        rt.shutdown();
        let rt = AppRuntime::open(&root, opts()).unwrap();
        assert_eq!(rt.core.snapshot().project.name, "Renamed");
        rt.shutdown();
    }

    #[test]
    fn nfr_06_unsaved_edits_recovered_after_crash() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Crash.sdshow");
        sd_storage::create_project(&root, "Crash").unwrap();
        let rt = AppRuntime::open(&root, opts()).unwrap();
        rt.core
            .request(Command::ui(CommandPayload::ProjectRename {
                name: "Unsaved".into(),
            }))
            .unwrap();
        // Simulate a crash: no save, lock left behind.
        std::mem::forget(rt);
        let rt = AppRuntime::open(
            &root,
            RuntimeOptions {
                auto_recover: true,
                force_lock: true,
                ..opts()
            },
        )
        .unwrap();
        assert_eq!(rt.core.snapshot().project.name, "Unsaved");
        rt.shutdown();
    }

    #[test]
    fn go_runs_through_real_runner_with_null_engines() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Go.sdshow");
        sd_storage::create_project(&root, "Go").unwrap();
        let rt = AppRuntime::open(&root, opts()).unwrap();
        let seq = rt.core.snapshot().sequences[0].id.clone();
        rt.core
            .request(Command::ui(CommandPayload::CueInsert {
                sequence: seq,
                parent: None,
                index: None,
                cue: sd_model::cue::Cue::new(sd_model::cue::kinds::MEMO, "hello").with_number("1"),
            }))
            .unwrap();
        let ev = rt.core.request(Command::ui(CommandPayload::Go)).unwrap();
        assert!(ev.iter().any(|e| matches!(
            e,
            sd_model::Event::RuntimeChanged(sd_model::RuntimeEvent::CueState {
                state: sd_model::CueState::Finished,
                ..
            })
        )));
        rt.shutdown();
    }
}

#[cfg(test)]
mod plugin_tests {
    use super::*;
    use sd_model::entities::PluginRef;
    use sd_model::{Command, CommandPayload};

    /// End to end: the hello-lua example plugin is installed into the project, approved,
    /// and its `demo.say` cue runs through GO and finishes (PLG-10/01/23).
    #[test]
    fn plg_23_project_local_lua_plugin_cue_runs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("P.sdshow");
        let mut loaded = sd_storage::create_project(&root, "P").unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples/hello-lua");
        let dst = root.join("plugins/hello-lua");
        std::fs::create_dir_all(dst.join("schemas")).unwrap();
        for f in ["plugin.toml", "main.luau", "schemas/demo-say.json"] {
            std::fs::copy(src.join(f), dst.join(f)).unwrap();
        }
        let manifest = std::fs::read_to_string(dst.join("plugin.toml")).unwrap();
        let id = manifest
            .lines()
            .find_map(|l| l.trim().strip_prefix("id"))
            .and_then(|r| r.split('"').nth(1))
            .unwrap()
            .to_owned();
        let caps: Vec<String> = manifest
            .lines()
            .skip_while(|l| !l.trim().starts_with("[capabilities]"))
            .skip(1)
            .take_while(|l| !l.trim().starts_with('['))
            .filter_map(|l| {
                l.split('=')
                    .next()
                    .map(|k| k.trim().trim_matches('"').to_owned())
            })
            .filter(|k| !k.is_empty() && !k.starts_with('#'))
            .collect();
        let doc = &mut loaded.document;
        Arc::make_mut(&mut doc.project).plugins.push(PluginRef {
            id: id.clone(),
            version_req: "*".into(),
            enabled: true,
            config: serde_json::Value::Null,
            granted: caps,
            extra: Default::default(),
        });
        let cue = sd_model::cue::Cue::new("demo.say", "say")
            .with_number("1")
            .with_params(serde_json::json!({"text": "hello from test"}));
        Arc::make_mut(&mut doc.sequences[0])
            .children
            .push(cue.clone());
        sd_storage::save_project(&root, doc, &mut loaded.files, &Default::default()).unwrap();

        let rt = AppRuntime::open(
            &root,
            RuntimeOptions {
                audio: AudioMode::Null,
                ..Default::default()
            },
        )
        .unwrap();
        let host = rt.plugins.clone().unwrap();
        let st = host.statuses();
        assert!(st.iter().any(|s| s.id == id), "plugin discovered: {st:?}");
        let events = rt.core.subscribe();
        rt.core.request(Command::ui(CommandPayload::Go)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut finished = false;
        while std::time::Instant::now() < deadline && !finished {
            if let Ok(ev) = events.recv_timeout(Duration::from_millis(100)) {
                if let sd_model::Event::RuntimeChanged(sd_model::RuntimeEvent::CueState {
                    cue: c,
                    state,
                }) = &*ev
                {
                    finished = *c == cue.id && *state == sd_model::CueState::Finished;
                }
            }
        }
        assert!(
            finished,
            "plugin cue should finish; statuses: {:?}",
            host.statuses()
        );
        rt.shutdown();
    }
}

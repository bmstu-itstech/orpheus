//! Shared helpers for the integration tests.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sd_core::registry::Registries;
use sd_core::{Core, CoreHandle, EventBus, EventReceiver, RuntimeHandler, Snapshot};
use sd_model::{Command, CommandError, Document, Event};
use sd_plugin_api::{CueNotification, PluginCueExecutor};
use sd_plugin_host::{HostConfig, PluginHost};

/// Runtime handler that records the kinds of runtime commands it receives.
pub struct Recorder(pub Arc<Mutex<Vec<String>>>);

impl RuntimeHandler for Recorder {
    fn handle(&mut self, cmd: &Command, _doc: &Snapshot) -> Result<Vec<Event>, CommandError> {
        self.0.lock().unwrap().push(cmd.payload.kind());
        Ok(Vec::new())
    }
}

pub struct Env {
    pub dir: tempfile::TempDir,
    pub core: CoreHandle,
    pub runtime: Arc<Mutex<Vec<String>>>,
    pub registries: Arc<Registries>,
    pub events: EventReceiver,
}

impl Env {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut core = Core::new(
            Document::new_default("Test show", "2026-01-01T00:00:00Z", "0"),
            EventBus::new(),
        );
        let runtime = Arc::new(Mutex::new(Vec::new()));
        core.set_runtime(Box::new(Recorder(Arc::clone(&runtime))));
        let core = CoreHandle::spawn(core, Duration::from_millis(5)).unwrap();
        let events = core.subscribe();
        Self {
            dir,
            core,
            runtime,
            registries: Arc::new(Registries::with_builtins()),
            events,
        }
    }

    pub fn user_dir(&self) -> PathBuf {
        self.dir.path().join("user-plugins")
    }

    pub fn config(&self) -> HostConfig {
        let mut c = HostConfig::new(self.dir.path().join("cache"));
        c.user_dirs.push(self.user_dir());
        c.script.call_budget = Duration::from_millis(150);
        c.script.load_budget = Duration::from_millis(500);
        c.script.memory_bytes = 16 * 1024 * 1024;
        c.supervisor.backoff_base = Duration::from_millis(10);
        c.supervisor.heartbeat_interval = Duration::from_millis(100);
        c.supervisor.heartbeat_timeout = Duration::from_millis(400);
        c.supervisor.init_timeout = Duration::from_secs(5);
        c
    }

    pub fn host(&self, cfg: HostConfig) -> PluginHost {
        PluginHost::new(
            cfg,
            Arc::new(self.core.clone()),
            Arc::clone(&self.registries),
        )
        .unwrap()
    }

    /// Document with the given plugin refs (JSON, e.g. `{"id": "...", "granted": [...]}`).
    pub fn doc(&self, refs: &[serde_json::Value]) -> Document {
        let mut doc = (*self.core.snapshot()).clone();
        let p = Arc::make_mut(&mut doc.project);
        p.plugins = refs
            .iter()
            .map(|r| serde_json::from_value(r.clone()).unwrap())
            .collect();
        doc
    }

    pub fn alerts(&self) -> Vec<sd_model::Alert> {
        self.events
            .try_iter()
            .filter_map(|e| match &*e {
                Event::Alert(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    }
}

pub fn manifest(id: &str, kind: &str, entry: &str, caps: &str, extra: &str) -> String {
    format!(
        "[plugin]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi_version = \"1.0\"\nkind = \"{kind}\"\nlicense = \"MIT\"\n{entry}\n\n[capabilities]\n{caps}\n{extra}\n"
    )
}

pub fn write_script(dir: &Path, id: &str, caps: &str, source: &str) -> PathBuf {
    let root = dir.join(id);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("plugin.toml"),
        manifest(id, "script", "entry = \"main.luau\"", caps, ""),
    )
    .unwrap();
    std::fs::write(root.join("main.luau"), source).unwrap();
    root
}

/// Waits for a notification matching `pred`.
pub fn wait_note(
    host: &PluginHost,
    timeout: Duration,
    pred: impl Fn(&CueNotification) -> bool,
) -> Option<CueNotification> {
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        for n in host.drain_notifications() {
            if pred(&n) {
                return Some(n);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

pub fn wait_until(timeout: Duration, f: impl Fn() -> bool) -> bool {
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

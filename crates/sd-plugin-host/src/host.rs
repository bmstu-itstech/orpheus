//! [`PluginHost`]: discovery, per-project activation, lifecycle, event forwarding and the
//! [`PluginCueExecutor`] implementation used by the Show Runner.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use sd_core::registry::Registries;
use sd_model::Document;
use sd_model::entities::PluginRef;
use sd_model::ids::CueId;
use sd_plugin_api::manifest::{ApiCompat, Manifest, PluginKind};
use sd_plugin_api::rpc::{self, CueStartParams, EventParams, UiEventParams};
use sd_plugin_api::{
    CapabilitySet, CueExecError, CueNotification, CueRequest, PROCESS_PLUGIN_WARNING,
    PluginCueExecutor,
};
use serde_json::Value;

use crate::bridge::CoreBridge;
use crate::config::HostConfig;
use crate::context::{LogLine, PanelState, PluginContext, Shared};
use crate::discovery::{DiscoveredPlugin, DiscoveryReport, discover};
use crate::instance::{HostMsg, Instance};
use crate::state::{PluginState, PluginStatus};
use crate::timer::Timers;
use crate::{process, script};

struct Slot {
    status: PluginStatus,
    ctx: Option<Arc<PluginContext>>,
    instance: Option<Instance>,
}

impl Slot {
    fn state(&self) -> PluginState {
        match &self.ctx {
            Some(c) => c.state(),
            None => self.status.state.clone(),
        }
    }
}

type Slots = Arc<Mutex<BTreeMap<String, Slot>>>;

/// The plugin host. Construct one per application; call [`PluginHost::load_project`] whenever
/// a project is opened (and [`PluginHost::apply_plugin_ref`] when the user enables / approves
/// a plugin).
pub struct PluginHost {
    shared: Arc<Shared>,
    notify_rx: Receiver<CueNotification>,
    slots: Slots,
    report: Mutex<DiscoveryReport>,
    stop_tx: Mutex<Option<Sender<()>>>,
    forwarder: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for PluginHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginHost").finish_non_exhaustive()
    }
}

fn status_from(d: &DiscoveredPlugin, state: PluginState, granted: &CapabilitySet) -> PluginStatus {
    let m = &d.manifest;
    let mut warnings = Vec::new();
    if m.plugin.kind == PluginKind::Process {
        warnings.push(PROCESS_PLUGIN_WARNING.to_owned());
    }
    if let ApiCompat::Deprecated(w) = m.compatibility() {
        warnings.push(w);
    }
    PluginStatus {
        id: m.id().to_owned(),
        name: m.plugin.name.clone(),
        version: m.plugin.version.clone(),
        kind: Some(m.plugin.kind),
        source: Some(d.source),
        path: Some(d.root.clone()),
        state,
        requested: m.requested_capabilities().names(),
        granted: granted.names(),
        warnings,
    }
}

fn missing_status(r: &PluginRef, state: PluginState) -> PluginStatus {
    PluginStatus {
        id: r.id.clone(),
        name: r.id.clone(),
        version: String::new(),
        kind: None,
        source: None,
        path: None,
        state,
        requested: Vec::new(),
        granted: Vec::new(),
        warnings: Vec::new(),
    }
}

impl PluginHost {
    /// Creates the host. `registries` must be the application's registries (contributions are
    /// added with `Origin::Plugin(id)`); `bridge` is usually the [`sd_core::CoreHandle`].
    pub fn new(
        config: HostConfig,
        bridge: Arc<dyn CoreBridge>,
        registries: Arc<Registries>,
    ) -> std::io::Result<Self> {
        let (notify_tx, notify_rx) = unbounded();
        let timers = Timers::spawn()?;
        let events = bridge.subscribe();
        let shared = Arc::new(Shared {
            bridge,
            registries,
            kind_owner: RwLock::new(BTreeMap::new()),
            cue_owner: Mutex::new(Default::default()),
            notify_tx,
            timers,
            config,
        });
        let slots: Slots = Arc::new(Mutex::new(BTreeMap::new()));
        let (stop_tx, stop_rx) = unbounded::<()>();
        let forwarder = match events {
            Some(ev) => {
                let slots = Arc::clone(&slots);
                Some(
                    std::thread::Builder::new()
                        .name("orpheus-plugin-events".into())
                        .spawn(move || forward_events(ev, stop_rx, slots))?,
                )
            }
            None => None,
        };
        Ok(Self {
            shared,
            notify_rx,
            slots,
            report: Mutex::new(DiscoveryReport::default()),
            stop_tx: Mutex::new(Some(stop_tx)),
            forwarder: Mutex::new(forwarder),
        })
    }

    /// PLG-12: whether safe mode is on (all plugins disabled).
    pub fn safe_mode(&self) -> bool {
        self.shared.config.safe_mode
    }

    /// Rescans plugin folders (PLG-10) without changing running plugins.
    pub fn rescan(&self, project_dir: Option<&Path>) {
        let r = discover(
            project_dir,
            &self.shared.config.user_dirs,
            &self.shared.config.cache_dir,
        );
        for e in &r.errors {
            tracing::warn!("plugin discovery: {e}");
        }
        *self.report.lock().unwrap_or_else(|e| e.into_inner()) = r;
    }

    /// Problems found by the last scan (unreadable manifests, bad archives).
    pub fn discovery_errors(&self) -> Vec<String> {
        self.report
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .errors
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// Opens a project: unloads all plugins, rescans (`<project_dir>/plugins` + user dirs) and
    /// activates every enabled `PluginRef` of `doc` (PLG-10, PLG-01, PLG-12, PLG-13).
    pub fn load_project(&self, doc: &Document, project_dir: Option<&Path>) -> Vec<PluginStatus> {
        self.unload_all();
        self.rescan(project_dir);
        for r in &doc.project.plugins {
            self.apply_plugin_ref(r, doc);
        }
        // Installed but not referenced by the project → Disabled rows for the Plugins window.
        let report = self.report.lock().unwrap_or_else(|e| e.into_inner());
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        for (id, cands) in &report.plugins {
            if let Some(best) = cands.first() {
                slots.entry(id.clone()).or_insert_with(|| Slot {
                    status: status_from(best, PluginState::Disabled, &CapabilitySet::none()),
                    ctx: None,
                    instance: None,
                });
            }
        }
        drop(slots);
        drop(report);
        self.statuses()
    }

    /// (Re)applies one project entry: stops the plugin if running, then activates it if it is
    /// enabled, installed, compatible and all its capabilities are granted. Call this after the
    /// user approved capabilities (and the `plugin.set` command stored them in the project).
    pub fn apply_plugin_ref(&self, r: &PluginRef, doc: &Document) -> PluginState {
        self.unload(&r.id);
        let report = self.report.lock().unwrap_or_else(|e| e.into_inner());
        let chosen = report.select(&r.id, &r.version_req);
        let (status, ctx) = match chosen {
            Err(e) => (missing_status(r, PluginState::Incompatible(e)), None),
            Ok(None) => {
                let state = match report.plugins.get(&r.id).and_then(|c| c.first()) {
                    Some(c) => PluginState::Incompatible(format!(
                        "installed version {} does not satisfy `{}`",
                        c.manifest.plugin.version, r.version_req
                    )),
                    None => PluginState::Missing,
                };
                (missing_status(r, state), None)
            }
            Ok(Some(d)) => self.prepare(d, r, doc, &report),
        };
        drop(report);
        let state = match &ctx {
            Some(c) => c.state(),
            None => status.state.clone(),
        };
        let instance = ctx.as_ref().and_then(|c| self.start(c));
        if !state.is_active() && ctx.is_none() {
            tracing::info!(plugin = %r.id, ?state, "plugin not activated");
        }
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).insert(
            r.id.clone(),
            Slot {
                status,
                ctx,
                instance,
            },
        );
        self.state(&r.id).unwrap_or(state)
    }

    fn prepare(
        &self,
        d: &DiscoveredPlugin,
        r: &PluginRef,
        doc: &Document,
        report: &DiscoveryReport,
    ) -> (PluginStatus, Option<Arc<PluginContext>>) {
        let none = CapabilitySet::none();
        if self.shared.config.safe_mode || !r.enabled {
            return (status_from(d, PluginState::Disabled, &none), None);
        }
        if let ApiCompat::Incompatible(why) = d.manifest.compatibility() {
            return (status_from(d, PluginState::Incompatible(why), &none), None);
        }

        // PLG-31: Inter-plugin dependency verification.
        for (dep_id, req_str) in &d.manifest.dependencies {
            let req = match semver::VersionReq::parse(req_str) {
                Ok(req) => req,
                Err(e) => {
                    return (
                        status_from(
                            d,
                            PluginState::Incompatible(format!(
                                "invalid dependency requirement `{dep_id}`: {e}"
                            )),
                            &none,
                        ),
                        None,
                    );
                }
            };
            let dep_ref = doc
                .project
                .plugins
                .iter()
                .find(|p| &p.id == dep_id && p.enabled);
            let dep_cand = match dep_ref {
                Some(r) => report.select(dep_id, &r.version_req).ok().flatten(),
                None => None,
            };
            match dep_cand {
                Some(cand) if req.matches(&cand.manifest.version()) => {}
                Some(cand) => {
                    return (
                        status_from(
                            d,
                            PluginState::Incompatible(format!(
                                "dependency `{dep_id}` version {} does not satisfy `{req_str}`",
                                cand.manifest.version()
                            )),
                            &none,
                        ),
                        None,
                    );
                }
                None => {
                    return (
                        status_from(
                            d,
                            PluginState::Incompatible(format!(
                                "missing required dependency `{dep_id}` ({req_str})"
                            )),
                            &none,
                        ),
                        None,
                    );
                }
            }
        }

        let (eff, missing) = d
            .manifest
            .requested_capabilities()
            .restrict_to_granted(&r.granted);
        if !missing.is_empty() {
            let names = missing.iter().map(|c| c.as_str().to_owned()).collect();
            return (
                status_from(d, PluginState::NeedsApproval(names), &eff),
                None,
            );
        }
        let settings = doc
            .plugin_settings
            .get(&r.id)
            .cloned()
            .unwrap_or_else(|| r.config.clone());
        let ctx = Arc::new(PluginContext::new(
            Arc::clone(&d.manifest),
            d.root.clone(),
            eff.clone(),
            settings,
            Arc::clone(&self.shared),
        ));
        (status_from(d, PluginState::Loading, &eff), Some(ctx))
    }

    fn start(&self, ctx: &Arc<PluginContext>) -> Option<Instance> {
        let m: &Manifest = &ctx.manifest;
        let (tx, rx) = unbounded::<HostMsg>();
        let name = format!("plugin-{}", ctx.id);
        let spawned = match m.plugin.kind {
            PluginKind::Data => {
                ctx.set_state(PluginState::Active);
                return None;
            }
            PluginKind::Script => {
                let c = Arc::clone(ctx);
                let limits = self.shared.config.script.clone();
                std::thread::Builder::new()
                    .name(name)
                    .spawn(move || script::run(c, limits, rx))
            }
            PluginKind::Process => {
                let Some(cmd) = m
                    .plugin
                    .entry
                    .as_ref()
                    .and_then(|e| e.for_platform(&sd_plugin_api::manifest::current_platform()))
                else {
                    ctx.set_state(PluginState::Incompatible(
                        "no executable for this platform".into(),
                    ));
                    return None;
                };
                let c = Arc::clone(ctx);
                std::thread::Builder::new()
                    .name(name)
                    .spawn(move || process::run(c, cmd, rx))
            }
        };
        match spawned {
            Ok(h) => Some(Instance::new(tx, h)),
            Err(e) => {
                ctx.fail(&format!("cannot start plugin thread: {e}"));
                None
            }
        }
    }

    /// Stops one plugin and removes its contributions. Its row becomes `Disabled`.
    pub fn unload(&self, id: &str) {
        let slot = self
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        if let Some(mut slot) = slot {
            if let Some(inst) = slot.instance.take() {
                inst.shutdown();
            }
            if let Some(ctx) = slot.ctx.take() {
                ctx.teardown(&format!("plugin `{id}` was unloaded"));
                ctx.set_state(PluginState::Disabled);
            }
        }
    }

    /// Stops all plugins.
    pub fn unload_all(&self) {
        let ids: Vec<String> = self
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.unload(&id);
        }
    }

    /// PLG-14: Reloads a running script plugin (for development hot-reload).
    ///
    /// Stops the plugin instance, unregisters its contributions, rescans disk files,
    /// and restarts the script.
    pub fn reload_script(&self, plugin_id: &str, doc: &Document) -> Result<PluginState, String> {
        let r = doc
            .project
            .plugins
            .iter()
            .find(|p| p.id == plugin_id)
            .ok_or_else(|| format!("plugin `{plugin_id}` not found in project"))?;

        let is_script = {
            let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots.get(plugin_id).and_then(|s| s.status.kind) == Some(PluginKind::Script)
        };
        if !is_script {
            return Err(format!("plugin `{plugin_id}` is not a script plugin"));
        }

        self.unload(plugin_id);
        Ok(self.apply_plugin_ref(r, doc))
    }

    /// PLG-14: Checks if any active script plugin has entry files on disk and reloads them.
    /// Returns the list of reloaded plugin IDs.
    pub fn hot_reload_all_scripts(&self, doc: &Document) -> Vec<String> {
        let script_ids: Vec<String> = {
            let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            slots
                .iter()
                .filter_map(|(id, slot)| {
                    if slot.status.kind == Some(PluginKind::Script) {
                        Some(id.clone())
                    } else {
                        None
                    }
                })
                .collect()
        };

        let mut reloaded = Vec::new();
        for id in script_ids {
            if self.reload_script(&id, doc).is_ok() {
                reloaded.push(id);
            }
        }
        reloaded
    }

    /// Rows for the Plugins window (PLG-30).
    pub fn statuses(&self) -> Vec<PluginStatus> {
        self.slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|s| {
                let mut st = s.status.clone();
                st.state = s.state();
                st
            })
            .collect()
    }

    /// Current state of a plugin.
    pub fn state(&self, id: &str) -> Option<PluginState> {
        self.slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(Slot::state)
    }

    /// Polls until the plugin's state satisfies `pred` or `timeout` elapses; returns the last
    /// state. Useful at startup ("wait for plugins before the show") and in tests.
    pub fn wait_for(
        &self,
        id: &str,
        timeout: Duration,
        pred: impl Fn(&PluginState) -> bool,
    ) -> Option<PluginState> {
        let until = Instant::now() + timeout;
        loop {
            let s = self.state(id);
            if s.as_ref().is_some_and(&pred) || Instant::now() >= until {
                return s;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Recent log lines of a plugin.
    pub fn logs(&self, id: &str) -> Vec<LogLine> {
        self.ctx(id).map(|c| c.logs()).unwrap_or_default()
    }

    /// Latest layout + values of a plugin panel (PLG-22).
    pub fn panel(&self, plugin: &str, panel: &str) -> Option<PanelState> {
        self.ctx(plugin).and_then(|c| c.panel(panel))
    }

    /// Ask an enabled script to score bounded local audio descriptors (off the GUI thread).
    pub fn analyze_track(&self, id: &str, features: Vec<[f32; 6]>) -> Option<Vec<[u8; 3]>> {
        if features.is_empty() || features.len() > 512 {
            return None;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(id, HostMsg::TrackAnalysis(features, tx))
            .then(|| rx.recv_timeout(Duration::from_secs(2)).ok())
            .flatten()
    }

    /// Forwards a UI interaction to the plugin (`ui.event`).
    pub fn send_ui_event(&self, plugin: &str, ev: UiEventParams) -> bool {
        self.send(plugin, HostMsg::UiEvent(ev))
    }

    /// Arms a plugin-provided trigger kind (`trigger.arm`).
    pub fn arm_trigger(&self, plugin: &str, p: rpc::TriggerArmParams) -> bool {
        self.send(plugin, HostMsg::TriggerArm(p))
    }

    /// Disarms a trigger armed with [`Self::arm_trigger`] (`trigger.disarm`).
    pub fn disarm_trigger(&self, plugin: &str, trigger_id: &str) -> bool {
        self.send(plugin, HostMsg::TriggerDisarm(trigger_id.to_owned()))
    }

    /// Settings were edited in the UI (PLG-15): notify the plugin (`settings.changed`).
    pub fn settings_changed(&self, plugin: &str, settings: Value) -> bool {
        self.send(plugin, HostMsg::SettingsChanged(settings))
    }

    /// A receiver of cue notifications, as an alternative to
    /// [`PluginCueExecutor::drain_notifications`]. Do not use both: receivers compete.
    pub fn notification_receiver(&self) -> Receiver<CueNotification> {
        self.notify_rx.clone()
    }

    /// Stops all plugins and helper threads.
    pub fn shutdown(&self) {
        self.unload_all();
        self.shared.timers.stop();
        self.stop_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let h = self
            .forwarder
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(h) = h {
            let _ = h.join();
        }
    }

    fn ctx(&self, id: &str) -> Option<Arc<PluginContext>> {
        self.slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .and_then(|s| s.ctx.clone())
    }

    fn send(&self, id: &str, msg: HostMsg) -> bool {
        let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        match slots.get(id) {
            Some(Slot {
                ctx: Some(ctx),
                instance: Some(inst),
                ..
            }) if ctx.state().is_active() => inst.send(msg),
            _ => false,
        }
    }

    fn owner_of_kind(&self, kind: &str) -> Option<String> {
        self.shared
            .kind_owner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(kind)
            .cloned()
    }

    fn route(&self, req: &CueRequest, start: bool) -> Result<(), CueExecError> {
        let owner = self
            .owner_of_kind(&req.kind)
            .ok_or_else(|| CueExecError::UnknownKind(req.kind.clone()))?;
        let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let (ctx, inst) = match slots.get(&owner) {
            Some(Slot {
                ctx: Some(c),
                instance: Some(i),
                ..
            }) => (c, i),
            _ => return Err(CueExecError::UnknownKind(req.kind.clone())),
        };
        let state = ctx.state();
        if !state.is_active() || !ctx.owns_kind(&req.kind) {
            return Err(CueExecError::PluginUnavailable {
                plugin: owner,
                reason: format!("{state:?}"),
            });
        }
        let p = CueStartParams {
            cue_id: req.cue_id.as_str().to_owned(),
            kind: req.kind.clone(),
            params: req.params.clone(),
            at_us: req.at_us.map(|t| t.0),
        };
        let msg = if start {
            ctx.mark_running(&p.cue_id, &p.kind);
            HostMsg::CueStart(p)
        } else {
            HostMsg::CueArm(p)
        };
        if inst.send(msg) {
            Ok(())
        } else {
            if start {
                ctx.forget_cue(req.cue_id.as_str());
            }
            Err(CueExecError::PluginUnavailable {
                plugin: owner,
                reason: "plugin thread stopped".into(),
            })
        }
    }

    fn control(&self, cue_id: &CueId, make: impl FnOnce(String, String) -> HostMsg) {
        let owner = self
            .shared
            .cue_owner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(cue_id.as_str())
            .cloned();
        if let Some((plugin, kind)) = owner {
            let slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(Slot {
                instance: Some(inst),
                ..
            }) = slots.get(&plugin)
            {
                inst.send(make(cue_id.as_str().to_owned(), kind));
            }
        }
    }
}

impl PluginCueExecutor for PluginHost {
    fn handles(&self, kind: &str) -> bool {
        self.owner_of_kind(kind)
            .is_some_and(|p| self.state(&p).is_some_and(|s| s.is_active()))
    }

    fn arm(&self, req: &CueRequest) -> Result<(), CueExecError> {
        self.route(req, false)
    }

    fn start(&self, req: &CueRequest) -> Result<(), CueExecError> {
        self.route(req, true)
    }

    fn stop(&self, cue_id: &CueId) {
        self.control(cue_id, |cue_id, kind| HostMsg::CueStop { cue_id, kind });
    }

    fn pause(&self, cue_id: &CueId) {
        self.control(cue_id, |cue_id, kind| HostMsg::CuePause { cue_id, kind });
    }

    fn resume(&self, cue_id: &CueId) {
        self.control(cue_id, |cue_id, kind| HostMsg::CueResume { cue_id, kind });
    }

    fn drain_notifications(&self) -> Vec<CueNotification> {
        self.notify_rx.try_iter().collect()
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn forward_events(ev: sd_core::EventReceiver, stop: Receiver<()>, slots: Slots) {
    loop {
        select! {
            recv(ev) -> m => match m {
                Ok(event) => {
                    let topics = rpc::event_topics(&event);
                    let slots = slots.lock().unwrap_or_else(|e| e.into_inner());
                    for slot in slots.values() {
                        let (Some(ctx), Some(inst)) = (&slot.ctx, &slot.instance) else { continue };
                        if !ctx.state().is_active() {
                            continue;
                        }
                        for (topic, data) in &topics {
                            if ctx.is_subscribed(topic) {
                                inst.send(HostMsg::Event(EventParams {
                                    topic: topic.clone(),
                                    data: data.clone(),
                                }));
                            }
                        }
                    }
                }
                Err(_) => return,
            },
            recv(stop) -> _ => return,
        }
    }
}

//! Per-plugin context shared by both transports (Luau calls and JSON-RPC). Every plugin →
//! host call ends up here, so capability checks, validation and limits are implemented once
//! (§15.6: "the contract is the same for scripts and processes").

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crossbeam_channel::Sender;
use sd_core::registry::{
    ActionInfo, CueKindInfo, ImporterInfo, Origin, PanelInfo, Registries, TriggerKindInfo,
};
use sd_model::ids::CueId;
use sd_model::{Alert, AlertLevel, Command, CommandSource};
use sd_plugin_api::manifest::{Manifest, is_valid_contribution_id};
use sd_plugin_api::rpc::{
    self, CueKindDecl, LogLevel, QueryParams, RegisterParams, RpcError, UiUpdateParams, codes,
};
use sd_plugin_api::ui::{UiLimits, UiPanel};
use sd_plugin_api::{Capability, CapabilitySet, CueNotification};
use serde::Serialize;
use serde_json::{Value, json};

use crate::bridge::{CoreBridge, authorize, run_query};
use crate::config::HostConfig;
use crate::ratelimit::TokenBucket;
use crate::state::PluginState;
use crate::timer::Timers;

/// Maximum size of a JSON schema / settings value accepted from a plugin.
pub(crate) const MAX_VALUE_BYTES: usize = 256 * 1024;
/// Maximum log line length kept.
const MAX_LOG_LINE: usize = 4096;
/// Maximum number of subscription patterns.
const MAX_SUBSCRIPTIONS: usize = 64;

/// Host-wide services shared by all plugin contexts.
pub(crate) struct Shared {
    pub bridge: Arc<dyn CoreBridge>,
    pub registries: Arc<Registries>,
    /// cue kind → owning plugin id (only active plugins).
    pub kind_owner: RwLock<BTreeMap<String, String>>,
    /// running cue id → (plugin id, cue kind).
    pub cue_owner: Mutex<HashMap<String, (String, String)>>,
    pub notify_tx: Sender<CueNotification>,
    pub timers: Timers,
    pub config: HostConfig,
}

/// One log line of a plugin (Plugins window, PLG-30).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogLine {
    /// Unix time in milliseconds.
    pub ts_ms: u64,
    pub level: LogLevel,
    pub message: String,
}

/// Latest state of a plugin panel (layout + values set by `ui.update`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PanelState {
    pub layout: UiPanel,
    pub values: serde_json::Map<String, Value>,
}

pub(crate) struct PluginContext {
    pub id: String,
    pub manifest: Arc<Manifest>,
    pub root: PathBuf,
    pub caps: CapabilitySet,
    pub shared: Arc<Shared>,
    origin: Origin,
    state: Mutex<PluginState>,
    settings: Mutex<Value>,
    subscriptions: RwLock<Vec<String>>,
    running: Mutex<BTreeSet<String>>,
    kinds: Mutex<BTreeSet<String>>,
    panels: Mutex<BTreeMap<String, PanelState>>,
    logs: Mutex<VecDeque<LogLine>>,
    limiter: Mutex<TokenBucket>,
}

impl std::fmt::Debug for PluginContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginContext")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

fn value_size(v: &Value) -> usize {
    serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX)
}

impl PluginContext {
    pub(crate) fn new(
        manifest: Arc<Manifest>,
        root: PathBuf,
        caps: CapabilitySet,
        settings: Value,
        shared: Arc<Shared>,
    ) -> Self {
        let id = manifest.id().to_owned();
        let rate = shared.config.rate;
        Self {
            origin: Origin::Plugin(id.clone()),
            id,
            manifest,
            root,
            caps,
            shared,
            state: Mutex::new(PluginState::Loading),
            settings: Mutex::new(settings),
            subscriptions: RwLock::new(Vec::new()),
            running: Mutex::new(BTreeSet::new()),
            kinds: Mutex::new(BTreeSet::new()),
            panels: Mutex::new(BTreeMap::new()),
            logs: Mutex::new(VecDeque::new()),
            limiter: Mutex::new(TokenBucket::new(rate.burst, rate.per_sec)),
        }
    }

    // ─────────────── state ───────────────

    pub(crate) fn state(&self) -> PluginState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set_state(&self, s: PluginState) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }

    pub(crate) fn alert(&self, level: AlertLevel, code: &str, message: String, hint: &str) {
        self.shared.bridge.alert(
            Alert::new(level, code, message, hint).with_source(&format!("plugin:{}", self.id)),
        );
    }

    /// Removes everything the plugin contributed and fails its running cues. Used on crash
    /// (before a restart), failure and unload.
    pub(crate) fn teardown(&self, cue_reason: &str) {
        let r = &self.shared.registries;
        let o = &self.origin;
        r.cue_kinds.remove_origin(o);
        r.trigger_kinds.remove_origin(o);
        r.actions.remove_origin(o);
        r.importers.remove_origin(o);
        r.panels.remove_origin(o);
        r.inspectors.remove_origin(o);
        r.control_surfaces.remove_origin(o);
        r.exporters.remove_origin(o);
        r.themes.remove_origin(o);
        {
            let mut owner = self
                .shared
                .kind_owner
                .write()
                .unwrap_or_else(|e| e.into_inner());
            owner.retain(|_, p| p != &self.id);
        }
        self.kinds.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.panels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.subscriptions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let running: Vec<String> =
            std::mem::take(&mut *self.running.lock().unwrap_or_else(|e| e.into_inner()))
                .into_iter()
                .collect();
        for cue in running {
            self.release_cue(&cue);
            let _ = self.shared.notify_tx.send(CueNotification::Failed {
                cue_id: CueId::from_raw(cue),
                reason: cue_reason.to_owned(),
            });
        }
    }

    /// Marks the plugin `Failed`, removes its contributions and alerts the operator (§8.7).
    /// The show continues.
    pub(crate) fn fail(&self, reason: &str) {
        tracing::error!(plugin = %self.id, %reason, "plugin failed");
        self.log(LogLevel::Error, format!("plugin failed: {reason}"));
        self.teardown(&format!("plugin `{}` failed: {reason}", self.id));
        self.set_state(PluginState::Failed(reason.to_owned()));
        self.alert(
            AlertLevel::Error,
            "plugin.failed",
            format!("Plugin «{}» stopped: {reason}", self.manifest.plugin.name),
            "The show continues without it. See the plugin log in the Plugins window; re-enable it after fixing the cause.",
        );
    }

    /// PLG-21 rate limiting. `false` = drop / reject.
    pub(crate) fn allow_message(&self) -> bool {
        self.limiter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .try_take()
    }

    // ─────────────── logs ───────────────

    pub(crate) fn log(&self, level: LogLevel, message: String) {
        let message = truncate(message, MAX_LOG_LINE);
        match level {
            LogLevel::Debug => tracing::debug!(plugin = %self.id, "{message}"),
            LogLevel::Info => tracing::info!(plugin = %self.id, "{message}"),
            LogLevel::Warn => tracing::warn!(plugin = %self.id, "{message}"),
            LogLevel::Error => tracing::error!(plugin = %self.id, "{message}"),
        }
        let mut logs = self.logs.lock().unwrap_or_else(|e| e.into_inner());
        logs.push_back(LogLine {
            ts_ms: now_ms(),
            level,
            message,
        });
        while logs.len() > self.shared.config.log_lines.max(1) {
            logs.pop_front();
        }
    }

    pub(crate) fn logs(&self) -> Vec<LogLine> {
        self.logs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    // ─────────────── registration ───────────────

    fn check_declared(&self, id: &str, declared: &[&str], what: &str) -> Result<(), RpcError> {
        if !is_valid_contribution_id(id) {
            return Err(RpcError::invalid_params(format!(
                "{what} id `{id}` must be namespaced, e.g. `demo.say`"
            )));
        }
        if !declared.is_empty() && !declared.contains(&id) {
            return Err(RpcError::invalid_params(format!(
                "{what} `{id}` is not declared in plugin.toml [contributes]"
            )));
        }
        Ok(())
    }

    fn check_schema(schema: &Option<Value>) -> Result<Value, RpcError> {
        match schema {
            None => Ok(json!({"type": "object"})),
            Some(v) if !v.is_object() => {
                Err(RpcError::invalid_params("schema must be a JSON object"))
            }
            Some(v) if value_size(v) > MAX_VALUE_BYTES => {
                Err(RpcError::new(codes::TOO_LARGE, "schema too large"))
            }
            Some(v) => Ok(v.clone()),
        }
    }

    fn dup(e: sd_core::registry::RegistryError) -> RpcError {
        RpcError::new(codes::INVALID_PARAMS, e.to_string())
    }

    /// Registers one cue kind (PLG-23).
    pub(crate) fn register_cue_kind(&self, d: &CueKindDecl) -> Result<(), RpcError> {
        let declared: Vec<&str> = self
            .manifest
            .contributes
            .cue_kinds
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        self.check_declared(&d.id, &declared, "cue kind")?;
        let schema = Self::check_schema(&d.schema)?;
        let title = truncate(d.title.clone(), 128);
        self.shared
            .registries
            .cue_kinds
            .register(
                &d.id,
                self.origin.clone(),
                CueKindInfo {
                    title,
                    params_schema: schema,
                    accepts_assets: Vec::new(),
                },
            )
            .map_err(Self::dup)?;
        self.kinds
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(d.id.clone());
        self.shared
            .kind_owner
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(d.id.clone(), self.id.clone());
        Ok(())
    }

    /// `register`: any subset of contributions. Returns registered ids.
    pub(crate) fn register(&self, p: &RegisterParams) -> Result<Vec<String>, RpcError> {
        let c = &self.manifest.contributes;
        let mut out = Vec::new();
        for d in &p.cue_kinds {
            self.register_cue_kind(d)?;
            out.push(d.id.clone());
        }
        let trig: Vec<&str> = c.triggers.iter().map(|x| x.id.as_str()).collect();
        for d in &p.triggers {
            self.check_declared(&d.id, &trig, "trigger kind")?;
            let schema = Self::check_schema(&d.schema)?;
            self.shared
                .registries
                .trigger_kinds
                .register(
                    &d.id,
                    self.origin.clone(),
                    TriggerKindInfo {
                        title: truncate(d.title.clone(), 128),
                        schema,
                    },
                )
                .map_err(Self::dup)?;
            out.push(d.id.clone());
        }
        let acts: Vec<&str> = c.actions.iter().map(|x| x.id.as_str()).collect();
        for d in &p.actions {
            self.check_declared(&d.id, &acts, "action")?;
            let schema = Self::check_schema(&d.schema)?;
            self.shared
                .registries
                .actions
                .register(
                    &d.id,
                    self.origin.clone(),
                    ActionInfo {
                        title: truncate(d.title.clone(), 128),
                        args_schema: schema,
                    },
                )
                .map_err(Self::dup)?;
            out.push(d.id.clone());
        }
        let imps: Vec<&str> = c.importers.iter().map(|x| x.id.as_str()).collect();
        for d in &p.importers {
            self.check_declared(&d.id, &imps, "importer")?;
            if d.extensions.len() > 32 || d.extensions.iter().any(|e| e.len() > 16) {
                return Err(RpcError::invalid_params("too many / too long extensions"));
            }
            self.shared
                .registries
                .importers
                .register(
                    &d.id,
                    self.origin.clone(),
                    ImporterInfo {
                        title: truncate(d.title.clone(), 128),
                        extensions: d.extensions.clone(),
                    },
                )
                .map_err(Self::dup)?;
            out.push(d.id.clone());
        }
        let pans: Vec<&str> = c.panels.iter().map(|x| x.id.as_str()).collect();
        for d in &p.panels {
            if !self.caps.allows(Capability::UiPanel) {
                return Err(RpcError::permission_denied(Capability::UiPanel.as_str()));
            }
            self.check_declared(&d.id, &pans, "panel")?;
            d.layout
                .validate(&UiLimits::default())
                .map_err(|e| RpcError::invalid_params(e.to_string()))?;
            self.register_panel(&d.id, &d.title, d.layout.clone())?;
            out.push(d.id.clone());
        }
        Ok(out)
    }

    fn register_panel(&self, id: &str, title: &str, layout: UiPanel) -> Result<(), RpcError> {
        self.shared
            .registries
            .panels
            .register(
                id,
                self.origin.clone(),
                PanelInfo {
                    title: truncate(title.to_owned(), 128),
                    layout: serde_json::to_value(&layout).unwrap_or(Value::Null),
                },
            )
            .map_err(Self::dup)?;
        self.panels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                id.to_owned(),
                PanelState {
                    layout,
                    values: serde_json::Map::new(),
                },
            );
        Ok(())
    }

    /// Reads a JSON file from the plugin folder (schemas, panels) with a size limit.
    fn read_plugin_json(&self, rel: &str) -> Option<Value> {
        if !sd_plugin_api::manifest::is_safe_relative_path(rel) {
            return None;
        }
        let path = self.root.join(rel);
        let meta = std::fs::metadata(&path).ok()?;
        if meta.len() > MAX_VALUE_BYTES as u64 {
            self.log(LogLevel::Warn, format!("{rel} is too large, ignored"));
            return None;
        }
        let text = std::fs::read(&path).ok()?;
        match serde_json::from_slice(&text) {
            Ok(v) => Some(v),
            Err(e) => {
                self.log(LogLevel::Warn, format!("{rel}: invalid JSON: {e}"));
                None
            }
        }
    }

    /// Registers manifest contributions by id (from the `initialize` result's `registered`).
    pub(crate) fn register_manifest_ids(&self, ids: &[String]) -> Result<(), RpcError> {
        let c = &self.manifest.contributes;
        for id in ids {
            if let Some(k) = c.cue_kinds.iter().find(|k| &k.id == id) {
                let schema = k.schema.as_deref().and_then(|s| self.read_plugin_json(s));
                self.register_cue_kind(&CueKindDecl {
                    id: k.id.clone(),
                    title: k.title.clone(),
                    schema,
                })?;
            } else if let Some(p) = c.panels.iter().find(|p| &p.id == id) {
                if !self.caps.allows(Capability::UiPanel) {
                    return Err(RpcError::permission_denied(Capability::UiPanel.as_str()));
                }
                let layout =
                    p.ui.as_deref()
                        .and_then(|u| self.read_plugin_json(u))
                        .ok_or_else(|| {
                            RpcError::invalid_params(format!("panel `{id}` has no readable layout"))
                        })?;
                let layout: UiPanel = serde_json::from_value(layout)
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                layout
                    .validate(&UiLimits::default())
                    .map_err(|e| RpcError::invalid_params(e.to_string()))?;
                self.register_panel(&p.id, &p.title, layout)?;
            } else if let Some(t) = c.triggers.iter().find(|t| &t.id == id) {
                let schema = t.schema.as_deref().and_then(|s| self.read_plugin_json(s));
                self.register(&RegisterParams {
                    triggers: vec![rpc::SchemaDecl {
                        id: t.id.clone(),
                        title: t.title.clone(),
                        schema,
                    }],
                    ..Default::default()
                })?;
            } else if let Some(a) = c.actions.iter().find(|a| &a.id == id) {
                let schema = a.schema.as_deref().and_then(|s| self.read_plugin_json(s));
                self.register(&RegisterParams {
                    actions: vec![rpc::SchemaDecl {
                        id: a.id.clone(),
                        title: a.title.clone(),
                        schema,
                    }],
                    ..Default::default()
                })?;
            } else if let Some(i) = c.importers.iter().find(|i| &i.id == id) {
                self.register(&RegisterParams {
                    importers: vec![rpc::ImporterDecl {
                        id: i.id.clone(),
                        title: i.title.clone(),
                        extensions: i.extensions.clone(),
                    }],
                    ..Default::default()
                })?;
            } else if !self
                .kinds
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(id)
            {
                return Err(RpcError::invalid_params(format!(
                    "`{id}` is not declared in plugin.toml [contributes]"
                )));
            }
        }
        Ok(())
    }

    // ─────────────── commands / queries / subscriptions ───────────────

    /// `command.send` / `sd.command`.
    pub(crate) fn command(&self, payload: Value) -> Result<Value, RpcError> {
        if value_size(&payload) > MAX_VALUE_BYTES {
            return Err(RpcError::new(codes::TOO_LARGE, "command too large"));
        }
        let payload: sd_model::CommandPayload = serde_json::from_value(payload)
            .map_err(|e| RpcError::invalid_params(format!("not a command: {e}")))?;
        authorize(&payload, &self.caps).map_err(|e| RpcError::from_command_error(&e))?;
        let cmd = Command::new(CommandSource::Plugin(self.id.clone()), payload);
        match self.shared.bridge.submit(cmd) {
            Ok(events) => Ok(json!({ "events": events.len() })),
            Err(e) => Err(RpcError::from_command_error(&e)),
        }
    }

    /// `query` / `sd.query` (needs `project.read`).
    pub(crate) fn query(&self, q: &QueryParams) -> Result<Value, RpcError> {
        if !self.caps.allows(Capability::ProjectRead) {
            return Err(RpcError::permission_denied(
                Capability::ProjectRead.as_str(),
            ));
        }
        let doc = self.shared.bridge.snapshot();
        run_query(&doc, &q.what, &q.args)
    }

    /// `subscribe` / `sd.on`. Returns the accepted patterns.
    pub(crate) fn subscribe(&self, topics: &[String]) -> Result<Vec<String>, RpcError> {
        let mut subs = self
            .subscriptions
            .write()
            .unwrap_or_else(|e| e.into_inner());
        for t in topics {
            if t.is_empty() || t.len() > 64 || !t.is_ascii() {
                return Err(RpcError::invalid_params(format!("bad topic `{t}`")));
            }
            if rpc::topic_needs_project_read(t) && !self.caps.allows(Capability::ProjectRead) {
                return Err(
                    RpcError::permission_denied(Capability::ProjectRead.as_str())
                        .with_data(json!({ "topic": t })),
                );
            }
        }
        for t in topics {
            if !subs.contains(t) {
                if subs.len() >= MAX_SUBSCRIPTIONS {
                    return Err(RpcError::invalid_params("too many subscriptions"));
                }
                subs.push(t.clone());
            }
        }
        Ok(topics.to_vec())
    }

    pub(crate) fn is_subscribed(&self, topic: &str) -> bool {
        self.subscriptions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|p| rpc::topic_matches(p, topic))
    }

    // ─────────────── settings (PLG-15) ───────────────

    pub(crate) fn settings_get(&self, key: Option<&str>) -> Value {
        let s = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        match key {
            None => s.clone(),
            Some(k) => s.get(k).cloned().unwrap_or(Value::Null),
        }
    }

    /// Stores settings in the project (`plugin.settings`, own id only; needs no capability).
    pub(crate) fn settings_set(&self, key: Option<&str>, value: Value) -> Result<(), RpcError> {
        let mut next = self.settings_get(None);
        match key {
            None => next = value,
            Some(k) => {
                if k.is_empty() || k.len() > 128 {
                    return Err(RpcError::invalid_params("bad settings key"));
                }
                if !next.is_object() {
                    next = Value::Object(serde_json::Map::new());
                }
                if let Value::Object(m) = &mut next {
                    m.insert(k.to_owned(), value);
                }
            }
        }
        if value_size(&next) > MAX_VALUE_BYTES {
            return Err(RpcError::new(codes::TOO_LARGE, "settings too large"));
        }
        let cmd = Command::new(
            CommandSource::Plugin(self.id.clone()),
            sd_model::CommandPayload::PluginSettingsSet {
                id: self.id.clone(),
                value: next.clone(),
            },
        );
        self.shared
            .bridge
            .submit(cmd)
            .map_err(|e| RpcError::from_command_error(&e))?;
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(())
    }

    /// Settings changed from outside (UI form): update the cached copy.
    pub(crate) fn replace_settings(&self, v: Value) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }

    // ─────────────── UI (PLG-22) ───────────────

    pub(crate) fn ui_update(&self, p: UiUpdateParams) -> Result<(), RpcError> {
        if !self.caps.allows(Capability::UiPanel) {
            return Err(RpcError::permission_denied(Capability::UiPanel.as_str()));
        }
        let mut panels = self.panels.lock().unwrap_or_else(|e| e.into_inner());
        let panel = panels
            .get_mut(&p.panel)
            .ok_or_else(|| RpcError::invalid_params(format!("unknown panel `{}`", p.panel)))?;
        if let Some(root) = p.root {
            root.validate(&UiLimits::default())
                .map_err(|e| RpcError::invalid_params(e.to_string()))?;
            panel.layout.root = root;
        }
        if value_size(&Value::Object(p.values.clone())) > MAX_VALUE_BYTES {
            return Err(RpcError::new(codes::TOO_LARGE, "ui values too large"));
        }
        for (k, v) in p.values {
            panel.values.insert(k, v);
        }
        Ok(())
    }

    pub(crate) fn panel(&self, id: &str) -> Option<PanelState> {
        self.panels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    // ─────────────── cues ───────────────

    pub(crate) fn owns_kind(&self, kind: &str) -> bool {
        self.kinds
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(kind)
    }

    /// Called by the host when it routes a start to this plugin (before the plugin thread sees
    /// it, so an immediate stop is never lost).
    pub(crate) fn mark_running(&self, cue: &str, kind: &str) {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cue.to_owned());
        self.shared
            .cue_owner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cue.to_owned(), (self.id.clone(), kind.to_owned()));
    }

    fn release_cue(&self, cue: &str) {
        let mut owners = self
            .shared
            .cue_owner
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if owners.get(cue).is_some_and(|(p, _)| p == &self.id) {
            owners.remove(cue);
        }
    }

    fn take_running(&self, cue: &str) -> bool {
        let was = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(cue);
        if was {
            self.release_cue(cue);
        }
        was
    }

    pub(crate) fn is_running(&self, cue: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(cue)
    }

    /// Host stopped the cue: forget it (later `cue.finished` from the plugin is ignored).
    pub(crate) fn forget_cue(&self, cue: &str) {
        self.take_running(cue);
    }

    /// `cue.finished` (ignored unless the cue is running on this plugin — never trust).
    pub(crate) fn cue_finished(&self, cue: &str) -> bool {
        if !self.take_running(cue) {
            return false;
        }
        let _ = self.shared.notify_tx.send(CueNotification::Finished {
            cue_id: CueId::from_raw(cue),
        });
        true
    }

    pub(crate) fn cue_failed(&self, cue: &str, reason: &str) -> bool {
        if !self.take_running(cue) {
            return false;
        }
        let _ = self.shared.notify_tx.send(CueNotification::Failed {
            cue_id: CueId::from_raw(cue),
            reason: truncate(reason.to_owned(), 1024),
        });
        true
    }

    pub(crate) fn cue_running(&self, cue: &str) {
        if self.is_running(cue) {
            let _ = self.shared.notify_tx.send(CueNotification::Running {
                cue_id: CueId::from_raw(cue),
            });
        }
    }

    pub(crate) fn cue_progress(&self, cue: &str, progress: f32, message: Option<String>) -> bool {
        if !self.is_running(cue) || !progress.is_finite() {
            return false;
        }
        let _ = self.shared.notify_tx.send(CueNotification::Progress {
            cue_id: CueId::from_raw(cue),
            progress: progress.min(1.0),
            message: message.map(|m| truncate(m, 256)),
        });
        true
    }
}

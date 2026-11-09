//! JSON-RPC 2.0 messages and the plugin method catalogue (§15.6, Appendix B.2).
//!
//! The same contract is used by script plugins (as Lua calls) and process plugins (as JSON-RPC
//! over stdio, framed by [`crate::framing`]). Times are microseconds.
//!
//! **Host → plugin** requests: [`methods::INITIALIZE`], [`methods::SHUTDOWN`],
//! [`methods::CUE_START`], [`methods::CUE_STOP`], [`methods::CUE_PAUSE`],
//! [`methods::CUE_RESUME`], [`methods::CUE_ARM`], [`methods::TRIGGER_ARM`],
//! [`methods::TRIGGER_DISARM`], [`methods::PING`]; notifications: [`methods::EVENT`],
//! [`methods::UI_EVENT`], [`methods::SETTINGS_CHANGED`], [`methods::TIMER_FIRED`].
//!
//! **Plugin → host** requests: [`methods::REGISTER`], [`methods::COMMAND_SEND`],
//! [`methods::QUERY`], [`methods::SUBSCRIBE`], [`methods::LOG`], [`methods::SETTINGS_GET`],
//! [`methods::SETTINGS_SET`], [`methods::TIMER`], [`methods::UI_UPDATE`]; notifications:
//! [`methods::CUE_FINISHED`], [`methods::CUE_FAILED`], [`methods::CUE_PROGRESS`] (and
//! [`methods::LOG`] may also be sent as a notification).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ui::{UiNode, UiPanel};

/// Method names.
pub mod methods {
    // host → plugin
    pub const INITIALIZE: &str = "initialize";
    pub const SHUTDOWN: &str = "shutdown";
    pub const CUE_START: &str = "cue.start";
    pub const CUE_STOP: &str = "cue.stop";
    pub const CUE_PAUSE: &str = "cue.pause";
    pub const CUE_RESUME: &str = "cue.resume";
    pub const CUE_ARM: &str = "cue.arm";
    pub const TRIGGER_ARM: &str = "trigger.arm";
    pub const TRIGGER_DISARM: &str = "trigger.disarm";
    pub const EVENT: &str = "event";
    pub const UI_EVENT: &str = "ui.event";
    pub const SETTINGS_CHANGED: &str = "settings.changed";
    /// Fires a timer requested with [`TIMER`].
    pub const TIMER_FIRED: &str = "timer.fired";
    /// Supervisor heartbeat (PLG-11). The plugin must answer with any `result` (e.g. `{}`).
    pub const PING: &str = "$/ping";

    // plugin → host
    pub const REGISTER: &str = "register";
    pub const COMMAND_SEND: &str = "command.send";
    pub const QUERY: &str = "query";
    pub const SUBSCRIBE: &str = "subscribe";
    pub const LOG: &str = "log";
    pub const SETTINGS_GET: &str = "settings.get";
    pub const SETTINGS_SET: &str = "settings.set";
    pub const TIMER: &str = "timer";
    pub const UI_UPDATE: &str = "ui.update";
    pub const CUE_FINISHED: &str = "cue.finished";
    pub const CUE_FAILED: &str = "cue.failed";
    pub const CUE_PROGRESS: &str = "cue.progress";

    /// Methods a plugin may call on the host (requests or notifications).
    pub const PLUGIN_TO_HOST: [&str; 12] = [
        REGISTER,
        COMMAND_SEND,
        QUERY,
        SUBSCRIBE,
        LOG,
        SETTINGS_GET,
        SETTINGS_SET,
        TIMER,
        UI_UPDATE,
        CUE_FINISHED,
        CUE_FAILED,
        CUE_PROGRESS,
    ];
}

/// Standard and Orpheus-specific JSON-RPC error codes.
pub mod codes {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    pub const INTERNAL_ERROR: i64 = -32603;
    /// Missing capability (§15.4).
    pub const PERMISSION_DENIED: i64 = -32001;
    /// Too many messages (PLG-21).
    pub const RATE_LIMITED: i64 = -32002;
    /// Message or field too large (PLG-21).
    pub const TOO_LARGE: i64 = -32003;
    /// The core rejected a command; `data` carries the `CommandError`.
    pub const COMMAND_FAILED: i64 = -32004;
    /// Cue kind / feature not supported by the receiver.
    pub const UNSUPPORTED: i64 = -32005;
}

/// Request id: number or string (JSON-RPC 2.0; `null` ids are rejected).
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(untagged)]
pub enum RequestId {
    Num(i64),
    Str(String),
}

/// JSON-RPC error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, thiserror::Error)]
#[error("{message} ({code})")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
    pub fn invalid_params(msg: impl Into<String>) -> Self {
        Self::new(codes::INVALID_PARAMS, msg)
    }
    pub fn method_not_found(method: &str) -> Self {
        Self::new(
            codes::METHOD_NOT_FOUND,
            format!("unknown method `{method}`"),
        )
    }
    pub fn permission_denied(cap: &str) -> Self {
        Self::new(
            codes::PERMISSION_DENIED,
            format!("capability `{cap}` is not granted"),
        )
    }
    /// Maps a core `CommandError` (ARC-15) to a JSON-RPC error carrying it in `data`.
    pub fn from_command_error(e: &sd_model::CommandError) -> Self {
        let code = match e.code {
            sd_model::ErrorCode::PermissionDenied => codes::PERMISSION_DENIED,
            sd_model::ErrorCode::InvalidArgument => codes::INVALID_PARAMS,
            sd_model::ErrorCode::Unsupported => codes::UNSUPPORTED,
            _ => codes::COMMAND_FAILED,
        };
        Self::new(code, e.message.clone()).with_data(serde_json::to_value(e).unwrap_or(Value::Null))
    }
}

/// A request (has an id, expects a response).
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: RequestId,
    pub method: String,
    pub params: Value,
}

/// A notification (no id, no response).
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

/// A response: exactly one of `result` / `error`. `id` is `None` only for errors about
/// unparseable requests.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub id: Option<RequestId>,
    pub result: Result<Value, RpcError>,
}

/// Any JSON-RPC 2.0 message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Notification(Notification),
    Response(Response),
}

/// Limits for decoding untrusted messages (PLG-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageLimits {
    /// Maximum `method` length.
    pub max_method_len: usize,
    /// Maximum JSON nesting depth of the whole message.
    pub max_depth: usize,
    /// Maximum length of any string inside the message.
    pub max_string_len: usize,
}

impl Default for MessageLimits {
    fn default() -> Self {
        Self {
            max_method_len: 64,
            max_depth: 32,
            max_string_len: 256 * 1024,
        }
    }
}

/// Malformed message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("invalid JSON: {0}")]
    Json(String),
    #[error("not a JSON-RPC 2.0 message: {0}")]
    Invalid(String),
    #[error("message exceeds limits: {0}")]
    Limits(String),
}

impl ProtocolError {
    /// JSON-RPC error code for answering the offending message.
    pub fn code(&self) -> i64 {
        match self {
            Self::Json(_) => codes::PARSE_ERROR,
            Self::Invalid(_) => codes::INVALID_REQUEST,
            Self::Limits(_) => codes::TOO_LARGE,
        }
    }
}

fn check_limits(v: &Value, depth: usize, l: &MessageLimits) -> Result<(), ProtocolError> {
    if depth > l.max_depth {
        return Err(ProtocolError::Limits(format!(
            "nesting deeper than {}",
            l.max_depth
        )));
    }
    match v {
        Value::String(s) if s.len() > l.max_string_len => Err(ProtocolError::Limits(format!(
            "string longer than {} bytes",
            l.max_string_len
        ))),
        Value::Array(a) => a.iter().try_for_each(|x| check_limits(x, depth + 1, l)),
        Value::Object(o) => o.iter().try_for_each(|(k, x)| {
            if k.len() > l.max_string_len {
                return Err(ProtocolError::Limits("key too long".into()));
            }
            check_limits(x, depth + 1, l)
        }),
        _ => Ok(()),
    }
}

impl Message {
    pub fn request(id: RequestId, method: &str, params: Value) -> Self {
        Self::Request(Request {
            id,
            method: method.to_owned(),
            params,
        })
    }
    pub fn notification(method: &str, params: Value) -> Self {
        Self::Notification(Notification {
            method: method.to_owned(),
            params,
        })
    }
    pub fn ok(id: RequestId, result: Value) -> Self {
        Self::Response(Response {
            id: Some(id),
            result: Ok(result),
        })
    }
    pub fn err(id: Option<RequestId>, error: RpcError) -> Self {
        Self::Response(Response {
            id,
            result: Err(error),
        })
    }

    /// Serializes to the wire form `{"jsonrpc":"2.0",…}`.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("jsonrpc".into(), Value::from("2.0"));
        let id_v = |id: &RequestId| serde_json::to_value(id).unwrap_or(Value::Null);
        match self {
            Self::Request(r) => {
                m.insert("id".into(), id_v(&r.id));
                m.insert("method".into(), Value::from(r.method.clone()));
                if !r.params.is_null() {
                    m.insert("params".into(), r.params.clone());
                }
            }
            Self::Notification(n) => {
                m.insert("method".into(), Value::from(n.method.clone()));
                if !n.params.is_null() {
                    m.insert("params".into(), n.params.clone());
                }
            }
            Self::Response(r) => {
                m.insert("id".into(), r.id.as_ref().map(id_v).unwrap_or(Value::Null));
                match &r.result {
                    Ok(v) => m.insert("result".into(), v.clone()),
                    Err(e) => m.insert(
                        "error".into(),
                        serde_json::to_value(e).unwrap_or(Value::Null),
                    ),
                };
            }
        }
        Value::Object(m)
    }

    /// Serializes to bytes (the frame body).
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.to_value()).unwrap_or_default()
    }

    /// Decodes and validates an untrusted frame body.
    pub fn from_slice(bytes: &[u8], limits: &MessageLimits) -> Result<Self, ProtocolError> {
        let v: Value =
            serde_json::from_slice(bytes).map_err(|e| ProtocolError::Json(e.to_string()))?;
        Self::from_value(v, limits)
    }

    /// Validates a parsed JSON value as a JSON-RPC 2.0 message.
    pub fn from_value(v: Value, limits: &MessageLimits) -> Result<Self, ProtocolError> {
        check_limits(&v, 0, limits)?;
        let Value::Object(mut o) = v else {
            return Err(ProtocolError::Invalid(
                "expected an object (batches are not supported)".into(),
            ));
        };
        if o.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Err(ProtocolError::Invalid("`jsonrpc` must be \"2.0\"".into()));
        }
        let id = match o.remove("id") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::Number(n)) => {
                Some(Some(RequestId::Num(n.as_i64().ok_or_else(|| {
                    ProtocolError::Invalid("numeric id must be an integer".into())
                })?)))
            }
            Some(Value::String(s)) => {
                if s.len() > 128 {
                    return Err(ProtocolError::Limits("id too long".into()));
                }
                Some(Some(RequestId::Str(s)))
            }
            Some(_) => return Err(ProtocolError::Invalid("bad `id` type".into())),
        };
        let params = o.remove("params").unwrap_or(Value::Null);
        if !matches!(params, Value::Null | Value::Object(_) | Value::Array(_)) {
            return Err(ProtocolError::Invalid(
                "`params` must be an object or array".into(),
            ));
        }
        if let Some(method) = o.remove("method") {
            let Value::String(method) = method else {
                return Err(ProtocolError::Invalid("`method` must be a string".into()));
            };
            if method.is_empty() || method.len() > limits.max_method_len {
                return Err(ProtocolError::Limits("bad method length".into()));
            }
            return match id {
                None => Ok(Self::Notification(Notification { method, params })),
                Some(Some(id)) => Ok(Self::Request(Request { id, method, params })),
                Some(None) => Err(ProtocolError::Invalid("request id must not be null".into())),
            };
        }
        let id = id.ok_or_else(|| ProtocolError::Invalid("response without `id`".into()))?;
        match (o.remove("result"), o.remove("error")) {
            (Some(r), None) => Ok(Self::Response(Response { id, result: Ok(r) })),
            (None, Some(e)) => {
                let e: RpcError = serde_json::from_value(e)
                    .map_err(|e| ProtocolError::Invalid(format!("bad `error`: {e}")))?;
                Ok(Self::Response(Response { id, result: Err(e) }))
            }
            _ => Err(ProtocolError::Invalid(
                "response needs exactly one of `result` / `error`".into(),
            )),
        }
    }
}

/// Decodes typed params, mapping failures to `INVALID_PARAMS`.
pub fn parse_params<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, RpcError> {
    let v = if params.is_null() {
        Value::Object(Map::new())
    } else {
        params.clone()
    };
    serde_json::from_value(v).map_err(|e| RpcError::invalid_params(e.to_string()))
}

// ───────────────────────────── host → plugin params ─────────────────────────────

/// `initialize` params (Appendix B.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InitializeParams {
    pub host_version: String,
    pub api_version: String,
    /// Effective capability names (requested ∩ granted).
    pub granted: Vec<String>,
    /// Current plugin settings from the project (PLG-15).
    #[serde(default)]
    pub settings: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    /// Private writable data folder of the plugin, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<String>,
}

/// `initialize` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InitializeResult {
    pub plugin_version: String,
    /// Ids of manifest contributions the plugin activates (resolved from `[contributes]`).
    #[serde(default)]
    pub registered: Vec<String>,
}

/// `cue.start` / `cue.arm` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueStartParams {
    pub cue_id: String,
    pub kind: String,
    #[serde(default)]
    pub params: Value,
    /// Planned start on the core clock, µs (CLK-03).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_us: Option<i64>,
}

/// Cue state reported by a plugin executor (PLG-23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CueRunState {
    Running,
    Finished,
    Failed,
}

/// `cue.start` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueStartResult {
    pub state: CueRunState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `cue.stop` / `cue.pause` / `cue.resume` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueControlParams {
    pub cue_id: String,
}

/// `trigger.arm` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TriggerArmParams {
    /// Opaque id chosen by the host; echoed by the plugin when the trigger fires.
    pub trigger_id: String,
    pub kind: String,
    #[serde(default)]
    pub config: Value,
}

/// `trigger.disarm` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TriggerDisarmParams {
    pub trigger_id: String,
}

/// `event` notification params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EventParams {
    /// Topic, see [`event_topics`].
    pub topic: String,
    /// Topic-specific payload (e.g. `{"cue_id": "…"}` for `cue.finished`).
    pub data: Value,
}

/// `ui.event` notification params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiEventParams {
    pub panel: String,
    /// Element id inside the panel.
    pub element: String,
    #[serde(default)]
    pub value: Value,
}

/// `settings.changed` notification params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsChangedParams {
    pub settings: Value,
}

/// `timer.fired` notification params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimerFiredParams {
    pub token: String,
}

// ───────────────────────────── plugin → host params ─────────────────────────────

/// A cue kind declared at runtime (`register`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueKindDecl {
    pub id: String,
    pub title: String,
    /// JSON Schema of `params` (inline). Defaults to `{"type":"object"}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

/// A trigger kind / action declared at runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaDecl {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

/// A panel declared at runtime (needs `ui.panel`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PanelDecl {
    pub id: String,
    pub title: String,
    pub layout: UiPanel,
}

/// An importer declared at runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImporterDecl {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub extensions: Vec<String>,
}

/// `register` params: any subset of contributions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RegisterParams {
    #[serde(default)]
    pub cue_kinds: Vec<CueKindDecl>,
    #[serde(default)]
    pub triggers: Vec<SchemaDecl>,
    #[serde(default)]
    pub actions: Vec<SchemaDecl>,
    #[serde(default)]
    pub panels: Vec<PanelDecl>,
    #[serde(default)]
    pub importers: Vec<ImporterDecl>,
}

/// `command.send` params are a [`sd_model::CommandPayload`] in its JSON form, e.g.
/// `{"kind":"transport.go"}`. The result is `{"events": n}` or an error.
pub type CommandSendParams = sd_model::CommandPayload;

/// `query` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QueryParams {
    /// One of [`QUERY_TARGETS`].
    pub what: String,
    #[serde(default)]
    pub args: Value,
}

/// Supported `query` targets (all need `project.read`):
/// `project` (name & settings), `sequences` (id/name/kind list), `sequence` (`args.id`),
/// `cue` (`args.id`), `assets` (library list), `document` (whole snapshot).
pub const QUERY_TARGETS: [&str; 6] = [
    "project",
    "sequences",
    "sequence",
    "cue",
    "assets",
    "document",
];

/// `subscribe` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubscribeParams {
    /// Topics, see [`event_topics`]; a trailing `*` matches a prefix (`cue.*`).
    pub topics: Vec<String>,
}

/// Log level for `log`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

/// `log` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LogParams {
    pub level: LogLevel,
    pub message: String,
}

/// `settings.get` params; without `key` the whole settings object is returned.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsGetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// `settings.set` params; without `key`, `value` replaces the whole settings object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsSetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub value: Value,
}

/// `timer` params (needs `timer`). The host answers `{}` and later sends
/// `timer.fired { token }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimerParams {
    pub token: String,
    pub after_ms: u64,
}

/// `ui.update` params (needs `ui.panel`): replace the layout and/or set element values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiUpdateParams {
    pub panel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<UiNode>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub values: Map<String, Value>,
}

/// `cue.finished` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueFinishedParams {
    pub cue_id: String,
}

/// `cue.failed` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueFailedParams {
    pub cue_id: String,
    #[serde(default)]
    pub reason: String,
}

/// `cue.progress` params.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueProgressParams {
    pub cue_id: String,
    /// 0.0 ..= 1.0, negative = indeterminate.
    pub progress: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

// ───────────────────────────── event topics ─────────────────────────────

/// Topics an event is published under, with the payload sent in [`EventParams::data`].
///
/// * `cue.started` / `cue.finished` / `cue.stopped` / `cue.failed` / `cue.paused` /
///   `cue.armed` — `{"cue_id"}` (no capability needed);
/// * `cue.state` — `{"cue_id","state"}` for every state change (no capability needed);
/// * `document.changed` — `{"changes": [...]}`, `runtime.<type>` — the runtime event,
///   `job.progress`, `alert` — need `project.read`.
pub fn event_topics(ev: &sd_model::Event) -> Vec<(String, Value)> {
    use sd_model::{CueState, Event, RuntimeEvent};
    let mut out = Vec::new();
    match ev {
        Event::DocumentChanged { changes } => out.push((
            "document.changed".to_owned(),
            serde_json::json!({ "changes": changes }),
        )),
        Event::RuntimeChanged(rt) => {
            if let RuntimeEvent::CueState { cue, state } = rt {
                let id = cue.as_str().to_owned();
                out.push((
                    "cue.state".to_owned(),
                    serde_json::json!({ "cue_id": id, "state": state }),
                ));
                let t = match state {
                    CueState::Running => Some("cue.started"),
                    CueState::Finished => Some("cue.finished"),
                    CueState::Stopped => Some("cue.stopped"),
                    CueState::Failed | CueState::Broken => Some("cue.failed"),
                    CueState::Paused => Some("cue.paused"),
                    CueState::Armed => Some("cue.armed"),
                    _ => None,
                };
                if let Some(t) = t {
                    out.push((t.to_owned(), serde_json::json!({ "cue_id": id })));
                }
            }
            let v = serde_json::to_value(rt).unwrap_or(Value::Null);
            let ty = v
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_owned();
            out.push((format!("runtime.{ty}"), v));
        }
        Event::JobProgress { .. } => out.push((
            "job.progress".to_owned(),
            serde_json::to_value(ev).unwrap_or(Value::Null),
        )),
        Event::Alert(a) => out.push((
            "alert".to_owned(),
            serde_json::to_value(a).unwrap_or(Value::Null),
        )),
    }
    out
}

/// Whether subscribing to `topic` requires `project.read` (everything but `cue.*`).
pub fn topic_needs_project_read(topic: &str) -> bool {
    !topic.starts_with("cue.")
}

/// Whether a subscription pattern (`cue.*`, `cue.finished`, `*`) matches a topic.
pub fn topic_matches(pattern: &str, topic: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => topic.starts_with(prefix),
        None => pattern == topic,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn parse(s: &str) -> Result<Message, ProtocolError> {
        Message::from_slice(s.as_bytes(), &MessageLimits::default())
    }

    #[test]
    fn appendix_b2_examples_parse() {
        let m = parse(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "host_version":"0.5.0","api_version":"1.0",
  "granted":["net.tcp","runtime.control","ui.panel"],
  "settings":{"host":"127.0.0.1","port":4455}}}"#,
        )
        .unwrap();
        let Message::Request(r) = m else { panic!() };
        let p: InitializeParams = parse_params(&r.params).unwrap();
        assert_eq!(p.granted.len(), 3);

        let m = parse(r#"{"jsonrpc":"2.0","id":1,"result":{"plugin_version":"0.3.1","registered":["obs.scene"]}}"#).unwrap();
        let Message::Response(Response { result: Ok(v), .. }) = m else {
            panic!()
        };
        let r: InitializeResult = serde_json::from_value(v).unwrap();
        assert_eq!(r.registered, vec!["obs.scene"]);

        let m = parse(r#"{"jsonrpc":"2.0","id":2,"method":"cue.start","params":{"cue_id":"0194f3a0","kind":"obs.scene","params":{"scene":"Main"},"at_us":1234567890}}"#).unwrap();
        let Message::Request(r) = m else { panic!() };
        let p: CueStartParams = parse_params(&r.params).unwrap();
        assert_eq!(p.at_us, Some(1_234_567_890));

        let m =
            parse(r#"{"jsonrpc":"2.0","method":"cue.finished","params":{"cue_id":"0194f3a0"}}"#)
                .unwrap();
        assert!(matches!(m, Message::Notification(_)));

        let m = parse(
            r#"{"jsonrpc":"2.0","id":10,"method":"command.send","params":{"kind":"transport.go"}}"#,
        )
        .unwrap();
        let Message::Request(r) = m else { panic!() };
        let p: CommandSendParams = parse_params(&r.params).unwrap();
        assert_eq!(p, sd_model::CommandPayload::Go);
    }

    #[test]
    fn roundtrip() {
        for m in [
            Message::request(RequestId::Num(7), "x.y", serde_json::json!({"a":1})),
            Message::request(RequestId::Str("s".into()), "x", Value::Null),
            Message::notification("log", serde_json::json!({"level":"info","message":"hi"})),
            Message::ok(RequestId::Num(1), serde_json::json!({})),
            Message::err(Some(RequestId::Num(2)), RpcError::method_not_found("zz")),
        ] {
            let back = Message::from_slice(&m.to_bytes(), &MessageLimits::default()).unwrap();
            assert_eq!(back, m);
        }
    }

    #[test]
    fn plg_21_rejects_malformed() {
        assert!(matches!(parse("{"), Err(ProtocolError::Json(_))));
        assert!(parse("[]").is_err());
        assert!(parse(r#"{"id":1,"method":"x"}"#).is_err());
        assert!(parse(r#"{"jsonrpc":"1.0","id":1,"method":"x"}"#).is_err());
        assert!(parse(r#"{"jsonrpc":"2.0","id":1.5,"method":"x"}"#).is_err());
        assert!(parse(r#"{"jsonrpc":"2.0","id":null,"method":"x"}"#).is_err());
        assert!(parse(r#"{"jsonrpc":"2.0","id":1,"method":"x","params":3}"#).is_err());
        assert!(
            parse(r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{"code":1,"message":""}}"#)
                .is_err()
        );
        let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
        let m = format!(r#"{{"jsonrpc":"2.0","method":"x","params":{deep}}}"#);
        assert!(matches!(parse(&m), Err(ProtocolError::Limits(_))));
        let long = "x".repeat(100);
        let m = format!(r#"{{"jsonrpc":"2.0","method":"{long}"}}"#);
        assert!(matches!(parse(&m), Err(ProtocolError::Limits(_))));
    }

    #[test]
    fn topics() {
        use sd_model::{CueState, Event, RuntimeEvent, ids::CueId};
        let ev = Event::RuntimeChanged(RuntimeEvent::CueState {
            cue: CueId::from_raw("c1"),
            state: CueState::Finished,
        });
        let t = event_topics(&ev);
        let names: Vec<&str> = t.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec!["cue.state", "cue.finished", "runtime.cue_state"]
        );
        assert_eq!(t[1].1["cue_id"], "c1");
        assert!(topic_matches("cue.*", "cue.finished"));
        assert!(!topic_matches("cue.finished", "cue.started"));
        assert!(topic_needs_project_read("document.changed"));
        assert!(!topic_needs_project_read("cue.finished"));
    }
}

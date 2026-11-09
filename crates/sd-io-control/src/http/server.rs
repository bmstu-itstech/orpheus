//! axum router, middleware (auth, rate limit, CORS) and handlers.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use serde::Serialize;
use tokio::sync::{broadcast, watch};

use sd_core::EventReceiver;
use sd_core::telemetry::TelemetryHub;
use sd_model::entities::ControlSource;
use sd_model::{Command, CommandError, CommandPayload, CommandSource, ErrorCode, Event, TimeUs};

use super::state::StateProvider;
use super::{HttpConfig, HttpDeps, MAX_TELEMETRY_HZ};
use crate::mapping::SharedMappings;
use crate::ratelimit::TokenBucket;
use crate::sink::CommandSink;
use crate::surface::StatusCell;

const REMOTE_HTML: &str = include_str!("remote.html");
const MAX_TRACKED_CLIENTS: usize = 1024;
const MAX_WS_MESSAGE: usize = 16 * 1024;

pub(super) struct Inner {
    sink: Arc<dyn CommandSink>,
    state: Arc<dyn StateProvider>,
    mappings: Arc<SharedMappings>,
    telemetry: Option<Arc<TelemetryHub>>,
    token: Option<String>,
    status: Arc<StatusCell>,
    events: broadcast::Sender<Arc<str>>,
    shutdown: watch::Receiver<bool>,
    limiter: Mutex<HashMap<IpAddr, TokenBucket>>,
    rate: f64,
    burst: f64,
    max_ws: usize,
    telemetry_period: Duration,
}

#[derive(Clone)]
pub(super) struct AppState(Arc<Inner>);

impl AppState {
    pub(super) fn new(
        cfg: &HttpConfig,
        deps: &HttpDeps,
        status: Arc<StatusCell>,
        events: broadcast::Sender<Arc<str>>,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        let hz = if cfg.telemetry_hz.is_finite() && cfg.telemetry_hz > 0.0 {
            cfg.telemetry_hz.min(MAX_TELEMETRY_HZ)
        } else {
            MAX_TELEMETRY_HZ
        };
        Self(Arc::new(Inner {
            sink: Arc::clone(&deps.sink),
            state: Arc::clone(&deps.state),
            mappings: Arc::clone(&deps.mappings),
            telemetry: deps.telemetry.clone(),
            token: cfg.token.clone(),
            status,
            events,
            shutdown,
            limiter: Mutex::new(HashMap::new()),
            rate: cfg.requests_per_sec,
            burst: cfg.burst,
            max_ws: cfg.max_ws_clients,
            telemetry_period: Duration::from_secs_f64(1.0 / hz),
        }))
    }
}

pub(super) fn router(st: AppState, cfg: &HttpConfig) -> Router {
    let api = Router::new()
        .route("/state", get(get_state))
        .route("/cues", get(get_cues))
        .route("/commands", post(post_commands))
        .route("/transport/{action}", post(post_transport))
        .route("/trigger/{*path}", post(post_trigger))
        .route("/events", get(ws_events))
        .route_layer(from_fn_with_state(st.clone(), auth));
    let mut app = Router::new().nest("/api/v1", api);
    if cfg.serve_remote {
        app = app
            .route("/remote", get(remote_page))
            .route("/", get(|| async { Redirect::to("/remote") }));
    }
    let app = app
        .fallback(not_found)
        .layer(DefaultBodyLimit::max(cfg.max_body_bytes))
        .layer(from_fn_with_state(st.clone(), rate_limit))
        .with_state(st);
    if cfg.cors_origins.is_empty() {
        return app;
    }
    let origins: Vec<HeaderValue> = cfg
        .cors_origins
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();
    app.layer(
        tower_http::cors::CorsLayer::new()
            .allow_origin(tower_http::cors::AllowOrigin::list(origins))
            .allow_methods([Method::GET, Method::POST])
            .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
    )
}

// ───────────────────────────── errors ─────────────────────────────

fn status_for(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::InvalidArgument => StatusCode::BAD_REQUEST,
        ErrorCode::Conflict | ErrorCode::NothingToUndo | ErrorCode::NothingToRedo => {
            StatusCode::CONFLICT
        }
        ErrorCode::ForbiddenInShow | ErrorCode::ReadOnly | ErrorCode::PermissionDenied => {
            StatusCode::FORBIDDEN
        }
        ErrorCode::Locked => StatusCode::LOCKED,
        ErrorCode::Unsupported => StatusCode::NOT_IMPLEMENTED,
        ErrorCode::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn json_response<T: Serialize>(status: StatusCode, body: &T) -> Response {
    match serde_json::to_vec(body) {
        Ok(v) => (status, [(header::CONTENT_TYPE, "application/json")], v).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

fn error_response(status: StatusCode, e: &CommandError) -> Response {
    json_response(status, e)
}

fn command_error(e: &CommandError) -> Response {
    error_response(status_for(e.code), e)
}

fn unauthorized() -> Response {
    let mut r = error_response(
        StatusCode::UNAUTHORIZED,
        &CommandError::new(
            ErrorCode::PermissionDenied,
            "missing or invalid token",
            "Send `Authorization: Bearer <token>` (WebSocket: `?access_token=<token>`).",
        ),
    );
    r.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    r
}

async fn not_found() -> Response {
    error_response(
        StatusCode::NOT_FOUND,
        &CommandError::not_found("endpoint", "?"),
    )
}

// ───────────────────────────── middleware ─────────────────────────────

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn query_param<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    query?.split('&').find_map(|kv| {
        kv.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
}

/// CTL-32: Bearer token (WebSocket upgrade may pass `?access_token=` because browsers cannot
/// set headers on WebSocket requests).
async fn auth(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let Some(token) = st.0.token.as_deref() else {
        return next.run(req).await;
    };
    let header_tok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    let query_tok = if req.uri().path().ends_with("/events") {
        query_param(req.uri().query(), "access_token")
    } else {
        None
    };
    match header_tok.or(query_tok) {
        Some(t) if ct_eq(t.as_bytes(), token.as_bytes()) => next.run(req).await,
        _ => {
            st.0.status.inc_errors();
            unauthorized()
        }
    }
}

async fn rate_limit(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    if let Some(ip) = ip {
        let allowed = {
            let mut map = st.0.limiter.lock().unwrap_or_else(|e| e.into_inner());
            if map.len() >= MAX_TRACKED_CLIENTS && !map.contains_key(&ip) {
                map.clear();
            }
            map.entry(ip)
                .or_insert_with(|| TokenBucket::new(st.0.rate, st.0.burst))
                .try_take()
        };
        if !allowed {
            st.0.status.inc_errors();
            return error_response(
                StatusCode::TOO_MANY_REQUESTS,
                &CommandError::new(
                    ErrorCode::Unavailable,
                    "too many requests",
                    "Slow down and retry.",
                ),
            );
        }
    }
    next.run(req).await
}

// ───────────────────────────── handlers ─────────────────────────────

async fn get_state(State(st): State<AppState>) -> Response {
    json_response(StatusCode::OK, &st.0.state.state())
}

async fn get_cues(State(st): State<AppState>) -> Response {
    json_response(StatusCode::OK, &st.0.state.cues())
}

async fn remote_page() -> Html<&'static str> {
    Html(REMOTE_HTML)
}

#[derive(Serialize)]
struct EventsBody {
    events: Vec<Event>,
}

/// Submits on the blocking pool (the sink may wait for the core) and maps the answer.
async fn submit(st: &AppState, cmd: Command) -> Response {
    let sink = Arc::clone(&st.0.sink);
    let kind = cmd.payload.kind();
    match tokio::task::spawn_blocking(move || sink.submit(cmd)).await {
        Ok(Ok(events)) => {
            st.0.status.inc_received();
            json_response(StatusCode::OK, &EventsBody { events })
        }
        Ok(Err(e)) => {
            st.0.status.error(format!("{kind}: {}", e.message));
            command_error(&e)
        }
        Err(_) => command_error(&CommandError::new(
            ErrorCode::Internal,
            "command task failed",
            "",
        )),
    }
}

fn bad_request(msg: impl Into<String>) -> Response {
    command_error(&CommandError::invalid(msg))
}

/// Body = `CommandPayload` (`{"kind": …}`) or a full `Command` (`{"payload": {…}}`). The
/// source is always forced to `http`: clients cannot impersonate the UI or the core.
pub(super) fn parse_command_body(body: &[u8]) -> Result<Command, String> {
    let v: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("invalid JSON: {e}"))?;
    let mut cmd = if v.get("payload").is_some() {
        serde_json::from_value::<Command>(v).map_err(|e| format!("invalid command: {e}"))?
    } else {
        Command::new(
            CommandSource::Http,
            serde_json::from_value(v).map_err(|e| format!("invalid command: {e}"))?,
        )
    };
    cmd.source = CommandSource::Http;
    cmd.ts = TimeUs::ZERO;
    Ok(cmd)
}

async fn post_commands(State(st): State<AppState>, body: Bytes) -> Response {
    match parse_command_body(&body) {
        Ok(cmd) => submit(&st, cmd).await,
        Err(m) => {
            st.0.status.error(m.clone());
            bad_request(m)
        }
    }
}

/// Transport shortcut → payload. `body` may be empty.
pub(super) fn transport_payload(action: &str, body: &[u8]) -> Result<CommandPayload, String> {
    let v: serde_json::Value = if body.iter().all(u8::is_ascii_whitespace) {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(body).map_err(|e| format!("invalid JSON: {e}"))?
    };
    Ok(match action {
        "go" => CommandPayload::Go,
        "pause" => CommandPayload::PauseAll,
        "resume" => CommandPayload::ResumeAll,
        "next" => CommandPayload::StandbyNext,
        "prev" => CommandPayload::StandbyPrev,
        "panic" => CommandPayload::Panic {
            hard: v.get("hard").and_then(|h| h.as_bool()).unwrap_or(false),
        },
        "stop" => {
            let fade_us = match v.get("fade_s") {
                None | Some(serde_json::Value::Null) => None,
                Some(f) => {
                    let s = f
                        .as_f64()
                        .filter(|s| s.is_finite() && (0.0..=3600.0).contains(s));
                    Some(TimeUs(
                        (s.ok_or("fade_s must be 0..=3600 seconds")? * 1e6).round() as i64,
                    ))
                }
            };
            CommandPayload::StopAll { fade_us }
        }
        other => return Err(format!("unknown transport action `{other}`")),
    })
}

async fn post_transport(
    State(st): State<AppState>,
    Path(action): Path<String>,
    body: Bytes,
) -> Response {
    match transport_payload(&action, &body) {
        Ok(p) => submit(&st, Command::new(CommandSource::Http, p)).await,
        Err(m) if m.starts_with("unknown transport") => error_response(
            StatusCode::NOT_FOUND,
            &CommandError::not_found("transport action", &action),
        ),
        Err(m) => bad_request(m),
    }
}

async fn post_trigger(State(st): State<AppState>, Path(path): Path<String>) -> Response {
    if path.len() > 512 {
        return bad_request("path too long");
    }
    let src = ControlSource::Http {
        path: format!("/{path}"),
    };
    match st.0.mappings.resolve(&src) {
        Some(p) => submit(&st, Command::new(CommandSource::Http, p)).await,
        None => error_response(
            StatusCode::NOT_FOUND,
            &CommandError::not_found("http trigger", &format!("/{path}")),
        ),
    }
}

// ───────────────────────────── WebSocket ─────────────────────────────

async fn ws_events(State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    if st.0.status.clients() >= st.0.max_ws {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            &CommandError::unavailable("too many WebSocket clients"),
        );
    }
    ws.max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE)
        .on_upgrade(move |s| ws_session(s, st))
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WsOut<'a> {
    Hello {
        state: Box<super::StateSummary>,
    },
    Telemetry {
        values: &'a serde_json::Value,
        meters: &'a serde_json::Value,
    },
    Lagged {
        skipped: u64,
    },
}

fn telemetry_json(hub: &TelemetryHub) -> Option<String> {
    let values = serde_json::to_value(hub.snapshot_values()).ok()?;
    let meters = serde_json::to_value(hub.snapshot_meters()).ok()?;
    serde_json::to_string(&WsOut::Telemetry {
        values: &values,
        meters: &meters,
    })
    .ok()
}

async fn ws_session(mut socket: WebSocket, st: AppState) {
    let inner = &st.0;
    inner.status.add_client();
    let mut events = inner.events.subscribe();
    let mut shutdown = inner.shutdown.clone();
    let mut tick = tokio::time::interval(inner.telemetry_period);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let (mut want_events, mut want_telemetry) = (true, true);
    let mut last_tel: Option<String> = None;

    if let Ok(hello) = serde_json::to_string(&WsOut::Hello {
        state: Box::new(inner.state.state()),
    }) && socket.send(Message::text(hello)).await.is_err()
    {
        inner.status.remove_client();
        return;
    }
    loop {
        tokio::select! {
            r = events.recv() => match r {
                Ok(json) => {
                    if want_events && socket.send(Message::text(json.as_ref())).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    let msg = serde_json::to_string(&WsOut::Lagged { skipped: n }).unwrap_or_default();
                    if socket.send(Message::text(msg)).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = tick.tick(), if want_telemetry && inner.telemetry.is_some() => {
                // Throttled (≤ 15 Hz) and only when something changed (CTL-31).
                if let Some(t) = inner.telemetry.as_deref().and_then(telemetry_json)
                    && last_tel.as_deref() != Some(t.as_str())
                {
                    if socket.send(Message::text(t.as_str())).await.is_err() {
                        break;
                    }
                    last_tel = Some(t);
                }
            },
            m = socket.recv() => match m {
                Some(Ok(Message::Text(t))) => {
                    // `{"subscribe": ["events", "telemetry"]}`
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(t.as_str())
                        && let Some(list) = v.get("subscribe").and_then(|s| s.as_array())
                    {
                        let has = |n: &str| list.iter().any(|x| x.as_str() == Some(n));
                        want_events = has("events");
                        want_telemetry = has("telemetry");
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {}
            },
            _ = shutdown.changed() => break,
        }
    }
    inner.status.remove_client();
}

/// Blocking bridge thread: core events → `state.observe` + JSON broadcast to WS sessions.
pub(super) fn bridge(
    rx: EventReceiver,
    stop: Arc<AtomicBool>,
    state: Arc<dyn StateProvider>,
    tx: broadcast::Sender<Arc<str>>,
) {
    #[derive(Serialize)]
    struct Envelope<'a> {
        #[serde(rename = "type")]
        ty: &'static str,
        data: &'a Event,
    }
    while !stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => {
                state.observe(&ev);
                if tx.receiver_count() > 0
                    && let Ok(json) = serde_json::to_string(&Envelope {
                        ty: "event",
                        data: &ev,
                    })
                {
                    let _ = tx.send(Arc::from(json));
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_body_forms_and_forced_source() {
        let c = parse_command_body(br#"{"kind":"transport.go"}"#).unwrap();
        assert_eq!(c.payload, CommandPayload::Go);
        assert_eq!(c.source, CommandSource::Http);
        let c = parse_command_body(
            br#"{"source":"internal","payload":{"kind":"transport.panic","hard":true}}"#,
        )
        .unwrap();
        assert_eq!(c.payload, CommandPayload::Panic { hard: true });
        assert_eq!(
            c.source,
            CommandSource::Http,
            "clients cannot impersonate other sources"
        );
        assert!(parse_command_body(b"{").is_err());
        assert!(parse_command_body(br#"{"kind":"no.such"}"#).is_err());
    }

    #[test]
    fn transport_shortcuts() {
        assert_eq!(transport_payload("go", b""), Ok(CommandPayload::Go));
        assert_eq!(
            transport_payload("panic", br#"{"hard":true}"#),
            Ok(CommandPayload::Panic { hard: true })
        );
        assert_eq!(
            transport_payload("panic", b" "),
            Ok(CommandPayload::Panic { hard: false })
        );
        assert_eq!(
            transport_payload("stop", br#"{"fade_s":2}"#),
            Ok(CommandPayload::StopAll {
                fade_us: Some(TimeUs::from_secs(2))
            })
        );
        assert!(transport_payload("stop", br#"{"fade_s":-1}"#).is_err());
        assert!(transport_payload("explode", b"").is_err());
        assert_eq!(
            transport_payload("next", b""),
            Ok(CommandPayload::StandbyNext)
        );
    }

    #[test]
    fn error_status_mapping() {
        assert_eq!(
            status_for(ErrorCode::ForbiddenInShow),
            StatusCode::FORBIDDEN
        );
        assert_eq!(status_for(ErrorCode::NotFound), StatusCode::NOT_FOUND);
        assert_eq!(
            status_for(ErrorCode::Unavailable),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn helpers() {
        assert!(ct_eq(b"abc", b"abc"));
        assert!(!ct_eq(b"abc", b"abd"));
        assert!(!ct_eq(b"abc", b"ab"));
        assert_eq!(
            query_param(Some("a=1&access_token=xyz"), "access_token"),
            Some("xyz")
        );
        assert_eq!(query_param(Some("a=1"), "access_token"), None);
    }
}

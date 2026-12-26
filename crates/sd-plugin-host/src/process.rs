//! Process plugins: an external executable speaking JSON-RPC 2.0 over stdio with
//! `Content-Length` framing (Appendix B.2), watched by a supervisor (PLG-11, §8.7):
//!
//! * `initialize` handshake with the effective capabilities and settings;
//! * heartbeat: `$/ping` every `heartbeat_interval`; no answer within `heartbeat_timeout`
//!   ⇒ the process hangs ⇒ kill;
//! * crash / hang / protocol abuse ⇒ contributions removed, running cues failed, restart with
//!   exponential backoff; after `max_restarts` restarts ⇒ `Failed` + alert. The show continues.
//! * every incoming message is size-limited, schema-checked and rate-limited (PLG-21).
//!
//! Threads per running process: supervisor (this module's `run`), stdin writer, stdout
//! reader, stderr reader. None of them is the core or a real-time thread.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use sd_plugin_api::framing::{FrameError, FrameReader, write_frame};
use sd_plugin_api::manifest::CommandLine;
use sd_plugin_api::rpc::{
    self, CueControlParams, CueFailedParams, CueFinishedParams, CueProgressParams, CueRunState,
    CueStartResult, InitializeParams, InitializeResult, LogParams, Message, MessageLimits,
    QueryParams, RegisterParams, RequestId, Response, RpcError, SettingsChangedParams,
    SettingsGetParams, SettingsSetParams, SubscribeParams, TimerParams, TriggerDisarmParams,
    UiUpdateParams, codes, methods, parse_params,
};
use sd_plugin_api::{API_VERSION, Capability};
use serde_json::{Value, json};

use crate::context::PluginContext;
use crate::instance::HostMsg;
use crate::state::PluginState;

/// Maximum pending `timer` requests per process plugin.
const MAX_PENDING_TIMERS: usize = 256;
/// Maximum stderr line kept.
const MAX_STDERR_LINE: u64 = 4096;

enum Internal {
    Response(Response),
    Protocol(String),
    Closed(String),
}

enum Pending {
    Initialize,
    Ping,
    CueStart(String),
    CueArm(String),
    Shutdown,
    Other(&'static str),
}

enum Outcome {
    /// Host asked to stop.
    Shutdown,
    /// Crash / hang / protocol abuse: restart with backoff.
    Crashed { reason: String, uptime: Duration },
    /// Not worth retrying (executable missing, …).
    Fatal(String),
}

/// Supervisor thread body.
pub(crate) fn run(ctx: Arc<PluginContext>, cmdline: CommandLine, rx: Receiver<HostMsg>) {
    let cfg = ctx.shared.config.supervisor.clone();
    let mut attempts: u32 = 0;
    loop {
        ctx.set_state(PluginState::Loading);
        match run_once(&ctx, &cmdline, &rx) {
            Outcome::Shutdown => {
                ctx.teardown(&format!("plugin `{}` was unloaded", ctx.id));
                return;
            }
            Outcome::Fatal(reason) => {
                ctx.fail(&reason);
                return;
            }
            Outcome::Crashed { reason, uptime } => {
                ctx.teardown(&format!("plugin `{}` crashed: {reason}", ctx.id));
                ctx.set_state(PluginState::Loading);
                if uptime >= cfg.stable_after {
                    attempts = 0;
                }
                attempts += 1;
                if attempts > cfg.max_restarts {
                    ctx.fail(&format!(
                        "{reason}; gave up after {} restarts",
                        cfg.max_restarts
                    ));
                    return;
                }
                let delay = cfg
                    .backoff_base
                    .saturating_mul(1u32 << (attempts - 1).min(16));
                ctx.log(
                    rpc::LogLevel::Warn,
                    format!(
                        "{reason}; restarting in {} ms (attempt {attempts}/{})",
                        delay.as_millis(),
                        cfg.max_restarts
                    ),
                );
                ctx.alert(
                    sd_model::AlertLevel::Warning,
                    "plugin.restarting",
                    format!(
                        "Plugin «{}» stopped unexpectedly ({reason}); restarting ({attempts}/{}).",
                        ctx.manifest.plugin.name, cfg.max_restarts
                    ),
                    "The show continues. If this repeats, disable the plugin and check its log.",
                );
                if wait_backoff(&ctx, &rx, delay) {
                    ctx.teardown(&format!("plugin `{}` was unloaded", ctx.id));
                    return;
                }
            }
        }
    }
}

/// Sleeps for the backoff while answering host messages. `true` = shutdown requested.
fn wait_backoff(ctx: &PluginContext, rx: &Receiver<HostMsg>, delay: Duration) -> bool {
    let until = Instant::now() + delay;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        match rx.recv_timeout(left) {
            Ok(HostMsg::Shutdown) => return true,
            Ok(HostMsg::CueStart(p)) => {
                ctx.cue_failed(&p.cue_id, "plugin is restarting");
            }
            Ok(_) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => return false,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return true,
        }
    }
}

struct Conn {
    child: Child,
    out_tx: Sender<Vec<u8>>,
    _close_tx: Sender<()>,
    internal_rx: Receiver<Internal>,
    pending: HashMap<i64, Pending>,
    next_id: i64,
    started: Instant,
}

impl Conn {
    fn request(&mut self, method: &str, params: Value, kind: Pending) -> i64 {
        self.next_id += 1;
        let id = self.next_id;
        if self.pending.len() > 4096 {
            self.pending.retain(|_, p| !matches!(p, Pending::Other(_)));
        }
        self.pending.insert(id, kind);
        let _ = self
            .out_tx
            .send(Message::request(RequestId::Num(id), method, params).to_bytes());
        id
    }

    fn notify(&self, method: &str, params: Value) {
        let _ = self
            .out_tx
            .send(Message::notification(method, params).to_bytes());
    }

    fn kill(&mut self) -> String {
        let _ = self.child.kill();
        match self.child.wait() {
            Ok(s) => s.to_string(),
            Err(e) => e.to_string(),
        }
    }

    fn exited(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(s)) => Some(s.to_string()),
            _ => None,
        }
    }
}

fn resolve_program(
    ctx: &PluginContext,
    cmdline: &CommandLine,
) -> Result<(PathBuf, Vec<String>), String> {
    let (prog, args) = cmdline
        .split()
        .ok_or_else(|| "empty entry command".to_owned())?;
    let is_path =
        matches!(cmdline, CommandLine::Path(_)) || prog.contains('/') || prog.contains('\\');
    let program = if is_path {
        let p = ctx.root.join(prog);
        if !p.is_file() {
            return Err(format!(
                "executable `{prog}` not found in the plugin folder"
            ));
        }
        p
    } else {
        PathBuf::from(prog)
    };
    Ok((program, args.to_vec()))
}

fn spawn(ctx: &Arc<PluginContext>, cmdline: &CommandLine) -> Result<Conn, Outcome> {
    let (program, args) = resolve_program(ctx, cmdline).map_err(Outcome::Fatal)?;
    let mut child = Command::new(&program)
        .args(&args)
        .current_dir(&ctx.root)
        .env("ORPHEUS_PLUGIN_ID", &ctx.id)
        .env("ORPHEUS_API_VERSION", API_VERSION)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Outcome::Fatal(format!("cannot start `{}`: {e}", program.display()))
            } else {
                Outcome::Crashed {
                    reason: format!("cannot start `{}`: {e}", program.display()),
                    uptime: Duration::ZERO,
                }
            }
        })?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Outcome::Crashed {
            reason: "stdio pipes unavailable".into(),
            uptime: Duration::ZERO,
        });
    };

    let (out_tx, out_rx) = unbounded::<Vec<u8>>();
    let (close_tx, close_rx) = bounded::<()>(0);
    let (internal_tx, internal_rx) = unbounded::<Internal>();
    let name = |s: &str| format!("plugin-{}-{s}", ctx.id);

    let spawned = std::thread::Builder::new()
        .name(name("stdin"))
        .spawn(move || {
            loop {
                select! {
                    recv(out_rx) -> m => match m {
                        Ok(body) => if write_frame(&mut stdin, &body).is_err() { break },
                        Err(_) => break,
                    },
                    recv(close_rx) -> _ => break,
                }
            }
        })
        .and_then(|_| {
            let c = Arc::clone(ctx);
            let tx = out_tx.clone();
            std::thread::Builder::new()
                .name(name("stdout"))
                .spawn(move || read_loop(c, stdout, tx, internal_tx))
        })
        .and_then(|_| {
            let c = Arc::clone(ctx);
            std::thread::Builder::new()
                .name(name("stderr"))
                .spawn(move || stderr_loop(c, stderr))
        });
    if let Err(e) = spawned {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Outcome::Crashed {
            reason: format!("cannot start I/O threads: {e}"),
            uptime: Duration::ZERO,
        });
    }
    Ok(Conn {
        child,
        out_tx,
        _close_tx: close_tx,
        internal_rx,
        pending: HashMap::new(),
        next_id: 0,
        started: Instant::now(),
    })
}

fn run_once(ctx: &Arc<PluginContext>, cmdline: &CommandLine, rx: &Receiver<HostMsg>) -> Outcome {
    let cfg = ctx.shared.config.supervisor.clone();
    let mut conn = match spawn(ctx, cmdline) {
        Ok(c) => c,
        Err(o) => return o,
    };
    let crashed = |conn: &Conn, reason: String| Outcome::Crashed {
        reason,
        uptime: conn.started.elapsed(),
    };

    // ── handshake ──
    let init = InitializeParams {
        host_version: ctx.shared.config.host_version.clone(),
        api_version: API_VERSION.to_owned(),
        granted: ctx.caps.names(),
        settings: ctx.settings_get(None),
        plugin_id: Some(ctx.id.clone()),
        data_dir: None,
    };
    let init_id = conn.request(
        methods::INITIALIZE,
        serde_json::to_value(&init).unwrap_or(Value::Null),
        Pending::Initialize,
    );
    let deadline = Instant::now() + cfg.init_timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let st = conn.kill();
            return crashed(
                &conn,
                format!(
                    "no answer to initialize within {:?} ({st})",
                    cfg.init_timeout
                ),
            );
        }
        let tick = left.min(Duration::from_millis(100));
        select! {
            recv(conn.internal_rx) -> m => match m {
                Ok(Internal::Response(r)) if r.id == Some(RequestId::Num(init_id)) => {
                    conn.pending.remove(&init_id);
                    match r.result {
                        Ok(v) => match serde_json::from_value::<InitializeResult>(v) {
                            Ok(res) => {
                                if let Err(e) = ctx.register_manifest_ids(&res.registered) {
                                    ctx.log(rpc::LogLevel::Warn, format!("initialize: {}", e.message));
                                }
                                ctx.log(rpc::LogLevel::Info, format!("initialized (plugin version {})", res.plugin_version));
                                break;
                            }
                            Err(e) => {
                                conn.kill();
                                return crashed(&conn, format!("invalid initialize result: {e}"));
                            }
                        },
                        Err(e) => {
                            conn.kill();
                            return crashed(&conn, format!("initialize failed: {}", e.message));
                        }
                    }
                }
                Ok(Internal::Response(_)) => {}
                Ok(Internal::Protocol(_)) => {}
                Ok(Internal::Closed(why)) => {
                    let st = conn.kill();
                    return crashed(&conn, format!("exited during initialize ({st}); {why}"));
                }
                Err(_) => {
                    let st = conn.kill();
                    return crashed(&conn, format!("exited during initialize ({st})"));
                }
            },
            recv(rx) -> m => match m {
                Ok(HostMsg::Shutdown) | Err(_) => {
                    conn.kill();
                    return Outcome::Shutdown;
                }
                Ok(HostMsg::CueStart(p)) => {
                    ctx.cue_failed(&p.cue_id, "plugin is starting");
                }
                Ok(_) => {}
            },
            default(tick) => {}
        }
    }
    ctx.set_state(PluginState::Active);

    // ── main loop ──
    let tick =
        (cfg.heartbeat_interval / 4).clamp(Duration::from_millis(5), Duration::from_millis(200));
    let mut ping: Option<(i64, Instant)> = None;
    let mut last_ping = Instant::now();
    let mut protocol_errors = 0u32;
    loop {
        select! {
            recv(conn.internal_rx) -> m => match m {
                Ok(Internal::Response(r)) => handle_response(ctx, &mut conn, &mut ping, r),
                Ok(Internal::Protocol(e)) => {
                    protocol_errors += 1;
                    if protocol_errors > cfg.max_protocol_errors {
                        conn.kill();
                        return crashed(&conn, format!("too many protocol errors (last: {e})"));
                    }
                }
                Ok(Internal::Closed(why)) => {
                    let st = conn.kill();
                    return crashed(&conn, format!("process exited ({st}); {why}"));
                }
                Err(_) => {
                    let st = conn.kill();
                    return crashed(&conn, format!("process exited ({st})"));
                }
            },
            recv(rx) -> m => match m {
                Ok(HostMsg::Shutdown) | Err(_) => {
                    graceful_shutdown(&mut conn, cfg.shutdown_timeout);
                    return Outcome::Shutdown;
                }
                Ok(msg) => send_host_msg(ctx, &mut conn, msg),
            },
            default(tick) => {}
        }
        if let Some((_, sent)) = ping {
            if sent.elapsed() > cfg.heartbeat_timeout {
                conn.kill();
                return crashed(
                    &conn,
                    format!(
                        "did not answer the heartbeat within {} ms (hang)",
                        cfg.heartbeat_timeout.as_millis()
                    ),
                );
            }
        } else if last_ping.elapsed() >= cfg.heartbeat_interval {
            let id = conn.request(methods::PING, json!({}), Pending::Ping);
            ping = Some((id, Instant::now()));
            last_ping = Instant::now();
        }
        if let Some(st) = conn.exited() {
            return crashed(&conn, format!("process exited ({st})"));
        }
    }
}

fn graceful_shutdown(conn: &mut Conn, timeout: Duration) {
    let id = conn.request(methods::SHUTDOWN, Value::Null, Pending::Shutdown);
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match conn.internal_rx.recv_timeout(left) {
            Ok(Internal::Response(r)) if r.id == Some(RequestId::Num(id)) => {
                // Give the process a moment to exit on its own.
                let until = Instant::now() + Duration::from_millis(200).min(left);
                while Instant::now() < until {
                    if conn.exited().is_some() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                break;
            }
            Ok(Internal::Closed(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    conn.kill();
}

fn handle_response(
    ctx: &PluginContext,
    conn: &mut Conn,
    ping: &mut Option<(i64, Instant)>,
    r: Response,
) {
    let Some(RequestId::Num(id)) = r.id else {
        ctx.log(
            rpc::LogLevel::Debug,
            "response without a known id ignored".into(),
        );
        return;
    };
    match conn.pending.remove(&id) {
        Some(Pending::Ping) => {
            if ping.is_some_and(|(p, _)| p == id) {
                *ping = None;
            }
        }
        Some(Pending::CueStart(cue)) => match r.result {
            Ok(v) => match serde_json::from_value::<CueStartResult>(v) {
                Ok(res) => match res.state {
                    CueRunState::Running => ctx.cue_running(&cue),
                    CueRunState::Finished => {
                        ctx.cue_finished(&cue);
                    }
                    CueRunState::Failed => {
                        ctx.cue_failed(
                            &cue,
                            res.reason.as_deref().unwrap_or("plugin reported failure"),
                        );
                    }
                },
                Err(e) => {
                    ctx.cue_failed(&cue, &format!("invalid cue.start result: {e}"));
                }
            },
            Err(e) => {
                ctx.cue_failed(&cue, &e.message);
            }
        },
        Some(Pending::CueArm(cue)) => {
            if let Err(e) = r.result {
                ctx.log(
                    rpc::LogLevel::Warn,
                    format!("cue.arm {cue} failed: {}", e.message),
                );
            }
        }
        Some(Pending::Other(m)) => {
            if let Err(e) = r.result {
                ctx.log(rpc::LogLevel::Debug, format!("{m} failed: {}", e.message));
            }
        }
        Some(Pending::Initialize | Pending::Shutdown) => {}
        None => ctx.log(rpc::LogLevel::Debug, format!("unexpected response id {id}")),
    }
}

fn send_host_msg(ctx: &PluginContext, conn: &mut Conn, msg: HostMsg) {
    match msg {
        HostMsg::CueStart(p) => {
            if !ctx.is_running(&p.cue_id) {
                return; // stopped before it was sent
            }
            let cue = p.cue_id.clone();
            conn.request(methods::CUE_START, v(&p), Pending::CueStart(cue));
        }
        HostMsg::CueArm(p) => {
            let cue = p.cue_id.clone();
            conn.request(methods::CUE_ARM, v(&p), Pending::CueArm(cue));
        }
        HostMsg::CueStop { cue_id, .. } => {
            ctx.forget_cue(&cue_id);
            conn.request(
                methods::CUE_STOP,
                v(&CueControlParams { cue_id }),
                Pending::Other(methods::CUE_STOP),
            );
        }
        HostMsg::CuePause { cue_id, .. } => {
            conn.request(
                methods::CUE_PAUSE,
                v(&CueControlParams { cue_id }),
                Pending::Other(methods::CUE_PAUSE),
            );
        }
        HostMsg::CueResume { cue_id, .. } => {
            conn.request(
                methods::CUE_RESUME,
                v(&CueControlParams { cue_id }),
                Pending::Other(methods::CUE_RESUME),
            );
        }
        HostMsg::TriggerArm(p) => {
            conn.request(
                methods::TRIGGER_ARM,
                v(&p),
                Pending::Other(methods::TRIGGER_ARM),
            );
        }
        HostMsg::TriggerDisarm(trigger_id) => {
            conn.request(
                methods::TRIGGER_DISARM,
                v(&TriggerDisarmParams { trigger_id }),
                Pending::Other(methods::TRIGGER_DISARM),
            );
        }
        HostMsg::Event(e) => conn.notify(methods::EVENT, v(&e)),
        HostMsg::UiEvent(u) => conn.notify(methods::UI_EVENT, v(&u)),
        HostMsg::SettingsChanged(s) => {
            ctx.replace_settings(s.clone());
            conn.notify(
                methods::SETTINGS_CHANGED,
                v(&SettingsChangedParams { settings: s }),
            );
        }
        HostMsg::Shutdown | HostMsg::TrackAnalysis(..) => {}
    }
}

fn v<T: serde::Serialize>(x: &T) -> Value {
    serde_json::to_value(x).unwrap_or(Value::Null)
}

fn read_loop(
    ctx: Arc<PluginContext>,
    stdout: ChildStdout,
    out_tx: Sender<Vec<u8>>,
    internal: Sender<Internal>,
) {
    let max = ctx.shared.config.supervisor.max_frame;
    let mut fr = FrameReader::with_limit(BufReader::new(stdout), max);
    let limits = MessageLimits::default();
    let timers_pending = Arc::new(AtomicUsize::new(0));
    loop {
        match fr.read_frame() {
            Ok(body) => {
                let allowed = ctx.allow_message();
                match Message::from_slice(&body, &limits) {
                    Ok(Message::Response(r)) => {
                        let _ = internal.send(Internal::Response(r));
                    }
                    Ok(Message::Request(req)) => {
                        let result = if allowed {
                            handle_call(&ctx, &req.method, &req.params, &out_tx, &timers_pending)
                        } else {
                            Err(RpcError::new(codes::RATE_LIMITED, "too many messages"))
                        };
                        let _ = out_tx.send(
                            Message::Response(Response {
                                id: Some(req.id),
                                result,
                            })
                            .to_bytes(),
                        );
                    }
                    Ok(Message::Notification(n)) => {
                        if allowed {
                            if let Err(e) =
                                handle_call(&ctx, &n.method, &n.params, &out_tx, &timers_pending)
                            {
                                ctx.log(
                                    rpc::LogLevel::Debug,
                                    format!("{} rejected: {}", n.method, e.message),
                                );
                            }
                        }
                    }
                    Err(e) => {
                        ctx.log(
                            rpc::LogLevel::Warn,
                            format!("invalid message from plugin: {e}"),
                        );
                        let _ = out_tx.send(
                            Message::err(None, RpcError::new(e.code(), e.to_string())).to_bytes(),
                        );
                        let _ = internal.send(Internal::Protocol(e.to_string()));
                    }
                }
            }
            Err(e) if e.is_recoverable() => {
                ctx.log(rpc::LogLevel::Warn, format!("framing error: {e}"));
                let _ = internal.send(Internal::Protocol(e.to_string()));
            }
            Err(FrameError::Eof) => {
                let _ = internal.send(Internal::Closed("stdout closed".into()));
                return;
            }
            Err(e) => {
                ctx.log(rpc::LogLevel::Error, format!("{e}"));
                let _ = internal.send(Internal::Closed(e.to_string()));
                return;
            }
        }
    }
}

fn stderr_loop(ctx: Arc<PluginContext>, stderr: ChildStderr) {
    let mut r = BufReader::new(stderr);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut r).take(MAX_STDERR_LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                if ctx.allow_message() {
                    let text = String::from_utf8_lossy(&line);
                    ctx.log(rpc::LogLevel::Info, format!("stderr: {}", text.trim_end()));
                }
            }
        }
    }
}

/// Plugin → host call dispatcher (requests and notifications).
fn handle_call(
    ctx: &Arc<PluginContext>,
    method: &str,
    params: &Value,
    out_tx: &Sender<Vec<u8>>,
    timers_pending: &Arc<AtomicUsize>,
) -> Result<Value, RpcError> {
    match method {
        methods::REGISTER => {
            let p: RegisterParams = parse_params(params)?;
            let ids = ctx.register(&p)?;
            Ok(json!({ "registered": ids }))
        }
        methods::COMMAND_SEND => ctx.command(params.clone()),
        methods::QUERY => {
            let q: QueryParams = parse_params(params)?;
            ctx.query(&q)
        }
        methods::SUBSCRIBE => {
            let s: SubscribeParams = parse_params(params)?;
            Ok(json!({ "topics": ctx.subscribe(&s.topics)? }))
        }
        methods::LOG => {
            let l: LogParams = parse_params(params)?;
            ctx.log(l.level, l.message);
            Ok(json!({}))
        }
        methods::SETTINGS_GET => {
            let g: SettingsGetParams = parse_params(params)?;
            Ok(ctx.settings_get(g.key.as_deref()))
        }
        methods::SETTINGS_SET => {
            let s: SettingsSetParams = parse_params(params)?;
            ctx.settings_set(s.key.as_deref(), s.value)?;
            Ok(json!({}))
        }
        methods::TIMER => {
            if !ctx.caps.allows(Capability::Timer) {
                return Err(RpcError::permission_denied(Capability::Timer.as_str()));
            }
            let t: TimerParams = parse_params(params)?;
            if t.token.is_empty() || t.token.len() > 128 {
                return Err(RpcError::invalid_params("bad timer token"));
            }
            if timers_pending.load(Ordering::Relaxed) >= MAX_PENDING_TIMERS {
                return Err(RpcError::new(
                    codes::RATE_LIMITED,
                    "too many pending timers",
                ));
            }
            timers_pending.fetch_add(1, Ordering::Relaxed);
            let tx = out_tx.clone();
            let pending = Arc::clone(timers_pending);
            let token = t.token;
            ctx.shared.timers.after(
                Duration::from_millis(t.after_ms.min(24 * 3600 * 1000)),
                move || {
                    pending.fetch_sub(1, Ordering::Relaxed);
                    let _ = tx.send(
                        Message::notification(methods::TIMER_FIRED, json!({ "token": token }))
                            .to_bytes(),
                    );
                },
            );
            Ok(json!({}))
        }
        methods::UI_UPDATE => {
            let u: UiUpdateParams = parse_params(params)?;
            ctx.ui_update(u)?;
            Ok(json!({}))
        }
        methods::CUE_FINISHED => {
            let p: CueFinishedParams = parse_params(params)?;
            ctx.cue_finished(&p.cue_id);
            Ok(json!({}))
        }
        methods::CUE_FAILED => {
            let p: CueFailedParams = parse_params(params)?;
            ctx.cue_failed(&p.cue_id, &p.reason);
            Ok(json!({}))
        }
        methods::CUE_PROGRESS => {
            let p: CueProgressParams = parse_params(params)?;
            ctx.cue_progress(&p.cue_id, p.progress, p.message);
            Ok(json!({}))
        }
        other => Err(RpcError::method_not_found(other)),
    }
}

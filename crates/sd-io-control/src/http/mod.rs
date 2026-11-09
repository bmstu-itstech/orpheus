//! HTTP / WebSocket API and the web remote (CTL-30..33).
//!
//! Runs an `axum` server on its **own thread with its own single-threaded tokio runtime**; the
//! rest of Orpheus stays synchronous. Off by default, `127.0.0.1` by default (CTL-03); a Bearer
//! token is mandatory for any non-loopback bind (CTL-32).
//!
//! | Method | Path | |
//! |---|---|---|
//! | GET | `/api/v1/state` | [`StateSummary`] |
//! | GET | `/api/v1/cues` | `[CueSummary]` of the active Cue List |
//! | POST | `/api/v1/commands` | body = `CommandPayload` JSON or a full `Command`; → `{"events":[…]}` or `CommandError` |
//! | POST | `/api/v1/transport/{go,pause,resume,stop,panic,next,prev}` | optional body `{"fade_s":2}` (stop) / `{"hard":true}` (panic) |
//! | POST | `/api/v1/trigger/{*path}` | fires the mapping with source `{"kind":"http","path":"/<path>"}` |
//! | GET (WS) | `/api/v1/events` | event + telemetry stream (≤ 15 Hz) |
//! | GET | `/remote` | embedded web remote (CTL-33) |

mod server;
pub mod state;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use sd_core::EventBus;
use sd_core::telemetry::TelemetryHub;

pub use state::{
    CueSummary, DocPageInfo, DocState, NamedRef, RuntimeTracker, StateProvider, StateSummary,
};

use crate::mapping::SharedMappings;
use crate::sink::CommandSink;
use crate::surface::{ControlError, ControlSurface, StatusCell, SurfaceStatus};

/// Highest telemetry rate pushed to WebSocket clients (CTL-31).
pub const MAX_TELEMETRY_HZ: f64 = 15.0;
/// Shortest accepted token.
pub const MIN_TOKEN_LEN: usize = 16;

#[derive(Debug, Clone, PartialEq)]
pub struct HttpConfig {
    /// `127.0.0.1` by default (CTL-03).
    pub bind: IpAddr,
    pub port: u16,
    /// Bearer token. Mandatory when `bind` is not loopback (CTL-32); if set, it is required
    /// on loopback too. URL-safe characters only (`A-Z a-z 0-9 - . _ ~`), ≥ 16 chars.
    pub token: Option<String>,
    /// Allowed CORS origins; empty = CORS disabled (CTL-32).
    pub cors_origins: Vec<String>,
    /// Per-client-IP rate limit.
    pub requests_per_sec: f64,
    pub burst: f64,
    pub max_body_bytes: usize,
    pub max_ws_clients: usize,
    /// Telemetry push rate, clamped to `0 < hz ≤ 15`.
    pub telemetry_hz: f64,
    /// Serve the `/remote` page.
    pub serve_remote: bool,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 8080,
            token: None,
            cors_origins: Vec::new(),
            requests_per_sec: 30.0,
            burst: 60.0,
            max_body_bytes: 64 * 1024,
            max_ws_clients: 16,
            telemetry_hz: MAX_TELEMETRY_HZ,
            serve_remote: true,
        }
    }
}

impl HttpConfig {
    /// Listen on every interface with the given token (CTL-32). The UI must warn (CTL-03).
    pub fn lan(port: u16, token: impl Into<String>) -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port,
            token: Some(token.into()),
            ..Self::default()
        }
    }

    /// Checks CTL-32 rules.
    pub fn validate(&self) -> Result<(), ControlError> {
        match &self.token {
            None if !self.bind.is_loopback() => Err(ControlError::Config(format!(
                "a Bearer token is required to listen on {} (CTL-32)",
                self.bind
            ))),
            Some(t) if t.len() < MIN_TOKEN_LEN => Err(ControlError::Config(format!(
                "token must be at least {MIN_TOKEN_LEN} characters"
            ))),
            Some(t)
                if !t
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~')) =>
            {
                Err(ControlError::Config(
                    "token must be URL-safe (A-Z a-z 0-9 - . _ ~)".into(),
                ))
            }
            _ => Ok(()),
        }
    }
}

/// What the server needs from the rest of the application.
#[derive(Clone)]
pub struct HttpDeps {
    pub sink: Arc<dyn CommandSink>,
    pub state: Arc<dyn StateProvider>,
    /// Core events for `/api/v1/events` and for `state.observe`.
    pub events: Option<EventBus>,
    pub telemetry: Option<Arc<TelemetryHub>>,
    pub mappings: Arc<SharedMappings>,
}

impl std::fmt::Debug for HttpDeps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpDeps").finish_non_exhaustive()
    }
}

impl HttpDeps {
    /// Standard wiring from a running core.
    pub fn from_core(
        handle: &sd_core::CoreHandle,
        telemetry: Option<Arc<TelemetryHub>>,
        mappings: Arc<SharedMappings>,
    ) -> Self {
        Self {
            sink: Arc::new(handle.clone()),
            state: Arc::new(DocState::for_core(handle.clone())),
            events: Some(handle.bus().clone()),
            telemetry,
            mappings,
        }
    }
}

struct Running {
    shutdown: tokio::sync::watch::Sender<bool>,
    server: JoinHandle<()>,
    bridge: Option<JoinHandle<()>>,
    bridge_stop: Arc<AtomicBool>,
}

/// The HTTP/WebSocket control surface.
pub struct HttpSurface {
    config: HttpConfig,
    deps: HttpDeps,
    status: Arc<StatusCell>,
    running: Option<Running>,
    local_addr: Option<SocketAddr>,
}

impl std::fmt::Debug for HttpSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpSurface")
            .field("local_addr", &self.local_addr)
            .finish_non_exhaustive()
    }
}

impl HttpSurface {
    pub const ID: &'static str = "http";

    pub fn new(config: HttpConfig, deps: HttpDeps) -> Self {
        Self {
            config,
            deps,
            status: Arc::new(StatusCell::default()),
            running: None,
            local_addr: None,
        }
    }

    /// Actual bound address (useful with port 0).
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    fn fail(&self, e: ControlError) -> ControlError {
        self.status.error(e.to_string());
        e
    }
}

impl ControlSurface for HttpSurface {
    fn id(&self) -> &str {
        Self::ID
    }

    fn start(&mut self) -> Result<(), ControlError> {
        if self.running.is_some() {
            return Ok(());
        }
        self.config.validate().map_err(|e| self.fail(e))?;
        let addr = SocketAddr::new(self.config.bind, self.config.port);
        if !self.config.bind.is_loopback() {
            tracing::warn!(target: "http", "HTTP API listens on {addr}: reachable from the network");
        }
        let listener = std::net::TcpListener::bind(addr)
            .map_err(|e| self.fail(ControlError::open(format!("http://{addr}"), e)))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| self.fail(ControlError::Io(e.to_string())))?;
        let local = listener
            .local_addr()
            .map_err(|e| ControlError::Io(e.to_string()))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| self.fail(ControlError::Io(e.to_string())))?;

        let (shutdown, shutdown_rx) = tokio::sync::watch::channel(false);
        let (events_tx, _) = tokio::sync::broadcast::channel::<Arc<str>>(256);
        let app_state = server::AppState::new(
            &self.config,
            &self.deps,
            Arc::clone(&self.status),
            events_tx.clone(),
            shutdown_rx.clone(),
        );
        let router = server::router(app_state, &self.config);

        // Event bridge: crossbeam (core) → tokio broadcast (WS sessions) + state.observe.
        let bridge_stop = Arc::new(AtomicBool::new(false));
        let bridge = match &self.deps.events {
            Some(bus) => {
                let rx = bus.subscribe();
                let stop = Arc::clone(&bridge_stop);
                let state = Arc::clone(&self.deps.state);
                Some(
                    std::thread::Builder::new()
                        .name("orpheus-http-events".into())
                        .spawn(move || server::bridge(rx, stop, state, events_tx))
                        .map_err(|e| self.fail(ControlError::Io(e.to_string())))?,
                )
            }
            None => None,
        };

        let status = Arc::clone(&self.status);
        let server = std::thread::Builder::new()
            .name("orpheus-http".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(l) => l,
                        Err(e) => {
                            status.error(format!("http listener: {e}"));
                            return;
                        }
                    };
                    let mut rx = shutdown_rx;
                    let serve = axum::serve(
                        listener,
                        router.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .with_graceful_shutdown(async move {
                        let _ = rx.wait_for(|v| *v).await;
                    });
                    if let Err(e) = serve.await {
                        status.error(format!("http server: {e}"));
                    }
                });
            })
            .map_err(|e| self.fail(ControlError::Io(e.to_string())))?;

        self.running = Some(Running {
            shutdown,
            server,
            bridge,
            bridge_stop,
        });
        self.local_addr = Some(local);
        self.status.set_listening(Some(format!("http://{local}")));
        self.status.set_running(true);
        tracing::info!(target: "http", "HTTP API on http://{local}/api/v1/");
        Ok(())
    }

    fn stop(&mut self) {
        if let Some(r) = self.running.take() {
            let _ = r.shutdown.send(true);
            r.bridge_stop.store(true, Ordering::SeqCst);
            let _ = r.server.join();
            if let Some(b) = r.bridge {
                let _ = b.join();
            }
        }
        self.status.set_running(false);
        self.status.set_listening(None);
        self.status.set_clients(0);
        self.local_addr = None;
    }

    fn status(&self) -> SurfaceStatus {
        self.status.snapshot(Self::ID)
    }
}

impl Drop for HttpSurface {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctl_03_ctl_32_config_rules() {
        let d = HttpConfig::default();
        assert!(d.bind.is_loopback());
        assert!(d.cors_origins.is_empty());
        assert!(d.validate().is_ok());
        let lan_no_token = HttpConfig {
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            ..HttpConfig::default()
        };
        assert!(lan_no_token.validate().is_err());
        assert!(HttpConfig::lan(8080, "short").validate().is_err());
        assert!(
            HttpConfig::lan(8080, "has spaces in the token!!")
                .validate()
                .is_err()
        );
        assert!(
            HttpConfig::lan(8080, "0123456789abcdef-_.~")
                .validate()
                .is_ok()
        );
    }
}

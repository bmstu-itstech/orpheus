//! The `ControlSurface` abstraction (CTL-02) and its status report (CTL-04).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use serde::Serialize;

/// Errors raised while starting / running a surface.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ControlError {
    /// Could not bind / open (port busy, permission, no such device…).
    #[error("cannot open {what}: {reason}")]
    Open { what: String, reason: String },
    /// The configuration is not acceptable (e.g. LAN bind without a token, CTL-32).
    #[error("invalid configuration: {0}")]
    Config(String),
    /// The backend (MIDI subsystem…) is not available on this machine.
    #[error("unavailable: {0}")]
    Unavailable(String),
    #[error("i/o error: {0}")]
    Io(String),
}

impl ControlError {
    pub fn open(what: impl Into<String>, reason: impl std::fmt::Display) -> Self {
        Self::Open {
            what: what.into(),
            reason: reason.to_string(),
        }
    }
}

/// What the UI shows for a surface (CTL-04): "listening on X, N clients", last error, counters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SurfaceStatus {
    pub id: String,
    pub running: bool,
    /// Human-readable listening address / connected devices, e.g. `udp://127.0.0.1:8000`.
    pub listening: Option<String>,
    /// Connected clients (WebSocket clients, MIDI input devices…).
    pub clients: usize,
    /// Messages accepted and translated.
    pub received: u64,
    /// Messages rejected (unknown address, bad arguments, command errors, rate limit…).
    pub errors: u64,
    pub last_error: Option<String>,
}

/// A source of control input (OSC, MIDI, HTTP, keyboard, plugins…). Each surface can be
/// enabled / disabled independently (CTL-02).
pub trait ControlSurface: Send {
    /// Stable id, matches the `ControlSurfaceRegistry` id (`osc`, `midi`, `http`, `keyboard`).
    fn id(&self) -> &str;
    fn start(&mut self) -> Result<(), ControlError>;
    /// Idempotent.
    fn stop(&mut self);
    fn status(&self) -> SurfaceStatus;
    fn is_running(&self) -> bool {
        self.status().running
    }
}

/// Thread-safe status cell shared between a surface and its worker threads.
#[derive(Debug, Default)]
pub struct StatusCell {
    running: AtomicBool,
    clients: AtomicUsize,
    received: AtomicU64,
    errors: AtomicU64,
    listening: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
}

impl StatusCell {
    pub fn set_running(&self, on: bool) {
        self.running.store(on, Ordering::SeqCst);
    }
    pub fn running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
    pub fn set_listening(&self, s: Option<String>) {
        *self.listening.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }
    pub fn set_clients(&self, n: usize) {
        self.clients.store(n, Ordering::Relaxed);
    }
    pub fn add_client(&self) -> usize {
        self.clients.fetch_add(1, Ordering::Relaxed) + 1
    }
    pub fn remove_client(&self) {
        let _ = self
            .clients
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_sub(1))
            });
    }
    pub fn clients(&self) -> usize {
        self.clients.load(Ordering::Relaxed)
    }
    pub fn inc_received(&self) {
        self.received.fetch_add(1, Ordering::Relaxed);
    }
    /// Counts an error and remembers its text.
    pub fn error(&self, msg: impl Into<String>) {
        self.errors.fetch_add(1, Ordering::Relaxed);
        let mut m: String = msg.into();
        if m.len() > 512 {
            let mut cut = 512;
            while !m.is_char_boundary(cut) {
                cut -= 1;
            }
            m.truncate(cut);
        }
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
    }
    /// Counts an error without replacing `last_error` (e.g. rate-limited packets).
    pub fn inc_errors(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
    }
    pub fn snapshot(&self, id: &str) -> SurfaceStatus {
        SurfaceStatus {
            id: id.to_owned(),
            running: self.running(),
            listening: self
                .listening
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            clients: self.clients(),
            received: self.received.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            last_error: self
                .last_error
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }
}

/// Owns a set of surfaces by id; lets the app enable / disable each one independently.
#[derive(Default)]
pub struct SurfaceManager {
    surfaces: BTreeMap<String, Box<dyn ControlSurface>>,
}

impl std::fmt::Debug for SurfaceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SurfaceManager")
            .field("ids", &self.surfaces.keys())
            .finish()
    }
}

impl SurfaceManager {
    pub fn new() -> Self {
        Self::default()
    }
    /// Adds (or replaces, stopping the old one) a surface.
    pub fn add(&mut self, surface: Box<dyn ControlSurface>) {
        let id = surface.id().to_owned();
        if let Some(mut old) = self.surfaces.insert(id, surface) {
            old.stop();
        }
    }
    pub fn start(&mut self, id: &str) -> Result<(), ControlError> {
        match self.surfaces.get_mut(id) {
            Some(s) => s.start(),
            None => Err(ControlError::Config(format!("no control surface `{id}`"))),
        }
    }
    pub fn stop(&mut self, id: &str) {
        if let Some(s) = self.surfaces.get_mut(id) {
            s.stop();
        }
    }
    pub fn stop_all(&mut self) {
        for s in self.surfaces.values_mut() {
            s.stop();
        }
    }
    pub fn statuses(&self) -> Vec<SurfaceStatus> {
        self.surfaces.values().map(|s| s.status()).collect()
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut (dyn ControlSurface + 'static)> {
        self.surfaces.get_mut(id).map(|b| b.as_mut())
    }
}

impl Drop for SurfaceManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dummy(StatusCell);
    impl ControlSurface for Dummy {
        fn id(&self) -> &str {
            "dummy"
        }
        fn start(&mut self) -> Result<(), ControlError> {
            self.0.set_running(true);
            Ok(())
        }
        fn stop(&mut self) {
            self.0.set_running(false);
        }
        fn status(&self) -> SurfaceStatus {
            self.0.snapshot("dummy")
        }
    }

    #[test]
    fn ctl_02_independent_start_stop() {
        let mut m = SurfaceManager::new();
        m.add(Box::new(Dummy(StatusCell::default())));
        assert!(m.start("missing").is_err());
        m.start("dummy").unwrap();
        assert!(m.statuses()[0].running);
        m.stop("dummy");
        assert!(!m.statuses()[0].running);
    }

    #[test]
    fn ctl_04_status_counts_errors() {
        let c = StatusCell::default();
        c.error("x".repeat(2000));
        c.inc_errors();
        c.inc_received();
        let s = c.snapshot("t");
        assert_eq!(s.errors, 2);
        assert_eq!(s.received, 1);
        assert_eq!(s.last_error.map(|e| e.len()), Some(512));
    }
}

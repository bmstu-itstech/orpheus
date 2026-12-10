//! MIDI input / output (CTL-20/21/22, CTL-42…45).
//!
//! Parsing, filtering and output encoding live in [`parse`], routing (triggers, toggles, value
//! mappings with pickup, feedback) in [`route`] — both pure and unit-tested. The `midir` glue
//! is thin:
//!
//! * a **scan thread** re-enumerates ports every `rescan_interval` (hot-plug, CTL-22) and
//!   (dis)connects inputs that pass the device filter. Bluetooth LE MIDI and network
//!   (RTP-MIDI) sessions are ordinary ports once the OS has connected them;
//! * the midir **callback** only parses bytes and `try_send`s a small event into a bounded
//!   queue (no allocation besides an `Arc` clone, no locks, no I/O);
//! * a **worker thread** handles "learn", mapping resolution and command submission. Value
//!   mappings are coalesced per mapping (last value wins, at most one command per
//!   [`MIN_VALUE_INTERVAL`]), persisted into the project once the control rests
//!   ([`PERSIST_AFTER`]) and echoed to the feedback output when changed elsewhere.

pub mod parse;
pub mod route;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use serde::Serialize;

pub use parse::{MidiEvent, MidiFilter, MidiOut, MidiOutError, PITCH_BEND_MAX, parse};
pub use route::{
    CC_ON_THRESHOLD, Matched, MidiRouter, NoState, Route, TargetState, is_switch, is_value_target,
    with_switch, with_value,
};

use sd_model::entities::{ControlSource, MidiMessageKind};
use sd_model::ids::MappingId;
use sd_model::{Command, CommandPayload, CommandSource};

use crate::mapping::{LearnSlot, SharedMappings};
use crate::sink::CommandSink;
use crate::surface::{ControlError, ControlSurface, StatusCell, SurfaceStatus};

/// At most one command per value mapping per this interval (≤ 100 Hz per fader).
pub const MIN_VALUE_INTERVAL: Duration = Duration::from_millis(10);
/// A value mapping is persisted into the project once its control rested this long.
pub const PERSIST_AFTER: Duration = Duration::from_millis(600);
/// How often value feedback is checked.
pub const FEEDBACK_INTERVAL: Duration = Duration::from_millis(100);
/// Messages kept by the monitor.
pub const MONITOR_LEN: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub struct MidiConfig {
    /// Client name shown by the OS MIDI subsystem.
    pub client_name: String,
    pub filter: MidiFilter,
    /// Hot-plug re-scan period (CTL-22).
    pub rescan_interval: Duration,
    /// Capacity of the callback → worker queue; excess messages are dropped and counted.
    pub queue_capacity: usize,
    /// Output port for value feedback (CTL-45); `None` = off.
    pub feedback_output: Option<String>,
}

impl Default for MidiConfig {
    fn default() -> Self {
        Self {
            client_name: "Orpheus".to_owned(),
            filter: MidiFilter::default(),
            rescan_interval: Duration::from_secs(1),
            queue_capacity: 1024,
            feedback_output: None,
        }
    }
}

/// One message from a device, as queued by the callback.
#[derive(Debug, Clone)]
struct Incoming {
    device: Arc<str>,
    event: MidiEvent,
    at: Instant,
}

/// A received message as shown by the monitor (CTL-44).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MonitorEntry {
    /// Increases with every message (the UI notices new ones).
    pub seq: u64,
    pub device: String,
    pub channel: u8,
    #[serde(rename = "type")]
    pub kind: MidiMessageKind,
    pub number: u8,
    pub value: u16,
    /// Mapping id it triggered; `"learn"` when consumed by learn; empty = none.
    pub mapping: String,
    /// Milliseconds since it arrived.
    pub age_ms: u64,
}

/// Last input seen by a mapping (activity column, CTL-44).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MappingActivity {
    pub id: String,
    pub value: u16,
    pub age_ms: u64,
    /// Soft takeover waits for the control to reach the target's value.
    pub waiting: bool,
}

/// Monitor ring buffer + per-mapping activity. Written by the worker only.
#[derive(Debug, Default)]
pub struct Monitor {
    entries: Mutex<VecDeque<(MonitorEntry, Instant)>>,
    activity: Mutex<HashMap<String, (u16, Instant, bool)>>,
    seq: AtomicU64,
}

impl Monitor {
    fn push(&self, m: &Incoming, mapping: &str) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let e = MonitorEntry {
            seq,
            device: m.device.to_string(),
            channel: m.event.channel,
            kind: m.event.kind,
            number: m.event.number,
            value: m.event.value,
            mapping: mapping.to_owned(),
            age_ms: 0,
        };
        let mut q = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back((e, m.at));
        while q.len() > MONITOR_LEN {
            q.pop_front();
        }
    }

    fn touch(&self, id: &MappingId, value: u16, waiting: bool) {
        let mut a = self.activity.lock().unwrap_or_else(|e| e.into_inner());
        if a.len() > 4096 {
            a.clear();
        }
        a.insert(id.as_str().to_owned(), (value, Instant::now(), waiting));
    }

    /// Newest last.
    pub fn entries(&self) -> Vec<MonitorEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(e, at)| MonitorEntry {
                age_ms: at.elapsed().as_millis() as u64,
                ..e.clone()
            })
            .collect()
    }

    pub fn activity(&self) -> Vec<MappingActivity> {
        let mut v: Vec<MappingActivity> = self
            .activity
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, (value, at, waiting))| MappingActivity {
                id: id.clone(),
                value: *value,
                age_ms: at.elapsed().as_millis() as u64,
                waiting: *waiting,
            })
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

/// Lists the names of the currently available MIDI input ports.
pub fn input_port_names(client_name: &str) -> Result<Vec<String>, ControlError> {
    let input =
        MidiInput::new(client_name).map_err(|e| ControlError::Unavailable(e.to_string()))?;
    Ok(input
        .ports()
        .iter()
        .filter_map(|p| input.port_name(p).ok())
        .collect())
}

/// Lists the names of the currently available MIDI output ports.
pub fn output_port_names(client_name: &str) -> Result<Vec<String>, ControlError> {
    let out = MidiOutput::new(client_name).map_err(|e| ControlError::Unavailable(e.to_string()))?;
    Ok(out
        .ports()
        .iter()
        .filter_map(|p| out.port_name(p).ok())
        .collect())
}

/// MIDI input surface.
pub struct MidiSurface {
    config: MidiConfig,
    sink: Arc<dyn CommandSink>,
    mappings: Arc<SharedMappings>,
    learn: Arc<LearnSlot>,
    status: Arc<StatusCell>,
    stop: Arc<AtomicBool>,
    tx: Option<Sender<Incoming>>,
    threads: Vec<JoinHandle<()>>,
    devices: Arc<Mutex<Vec<String>>>,
    available: Arc<Mutex<Vec<String>>>,
    state: Arc<dyn TargetState>,
    monitor: Arc<Monitor>,
    /// Started with OS MIDI access (scanner), not only the worker.
    hardware: bool,
}

impl std::fmt::Debug for MidiSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiSurface")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl MidiSurface {
    pub const ID: &'static str = "midi";

    pub fn new(
        config: MidiConfig,
        sink: Arc<dyn CommandSink>,
        mappings: Arc<SharedMappings>,
    ) -> Self {
        Self {
            config,
            sink,
            mappings,
            learn: Arc::new(LearnSlot::default()),
            status: Arc::new(StatusCell::default()),
            stop: Arc::new(AtomicBool::new(false)),
            tx: None,
            threads: Vec::new(),
            devices: Arc::new(Mutex::new(Vec::new())),
            available: Arc::new(Mutex::new(Vec::new())),
            state: Arc::new(NoState),
            monitor: Arc::new(Monitor::default()),
            hardware: false,
        }
    }

    /// Where value mappings read the current value of their targets (pickup, toggles,
    /// feedback) and persist settled values. Default: [`NoState`].
    pub fn with_state(mut self, state: Arc<dyn TargetState>) -> Self {
        self.state = state;
        self
    }

    pub fn config(&self) -> &MidiConfig {
        &self.config
    }

    pub fn is_running(&self) -> bool {
        self.tx.is_some()
    }

    /// Apply a new configuration live (device / channel filter, feedback port): restarts the
    /// threads if running. Learn, monitor and status survive.
    pub fn reconfigure(&mut self, config: MidiConfig) -> Result<(), ControlError> {
        let (was_running, hardware) = (self.tx.is_some(), self.hardware);
        if was_running {
            self.stop();
        }
        self.config = config;
        match (was_running, hardware) {
            (false, _) => Ok(()),
            (true, true) => self.start(),
            (true, false) => {
                self.stop.store(false, Ordering::SeqCst);
                self.start_worker()
            }
        }
    }

    pub fn monitor(&self) -> &Arc<Monitor> {
        &self.monitor
    }

    /// All input ports the OS reports (whether or not the filter accepts them), as of the last
    /// scan. Empty while not running.
    pub fn available_inputs(&self) -> Vec<String> {
        self.available
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// "Learn" mode (CTL-20): the next Note On / CC / PC (after the filter) is returned as a
    /// `ControlSource` pattern instead of being executed.
    pub fn learn(&self) -> Receiver<ControlSource> {
        self.learn.arm()
    }

    pub fn cancel_learn(&self) {
        self.learn.cancel();
    }

    /// Connected input devices.
    pub fn devices(&self) -> Vec<String> {
        self.devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Feeds raw bytes as if they came from `device` (virtual inputs, plugins, tests). Goes
    /// through the same filter / queue as hardware input. Returns `false` if not running,
    /// filtered out or the queue is full.
    pub fn feed_raw(&self, device: &str, bytes: &[u8]) -> bool {
        let Some(tx) = &self.tx else { return false };
        if !self.config.filter.device_allowed(device) {
            return false;
        }
        enqueue(
            tx,
            &self.config.filter,
            &Arc::from(device),
            bytes,
            &self.status,
        )
    }

    /// Starts only the worker (no OS MIDI access). Used when the MIDI backend is missing and
    /// by tests; `feed_raw` still works.
    fn start_worker(&mut self) -> Result<(), ControlError> {
        let (tx, rx) = bounded::<Incoming>(self.config.queue_capacity.max(16));
        let w = Worker {
            rx,
            stop: Arc::clone(&self.stop),
            sink: Arc::clone(&self.sink),
            mappings: Arc::clone(&self.mappings),
            learn: Arc::clone(&self.learn),
            status: Arc::clone(&self.status),
            state: Arc::clone(&self.state),
            monitor: Arc::clone(&self.monitor),
            feedback: self
                .config
                .feedback_output
                .clone()
                .filter(|p| !p.trim().is_empty())
                .map(|p| (p, MidiOutputs::new(&self.config.client_name))),
        };
        let th = std::thread::Builder::new()
            .name("orpheus-midi-worker".into())
            .spawn(move || w.run())
            .map_err(|e| ControlError::Io(e.to_string()))?;
        self.threads.push(th);
        self.tx = Some(tx);
        Ok(())
    }

    fn start_scanner(&mut self) -> Result<(), ControlError> {
        let Some(tx) = self.tx.clone() else {
            return Err(ControlError::Config("worker not started".into()));
        };
        // Probe the backend once synchronously so that "no MIDI subsystem" is reported now.
        MidiInput::new(&self.config.client_name)
            .map_err(|e| ControlError::Unavailable(e.to_string()))?;
        let cfg = self.config.clone();
        let stop = Arc::clone(&self.stop);
        let status = Arc::clone(&self.status);
        let devices = Arc::clone(&self.devices);
        let available = Arc::clone(&self.available);
        let th = std::thread::Builder::new()
            .name("orpheus-midi-scan".into())
            .spawn(move || scanner(cfg, tx, stop, status, devices, available))
            .map_err(|e| ControlError::Io(e.to_string()))?;
        self.threads.push(th);
        Ok(())
    }
}

fn enqueue(
    tx: &Sender<Incoming>,
    filter: &MidiFilter,
    device: &Arc<str>,
    bytes: &[u8],
    status: &StatusCell,
) -> bool {
    let Some(event) = parse(bytes) else {
        return false;
    };
    if !filter.channel_allowed(event.channel) {
        return false;
    }
    if tx
        .try_send(Incoming {
            device: Arc::clone(device),
            event,
            at: Instant::now(),
        })
        .is_err()
    {
        status.inc_errors();
        return false;
    }
    true
}

struct Worker {
    rx: Receiver<Incoming>,
    stop: Arc<AtomicBool>,
    sink: Arc<dyn CommandSink>,
    mappings: Arc<SharedMappings>,
    learn: Arc<LearnSlot>,
    status: Arc<StatusCell>,
    state: Arc<dyn TargetState>,
    monitor: Arc<Monitor>,
    feedback: Option<(String, MidiOutputs)>,
}

/// Value commands waiting to be sent, in arrival order; one per mapping (last value wins).
type Pending = Vec<(MappingId, Box<CommandPayload>)>;

impl Worker {
    fn run(self) {
        let mut router = MidiRouter::new();
        let mut pending: Pending = Vec::new();
        let mut sent_at: HashMap<MappingId, Instant> = HashMap::new();
        let mut persist: HashMap<MappingId, (Box<CommandPayload>, Instant)> = HashMap::new();
        let mut next_feedback = Instant::now();
        while !self.stop.load(Ordering::Relaxed) {
            let wait = if pending.is_empty() {
                Duration::from_millis(50)
            } else {
                Duration::from_millis(2)
            };
            match self.rx.recv_timeout(wait) {
                Ok(m) => {
                    self.handle(&m, &mut router, &mut pending);
                    // Drain what queued up meanwhile so a fast sweep collapses to its last value.
                    for _ in 0..1024 {
                        match self.rx.try_recv() {
                            Ok(m) => self.handle(&m, &mut router, &mut pending),
                            Err(_) => break,
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let now = Instant::now();
            pending.retain(|(id, cmd)| {
                if sent_at
                    .get(id)
                    .is_some_and(|t| now.duration_since(*t) < MIN_VALUE_INTERVAL)
                {
                    return true;
                }
                sent_at.insert(id.clone(), now);
                if self.submit((**cmd).clone()) {
                    persist.insert(id.clone(), (cmd.clone(), now + PERSIST_AFTER));
                }
                false
            });
            if sent_at.len() > 1024 {
                sent_at.retain(|_, t| now.duration_since(*t) < Duration::from_secs(1));
            }
            let due: Vec<MappingId> = persist
                .iter()
                .filter(|(_, (_, at))| *at <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in due {
                if let Some((cmd, _)) = persist.remove(&id) {
                    self.state.persist(&cmd);
                }
            }
            if now >= next_feedback {
                next_feedback = now + FEEDBACK_INTERVAL;
                self.send_feedback(&mut router, &mut next_feedback);
            }
        }
    }

    fn submit(&self, payload: CommandPayload) -> bool {
        match self.sink.submit(Command::new(CommandSource::Midi, payload)) {
            Ok(_) => {
                self.status.inc_received();
                true
            }
            Err(e) => {
                self.status.error(e.message);
                false
            }
        }
    }

    fn handle(&self, m: &Incoming, router: &mut MidiRouter, pending: &mut Pending) {
        if m.event.kind != MidiMessageKind::NoteOff
            && self.learn.offer(&m.event.to_source(Some(&m.device)))
        {
            self.monitor.push(m, "learn");
            return;
        }
        let resolver = self.mappings.resolver();
        let route = router.route(
            &m.event,
            &m.device,
            &resolver,
            self.mappings.context(),
            &*self.state,
        );
        match router.last_match() {
            Some(hit) => {
                self.monitor.push(m, hit.id.as_str());
                self.monitor.touch(&hit.id, m.event.value, hit.waiting);
            }
            None => self.monitor.push(m, ""),
        }
        match route {
            Route::Command(payload) => {
                let lag = m.at.elapsed();
                if lag > Duration::from_millis(10) {
                    tracing::warn!(target: "midi", "MIDI processing latency {lag:?} > 10 ms (CTL-22)");
                }
                let switch = is_switch(&payload);
                if self.submit((*payload).clone()) && switch {
                    // Mute / solo … are stored in the project like the mixer buttons do.
                    self.state.persist(&payload);
                }
            }
            Route::Value { id, command, .. } => match pending.iter_mut().find(|(i, _)| *i == id) {
                Some(slot) => slot.1 = command,
                None => pending.push((id, command)),
            },
            Route::Ignore => {}
        }
    }

    fn send_feedback(&self, router: &mut MidiRouter, next: &mut Instant) {
        let Some((port, outs)) = &self.feedback else {
            return;
        };
        let resolver = self.mappings.resolver();
        for msg in router.feedback(&resolver, &*self.state) {
            if let Err(e) = outs.send(port, &msg) {
                self.status.error(format!("MIDI feedback `{port}`: {e}"));
                // Port missing: do not enumerate ports 10 times a second.
                *next = Instant::now() + Duration::from_secs(5);
                break;
            }
        }
    }
}

fn scanner(
    cfg: MidiConfig,
    tx: Sender<Incoming>,
    stop: Arc<AtomicBool>,
    status: Arc<StatusCell>,
    devices: Arc<Mutex<Vec<String>>>,
    available: Arc<Mutex<Vec<String>>>,
) {
    let mut conns: HashMap<String, MidiInputConnection<()>> = HashMap::new();
    let mut failed: HashMap<String, Instant> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        match MidiInput::new(&cfg.client_name) {
            Err(e) => status.error(format!("MIDI subsystem: {e}")),
            Ok(probe) => {
                let all: Vec<(String, midir::MidiInputPort)> = probe
                    .ports()
                    .into_iter()
                    .filter_map(|p| probe.port_name(&p).ok().map(|n| (n, p)))
                    .collect();
                *available.lock().unwrap_or_else(|e| e.into_inner()) =
                    all.iter().map(|(n, _)| n.clone()).collect();
                let ports: Vec<(String, midir::MidiInputPort)> = all
                    .into_iter()
                    .filter(|(n, _)| cfg.filter.device_allowed(n))
                    .collect();
                conns.retain(|name, _| {
                    let keep = ports.iter().any(|(n, _)| n == name);
                    if !keep {
                        tracing::info!(target: "midi", "MIDI input disconnected: {name}");
                    }
                    keep
                });
                for (name, port) in ports {
                    if conns.contains_key(&name)
                        || failed
                            .get(&name)
                            .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
                    {
                        continue;
                    }
                    match connect_input(&cfg, &port, &name, tx.clone(), Arc::clone(&status)) {
                        Ok(c) => {
                            tracing::info!(target: "midi", "MIDI input connected: {name}");
                            failed.remove(&name);
                            conns.insert(name, c);
                        }
                        Err(e) => {
                            status.error(format!("MIDI input `{name}`: {e}"));
                            failed.insert(name, Instant::now());
                        }
                    }
                }
            }
        }
        let mut names: Vec<String> = conns.keys().cloned().collect();
        names.sort();
        status.set_clients(names.len());
        status.set_listening(Some(if names.is_empty() {
            "midi: no input devices".to_owned()
        } else {
            format!("midi: {}", names.join(", "))
        }));
        *devices.lock().unwrap_or_else(|e| e.into_inner()) = names;
        // Sleep in slices so that stop() is quick.
        let until = Instant::now() + cfg.rescan_interval;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    drop(conns);
}

fn connect_input(
    cfg: &MidiConfig,
    port: &midir::MidiInputPort,
    name: &str,
    tx: Sender<Incoming>,
    status: Arc<StatusCell>,
) -> Result<MidiInputConnection<()>, String> {
    let mut input = MidiInput::new(&cfg.client_name).map_err(|e| e.to_string())?;
    input.ignore(Ignore::All);
    let device: Arc<str> = Arc::from(name);
    let filter = cfg.filter.clone();
    input
        .connect(
            port,
            "orpheus-in",
            move |_ts, bytes, _| {
                // Callback thread: parse + try_send only (CTL-22).
                let _ = enqueue(&tx, &filter, &device, bytes, &status);
            },
            (),
        )
        .map_err(|e| e.to_string())
}

impl ControlSurface for MidiSurface {
    fn id(&self) -> &str {
        Self::ID
    }

    /// Starts the worker and the hot-plug scanner. If the OS MIDI subsystem is unavailable the
    /// error is returned (and shown in the status); nothing keeps running.
    fn start(&mut self) -> Result<(), ControlError> {
        if self.tx.is_some() {
            return Ok(());
        }
        self.stop.store(false, Ordering::SeqCst);
        self.start_worker()?;
        if let Err(e) = self.start_scanner() {
            self.status.error(e.to_string());
            self.stop();
            return Err(e);
        }
        self.hardware = true;
        self.status.set_running(true);
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.tx = None;
        self.hardware = false;
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        self.status.set_running(false);
        self.status.set_clients(0);
        self.status.set_listening(None);
        self.devices
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.available
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    fn status(&self) -> SurfaceStatus {
        self.status.snapshot(Self::ID)
    }
}

impl Drop for MidiSurface {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MidiSendError {
    #[error(transparent)]
    Message(#[from] MidiOutError),
    #[error("MIDI output port `{0}` not found")]
    PortNotFound(String),
    #[error("MIDI unavailable: {0}")]
    Unavailable(String),
    #[error("MIDI send failed: {0}")]
    Send(String),
}

/// MIDI output for `control` cues (CTL-21). Connections are opened lazily per port name and
/// cached; a failed send drops the cached connection so the next one reconnects (hot-plug).
pub struct MidiOutputs {
    client_name: String,
    conns: Mutex<HashMap<String, MidiOutputConnection>>,
}

impl std::fmt::Debug for MidiOutputs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiOutputs")
            .field("client_name", &self.client_name)
            .finish_non_exhaustive()
    }
}

impl MidiOutputs {
    pub fn new(client_name: &str) -> Self {
        Self {
            client_name: client_name.to_owned(),
            conns: Mutex::new(HashMap::new()),
        }
    }

    /// Sends to the port named `port` (exact name, else first case-insensitive substring match).
    pub fn send(&self, port: &str, msg: &MidiOut) -> Result<(), MidiSendError> {
        let bytes = msg.to_bytes()?;
        let mut conns = self.conns.lock().unwrap_or_else(|e| e.into_inner());
        if !conns.contains_key(port) {
            let c = self.connect(port)?;
            conns.insert(port.to_owned(), c);
        }
        let Some(conn) = conns.get_mut(port) else {
            return Err(MidiSendError::PortNotFound(port.to_owned()));
        };
        if let Err(e) = conn.send(&bytes) {
            conns.remove(port);
            return Err(MidiSendError::Send(e.to_string()));
        }
        Ok(())
    }

    fn connect(&self, wanted: &str) -> Result<MidiOutputConnection, MidiSendError> {
        let out = MidiOutput::new(&self.client_name)
            .map_err(|e| MidiSendError::Unavailable(e.to_string()))?;
        let ports: Vec<(String, midir::MidiOutputPort)> = out
            .ports()
            .into_iter()
            .filter_map(|p| out.port_name(&p).ok().map(|n| (n, p)))
            .collect();
        let lw = wanted.to_lowercase();
        let port = ports
            .iter()
            .find(|(n, _)| n == wanted)
            .or_else(|| ports.iter().find(|(n, _)| n.to_lowercase().contains(&lw)))
            .map(|(_, p)| p.clone())
            .ok_or_else(|| MidiSendError::PortNotFound(wanted.to_owned()))?;
        out.connect(&port, "orpheus-out")
            .map_err(|e| MidiSendError::Unavailable(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{MappingResolver, midi_source};
    use crate::sink::RecordingSink;
    use sd_model::CommandPayload;
    use sd_model::entities::{Mapping, MappingContext};
    use sd_model::ids::MappingId;

    fn surface(filter: MidiFilter) -> (MidiSurface, Arc<RecordingSink>) {
        let sink = RecordingSink::new();
        let mut fader = Mapping::new(
            MappingId::from_raw("fader"),
            midi_source(MidiMessageKind::ControlChange, Some(1), Some(7)),
            MappingContext::Global,
            CommandPayload::BusGain {
                target: "music".into(),
                db: 0.0,
                ramp_us: None,
            },
        );
        fader.value = Some(Default::default());
        let maps = SharedMappings::new(MappingResolver::new(vec![
            Mapping::new(
                MappingId::from_raw("go"),
                midi_source(MidiMessageKind::NoteOn, Some(1), Some(60)),
                MappingContext::Global,
                CommandPayload::Go,
            ),
            fader,
        ]));
        let cfg = MidiConfig {
            filter,
            ..MidiConfig::default()
        };
        let mut s = MidiSurface::new(cfg, sink.clone(), maps);
        // Worker only: tests must not depend on MIDI hardware / OS subsystem.
        s.start_worker().unwrap();
        (s, sink)
    }

    #[test]
    fn ctl_20_ctl_22_feed_to_command_under_10ms() {
        let (s, sink) = surface(MidiFilter::default());
        let rx = sink.watch();
        let t0 = Instant::now();
        assert!(s.feed_raw("Pad", &[0x90, 60, 100]));
        let cmd = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let lat = t0.elapsed();
        assert_eq!(cmd.source, CommandSource::Midi);
        assert_eq!(cmd.payload, CommandPayload::Go);
        assert!(lat < Duration::from_millis(10), "CTL-22 latency {lat:?}");
    }

    #[test]
    fn ctl_20_filter_by_device_and_channel() {
        let (s, sink) = surface(MidiFilter {
            devices: vec!["pad".into()],
            channels: vec![1],
        });
        assert!(!s.feed_raw("Keyboard", &[0x90, 60, 100]));
        assert!(!s.feed_raw("Pad", &[0x91, 60, 100]));
        assert!(!s.feed_raw("Pad", &[0xF8]));
        std::thread::sleep(Duration::from_millis(150));
        assert!(sink.commands().is_empty());
    }

    #[test]
    fn ctl_20_learn_mode_returns_source() {
        let (s, sink) = surface(MidiFilter::default());
        let learn = s.learn();
        s.feed_raw("Pad", &[0x80, 60, 0]); // note off is not learned
        s.feed_raw("Pad", &[0xB2, 21, 127]);
        let src = learn.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(
            src,
            ControlSource::Midi {
                msg: MidiMessageKind::ControlChange,
                channel: Some(3),
                note: None,
                controller: Some(21),
                program: None,
                device: Some("Pad".into()),
            }
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(sink.commands().is_empty());
    }

    #[derive(Default)]
    struct Persisted(Mutex<Vec<CommandPayload>>);
    impl TargetState for Persisted {
        fn current(&self, _: &CommandPayload) -> Option<f64> {
            None
        }
        fn persist(&self, c: &CommandPayload) {
            self.0.lock().unwrap().push(c.clone());
        }
    }

    #[test]
    fn ctl_43_fast_sweep_is_coalesced_last_value_wins_then_persisted() {
        // A slow sink (≈ 5 ms per command) and a 128-step sweep fed at once.
        let sink = Arc::new(RecordingSink::with_responder(|_| {
            std::thread::sleep(Duration::from_millis(5));
            Ok(Vec::new())
        }));
        let (s0, _) = surface(MidiFilter::default());
        let maps = Arc::clone(&s0.mappings);
        drop(s0);
        let state = Arc::new(Persisted::default());
        let mut s =
            MidiSurface::new(MidiConfig::default(), sink.clone(), maps).with_state(state.clone());
        s.start_worker().unwrap();
        for v in 0..=127u8 {
            assert!(s.feed_raw("Faders", &[0xB0, 7, v]));
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while state.0.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let cmds = sink.commands();
        assert!(!cmds.is_empty());
        assert!(
            cmds.len() < 64,
            "coalesced: {} commands for 128 messages",
            cmds.len()
        );
        let top = |c: &CommandPayload| matches!(c, CommandPayload::BusGain { db, .. } if (f64::from(*db) - crate::fader::MAX_DB).abs() < 1e-4);
        assert!(top(&cmds.last().unwrap().payload), "last value wins");
        assert!(cmds.iter().all(|c| c.source == CommandSource::Midi));
        // Persisted once after the control rested.
        let p = state.0.lock().unwrap().clone();
        assert_eq!(p.len(), 1);
        assert!(top(&p[0]));
        // Monitor + activity.
        let mon = s.monitor().entries();
        assert_eq!(mon.len(), MONITOR_LEN);
        assert_eq!(mon.last().unwrap().value, 127);
        assert_eq!(mon.last().unwrap().mapping, "fader");
        assert!(mon.windows(2).all(|w| w[0].seq < w[1].seq));
        let act = s.monitor().activity();
        assert_eq!(act.len(), 1);
        assert_eq!((act[0].id.as_str(), act[0].value), ("fader", 127));
    }

    #[test]
    fn ctl_44_reconfigure_applies_filter_live() {
        let (mut s, _sink) = surface(MidiFilter::default());
        assert!(s.feed_raw("Keyboard", &[0x90, 60, 100]));
        // Not running (worker only) → just stored.
        s.reconfigure(MidiConfig {
            filter: MidiFilter {
                devices: vec!["pad".into()],
                channels: vec![],
            },
            ..MidiConfig::default()
        })
        .unwrap();
        assert!(!s.feed_raw("Keyboard", &[0x90, 60, 100]));
        assert!(s.feed_raw("Pad", &[0x90, 60, 100]));
    }

    #[test]
    fn hardware_start_is_graceful() {
        // With or without a MIDI subsystem this must not panic; on CI without ALSA it errors.
        let mut s = MidiSurface::new(
            MidiConfig::default(),
            RecordingSink::new(),
            Arc::new(SharedMappings::default()),
        );
        match s.start() {
            Ok(()) => {
                assert!(s.status().running);
                s.stop();
            }
            Err(e) => assert!(!s.status().running, "{e}"),
        }
        let _ = input_port_names("Orpheus-test");
        let outs = MidiOutputs::new("Orpheus-test");
        assert!(matches!(
            outs.send(
                "definitely-not-a-port-xyz",
                &MidiOut::ProgramChange {
                    channel: 1,
                    program: 1
                }
            ),
            Err(MidiSendError::PortNotFound(_) | MidiSendError::Unavailable(_))
        ));
        assert!(matches!(
            outs.send(
                "x",
                &MidiOut::ProgramChange {
                    channel: 17,
                    program: 1
                }
            ),
            Err(MidiSendError::Message(_))
        ));
    }
}

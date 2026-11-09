//! MIDI input / output (CTL-20/21/22).
//!
//! Parsing, filtering, routing and output encoding live in [`parse`] (pure, unit-tested).
//! The `midir` glue is thin:
//!
//! * a **scan thread** re-enumerates ports every `rescan_interval` (hot-plug, CTL-22) and
//!   (dis)connects inputs that pass the device filter;
//! * the midir **callback** only parses bytes and `try_send`s a small event into a bounded
//!   queue (no allocation besides an `Arc` clone, no locks, no I/O);
//! * a **worker thread** handles "learn", mapping resolution and command submission.

pub mod parse;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

pub use parse::{MidiEvent, MidiFilter, MidiOut, MidiOutError, MidiRouter, Route, parse};

use sd_model::entities::{ControlSource, MidiMessageKind};
use sd_model::{Command, CommandSource};

use crate::mapping::{LearnSlot, SharedMappings};
use crate::sink::CommandSink;
use crate::surface::{ControlError, ControlSurface, StatusCell, SurfaceStatus};

#[derive(Debug, Clone, PartialEq)]
pub struct MidiConfig {
    /// Client name shown by the OS MIDI subsystem.
    pub client_name: String,
    pub filter: MidiFilter,
    /// Hot-plug re-scan period (CTL-22).
    pub rescan_interval: Duration,
    /// Capacity of the callback → worker queue; excess messages are dropped and counted.
    pub queue_capacity: usize,
}

impl Default for MidiConfig {
    fn default() -> Self {
        Self {
            client_name: "Orpheus".to_owned(),
            filter: MidiFilter::default(),
            rescan_interval: Duration::from_secs(1),
            queue_capacity: 1024,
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
        }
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
        let stop = Arc::clone(&self.stop);
        let sink = Arc::clone(&self.sink);
        let mappings = Arc::clone(&self.mappings);
        let learn = Arc::clone(&self.learn);
        let status = Arc::clone(&self.status);
        let th = std::thread::Builder::new()
            .name("orpheus-midi-worker".into())
            .spawn(move || worker(rx, stop, sink, mappings, learn, status))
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
        let th = std::thread::Builder::new()
            .name("orpheus-midi-scan".into())
            .spawn(move || scanner(cfg, tx, stop, status, devices))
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

fn worker(
    rx: Receiver<Incoming>,
    stop: Arc<AtomicBool>,
    sink: Arc<dyn CommandSink>,
    mappings: Arc<SharedMappings>,
    learn: Arc<LearnSlot>,
    status: Arc<StatusCell>,
) {
    let mut router = MidiRouter::new();
    while !stop.load(Ordering::Relaxed) {
        let Ok(m) = rx.recv_timeout(Duration::from_millis(100)) else {
            continue;
        };
        if m.event.kind != MidiMessageKind::NoteOff
            && learn.offer(&m.event.to_source(Some(&m.device)))
        {
            continue;
        }
        let resolver = mappings.resolver();
        match router.route(&m.event, &m.device, &resolver, mappings.context()) {
            Route::Command(payload) => {
                let lag = m.at.elapsed();
                if lag > Duration::from_millis(10) {
                    tracing::warn!(target: "midi", "MIDI processing latency {lag:?} > 10 ms (CTL-22)");
                }
                match sink.submit(Command::new(CommandSource::Midi, *payload)) {
                    Ok(_) => status.inc_received(),
                    Err(e) => status.error(e.message),
                }
            }
            Route::Ignore => {}
        }
    }
}

fn scanner(
    cfg: MidiConfig,
    tx: Sender<Incoming>,
    stop: Arc<AtomicBool>,
    status: Arc<StatusCell>,
    devices: Arc<Mutex<Vec<String>>>,
) {
    let mut conns: HashMap<String, MidiInputConnection<()>> = HashMap::new();
    let mut failed: HashMap<String, Instant> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        match MidiInput::new(&cfg.client_name) {
            Err(e) => status.error(format!("MIDI subsystem: {e}")),
            Ok(probe) => {
                let ports: Vec<(String, midir::MidiInputPort)> = probe
                    .ports()
                    .into_iter()
                    .filter_map(|p| probe.port_name(&p).ok().map(|n| (n, p)))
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
        self.status.set_running(true);
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.tx = None;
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
        let maps = SharedMappings::new(MappingResolver::new(vec![Mapping {
            id: MappingId::from_raw("go"),
            source: midi_source(MidiMessageKind::NoteOn, Some(1), Some(60)),
            context: MappingContext::Global,
            command: Box::new(CommandPayload::Go),
            extra: Default::default(),
        }]));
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

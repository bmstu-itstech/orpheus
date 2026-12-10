//! OSC over UDP (CTL-10/11/12, Appendix C).
//!
//! * [`translate`] — pure `/sd/v1/…` address → [`sd_model::CommandPayload`];
//! * [`OscSurface`] — UDP listener (default `127.0.0.1:8000`, CTL-03);
//! * [`send_osc`] / [`OscSender`] — outgoing messages for `control` cues (CTL-12).

pub mod send;
pub mod translate;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

pub use rosc::{OscMessage, OscPacket, OscType};
pub use send::{OscSendError, OscSender, osc_arg_from_json, send_osc};
pub use translate::{OscError, translate};

use sd_model::entities::ControlSource;
use sd_model::{Command, CommandSource};

use crate::mapping::{LearnSlot, SharedMappings};
use crate::ratelimit::TokenBucket;
use crate::sink::CommandSink;
use crate::surface::{ControlError, ControlSurface, StatusCell, SurfaceStatus};

/// Largest accepted datagram.
pub const MAX_PACKET_BYTES: usize = 8 * 1024;
/// Bundle nesting limit.
pub const MAX_BUNDLE_DEPTH: usize = 4;
/// Messages processed per datagram (bundles included).
pub const MAX_MESSAGES_PER_PACKET: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub struct OscConfig {
    /// `127.0.0.1` by default (CTL-03). Use [`OscConfig::allow_lan`] to listen on all interfaces.
    pub bind: IpAddr,
    pub port: u16,
    /// Token-bucket rate limit for incoming datagrams.
    pub max_packets_per_sec: f64,
    pub burst: f64,
}

impl Default for OscConfig {
    fn default() -> Self {
        Self {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 8000,
            max_packets_per_sec: 500.0,
            burst: 200.0,
        }
    }
}

impl OscConfig {
    /// Listen on every interface (LAN). The UI must show a warning (CTL-03).
    pub fn allow_lan(mut self) -> Self {
        self.bind = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        self
    }
}

/// Everything the receive loop needs; also used directly by unit tests.
struct Dispatcher {
    sink: Arc<dyn CommandSink>,
    mappings: Arc<SharedMappings>,
    learn: Arc<LearnSlot>,
    status: Arc<StatusCell>,
}

impl Dispatcher {
    fn packet(&self, p: &OscPacket, depth: usize, budget: &mut usize) {
        match p {
            OscPacket::Message(m) => {
                if *budget == 0 {
                    self.status.inc_errors();
                    return;
                }
                *budget -= 1;
                self.message(m);
            }
            OscPacket::Bundle(b) => {
                // Time tags are ignored for now (CTL-13 is P1): contents run immediately.
                if depth >= MAX_BUNDLE_DEPTH {
                    self.status.error("OSC bundle nested too deeply");
                    return;
                }
                for c in &b.content {
                    self.packet(c, depth + 1, budget);
                }
            }
        }
    }

    fn message(&self, m: &OscMessage) {
        if m.addr.len() > translate::MAX_ADDRESS_LEN {
            self.status.error("OSC address is too long");
            return;
        }
        let src = ControlSource::Osc {
            address: m.addr.clone(),
        };
        if self.learn.offer(&src) {
            return;
        }
        let payload = match self.mappings.resolve(&src) {
            Some(p) => p,
            None => match translate(&m.addr, &m.args) {
                Ok(p) => p,
                Err(e) => {
                    tracing::debug!(target: "osc", "rejected: {e}");
                    self.status.error(e.to_string());
                    return;
                }
            },
        };
        match self.sink.submit(Command::new(CommandSource::Osc, payload)) {
            Ok(_) => self.status.inc_received(),
            Err(e) => {
                tracing::debug!(target: "osc", "command failed: {}", e.message);
                self.status.error(format!("{}: {}", m.addr, e.message));
            }
        }
    }

    fn datagram(&self, bytes: &[u8]) {
        if bytes.len() > MAX_PACKET_BYTES {
            self.status
                .error(format!("OSC packet too large ({} bytes)", bytes.len()));
            return;
        }
        match rosc::decoder::decode_udp(bytes) {
            Ok((_, packet)) => {
                let mut budget = MAX_MESSAGES_PER_PACKET;
                self.packet(&packet, 0, &mut budget);
            }
            Err(e) => self.status.error(format!("malformed OSC packet: {e:?}")),
        }
    }
}

/// UDP OSC listener.
pub struct OscSurface {
    config: OscConfig,
    sink: Arc<dyn CommandSink>,
    mappings: Arc<SharedMappings>,
    learn: Arc<LearnSlot>,
    status: Arc<StatusCell>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    local_addr: Option<SocketAddr>,
}

impl std::fmt::Debug for OscSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OscSurface")
            .field("config", &self.config)
            .field("local_addr", &self.local_addr)
            .finish()
    }
}

impl OscSurface {
    pub const ID: &'static str = "osc";

    pub fn new(
        config: OscConfig,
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
            thread: None,
            local_addr: None,
        }
    }

    /// Actual bound address (useful with port 0).
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.local_addr
    }

    /// "Learn": the next incoming address is returned instead of executed (TRG-04).
    pub fn learn(&self) -> crossbeam_channel::Receiver<ControlSource> {
        self.learn.arm()
    }

    fn dispatcher(&self) -> Dispatcher {
        Dispatcher {
            sink: Arc::clone(&self.sink),
            mappings: Arc::clone(&self.mappings),
            learn: Arc::clone(&self.learn),
            status: Arc::clone(&self.status),
        }
    }
}

impl ControlSurface for OscSurface {
    fn id(&self) -> &str {
        Self::ID
    }

    fn start(&mut self) -> Result<(), ControlError> {
        if self.thread.is_some() {
            return Ok(());
        }
        let addr = SocketAddr::new(self.config.bind, self.config.port);
        if !self.config.bind.is_loopback() {
            tracing::warn!(target: "osc", "OSC listens on {addr}: reachable from the network");
        }
        let socket = UdpSocket::bind(addr).map_err(|e| {
            let err = ControlError::open(format!("udp://{addr}"), e);
            self.status.error(err.to_string());
            err
        })?;
        socket
            .set_read_timeout(Some(Duration::from_millis(100)))
            .map_err(|e| ControlError::Io(e.to_string()))?;
        let local = socket
            .local_addr()
            .map_err(|e| ControlError::Io(e.to_string()))?;
        self.local_addr = Some(local);
        self.stop.store(false, Ordering::SeqCst);
        let stop = Arc::clone(&self.stop);
        let d = self.dispatcher();
        let mut bucket = TokenBucket::new(self.config.max_packets_per_sec, self.config.burst);
        let th = std::thread::Builder::new()
            .name("orpheus-osc".into())
            .spawn(move || {
                let mut buf = vec![0u8; 65_536];
                while !stop.load(Ordering::Relaxed) {
                    match socket.recv_from(&mut buf) {
                        Ok((n, _from)) => {
                            if !bucket.try_take() {
                                d.status.inc_errors();
                                continue;
                            }
                            d.datagram(&buf[..n]);
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) => {}
                        // Windows reports ICMP "port unreachable" of earlier sends as errors.
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                        Err(e) => {
                            d.status.error(format!("udp receive: {e}"));
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
            })
            .map_err(|e| ControlError::Io(e.to_string()))?;
        self.thread = Some(th);
        self.status.set_listening(Some(format!("udp://{local}")));
        self.status.set_running(true);
        tracing::info!(target: "osc", "listening on udp://{local}");
        Ok(())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.status.set_running(false);
        self.status.set_listening(None);
        self.local_addr = None;
    }

    fn status(&self) -> SurfaceStatus {
        self.status.snapshot(Self::ID)
    }
}

impl Drop for OscSurface {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{MappingResolver, PRESENTER_TARGET};
    use crate::sink::RecordingSink;
    use sd_model::entities::{Mapping, MappingContext};
    use sd_model::ids::MappingId;
    use sd_model::{CommandError, CommandPayload};

    fn encode(addr: &str, args: Vec<OscType>) -> Vec<u8> {
        rosc::encoder::encode(&OscPacket::Message(OscMessage {
            addr: addr.into(),
            args,
        }))
        .unwrap()
    }

    fn dispatcher(sink: Arc<RecordingSink>, mappings: Vec<Mapping>) -> Dispatcher {
        Dispatcher {
            sink,
            mappings: SharedMappings::new(MappingResolver::new(mappings)),
            learn: Arc::new(LearnSlot::default()),
            status: Arc::new(StatusCell::default()),
        }
    }

    #[test]
    fn ctl_10_datagram_to_command_with_osc_source() {
        let sink = RecordingSink::new();
        let d = dispatcher(sink.clone(), vec![]);
        d.datagram(&encode("/sd/v1/bus/music/gain", vec![OscType::Float(-6.0)]));
        let c = &sink.commands()[0];
        assert_eq!(c.source, CommandSource::Osc);
        assert_eq!(
            c.payload,
            CommandPayload::BusGain {
                target: "music".into(),
                db: -6.0,
                ramp_us: None
            }
        );
        assert_eq!(d.status.snapshot("osc").received, 1);
    }

    #[test]
    fn ctl_10_unknown_and_garbage_count_errors() {
        let sink = RecordingSink::new();
        let d = dispatcher(sink.clone(), vec![]);
        d.datagram(&encode("/nope", vec![]));
        d.datagram(b"\x00\x01garbage");
        d.datagram(&vec![0u8; MAX_PACKET_BYTES + 1]);
        let s = d.status.snapshot("osc");
        assert_eq!(s.errors, 3);
        assert!(sink.commands().is_empty());
    }

    #[test]
    fn mapping_table_addresses_take_precedence() {
        let sink = RecordingSink::new();
        let m = Mapping {
            id: MappingId::from_raw("m"),
            source: ControlSource::Osc {
                address: "/myshow/next-slide".into(),
            },
            context: MappingContext::Global,
            command: Box::new(CommandPayload::DocNext {
                target: PRESENTER_TARGET.into(),
            }),
            name: String::new(),
            mode: Default::default(),
            value: None,
            extra: Default::default(),
        };
        let d = dispatcher(sink.clone(), vec![m]);
        d.datagram(&encode("/myshow/next-slide", vec![]));
        assert!(matches!(
            sink.commands()[0].payload,
            CommandPayload::DocNext { .. }
        ));
    }

    #[test]
    fn bundles_are_flattened_with_limits() {
        let sink = RecordingSink::new();
        let d = dispatcher(sink.clone(), vec![]);
        let msg = || {
            OscPacket::Message(OscMessage {
                addr: "/sd/v1/transport/go".into(),
                args: vec![],
            })
        };
        let tt = rosc::OscTime {
            seconds: 0,
            fractional: 1,
        };
        let bundle = OscPacket::Bundle(rosc::OscBundle {
            timetag: tt,
            content: vec![msg(), msg()],
        });
        d.datagram(&rosc::encoder::encode(&bundle).unwrap());
        assert_eq!(sink.commands().len(), 2);
        // Too many messages in one packet: the rest is dropped.
        sink.clear();
        let big = OscPacket::Bundle(rosc::OscBundle {
            timetag: tt,
            content: (0..MAX_MESSAGES_PER_PACKET + 5).map(|_| msg()).collect(),
        });
        let bytes = rosc::encoder::encode(&big).unwrap();
        if bytes.len() <= MAX_PACKET_BYTES {
            d.datagram(&bytes);
            assert_eq!(sink.commands().len(), MAX_MESSAGES_PER_PACKET);
        }
    }

    #[test]
    fn command_errors_are_reported_in_status() {
        let sink = Arc::new(RecordingSink::with_responder(|_| {
            Err(CommandError::forbidden_in_show("x"))
        }));
        let d = Dispatcher {
            sink,
            mappings: Arc::new(SharedMappings::default()),
            learn: Arc::new(LearnSlot::default()),
            status: Arc::new(StatusCell::default()),
        };
        d.datagram(&encode("/sd/v1/transport/go", vec![]));
        let s = d.status.snapshot("osc");
        assert_eq!(s.errors, 1);
        assert!(s.last_error.unwrap_or_default().contains("Show mode"));
    }

    #[test]
    fn ctl_03_ctl_04_udp_roundtrip_on_loopback() {
        let sink = RecordingSink::new();
        let rx = sink.watch();
        let cfg = OscConfig {
            port: 0,
            ..OscConfig::default()
        };
        assert!(cfg.bind.is_loopback(), "CTL-03: loopback by default");
        let mut s = OscSurface::new(cfg, sink.clone(), Arc::new(SharedMappings::default()));
        if let Err(e) = s.start() {
            if e.to_string().contains("Operation not permitted") {
                eprintln!(
                    "skipping ctl_03_ctl_04_udp_roundtrip_on_loopback: UDP not permitted in sandbox: {e}"
                );
                return;
            }
            panic!("start failed: {e}");
        }
        let addr = s.local_addr().unwrap();
        assert!(
            s.status()
                .listening
                .unwrap()
                .starts_with("udp://127.0.0.1:")
        );
        // learn first
        let learn = s.learn();
        if let Err(e) = send_osc(&addr.to_string(), "/learn/me", vec![]) {
            if e.to_string().contains("Operation not permitted") {
                eprintln!("skipping send_osc in sandbox: {e}");
                return;
            }
            panic!("send failed: {e}");
        }
        let learned = learn.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            learned,
            ControlSource::Osc {
                address: "/learn/me".into()
            }
        );
        send_osc(&addr.to_string(), "/sd/v1/cue/12/start", vec![]).unwrap();
        let cmd = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            cmd.payload,
            CommandPayload::CueStart {
                cue: sd_model::CueRef::number("12")
            }
        );
        // port busy → error reported (CTL-04)
        let mut s2 = OscSurface::new(
            OscConfig {
                port: addr.port(),
                ..OscConfig::default()
            },
            sink.clone(),
            Arc::new(SharedMappings::default()),
        );
        assert!(matches!(s2.start(), Err(ControlError::Open { .. })));
        assert!(s2.status().last_error.is_some());
        s.stop();
        assert!(!s.status().running);
    }
}

//! Device supervisor (AUD-62, §8.7): a non-RT thread that opens the output stream, watches
//! its health (cpal error callback + periodic re-enumeration), falls back to the default
//! device or to the silent null driver, and reconnects when the chosen device returns.

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use sd_core::engines::AudioEvent;
use sd_model::event::DeviceStatus;
use sd_model::ids::OutputId;

use crate::backend::{AudioBackend, NullBackend, StreamHandle, StreamHealth, StreamRequest};
use crate::error::AudioError;
use crate::rt::RtCallback;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceTarget {
    pub output: Option<OutputId>,
    pub request: StreamRequest,
    pub fallback: bool,
}

#[derive(Debug)]
enum Msg {
    Target(DeviceTarget),
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preferred,
    Fallback,
    Silent,
}

const TICK: Duration = Duration::from_millis(200);
const PROBE_EVERY: Duration = Duration::from_secs(1);

struct State {
    backend: Box<dyn AudioBackend>,
    null: NullBackend,
    cb: RtCallback,
    events: Sender<AudioEvent>,
    target: DeviceTarget,
    current: Option<Box<dyn StreamHandle>>,
    mode: Mode,
    last_probe: Instant,
}

impl State {
    fn emit(&self, status: DeviceStatus, message: String) {
        let _ = self.events.send(AudioEvent::Device {
            output: self.target.output.clone(),
            status,
            message,
        });
    }

    fn try_preferred(&mut self) -> Result<(), AudioError> {
        self.current = None; // close before reopening (one driver at a time)
        let s = self.backend.open(&self.target.request, self.cb.clone())?;
        let i = s.info();
        let engine_rate = self.target.request.sample_rate;
        let msg = if i.sample_rate == engine_rate {
            format!("audio output: {} @ {} Hz", i.device_name, i.sample_rate)
        } else {
            format!(
                "audio output: {} @ {} Hz (converted from {engine_rate} Hz)",
                i.device_name, i.sample_rate
            )
        };
        self.current = Some(s);
        self.mode = Mode::Preferred;
        self.emit(DeviceStatus::Ok, msg);
        Ok(())
    }

    fn degrade(&mut self) {
        self.current = None;
        if self.target.fallback && self.target.request.device.is_some() {
            let req = StreamRequest {
                device: None,
                ..self.target.request.clone()
            };
            if let Ok(s) = self.backend.open(&req, self.cb.clone()) {
                let name = s.info().device_name.clone();
                self.current = Some(s);
                self.mode = Mode::Fallback;
                self.emit(
                    DeviceStatus::Fallback,
                    format!("fallback to default device: {name}"),
                );
                return;
            }
        }
        // Silence with a live clock: voices keep progressing (§8.7 "безмолвие").
        match self.null.open(&self.target.request, self.cb.clone()) {
            Ok(s) => self.current = Some(s),
            Err(e) => self.emit(DeviceStatus::Error, e.to_string()),
        }
        self.mode = Mode::Silent;
    }

    fn reopen(&mut self) {
        if let Err(e) = self.try_preferred() {
            let present = self
                .target
                .request
                .device
                .as_deref()
                .is_none_or(|d| self.backend.is_present(d));
            let status = if present {
                DeviceStatus::Error
            } else {
                DeviceStatus::Missing
            };
            self.emit(status, e.to_string());
            self.degrade();
        }
    }

    fn check(&mut self) {
        if let Some(StreamHealth::Failed(msg)) = self.current.as_ref().map(|c| c.health()) {
            self.emit(DeviceStatus::Missing, msg);
            self.degrade();
            return;
        }
        if self.last_probe.elapsed() < PROBE_EVERY {
            return;
        }
        self.last_probe = Instant::now();
        let wanted = self.target.request.device.clone();
        match (self.mode, wanted) {
            (Mode::Preferred, Some(d)) if !self.backend.is_present(&d) => {
                self.emit(DeviceStatus::Missing, format!("device disappeared: {d}"));
                self.degrade();
            }
            (Mode::Preferred, _) => {}
            (_, wanted) => {
                let back = wanted.as_deref().is_none_or(|d| self.backend.is_present(d));
                if back && self.try_preferred().is_err() {
                    self.degrade_quiet();
                }
            }
        }
    }

    /// Re-establish the degraded mode after a failed reconnect attempt, without new alerts.
    fn degrade_quiet(&mut self) {
        let events = self.events.clone();
        let (tx, _rx) = crossbeam_channel::unbounded();
        self.events = tx;
        self.degrade();
        self.events = events;
    }
}

fn run(mut st: State, rx: Receiver<Msg>) {
    st.reopen();
    loop {
        match rx.recv_timeout(TICK) {
            Ok(Msg::Target(t)) => {
                if t != st.target {
                    st.target = t;
                    st.reopen();
                }
            }
            Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        st.check();
    }
    st.current = None;
}

#[derive(Debug)]
pub(crate) struct Supervisor {
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
}

impl Supervisor {
    pub fn spawn(
        backend: Box<dyn AudioBackend>,
        cb: RtCallback,
        events: Sender<AudioEvent>,
        target: DeviceTarget,
    ) -> Result<Self, AudioError> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let st = State {
            backend,
            null: NullBackend::new(),
            cb,
            events,
            target,
            current: None,
            mode: Mode::Silent,
            last_probe: Instant::now(),
        };
        let handle = std::thread::Builder::new()
            .name("sd-audio-supervisor".into())
            .spawn(move || run(st, rx))
            .map_err(|e| AudioError::Device(format!("cannot spawn device supervisor: {e}")))?;
        Ok(Self {
            tx,
            handle: Some(handle),
        })
    }

    pub fn set_target(&self, t: DeviceTarget) {
        let _ = self.tx.send(Msg::Target(t));
    }
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::backend::{DeviceInfo, OpenedStream};

    /// A fake device that can be "unplugged".
    struct FakeBackend {
        present: Arc<AtomicBool>,
    }
    struct FakeStream {
        info: OpenedStream,
        present: Arc<AtomicBool>,
    }
    impl StreamHandle for FakeStream {
        fn info(&self) -> &OpenedStream {
            &self.info
        }
        fn health(&self) -> StreamHealth {
            if self.present.load(Ordering::SeqCst) {
                StreamHealth::Ok
            } else {
                StreamHealth::Failed("unplugged".into())
            }
        }
    }
    impl AudioBackend for FakeBackend {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn devices(&self) -> Result<Vec<DeviceInfo>, AudioError> {
            Ok(if self.present.load(Ordering::SeqCst) {
                vec![DeviceInfo {
                    id: "card".into(),
                    name: "Card".into(),
                    is_default: false,
                    max_channels: 2,
                    sample_rates: vec![(48_000, 48_000)],
                    buffer_range: None,
                }]
            } else {
                vec![]
            })
        }
        fn open(
            &mut self,
            req: &StreamRequest,
            _cb: RtCallback,
        ) -> Result<Box<dyn StreamHandle>, AudioError> {
            if req.device.is_none() || !self.present.load(Ordering::SeqCst) {
                return Err(AudioError::Device("gone".into()));
            }
            Ok(Box::new(FakeStream {
                info: OpenedStream {
                    device_id: "card".into(),
                    device_name: "Card".into(),
                    sample_rate: 48_000,
                    channels: 2,
                    buffer_frames: Some(512),
                },
                present: Arc::clone(&self.present),
            }))
        }
    }

    fn statuses(rx: &Receiver<AudioEvent>, wait: Duration) -> Vec<DeviceStatus> {
        let deadline = Instant::now() + wait;
        let mut v = Vec::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(AudioEvent::Device { status, .. }) => v.push(status),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        v
    }

    #[test]
    fn aud_62_unplug_goes_silent_then_reconnects() {
        let present = Arc::new(AtomicBool::new(true));
        let (cb, _parts) = crate::engine::tests_support::callback();
        let (tx, rx) = crossbeam_channel::unbounded();
        let target = DeviceTarget {
            output: None,
            request: StreamRequest {
                device: Some("card".into()),
                sample_rate: 48_000,
                buffer_frames: 512,
                first_channel: 0,
            },
            fallback: true,
        };
        let sup = Supervisor::spawn(
            Box::new(FakeBackend {
                present: Arc::clone(&present),
            }),
            cb,
            tx,
            target,
        )
        .unwrap();
        assert_eq!(
            statuses(&rx, Duration::from_millis(300)),
            vec![DeviceStatus::Ok]
        );
        present.store(false, Ordering::SeqCst);
        // default device unavailable in the fake → silent null driver after the Missing alert
        assert_eq!(
            statuses(&rx, Duration::from_millis(600)),
            vec![DeviceStatus::Missing]
        );
        present.store(true, Ordering::SeqCst);
        assert_eq!(
            statuses(&rx, Duration::from_millis(1600)),
            vec![DeviceStatus::Ok]
        );
        drop(sup);
    }
}

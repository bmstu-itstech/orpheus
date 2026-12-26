//! Control side of the engine: implements [`AudioEngine`]. All calls are non-blocking
//! (ARC-12): heavy work is queued to IO threads, RT changes go through SPSC queues.

mod buses;
mod offline;
mod supervisor;
mod voices;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crossbeam_channel::Receiver;
use rtrb::{Consumer, Producer, RingBuffer};
use sd_core::engines::{AudioEngine, AudioEvent, EngineError, Ramp, VoiceId, VoiceSpec};
use sd_core::telemetry::TelemetryHub;
use sd_model::TimeUs;
use sd_model::command::TestSignal;
use sd_model::entities::{Buses, OutputKind, Outputs};
use sd_model::event::DeviceStatus;
use sd_model::ids::BusId;

pub use offline::OfflineAudioEngine;

use self::buses::{BusTable, bus_gain};
use self::supervisor::{DeviceTarget, Supervisor};
use self::voices::{PreloadEntry, VoiceEntry};
use crate::backend::{AudioBackend, CpalBackend, DeviceInfo, StreamRequest};
use crate::config::AudioConfig;
use crate::error::AudioError;
use crate::io::{IoPool, IoReply, PreloadKey};
use crate::meter::MeterService;
use crate::rt::{Cmd, EngineShared, Garbage, Mixer, RtCallback, RtEvent};

const QUEUE_CAPACITY: usize = 4096;
/// Maximum CLK-04 compensation delay on an output path.
const MAX_OUTPUT_DELAY_MS: f32 = 2000.0;

/// The audio engine (AUD-*). Build with [`Engine::with_cpal`] for real devices,
/// [`Engine::with_backend`] for a custom [`AudioBackend`], or use [`OfflineAudioEngine`].
#[derive(Debug)]
pub struct Engine {
    cfg: AudioConfig,
    callback: RtCallback,
    shared: Arc<EngineShared>,
    cmd_tx: Producer<Cmd>,
    evt_rx: Consumer<RtEvent>,
    garbage_rx: Consumer<Garbage>,
    io: IoPool,
    meters: MeterService,
    buses: BusTable,
    last_buses: Buses,
    voices: HashMap<VoiceId, VoiceEntry>,
    deferred_seeks: HashMap<VoiceId, TimeUs>,
    preloads: HashMap<PreloadKey, PreloadEntry>,
    next_id: u64,
    seq: u64,
    events: Vec<AudioEvent>,
    device_rx: Option<Receiver<AudioEvent>>,
    supervisor: Option<Supervisor>,
    last_xruns: u64,
    output_delay_frames: usize,
}

struct Core {
    callback: RtCallback,
    cmd_tx: Producer<Cmd>,
    evt_rx: Consumer<RtEvent>,
    garbage_rx: Consumer<Garbage>,
    buses: BusTable,
    meters: MeterService,
    io: IoPool,
}

fn build_core(cfg: &AudioConfig, telemetry: Arc<TelemetryHub>) -> Result<Core, AudioError> {
    let shared = EngineShared::new(cfg.sample_rate, cfg.meters_enabled);
    let (cmd_tx, cmd_rx) = RingBuffer::new(QUEUE_CAPACITY);
    let (evt_tx, evt_rx) = RingBuffer::new(QUEUE_CAPACITY);
    let (garbage_tx, garbage_rx) = RingBuffer::new(QUEUE_CAPACITY);
    let mut buses = BusTable::default();
    let (graph, meter_buses) = buses.build(&Buses::default_set(), cfg.sample_rate, 0)?;
    let mut mixer = Mixer::new(
        Box::new(graph),
        cfg.max_voices + cfg.steal_headroom,
        cmd_rx,
        evt_tx,
        garbage_tx,
        Arc::clone(&shared),
        cfg.frames(cfg.param_ramp).max(1),
    );
    let (tap, samples) = crate::spectrum::channel(Arc::clone(&telemetry.spectrum_visible));
    mixer.set_spectrum_tap(tap);
    let meters = MeterService::new(telemetry, Arc::clone(&shared), cfg.meter_rate_hz, samples)?;
    meters.set_buses(meter_buses);
    let io = IoPool::new(
        cfg.io_threads,
        cfg.sample_rate,
        cfg.secs_to_frames(cfg.prime_seconds),
    )?;
    Ok(Core {
        callback: RtCallback::new(mixer),
        cmd_tx,
        evt_rx,
        garbage_rx,
        buses,
        meters,
        io,
    })
}

impl Engine {
    fn from_core(cfg: AudioConfig, core: Core) -> Self {
        let shared = Arc::clone(core.callback.shared());
        Self {
            cfg,
            callback: core.callback,
            shared,
            cmd_tx: core.cmd_tx,
            evt_rx: core.evt_rx,
            garbage_rx: core.garbage_rx,
            io: core.io,
            meters: core.meters,
            buses: core.buses,
            last_buses: Buses::default_set(),
            voices: HashMap::new(),
            deferred_seeks: HashMap::new(),
            preloads: HashMap::new(),
            next_id: 1,
            seq: 0,
            events: Vec::new(),
            device_rx: None,
            supervisor: None,
            last_xruns: 0,
            output_delay_frames: 0,
        }
    }

    /// Engine on real hardware through `cpal` (default device unless `cfg.device` is set).
    pub fn with_cpal(cfg: AudioConfig, telemetry: Arc<TelemetryHub>) -> Result<Self, AudioError> {
        Self::with_backend(cfg, Box::new(CpalBackend::new()), telemetry)
    }

    /// Engine driven by any [`AudioBackend`]; a supervisor thread owns the backend.
    pub fn with_backend(
        cfg: AudioConfig,
        backend: Box<dyn AudioBackend>,
        telemetry: Arc<TelemetryHub>,
    ) -> Result<Self, AudioError> {
        let cfg = cfg.validated()?;
        let core = build_core(&cfg, telemetry)?;
        let mut e = Self::from_core(cfg, core);
        let (tx, rx) = crossbeam_channel::unbounded();
        let target = e.device_target(None, e.cfg.device.clone(), e.cfg.fallback_to_default, 0);
        e.supervisor = Some(Supervisor::spawn(backend, e.callback.clone(), tx, target)?);
        e.device_rx = Some(rx);
        Ok(e)
    }

    /// Engine without any driver; the caller renders through the returned callback.
    pub(crate) fn detached(
        cfg: AudioConfig,
        telemetry: Arc<TelemetryHub>,
    ) -> Result<Self, AudioError> {
        let cfg = cfg.validated()?;
        let core = build_core(&cfg, telemetry)?;
        Ok(Self::from_core(cfg, core))
    }

    /// Enumerate output devices of the system (AUD-60). Blocking-free but may take a few ms.
    pub fn list_devices() -> Result<Vec<DeviceInfo>, AudioError> {
        CpalBackend::new().devices()
    }

    pub fn config(&self) -> &AudioConfig {
        &self.cfg
    }

    pub fn sample_rate(&self) -> u32 {
        self.cfg.sample_rate
    }

    /// Turn meter computation on/off (AUD-55).
    pub fn set_meters_enabled(&self, on: bool) {
        self.shared.meters_enabled.store(on, Ordering::Relaxed);
    }

    /// Buffer underruns of voice ring buffers since start (diagnostics).
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Device xruns reported by the backend.
    pub fn xruns(&self) -> u64 {
        self.shared.xruns.load(Ordering::Relaxed)
    }

    /// Current CLK-04 compensation delay on the master output, in frames.
    pub fn output_delay_frames(&self) -> usize {
        self.output_delay_frames
    }

    pub(crate) fn callback(&self) -> &RtCallback {
        &self.callback
    }

    fn device_target(
        &self,
        output: Option<sd_model::ids::OutputId>,
        device: Option<String>,
        fallback: bool,
        first_channel: u16,
    ) -> DeviceTarget {
        DeviceTarget {
            output,
            request: StreamRequest {
                device,
                sample_rate: self.cfg.sample_rate,
                buffer_frames: self.cfg.buffer_frames,
                first_channel,
            },
            fallback,
        }
    }

    fn send(&mut self, cmd: Cmd) -> Result<(), AudioError> {
        self.cmd_tx
            .push(cmd)
            .map_err(|_| AudioError::QueueFull("RT command queue"))
    }

    /// Drain all queues: garbage, IO replies, RT events, device events, counters.
    fn maintain(&mut self) {
        while let Ok(g) = self.garbage_rx.pop() {
            drop(g);
        }
        while let Some(r) = self.io.try_reply() {
            self.on_io_reply(r);
        }
        while let Ok(ev) = self.evt_rx.pop() {
            self.on_rt_event(ev);
        }
        if let Some(rx) = &self.device_rx {
            self.events.extend(rx.try_iter());
        }
        let x = self.shared.xruns.load(Ordering::Relaxed);
        if x != self.last_xruns {
            self.last_xruns = x;
            self.events.push(AudioEvent::Xrun { count: x });
        }
        if self.shared.panicked.load(Ordering::Acquire) {
            self.recover_from_panic();
        }
        while !self.cmd_tx.is_full() {
            let Some((&id, &pos)) = self.deferred_seeks.iter().next() else {
                break;
            };
            self.deferred_seeks.remove(&id);
            self.seek_impl(id, pos);
        }
    }

    fn on_io_reply(&mut self, r: IoReply) {
        match r {
            IoReply::Failed { id, error } => {
                if let Some(v) = self.voices.get_mut(&id) {
                    if !v.failed && v.source.failed.load(Ordering::Acquire) {
                        v.failed = true;
                        self.events
                            .push(AudioEvent::VoiceFailed(id, error.to_string()));
                    }
                }
            }
            IoReply::Preloaded { key, result } => self.on_preloaded(key, result),
        }
    }

    fn on_rt_event(&mut self, ev: RtEvent) {
        let (id, msg) = match ev {
            RtEvent::Finished(id) => (id, None),
            RtEvent::Failed(id) => (id, Some("audio source failed")),
            RtEvent::Rejected(id) => (id, Some("no free voice slot")),
        };
        self.io.remove(id);
        if let Some(v) = self.voices.remove(&id) {
            match msg {
                None => self.events.push(AudioEvent::VoiceFinished(id)),
                Some(m) if !v.failed => self.events.push(AudioEvent::VoiceFailed(id, m.into())),
                Some(_) => {}
            }
        }
    }

    /// RT-05: the render callback panicked. Reset the mixer, fail all voices, raise an alert.
    fn recover_from_panic(&mut self) {
        let delay = self.output_delay_frames;
        let built = self
            .buses
            .build(&self.last_buses, self.cfg.sample_rate, delay);
        let Ok((graph, _)) = built else { return };
        let dropped = self
            .callback
            .with_mixer(|m| m.reset_after_panic(Box::new(graph)));
        tracing::warn!(voices = dropped, "audio mixer reset after RT panic");
        for (id, v) in self.voices.drain() {
            v.shared.finished.store(true, Ordering::Release);
            self.io.remove(id);
            if !v.failed {
                self.events.push(AudioEvent::VoiceFailed(
                    id,
                    "audio engine reset after an internal error".into(),
                ));
            }
        }
        self.shared.panicked.store(false, Ordering::Release);
        self.events.push(AudioEvent::Device {
            output: None,
            status: DeviceStatus::Error,
            message: "audio render panicked: output was muted and the mixer reset (RT-05)".into(),
        });
    }

    fn configure_impl(&mut self, buses: &Buses, outputs: &Outputs) -> Result<(), AudioError> {
        self.maintain();
        let buses = if buses.buses.is_empty() {
            Buses::default_set()
        } else {
            buses.clone()
        };
        let master = buses
            .master()
            .ok_or_else(|| AudioError::Config("no master bus".into()))?;
        let routed = master
            .route
            .as_ref()
            .map(|r| (r.output.clone(), r.first_channel));
        let output = match &routed {
            Some((id, _)) => outputs.outputs.iter().find(|o| &o.id == id),
            None => outputs
                .outputs
                .iter()
                .find(|o| o.kind == OutputKind::Audio && o.enabled),
        };
        let latency_ms = output
            .map_or(0.0, |o| o.latency_ms)
            .clamp(0.0, MAX_OUTPUT_DELAY_MS);
        let delay =
            (f64::from(latency_ms) * f64::from(self.cfg.sample_rate) / 1000.0).round() as usize;
        let (graph, meter_buses) = self.buses.build(&buses, self.cfg.sample_rate, delay)?;
        self.send(Cmd::SetGraph(Box::new(graph)))?;
        self.meters.set_buses(meter_buses);
        self.output_delay_frames = delay;
        self.last_buses = buses;
        if let Some(sup) = &self.supervisor {
            let (device, fallback) = match output {
                Some(o) if !o.device_id.is_empty() => {
                    (Some(o.device_id.clone()), o.fallback_to_default)
                }
                Some(o) => (
                    self.cfg.device.clone(),
                    o.fallback_to_default || self.cfg.fallback_to_default,
                ),
                None => (self.cfg.device.clone(), self.cfg.fallback_to_default),
            };
            let first = routed.map_or(0, |r| r.1);
            sup.set_target(self.device_target(
                output.map(|o| o.id.clone()),
                device,
                fallback,
                first,
            ));
        }
        Ok(())
    }

    fn ramp_frames(&self, r: Ramp, min: TimeUs) -> u32 {
        self.cfg.frames(r.duration.max(min))
    }
}

impl AudioEngine for Engine {
    fn configure(&mut self, buses: &Buses, outputs: &Outputs) -> Result<(), EngineError> {
        self.configure_impl(buses, outputs).map_err(Into::into)
    }

    fn preload(&mut self, spec: &VoiceSpec) -> Result<(), EngineError> {
        self.maintain();
        self.preload_impl(spec).map_err(Into::into)
    }

    fn unload(&mut self, path: &Path) {
        self.preloads.retain(|k, _| k.path != path);
    }

    fn start(&mut self, spec: VoiceSpec) -> Result<VoiceId, EngineError> {
        self.maintain();
        self.start_impl(spec).map_err(Into::into)
    }

    fn stop(&mut self, voice: VoiceId, fade: Ramp) {
        self.voice_cmd(voice, |e, id| {
            let frames = e.ramp_frames(fade, e.cfg.micro_fade);
            Cmd::Stop {
                id,
                frames,
                curve: fade.curve,
            }
        });
    }

    fn pause(&mut self, voice: VoiceId, fade: Ramp) {
        self.voice_cmd(voice, |e, id| {
            let frames = e.ramp_frames(fade, e.cfg.micro_fade);
            Cmd::Pause {
                id,
                frames,
                curve: fade.curve,
            }
        });
    }

    fn resume(&mut self, voice: VoiceId, fade: Ramp) {
        self.voice_cmd(voice, |e, id| {
            let frames = e.ramp_frames(fade, e.cfg.micro_fade);
            Cmd::Resume {
                id,
                frames,
                curve: fade.curve,
            }
        });
    }

    fn seek(&mut self, voice: VoiceId, position: TimeUs) {
        self.deferred_seeks.remove(&voice);
        self.maintain();
        self.seek_impl(voice, position);
    }

    fn set_voice_gain(&mut self, voice: VoiceId, gain_db: f32, ramp: Ramp) {
        self.voice_cmd(voice, |e, id| {
            let frames = e.ramp_frames(ramp, e.cfg.param_ramp);
            Cmd::VoiceGain {
                id,
                gain: crate::dsp::db_to_lin(gain_db),
                frames,
                curve: ramp.curve,
            }
        });
    }

    fn set_bus_gain(&mut self, bus: &BusId, gain_db: f32, ramp: Ramp) {
        if let Some(slot) = self.buses.slot_of(bus) {
            let frames = self.ramp_frames(ramp, self.cfg.param_ramp);
            let _ = self.send(Cmd::BusGain {
                slot,
                gain: bus_gain(gain_db),
                frames,
                curve: ramp.curve,
            });
        }
    }

    fn set_bus_mute(&mut self, bus: &BusId, mute: bool) {
        if let Some(slot) = self.buses.set_mute(bus, mute) {
            let _ = self.send(Cmd::BusMute { slot, mute });
        }
    }

    fn set_bus_solo(&mut self, bus: &BusId, solo: bool) {
        if self.buses.set_solo(bus, solo) {
            for (slot, muted) in self.buses.solo_mutes() {
                let _ = self.send(Cmd::BusSoloMute { slot, muted });
            }
        }
    }

    fn test_signal(&mut self, bus: &BusId, signal: Option<TestSignal>) {
        if let Some(slot) = self.buses.slot_of(bus) {
            let _ = self.send(Cmd::BusTest { slot, signal });
        }
    }

    fn position(&self, voice: VoiceId) -> Option<TimeUs> {
        let v = self.voices.get(&voice)?;
        let frames = v.shared.position.load(Ordering::Relaxed);
        Some(TimeUs::from_samples(frames, self.cfg.sample_rate))
    }

    fn duration(&self, voice: VoiceId) -> Option<TimeUs> {
        let d = self
            .voices
            .get(&voice)?
            .shared
            .duration_us
            .load(Ordering::Relaxed);
        (d >= 0).then_some(TimeUs(d))
    }

    fn position_pending(&self, voice: VoiceId) -> bool {
        self.deferred_seeks.contains_key(&voice)
            || self
                .voices
                .get(&voice)
                .is_some_and(|v| !v.source.position_published.load(Ordering::Acquire))
    }

    fn is_alive(&self, voice: VoiceId) -> bool {
        self.voices
            .get(&voice)
            .is_some_and(|v| !v.shared.finished.load(Ordering::Acquire))
    }

    fn poll(&mut self) -> Vec<AudioEvent> {
        self.maintain();
        std::mem::take(&mut self.events)
    }

    fn clock(&self) -> TimeUs {
        TimeUs::from_samples(
            self.shared.frames.load(Ordering::Acquire),
            self.cfg.sample_rate,
        )
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    /// A standalone RT callback (for backend/supervisor tests).
    pub fn callback() -> (RtCallback, Engine) {
        let e = Engine::detached(AudioConfig::default(), TelemetryHub::new()).unwrap();
        (e.callback.clone(), e)
    }
}

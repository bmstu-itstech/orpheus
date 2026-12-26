//! Offline rendering (§19.1 "Аудио, офлайн-рендер"): the same mixer graph and voice code as
//! the live engine, driven by the caller instead of a device. Used by tests and by
//! `sd-cli render-audio`.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use sd_core::engines::{AudioEngine, AudioEvent, EngineError, Ramp, VoiceId, VoiceSpec};
use sd_core::telemetry::TelemetryHub;
use sd_model::TimeUs;
use sd_model::command::TestSignal;
use sd_model::entities::{Buses, Outputs};
use sd_model::ids::BusId;

use super::Engine;
use crate::config::AudioConfig;
use crate::error::AudioError;

/// How long rendering may wait for IO before rendering an underrun.
const IO_WAIT_LIMIT: Duration = Duration::from_secs(10);

/// An [`AudioEngine`] whose clock only advances when you call [`OfflineAudioEngine::render`].
/// Rendering waits for the IO threads ("freewheel"), so results are deterministic.
#[derive(Debug)]
pub struct OfflineAudioEngine {
    engine: Engine,
}

impl OfflineAudioEngine {
    pub fn new(cfg: AudioConfig, telemetry: Arc<TelemetryHub>) -> Result<Self, AudioError> {
        Ok(Self {
            engine: Engine::detached(cfg, telemetry)?,
        })
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    pub fn sample_rate(&self) -> u32 {
        self.engine.sample_rate()
    }

    /// Block until every live voice has `frames` buffered (or its stream ended).
    pub fn wait_for_io(&mut self, frames: usize) {
        let deadline = Instant::now() + IO_WAIT_LIMIT;
        let cap = self.engine.cfg.secs_to_frames(self.engine.cfg.ring_seconds) / 2;
        let need = (frames as u64).min(cap);
        for v in self.engine.voices.values() {
            let s = &v.source;
            while (s.buffered() < need || !s.primed.load(Ordering::Acquire))
                && !s.eof.load(Ordering::Acquire)
                && !s.failed.load(Ordering::Acquire)
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_micros(200));
            }
        }
    }

    /// The RT callback driving this engine (for custom drivers, e.g. a [`crate::backend::RateAdapter`]).
    pub fn rt_callback(&self) -> crate::rt::RtCallback {
        self.engine.callback().clone()
    }

    /// The raw RT path: render one block of interleaved stereo exactly as a device callback
    /// would. No waiting, no allocation.
    pub fn process_block(&self, out: &mut [f32]) {
        self.engine.callback().process(out);
    }

    /// Render into `out` (interleaved stereo) in device-sized blocks, waiting for IO.
    pub fn render_into(&mut self, out: &mut [f32]) {
        let block = self.engine.cfg.buffer_frames as usize * 2;
        for chunk in out.chunks_mut(block) {
            self.engine.maintain();
            self.wait_for_io(chunk.len() / 2);
            self.process_block(chunk);
        }
        self.engine.maintain();
    }

    /// Render `frames` frames of interleaved stereo.
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        self.render_into(&mut out);
        out
    }

    /// Wait (in wall time, without rendering) until all pending preloads completed.
    pub fn wait_preloads(&mut self, timeout: Duration) -> Vec<AudioEvent> {
        let deadline = Instant::now() + timeout;
        let mut events = Vec::new();
        loop {
            events.extend(self.engine.poll());
            let loading = self
                .engine
                .preloads
                .values()
                .any(|p| matches!(p, super::voices::PreloadEntry::Loading));
            if !loading || Instant::now() >= deadline {
                return events;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl AudioEngine for OfflineAudioEngine {
    fn configure(&mut self, buses: &Buses, outputs: &Outputs) -> Result<(), EngineError> {
        self.engine.configure(buses, outputs)
    }
    fn preload(&mut self, spec: &VoiceSpec) -> Result<(), EngineError> {
        self.engine.preload(spec)
    }
    fn unload(&mut self, path: &std::path::Path) {
        self.engine.unload(path)
    }
    fn start(&mut self, spec: VoiceSpec) -> Result<VoiceId, EngineError> {
        self.engine.start(spec)
    }
    fn stop(&mut self, voice: VoiceId, fade: Ramp) {
        self.engine.stop(voice, fade)
    }
    fn pause(&mut self, voice: VoiceId, fade: Ramp) {
        self.engine.pause(voice, fade)
    }
    fn resume(&mut self, voice: VoiceId, fade: Ramp) {
        self.engine.resume(voice, fade)
    }
    fn seek(&mut self, voice: VoiceId, position: TimeUs) {
        self.engine.seek(voice, position)
    }
    fn set_voice_gain(&mut self, voice: VoiceId, gain_db: f32, ramp: Ramp) {
        self.engine.set_voice_gain(voice, gain_db, ramp)
    }
    fn set_bus_gain(&mut self, bus: &BusId, gain_db: f32, ramp: Ramp) {
        self.engine.set_bus_gain(bus, gain_db, ramp)
    }
    fn set_bus_mute(&mut self, bus: &BusId, mute: bool) {
        self.engine.set_bus_mute(bus, mute)
    }
    fn set_bus_solo(&mut self, bus: &BusId, solo: bool) {
        self.engine.set_bus_solo(bus, solo)
    }
    fn test_signal(&mut self, bus: &BusId, signal: Option<TestSignal>) {
        self.engine.test_signal(bus, signal)
    }
    fn position(&self, voice: VoiceId) -> Option<TimeUs> {
        self.engine.position(voice)
    }
    fn duration(&self, voice: VoiceId) -> Option<TimeUs> {
        self.engine.duration(voice)
    }
    fn is_alive(&self, voice: VoiceId) -> bool {
        self.engine.is_alive(voice)
    }
    fn position_pending(&self, voice: VoiceId) -> bool {
        self.engine.position_pending(voice)
    }
    fn poll(&mut self) -> Vec<AudioEvent> {
        self.engine.poll()
    }
    fn clock(&self) -> TimeUs {
        self.engine.clock()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt::Cmd;
    use sd_model::event::DeviceStatus;

    #[test]
    fn rt_05_panic_in_callback_mutes_alerts_and_recovers() {
        let mut e = OfflineAudioEngine::new(AudioConfig::default(), TelemetryHub::new()).unwrap();
        let music = Buses::default_set();
        e.configure(&music, &Outputs::default()).unwrap();
        let bus = music.by_name_or_id("Music").unwrap().id.clone();
        e.test_signal(&bus, Some(TestSignal::Sine));
        let out = e.render(4800);
        assert!(out.iter().any(|v| v.abs() > 0.05));
        e.engine.send(Cmd::Panic).unwrap();
        let mut block = vec![1.0f32; 1024];
        e.process_block(&mut block); // must not unwind out of the callback
        assert!(block.iter().all(|&v| v == 0.0), "output muted");
        let ev = e.poll();
        assert!(
            ev.iter().any(|x| matches!(
                x,
                AudioEvent::Device {
                    status: DeviceStatus::Error,
                    ..
                }
            )),
            "{ev:?}"
        );
        // the engine keeps working after recovery
        e.configure(&music, &Outputs::default()).unwrap();
        e.test_signal(&bus, Some(TestSignal::Sine));
        let out = e.render(4800);
        assert!(out.iter().any(|v| v.abs() > 0.05), "engine recovered");
    }
}

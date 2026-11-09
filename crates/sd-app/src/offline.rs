//! Offline audio rendering of a show (§19.1, `sd-cli render-audio`): runs the real Show
//! Runner in Auto mode against the offline audio engine, block by block, without a device.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use sd_audio::OfflineAudioEngine;
use sd_core::RuntimeHandler;
use sd_core::engines::*;
use sd_core::telemetry::TelemetryHub;
use sd_engine::{EngineSet, NoControl, ShowRunner};
use sd_model::command::TestSignal;
use sd_model::entities::{Buses, Outputs, RunMode};
use sd_model::ids::BusId;
use sd_model::{Command, CommandPayload, CommandSource, TimeUs};

use crate::null_video::NullVideo;
use crate::resolver::ProjectResolver;

/// Shares one offline engine between the runner (as `AudioEngine`) and the render loop.
#[derive(Clone)]
struct Shared(Arc<Mutex<OfflineAudioEngine>>);

impl Shared {
    fn with<T>(&self, f: impl FnOnce(&mut OfflineAudioEngine) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl AudioEngine for Shared {
    fn configure(&mut self, b: &Buses, o: &Outputs) -> Result<(), EngineError> {
        self.with(|e| e.configure(b, o))
    }
    fn preload(&mut self, s: &VoiceSpec) -> Result<(), EngineError> {
        self.with(|e| e.preload(s))
    }
    fn unload(&mut self, p: &Path) {
        self.with(|e| e.unload(p))
    }
    fn start(&mut self, s: VoiceSpec) -> Result<VoiceId, EngineError> {
        self.with(|e| e.start(s))
    }
    fn stop(&mut self, v: VoiceId, f: Ramp) {
        self.with(|e| e.stop(v, f))
    }
    fn pause(&mut self, v: VoiceId, f: Ramp) {
        self.with(|e| e.pause(v, f))
    }
    fn resume(&mut self, v: VoiceId, f: Ramp) {
        self.with(|e| e.resume(v, f))
    }
    fn seek(&mut self, v: VoiceId, p: TimeUs) {
        self.with(|e| e.seek(v, p))
    }
    fn set_voice_gain(&mut self, v: VoiceId, g: f32, r: Ramp) {
        self.with(|e| e.set_voice_gain(v, g, r))
    }
    fn set_bus_gain(&mut self, b: &BusId, g: f32, r: Ramp) {
        self.with(|e| e.set_bus_gain(b, g, r))
    }
    fn set_bus_mute(&mut self, b: &BusId, m: bool) {
        self.with(|e| e.set_bus_mute(b, m))
    }
    fn set_bus_solo(&mut self, b: &BusId, s: bool) {
        self.with(|e| e.set_bus_solo(b, s))
    }
    fn test_signal(&mut self, b: &BusId, s: Option<TestSignal>) {
        self.with(|e| e.test_signal(b, s))
    }
    fn position(&self, v: VoiceId) -> Option<TimeUs> {
        self.with(|e| e.position(v))
    }
    fn duration(&self, v: VoiceId) -> Option<TimeUs> {
        self.with(|e| e.duration(v))
    }
    fn is_alive(&self, v: VoiceId) -> bool {
        self.with(|e| e.is_alive(v))
    }
    fn poll(&mut self) -> Vec<AudioEvent> {
        self.with(|e| e.poll())
    }
    fn clock(&self) -> TimeUs {
        self.with(|e| e.clock())
    }
}

#[derive(Debug, Clone)]
pub struct RenderReport {
    pub frames: usize,
    pub sample_rate: u32,
    pub peak: f32,
    /// Largest sample-to-sample jump (click indicator, AUD-37).
    pub max_step: f32,
}

/// Render `seconds` of the show at `root` (started with GO in Auto mode) into a stereo WAV.
pub fn render_audio(root: &Path, out: &Path, seconds: f64) -> Result<RenderReport> {
    let loaded = sd_storage::load_project(root, &sd_storage::LoadOptions::new())?;
    let doc = Arc::new(loaded.document);
    let telemetry = TelemetryHub::new();
    let engine = OfflineAudioEngine::new(sd_audio::AudioConfig::default(), telemetry)
        .context("offline engine")?;
    let rate = engine.sample_rate();
    let shared = Shared(Arc::new(Mutex::new(engine)));
    let docs =
        sd_docs::DocsEngine::new(sd_docs::DocsConfig::new(root.join(".cache").join("docs")))?;
    let engines = EngineSet {
        audio: Box::new(shared.clone()),
        video: Box::new(NullVideo::default()),
        docs: Box::new(docs),
        control: Box::new(NoControl),
        plugins: None,
    };
    let resolver = ProjectResolver::new(root, sd_storage::MediaRoots::default());
    let mut runner = ShowRunner::new(engines, Box::new(resolver), Arc::clone(&doc));
    let cmd = |p| Command::new(CommandSource::Internal, p);
    runner
        .handle(
            &cmd(CommandPayload::SetRunMode {
                mode: RunMode::Auto,
            }),
            &doc,
        )
        .map_err(|e| anyhow::anyhow!(e.message))?;
    shared.with(|e| {
        e.wait_preloads(Duration::from_secs(5));
    });
    runner
        .handle(&cmd(CommandPayload::Go), &doc)
        .map_err(|e| anyhow::anyhow!("{} — {}", e.message, e.hint))?;

    let block = 256usize;
    let total = (seconds * f64::from(rate)) as usize;
    let mut samples = Vec::with_capacity(total * 2);
    let mut buf = vec![0f32; block * 2];
    while samples.len() < total * 2 {
        shared.with(|e| {
            e.wait_for_io(block);
            e.render_into(&mut buf);
        });
        samples.extend_from_slice(&buf);
        runner.tick(&doc);
    }
    samples.truncate(total * 2);
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let max_step = samples
        .chunks_exact(2)
        .collect::<Vec<_>>()
        .windows(2)
        .fold(0f32, |m, w| {
            m.max((w[1][0] - w[0][0]).abs())
                .max((w[1][1] - w[0][1]).abs())
        });
    sd_audio::wav::write_wav(out, &samples, 2, rate, sd_audio::wav::WavFormat::Pcm16)
        .context("cannot write WAV")?;
    Ok(RenderReport {
        frames: total,
        sample_rate: rate,
        peak,
        max_step,
    })
}

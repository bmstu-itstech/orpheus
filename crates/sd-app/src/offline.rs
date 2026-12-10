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

/// A show driven block by block against the offline audio engine: the real Show Runner and
/// audio engine without a device (§19.1). Used by `render-audio` and the end-to-end scenario
/// tests (S1/S4/S5); video and documents are pluggable so tests can use fakes.
pub struct OfflineShow {
    pub runner: ShowRunner,
    pub doc: Arc<sd_model::Document>,
    engine: Shared,
    rate: u32,
    /// Rendered interleaved stereo since the start.
    pub samples: Vec<f32>,
    /// Every event returned by commands and ticks (alerts, runtime changes).
    pub events: Vec<sd_model::Event>,
    on_block: Option<Box<dyn FnMut(TimeUs) + Send>>,
}

impl std::fmt::Debug for OfflineShow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OfflineShow")
            .field("rate", &self.rate)
            .field("frames", &(self.samples.len() / 2))
            .finish_non_exhaustive()
    }
}

/// Rendering granularity (frames); the runner ticks after every block (≈ 5.3 ms at 48 kHz).
const BLOCK: usize = 256;

impl OfflineShow {
    /// Load the project at `root` with a null video engine and the real document engine.
    pub fn open(root: &Path) -> Result<Self> {
        let loaded = sd_storage::load_project(root, &sd_storage::LoadOptions::new())?;
        let docs =
            sd_docs::DocsEngine::new(sd_docs::DocsConfig::new(root.join(".cache").join("docs")))?;
        Self::with_engines(
            root,
            Arc::new(loaded.document),
            Box::new(NullVideo::default()),
            Box::new(docs),
        )
    }

    /// Custom video / document engines (fakes in tests). Media resolve relative to `root`.
    pub fn with_engines(
        root: &Path,
        doc: Arc<sd_model::Document>,
        video: Box<dyn VideoEngine>,
        docs: Box<dyn DocumentEngine>,
    ) -> Result<Self> {
        let telemetry = TelemetryHub::new();
        let engine = OfflineAudioEngine::new(sd_audio::AudioConfig::default(), telemetry)
            .context("offline engine")?;
        let rate = engine.sample_rate();
        let shared = Shared(Arc::new(Mutex::new(engine)));
        let engines = EngineSet {
            audio: Box::new(shared.clone()),
            video,
            docs,
            control: Box::new(NoControl),
            plugins: None,
        };
        let resolver = ProjectResolver::new(root, sd_storage::MediaRoots::default());
        let runner = ShowRunner::new(engines, Box::new(resolver), Arc::clone(&doc));
        Ok(Self {
            runner,
            doc,
            engine: shared,
            rate,
            samples: Vec::new(),
            events: Vec::new(),
            on_block: None,
        })
    }

    /// Called after every rendered block with the block duration (e.g. to advance the
    /// virtual clock of a fake video engine in step with the audio clock).
    pub fn on_block(&mut self, f: impl FnMut(TimeUs) + Send + 'static) {
        self.on_block = Some(Box::new(f));
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    /// Show time (the audio master clock, CLK-02).
    pub fn now(&self) -> TimeUs {
        self.runner.now()
    }

    /// Submit a command as `source` (the runner's half of the core; no Edit commands here).
    pub fn command_from(
        &mut self,
        source: CommandSource,
        payload: CommandPayload,
    ) -> Result<(), sd_model::CommandError> {
        let ev = self
            .runner
            .handle(&Command::new(source, payload), &self.doc)?;
        self.events.extend(ev);
        Ok(())
    }

    /// Submit a command from the operator UI.
    pub fn command(&mut self, payload: CommandPayload) -> Result<(), sd_model::CommandError> {
        self.command_from(CommandSource::Ui, payload)
    }

    /// Wait (wall time) for pending preloads (armed cues, P-5).
    pub fn wait_preloads(&mut self) {
        self.engine.with(|e| {
            e.wait_preloads(Duration::from_secs(5));
        });
    }

    /// Render `d` of show time, ticking the runner after every block.
    pub fn run_for(&mut self, d: TimeUs) {
        let frames = (d.as_micros().max(0) as u64 * u64::from(self.rate) / 1_000_000) as usize;
        let end = self.samples.len() + frames * 2;
        let mut buf = vec![0f32; BLOCK * 2];
        let block_dur = TimeUs((BLOCK as u64 * 1_000_000 / u64::from(self.rate)) as i64);
        while self.samples.len() < end {
            self.engine.with(|e| {
                e.wait_for_io(BLOCK);
                e.render_into(&mut buf);
            });
            self.samples.extend_from_slice(&buf);
            if let Some(f) = self.on_block.as_mut() {
                f(block_dur);
            }
            let ev = self.runner.tick(&self.doc);
            self.events.extend(ev);
        }
    }

    fn range(&self, from: TimeUs, to: TimeUs) -> &[f32] {
        let idx = |t: TimeUs| {
            ((t.as_micros().max(0) as u64 * u64::from(self.rate) / 1_000_000) as usize * 2)
                .min(self.samples.len())
        };
        let (a, b) = (idx(from), idx(to));
        &self.samples[a.min(b)..b]
    }

    /// RMS of both channels in `[from, to)` of show time.
    pub fn rms(&self, from: TimeUs, to: TimeUs) -> f32 {
        let s = self.range(from, to);
        if s.is_empty() {
            return 0.0;
        }
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    }

    /// Peak absolute sample in `[from, to)`.
    pub fn peak(&self, from: TimeUs, to: TimeUs) -> f32 {
        self.range(from, to)
            .iter()
            .fold(0f32, |m, s| m.max(s.abs()))
    }

    /// Largest sample-to-sample jump in `[from, to)` — a click indicator (AUD-37).
    pub fn max_step(&self, from: TimeUs, to: TimeUs) -> f32 {
        max_step(self.range(from, to))
    }

    /// Alerts raised so far.
    pub fn alerts(&self) -> Vec<sd_model::Alert> {
        self.events
            .iter()
            .filter_map(|e| match e {
                sd_model::Event::Alert(a) => Some(a.clone()),
                _ => None,
            })
            .collect()
    }
}

fn max_step(samples: &[f32]) -> f32 {
    samples
        .chunks_exact(2)
        .collect::<Vec<_>>()
        .windows(2)
        .fold(0f32, |m, w| {
            m.max((w[1][0] - w[0][0]).abs())
                .max((w[1][1] - w[0][1]).abs())
        })
}

/// Render `seconds` of the show at `root` (started with GO in Auto mode) into a stereo WAV.
pub fn render_audio(root: &Path, out: &Path, seconds: f64) -> Result<RenderReport> {
    anyhow::ensure!(
        seconds.is_finite() && seconds > 0.0,
        "render duration must be finite and positive"
    );
    let mut show = OfflineShow::open(root)?;
    let rate = show.sample_rate();
    show.command_from(
        CommandSource::Internal,
        CommandPayload::SetRunMode {
            mode: RunMode::Auto,
        },
    )
    .map_err(|e| anyhow::anyhow!(e.message))?;
    show.wait_preloads();
    show.command_from(CommandSource::Internal, CommandPayload::Go)
        .map_err(|e| anyhow::anyhow!("{} — {}", e.message, e.hint))?;
    let total = (seconds * f64::from(rate)) as usize;
    show.run_for(TimeUs((seconds * 1e6) as i64));
    let mut samples = std::mem::take(&mut show.samples);
    samples.truncate(total * 2);
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let max_step = max_step(&samples);
    sd_audio::wav::write_wav(out, &samples, 2, rate, sd_audio::wav::WavFormat::Pcm16)
        .context("cannot write WAV")?;
    Ok(RenderReport {
        frames: total,
        sample_rate: rate,
        peak,
        max_step,
    })
}

//! Shared test helpers: programmatic fixtures (no binary media in the repo) and engine setup.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sd_audio::wav::{WavFormat, write_wav};
use sd_audio::{AudioConfig, OfflineAudioEngine};
use sd_core::engines::{AudioEngine, AudioEvent, VoiceSpec};
use sd_core::telemetry::TelemetryHub;
use sd_model::entities::{Buses, Outputs};
use sd_model::ids::BusId;

pub const RATE: usize = 48_000;
pub const RATE_U32: u32 = 48_000;

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A fresh temp directory for this test.
pub fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("sd-audio-{}-{tag}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Write a float32 WAV from a per-frame generator (`channels` 1 or 2).
pub fn wav(
    dir: &Path,
    name: &str,
    rate: usize,
    channels: u16,
    frames: usize,
    f: impl Fn(usize) -> f32,
) -> PathBuf {
    let p = dir.join(name);
    let mut s = Vec::with_capacity(frames * channels as usize);
    for i in 0..frames {
        let v = f(i);
        for _ in 0..channels {
            s.push(v);
        }
    }
    write_wav(&p, &s, channels, rate as u32, WavFormat::Float32).unwrap();
    p
}

pub fn sine(freq: f32, amp: f32, rate: usize) -> impl Fn(usize) -> f32 {
    move |i| (i as f32 / rate as f32 * freq * std::f32::consts::TAU).sin() * amp
}

/// Default buses; `limiter = false` removes the master limiter (sample-exact comparisons).
pub fn buses(limiter: bool) -> Buses {
    let mut b = Buses::default_set();
    for n in ["Speech", "SFX"] {
        b.buses
            .push(sd_model::entities::Bus::new(n, Some(b.buses[0].id.clone())));
    }
    if !limiter {
        b.buses[0].limiter = None;
    }
    b
}

pub fn bus(b: &Buses, name: &str) -> BusId {
    b.by_name_or_id(name).unwrap().id.clone()
}

pub fn engine(limiter: bool) -> (OfflineAudioEngine, Buses) {
    engine_with(AudioConfig::default(), limiter)
}

pub fn engine_with(cfg: AudioConfig, limiter: bool) -> (OfflineAudioEngine, Buses) {
    let mut e = OfflineAudioEngine::new(cfg, TelemetryHub::new()).unwrap();
    let b = buses(limiter);
    e.configure(&b, &Outputs::default()).unwrap();
    // apply the graph
    e.render(512);
    (e, b)
}

pub fn spec(path: &Path, bus: &BusId) -> VoiceSpec {
    VoiceSpec::new(path, bus.clone())
}

pub fn left(buf: &[f32]) -> Vec<f32> {
    buf.chunks_exact(2).map(|f| f[0]).collect()
}

pub fn max_delta(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

pub fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |a, v| a.max(v.abs()))
}

/// Render until `pred` holds on the polled events (or `max_frames` is exceeded).
pub fn render_until(
    e: &mut OfflineAudioEngine,
    max_frames: usize,
    mut pred: impl FnMut(&AudioEvent) -> bool,
) -> (Vec<f32>, bool) {
    let mut out = Vec::new();
    while out.len() / 2 < max_frames {
        out.extend(e.render(512));
        if e.poll().iter().any(&mut pred) {
            return (out, true);
        }
    }
    (out, false)
}

pub fn wait_preloaded(e: &mut OfflineAudioEngine) -> Vec<AudioEvent> {
    e.wait_preloads(Duration::from_secs(10))
}

pub fn ffmpeg() -> Option<PathBuf> {
    let p = PathBuf::from("/opt/homebrew/bin/ffmpeg");
    if p.exists() {
        return Some(p);
    }
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .ok()
        .map(|_| PathBuf::from("ffmpeg"))
}

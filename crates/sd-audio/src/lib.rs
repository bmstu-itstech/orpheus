//! # sd-audio
//!
//! Orpheus audio engine (§11): implements [`sd_core::engines::AudioEngine`].
//!
//! ```text
//! Voice (decoder → resampler → ring buffer · gain · fade · trim · loop)
//!   → Bus (sum · test signal · gain · mute/solo · pan · limiter · meter tap)
//!   → Master (brickwall limiter, latency delay) → device
//! ```
//!
//! * [`Engine`] — live engine (`Engine::with_cpal(config, telemetry)`);
//! * [`OfflineAudioEngine`] — same graph rendered into a buffer (tests, `render-audio`);
//! * [`decode`] — `Decoder` trait, symphonia implementation, [`probe`] for import;
//! * [`backend`] — `AudioBackend` trait, cpal and null backends;
//! * [`peaks`] — waveform mip-map peaks; [`dsp`] — curves, envelopes, limiter.
//!
//! See `README.md` for the RT rules this crate follows.

pub mod backend;
pub mod config;
pub mod decode;
pub mod dsp;
mod engine;
pub mod error;
mod io;
pub mod lufs;
mod meter;
pub mod peaks;
pub mod rt;
mod spectrum;
pub mod track_features;
pub mod wav;

pub use backend::{AudioBackend, CpalBackend, DeviceInfo, NullBackend, StreamRequest};
pub use config::AudioConfig;
pub use decode::{Decoder, MediaInfo, probe};
pub use engine::{Engine, OfflineAudioEngine};
pub use error::AudioError;
pub use meter::MeterState;
pub use peaks::{Peaks, compute_peaks};

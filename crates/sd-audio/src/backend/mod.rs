//! Device I/O behind the [`AudioBackend`] trait (AUD-06). [`CpalBackend`] talks to real
//! devices (WASAPI / CoreAudio / ALSA…); [`NullBackend`] drives the mixer in real time
//! without a device (headless runs, "silence with indicator" when a device is gone).

mod cpal_backend;
mod null;
mod rate_adapter;

pub use cpal_backend::CpalBackend;
pub use null::NullBackend;
pub use rate_adapter::RateAdapter;

use crate::error::AudioError;
use crate::rt::RtCallback;

/// Allowed device buffer sizes (NFR-02).
pub const MIN_BUFFER_FRAMES: u32 = 64;
pub const MAX_BUFFER_FRAMES: u32 = 2048;
pub const DEFAULT_BUFFER_FRAMES: u32 = 512;

/// An output device as reported by a backend (AUD-60).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable backend id (e.g. `coreaudio:…`); store this in `Output.device_id`.
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub max_channels: u16,
    /// Supported sample-rate ranges `(min, max)`.
    pub sample_rates: Vec<(u32, u32)>,
    /// Supported buffer size range, if the platform reports one.
    pub buffer_range: Option<(u32, u32)>,
}

/// What to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRequest {
    /// Device id or name; `None` = system default.
    pub device: Option<String>,
    pub sample_rate: u32,
    pub buffer_frames: u32,
    /// First output channel for the stereo pair (AUD-64 subset).
    pub first_channel: u16,
}

/// What was actually opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenedStream {
    pub device_id: String,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub buffer_frames: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamHealth {
    Ok,
    Failed(String),
}

/// A running output stream; dropping it closes the stream.
pub trait StreamHandle: Send {
    fn info(&self) -> &OpenedStream;
    fn health(&self) -> StreamHealth;
}

pub trait AudioBackend: Send {
    fn name(&self) -> &'static str;
    fn devices(&self) -> Result<Vec<DeviceInfo>, AudioError>;
    /// Is `device` (id or name) currently present?
    fn is_present(&self, device: &str) -> bool {
        self.devices()
            .map(|d| d.iter().any(|i| i.id == device || i.name == device))
            .unwrap_or(false)
    }
    /// Open an output stream that calls `callback.process` for every block.
    fn open(
        &mut self,
        req: &StreamRequest,
        callback: RtCallback,
    ) -> Result<Box<dyn StreamHandle>, AudioError>;
}

/// Clamp a requested buffer size into the supported 64–2048 range (NFR-02).
pub fn clamp_buffer(frames: u32) -> u32 {
    frames.clamp(MIN_BUFFER_FRAMES, MAX_BUFFER_FRAMES)
}

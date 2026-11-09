//! Typed errors of the audio crate. Every failure path ends here — decoding, probing, device
//! I/O and peak (de)serialisation never panic (AUD-05).

use std::path::PathBuf;

use sd_core::engines::EngineError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    #[error("file not found: {0}")]
    NotFound(PathBuf),
    #[error("cannot read {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("unsupported media: {0}")]
    Unsupported(String),
    #[error("no playable audio track in {0}")]
    NoAudioTrack(PathBuf),
    #[error("decode error: {0}")]
    Decode(String),
    #[error("resampler error: {0}")]
    Resample(String),
    #[error("audio device error: {0}")]
    Device(String),
    #[error("invalid audio configuration: {0}")]
    Config(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("invalid waveform peaks data: {0}")]
    InvalidPeaks(String),
    #[error("engine queue full: {0}")]
    QueueFull(&'static str),
    #[error("limit reached: {0}")]
    Limit(String),
}

impl AudioError {
    pub(crate) fn io(path: &std::path::Path, err: &std::io::Error) -> Self {
        if err.kind() == std::io::ErrorKind::NotFound {
            Self::NotFound(path.to_path_buf())
        } else {
            Self::Io {
                path: path.to_path_buf(),
                message: err.to_string(),
            }
        }
    }
}

impl From<AudioError> for EngineError {
    fn from(e: AudioError) -> Self {
        match e {
            AudioError::NotFound(p) => EngineError::NotFound(p),
            AudioError::Unsupported(s) => EngineError::Unsupported(s),
            AudioError::NoAudioTrack(p) => EngineError::Unsupported(p.display().to_string()),
            AudioError::Decode(s) | AudioError::Resample(s) => EngineError::Decode(s),
            AudioError::Device(s) => EngineError::Device(s),
            AudioError::Limit(s) => EngineError::Limit(s),
            other => EngineError::Other(other.to_string()),
        }
    }
}

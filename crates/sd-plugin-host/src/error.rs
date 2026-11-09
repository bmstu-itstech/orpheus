//! Host errors.

use std::path::PathBuf;

/// Errors of the plugin host API (discovery / installation). Runtime failures of individual
/// plugins never surface as `Err` — they become [`crate::PluginState::Failed`] + an alert.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid plugin archive {path}: {reason}")]
    Archive { path: PathBuf, reason: String },
    #[error("invalid plugin at {path}: {reason}")]
    Manifest { path: PathBuf, reason: String },
}

impl HostError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

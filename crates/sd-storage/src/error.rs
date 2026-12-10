//! Storage errors. Every variant carries a human message (`Display`) and a hint
//! ("what happened → what to do", UI-12 / ARC-15) available through [`StorageError::hint`].

use std::path::PathBuf;

/// Result alias for this crate.
pub type Result<T, E = StorageError> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("cannot access `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("`{path}` is not valid JSON or does not match the project format: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error("`{path}` is not a valid settings file: {message}")]
    Toml { path: PathBuf, message: String },

    #[error("`{path}` is not an Orpheus project (no show.json)")]
    NotAProject { path: PathBuf },

    #[error("`{path}` already exists")]
    AlreadyExists { path: PathBuf },

    #[error("project schema v{found} is newer than this app (v{supported}); it is open read-only")]
    ReadOnly { found: u32, supported: u32 },

    #[error("cannot upgrade the project from schema v{from}: {message}")]
    Migration { from: u32, message: String },

    #[error("`{name}` cannot be used as a file name")]
    UnsafeName { name: String },

    #[error("project is already open by {owner}")]
    Locked { path: PathBuf, owner: String },

    #[error("invalid data in `{path}`: {message}")]
    Invalid { path: PathBuf, message: String },

    #[error("journal replay failed at line {line}: {message}")]
    Replay { line: usize, message: String },
}

impl StorageError {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
    pub(crate) fn json(path: impl Into<PathBuf>, source: serde_json::Error) -> Self {
        Self::Json {
            path: path.into(),
            source,
        }
    }
    pub(crate) fn invalid(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Invalid {
            path: path.into(),
            message: message.into(),
        }
    }

    /// What the operator can do about it.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::Io { source, .. } => match source.kind() {
                std::io::ErrorKind::NotFound => {
                    "Check that the file or folder exists and the path is correct."
                }
                std::io::ErrorKind::PermissionDenied => {
                    "Check file permissions, or save the project to a folder you can write to."
                }
                _ => "Check free disk space and that the drive is connected, then retry.",
            },
            Self::Json { .. } | Self::Invalid { .. } => {
                "Fix the file by hand (see the line/column in the message), or restore it from `.bak/`."
            }
            Self::Toml { .. } => {
                "Fix or delete the settings file; defaults are used when it is missing."
            }
            Self::NotAProject { .. } => {
                "Choose a `<Name>.orpheus` (or legacy `.sdshow`) folder that contains show.json."
            }
            Self::AlreadyExists { .. } => {
                "Choose another name or folder, or remove the existing one first."
            }
            Self::ReadOnly { .. } => "Update Orpheus to edit this project, or use “Save as copy”.",
            Self::Migration { .. } => {
                "Open the project in the Orpheus version that created it, or report the problem with the project attached."
            }
            Self::UnsafeName { .. } => {
                "Rename the plugin/entity so it has no path separators or `..`."
            }
            Self::Locked { .. } => {
                "Close the other Orpheus instance, use “Open as copy”, or remove `.lock` if that instance crashed."
            }
            Self::Replay { .. } => {
                "The saved project and the most recent autosave are still available."
            }
        }
    }
}

//! Typed errors of the video engine. Every variant renders as "what happened" and carries a
//! `hint()` with "what to do" (Appendix E: friendly errors, VID-24).

use std::path::PathBuf;

use sd_core::engines::EngineError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VideoError {
    #[error("file not found: {0}")]
    NotFound(PathBuf),
    #[error("cannot read {path}: {message}")]
    Io { path: PathBuf, message: String },
    #[error("unsupported or broken media file {path}: {message}")]
    Unsupported { path: PathBuf, message: String },
    #[error("decode error in {path}: {message}")]
    Decode { path: PathBuf, message: String },
    #[error("ffmpeg/ffprobe not found")]
    FfmpegMissing,
    #[error("backend not available: {0}")]
    BackendUnavailable(String),
    #[error("invalid colour {0:?} (expected #rrggbb or #rrggbbaa)")]
    BadColor(String),
    #[error("unknown screen {0}")]
    UnknownScreen(String),
    #[error("layer index {layer} out of range for screen {screen}")]
    UnknownLayer { screen: String, layer: usize },
    #[error("video engine is shut down")]
    ShutDown,
}

impl VideoError {
    /// One-line suggestion for the operator.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::NotFound(_) => "Relink the media file (Library → Find missing).",
            Self::Io { .. } => "Check file permissions and that the drive is connected.",
            Self::Unsupported { .. } => {
                "Re-encode the file to H.264/MP4 (video) or PNG/JPEG (image) and import it again."
            }
            Self::Decode { .. } => "The file may be damaged; try re-exporting it.",
            Self::FfmpegMissing => {
                "Install FFmpeg (macOS: `brew install ffmpeg`, Ubuntu: `sudo apt install ffmpeg`, \
                 Windows: winget install Gyan.FFmpeg) or set ORPHEUS_FFMPEG to its folder."
            }
            Self::BackendUnavailable(_) => "Rebuild with the required cargo feature or use ffmpeg.",
            Self::BadColor(_) => "Use a colour like #ff8800.",
            Self::UnknownScreen(_) | Self::UnknownLayer { .. } => {
                "Check the screen/layer configuration of the project."
            }
            Self::ShutDown => "Restart the application.",
        }
    }

    pub(crate) fn io(path: &std::path::Path, e: &std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::NotFound {
            Self::NotFound(path.to_path_buf())
        } else {
            Self::Io {
                path: path.to_path_buf(),
                message: e.to_string(),
            }
        }
    }
}

impl From<VideoError> for EngineError {
    fn from(e: VideoError) -> Self {
        match e {
            VideoError::NotFound(p) => EngineError::NotFound(p),
            VideoError::Unsupported { .. } | VideoError::BadColor(_) => {
                EngineError::Unsupported(e.to_string())
            }
            VideoError::Decode { .. } | VideoError::Io { .. } => EngineError::Decode(e.to_string()),
            VideoError::FfmpegMissing | VideoError::BackendUnavailable(_) => {
                EngineError::Device(format!("{e}. {}", e.hint()))
            }
            VideoError::UnknownScreen(_) | VideoError::UnknownLayer { .. } => {
                EngineError::UnknownHandle
            }
            VideoError::ShutDown => EngineError::Other(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vid_24_errors_have_hints_and_map_to_engine_errors() {
        let e = VideoError::FfmpegMissing;
        assert!(e.hint().contains("ffmpeg"));
        let ee: EngineError = e.into();
        assert!(matches!(ee, EngineError::Device(m) if m.contains("Install FFmpeg")));
        let nf = VideoError::io(
            std::path::Path::new("/x"),
            &std::io::Error::from(std::io::ErrorKind::NotFound),
        );
        assert_eq!(nf, VideoError::NotFound("/x".into()));
    }
}

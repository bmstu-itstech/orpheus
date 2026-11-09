//! Finding the `ffmpeg` / `ffprobe` executables: `$ORPHEUS_FFMPEG` (folder or ffmpeg path),
//! then `PATH`, then well-known install folders.

use std::path::{Path, PathBuf};

use crate::error::VideoError;
use crate::platform::{exe_name, tool_dirs};

/// Environment variable overriding the FFmpeg location.
pub const ENV_FFMPEG: &str = "ORPHEUS_FFMPEG";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegPaths {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

fn pair_in(dir: &Path) -> Option<FfmpegPaths> {
    let ffmpeg = dir.join(exe_name("ffmpeg"));
    let ffprobe = dir.join(exe_name("ffprobe"));
    (ffmpeg.is_file() && ffprobe.is_file()).then_some(FfmpegPaths { ffmpeg, ffprobe })
}

/// Search `candidates` (folders) in order.
pub fn locate_in(candidates: &[PathBuf]) -> Result<FfmpegPaths, VideoError> {
    candidates
        .iter()
        .find_map(|d| pair_in(d))
        .ok_or(VideoError::FfmpegMissing)
}

/// Default search order.
pub fn locate() -> Result<FfmpegPaths, VideoError> {
    let mut dirs = Vec::new();
    if let Some(v) = std::env::var_os(ENV_FFMPEG) {
        let p = PathBuf::from(v);
        if p.is_dir() {
            dirs.push(p);
        } else if let Some(parent) = p.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.extend(tool_dirs());
    locate_in(&dirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_is_a_typed_error_with_hint() {
        let e = locate_in(&[PathBuf::from("/definitely/not/here")]);
        assert_eq!(e, Err(VideoError::FfmpegMissing));
        assert!(VideoError::FfmpegMissing.hint().contains("ORPHEUS_FFMPEG"));
    }

    #[test]
    fn finds_pair_in_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(exe_name("ffmpeg")), b"").unwrap();
        assert!(
            locate_in(&[dir.path().to_path_buf()]).is_err(),
            "needs ffprobe too"
        );
        std::fs::write(dir.path().join(exe_name("ffprobe")), b"").unwrap();
        let p = locate_in(&[dir.path().to_path_buf()]).unwrap();
        assert!(p.ffmpeg.ends_with(exe_name("ffmpeg")));
    }
}

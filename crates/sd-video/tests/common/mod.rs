//! Shared helpers for integration tests: ffmpeg discovery and synthetic test media.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use sd_video::source::ffmpeg::{DEFAULT_QUEUE_FRAMES, FfmpegConfig, FfmpegPaths, locate};
use sd_video::source::{SourceStatus, VideoSource};

/// `None` (and a note on stderr) when ffmpeg is not installed: tests then skip.
pub fn ffmpeg() -> Option<FfmpegPaths> {
    match locate() {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("SKIP: {e} ({})", e.hint());
            None
        }
    }
}

pub fn config(paths: &FfmpegPaths) -> FfmpegConfig {
    FfmpegConfig {
        paths: Some(paths.clone()),
        hw_decode: false,
        queue_frames: DEFAULT_QUEUE_FRAMES,
    }
}

fn run(ffmpeg: &Path, args: &[&str]) {
    let st = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "ffmpeg {args:?} failed");
}

/// `testsrc` clip (H.264, yuv420p).
pub fn testsrc(p: &FfmpegPaths, dir: &Path, secs: u32, size: &str, rate: u32) -> PathBuf {
    let out = dir.join(format!("testsrc_{secs}_{size}_{rate}.mp4"));
    let src = format!("testsrc=duration={secs}:size={size}:rate={rate}");
    run(
        &p.ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            &src,
            "-pix_fmt",
            "yuv420p",
            out.to_str().unwrap(),
        ],
    );
    out
}

/// 1 s clip at 30 fps, 64×64: red for 0.5 s, then blue for 0.5 s.
pub fn red_blue(p: &FfmpegPaths, dir: &Path) -> PathBuf {
    let out = dir.join("red_blue.mp4");
    run(
        &p.ffmpeg,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x64:r=30:d=0.5",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x64:r=30:d=0.5",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0",
            "-pix_fmt",
            "yuv420p",
            out.to_str().unwrap(),
        ],
    );
    out
}

pub fn wait_ready(src: &mut dyn VideoSource) -> SourceStatus {
    let t0 = Instant::now();
    loop {
        let s = src.status();
        if s != SourceStatus::Loading || t0.elapsed() > Duration::from_secs(20) {
            return s;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Dominant colour of an RGBA buffer's centre pixel: 'r', 'g', 'b' or '?'.
pub fn centre_colour(pixels: &[u8], w: u32, h: u32) -> char {
    let i = ((h / 2 * w + w / 2) * 4) as usize;
    match (pixels[i], pixels[i + 1], pixels[i + 2]) {
        (r, g, b) if r > 180 && g < 80 && b < 80 => 'r',
        (r, g, b) if g > 180 && r < 80 && b < 80 => 'g',
        (r, g, b) if b > 180 && r < 80 && g < 80 => 'b',
        _ => '?',
    }
}

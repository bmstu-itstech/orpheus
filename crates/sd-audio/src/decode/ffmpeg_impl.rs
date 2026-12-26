//! FFmpeg/ffprobe fallback audio decoder (AUD-02, VID-40).
//!
//! Used when `symphonia` does not support the container or audio codec (for example AC-3,
//! E-AC-3, TrueHD, DTS, Opus in MKV/MP4/AVI/MPEG-TS). Spawns `ffmpeg` decoding the primary
//! audio stream (`0:a:0`) to interleaved stereo `f32le` at the file's native sample rate,
//! properly downmixing multichannel tracks (5.1/7.1) to stereo.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use sd_model::TimeUs;

use super::{Decoder, MediaInfo, StreamFormat};
use crate::error::AudioError;

/// Environment variable overriding the FFmpeg location (shared with `sd-video`).
const ENV_FFMPEG: &str = "ORPHEUS_FFMPEG";
/// Read buffer size in bytes (4096 stereo f32 frames = 32 KiB).
const READ_BUF_BYTES: usize = 4096 * 8;

#[derive(Debug, Clone)]
struct FfmpegPaths {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

fn exe_name(tool: &str) -> String {
    format!("{tool}{}", std::env::consts::EXE_SUFFIX)
}

fn pair_in(dir: &Path) -> Option<FfmpegPaths> {
    let ffmpeg = dir.join(exe_name("ffmpeg"));
    let ffprobe = dir.join(exe_name("ffprobe"));
    (ffmpeg.is_file() && ffprobe.is_file()).then_some(FfmpegPaths { ffmpeg, ffprobe })
}

fn platform_tool_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"]
            .into_iter()
            .map(PathBuf::from)
            .collect()
    }
    #[cfg(target_os = "linux")]
    {
        ["/usr/bin", "/usr/local/bin"]
            .into_iter()
            .map(PathBuf::from)
            .collect()
    }
    #[cfg(target_os = "windows")]
    {
        let mut v = vec![PathBuf::from(r"C:\ffmpeg\bin")];
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            v.push(PathBuf::from(pf).join("ffmpeg").join("bin"));
        }
        if let Some(la) = std::env::var_os("LOCALAPPDATA") {
            v.push(
                PathBuf::from(la)
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links"),
            );
        }
        v
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Vec::new()
    }
}

fn locate() -> Option<FfmpegPaths> {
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
    dirs.extend(platform_tool_dirs());
    dirs.iter().find_map(|d| pair_in(d))
}

#[cfg(windows)]
fn hide_console(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_cmd: &mut Command) {}

#[derive(Debug, Default)]
struct ProbedAudio {
    codec: Option<String>,
    sample_rate: Option<u32>,
    channels: Option<u16>,
    duration_secs: Option<f64>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
}

fn parse_ffprobe_kv(text: &str) -> ProbedAudio {
    let mut out = ProbedAudio::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        if v.is_empty() || v.eq_ignore_ascii_case("N/A") {
            continue;
        }
        match k.trim().to_ascii_lowercase().as_str() {
            "codec_name" if out.codec.is_none() => out.codec = Some(v.to_owned()),
            "sample_rate" if out.sample_rate.is_none() => {
                out.sample_rate = v.parse::<u32>().ok().filter(|&r| r > 0);
            }
            "channels" if out.channels.is_none() => {
                out.channels = v.parse::<u16>().ok().filter(|&c| c > 0);
            }
            "duration" if out.duration_secs.is_none() => {
                out.duration_secs = v.parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0);
            }
            "tag:title" if out.title.is_none() => out.title = Some(v.to_owned()),
            "tag:artist" if out.artist.is_none() => out.artist = Some(v.to_owned()),
            "tag:album" if out.album.is_none() => out.album = Some(v.to_owned()),
            _ => {}
        }
    }
    out
}

fn ffprobe_audio(ffprobe: &Path, path: &Path) -> Result<ProbedAudio, AudioError> {
    let mut cmd = Command::new(ffprobe);
    hide_console(&mut cmd);
    let out = cmd
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_name,sample_rate,channels,duration:format=duration:format_tags=title,artist,album",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| AudioError::io(ffprobe, &e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("ffprobe failed");
        return Err(AudioError::Unsupported(format!(
            "{}: {}",
            path.display(),
            line.trim()
        )));
    }
    let probed = parse_ffprobe_kv(&String::from_utf8_lossy(&out.stdout));
    if probed.sample_rate.is_none() {
        return Err(AudioError::NoAudioTrack(path.to_path_buf()));
    }
    Ok(probed)
}

/// Probe audio metadata via `ffprobe` when `symphonia` cannot open the file.
pub(crate) fn probe(path: &Path) -> Result<MediaInfo, AudioError> {
    if !path.exists() {
        return Err(AudioError::NotFound(path.to_path_buf()));
    }
    let paths = locate().ok_or_else(|| {
        AudioError::Unsupported(format!("{}: ffmpeg/ffprobe not found", path.display()))
    })?;
    let p = ffprobe_audio(&paths.ffprobe, path)?;
    let sample_rate = p
        .sample_rate
        .ok_or_else(|| AudioError::NoAudioTrack(path.to_path_buf()))?;
    let duration = p
        .duration_secs
        .map(|s| TimeUs((s * 1_000_000.0).round() as i64));
    Ok(MediaInfo {
        path: path.to_path_buf(),
        duration,
        sample_rate,
        channels: p.channels.unwrap_or(2),
        bits_per_sample: None,
        codec: p.codec.unwrap_or_else(|| "unknown".into()),
        title: p.title,
        artist: p.artist,
        album: p.album,
        replay_gain_track_db: None,
        cover: None,
    })
}

/// Streaming FFmpeg audio decoder; outputs interleaved stereo f32 at the stream's native rate.
pub struct FfmpegAudioDecoder {
    ffmpeg: PathBuf,
    path: PathBuf,
    format: StreamFormat,
    child: Option<Child>,
    stdout: Option<ChildStdout>,
    pos: u64,
    eof: bool,
    buf: Vec<u8>,
    rem: [u8; 8],
    rem_len: usize,
}

impl std::fmt::Debug for FfmpegAudioDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FfmpegAudioDecoder")
            .field("path", &self.path)
            .field("format", &self.format)
            .field("pos", &self.pos)
            .finish()
    }
}

impl FfmpegAudioDecoder {
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        if !path.exists() {
            return Err(AudioError::NotFound(path.to_path_buf()));
        }
        let paths = locate().ok_or_else(|| {
            AudioError::Unsupported(format!("{}: ffmpeg/ffprobe not found", path.display()))
        })?;
        let p = ffprobe_audio(&paths.ffprobe, path)?;
        let sample_rate = p
            .sample_rate
            .ok_or_else(|| AudioError::NoAudioTrack(path.to_path_buf()))?;
        let total_frames = p
            .duration_secs
            .map(|s| (s * f64::from(sample_rate)).round() as u64);
        let format = StreamFormat {
            sample_rate,
            source_channels: p.channels.unwrap_or(2),
            total_frames,
        };
        Ok(Self {
            ffmpeg: paths.ffmpeg,
            path: path.to_path_buf(),
            format,
            child: None,
            stdout: None,
            pos: 0,
            eof: false,
            buf: vec![0u8; READ_BUF_BYTES],
            rem: [0u8; 8],
            rem_len: 0,
        })
    }

    fn stop_child(&mut self) {
        self.stdout = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn ensure_spawned(&mut self) -> Result<(), AudioError> {
        if self.stdout.is_some() || self.eof {
            return Ok(());
        }
        let mut cmd = Command::new(&self.ffmpeg);
        hide_console(&mut cmd);
        cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
        if self.pos > 0 {
            let secs = self.pos as f64 / f64::from(self.format.sample_rate);
            cmd.args(["-ss", &format!("{secs:.6}")]);
        }
        cmd.arg("-i")
            .arg(&self.path)
            .args([
                "-vn",
                "-sn",
                "-dn",
                "-map",
                "0:a:0",
                "-ac",
                "2",
                "-ar",
                &self.format.sample_rate.to_string(),
                "-f",
                "f32le",
                "-acodec",
                "pcm_f32le",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd
            .spawn()
            .map_err(|e| AudioError::Decode(format!("cannot spawn ffmpeg: {e}")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AudioError::Decode("ffmpeg stdout unavailable".into()))?;
        self.child = Some(child);
        self.stdout = Some(stdout);
        Ok(())
    }
}

impl Drop for FfmpegAudioDecoder {
    fn drop(&mut self) {
        self.stop_child();
    }
}

impl Decoder for FfmpegAudioDecoder {
    fn format(&self) -> StreamFormat {
        self.format
    }

    fn seek(&mut self, frame: u64) -> Result<(), AudioError> {
        if frame == self.pos && !self.eof && self.stdout.is_some() {
            return Ok(());
        }
        self.stop_child();
        self.pos = frame;
        self.eof = false;
        self.rem_len = 0;
        Ok(())
    }

    fn read(&mut self, out: &mut Vec<f32>) -> Result<usize, AudioError> {
        loop {
            if self.eof {
                return Ok(0);
            }
            self.ensure_spawned()?;
            let Some(stdout) = self.stdout.as_mut() else {
                self.eof = true;
                return Ok(0);
            };
            let n = match stdout.read(&mut self.buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.stop_child();
                    self.eof = true;
                    return Err(AudioError::Decode(format!("ffmpeg read: {e}")));
                }
            };
            if n == 0 {
                self.stop_child();
                self.eof = true;
                self.rem_len = 0;
                return Ok(0);
            }

            let mut frames = 0usize;
            let mut offset = 0usize;

            // Complete a partial 8-byte stereo frame left over from the previous read.
            if self.rem_len > 0 {
                let need = 8 - self.rem_len;
                let take = need.min(n);
                self.rem[self.rem_len..self.rem_len + take].copy_from_slice(&self.buf[..take]);
                self.rem_len += take;
                offset = take;
                if self.rem_len == 8 {
                    let l = f32::from_le_bytes([
                        self.rem[0],
                        self.rem[1],
                        self.rem[2],
                        self.rem[3],
                    ]);
                    let r = f32::from_le_bytes([
                        self.rem[4],
                        self.rem[5],
                        self.rem[6],
                        self.rem[7],
                    ]);
                    out.push(l);
                    out.push(r);
                    frames += 1;
                    self.rem_len = 0;
                }
            }

            let rest = &self.buf[offset..n];
            let full_bytes = (rest.len() / 8) * 8;
            out.reserve((full_bytes / 8) * 2);
            for chunk in rest[..full_bytes].chunks_exact(8) {
                let l = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                let r = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
                out.push(l);
                out.push(r);
            }
            frames += full_bytes / 8;

            let tail = &rest[full_bytes..];
            if !tail.is_empty() {
                self.rem[..tail.len()].copy_from_slice(tail);
                self.rem_len = tail.len();
            }

            if frames > 0 {
                self.pos += frames as u64;
                return Ok(frames);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ffprobe_key_values() {
        let raw = "\
codec_name=truehd\n\
sample_rate=48000\n\
channels=8\n\
duration=N/A\n\
duration=6178.123000\n\
TAG:title=Last Christmas\n";
        let p = parse_ffprobe_kv(raw);
        assert_eq!(p.codec.as_deref(), Some("truehd"));
        assert_eq!(p.sample_rate, Some(48_000));
        assert_eq!(p.channels, Some(8));
        assert_eq!(p.duration_secs, Some(6178.123));
        assert_eq!(p.title.as_deref(), Some("Last Christmas"));
    }
}

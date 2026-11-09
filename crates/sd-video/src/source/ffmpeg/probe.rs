//! `ffprobe -print_format json` wrapper (importer probe, VID-24 friendly errors).

use std::path::Path;
use std::process::{Command, Stdio};

use sd_model::TimeUs;
use sd_model::entities::Probe;
use serde::Deserialize;

use super::locate::locate;
use crate::error::VideoError;

/// What we know about a media file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaProbe {
    pub format_name: String,
    pub duration: Option<TimeUs>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    /// Exact frame rate as `num/den`, when known.
    pub frame_rate: Option<(u32, u32)>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub channels: Option<u16>,
    pub sample_rate: Option<u32>,
}

impl MediaProbe {
    pub fn has_video(&self) -> bool {
        self.video_codec.is_some()
    }
    pub fn has_audio(&self) -> bool {
        self.audio_codec.is_some()
    }
    /// Converts to the project model's `Probe` (library asset metadata).
    pub fn to_model(&self) -> Probe {
        Probe {
            duration_us: self.duration,
            codec: self
                .video_codec
                .clone()
                .or_else(|| self.audio_codec.clone()),
            channels: self.channels,
            sample_rate: self.sample_rate,
            width: self.width,
            height: self.height,
            fps: self.fps,
            ..Probe::default()
        }
    }
}

#[derive(Debug, Deserialize)]
struct Json {
    #[serde(default)]
    streams: Vec<JsonStream>,
    format: Option<JsonFormat>,
}

#[derive(Debug, Deserialize)]
struct JsonFormat {
    #[serde(default)]
    format_name: String,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    duration: Option<String>,
    channels: Option<u16>,
    sample_rate: Option<String>,
    #[serde(default)]
    disposition: std::collections::HashMap<String, i64>,
}

fn secs(s: &Option<String>) -> Option<TimeUs> {
    let v: f64 = s.as_deref()?.parse().ok()?;
    (v.is_finite() && v >= 0.0).then(|| TimeUs((v * 1e6).round() as i64))
}

fn rational(s: &Option<String>) -> Option<(u32, u32)> {
    let (n, d) = s.as_deref()?.split_once('/')?;
    let (n, d): (u32, u32) = (n.parse().ok()?, d.parse().ok()?);
    (n > 0 && d > 0).then_some((n, d))
}

/// Parses ffprobe JSON (`-show_format -show_streams`). Pure; unit-tested.
pub fn parse_probe_json(path: &Path, json: &str) -> Result<MediaProbe, VideoError> {
    let unsupported = |m: &str| VideoError::Unsupported {
        path: path.to_path_buf(),
        message: m.to_owned(),
    };
    let j: Json = serde_json::from_str(json).map_err(|e| unsupported(&e.to_string()))?;
    let mut p = MediaProbe::default();
    if let Some(f) = &j.format {
        p.format_name = f.format_name.clone();
        p.duration = secs(&f.duration);
    }
    let video = j.streams.iter().find(|s| {
        s.codec_type.as_deref() == Some("video")
            && s.disposition.get("attached_pic").copied().unwrap_or(0) == 0
    });
    if let Some(v) = video {
        p.video_codec = v.codec_name.clone();
        p.width = v.width;
        p.height = v.height;
        p.frame_rate = rational(&v.avg_frame_rate).or_else(|| rational(&v.r_frame_rate));
        p.fps = p.frame_rate.map(|(n, d)| f64::from(n) / f64::from(d));
        p.duration = p.duration.or_else(|| secs(&v.duration));
    }
    if let Some(a) = j
        .streams
        .iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"))
    {
        p.audio_codec = a.codec_name.clone();
        p.channels = a.channels;
        p.sample_rate = a.sample_rate.as_deref().and_then(|s| s.parse().ok());
    }
    if !p.has_video() && !p.has_audio() {
        return Err(unsupported("no audio or video streams found"));
    }
    if p.has_video() && (p.width.unwrap_or(0) == 0 || p.height.unwrap_or(0) == 0) {
        return Err(unsupported("video stream has no picture size"));
    }
    Ok(p)
}

/// Probes `path` with the given `ffprobe` (blocking, typically 20–100 ms).
pub fn probe_with(ffprobe: &Path, path: &Path) -> Result<MediaProbe, VideoError> {
    if !path.exists() {
        return Err(VideoError::NotFound(path.to_path_buf()));
    }
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| VideoError::io(ffprobe, &e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        return Err(VideoError::Unsupported {
            path: path.to_path_buf(),
            message: line.trim().to_owned(),
        });
    }
    parse_probe_json(path, &String::from_utf8_lossy(&out.stdout))
}

/// Probes `path` (for the importer). Blocking — call from a job thread.
pub fn probe(path: &Path) -> Result<MediaProbe, VideoError> {
    let paths = locate()?;
    probe_with(&paths.ffprobe, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "streams": [
        {"codec_type":"video","codec_name":"h264","width":1920,"height":1080,
         "avg_frame_rate":"30000/1001","r_frame_rate":"30000/1001","duration":"10.010000",
         "disposition":{"default":1,"attached_pic":0}},
        {"codec_type":"audio","codec_name":"aac","channels":2,"sample_rate":"48000"}
      ],
      "format": {"format_name":"mov,mp4,m4a,3gp,3g2,mj2","duration":"10.010000"}
    }"#;

    #[test]
    fn vid_24_parses_video_with_audio() {
        let p = parse_probe_json(Path::new("a.mp4"), SAMPLE).unwrap();
        assert_eq!(p.width, Some(1920));
        assert_eq!(p.frame_rate, Some((30000, 1001)));
        assert!((p.fps.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(p.duration, Some(TimeUs(10_010_000)));
        assert_eq!(p.audio_codec.as_deref(), Some("aac"));
        let m = p.to_model();
        assert_eq!(m.codec.as_deref(), Some("h264"));
        assert_eq!(m.sample_rate, Some(48_000));
    }

    #[test]
    fn vid_24_rejects_files_without_streams() {
        let e = parse_probe_json(
            Path::new("x"),
            r#"{"streams":[],"format":{"format_name":"txt"}}"#,
        );
        assert!(matches!(e, Err(VideoError::Unsupported { .. })));
        let e = parse_probe_json(Path::new("x"), "{}");
        assert!(matches!(e, Err(VideoError::Unsupported { .. })));
        let e = parse_probe_json(Path::new("x"), "not json");
        assert!(matches!(e, Err(VideoError::Unsupported { .. })));
    }

    #[test]
    fn cover_art_is_not_video() {
        let j = r#"{"streams":[
            {"codec_type":"audio","codec_name":"mp3","channels":2,"sample_rate":"44100"},
            {"codec_type":"video","codec_name":"mjpeg","width":500,"height":500,"disposition":{"attached_pic":1}}
        ],"format":{"format_name":"mp3","duration":"3.5"}}"#;
        let p = parse_probe_json(Path::new("s.mp3"), j).unwrap();
        assert!(!p.has_video());
        assert!(p.has_audio());
    }

    #[test]
    fn missing_file_is_not_found() {
        let e = probe_with(Path::new("ffprobe"), Path::new("/no/such/file.mp4"));
        assert_eq!(e, Err(VideoError::NotFound("/no/such/file.mp4".into())));
    }
}

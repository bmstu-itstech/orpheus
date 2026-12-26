//! Decoding (AUD-01, AUD-02, AUD-04, AUD-05, AUD-06). The rest of the crate only sees the
//! [`Decoder`] trait; [`SymphoniaDecoder`] is the default implementation, with
//! [`FfmpegAudioDecoder`] as a fallback when `symphonia` does not support the container or
//! audio codec (e.g. AC-3, E-AC-3, TrueHD, DTS, Opus).

mod ffmpeg_impl;
mod resample;
mod symphonia_impl;
pub(crate) use symphonia_impl::preparing_seek;

use std::path::{Path, PathBuf};

use sd_model::TimeUs;

pub use ffmpeg_impl::FfmpegAudioDecoder;
pub use resample::StreamResampler;
pub use symphonia_impl::SymphoniaDecoder;

use crate::error::AudioError;

/// Format of the stream a decoder produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    /// Native sample rate of the file.
    pub sample_rate: u32,
    /// Channel count of the file (output is always stereo — mono is up-mixed).
    pub source_channels: u16,
    /// Total frames (at `sample_rate`), if the container states it.
    pub total_frames: Option<u64>,
}

impl StreamFormat {
    pub fn duration(&self) -> Option<TimeUs> {
        self.total_frames
            .map(|f| TimeUs::from_samples(f, self.sample_rate))
    }
}

/// A streaming decoder producing **interleaved stereo f32** at the file's native rate.
pub trait Decoder: Send {
    fn format(&self) -> StreamFormat;
    /// Seek so that the next frame returned is exactly `frame` (sample accurate).
    fn seek(&mut self, frame: u64) -> Result<(), AudioError>;
    /// Decode the next chunk, **appending** stereo frames to `out`. Returns the number of
    /// frames appended; `0` means end of stream.
    fn read(&mut self, out: &mut Vec<f32>) -> Result<usize, AudioError>;
}

/// Extensions of video containers where demuxing only the audio stream through FFmpeg
/// avoids reading 50–100+ Mbps of interleaved 4K video packets in `symphonia` and properly
/// downmixes 5.1/7.1 surround tracks to stereo.
fn is_video_container(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4"
            | "m4v"
            | "mov"
            | "mkv"
            | "webm"
            | "avi"
            | "ts"
            | "m2ts"
            | "mts"
            | "mpg"
            | "mpeg"
            | "wmv"
            | "flv"
            | "vob"
            | "ogv"
            | "3gp"
    )
}

/// Opens the default decoder for `path`, falling back to FFmpeg when `symphonia` does not
/// support the container or audio codec. For video containers, prefers FFmpeg when available
/// so heavy 4K video packets are never read/discarded on the audio IO thread.
pub fn open_decoder(path: &Path) -> Result<Box<dyn Decoder>, AudioError> {
    if is_video_container(path) {
        match FfmpegAudioDecoder::open(path) {
            Ok(dec) => return Ok(Box::new(dec)),
            Err(err @ (AudioError::NotFound(_) | AudioError::NoAudioTrack(_))) => return Err(err),
            Err(_) => {}
        }
    }
    match SymphoniaDecoder::open(path) {
        Ok(dec) => Ok(Box::new(dec)),
        Err(err @ (AudioError::Unsupported(_) | AudioError::Decode(_))) => {
            match FfmpegAudioDecoder::open(path) {
                Ok(dec) => Ok(Box::new(dec)),
                Err(AudioError::NoAudioTrack(p)) => Err(AudioError::NoAudioTrack(p)),
                Err(_) => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}

/// Embedded cover art (AUD-05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverArt {
    pub media_type: Option<String>,
    pub data: Vec<u8>,
}

/// Result of probing a file for import (AUD-05).
#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub duration: Option<TimeUs>,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: Option<u32>,
    pub codec: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub replay_gain_track_db: Option<f32>,
    pub cover: Option<CoverArt>,
}

/// Probe a media file: duration, format and tags. Never panics; unreadable files produce a
/// typed [`AudioError`] (the caller marks the library item `Error` with the message).
pub fn probe(path: &Path) -> Result<MediaInfo, AudioError> {
    probe_with_fallback(path, true)
}

/// Read tags and duration for library import without loading embedded artwork.
pub fn probe_tags(path: &Path) -> Result<MediaInfo, AudioError> {
    probe_with_fallback(path, false)
}

fn probe_with_fallback(path: &Path, art: bool) -> Result<MediaInfo, AudioError> {
    match symphonia_impl::probe(path, art) {
        Ok(info) => Ok(info),
        Err(err @ (AudioError::Unsupported(_) | AudioError::Decode(_))) => {
            match ffmpeg_impl::probe(path) {
                Ok(info) => Ok(info),
                Err(AudioError::NoAudioTrack(p)) => Err(AudioError::NoAudioTrack(p)),
                Err(_) => Err(err),
            }
        }
        Err(err) => Err(err),
    }
}

/// Interleaved channel conversion into stereo: mono is duplicated, >2 channels keep the
/// first two (front L/R) until the P1 routing matrix exists (AUD-03).
pub(crate) fn to_stereo(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    match channels {
        0 => {}
        1 => {
            out.reserve(interleaved.len() * 2);
            for &s in interleaved {
                out.push(s);
                out.push(s);
            }
        }
        2 => out.extend_from_slice(interleaved),
        n => {
            out.reserve(interleaved.len() / n * 2);
            for f in interleaved.chunks_exact(n) {
                out.push(f[0]);
                out.push(f[1]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_03_mono_is_upmixed_and_multichannel_keeps_front_pair() {
        let mut out = Vec::new();
        to_stereo(&[0.1, 0.2], 1, &mut out);
        assert_eq!(out, vec![0.1, 0.1, 0.2, 0.2]);
        out.clear();
        to_stereo(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3, &mut out);
        assert_eq!(out, vec![1.0, 2.0, 4.0, 5.0]);
    }

    #[test]
    fn aud_05_missing_file_is_a_typed_error() {
        let err = probe(Path::new("/definitely/not/here.wav")).unwrap_err();
        assert!(matches!(err, AudioError::NotFound(_)), "{err:?}");
    }
}

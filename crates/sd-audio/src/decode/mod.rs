//! Decoding (AUD-01, AUD-04, AUD-05, AUD-06). The rest of the crate only sees the
//! [`Decoder`] trait; [`SymphoniaDecoder`] is the default implementation. An FFmpeg fallback
//! (AUD-02, P1) can be added behind the same trait without touching the engine.

mod resample;
mod symphonia_impl;

use std::path::{Path, PathBuf};

use sd_model::TimeUs;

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

/// Opens the default decoder for `path`.
pub fn open_decoder(path: &Path) -> Result<Box<dyn Decoder>, AudioError> {
    Ok(Box::new(SymphoniaDecoder::open(path)?))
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
    symphonia_impl::probe(path)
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

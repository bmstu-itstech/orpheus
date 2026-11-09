//! Minimal WAV writer (PCM 16-bit or IEEE float 32-bit) for offline renders
//! (`sd-cli render-audio`) and test fixtures.

use std::io::Write;
use std::path::Path;

use crate::error::AudioError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavFormat {
    Pcm16,
    Float32,
}

/// Encode interleaved samples as a WAV byte stream.
pub fn encode_wav(samples: &[f32], channels: u16, rate: u32, format: WavFormat) -> Vec<u8> {
    let (tag, bits): (u16, u16) = match format {
        WavFormat::Pcm16 => (1, 16),
        WavFormat::Float32 => (3, 32),
    };
    let block = channels * bits / 8;
    let data_len = samples.len() as u32 * u32::from(bits / 8);
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&tag.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    b.extend_from_slice(&block.to_le_bytes());
    b.extend_from_slice(&bits.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        match format {
            WavFormat::Pcm16 => {
                b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes())
            }
            WavFormat::Float32 => b.extend_from_slice(&s.to_le_bytes()),
        }
    }
    b
}

pub fn write_wav(
    path: &Path,
    samples: &[f32],
    channels: u16,
    rate: u32,
    format: WavFormat,
) -> Result<(), AudioError> {
    let bytes = encode_wav(samples, channels, rate, format);
    let mut f = std::fs::File::create(path).map_err(|e| AudioError::io(path, &e))?;
    f.write_all(&bytes).map_err(|e| AudioError::io(path, &e))
}

//! Streaming stereo resampler on the voice input (§11.1, AUD-04), wrapping `rubato`'s
//! synchronous FFT resampler. Runs on IO threads only — it allocates.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};

use crate::error::AudioError;

const CHUNK: usize = 1024;
const CH: usize = 2;

pub struct StreamResampler {
    inner: Fft<f32>,
    inbuf: Vec<f32>,
    outbuf: Vec<f32>,
    delay_left: usize,
    from: u32,
    to: u32,
}

impl std::fmt::Debug for StreamResampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StreamResampler({} -> {})", self.from, self.to)
    }
}

fn rerr(e: impl std::fmt::Display) -> AudioError {
    AudioError::Resample(e.to_string())
}

impl StreamResampler {
    pub fn new(from: u32, to: u32) -> Result<Self, AudioError> {
        let inner = Fft::<f32>::new(from as usize, to as usize, CHUNK, CH, FixedSync::Input)
            .map_err(rerr)?;
        let delay_left = inner.output_delay();
        let outbuf = vec![0.0; inner.output_frames_max() * CH];
        Ok(Self {
            inner,
            inbuf: Vec::new(),
            outbuf,
            delay_left,
            from,
            to,
        })
    }

    /// Output frames for `input_frames` input frames (rounded to nearest).
    pub fn output_len(&self, input_frames: u64) -> u64 {
        let num = u128::from(input_frames) * u128::from(self.to) + u128::from(self.from) / 2;
        (num / u128::from(self.from.max(1))) as u64
    }

    pub fn reset(&mut self) {
        self.inner.reset();
        self.inbuf.clear();
        self.delay_left = self.inner.output_delay();
    }

    fn run_chunk(&mut self, valid: usize, out: &mut Vec<f32>) -> Result<(), AudioError> {
        let need = self.inner.input_frames_next();
        if self.inbuf.len() < need * CH {
            self.inbuf.resize(need * CH, 0.0);
        }
        let out_max = self.outbuf.len() / CH;
        let input = InterleavedSlice::new(&self.inbuf[..need * CH], CH, need).map_err(rerr)?;
        let mut output =
            InterleavedSlice::new_mut(&mut self.outbuf[..], CH, out_max).map_err(rerr)?;
        let indexing = (valid < need).then(|| Indexing::new().partial_len(valid));
        let (_used, written) = self
            .inner
            .process_into_buffer(&input, &mut output, indexing.as_ref())
            .map_err(rerr)?;
        let skip = self.delay_left.min(written);
        self.delay_left -= skip;
        out.extend_from_slice(&self.outbuf[skip * CH..written * CH]);
        if valid < need {
            // partial chunk: the tail was zero padding
            self.inbuf.clear();
        } else {
            self.inbuf.drain(..need * CH);
        }
        Ok(())
    }

    /// Feed interleaved stereo input; appends all complete output chunks to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<(), AudioError> {
        self.inbuf.extend_from_slice(input);
        while self.inbuf.len() / CH >= self.inner.input_frames_next() {
            let need = self.inner.input_frames_next();
            self.run_chunk(need, out)?;
        }
        Ok(())
    }

    /// End of input: process what is left and drain the filter delay. The caller truncates
    /// to the exact expected length.
    pub fn flush(&mut self, out: &mut Vec<f32>) -> Result<(), AudioError> {
        let left = self.inbuf.len() / CH;
        if left > 0 {
            self.run_chunk(left, out)?;
        }
        self.inbuf.clear();
        let mut guard = 0;
        // Drain the delay plus one chunk of tail.
        let mut tail = self.inner.output_delay() + self.inner.output_frames_next();
        while tail > 0 && guard < 64 {
            let before = out.len();
            self.run_chunk(0, out)?;
            tail = tail.saturating_sub((out.len() - before) / CH);
            guard += 1;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_04_resamples_44k1_to_48k_with_expected_length_and_frequency() {
        let mut r = StreamResampler::new(44_100, 48_000).unwrap();
        let frames = 44_100;
        let input: Vec<f32> = (0..frames)
            .flat_map(|i| {
                let s = (i as f32 / 44_100.0 * 1000.0 * std::f32::consts::TAU).sin() * 0.5;
                [s, s]
            })
            .collect();
        let mut out = Vec::new();
        for chunk in input.chunks(2 * 777) {
            r.push(chunk, &mut out).unwrap();
        }
        r.flush(&mut out).unwrap();
        let expected = r.output_len(frames as u64) as usize;
        assert!(out.len() / 2 >= expected, "{} < {expected}", out.len() / 2);
        out.truncate(expected * 2);
        // zero crossings of 1 kHz over 1 s ≈ 2000
        let mut zc = 0;
        for w in out.chunks_exact(2).collect::<Vec<_>>().windows(2) {
            if (w[0][0] < 0.0) != (w[1][0] < 0.0) {
                zc += 1;
            }
        }
        assert!((1990..=2010).contains(&zc), "zero crossings {zc}");
        // the delay was removed: signal starts near the beginning
        let first = out.chunks_exact(2).position(|f| f[0].abs() > 0.1).unwrap();
        assert!(first < 20, "first audible frame {first}");
    }
}

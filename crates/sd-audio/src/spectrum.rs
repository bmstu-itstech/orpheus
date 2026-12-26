//! RT only copies interleaved output; windowing, FFT and publication run on the meter thread.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rtrb::{Consumer, Producer, RingBuffer};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};

const N: usize = 4096;
const BANDS: usize = 256;
const FLOOR: f32 = -72.0;

#[derive(Debug)]
pub(crate) struct Tap {
    visible: Arc<AtomicBool>,
    samples: Producer<f32>,
}

pub(crate) fn channel(visible: Arc<AtomicBool>) -> (Tap, Consumer<f32>) {
    let (samples, rx) = RingBuffer::new(N * 8);
    (Tap { visible, samples }, rx)
}

impl Tap {
    pub fn record(&mut self, stereo: &[f32]) {
        if self.visible.load(Ordering::Relaxed) {
            // Both producer and consumer move whole stereo frames; drop overflow, never wait.
            let _ = self.samples.push_partial_slice(stereo);
        }
    }
}

pub(crate) struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    history: Vec<f32>,
    window: Vec<f32>,
    buffer: Vec<Complex32>,
    scratch: Vec<Complex32>,
    bins: Vec<std::ops::Range<usize>>,
    active: bool,
}

impl Analyzer {
    pub fn new(rate: u32) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(N);
        let edge =
            |i: usize| 40.0 * 500.0_f32.powf(i as f32 / BANDS as f32) * N as f32 / rate as f32;
        let bins = (0..BANDS)
            .map(|i| {
                let a = edge(i).round().max(1.0) as usize;
                let b = edge(i + 1).round() as usize;
                a..b.max(a + 1).min(N / 2 + 1)
            })
            .collect();
        Self {
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            history: vec![0.0; N * 2],
            window: (0..N)
                .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())
                .collect(),
            buffer: vec![Complex32::default(); N],
            bins,
            active: false,
        }
    }

    pub fn reset(&mut self) -> bool {
        if self.active {
            self.history.fill(0.0);
        }
        std::mem::take(&mut self.active)
    }

    pub fn update(&mut self, rx: &mut Consumer<f32>) -> Option<Vec<f32>> {
        let n = rx.slots();
        if n == 0 {
            return None;
        }
        let kept = n.min(N * 2);
        if n > kept {
            rx.read_chunk(n - kept).ok()?.commit_all();
        }
        self.history.rotate_left(kept);
        rx.pop_entire_slice(&mut self.history[N * 2 - kept..])
            .ok()?;
        self.active = true;
        let mut bands = vec![0.0f32; BANDS];
        for ch in 0..2 {
            for (i, sample) in self.buffer.iter_mut().enumerate() {
                *sample = Complex32::new(self.history[2 * i + ch] * self.window[i], 0.0);
            }
            self.fft
                .process_with_scratch(&mut self.buffer, &mut self.scratch);
            for (band, bins) in bands.iter_mut().zip(&self.bins) {
                for k in bins.clone() {
                    *band = band.max(self.buffer[k].norm_sqr());
                }
            }
        }
        // Hann coherent gain = 1/2, plus factor 2 for the one-sided amplitude.
        for band in &mut bands {
            *band = (20.0 * (band.sqrt() * (4.0 / N as f32)).log10()).clamp(FLOOR, 0.0);
        }
        Some(bands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tap_is_idle_and_opposite_phase_channels_do_not_cancel() {
        let visible = Arc::new(AtomicBool::new(false));
        let (mut tap, mut rx) = channel(visible.clone());
        let rate = 44_100;
        let frequency = 64.0 * rate as f32 / N as f32;
        let stereo: Vec<_> = (0..N)
            .flat_map(|i| {
                let s = 0.5 * (std::f32::consts::TAU * 64.0 * i as f32 / N as f32).sin();
                [s, -s]
            })
            .collect();
        tap.record(&stereo);
        assert_eq!(rx.slots(), 0);
        visible.store(true, Ordering::Relaxed);
        tap.record(&stereo);
        let bands = Analyzer::new(rate).update(&mut rx).expect("one FFT window");
        let k = ((frequency / 40.0).ln() / 500.0f32.ln() * BANDS as f32) as usize;
        assert!((bands[k] + 6.02).abs() < 0.02);
        assert_eq!(bands[0], FLOOR);
    }
}

//! Small DSP building blocks, all RT-safe (no allocation after construction).

pub mod curve;
pub mod ducking;
pub mod env;
pub mod eq;
pub mod limiter;
pub mod signal;

pub use curve::{db_to_lin, fade_in, fade_out, interpolate, lin_to_db, pan_gains};
pub use ducking::DuckingProcessor;
pub use env::Env;
pub use eq::GraphicEq10;
pub use limiter::Limiter;

/// Fixed-length stereo delay line (CLK-04 / AUD-63 latency compensation on an output path).
#[derive(Debug)]
pub struct DelayLine {
    buf: Vec<f32>,
    pos: usize,
    frames: usize,
}

impl DelayLine {
    pub fn new(frames: usize) -> Self {
        Self {
            buf: vec![0.0; frames * 2],
            pos: 0,
            frames,
        }
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Delay interleaved stereo in place.
    pub fn process(&mut self, io: &mut [f32]) {
        if self.frames == 0 {
            return;
        }
        for frame in io.chunks_exact_mut(2) {
            let i = self.pos * 2;
            let (l, r) = (self.buf[i], self.buf[i + 1]);
            self.buf[i] = frame[0];
            self.buf[i + 1] = frame[1];
            frame[0] = l;
            frame[1] = r;
            self.pos = (self.pos + 1) % self.frames;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_63_delay_line_delays_by_exact_frames() {
        let mut d = DelayLine::new(3);
        let mut io: Vec<f32> = (1..=8).flat_map(|i| [i as f32, -(i as f32)]).collect();
        d.process(&mut io);
        assert_eq!(&io[..6], &[0.0; 6]);
        assert_eq!(io[6], 1.0);
        assert_eq!(io[7], -1.0);
        assert_eq!(io[14], 5.0);
    }
}

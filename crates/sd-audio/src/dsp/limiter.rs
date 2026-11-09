//! Brickwall look-ahead limiter (AUD-41). All buffers are allocated in [`Limiter::new`]; the
//! `process` path is allocation free.
//!
//! Algorithm (guaranteed no overshoot, smooth gain):
//! 1. `req[n] = min(1, ceiling / peak(x[n]))` — gain needed for the incoming frame;
//! 2. `m[n]` = minimum of `req` over the last `L` frames (monotonic deque, O(1) amortised);
//! 3. `e[n] = min(m[n], release(e[n-1]))` — exponential release, never above `m`;
//! 4. `s[n]` = moving average of `e` over `L` frames (linear attack ramps);
//! 5. output `x[n-L+1] · s[n]`. For a peak at `p`, `s[p+L-1]` averages values that are all
//!    `≤ req[p]`, so the delayed peak is scaled at least as much as required. A final clamp at
//!    the ceiling absorbs float rounding.

use super::curve::db_to_lin;

#[derive(Debug)]
pub struct Limiter {
    ceiling: f32,
    len: usize,
    // delay line (stereo interleaved), `len - 1` frames deep (plus one slot of slack)
    delay: Vec<f32>,
    delay_pos: usize,
    // monotonic deque of (value, frame index) for the sliding minimum
    dq_val: Vec<f32>,
    dq_idx: Vec<u64>,
    dq_head: usize,
    dq_len: usize,
    // moving average of the envelope
    avg_ring: Vec<f32>,
    avg_pos: usize,
    avg_sum: f64,
    env: f32,
    release_coef: f32,
    frame: u64,
    /// Lowest gain applied since the last [`Limiter::take_min_gain`] (for diagnostics/tests).
    min_gain: f32,
}

impl Limiter {
    /// `lookahead_frames` ≥ 1; `release_frames` is the time constant of the gain recovery.
    pub fn new(ceiling_db: f32, lookahead_frames: usize, release_frames: usize) -> Self {
        let len = lookahead_frames.max(1);
        let ceiling = db_to_lin(ceiling_db).clamp(1e-6, 1.0);
        let release_coef = if release_frames == 0 {
            1.0
        } else {
            1.0 - (-1.0 / release_frames as f32).exp()
        };
        Self {
            ceiling,
            len,
            delay: vec![0.0; len * 2],
            delay_pos: 0,
            dq_val: vec![1.0; len],
            dq_idx: vec![0; len],
            dq_head: 0,
            dq_len: 0,
            avg_ring: vec![1.0; len],
            avg_pos: 0,
            avg_sum: len as f64,
            env: 1.0,
            release_coef,
            frame: 0,
            min_gain: 1.0,
        }
    }

    pub fn ceiling(&self) -> f32 {
        self.ceiling
    }

    /// Latency introduced by the limiter, in frames.
    pub fn latency(&self) -> usize {
        self.len - 1
    }

    /// Same structural parameters (so state can be carried across graph rebuilds).
    pub fn same_shape(&self, other: &Self) -> bool {
        self.len == other.len
    }

    pub fn take_min_gain(&mut self) -> f32 {
        std::mem::replace(&mut self.min_gain, 1.0)
    }

    #[inline]
    fn push_min(&mut self, req: f32) -> f32 {
        let cap = self.len;
        // drop entries that left the window [frame - len + 1, frame]
        while self.dq_len > 0 && self.dq_idx[self.dq_head] + cap as u64 <= self.frame {
            self.dq_head = (self.dq_head + 1) % cap;
            self.dq_len -= 1;
        }
        // drop larger-or-equal values from the back
        while self.dq_len > 0 {
            let back = (self.dq_head + self.dq_len - 1) % cap;
            if self.dq_val[back] >= req {
                self.dq_len -= 1;
            } else {
                break;
            }
        }
        let slot = (self.dq_head + self.dq_len) % cap;
        self.dq_val[slot] = req;
        self.dq_idx[slot] = self.frame;
        self.dq_len += 1;
        self.dq_val[self.dq_head]
    }

    /// Process interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        let delay_frames = self.len - 1;
        for frame in buf.chunks_exact_mut(2) {
            let (l, r) = (frame[0], frame[1]);
            let peak = l.abs().max(r.abs());
            let req = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            let m = self.push_min(req);
            let released = self.env + (1.0 - self.env) * self.release_coef;
            self.env = m.min(released);
            // moving average over len frames
            self.avg_sum += f64::from(self.env) - f64::from(self.avg_ring[self.avg_pos]);
            self.avg_ring[self.avg_pos] = self.env;
            self.avg_pos = (self.avg_pos + 1) % self.len;
            let gain = ((self.avg_sum / self.len as f64) as f32).min(1.0);
            self.min_gain = self.min_gain.min(gain);
            // delay line
            let (dl, dr) = if delay_frames == 0 {
                (l, r)
            } else {
                let i = self.delay_pos * 2;
                let out = (self.delay[i], self.delay[i + 1]);
                self.delay[i] = l;
                self.delay[i + 1] = r;
                self.delay_pos = (self.delay_pos + 1) % delay_frames;
                out
            };
            let c = self.ceiling;
            frame[0] = (dl * gain).clamp(-c, c);
            frame[1] = (dr * gain).clamp(-c, c);
            self.frame += 1;
        }
        // Re-anchor the running sum periodically to avoid drift.
        if self.frame % 65_536 < (buf.len() / 2) as u64 {
            self.avg_sum = self.avg_ring.iter().map(|&v| f64::from(v)).sum();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_41_peaks_never_exceed_ceiling_and_clamp_rarely_engages() {
        let mut lim = Limiter::new(-1.0, 240, 4800);
        let ceiling = lim.ceiling();
        let mut buf = Vec::with_capacity(48_000 * 2);
        for i in 0..48_000 {
            let t = i as f32 / 48_000.0;
            // loud 220 Hz with sudden bursts
            let burst = if (i / 4000) % 2 == 0 { 4.0 } else { 0.5 };
            let s = (t * 220.0 * std::f32::consts::TAU).sin() * burst;
            buf.push(s);
            buf.push(-s);
        }
        let input = buf.clone();
        lim.process(&mut buf);
        let peak = buf.iter().fold(0.0f32, |a, &v| a.max(v.abs()));
        assert!(peak <= ceiling + 1e-6, "peak {peak} > ceiling {ceiling}");
        // count frames where the hard clamp changed the value noticeably
        let lat = lim.latency();
        let mut clamped = 0;
        for i in 0..(48_000 - lat) {
            let dry = input[(i) * 2];
            let wet = buf[(i + lat) * 2];
            if wet.abs() >= ceiling - 1e-6 && dry.abs() > 0.0 {
                clamped += 1;
            }
        }
        assert!(clamped < 50, "hard clamp engaged on {clamped} frames");
    }

    #[test]
    fn quiet_signal_passes_unchanged_after_latency() {
        let mut lim = Limiter::new(-1.0, 64, 1000);
        let mut buf: Vec<f32> = (0..512).map(|i| ((i as f32) * 0.01).sin() * 0.3).collect();
        let input = buf.clone();
        lim.process(&mut buf);
        let lat = lim.latency();
        for i in 0..(256 - lat) {
            assert!((buf[(i + lat) * 2] - input[i * 2]).abs() < 1e-6);
        }
    }
}

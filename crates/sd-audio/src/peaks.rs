//! Waveform peaks (AUD-50): multi-level (mip-map) min/max arrays computed in the background
//! and serialisable for caching (the cache itself belongs to `sd-storage`).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::decode::open_decoder;
use crate::error::AudioError;

/// Frames per bucket at level 0.
pub const BASE_BUCKET: u32 = 256;
const MAGIC: &[u8; 4] = b"ORPK";
const VERSION: u16 = 1;

/// One resolution level: per bucket the min and max of all channels, quantised to i16.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeakLevel {
    pub frames_per_bucket: u32,
    pub min: Vec<i16>,
    pub max: Vec<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peaks {
    pub sample_rate: u32,
    pub total_frames: u64,
    /// Level 0 is the finest; each next level halves the resolution.
    pub levels: Vec<PeakLevel>,
}

fn q(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

impl Peaks {
    /// The coarsest level that still has at least `buckets` buckets (for drawing at a width).
    pub fn level_for(&self, buckets: usize) -> Option<&PeakLevel> {
        self.levels
            .iter()
            .rev()
            .find(|l| l.min.len() >= buckets)
            .or_else(|| self.levels.first())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&VERSION.to_le_bytes());
        b.extend_from_slice(&self.sample_rate.to_le_bytes());
        b.extend_from_slice(&self.total_frames.to_le_bytes());
        b.extend_from_slice(&(self.levels.len() as u32).to_le_bytes());
        for l in &self.levels {
            b.extend_from_slice(&l.frames_per_bucket.to_le_bytes());
            b.extend_from_slice(&(l.min.len() as u32).to_le_bytes());
            for (mn, mx) in l.min.iter().zip(&l.max) {
                b.extend_from_slice(&mn.to_le_bytes());
                b.extend_from_slice(&mx.to_le_bytes());
            }
        }
        b
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AudioError> {
        let mut r = Reader { b: bytes, pos: 0 };
        if r.take(4)? != MAGIC {
            return Err(AudioError::InvalidPeaks("bad magic".into()));
        }
        let version = u16::from_le_bytes(r.array()?);
        if version != VERSION {
            return Err(AudioError::InvalidPeaks(format!(
                "unsupported version {version}"
            )));
        }
        let sample_rate = u32::from_le_bytes(r.array()?);
        let total_frames = u64::from_le_bytes(r.array()?);
        let n_levels = u32::from_le_bytes(r.array()?) as usize;
        if n_levels > 64 {
            return Err(AudioError::InvalidPeaks("too many levels".into()));
        }
        let mut levels = Vec::with_capacity(n_levels);
        for _ in 0..n_levels {
            let frames_per_bucket = u32::from_le_bytes(r.array()?);
            let len = u32::from_le_bytes(r.array()?) as usize;
            if len.saturating_mul(4) > bytes.len() {
                return Err(AudioError::InvalidPeaks("truncated level".into()));
            }
            let (mut min, mut max) = (Vec::with_capacity(len), Vec::with_capacity(len));
            for _ in 0..len {
                min.push(i16::from_le_bytes(r.array()?));
                max.push(i16::from_le_bytes(r.array()?));
            }
            levels.push(PeakLevel {
                frames_per_bucket,
                min,
                max,
            });
        }
        if r.pos != bytes.len() {
            return Err(AudioError::InvalidPeaks("trailing bytes".into()));
        }
        Ok(Self {
            sample_rate,
            total_frames,
            levels,
        })
    }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], AudioError> {
        let s = self
            .b
            .get(self.pos..self.pos + n)
            .ok_or_else(|| AudioError::InvalidPeaks("truncated".into()))?;
        self.pos += n;
        Ok(s)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AudioError> {
        let s = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }
}

/// Build the pyramid from level 0.
fn build_levels(base: PeakLevel) -> Vec<PeakLevel> {
    let mut levels = vec![base];
    while let Some(last) = levels.last() {
        if last.min.len() <= 1 {
            break;
        }
        let min = last
            .min
            .chunks(2)
            .map(|c| c.iter().copied().min().unwrap_or(0))
            .collect();
        let max = last
            .max
            .chunks(2)
            .map(|c| c.iter().copied().max().unwrap_or(0))
            .collect();
        let next = PeakLevel {
            frames_per_bucket: last.frames_per_bucket * 2,
            min,
            max,
        };
        levels.push(next);
    }
    levels
}

/// Decode `path` and compute peaks. Checks `cancel` between packets (NFR-14).
pub fn compute_peaks(path: &Path, cancel: &AtomicBool) -> Result<Peaks, AudioError> {
    let mut dec = open_decoder(path)?;
    let fmt = dec.format();
    let mut base = PeakLevel {
        frames_per_bucket: BASE_BUCKET,
        min: Vec::new(),
        max: Vec::new(),
    };
    let (mut lo, mut hi, mut in_bucket) = (f32::MAX, f32::MIN, 0u32);
    let mut total: u64 = 0;
    let mut buf = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(AudioError::Cancelled);
        }
        buf.clear();
        if dec.read(&mut buf)? == 0 {
            break;
        }
        for f in buf.chunks_exact(2) {
            lo = lo.min(f[0]).min(f[1]);
            hi = hi.max(f[0]).max(f[1]);
            in_bucket += 1;
            if in_bucket == BASE_BUCKET {
                base.min.push(q(lo));
                base.max.push(q(hi));
                (lo, hi, in_bucket) = (f32::MAX, f32::MIN, 0);
            }
        }
        total += (buf.len() / 2) as u64;
    }
    if in_bucket > 0 {
        base.min.push(q(lo));
        base.max.push(q(hi));
    }
    Ok(Peaks {
        sample_rate: fmt.sample_rate,
        total_frames: total,
        levels: build_levels(base),
    })
}

/// Player overview: average stereo power per time bin, not its loudest sample.
/// Compact pairs of bins if a decoder has no (or underestimates) frame count.
pub fn loudness_bars(path: &Path, cancel: &AtomicBool) -> Result<Vec<u8>, AudioError> {
    loudness_bars_progress(path, cancel, &mut |_| {})
}

/// Publish the decoded prefix on its final time axis while the rest is still loading.
pub fn loudness_bars_progress(
    path: &Path,
    cancel: &AtomicBool,
    preview: &mut dyn FnMut(Vec<u8>),
) -> Result<Vec<u8>, AudioError> {
    const BINS: usize = 512;
    crate::io::priority::analysis_turn(|| !cancel.load(Ordering::Relaxed))?;
    let mut dec = open_decoder(path)?;
    let mut span = dec
        .format()
        .total_frames
        .unwrap_or(0)
        .div_ceil(BINS as u64)
        .max(1);
    let mut bins: Vec<(f64, u64)> = Vec::with_capacity(BINS);
    let mut buf = Vec::new();
    let total = dec.format().total_frames.unwrap_or(0);
    let mut last = None;
    loop {
        crate::io::priority::analysis_turn(|| !cancel.load(Ordering::Relaxed))?;
        buf.clear();
        if dec.read(&mut buf)? == 0 {
            break;
        }
        for frame in buf.chunks_exact(2) {
            if bins.last().is_none_or(|b| b.1 == span) {
                if bins.len() == BINS {
                    for i in 0..BINS / 2 {
                        let (a, b) = (bins[2 * i], bins[2 * i + 1]);
                        bins[i] = (a.0 + b.0, a.1 + b.1);
                    }
                    bins.truncate(BINS / 2);
                    span *= 2;
                }
                bins.push((0., 0));
            }
            if let Some((sum, n)) = bins.last_mut() {
                *sum += f64::from(frame[0] * frame[0] + frame[1] * frame[1]) * 0.5;
                *n += 1;
            }
        }
        if bins.len() > 1
            && last.is_none_or(|t: std::time::Instant| {
                t.elapsed() >= std::time::Duration::from_millis(150)
            })
        {
            let mut bars = scale_loudness(&bins);
            if total > 0 {
                bars.resize(
                    (total.div_ceil(span).min(BINS as u64) as usize).max(bars.len()),
                    0,
                );
            }
            preview(bars);
            last = Some(std::time::Instant::now());
        }
    }
    Ok(scale_loudness(&bins))
}

fn scale_loudness(bins: &[(f64, u64)]) -> Vec<u8> {
    let db: Vec<_> = bins
        .iter()
        .map(|&(sum, n)| 10. * (sum / n as f64).max(1e-12).log10())
        .collect();
    let mut active: Vec<_> = db.iter().copied().filter(|v| *v > -65.).collect();
    if active.is_empty() {
        return vec![0; db.len()];
    }
    active.sort_by(f64::total_cmp);
    let q = |pct: usize| active[(active.len() - 1) * pct / 100];
    // Stretch compressed masters without amplifying noise or inventing dynamics
    // in a steady tone. Leave headroom for accents above the 95th percentile.
    let top = (q(95) + 2.).max(-35.);
    let bottom = (q(10) - 4.).min(top - 12.).max(-72.);
    db.into_iter()
        .map(|v| {
            ((v - bottom) / (top - bottom) * 255.)
                .clamp(0., 255.)
                .round() as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_50_peaks_roundtrip_and_reject_garbage() {
        let base = PeakLevel {
            frames_per_bucket: 256,
            min: vec![-100, -5, 0],
            max: vec![100, 7, 3],
        };
        let p = Peaks {
            sample_rate: 48_000,
            total_frames: 700,
            levels: build_levels(base),
        };
        assert_eq!(p.levels.len(), 3);
        assert_eq!(p.levels[1].min, vec![-100, 0]);
        assert_eq!(p.levels[2].max, vec![100]);
        let bytes = p.to_bytes();
        assert_eq!(Peaks::from_bytes(&bytes).unwrap(), p);
        assert!(Peaks::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        assert!(Peaks::from_bytes(b"nope").is_err());
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(Peaks::from_bytes(&extra).is_err());
    }
}

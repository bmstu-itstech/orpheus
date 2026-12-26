//! Bounded local descriptors for track-analysis plugins. Eight short spectral
//! snapshots per second; send aggregate energies, never PCM or a file path.
use crate::{decode::open_decoder, error::AudioError};
use rustfft::{FftPlanner, num_complex::Complex32};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub fn extract(path: &Path, cancel: &AtomicBool) -> Result<Vec<[f32; 6]>, AudioError> {
    extract_while(path, || !cancel.load(Ordering::Relaxed))
}

pub fn extract_while(
    path: &Path,
    mut enabled: impl FnMut() -> bool,
) -> Result<Vec<[f32; 6]>, AudioError> {
    const N: usize = 1024;
    crate::io::priority::analysis_turn(&mut enabled)?;
    let mut dec = open_decoder(path)?;
    let fmt = dec.format();
    let rate = u64::from(fmt.sample_rate.max(1));
    let hop = (rate / 8).max(N as u64);
    let mut span = rate.max(fmt.total_frames.unwrap_or(0).div_ceil(512));
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut window = vec![Complex32::default(); N];
    let hann: Vec<_> = (0..N)
        .map(|i| 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / N as f32).cos())
        .collect();
    let bands: Vec<_> = (1..N / 2)
        .map(|i| {
            [90., 250., 650., 1800., 5000.]
                .partition_point(|&hz| hz < i as f32 * rate as f32 / N as f32)
        })
        .collect();
    let mut rows: Vec<([f32; 6], u32)> = Vec::new();
    let mut frame = 0u64;
    let mut packet = Vec::new();
    loop {
        crate::io::priority::analysis_turn(&mut enabled)?;
        packet.clear();
        if dec.read(&mut packet)? == 0 {
            break;
        }
        for pair in packet.chunks_exact(2) {
            let pos = (frame % hop) as usize;
            if pos < N {
                window[pos] = Complex32::new(pair[0], pair[1]) * hann[pos];
                if pos == N - 1 {
                    fft.process_with_scratch(&mut window, &mut scratch);
                    let mut idx = (frame / span) as usize;
                    if idx >= 512 {
                        let mut reduced = Vec::with_capacity(256);
                        for chunk in rows.chunks(2) {
                            let (mut sum, mut count) = chunk[0];
                            if let Some((v, n)) = chunk.get(1) {
                                for b in 0..6 {
                                    sum[b] += v[b];
                                }
                                count += n;
                            }
                            reduced.push((sum, count));
                        }
                        rows = reduced;
                        span *= 2;
                        idx = (frame / span) as usize;
                    }
                    rows.resize_with(idx + 1, Default::default);
                    let (sum, count) = &mut rows[idx];
                    *count += 1;
                    for (j, &band) in bands.iter().enumerate() {
                        // Symmetric bin pair yields L+R power even for opposite-phase stereo.
                        let k = j + 1;
                        sum[band] += window[k].norm_sqr() + window[N - k].norm_sqr();
                    }
                }
            }
            frame += 1;
        }
    }
    Ok(rows
        .into_iter()
        .map(|(s, n)| {
            s.map(|v| {
                let power = v / (N as f32 * N as f32 * n.max(1) as f32);
                ((power.max(1e-8).log10() * 10. + 64.) / 64.).clamp(0., 1.)
            })
        })
        .collect())
}

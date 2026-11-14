//! Audio soak test: high voice load (32+ voices), dynamic ducking, graphic EQ,
//! fades and voice cycling across thousands of audio blocks.
//! Asserts zero underruns, bounded peaks, and no NaN/Inf samples.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Instant;

use common::*;
use sd_core::engines::{AudioEngine, LoopMode, Ramp};
use sd_model::TimeUs;
use sd_model::entities::{Curve, DuckingSettings};

#[test]
fn audio_soak_32_voices_ducking_eq_and_fades() {
    let dir = temp_dir("audio_soak");
    let num_wavs = 8;
    let files: Vec<_> = (0..num_wavs)
        .map(|k| {
            wav(
                &dir,
                &format!("soak_{k}.wav"),
                RATE,
                2,
                RATE * 10,
                sine(150.0 + 75.0 * k as f32, 0.08, RATE),
            )
        })
        .collect();

    let mut b = buses(true);
    // Configure 10-band EQ on Master (AUD-44)
    b.buses[0].eq = vec![1.5, -2.0, 3.0, -1.0, 0.5, -0.5, 2.0, -3.0, 1.0, 0.0];

    // Configure Ducking on Music triggered by SFX (AUD-36)
    let sfx_id = bus(&b, "SFX");
    if let Some(music_bus) = b.buses.iter_mut().find(|x| x.name == "Music") {
        music_bus.ducking = Some(DuckingSettings {
            enabled: true,
            source: sfx_id.clone(),
            threshold_db: -24.0,
            reduction_db: -12.0,
            attack_ms: 10.0,
            release_ms: 100.0,
        });
    }

    let (mut e, _) = engine_with(sd_audio::AudioConfig::default(), true);
    e.configure(&b, &sd_model::entities::Outputs::default())
        .unwrap();

    let music_id = bus(&b, "Music");

    let mut voices = Vec::new();
    for i in 0..32 {
        let target_bus = if i % 4 == 0 { &sfx_id } else { &music_id };
        let mut s = spec(&files[i % files.len()], target_bus);
        s.fade_in = Ramp::new(TimeUs::from_millis(200), Curve::EqualPower);
        s.looping = LoopMode::Forever;
        voices.push(e.start(s).unwrap());
    }

    // Determine duration: standard soak runs 300 blocks (~3.2s of audio),
    // or longer if ORPHEUS_SOAK_BLOCKS is set.
    let blocks: usize = std::env::var("ORPHEUS_SOAK_BLOCKS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300);

    let t0 = Instant::now();
    let mut total_rendered = 0;
    let block_size = 512;

    for block_idx in 0..blocks {
        // Dynamically alter voice parameters every few blocks to stress the RT graph
        if block_idx % 25 == 0 {
            let v = voices[block_idx % voices.len()];
            e.set_voice_gain(
                v,
                -6.0 - (block_idx % 12) as f32,
                Ramp::linear(TimeUs::from_millis(50)),
            );
        }
        if block_idx % 40 == 0 {
            let v = voices[(block_idx + 3) % voices.len()];
            e.seek(v, TimeUs::from_millis(((block_idx * 100) % 5000) as i64));
        }

        let out = e.render(block_size);
        total_rendered += block_size;

        // Verify output integrity
        for &sample in &out {
            assert!(!sample.is_nan(), "NaN sample detected at block {block_idx}");
            assert!(
                !sample.is_infinite(),
                "Inf sample detected at block {block_idx}"
            );
        }

        let p = peak(&out);
        assert!(p <= 1.05, "Peak exceeded ceiling at block {block_idx}: {p}");
    }

    let elapsed = t0.elapsed();
    let audio_secs = total_rendered as f64 / RATE as f64;
    let speedup = audio_secs / elapsed.as_secs_f64();

    eprintln!(
        "Audio soak: {audio_secs:.2}s audio (32 voices, EQ, Ducking) rendered in {elapsed:?} (x{speedup:.1} real-time)"
    );

    assert_eq!(
        e.engine().underruns(),
        0,
        "Buffer underruns occurred during soak"
    );
    assert!(
        speedup > 3.0,
        "Audio processing too slow: x{speedup:.1} real-time"
    );

    for v in voices {
        e.stop(v, Ramp::INSTANT);
    }
}

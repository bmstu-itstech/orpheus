//! AUD-01 / AUD-05 / AUD-50: decoding real codecs. Fixtures are generated with ffmpeg when it
//! is installed (skipped otherwise) — no media files live in the repository.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use common::*;
use sd_audio::decode::open_decoder;
use sd_audio::{compute_peaks, probe};
use sd_core::engines::{AudioEngine, AudioEvent};

fn encode(ff: &Path, src: &Path, dst: &Path, args: &[&str]) -> bool {
    let st = Command::new(ff)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(src)
        .args([
            "-metadata",
            "title=Test Tone",
            "-metadata",
            "artist=Orpheus",
        ])
        .args(args)
        .arg(dst)
        .status();
    st.map(|s| s.success()).unwrap_or(false)
}

fn fixtures() -> Option<(PathBuf, Vec<(&'static str, PathBuf)>)> {
    let ff = ffmpeg()?;
    let dir = temp_dir("formats");
    let src = wav(
        &dir,
        "src.wav",
        44_100,
        2,
        44_100 * 2,
        sine(440.0, 0.5, 44_100),
    );
    let mut out = Vec::new();
    for (name, ext, args) in [
        ("mp3", "mp3", vec!["-c:a", "libmp3lame", "-b:a", "128k"]),
        ("flac", "flac", vec!["-c:a", "flac"]),
        (
            "ogg",
            "ogg",
            vec!["-c:a", "vorbis", "-strict", "-2", "-ac", "2"],
        ),
        ("m4a", "m4a", vec!["-c:a", "aac", "-b:a", "128k"]),
        ("wav16", "wav", vec!["-c:a", "pcm_s16le"]),
    ] {
        let dst = dir.join(format!("t-{name}.{ext}"));
        if encode(&ff, &src, &dst, &args) {
            out.push((name, dst));
        } else {
            eprintln!("ffmpeg could not encode {name}; skipping that format");
        }
    }
    Some((dir, out))
}

#[test]
fn aud_01_05_decode_probe_and_play_common_formats() {
    let Some((_dir, files)) = fixtures() else {
        eprintln!("ffmpeg not found — skipping codec tests");
        return;
    };
    assert!(!files.is_empty());
    for (name, path) in &files {
        let info = probe(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(info.sample_rate, 44_100, "{name}");
        assert_eq!(info.channels, 2, "{name}");
        if let Some(d) = info.duration {
            assert!(
                (d.as_micros() - 2_000_000).abs() < 80_000,
                "{name}: duration {d:?}"
            );
        }
        if *name != "wav16" {
            assert_eq!(info.title.as_deref(), Some("Test Tone"), "{name}: {info:?}");
            assert_eq!(info.artist.as_deref(), Some("Orpheus"), "{name}");
        }
        // full decode
        let mut dec = open_decoder(path).unwrap();
        let mut buf = Vec::new();
        while dec.read(&mut buf).unwrap() > 0 {}
        let frames = buf.len() / 2;
        assert!(
            (frames as i64 - 88_200).abs() < 4_000,
            "{name}: {frames} frames"
        );
        let p = peak(&buf);
        assert!(p > 0.4 && p < 0.6, "{name}: peak {p}");
        // sample-accurate seek lands on the right content
        dec.seek(44_100).unwrap();
        let mut tail = Vec::new();
        while dec.read(&mut tail).unwrap() > 0 {}
        assert!(
            (tail.len() as i64 / 2 - 44_100).abs() < 4_000,
            "{name}: tail {}",
            tail.len() / 2
        );
        // peaks
        let pk = compute_peaks(path, &AtomicBool::new(false)).unwrap();
        assert!(pk.levels.len() > 5);
        assert!(
            pk.levels[0].max.iter().copied().max().unwrap() > 13_000,
            "{name}"
        );
    }
    // engine playback of each format (resampled 44.1 → 48 kHz)
    let (mut e, b) = engine(true);
    for (name, path) in &files {
        let v = e.start(spec(path, &bus(&b, "Music"))).unwrap();
        let (out, done) = render_until(
            &mut e,
            RATE * 4,
            |x| matches!(x, AudioEvent::VoiceFinished(id) if *id == v),
        );
        assert!(done, "{name} did not finish");
        assert!(peak(&out) > 0.4, "{name} silent");
    }
}

#[test]
fn aud_50_peaks_are_cancellable() {
    let dir = temp_dir("peaks");
    let f = wav(&dir, "p.wav", RATE, 1, RATE, sine(100.0, 0.5, RATE));
    let cancel = AtomicBool::new(true);
    assert_eq!(
        compute_peaks(&f, &cancel).unwrap_err(),
        sd_audio::AudioError::Cancelled
    );
    let pk = compute_peaks(&f, &AtomicBool::new(false)).unwrap();
    assert_eq!(pk.total_frames, RATE as u64);
    let back = sd_audio::Peaks::from_bytes(&pk.to_bytes()).unwrap();
    assert_eq!(back, pk);
    assert_eq!(pk.levels[0].min.len(), RATE.div_ceil(256));
}

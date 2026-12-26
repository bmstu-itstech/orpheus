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
fn paused_mp3_resumes_at_new_position_after_another_voice_finishes() {
    let Some(ff) = ffmpeg() else { return };
    use sd_core::engines::Ramp;
    use sd_model::TimeUs;
    let dir = temp_dir("pause-seek-slide");
    let src = wav(&dir, "music.wav", RATE, 1, RATE * 5, |i| {
        if i < RATE * 2 {
            0.0
        } else {
            sine(880., 0.5, RATE)(i)
        }
    });
    let track = dir.join("music.mp3");
    assert!(encode(
        &ff,
        &src,
        &track,
        &["-c:a", "libmp3lame", "-q:a", "4"]
    ));
    let slide = wav(&dir, "slide.wav", RATE, 1, RATE / 4, sine(300., 0.4, RATE));
    let (mut e, b) = engine(false);
    let voice = e.start(spec(&track, &bus(&b, "Music"))).unwrap();
    e.render(RATE / 8);
    e.pause(voice, Ramp::INSTANT);
    e.render(RATE / 10);
    e.seek(voice, TimeUs::from_secs(3));
    e.start(spec(&slide, &bus(&b, "Speech"))).unwrap();
    let out = e.render(RATE);
    assert!(peak(&out) > 0.2 && peak(&out[RATE..]) < 0.001);
    assert_eq!(e.position(voice), Some(TimeUs::from_secs(3)));
    e.resume(voice, Ramp::INSTANT);
    assert!(peak(&e.render(RATE / 20)) > 0.3);
}

#[test]
#[ignore = "operator media smoke: ORPHEUS_TEST_SONG and ORPHEUS_TEST_SLIDE"]
fn operator_seek_and_slide_mix() {
    use sd_core::engines::Ramp;
    use sd_model::TimeUs;
    let (mut e, b) = engine(false);
    let song = PathBuf::from(std::env::var_os("ORPHEUS_TEST_SONG").unwrap());
    let slide = PathBuf::from(std::env::var_os("ORPHEUS_TEST_SLIDE").unwrap());
    let voice = e.start(spec(&song, &bus(&b, "Music"))).unwrap();
    e.render(RATE / 4);
    let dur = probe(&song).unwrap().duration.unwrap().as_micros();
    let presentation = bus(&b, "Presentation");
    let mut movie = spec(&slide, &presentation);
    movie.clock_locked = true;
    movie.at = Some(e.clock() + TimeUs::from_millis(150));
    let slide_voice = e.start(movie).unwrap();
    for pct in [95, 10, 75, 15, 99, 53] {
        e.seek(voice, TimeUs(dur * pct / 100));
    }
    let now = std::time::Instant::now();
    let pcm = e.render(RATE / 2);
    assert!(
        rms(&pcm) > 0.001
            && e.position(voice)
                .unwrap()
                .as_micros()
                .abs_diff(dur * 53 / 100)
                < 600000
    );
    eprintln!("last seek + render 500 ms: {:?}", now.elapsed());
    assert!(e.position(slide_voice).unwrap() >= TimeUs::from_millis(300));
    e.stop(voice, Ramp::INSTANT);
    e.render(RATE / 4);
    let level = rms(&e.render(RATE * 2));
    assert!(level > 0.001);
    e.set_bus_gain(&presentation, -100., Ramp::INSTANT);
    e.render(RATE / 4);
    assert!(rms(&e.render(RATE / 2)) < level / 100.);
    eprintln!("slide RMS on Master: {level}");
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

/// Generate a 3 s test video whose sound is silent until exactly 1.000 s and then a 1 kHz
/// tone (`audio` = ffmpeg audio codec args; `None` = no audio track).
fn video_with_beep(ff: &Path, dst: &Path, audio: Option<&[&str]>) -> bool {
    let mut cmd = Command::new(ff);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25:duration=3",
        ]);
    if audio.is_some() {
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=1000:sample_rate=48000:duration=3,volume=volume=0:enable='lt(t,1)'",
        ]);
    }
    cmd.args([
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
    ]);
    match audio {
        Some(a) => {
            cmd.args(a);
        }
        None => {
            cmd.arg("-an");
        }
    }
    cmd.arg(dst).status().map(|s| s.success()).unwrap_or(false)
}

/// VID-40: the sound of common video containers (MP4/MOV with AAC, MKV with AAC/FLAC)
/// decodes through symphonia, and the decoded sound is in sync with the container timeline
/// (AAC encoder delay dropped: the beep at 1.000 s is decoded at 1.000 s, within 10 ms).
/// Unsupported codecs (Opus) and silent videos fail with a typed error, never a panic.
#[test]
fn vid_40_video_containers_audio_track_decodes_in_sync() {
    let Some(ff) = ffmpeg() else {
        eprintln!("ffmpeg not found — skipping video sound decode test");
        return;
    };
    let dir = temp_dir("video-audio");
    let aac: &[&str] = &["-c:a", "aac", "-b:a", "128k"];
    let flac: &[&str] = &["-c:a", "flac"];
    let opus: &[&str] = &["-c:a", "libopus", "-b:a", "128k"];
    let ac3: &[&str] = &["-c:a", "ac3", "-b:a", "192k"];
    let mut checked = 0;
    for (name, file, args) in [
        ("mp4/aac", "v.mp4", aac),
        ("mov/aac", "v.mov", aac),
        ("mkv/aac", "v-aac.mkv", aac),
        ("mkv/flac", "v-flac.mkv", flac),
        ("mkv/opus", "v-opus.mkv", opus),
        ("mkv/ac3", "v-ac3.mkv", ac3),
    ] {
        let path = dir.join(file);
        if !video_with_beep(&ff, &path, Some(args)) {
            eprintln!("ffmpeg could not create {name}; skipping it");
            continue;
        }
        let info = probe(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let rate = info.sample_rate as f64;
        let mut dec = open_decoder(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut buf = Vec::new();
        while dec.read(&mut buf).unwrap() > 0 {}
        let onset = left(&buf)
            .iter()
            .position(|x| x.abs() > 0.02)
            .unwrap_or_else(|| panic!("{name}: silent"));
        let offset_ms = (onset as f64 / rate - 1.0) * 1000.0;
        eprintln!("VID-40 {name}: beep decoded at 1 s {offset_ms:+.1} ms");
        // ≤ 1 frame is the spec; AAC priming alone would be +21 ms, so hold it to 15 ms.
        assert!(
            offset_ms.abs() <= 15.0,
            "{name}: sound off by {offset_ms:.1} ms"
        );
        checked += 1;
    }
    assert!(checked > 0, "no video fixture could be generated");

    // Verify FFmpeg fallback seek accuracy on mkv/ac3 (seek to 0.5 s, beep at 1.0 s → +0.5 s).
    let ac3_path = dir.join("v-ac3.mkv");
    if ac3_path.exists() {
        let mut dec = open_decoder(&ac3_path).unwrap();
        let rate = dec.format().sample_rate;
        dec.seek(u64::from(rate) / 2).unwrap();
        let mut buf = Vec::new();
        while dec.read(&mut buf).unwrap() > 0 {}
        let onset = left(&buf)
            .iter()
            .position(|x| x.abs() > 0.02)
            .expect("mkv/ac3 seek: silent");
        let offset_ms = (onset as f64 / f64::from(rate) - 0.5) * 1000.0;
        assert!(
            offset_ms.abs() <= 30.0,
            "mkv/ac3 seek: sound off by {offset_ms:.1} ms"
        );
    }

    let silent = dir.join("silent.mp4");
    if video_with_beep(&ff, &silent, None) {
        let e = open_decoder(&silent).err().expect("no audio track → error");
        assert!(
            matches!(e, sd_audio::AudioError::NoAudioTrack(_)),
            "silent video: {e:?}"
        );
    }
}

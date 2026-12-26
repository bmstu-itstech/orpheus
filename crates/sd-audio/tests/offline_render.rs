//! §19.1 "Аудио, офлайн-рендер": the real mixer graph rendered without a device.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Instant;

use common::*;
use sd_audio::AudioConfig;
use sd_core::engines::{AudioEngine, AudioEvent, LoopMode, Ramp, VoiceId};
use sd_model::TimeUs;
use sd_model::entities::Curve;

#[test]
fn last_seek_survives_a_saturated_command_queue() {
    let dir = temp_dir("deferred-seek");
    let f = wav(&dir, "music.wav", RATE, 1, RATE * 5, |_| 0.3);
    let (mut e, b) = engine(false);
    let music = bus(&b, "Music");
    let v = e.start(spec(&f, &music)).unwrap();
    e.render(RATE / 4);
    // The offline device only drains commands when rendered.
    for _ in 0..5000 {
        e.set_bus_gain(&music, 0., Ramp::INSTANT);
    }
    for sec in [1, 3, 2] {
        e.seek(v, TimeUs::from_secs(sec));
    }
    let samples = e.render(RATE / 4);
    assert!(rms(&samples) > 0.1);
    assert!((2_000_000..2_260_000).contains(&e.position(v).unwrap().as_micros()));
}

#[test]
fn aud_37_fades_gain_changes_seek_and_stop_are_click_free() {
    let dir = temp_dir("click");
    // DC is the worst case for gain steps: any discontinuity shows as a sample delta.
    let f = wav(&dir, "dc.wav", RATE, 1, RATE * 4, |_| 0.5);
    let (mut e, b) = engine(true);
    let mut s = spec(&f, &bus(&b, "Music"));
    s.fade_in = Ramp::new(TimeUs::from_millis(50), Curve::EqualPower);
    let v = e.start(s).unwrap();
    let mut out = e.render(RATE / 2);
    e.set_voice_gain(v, -20.0, Ramp::INSTANT); // still smoothed (RT-02)
    out.extend(e.render(RATE / 4));
    e.set_voice_gain(v, 0.0, Ramp::linear(TimeUs::from_millis(100)));
    out.extend(e.render(RATE / 4));
    e.seek(v, TimeUs::from_millis(2500)); // micro fade (AUD-23)
    out.extend(e.render(RATE / 4));
    e.pause(v, Ramp::linear(TimeUs::from_millis(20)));
    out.extend(e.render(RATE / 8));
    e.resume(v, Ramp::INSTANT);
    out.extend(e.render(RATE / 8));
    e.stop(v, Ramp::new(TimeUs::from_millis(200), Curve::EqualPower));
    out.extend(e.render(RATE / 2));
    let l = left(&out);
    let d = max_delta(&l);
    assert!(d < 0.01, "max sample delta {d} — click detected");
    // the fade-out ends in exact silence and the voice is released
    assert!(l[l.len() - RATE / 5..].iter().all(|&x| x == 0.0));
    let ev = e.poll();
    assert!(
        ev.contains(&AudioEvent::VoiceFinished(v)) || !e.is_alive(v),
        "{ev:?}"
    );
    assert!(!e.is_alive(v));
}

#[test]
fn paused_seek_burst_resumes_at_last_target_without_playing_stale_audio() {
    let dir = temp_dir("pause-seek-burst");
    let f = wav(&dir, "regions.wav", RATE, 1, RATE * 4, |i| {
        if i >= RATE * 3 { 0.6 } else { -0.4 }
    });
    let (mut e, b) = engine(false);
    let v = e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    e.render(RATE / 8);
    e.seek(v, TimeUs::from_secs(2));
    e.pause(v, Ramp::INSTANT);
    for ms in [2500, 1000, 2250, 3000] {
        e.seek(v, TimeUs::from_millis(ms));
    }
    let paused = e.render(RATE / 8);
    assert!(
        paused[paused.len() - 512..]
            .iter()
            .all(|s| s.abs() < 0.0001),
        "seek during the pause fade resumed playback"
    );
    e.resume(v, Ramp::INSTANT);
    let out = left(&e.render(RATE / 20));
    assert!(
        out[out.len() - 1] > 0.5,
        "last target audible in first 50 ms of rendered audio"
    );
    assert!(e.is_alive(v));
}

#[test]
fn seek_with_less_than_a_fade_buffered_plays_the_new_source() {
    let dir = temp_dir("seek-tail");
    let f = wav(&dir, "tail.wav", RATE, 1, RATE, |i| {
        if i < RATE / 2 { 0.4 } else { -0.4 }
    });
    let (mut e, b) = engine(false);
    let v = e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    e.render(RATE - RATE / 1000);
    e.seek(v, TimeUs::from_millis(250));
    let out = left(&e.render(RATE / 10));
    assert!(
        out[out.len() - 1] > 0.3,
        "the selected section must be audible"
    );
    assert!(e.is_alive(v));
}

#[test]
fn aud_37_hard_stop_uses_micro_fade() {
    let dir = temp_dir("hard");
    let f = wav(&dir, "dc.wav", RATE, 2, RATE, |_| 0.8);
    let (mut e, b) = engine(false);
    let v = e.start(spec(&f, &bus(&b, "SFX"))).unwrap();
    let mut out = e.render(4800);
    e.stop(v, Ramp::INSTANT);
    out.extend(e.render(4800));
    let l = left(&out);
    assert!(l[4799] > 0.7, "voice audible before the stop");
    assert!(
        max_delta(&l[4790..]) < 0.8 / 200.0,
        "hard stop must still ramp over ~5 ms"
    );
    assert_eq!(*l.last().unwrap(), 0.0);
}

/// Index of the first frame (left channel) whose magnitude exceeds `thr`.
fn first_above(l: &[f32], thr: f32) -> Option<usize> {
    l.iter().position(|x| x.abs() > thr)
}

#[test]
fn aud_32_equal_power_crossfade_keeps_rms_constant() {
    let dir = temp_dir("xfade");
    let a = wav(&dir, "a.wav", RATE, 1, RATE * 3, sine(440.0, 0.4, RATE));
    let bb = wav(&dir, "b.wav", RATE, 1, RATE * 3, sine(620.0, 0.4, RATE));
    let render = |curve: Curve| {
        let (mut e, b) = engine(false);
        let music = bus(&b, "Music");
        let t0 = e.clock() + TimeUs::from_millis(100);
        let mut sa = spec(&a, &music);
        sa.at = Some(t0);
        sa.fade_out = Ramp::new(TimeUs::from_secs(1), curve);
        let mut sb = spec(&bb, &music);
        sb.at = Some(t0 + TimeUs::from_secs(2)); // crossfade = 1 s before A's end
        sb.fade_in = Ramp::new(TimeUs::from_secs(1), curve);
        e.start(sa).unwrap();
        e.start(sb).unwrap();
        let start = t0.to_samples(RATE_U32) as usize - e.clock().to_samples(RATE_U32) as usize;
        let out = left(&e.render(RATE * 4));
        let win = 2400;
        (1..12)
            .map(|k| rms(&out[start + RATE / 2 + k * RATE / 6..][..win]))
            .map(|r| 20.0 * r.log10())
            .collect::<Vec<f32>>()
    };
    let ep = render(Curve::EqualPower);
    let (lo, hi) = ep
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
    assert!(
        hi - lo < 1.0,
        "equal-power RMS varies by {} dB: {ep:?}",
        hi - lo
    );
    let lin = render(Curve::Linear);
    let (lo, hi) = lin
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
    assert!(
        hi - lo > 2.0,
        "linear crossfade should dip ~3 dB, got {} dB",
        hi - lo
    );
}

#[test]
fn aud_31_gapless_scheduling_is_sample_exact() {
    let dir = temp_dir("gapless");
    let n = 4800usize;
    let a = wav(&dir, "a.wav", RATE, 2, n, |_| 0.25);
    let bb = wav(&dir, "b.wav", RATE, 2, n, |_| 0.5);
    let (mut e, b) = engine(false);
    let music = bus(&b, "Music");
    let base = e.clock().to_samples(RATE_U32) as usize;
    let at_a = base + 1000;
    let mut sa = spec(&a, &music);
    sa.at = Some(TimeUs::from_samples(at_a as u64, RATE_U32));
    // from_samples floors; make sure the µs value maps back to the same frame
    assert_eq!(sa.at.unwrap().to_samples(RATE_U32) as usize, at_a);
    let mut sb = spec(&bb, &music);
    sb.at = Some(TimeUs::from_samples((at_a + n) as u64, RATE_U32));
    e.start(sa).unwrap();
    e.start(sb).unwrap();
    let l = left(&e.render(3 * n));
    let off = 1000;
    assert_eq!(l[off - 1], 0.0);
    assert!(
        l[off..off + n].iter().all(|&x| (x - 0.25).abs() < 1e-6),
        "A not exact"
    );
    assert!(
        l[off + n..off + 2 * n]
            .iter()
            .all(|&x| (x - 0.5).abs() < 1e-6),
        "gap or overlap at A→B"
    );
    assert_eq!(l[off + 2 * n], 0.0);
}

#[test]
fn aud_41_master_limiter_keeps_peaks_below_ceiling() {
    let dir = temp_dir("limiter");
    let f = wav(&dir, "loud.wav", RATE, 2, RATE, sine(220.0, 0.9, RATE));
    let (mut e, b) = engine(true);
    for _ in 0..8 {
        e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    }
    let out = e.render(RATE);
    let ceiling = 10f32.powf(-1.0 / 20.0);
    let p = peak(&out);
    assert!(p <= ceiling + 1e-6, "peak {p} above ceiling {ceiling}");
    assert!(p > 0.8, "limited signal should still be loud ({p})");
}

#[test]
fn nfr_01_go_to_first_sample_of_preloaded_voice_within_30ms() {
    let dir = temp_dir("latency");
    let f = wav(&dir, "cue.wav", RATE, 2, RATE * 20, |_| 0.5);
    let (mut e, b) = engine(true);
    let s = spec(&f, &bus(&b, "SFX"));
    e.preload(&s).unwrap();
    let ev = wait_preloaded(&mut e);
    assert!(
        ev.iter()
            .any(|x| matches!(x, AudioEvent::Preloaded { ok: true, .. })),
        "{ev:?}"
    );
    e.render(512 * 4);
    let go = e.clock().to_samples(RATE_U32);
    e.start(s).unwrap();
    let mut out = Vec::new();
    for _ in 0..4 {
        out.extend(e.process_block_vec(512));
    }
    let first = first_above(&left(&out), 0.01).expect("no sound");
    let latency_ms = first as f64 * 1000.0 / RATE as f64;
    assert_eq!(e.clock().to_samples(RATE_U32) - go, 2048);
    assert!(
        first < 512 * 2,
        "sound must start in block k or k+1, started at frame {first}"
    );
    assert!(latency_ms <= 30.0, "GO latency {latency_ms} ms");
}

trait BlockExt {
    fn process_block_vec(&mut self, frames: usize) -> Vec<f32>;
}
impl BlockExt for sd_audio::OfflineAudioEngine {
    /// Raw device-like block, no IO waiting (a preloaded voice must not need it).
    fn process_block_vec(&mut self, frames: usize) -> Vec<f32> {
        let mut v = vec![0.0; frames * 2];
        self.process_block(&mut v);
        v
    }
}

#[test]
fn nfr_02_proxy_32_stereo_voices_with_fades_render_faster_than_real_time() {
    let dir = temp_dir("load");
    let files: Vec<_> = (0..8)
        .map(|k| {
            wav(
                &dir,
                &format!("n{k}.wav"),
                RATE,
                2,
                RATE * 6,
                sine(200.0 + 50.0 * k as f32, 0.05, RATE),
            )
        })
        .collect();
    let (mut e, b) = engine(true);
    let music = bus(&b, "Music");
    let mut ids = Vec::new();
    for i in 0..32 {
        let mut s = spec(&files[i % files.len()], &music);
        s.fade_in = Ramp::new(TimeUs::from_millis(500), Curve::EqualPower);
        s.fade_out = Ramp::new(TimeUs::from_secs(1), Curve::SCurve);
        ids.push(e.start(s).unwrap());
    }
    let audio_secs = 5.0;
    let t = Instant::now();
    let out = e.render((audio_secs * RATE as f64) as usize);
    let wall = t.elapsed().as_secs_f64();
    eprintln!(
        "32 voices: {audio_secs} s rendered in {wall:.3} s (x{:.1} real time)",
        audio_secs / wall
    );
    assert!(wall < audio_secs, "slower than real time: {wall} s");
    assert!(peak(&out) > 0.1);
    assert_eq!(e.engine().underruns(), 0, "ring buffer underruns");
    for id in ids {
        e.stop(id, Ramp::INSTANT);
    }
}

#[test]
fn aud_66_voice_limit_steals_oldest_with_fade() {
    let dir = temp_dir("limit");
    let f = wav(&dir, "x.wav", RATE, 1, RATE * 5, |_| 0.1);
    let cfg = AudioConfig {
        max_voices: 4,
        ..Default::default()
    };
    let (mut e, b) = engine_with(cfg, true);
    let ids: Vec<VoiceId> = (0..5)
        .map(|_| e.start(spec(&f, &bus(&b, "Music"))).unwrap())
        .collect();
    let (_, found) = render_until(&mut e, RATE, |ev| *ev == AudioEvent::VoiceFinished(ids[0]));
    assert!(found, "stolen voice must finish after its fade");
    assert!(!e.is_alive(ids[0]));
    assert!(ids[1..].iter().all(|&v| e.is_alive(v)));
}

#[test]
fn aud_66_voice_limit_event_is_emitted() {
    let dir = temp_dir("limit2");
    let f = wav(&dir, "x.wav", RATE, 1, RATE, |_| 0.1);
    let cfg = AudioConfig {
        max_voices: 2,
        ..Default::default()
    };
    let (mut e, b) = engine_with(cfg, true);
    let first = e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    assert!(e.poll().contains(&AudioEvent::VoiceLimit { stolen: first }));
}

#[test]
fn clk_02_position_duration_seek_and_loops() {
    let dir = temp_dir("pos");
    let f = wav(&dir, "t.wav", RATE, 1, RATE * 4, |_| 0.2);
    let (mut e, b) = engine(false);
    let mut s = spec(&f, &bus(&b, "Music"));
    s.start = TimeUs::from_millis(500);
    let v = e.start(s).unwrap();
    e.render(RATE);
    assert_eq!(e.duration(v), Some(TimeUs::from_secs(4)));
    let p = e.position(v).unwrap();
    assert!((p.as_micros() - 1_500_000).abs() < 25_000, "position {p:?}");
    e.seek(v, TimeUs::from_millis(3000));
    e.render(RATE / 10);
    let p = e.position(v).unwrap();
    assert!(
        (p.as_micros() - 3_100_000).abs() < 30_000,
        "after seek {p:?}"
    );
    e.pause(v, Ramp::linear(TimeUs::from_millis(10)));
    e.render(RATE / 10);
    let p1 = e.position(v).unwrap();
    e.render(RATE / 10);
    assert_eq!(e.position(v).unwrap(), p1, "paused voice must not advance");
    let (_, done) = render_until(&mut e, RATE * 3, |x| *x == AudioEvent::VoiceFinished(v));
    assert!(!done, "paused voice must not finish");

    // Times(2) of a 0.5 s range ends after 1 s
    let mut s = spec(&f, &bus(&b, "Music"));
    s.end = Some(TimeUs::from_millis(500));
    s.looping = LoopMode::Times(2);
    let v2 = e.start(s).unwrap();
    let (out, done) = render_until(&mut e, RATE * 2, |x| *x == AudioEvent::VoiceFinished(v2));
    assert!(done);
    let audible = left(&out).iter().filter(|x| x.abs() > 0.1).count();
    assert!(
        (audible as i64 - RATE as i64).abs() < 600,
        "looped twice: {audible} frames"
    );
}

#[test]
fn aud_04_resampled_file_keeps_duration() {
    let dir = temp_dir("rs");
    let f = wav(&dir, "cd.wav", 44_100, 2, 44_100, sine(1000.0, 0.3, 44_100));
    let (mut e, b) = engine(false);
    let v = e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    let (out, done) = render_until(&mut e, RATE * 2, |x| *x == AudioEvent::VoiceFinished(v));
    assert!(done);
    let l = left(&out);
    let first = l.iter().position(|x| x.abs() > 0.01).unwrap();
    let last = l.iter().rposition(|x| x.abs() > 0.01).unwrap();
    let len = last - first;
    assert!(
        (len as i64 - RATE as i64).abs() < 100,
        "resampled length {len}"
    );
}

#[test]
fn aud_40_65_bus_mute_solo_gain_and_test_signal() {
    let (mut e, b) = engine(false);
    let music = bus(&b, "Music");
    let speech = bus(&b, "Speech");
    e.test_signal(&music, Some(sd_model::command::TestSignal::Sine));
    let l = left(&e.render(RATE / 10));
    let p = peak(&l[2400..]);
    assert!((p - 0.1259).abs() < 0.002, "test sine at −18 dBFS, got {p}");
    e.set_bus_gain(&music, -6.0206, Ramp::INSTANT);
    let p = peak(&left(&e.render(RATE / 10))[2400..]);
    assert!((p - 0.063).abs() < 0.002, "{p}");
    e.set_bus_solo(&speech, true);
    let l = left(&e.render(RATE / 10));
    assert!(peak(&l[2400..]) < 1e-6, "solo on another bus mutes Music");
    assert!(max_delta(&l) < 0.01);
    e.set_bus_solo(&speech, false);
    e.render(RATE / 10);
    e.set_bus_mute(&music, true);
    assert!(peak(&left(&e.render(RATE / 10))[2400..]) < 1e-6);
    e.set_bus_mute(&music, false);
    e.test_signal(&music, Some(sd_model::command::TestSignal::PinkNoise));
    let l = left(&e.render(RATE / 2));
    assert!(rms(&l[RATE / 10..]) > 0.01);
    e.test_signal(&music, None);
    assert!(peak(&left(&e.render(RATE / 10))[2400..]) < 1e-6);
}

#[test]
fn master_spectrum_follows_output_tone_and_master_mute() {
    use std::{sync::atomic::Ordering, thread, time::Duration};
    let hub = sd_core::telemetry::TelemetryHub::new();
    let mut e = sd_audio::OfflineAudioEngine::new(AudioConfig::default(), hub.clone()).unwrap();
    let b = buses(false);
    e.configure(&b, &Default::default()).unwrap();
    e.test_signal(&bus(&b, "Music"), Some(sd_model::command::TestSignal::Sine));
    hub.spectrum_visible.store(true, Ordering::Relaxed);
    let wait = |e: &mut sd_audio::OfflineAudioEngine, muted| {
        let start = Instant::now();
        loop {
            e.render(4096);
            thread::sleep(Duration::from_millis(10));
            if let Some(bands) = hub.master_spectrum.get() {
                if bands.len() == 256 {
                    if muted && bands.iter().all(|db| *db == -72.0) {
                        break;
                    }
                    // FFT resolution and rounding of narrow band edges allow adjacent bins.
                    let k = (25.0_f32.ln() / 500.0_f32.ln() * bands.len() as f32) as usize;
                    let peak = bands[k - 2..=k + 2].iter().copied().fold(-72., f32::max);
                    if !muted
                        && (-20.0..-17.5).contains(&peak)
                        && bands.iter().all(|db| *db <= peak)
                    {
                        break;
                    }
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(2),
                "{:?}",
                hub.master_spectrum.get()
            );
        }
    };
    wait(&mut e, false);
    e.set_bus_mute(&bus(&b, "Master"), true);
    wait(&mut e, true);
}

#[test]
fn aud_52_meters_are_published_to_telemetry() {
    let dir = temp_dir("meter");
    let f = wav(&dir, "m.wav", RATE, 2, RATE * 3, sine(300.0, 0.5, RATE));
    let hub = sd_core::telemetry::TelemetryHub::new();
    let mut e = sd_audio::OfflineAudioEngine::new(AudioConfig::default(), hub.clone()).unwrap();
    let b = buses(true);
    e.configure(&b, &Default::default()).unwrap();
    e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    for _ in 0..10 {
        e.render(RATE / 10);
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let m = hub.snapshot_meters();
    let music = m.get("Music").expect("Music meter");
    assert!(
        music.peak_hold[0] > 0.45 && music.peak_hold[0] < 0.55,
        "{music:?}"
    );
    assert!(music.rms[0] > 0.2, "{music:?}");
    assert!(m.get("Speech").is_some_and(|s| s.peak[0] == 0.0));
}

#[test]
fn aud_05_missing_file_is_a_typed_error_not_a_panic() {
    let (mut e, b) = engine(true);
    let err = e
        .start(spec(
            std::path::Path::new("/nope/missing.wav"),
            &bus(&b, "Music"),
        ))
        .unwrap_err();
    assert!(
        matches!(err, sd_core::engines::EngineError::NotFound(_)),
        "{err:?}"
    );
    // a file that exists but is not audio fails asynchronously with VoiceFailed
    let dir = temp_dir("bad");
    let p = dir.join("bad.wav");
    std::fs::write(&p, b"this is not audio").unwrap();
    let v = e.start(spec(&p, &bus(&b, "Music"))).unwrap();
    let (_, failed) = render_until(
        &mut e,
        RATE,
        |x| matches!(x, AudioEvent::VoiceFailed(id, _) if *id == v),
    );
    assert!(failed);
    assert!(!e.is_alive(v));
}

/// VID-40 / CLK-03: a clock-locked voice (video sound) that cannot start at its planned time
/// skips the late part and plays what the picture shows at that moment; an ordinary voice
/// starts late from the beginning (never skips audio, AUD-31).
#[test]
fn vid_40_clock_locked_voice_skips_late_part_to_stay_on_the_clock() {
    let dir = temp_dir("locked");
    // A ramp: the sample value tells which file frame is playing.
    let n = RATE * 2;
    let f = wav(&dir, "ramp.wav", RATE, 2, n, |i| i as f32 / n as f32 * 0.5);
    let file_frame = |v: f32| (v / 0.5 * n as f32).round() as i64;
    let late = 4_800u64; // planned start 100 ms in the past (decoder was slow)
    for locked in [true, false] {
        let (mut e, b) = engine(false);
        e.render(RATE / 4);
        let now = e.clock().to_samples(RATE_U32);
        let mut s = spec(&f, &bus(&b, "SFX"));
        s.at = Some(TimeUs::from_samples(now - late, RATE_U32));
        s.clock_locked = locked;
        e.start(s).unwrap();
        // The virtual clock runs faster than real IO. Buffer the simulated 100 ms
        // lateness plus the observation block before advancing it.
        e.wait_for_io(late as usize + 2048);
        let l = left(&e.render(RATE / 2));
        // after the anti-click fade-in (5 ms) the content is the planned position
        let k = 1_000usize;
        let got = file_frame(l[k]);
        let expected = if locked {
            (late as usize + k) as i64
        } else {
            k as i64
        };
        assert!(
            (got - expected).abs() <= 2,
            "locked={locked}: plays file frame {got}, expected {expected}"
        );
        // no click on entry mid-signal (micro fade-in)
        assert!(max_delta(&l[..k]) < 0.01, "locked={locked}: click on start");
    }
}

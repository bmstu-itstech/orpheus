//! VID-40 end to end with real files: a test video with a sound track (generated with
//! `ffmpeg -f lavfi`, skipped when ffmpeg is absent) played by the real Show Runner and the
//! real audio engine (offline). The fake video engine's clock follows the audio master clock
//! block by block, so the picture's planned start is known exactly; the sound must be heard
//! where the picture is (spec: ≤ 1 frame).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use common::*;
use sd_app::offline::OfflineShow;
use sd_core::clock::ManualClock;
use sd_core::engines::LayerSlot;
use sd_engine::testing::{CallLog, FakeDocs, FakeVideo};
use sd_model::cue::{Cue, CueState, kinds};
use sd_model::entities::AssetKind;
use sd_model::ids::AssetId;
use sd_model::{AlertLevel, CommandPayload as C, CueRef, Document, TimeUs};
use serde_json::json;

/// One frame at 25 fps — the sync tolerance of the spec.
const FRAME_MS: f64 = 40.0;

fn ffmpeg() -> Option<PathBuf> {
    let ok = |p: &Path| {
        Command::new(p)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    [
        PathBuf::from("/opt/homebrew/bin/ffmpeg"),
        PathBuf::from("ffmpeg"),
    ]
    .into_iter()
    .find(|p| ok(p))
}

/// `secs`-long 25 fps test video; its sound is silent until exactly `beep_at` s, then a
/// 1 kHz tone (amplitude 0.5). `audio` = ffmpeg audio codec args, `None` = no audio track.
fn video(
    ff: &Path,
    root: &Path,
    name: &str,
    secs: f64,
    beep_at: f64,
    audio: Option<&[&str]>,
) -> String {
    std::fs::create_dir_all(root.join("media")).unwrap();
    let rel = format!("media/{name}");
    let mut cmd = Command::new(ff);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
    ])
    .arg(format!("testsrc2=size=320x240:rate=25:duration={secs}"));
    if let Some(a) = audio {
        cmd.args(["-f", "lavfi", "-i"])
            .arg(format!(
                "sine=frequency=1000:sample_rate=48000:duration={secs},volume=volume=4:precision=float,volume=volume=0:enable='lt(t,{beep_at})'"
            ))
            .args(["-pix_fmt", "yuv420p", "-c:v", "libx264", "-preset", "ultrafast"])
            .args(a);
    } else {
        cmd.args([
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-an",
        ]);
    }
    let ok = cmd
        .arg(root.join(&rel))
        .stdin(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "ffmpeg could not create {name}");
    rel
}

const AAC: &[&str] = &["-c:a", "aac", "-b:a", "192k"];

/// Offline show with a fake video engine on the audio clock; returns its planned starts.
fn av_show(
    root: &Path,
    doc: Arc<Document>,
) -> (
    OfflineShow,
    CallLog,
    Arc<std::sync::Mutex<std::collections::HashMap<LayerSlot, TimeUs>>>,
) {
    let clock = ManualClock::new();
    let calls: CallLog = Arc::default();
    let mut video = FakeVideo::new(clock.clone(), calls.clone());
    video.video_duration = TimeUs::from_secs(3);
    let planned = Arc::clone(&video.planned);
    let docs = FakeDocs::new(calls.clone(), 5);
    let mut s = OfflineShow::with_engines(root, doc, Box::new(video), Box::new(docs)).unwrap();
    s.on_block(move |d| clock.advance(d));
    (s, calls, planned)
}

/// First moment (show time) after `from` where the sound exceeds a quarter of the tone.
fn onset(show: &OfflineShow, from: TimeUs) -> Option<TimeUs> {
    let rate = f64::from(show.sample_rate());
    let start = (from.as_secs_f64() * rate) as usize;
    show.samples
        .chunks_exact(2)
        .skip(start)
        .position(|f| f[0].abs() > 0.1)
        .map(|i| TimeUs(((start + i) as f64 / rate * 1e6) as i64))
}

fn ms_between(a: TimeUs, b: TimeUs) -> f64 {
    (a - b).as_secs_f64() * 1000.0
}

#[test]
fn vid_40_video_sound_is_heard_where_the_picture_is() {
    let Some(ff) = ffmpeg() else {
        eprintln!("ffmpeg not found — skipping VID-40 real-file test");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (root, doc) = project(dir.path(), |root, d| {
        let clip = video(&ff, root, "clip.mp4", 3.0, 1.0, Some(AAC));
        add_asset(d, "clip", AssetKind::Video, &clip);
        let clip2 = video(&ff, root, "clip2.mov", 3.0, 1.0, Some(AAC));
        add_asset(d, "clip2", AssetKind::Video, &clip2);
        push(
            d,
            vec![
                Cue::new(kinds::MEDIA, "Ролик")
                    .with_number("1")
                    .with_params(json!({"asset":"clip","screen":"Main","layer":1})),
                Cue::new(kinds::MEDIA, "Ролик 2")
                    .with_number("2")
                    .with_params(
                        json!({"asset":"clip2","screen":"Main","layer":1,"volume_db":-6.0}),
                    ),
            ],
        );
    });
    let slot = LayerSlot {
        screen: doc.screens[0].id.clone(),
        layer: 0,
    };
    let (mut show, _calls, planned) = av_show(&root, Arc::clone(&doc));
    show.wait_preloads(); // cue 1 is armed (VID-30): decoder + sound preloaded

    // 1. GO on the armed cue: the beep 1.000 s into the clip is heard 1.000 s after the
    //    picture's planned first frame.
    show.command(C::CueStart {
        cue: CueRef::number("1"),
    })
    .unwrap();
    let t_go = show.now();
    show.run_for(secs(1.6));
    let p = planned.lock().unwrap().get(&slot).copied().unwrap();
    let beep = onset(&show, t_go).expect("the video's sound is heard");
    let off = ms_between(beep, p + secs(1.0));
    eprintln!(
        "VID-40 armed GO: picture planned +{:.1} ms after GO, beep {off:+.2} ms from the picture",
        ms_between(p, t_go)
    );
    // Measured ≈ +7.6 ms = 2.7 ms test signal (lavfi switches the tone on at its 1024-sample
    // frame boundary) + 5 ms look-ahead of the master limiter (AUD-41). Spec: ≤ 1 frame.
    assert!(off.abs() <= 10.0, "A/V offset {off:.2} ms");
    assert!(ms_between(p, t_go) <= 2.0 * FRAME_MS, "GO → picture lead");
    assert!(
        show.rms(t_go, p + secs(0.95)) < 0.01,
        "silent part of the track is silent"
    );
    assert!(
        show.rms(p + secs(1.1), p + secs(1.5)) > 0.2,
        "tone at full level on Master"
    );

    // 2. Pause for 0.7 s right before a beep, then resume: still in sync after the pause.
    show.command(C::LayerSeek {
        screen: doc.screens[0].id.as_str().into(),
        layer: "1".into(),
        position_us: secs(0.3),
    })
    .unwrap();
    let t_seek = show.now();
    show.run_for(secs(0.3));
    show.command(C::PauseAll).unwrap();
    show.run_for(secs(0.7));
    show.command(C::ResumeAll).unwrap();
    let t_resume = show.now();
    show.run_for(secs(1.0));
    // media 0.3 s at t_seek; paused at media 0.6 s; resumed at t_resume → beep (1.0 s) at
    // t_resume + 0.4 s.
    let beep = onset(&show, t_seek + secs(0.05)).expect("beep after seek + pause");
    let off = ms_between(beep, t_resume + secs(0.4));
    eprintln!("VID-40 after seek + global pause/resume: beep {off:+.2} ms from the picture");
    assert!(
        off.abs() <= FRAME_MS,
        "A/V offset after seek/pause {off:.2} ms"
    );
    show.run_for(secs(1.6)); // 2.4 s of the clip were left at the resume
    assert_eq!(
        show.runner.cue_state(&doc.sequences[0].children[0].id),
        CueState::Finished
    );

    // 3. Second clip (MOV, −6 dB) through the same path; quieter by 6 dB.
    show.wait_preloads();
    show.command(C::CueStart {
        cue: CueRef::number("2"),
    })
    .unwrap();
    let t_go = show.now();
    show.run_for(secs(1.6));
    let p = planned.lock().unwrap().get(&slot).copied().unwrap();
    let beep = onset(&show, t_go).expect("MOV sound heard");
    let off = ms_between(beep, p + secs(1.0));
    eprintln!("VID-40 MOV: beep {off:+.2} ms from the picture");
    assert!(off.abs() <= 10.0, "A/V offset {off:.2} ms");
    let rms = show.rms(p + secs(1.1), p + secs(1.5));
    assert!((0.14..0.2).contains(&rms), "−6 dB: rms {rms}");
    assert!(
        show.alerts().iter().all(|a| a.level == AlertLevel::Info),
        "{:?}",
        show.alerts()
    );
}

#[test]
fn vid_40_unplayable_or_missing_sound_keeps_the_picture() {
    let Some(ff) = ffmpeg() else {
        eprintln!("ffmpeg not found — skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (root, doc) = project(dir.path(), |root, d| {
        let silent = video(&ff, root, "silent.mp4", 1.0, 0.0, None);
        add_asset(d, "silent", AssetKind::Video, &silent);
        let broken = root.join("media").join("broken.mkv");
        std::fs::write(&broken, b"not a valid matroska file").unwrap();
        add_asset(d, "broken", AssetKind::Video, "media/broken.mkv");
    });
    let (mut show, calls, _) = av_show(&root, Arc::clone(&doc));
    let screen = doc.screens[0].id.as_str().to_owned();
    for asset in ["silent", "broken", "broken"] {
        show.command(C::LayerPlay {
            screen: screen.clone(),
            layer: "1".into(),
            asset: AssetId::from_raw(asset),
            looping: false,
            fade_us: None,
        })
        .unwrap();
        show.run_for(secs(0.5));
    }
    let warnings: Vec<_> = show
        .alerts()
        .into_iter()
        .filter(|a| a.code == "video.sound")
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "one warning for the broken file, none for the silent one: {warnings:?}"
    );
    assert_eq!(warnings[0].level, AlertLevel::Warning);
    assert_eq!(shows(&calls).len(), 3, "the picture is shown every time");
    assert!(
        show.peak(TimeUs::ZERO, show.now()) < 1e-3,
        "nothing audible"
    );
}

//! Shared helpers for the end-to-end scenario tests (S1/S4/S5): real WAV files in a real
//! project folder, the real Show Runner + offline audio engine, fake video/documents.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sd_app::offline::OfflineShow;
use sd_core::clock::ManualClock;
use sd_engine::testing::{Call, CallLog, FakeDocs, FakeVideo};
use sd_model::cue::Cue;
use sd_model::entities::{Asset, AssetKind, MediaRef, Probe};
use sd_model::ids::AssetId;
use sd_model::{Document, TimeUs};

pub const RATE: u32 = 48_000;

/// Write a stereo sine `secs` long at amplitude 0.5 (Float32 WAV).
pub fn tone(root: &Path, name: &str, hz: f32, secs: f32) -> String {
    std::fs::create_dir_all(root.join("media")).unwrap();
    let n = (RATE as f32 * secs) as usize;
    let s: Vec<f32> = (0..n)
        .flat_map(|i| {
            let v = (i as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
            [v, v]
        })
        .collect();
    let rel = format!("media/{name}");
    sd_audio::wav::write_wav(
        &root.join(&rel),
        &s,
        2,
        RATE,
        sd_audio::wav::WavFormat::Float32,
    )
    .unwrap();
    rel
}

/// Register a file of the project as an asset with id `id`.
pub fn add_asset(doc: &mut Document, id: &str, kind: AssetKind, rel: &str) {
    Arc::make_mut(&mut doc.library).assets.push(Asset {
        id: AssetId::from_raw(id),
        kind,
        name: None,
        media_ref: MediaRef {
            path_rel: rel.into(),
            ..Default::default()
        },
        probe: Probe {
            pages: (kind == AssetKind::Pdf).then_some(5),
            ..Default::default()
        },
        tags: vec![],
        extra: Default::default(),
    });
}

/// A placeholder file (documents / videos are rendered by fakes, they only need to exist).
pub fn placeholder(root: &Path, rel: &str) -> String {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"placeholder").unwrap();
    rel.to_owned()
}

/// A real `secs`-long test video with a 660 Hz tone as its sound (amplitude 0.25, 50 ms
/// fades) when ffmpeg is installed (VID-40); otherwise a placeholder file. Returns the path
/// and whether it has sound.
pub fn video_with_sound(root: &Path, rel: &str, secs: f64) -> (String, bool) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let audio = format!(
        "sine=frequency=660:sample_rate=48000:duration={secs},volume=volume=2:precision=float,afade=t=in:d=0.05,afade=t=out:st={}:d=0.05",
        secs - 0.05
    );
    let ok = ["/opt/homebrew/bin/ffmpeg", "ffmpeg"].iter().any(|ff| {
        std::process::Command::new(ff)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
            ])
            .arg(format!("testsrc2=size=320x240:rate=25:duration={secs}"))
            .args(["-f", "lavfi", "-i", &audio])
            .args([
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
            ])
            .args(["-c:a", "aac", "-b:a", "128k"])
            .arg(&p)
            .stdin(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    if ok {
        (rel.to_owned(), true)
    } else {
        (placeholder(root, rel), false)
    }
}

pub fn push(doc: &mut Document, cues: Vec<Cue>) {
    Arc::make_mut(&mut doc.sequences[0]).children.extend(cues);
}

/// Create a project, let `build` fill it, save it and load it back from disk (as the app
/// would), returning the root and the loaded document.
pub fn project(dir: &Path, build: impl FnOnce(&Path, &mut Document)) -> (PathBuf, Arc<Document>) {
    let root = dir.join("Scenario.sdshow");
    let mut loaded = sd_storage::create_project(&root, "Scenario").unwrap();
    build(&root, &mut loaded.document);
    let issues = sd_model::validate::validate(&loaded.document, &|_| true);
    assert!(
        issues
            .iter()
            .all(|i| i.severity != sd_model::validate::Severity::Error),
        "project must validate: {issues:?}"
    );
    sd_storage::save_project(
        &root,
        &loaded.document,
        &mut loaded.files,
        &Default::default(),
    )
    .unwrap();
    let reloaded = sd_storage::load_project(&root, &sd_storage::LoadOptions::new()).unwrap();
    (root, Arc::new(reloaded.document))
}

/// Offline show with fake video (videos last `video_secs`) and fake 5-page documents; the fake
/// video clock follows the audio clock block by block.
pub fn show(root: &Path, doc: Arc<Document>, video_secs: i64) -> (OfflineShow, CallLog) {
    let clock = ManualClock::new();
    let calls: CallLog = Arc::default();
    let mut video = FakeVideo::new(clock.clone(), calls.clone());
    video.video_duration = TimeUs::from_secs(video_secs);
    let docs = FakeDocs::new(calls.clone(), 5);
    let mut s = OfflineShow::with_engines(root, doc, Box::new(video), Box::new(docs)).unwrap();
    s.on_block(move |d| clock.advance(d));
    (s, calls)
}

pub fn shows(calls: &CallLog) -> Vec<String> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            Call::Show { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect()
}

pub fn secs(s: f64) -> TimeUs {
    TimeUs((s * 1e6) as i64)
}

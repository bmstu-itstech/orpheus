//! §19.1 offline render: a real project with a real WAV, run through the real Show Runner and
//! audio engine (no device). Checks the sound is there and has no clicks (AUD-37).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use sd_model::cue::{ContinueMode, Cue, kinds};
use sd_model::entities::{Asset, AssetKind, MediaRef, Probe};
use sd_model::ids::AssetId;

#[test]
fn render_audio_cue_with_fade_in_has_sound_and_no_clicks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("R.sdshow");
    let mut loaded = sd_storage::create_project(&root, "Render").unwrap();
    std::fs::create_dir_all(root.join("media")).unwrap();
    let rate = 48_000u32;
    let tone: Vec<f32> = (0..rate as usize * 2)
        .flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
            [v, v]
        })
        .collect();
    sd_audio::wav::write_wav(
        &root.join("media/tone.wav"),
        &tone,
        2,
        rate,
        sd_audio::wav::WavFormat::Float32,
    )
    .unwrap();
    let doc = &mut loaded.document;
    Arc::make_mut(&mut doc.library).assets.push(Asset {
        id: AssetId::from_raw("tone"),
        kind: AssetKind::Audio,
        name: None,
        media_ref: MediaRef {
            path_rel: "media/tone.wav".into(),
            ..Default::default()
        },
        probe: Probe::default(),
        tags: vec![],
        extra: Default::default(),
    });
    let mut cue = Cue::new(kinds::AUDIO, "tone")
        .with_number("1")
        .with_params(serde_json::json!({
            "asset": "tone", "bus": "Music", "fade_in_us": 200_000
        }));
    cue.continue_mode = ContinueMode::None;
    Arc::make_mut(&mut doc.sequences[0]).children.push(cue);
    sd_storage::save_project(&root, doc, &mut loaded.files, &Default::default()).unwrap();

    let out = dir.path().join("out.wav");
    let r = sd_app::offline::render_audio(&root, &out, 1.0).unwrap();
    assert!(out.exists());
    assert!(r.peak > 0.2, "sound expected, peak {}", r.peak);
    assert!(
        r.max_step < 0.1,
        "no clicks expected, max step {}",
        r.max_step
    );
}

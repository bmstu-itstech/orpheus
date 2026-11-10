#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `AppServices` (the UI's window onto storage/engines/io-control): import, key mapping,
//! save, recovery info — exercised headless, without Qt.

use std::path::Path;

use sd_app::ui_services::AppServices;
use sd_app::{AppRuntime, AudioMode, RuntimeOptions};
use sd_model::entities::{AssetKind, MappingContext};
use sd_model::{Command, CommandPayload};
use sd_ui::UiServices;

fn write_wav(path: &Path, seconds: u32) {
    let rate = 48_000u32;
    let frames = rate * seconds;
    let data_len = frames * 4;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes()); // stereo
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    std::fs::write(path, b).unwrap();
}

fn open(root: &Path) -> AppServices {
    let rt = AppRuntime::open(
        root,
        RuntimeOptions {
            audio: AudioMode::Null,
            ..Default::default()
        },
    )
    .unwrap();
    AppServices::new(rt)
}

#[test]
fn ui_11_import_probes_audio_and_rejects_unknown_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("S.sdshow");
    sd_storage::create_project(&root, "S").unwrap();
    std::fs::create_dir_all(root.join("media")).unwrap();
    let wav = root.join("media").join("tone.wav");
    write_wav(&wav, 2);
    let junk = root.join("notes.xyz");
    std::fs::write(&junk, b"x").unwrap();
    let sv = open(&root);
    let r = sv.import_files(&[wav, junk]);
    let a = r[0].as_ref().expect("wav imports");
    assert_eq!(a.kind, AssetKind::Audio);
    assert_eq!(
        a.media_ref.path_rel, "media/tone.wav",
        "project-relative (DAT-05)"
    );
    let d = a.probe.duration_us.unwrap().as_micros();
    assert!((1_990_000..=2_010_000).contains(&d), "duration {d}");
    assert!(r[1].is_err(), "unknown type gives an operator message");
    sv.take_runtime().unwrap().shutdown();
}

#[test]
fn ctl_40_keys_resolve_through_default_profiles_and_save_works() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("K.sdshow");
    sd_storage::create_project(&root, "K").unwrap();
    let sv = open(&root);
    assert_eq!(
        sv.resolve_key("Space", &[], MappingContext::CueList),
        Some(CommandPayload::Go)
    );
    assert_eq!(
        sv.resolve_key("Escape", &[], MappingContext::CueList),
        Some(CommandPayload::StopAll { fade_us: None }),
        "Esc is Stop, never Panic (SAFE-02)"
    );
    assert!(matches!(
        sv.resolve_key("B", &[], MappingContext::Presenter),
        Some(CommandPayload::DocBlack { .. })
    ));
    assert!(sv.recovery().is_none());
    let core = sv.take_runtime().unwrap();
    core.core
        .request(Command::ui(CommandPayload::ProjectRename {
            name: "R".into(),
        }))
        .unwrap();
    // put it back by building a new services object around the same runtime
    let sv = AppServices::new(core);
    assert!(sv.save().is_ok());
    let rt = sv.take_runtime().unwrap();
    assert!(!rt.is_dirty());
    rt.shutdown();
}

/// AUD-52: mixer gestures are saved in the project — `bus.update` built by the UI goes
/// through the core (undo step, dirty flag) and survives save + reopen.
#[test]
fn aud_52_mixer_levels_persist_in_the_project_with_undo() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("M.sdshow");
    sd_storage::create_project(&root, "M").unwrap();
    let sv = open(&root);
    let rt = sv.take_runtime().unwrap();
    let doc = rt.core.snapshot();
    let gesture = sd_ui::actions::bus_update(&doc, "Music", sd_ui::actions::BusChange::Fader(0.5))
        .unwrap()
        .unwrap();
    rt.core.request(Command::ui(gesture)).unwrap();
    let mute = sd_ui::actions::bus_update(
        &rt.core.snapshot(),
        "Music",
        sd_ui::actions::BusChange::Mute(true),
    )
    .unwrap()
    .unwrap();
    rt.core.request(Command::ui(mute)).unwrap();
    assert!(rt.is_dirty());
    // Undo the mute: one gesture = one undo step.
    rt.core.request(Command::ui(CommandPayload::Undo)).unwrap();
    let music = |d: &sd_model::Document| d.buses.by_name_or_id("Music").unwrap().clone();
    let b = music(&rt.core.snapshot());
    assert!(!b.mute);
    let gain = b.gain_db;
    assert!(gain < -1.0, "{gain}");
    let sv = AppServices::new(rt);
    sv.save().unwrap();
    sv.take_runtime().unwrap().shutdown();
    let sv = open(&root);
    let rt = sv.take_runtime().unwrap();
    assert_eq!(
        music(&rt.core.snapshot()).gain_db,
        gain,
        "saved in buses.json"
    );
    rt.shutdown();
}

/// UI-13 / item "no project": recent list is updated and the last project found.
#[test]
fn ui_13_projects_from_the_shell_open_in_the_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let p = sd_app::shell::create_project(&dir.path().join("New")).unwrap();
    let demo = sd_app::shell::create_demo_in(dir.path()).unwrap();
    for root in [p, demo] {
        let sv = open(&root);
        sv.take_runtime().unwrap().shutdown();
    }
}

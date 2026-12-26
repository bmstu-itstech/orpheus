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
fn native_catalog_next_changes_the_master_spectrum() {
    use std::{
        sync::atomic::Ordering,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Catalog.orpheus");
    sd_storage::create_project(&root, "Catalog").unwrap();
    std::fs::create_dir_all(root.join("media")).unwrap();
    let rt = open(&root).take_runtime().unwrap();
    let core = rt.core.clone();
    let hub = rt.telemetry.clone();
    let plugin = sd_model::entities::Buses::YM_PLUGIN;
    core.request(Command::ui(sd_ui::actions::plugin_set(
        &core.snapshot(),
        plugin,
        true,
    )))
    .unwrap();
    assert!(
        rt.plugins
            .as_ref()
            .unwrap()
            .wait_for(plugin, Duration::from_secs(3), |s| s.is_active())
            .is_some()
    );
    let sv = AppServices::new(rt);
    for (id, hz) in [("101", 440.), ("102", 2200.)] {
        let path = root.join("media").join(format!("{id}.wav"));
        write_wav(&path, 6);
        let mut bytes = std::fs::read(&path).unwrap();
        for (i, p) in bytes[44..].chunks_exact_mut(4).enumerate() {
            let n = (12000. * (std::f32::consts::TAU * hz * i as f32 / 48000.).sin()) as i16;
            p[..2].copy_from_slice(&n.to_le_bytes());
            p[2..].copy_from_slice(&n.to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        let mut a = sv.import_files(&[path]).pop().unwrap().unwrap();
        a.extra.insert("yandexTrackId".into(), id.into());
        core.request(Command::ui(CommandPayload::AssetAdd { asset: a }))
            .unwrap();
    }
    assert_eq!(sv.music_catalog("saved", "", 0).unwrap().len(), 2);
    let pid = core.snapshot().players[0].id.to_string();
    let first = sv
        .music_prepare(&pid, "https://music.yandex.ru/track/101", "")
        .unwrap();
    hub.spectrum_visible.store(true, Ordering::Relaxed);
    core.request(Command::ui(CommandPayload::PlayerPlay {
        target: pid.clone(),
        playlist: Some(first["playlist"].as_str().unwrap().into()),
        item: Some(sd_model::ids::PlaylistItemId::from_raw(
            first["item"].as_str().unwrap(),
        )),
    }))
    .unwrap();
    let wait = |hz: f32| {
        let start = Instant::now();
        loop {
            if let Some(b) = hub.master_spectrum.get()
                && b.len() == 256
            {
                let i = ((hz / 40.).ln() / 500_f32.ln() * 256.) as usize;
                let peak = b[i - 3..=i + 3].iter().copied().fold(-72., f32::max);
                if peak > -25. && b.iter().all(|v| *v <= peak) {
                    break;
                }
            }
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "no {hz} Hz on Master"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait(440.);
    sv.music_prepare(
        &pid,
        "https://music.yandex.ru/track/102",
        first["item"].as_str().unwrap(),
    )
    .unwrap();
    core.request(Command::ui(CommandPayload::PlayerNext {
        target: pid,
        mode: None,
    }))
    .unwrap();
    wait(2200.);
    sv.take_runtime().unwrap().shutdown();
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
fn local_highlights_plugin_tracks_repeated_sections_and_drop() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Hooks.orpheus");
    sd_app::demo::create_demo(&root, "Hooks").unwrap();
    let wav = root.join("media/music1.wav");
    write_wav(&wav, 42);
    let mut bytes = std::fs::read(&wav).unwrap();
    for (i, p) in bytes[44..].chunks_exact_mut(4).enumerate() {
        let t = i as f32 / 48000.;
        let section = (i / 48000) % 14;
        if section >= 6 {
            let s = ((std::f32::consts::TAU * 65. * t).sin() * 14000.
                + (std::f32::consts::TAU * 980. * t).sin() * 5200.) as i16;
            p[..2].copy_from_slice(&s.to_le_bytes());
            p[2..].copy_from_slice(&(-s).to_le_bytes());
        }
    }
    std::fs::write(wav, bytes).unwrap();
    let sv = open(&root);
    let id = "org.orpheus.track-highlights";
    assert!(sv.plugins().iter().any(|r| r.id == id && !r.enabled));
    assert!(sv.highlights("Main", "it1").is_empty());
    let rt = sv.take_runtime().unwrap();
    let cmd = sd_ui::actions::plugin_set(&rt.core.snapshot(), id, true);
    rt.core.request(Command::ui(cmd)).unwrap();
    let host = rt.plugins.as_ref().unwrap().clone();
    assert_eq!(
        host.wait_for(id, std::time::Duration::from_secs(3), |s| s.is_active()),
        Some(sd_plugin_host::PluginState::Active)
    );
    let sv = AppServices::new(rt);
    let curves = sv.highlights("Main", "it1");
    assert_eq!(curves.len(), 42, "{:?} {:?}", host.state(id), host.logs(id));
    assert!(
        curves[20][0] > curves[18][0] + 60,
        "quiet to bass transition: {:?}",
        curves[20]
    );
    assert!(
        curves[23][1] > curves[17][1] + 50,
        "recurring chorus: {:?}",
        curves[23]
    );
    assert_eq!(curves, sv.highlights("Main", "it1"));
    assert!(curves.iter().all(|r| r[2] == 0));
    let rt = sv.take_runtime().unwrap();
    let entry = "org.orpheus.best-entry";
    for (plugin, on) in [(entry, true), (id, false)] {
        rt.core
            .request(Command::ui(sd_ui::actions::plugin_set(
                &rt.core.snapshot(),
                plugin,
                on,
            )))
            .unwrap();
        assert!(
            host.wait_for(plugin, std::time::Duration::from_secs(3), |s| s.is_active()
                == on)
                .is_some()
        );
    }
    let sv = AppServices::new(rt);
    let curves = sv.highlights("Main", "it1");
    assert!(curves.iter().all(|r| r[..2] == [0, 0]));
    let entries: Vec<_> = curves
        .iter()
        .enumerate()
        .filter(|(_, r)| r[2] == 1)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0] % 14,
        6,
        "choose the attack of a sustained section"
    );
    let silence = host.analyze_track(entry, vec![[0.; 6]; 32]).unwrap();
    assert!(silence.iter().all(|r| r[2] == 0));
    let rt = sv.take_runtime().unwrap();
    rt.core
        .request(Command::ui(sd_ui::actions::plugin_set(
            &rt.core.snapshot(),
            entry,
            false,
        )))
        .unwrap();
    assert_eq!(
        host.wait_for(entry, std::time::Duration::from_secs(3), |s| !s.is_active()),
        Some(sd_plugin_host::PluginState::Disabled)
    );
    assert!(sv.highlights("Main", "it1").is_empty());
    assert!(!sv.waveform("Main", "it1").is_empty());
    rt.shutdown();
}

#[test]
#[ignore = "local bulk import timing"]
fn bulk_playlist_import_timing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Bulk.orpheus");
    sd_storage::create_project(&root, "Bulk").unwrap();
    let media = root.join("media");
    std::fs::create_dir_all(&media).unwrap();
    let first = media.join("0000.wav");
    write_wav(&first, 1);
    for i in 1..2000 {
        std::fs::hard_link(&first, media.join(format!("{i:04}.wav"))).unwrap();
    }
    let sv = open(&root);
    let rt = sv.take_runtime().unwrap();
    let start = std::time::Instant::now();
    let assets = sv
        .import_files(&[media])
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(assets.len(), 2000);
    assert!(assets[0].display_name().contains("0000"));
    let read = start.elapsed();
    let ids = assets.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
    let snap = rt.core.snapshot();
    let p = &snap.players[0];
    let add = sd_ui::actions::playlist_add(&snap, p.id.as_str(), p.playlists[0].id.as_str(), &ids)
        .unwrap();
    let batch = CommandPayload::Batch {
        label: "import".into(),
        commands: assets
            .into_iter()
            .map(|asset| CommandPayload::AssetAdd { asset })
            .collect(),
    };
    rt.core.request(Command::ui(batch)).unwrap();
    rt.core.request(Command::ui(add)).unwrap();
    assert_eq!(rt.core.snapshot().players[0].playlists[0].items.len(), 2000);
    eprintln!("2000 WAV: probe {read:?}, total {:?}", start.elapsed());
    rt.shutdown();
}

#[test]
fn waveform_follows_file_amplitude_and_item_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Wave.orpheus");
    sd_app::demo::create_demo(&root, "Wave").unwrap();
    let path = root.join("media/music1.wav");
    write_wav(&path, 2);
    let mut wav = std::fs::read(&path).unwrap();
    // Both active passages hit full scale every 32 frames, but one is denser.
    for (i, pair) in wav[44 + 48000 * 4..].chunks_exact_mut(4).enumerate() {
        let value: i16 = if i % 32 == 0 {
            32767
        } else if i < 24000 {
            8192
        } else {
            24576
        };
        for sample in pair.chunks_exact_mut(2) {
            sample.copy_from_slice(&value.to_le_bytes());
        }
    }
    std::fs::write(path, wav).unwrap();
    let sv = open(&root);
    let bars = sv.waveform("Main", "it1");
    assert!(bars.len() > 100);
    assert_eq!(bars[0], 0);
    assert!(
        bars[bars.len() * 7 / 8] > bars[bars.len() * 5 / 8] + 70,
        "same peaks must not flatten different loudness"
    );
    assert!(bars[bars.len() * 7 / 8] < 255, "leave headroom for accents");
    assert_eq!(bars, sv.waveform("Main", "it1"));
    assert!(sv.waveform("Main", "missing").is_empty());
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

/// A paired phone observes gestures before persistence, and its own gesture
/// updates desktop telemetry live and becomes one undoable edit on release.
#[test]
fn phone_and_desktop_share_live_gain_before_project_commit() {
    use tungstenite::{Message, client::IntoClientRequest};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Mix.orpheus");
    sd_storage::create_project(&root, "Mix").unwrap();
    let rt = open(&root).take_runtime().unwrap();
    let core = rt.core.clone();
    let telemetry = rt.telemetry.clone();
    let bus = core
        .snapshot()
        .buses
        .by_name_or_id("Music")
        .unwrap()
        .clone();
    let sv = AppServices::new(rt);
    let info = sv.phone_remote("Main", false);
    let url = info["local"].as_str().unwrap();
    let mut req = format!("{}control", url.replacen("http:", "ws:", 1))
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("Origin", url.trim_end_matches('/').parse().unwrap());
    let stream =
        std::net::TcpStream::connect(url.trim_start_matches("http://").trim_end_matches('/'))
            .unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(3)))
        .unwrap();
    let (mut ws, _) = tungstenite::client(req, stream).unwrap();
    ws.send(Message::text(info["code"].as_str().unwrap().to_owned()))
        .unwrap();
    let receive = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>, pos: f64| {
        for _ in 0..30 {
            let frame = ws.read().unwrap().into_text().unwrap();
            let msg: serde_json::Value = serde_json::from_str(&frame).unwrap();
            if let Some(buses) = msg["status"]["buses"].as_array() {
                assert_eq!(buses.len(), core.snapshot().buses.buses.len());
                if buses.iter().any(|b| {
                    b["id"] == bus.id.as_str() && (b["pos"].as_f64().unwrap() - pos).abs() < 0.001
                }) {
                    return;
                }
            }
        }
        panic!("no status at {pos}");
    };
    core.request(Command::ui(CommandPayload::BusGain {
        target: bus.id.to_string(),
        db: -6.,
        ramp_us: None,
    }))
    .unwrap();
    receive(&mut ws, sd_ui::fader::db_to_pos(-6.));
    let gesture = |commit| {
        Message::text(serde_json::json!({"bus":bus.id,"pos":0.4,"commit":commit}).to_string())
    };
    ws.send(gesture(false)).unwrap();
    receive(&mut ws, 0.4);
    assert!(
        (f64::from(telemetry.bus_gains.read().unwrap()[bus.id.as_str()])
            - sd_ui::fader::pos_to_db(0.4))
        .abs()
            < 0.001
    );
    assert_eq!(
        core.snapshot()
            .buses
            .by_name_or_id("Music")
            .unwrap()
            .gain_db,
        bus.gain_db
    );
    ws.send(gesture(true)).unwrap();
    loop {
        let frame = ws.read().unwrap().into_text().unwrap();
        if frame.contains("\"ok\"")
            && core
                .snapshot()
                .buses
                .by_name_or_id("Music")
                .unwrap()
                .gain_db
                != bus.gain_db
        {
            break;
        }
    }
    core.request(Command::ui(CommandPayload::Undo)).unwrap();
    receive(&mut ws, sd_ui::fader::db_to_pos(bus.gain_db.into()));
    sv.take_runtime().unwrap().shutdown();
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

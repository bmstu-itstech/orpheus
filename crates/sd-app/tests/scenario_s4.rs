//! Scenario S4 «Репетиция» end to end, headless (§3.2, RUN-06, §20 M5 exit criterion).
//!
//! The director jumps into the middle of the show: Chase must bring music, bus levels, the
//! slide and the background picture to the state of that point; the run then continues
//! from the chosen cue (GO, auto-follow). A second jump backwards undoes what came later.
//! Real project folder, real audio engine (offline), fake video/documents.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::*;
use sd_model::cue::{ContinueMode, Cue, CueState, kinds};
use sd_model::entities::{AssetKind, PlaylistItem, PlaylistMode};
use sd_model::ids::AssetId;
use sd_model::{CommandPayload as C, CueRef, TimeUs};
use serde_json::json;

fn cue_id(show: &sd_app::offline::OfflineShow, n: &str) -> sd_model::ids::CueId {
    show.doc.sequences[0].find_by_number(n).unwrap().id.clone()
}

fn state(show: &sd_app::offline::OfflineShow, n: &str) -> CueState {
    show.runner.cue_state(&cue_id(show, n))
}

#[test]
fn s4_rehearsal_jump_to_the_middle_chase_and_run_from_there() {
    let dir = tempfile::tempdir().unwrap();
    let (root, doc) = project(dir.path(), |root, d| {
        let master = d.buses.master().unwrap().id.clone();
        Arc::make_mut(&mut d.buses)
            .buses
            .push(sd_model::entities::Bus::new("SFX", Some(master)));
        let bed = tone(root, "bed.wav", 220.0, 4.0);
        let s7 = tone(root, "scene7.wav", 440.0, 1.5);
        let s8 = tone(root, "scene8.wav", 660.0, 1.5);
        add_asset(d, "bed", AssetKind::Audio, &bed);
        add_asset(d, "scene7", AssetKind::Audio, &s7);
        add_asset(d, "scene8", AssetKind::Audio, &s8);
        let deck = placeholder(root, "media/lyrics.pdf");
        add_asset(d, "lyrics", AssetKind::Pdf, &deck);
        let pic = placeholder(root, "media/backdrop.png");
        add_asset(d, "backdrop", AssetKind::Image, &pic);

        let player = Arc::make_mut(&mut d.players[0]);
        player.playlists[0].mode = PlaylistMode::RepeatAll;
        player.playlists[0]
            .items
            .push(PlaylistItem::new(AssetId::from_raw("bed")));

        let bed_cue = Cue::new(kinds::PLAYER, "Подложка")
            .with_number("1")
            .with_params(json!({"player":"Main","action":"play"}));
        let duck = Cue::new(kinds::FADE, "Подложку тише")
            .with_number("2")
            .with_params(json!({
                "target":{"bus":"Music"},"param":"gain_db","to":-12.0,"duration_us":1_000_000
            }));
        let deck = Cue::new(kinds::DOCUMENT, "Тексты")
            .with_number("3")
            .with_params(json!({"asset":"lyrics","screen":"Main","layer":2,"action":"open"}));
        let n1 = Cue::new(kinds::DOCUMENT, "Куплет 2")
            .with_number("4")
            .with_params(json!({"screen":"Main","layer":2,"action":"next"}));
        let n2 = Cue::new(kinds::DOCUMENT, "Куплет 3")
            .with_number("5")
            .with_params(json!({"screen":"Main","layer":2,"action":"next"}));
        let pic = Cue::new(kinds::MEDIA, "Задник")
            .with_number("6")
            .with_params(json!({"asset":"backdrop","screen":"Main","layer":1}));
        let mut s7 = Cue::new(kinds::AUDIO, "Сцена 7")
            .with_number("7")
            .with_params(json!({"asset":"scene7","bus":"SFX"}));
        s7.continue_mode = ContinueMode::AutoFollow;
        let s8 = Cue::new(kinds::AUDIO, "Сцена 8")
            .with_number("8")
            .with_params(json!({"asset":"scene8","bus":"SFX"}));
        push(d, vec![bed_cue, duck, deck, n1, n2, pic, s7, s8]);
    });
    let (mut show, calls) = show(&root, Arc::clone(&doc), 30);
    show.wait_preloads();

    // ── Jump straight to cue 7 (nothing has run yet).
    let target = cue_id(&show, "7");
    show.command(C::CueGoto {
        cue: CueRef::id(target.clone()),
    })
    .unwrap();
    assert_eq!(
        show.runner.main_standby(),
        Some(&target),
        "standby on the chosen cue"
    );
    let chased = show.runner.compute_chase(&doc.sequences[0].id, &target);
    let music = doc.buses.by_name_or_id("Music").unwrap().id.clone();
    assert_eq!(
        chased.bus_db.get(&music),
        Some(&-12.0),
        "fade cue level reconstructed"
    );
    assert_eq!(
        show.runner.presenter_doc().map(|d| d.page),
        Some(3),
        "slide after two `next` cues"
    );
    assert!(
        shows(&calls).iter().any(|s| s.ends_with("backdrop.png")),
        "backdrop restored: {:?}",
        shows(&calls)
    );
    show.run_for(secs(1.5));
    let bed_level = show.rms(secs(0.5), secs(1.5));
    // 0.5-amplitude sine → RMS 0.354; −12 dB → ≈ 0.089.
    assert!(
        (0.06..0.12).contains(&bed_level),
        "bed music restarted at the ducked level, RMS {bed_level}"
    );

    // ── Run from here: GO plays scene 7, scene 8 follows automatically.
    let t_go = show.now();
    show.command(C::Go).unwrap();
    show.run_for(secs(0.2));
    assert_eq!(state(&show, "7"), CueState::Running);
    show.run_for(secs(3.2));
    assert_eq!(state(&show, "7"), CueState::Finished);
    assert_eq!(
        state(&show, "8"),
        CueState::Finished,
        "auto-follow ran scene 8"
    );
    assert!(
        show.rms(t_go + secs(0.2), t_go + secs(1.4)) > 0.3,
        "scene 7 over the bed"
    );
    let after = show.rms(t_go + secs(3.0), t_go + secs(3.4));
    assert!(
        (0.06..0.12).contains(&after),
        "the bed keeps playing at the ducked level, RMS {after}"
    );

    // ── Jump back to cue 4: the slide goes back to page 1, the backdrop is cleared.
    let back = cue_id(&show, "4");
    show.command(C::CueGoto {
        cue: CueRef::id(back.clone()),
    })
    .unwrap();
    assert_eq!(show.runner.main_standby(), Some(&back));
    assert_eq!(show.runner.presenter_doc().map(|d| d.page), Some(1));
    let cleared = calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| matches!(c, sd_engine::testing::Call::Clear(slot) if slot.layer == 0));
    assert!(cleared, "layer 1 (backdrop came later) is cleared");
    // GO from there advances the slide like in the show.
    show.command(C::Go).unwrap();
    show.run_for(secs(0.1));
    assert_eq!(show.runner.presenter_doc().map(|d| d.page), Some(2));

    // Clean, click-free audio over the whole rehearsal.
    let end = show.now();
    let step = show.max_step(TimeUs::ZERO, end);
    assert!(step < 0.1, "click detected: max step {step}");
    assert!(
        show.runner
            .show_log()
            .iter()
            .any(|e| e.what.contains("chase")),
        "jumps are logged (RUN-08)"
    );
}

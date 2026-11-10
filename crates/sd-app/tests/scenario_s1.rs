//! Scenario S1 «Собрание» end to end, headless (§3.2, §20 M5 exit criterion).
//!
//! Real project folder on disk, real WAV files, the real Show Runner and the real audio
//! engine rendering offline (no device); fake video and document engines (no GPU / PDFium).
//!
//! 1. Before the start a playlist plays with crossfades (GO 1);
//! 2. on command it fades out smoothly and the presentation opens (GO 2 → auto-continue);
//! 3. the speaker pages with a clicker (keys of the default «Presentation» profile, DOC-30),
//!    a bouncing double press is ignored (DOC-32);
//! 4. a video clip (GO 3), when it ends background music follows automatically (auto-follow);
//! 5. no clicks anywhere (AUD-37), one operator, three GO presses.
//!
//! The clip is a real video with a sound track when ffmpeg is installed: its sound plays
//! through the audio engine on the Master bus (VID-40) and is checked here.
//!
//! Not covered here (manual script `docs/manual-tests-0.1.md`): the real PDF/PPTX rendering,
//! the picture on a projector and real devices.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::*;
use sd_io_control::MappingResolver;
use sd_io_control::mapping::key_source;
use sd_model::cue::{ContinueMode, Cue, CueState, kinds};
use sd_model::entities::{AssetKind, MappingContext, Playlist, PlaylistItem, PlaylistMode};
use sd_model::ids::AssetId;
use sd_model::{CommandPayload as C, CommandSource, TimeUs};
use serde_json::json;

fn state(show: &sd_app::offline::OfflineShow, n: &str) -> CueState {
    let c = show.doc.sequences[0].find_by_number(n).unwrap();
    show.runner.cue_state(&c.id)
}

#[test]
fn s1_meeting_playlist_fade_presentation_clicker_video_background_music() {
    let dir = tempfile::tempdir().unwrap();
    let mut clip_has_sound = false;
    let (root, doc) = project(dir.path(), |root, d| {
        let a = tone(root, "walk-in-1.wav", 440.0, 3.0);
        let b = tone(root, "walk-in-2.wav", 550.0, 3.0);
        let bg = tone(root, "background.wav", 330.0, 6.0);
        add_asset(d, "walk-in-1", AssetKind::Audio, &a);
        add_asset(d, "walk-in-2", AssetKind::Audio, &b);
        add_asset(d, "background", AssetKind::Audio, &bg);
        let deck = placeholder(root, "media/report.pdf");
        add_asset(d, "report", AssetKind::Pdf, &deck);
        let (clip, sound) = video_with_sound(root, "media/clip.mp4", 3.0);
        clip_has_sound = sound;
        add_asset(d, "clip", AssetKind::Video, &clip);

        let player = Arc::make_mut(&mut d.players[0]);
        let walk_in = &mut player.playlists[0];
        walk_in.name = "Walk-in".into();
        walk_in.mode = PlaylistMode::RepeatAll;
        walk_in.crossfade_us = TimeUs::from_secs(1);
        for id in ["walk-in-1", "walk-in-2"] {
            walk_in.items.push(PlaylistItem::new(AssetId::from_raw(id)));
        }
        let mut background = Playlist::new("Background");
        background.fade_in_us = Some(TimeUs::from_secs(1));
        background
            .items
            .push(PlaylistItem::new(AssetId::from_raw("background")));
        player.playlists.push(background);

        let music = Cue::new(kinds::PLAYER, "Музыка перед началом")
            .with_number("1")
            .with_params(json!({"player":"Main","action":"play","playlist":"Walk-in"}));
        let mut fade = Cue::new(kinds::PLAYER, "Убрать музыку")
            .with_number("2")
            .with_params(json!({"player":"Main","action":"stop","fade_us":2_000_000}));
        fade.continue_mode = ContinueMode::AutoContinue;
        let deck = Cue::new(kinds::DOCUMENT, "Доклад")
            .with_number("3")
            .with_params(json!({
                "asset":"report","screen":"Main","layer":1,"action":"open","on_end":"hold"
            }));
        let mut video = Cue::new(kinds::MEDIA, "Ролик")
            .with_number("4")
            .with_params(json!({"asset":"clip","screen":"Main","layer":1}));
        video.continue_mode = ContinueMode::AutoFollow;
        let bgm = Cue::new(kinds::PLAYER, "Фоновая музыка")
            .with_number("5")
            .with_params(json!({"player":"Main","action":"play","playlist":"Background"}));
        push(d, vec![music, fade, deck, video, bgm]);
    });
    let (mut show, calls) = show(&root, Arc::clone(&doc), 3);
    show.wait_preloads();
    let mut go_presses = 0;

    // ── 1. Walk-in music with a crossfade between the two tracks.
    show.command(C::Go).unwrap();
    go_presses += 1;
    show.run_for(secs(5.0));
    assert!(
        show.rms(secs(0.5), secs(5.0)) > 0.2,
        "walk-in music plays (crossfade at 2–3 s keeps it going)"
    );
    assert!(
        show.rms(secs(1.9), secs(3.1)) > 0.2,
        "no gap during the crossfade"
    );

    // ── 2. GO: music fades out over 2 s, the presentation opens on page 1 at once.
    let t_fade = show.now();
    show.command(C::Go).unwrap();
    go_presses += 1;
    show.run_for(secs(0.05));
    assert_ne!(
        state(&show, "3"),
        CueState::Idle,
        "auto-continue ran the deck cue"
    );
    assert_eq!(
        show.runner.presenter_doc().map(|d| d.page),
        Some(1),
        "the deck is open on page 1 and is the clicker target (DOC-31)"
    );
    show.run_for(secs(2.95));
    assert!(
        show.rms(t_fade, t_fade + secs(0.5)) > 0.05,
        "music still audible at the start of the fade"
    );
    assert!(
        show.rms(t_fade + secs(2.2), t_fade + secs(3.0)) < 0.001,
        "silence once the fade is over"
    );

    // ── 3. Clicker: PageDown / Right in the presenter context → next slide.
    let keys = MappingResolver::for_document(&doc);
    let next = keys
        .resolve(&key_source("PageDown", &[]), MappingContext::Presenter)
        .cloned()
        .expect("PageDown is bound by the Presentation profile");
    for _ in 0..2 {
        show.command_from(CommandSource::Ui, next.clone()).unwrap();
        show.run_for(secs(0.4));
    }
    assert_eq!(show.runner.presenter_doc().map(|d| d.page), Some(3));
    // Bouncing remote: two presses 20 ms apart count once (DOC-32).
    show.command_from(CommandSource::Ui, next.clone()).unwrap();
    show.run_for(secs(0.02));
    show.command_from(CommandSource::Ui, next.clone()).unwrap();
    assert_eq!(show.runner.presenter_doc().map(|d| d.page), Some(4));
    show.run_for(secs(0.4));
    let back = keys
        .resolve(&key_source("Left", &[]), MappingContext::Presenter)
        .cloned()
        .unwrap();
    show.command_from(CommandSource::Ui, back).unwrap();
    assert_eq!(show.runner.presenter_doc().map(|d| d.page), Some(3));

    // ── 4. GO: the clip replaces the slide; when it ends, background music follows.
    show.run_for(secs(0.5));
    show.command(C::Go).unwrap();
    go_presses += 1;
    let t_video = show.now();
    assert!(
        shows(&calls).last().unwrap().ends_with("clip.mp4"),
        "clip on the layer: {:?}",
        shows(&calls)
    );
    assert!(
        show.runner.presenter_doc().is_none(),
        "the deck gave up its layer to the clip"
    );
    show.run_for(secs(5.5));
    assert_eq!(state(&show, "4"), CueState::Finished);
    assert!(state(&show, "5").is_active() || state(&show, "5") == CueState::Finished);
    assert!(
        show.rms(t_video + secs(3.0) + secs(1.2), t_video + secs(5.5)) > 0.2,
        "background music after the clip (auto-follow, 1 s fade-in)"
    );
    if clip_has_sound {
        // VID-40: the clip's own sound (660 Hz, amplitude 0.25 → rms ≈ 0.18) plays with it.
        let rms = show.rms(t_video + secs(0.2), t_video + secs(2.8));
        assert!(
            (0.12..0.25).contains(&rms),
            "video with sound: rms {rms} during the clip"
        );
    } else {
        eprintln!("ffmpeg not found — the clip is a placeholder without sound");
        assert!(
            show.rms(t_video + secs(0.1), t_video + secs(2.9)) < 0.001,
            "nothing else sounds during the clip"
        );
    }

    // ── 5. Whole run: no clicks (largest step of a 0.5-amplitude 550 Hz sine ≈ 0.036).
    let end = show.now();
    let step = show.max_step(TimeUs::ZERO, end);
    assert!(step < 0.08, "click detected: max step {step}");
    assert!(show.peak(TimeUs::ZERO, end) <= 1.0, "no clipping (limiter)");
    assert_eq!(go_presses, 3, "one operator, three GO presses");
    assert!(
        show.alerts()
            .iter()
            .all(|a| a.level != sd_model::AlertLevel::Error),
        "no errors: {:?}",
        show.alerts()
    );
    let log: Vec<_> = show
        .runner
        .show_log()
        .iter()
        .map(|e| e.what.clone())
        .collect();
    assert!(
        log.iter().filter(|w| w.starts_with("GO ")).count() == 3,
        "{log:?}"
    );
}

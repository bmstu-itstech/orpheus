//! Release 0.1 audit: P0 behaviour of the whole runtime without a requirement-named test yet
//! (NFR-05, AUD-10, AUD-11).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use sd_app::{AppRuntime, AudioMode, RuntimeOptions};
use sd_model::cue::{ContinueMode, Cue, CueState, kinds};
use sd_model::entities::{Asset, AssetKind, MediaRef, Playlist, PlaylistItem, Probe};
use sd_model::event::RuntimeEvent;
use sd_model::ids::AssetId;
use sd_model::{Command, CommandPayload as C, TimeUs};

fn opts() -> RuntimeOptions {
    RuntimeOptions {
        audio: AudioMode::Null,
        ..Default::default()
    }
}

fn cue_state(rt: &AppRuntime, n: &str) -> CueState {
    let id = rt.core.snapshot().sequences[0]
        .find_by_number(n)
        .unwrap()
        .id
        .clone();
    rt.core
        .with_core(|c| c.runtime_state())
        .unwrap_or_default()
        .into_iter()
        .rev()
        .find_map(|e| match e {
            RuntimeEvent::CueState { cue, state } if cue == id => Some(state),
            _ => None,
        })
        .unwrap_or(CueState::Idle)
}

/// NFR-05: a hung UI (it stops reading events and sends nothing) does not stop the show — the
/// core thread keeps scheduling, auto-follow chains run, the core still answers in time.
#[test]
fn nfr_05_hung_ui_does_not_stop_the_show() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Hang.sdshow");
    let mut loaded = sd_storage::create_project(&root, "Hang").unwrap();
    let seq = Arc::make_mut(&mut loaded.document.sequences[0]);
    for n in ["1", "2", "3"] {
        let mut c = Cue::new(kinds::WAIT, n).with_number(n);
        c.timing.duration_us = Some(TimeUs::from_millis(150));
        c.continue_mode = ContinueMode::AutoFollow;
        seq.children.push(c);
    }
    sd_storage::save_project(
        &root,
        &loaded.document,
        &mut loaded.files,
        &Default::default(),
    )
    .unwrap();
    let rt = AppRuntime::open(&root, opts()).unwrap();
    // The "UI": subscribed, then frozen — its queue just grows.
    let frozen_ui = rt.core.subscribe();
    rt.core.request(Command::ui(C::Go)).unwrap();
    std::thread::sleep(Duration::from_millis(900)); // UI frozen for almost a second
    assert_eq!(
        cue_state(&rt, "3"),
        CueState::Finished,
        "the chain ran on its own"
    );
    assert!(
        !frozen_ui.is_empty(),
        "events kept queueing for the UI, nothing blocked"
    );
    let t0 = Instant::now();
    rt.core.request(Command::ui(C::StandbyPrev)).unwrap();
    assert!(
        t0.elapsed() < Duration::from_millis(100),
        "the core answers within the 100 ms UI budget: {:?}",
        t0.elapsed()
    );
    drop(frozen_ui);
    rt.shutdown();
}

/// AUD-10 / AUD-11: several playlists, rename, add / reorder / move between playlists /
/// remove items — all undoable.
#[test]
fn aud_10_aud_11_playlists_edit_move_between_and_undo() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Pl.sdshow");
    let mut loaded = sd_storage::create_project(&root, "Pl").unwrap();
    for n in ["a", "b", "c"] {
        Arc::make_mut(&mut loaded.document.library)
            .assets
            .push(Asset {
                id: AssetId::from_raw(n),
                kind: AssetKind::Audio,
                name: None,
                media_ref: MediaRef {
                    path_rel: format!("media/{n}.wav"),
                    ..Default::default()
                },
                probe: Probe::default(),
                tags: vec![],
                extra: Default::default(),
            });
    }
    sd_storage::save_project(
        &root,
        &loaded.document,
        &mut loaded.files,
        &Default::default(),
    )
    .unwrap();
    let rt = AppRuntime::open(&root, opts()).unwrap();
    let send = |p| rt.core.request(Command::ui(p)).unwrap();
    let snap = || rt.core.snapshot();
    let player = snap().players[0].id.clone();
    let first = snap().players[0].playlists[0].id.clone();

    let second = Playlist::new("Encore");
    let second_id = second.id.clone();
    send(C::PlaylistAdd {
        player: player.clone(),
        playlist: second,
        index: None,
    });
    let mut renamed = snap().players[0].playlists[0].clone();
    renamed.name = "Walk-in".into();
    send(C::PlaylistUpdate {
        player: player.clone(),
        playlist: renamed,
    });
    let items: Vec<PlaylistItem> = ["a", "b", "c"]
        .iter()
        .map(|a| PlaylistItem::new(AssetId::from_raw(*a)))
        .collect();
    let ids: Vec<_> = items.iter().map(|i| i.id.clone()).collect();
    send(C::PlaylistItemsInsert {
        player: player.clone(),
        playlist: first.clone(),
        index: None,
        items,
    });
    // Inserting a duplicate next to its source preserves the display/sort mode.
    send(C::PlaylistItemsMove {
        sort_mode: Some(sd_model::entities::PlaylistSort::FileAsc),
        player: player.clone(),
        ids: ids.clone(),
        to_playlist: first.clone(),
        index: Some(0),
    });
    send(C::PlaylistItemsInsert {
        player: player.clone(),
        playlist: first.clone(),
        index: Some(1),
        items: vec![PlaylistItem::new(AssetId::from_raw("a"))],
    });
    assert_eq!(
        snap().players[0].playlists[0].sort_mode,
        Some(sd_model::entities::PlaylistSort::FileAsc)
    );
    send(C::Undo);
    send(C::Undo);
    // Reorder: c to the front.
    send(C::PlaylistItemsMove {
        sort_mode: None,
        player: player.clone(),
        ids: vec![ids[2].clone()],
        to_playlist: first.clone(),
        index: Some(0),
    });
    // Move b to the other playlist.
    send(C::PlaylistItemsMove {
        sort_mode: None,
        player: player.clone(),
        ids: vec![ids[1].clone()],
        to_playlist: second_id.clone(),
        index: None,
    });
    send(C::PlaylistItemsRemove {
        player: player.clone(),
        playlist: first.clone(),
        ids: vec![ids[0].clone()],
    });
    let p = snap().players[0].clone();
    assert_eq!(p.playlists.len(), 2);
    assert_eq!(p.playlists[0].name, "Walk-in");
    let assets = |pl: &Playlist| {
        pl.items
            .iter()
            .map(|i| i.asset.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(assets(&p.playlists[0]), ["c"]);
    assert_eq!(assets(&p.playlists[1]), ["b"]);
    send(C::PlaylistMove {
        player: player.clone(),
        id: first.clone(),
        before: None,
    });
    let reordered = snap().players[0].clone();
    assert_eq!(
        reordered.playlists,
        [p.playlists[1].clone(), p.playlists[0].clone()]
    );
    assert_eq!(reordered.active_playlist, p.active_playlist);
    send(C::Undo);
    assert_eq!(snap().players[0].playlists, p.playlists);

    // Undo everything step by step (AUD-11, ARC-17).
    send(C::Undo); // remove
    assert_eq!(assets(&snap().players[0].playlists[0]), ["c", "a"]);
    send(C::Undo); // move to Encore
    assert_eq!(assets(&snap().players[0].playlists[0]), ["c", "a", "b"]);
    assert!(snap().players[0].playlists[1].items.is_empty());
    send(C::Undo); // reorder
    assert_eq!(assets(&snap().players[0].playlists[0]), ["a", "b", "c"]);
    send(C::Undo); // insert
    send(C::Undo); // rename
    send(C::Undo); // add playlist
    assert_eq!(snap().players[0].playlists.len(), 1);
    assert_ne!(snap().players[0].playlists[0].name, "Walk-in");
    send(C::Redo);
    assert_eq!(snap().players[0].playlists.len(), 2, "redo works too");
    rt.shutdown();
}

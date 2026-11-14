//! Release 0.1 audit: tests for P0 behaviour that had no requirement-named test yet
//! (AUD-21, AUD-30, AUD-33, DOC-13, TRG-01) — fake engines and virtual time (§19.1).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use sd_core::RuntimeHandler;
use sd_core::clock::{ManualClock, TimeSource};
use sd_core::engines::*;
use sd_engine::testing::{Call, CallLog, FakeAudio, FakeDocs, FakeResolver, FakeVideo};
use sd_engine::triggers::{LocalTime, WallClock};
use sd_engine::{EngineSet, NoControl, ShowRunner};
use sd_model::cue::{Cue, CueState, Trigger, kinds};
use sd_model::entities::*;
use sd_model::ids::{AssetId, ScreenId};
use sd_model::{Command, CommandPayload as C, CommandSource, Document, TimeUs};
use serde_json::json;

/// Records the transition of every `show` and delegates to [`FakeVideo`].
struct TransitionLog {
    inner: FakeVideo,
    shows: Arc<Mutex<Vec<Transition>>>,
}

impl VideoEngine for TransitionLog {
    fn configure(&mut self, s: &[Arc<Screen>], o: &Outputs) -> Result<(), EngineError> {
        self.inner.configure(s, o)
    }
    fn prepare(&mut self, slot: &LayerSlot, c: &LayerContent) -> Result<(), EngineError> {
        self.inner.prepare(slot, c)
    }
    fn show(
        &mut self,
        slot: &LayerSlot,
        c: LayerContent,
        t: Transition,
    ) -> Result<(), EngineError> {
        self.shows.lock().unwrap().push(t);
        self.inner.show(slot, c, t)
    }
    fn clear(&mut self, slot: &LayerSlot, t: Transition) {
        self.inner.clear(slot, t)
    }
    fn pause(&mut self, slot: &LayerSlot) {
        self.inner.pause(slot)
    }
    fn resume(&mut self, slot: &LayerSlot) {
        self.inner.resume(slot)
    }
    fn set_props(&mut self, slot: &LayerSlot, p: &LayerProps, r: Ramp) {
        self.inner.set_props(slot, p, r)
    }
    fn set_opacity(&mut self, slot: &LayerSlot, o: f32, r: Ramp) {
        self.inner.set_opacity(slot, o, r)
    }
    fn set_volume(&mut self, slot: &LayerSlot, v: f32, r: Ramp) {
        self.inner.set_volume(slot, v, r)
    }
    fn blackout(&mut self, s: &ScreenId, on: bool, r: Ramp) {
        self.inner.blackout(s, on, r)
    }
    fn freeze(&mut self, s: &ScreenId, on: bool) {
        self.inner.freeze(s, on)
    }
    fn test_pattern(&mut self, s: &ScreenId, on: bool) {
        self.inner.test_pattern(s, on)
    }
    fn position(&self, slot: &LayerSlot) -> Option<TimeUs> {
        self.inner.position(slot)
    }
    fn poll(&mut self) -> Vec<VideoEvent> {
        self.inner.poll()
    }
}

#[derive(Clone)]
struct TestWall(Arc<Mutex<LocalTime>>);

impl WallClock for TestWall {
    fn now(&self) -> LocalTime {
        *self.0.lock().unwrap()
    }
}

struct Rig {
    runner: ShowRunner,
    doc: Arc<Document>,
    clock: ManualClock,
    calls: CallLog,
    shows: Arc<Mutex<Vec<Transition>>>,
}

fn asset(kind: AssetKind, path: &str) -> Asset {
    Asset {
        id: AssetId::from_raw(path),
        kind,
        name: None,
        media_ref: MediaRef {
            path_rel: path.into(),
            ..Default::default()
        },
        probe: Probe {
            pages: (kind == AssetKind::Pdf).then_some(5),
            ..Default::default()
        },
        tags: vec![],
        extra: Default::default(),
    }
}

impl Rig {
    fn new(build: impl FnOnce(&mut Document)) -> Self {
        let mut doc = Document::new_default("Test", "2026-01-01T00:00:00Z", "0.1.0");
        {
            let lib = Arc::make_mut(&mut doc.library);
            for (k, p) in [
                (AssetKind::Audio, "a1.wav"),
                (AssetKind::Audio, "a2.wav"),
                (AssetKind::Audio, "a3.wav"),
                (AssetKind::Pdf, "deck.pdf"),
            ] {
                lib.assets.push(asset(k, p));
            }
        }
        build(&mut doc);
        let clock = ManualClock::new();
        let calls: CallLog = Arc::default();
        let shows = Arc::default();
        let engines = EngineSet {
            audio: Box::new(FakeAudio::new(clock.clone(), calls.clone())),
            video: Box::new(TransitionLog {
                inner: FakeVideo::new(clock.clone(), calls.clone()),
                shows: Arc::clone(&shows),
            }),
            docs: Box::new(FakeDocs::new(calls.clone(), 5)),
            control: Box::new(NoControl),
            plugins: None,
        };
        let doc = Arc::new(doc);
        let runner = ShowRunner::new(engines, Box::new(FakeResolver::default()), Arc::clone(&doc));
        Self {
            runner,
            doc,
            clock,
            calls,
            shows,
        }
    }

    fn cmd(&mut self, p: C) -> Result<Vec<sd_model::Event>, sd_model::CommandError> {
        self.runner
            .handle(&Command::new(CommandSource::Ui, p), &self.doc)
    }

    fn advance(&mut self, d: TimeUs) {
        let end = self.clock.now() + d;
        while self.clock.now() < end {
            self.clock.advance(TimeUs::from_millis(5));
            self.runner.tick(&self.doc);
        }
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn starts(&self) -> Vec<(String, TimeUs)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Start { path, fade_in, .. } => Some((
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    fade_in,
                )),
                _ => None,
            })
            .collect()
    }

    fn stops(&self) -> Vec<TimeUs> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Stop { fade, .. } => Some(fade),
                _ => None,
            })
            .collect()
    }

    fn state(&self, number: &str) -> CueState {
        let c = self.doc.sequences[0].find_by_number(number).unwrap();
        self.runner.cue_state(&c.id)
    }
}

fn three_tracks(d: &mut Document) {
    let player = Arc::make_mut(&mut d.players[0]);
    for f in ["a1.wav", "a2.wav", "a3.wav"] {
        player.playlists[0]
            .items
            .push(PlaylistItem::new(AssetId::from_raw(f)));
    }
}

fn play() -> C {
    C::PlayerPlay {
        target: "Main".into(),
        playlist: None,
        item: None,
    }
}

fn names(v: &[(String, TimeUs)]) -> Vec<&str> {
    v.iter().map(|(n, _)| n.as_str()).collect()
}

fn push(doc: &mut Document, cues: Vec<Cue>) {
    Arc::make_mut(&mut doc.sequences[0]).children.extend(cues);
}

#[test]
fn aud_21_global_stop_after_current() {
    let mut r = Rig::new(three_tracks);
    r.cmd(play()).unwrap();
    r.cmd(C::StopAfterCurrent {
        target: "Main".into(),
        enabled: true,
    })
    .unwrap();
    r.advance(TimeUs::from_secs(25));
    assert_eq!(
        names(&r.starts()),
        vec!["a1.wav"],
        "the player stops when the current track ends"
    );
    let pid = r.doc.players[0].id.clone();
    assert_eq!(
        r.runner.player(&pid).unwrap().state(),
        sd_engine::player::PlayState::Stopped
    );
    assert_eq!(
        r.runner.player(&pid).unwrap().standby_item(),
        Some(&r.doc.players[0].playlists[0].items[1].id)
    );
    // Switched off again: playback continues normally.
    r.cmd(C::StopAfterCurrent {
        target: "Main".into(),
        enabled: false,
    })
    .unwrap();
    r.cmd(play()).unwrap();
    r.advance(TimeUs::from_secs(11));
    assert!(names(&r.starts()).len() >= 3, "{:?}", r.starts());
}

#[test]
fn aud_30_fade_in_hierarchy_item_over_playlist_over_global() {
    let mut r = Rig::new(|d| {
        three_tracks(d);
        let player = Arc::make_mut(&mut d.players[0]);
        player.settings.fade_in_us = TimeUs::from_millis(500); // global
        let pl = &mut player.playlists[0];
        pl.fade_in_us = Some(TimeUs::from_secs(2)); // playlist
        pl.items[1].fade_in_us = Some(TimeUs::from_secs(5)); // item
    });
    r.cmd(play()).unwrap();
    r.advance(TimeUs::from_secs(21));
    let s = r.starts();
    assert_eq!(names(&s), vec!["a1.wav", "a2.wav", "a3.wav"]);
    assert_eq!(
        s[0].1,
        TimeUs::from_secs(2),
        "playlist fade beats the global one"
    );
    assert_eq!(
        s[1].1,
        TimeUs::from_secs(5),
        "item fade wins (also on a gapless join)"
    );
    assert_eq!(
        s[2].1,
        TimeUs::ZERO,
        "gapless joins skip the playlist/global fade (sample-exact, AUD-31)"
    );

    let mut r = Rig::new(|d| {
        three_tracks(d);
        Arc::make_mut(&mut d.players[0]).settings.fade_in_us = TimeUs::from_millis(500);
    });
    r.cmd(play()).unwrap();
    assert_eq!(r.starts()[0].1, TimeUs::from_millis(500), "global fallback");
}

#[test]
fn aud_33_manual_switch_modes_cut_fade_then_next_crossfade() {
    // Cut: old voice stops immediately, new one starts at once.
    let mut r = Rig::new(three_tracks);
    r.cmd(play()).unwrap();
    r.advance(TimeUs::from_secs(1));
    r.cmd(C::PlayerNext {
        target: "Main".into(),
        mode: Some(SwitchMode::Cut),
    })
    .unwrap();
    assert_eq!(names(&r.starts()), vec!["a1.wav", "a2.wav"]);
    assert_eq!(r.stops(), vec![TimeUs::ZERO]);

    // Fade → next: old voice fades with the player fade (1.5 s), next is scheduled after it.
    let mut r = Rig::new(three_tracks);
    r.cmd(play()).unwrap();
    r.advance(TimeUs::from_secs(1));
    let now = r.clock.now();
    r.cmd(C::PlayerNext {
        target: "Main".into(),
        mode: Some(SwitchMode::FadeThenNext),
    })
    .unwrap();
    assert_eq!(r.stops(), vec![TimeUs::from_millis(1_500)]);
    let at = r.calls().into_iter().find_map(|c| match c {
        Call::Start { path, at, .. } if path.ends_with("a2.wav") => at,
        _ => None,
    });
    assert_eq!(at, Some(now + TimeUs::from_millis(1_500)));

    // Crossfade (default mode): both overlap with equal fades.
    let mut r = Rig::new(three_tracks);
    r.cmd(play()).unwrap();
    r.advance(TimeUs::from_secs(1));
    r.cmd(C::PlayerNext {
        target: "Main".into(),
        mode: None,
    })
    .unwrap();
    let s = r.starts();
    assert_eq!(names(&s), vec!["a1.wav", "a2.wav"]);
    assert_eq!(r.stops(), vec![TimeUs::from_millis(1_500)]);
    assert_eq!(
        s[1].1,
        TimeUs::from_millis(1_500),
        "incoming fades in meanwhile"
    );
}

#[test]
fn doc_13_slide_transitions_cut_by_default_dissolve_clamped() {
    let deck = |extra: serde_json::Value| {
        let mut p = json!({"asset":"deck.pdf","screen":"Main","layer":1,"action":"open"});
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        Cue::new(kinds::DOCUMENT, "deck")
            .with_number("1")
            .with_params(p)
    };
    let next = || C::DocNext {
        target: "presenter".into(),
    };

    let mut r = Rig::new(|d| push(d, vec![deck(json!({}))]));
    r.cmd(C::Go).unwrap();
    r.advance(TimeUs::from_millis(200));
    r.cmd(next()).unwrap();
    assert_eq!(r.shows.lock().unwrap().last(), Some(&Transition::Cut));

    let mut r = Rig::new(|d| {
        push(
            d,
            vec![deck(
                json!({"page_transition":{"kind":"dissolve","duration_us":5_000_000}}),
            )],
        )
    });
    r.cmd(C::Go).unwrap();
    r.advance(TimeUs::from_millis(200));
    r.cmd(next()).unwrap();
    match r.shows.lock().unwrap().last() {
        Some(Transition::Dissolve(ramp)) => {
            assert_eq!(ramp.duration, TimeUs::from_secs(1), "clamped to ≤ 1 s")
        }
        other => panic!("expected dissolve, got {other:?}"),
    }
    r.advance(TimeUs::from_millis(200));
    r.cmd(C::DocBlack {
        target: "presenter".into(),
        on: Some(true),
    })
    .unwrap();
    assert_eq!(
        r.shows.lock().unwrap().last(),
        Some(&Transition::Cut),
        "black screen always cuts"
    );

    let mut r = Rig::new(|d| {
        push(
            d,
            vec![deck(
                json!({"page_transition":{"kind":"dissolve","duration_us":10_000}}),
            )],
        )
    });
    r.cmd(C::Go).unwrap();
    r.advance(TimeUs::from_millis(200));
    r.cmd(next()).unwrap();
    assert!(
        matches!(r.shows.lock().unwrap().last(), Some(Transition::Dissolve(ramp)) if ramp.duration == TimeUs::from_millis(300)),
        "clamped to ≥ 0.3 s"
    );
}

fn memo(n: &str, triggers: Vec<Trigger>) -> Cue {
    let mut c = Cue::new(kinds::WAIT, n)
        .with_number(n)
        .with_params(json!({}));
    c.timing.duration_us = Some(TimeUs::from_secs(1));
    c.triggers = triggers;
    c
}

#[test]
fn trg_01_show_start_trigger_fires_once_on_first_go() {
    let mut r = Rig::new(|d| {
        push(
            d,
            vec![
                memo("1", vec![]),
                memo("2", vec![]),
                memo("50", vec![Trigger::ShowStart]),
            ],
        )
    });
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state("50"), CueState::Running, "fires with the first GO");
    r.advance(TimeUs::from_secs(2));
    assert_eq!(r.state("50"), CueState::Finished);
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state("50"), CueState::Finished, "only once per session");
    assert!(
        r.runner
            .show_log()
            .iter()
            .any(|e| e.what.contains("show start"))
    );
}

#[test]
fn trg_01_time_of_day_trigger_fires_when_the_clock_passes() {
    let day = (2026, 11, 10);
    let wall = TestWall(Arc::new(Mutex::new(LocalTime {
        date: day,
        secs: 18 * 3600 + 59 * 60 + 59,
    })));
    let at = |t: &str, date: Option<&str>| Trigger::TimeOfDay {
        time: t.into(),
        date: date.map(Into::into),
    };
    let mut r = Rig::new(|d| {
        push(
            d,
            vec![
                memo("1", vec![at("19:00", None)]),
                memo("2", vec![at("19:00:00", Some("2026-11-11"))]),
                memo("3", vec![at("18:00", None)]),
                memo("4", vec![at("bogus", None)]),
            ],
        )
    });
    r.runner.set_wall_clock(Box::new(wall.clone()));
    r.advance(TimeUs::from_millis(500));
    assert!(!r.state("1").is_active());
    wall.0.lock().unwrap().secs = 19 * 3600 + 1;
    r.advance(TimeUs::from_millis(500));
    assert_eq!(r.state("1"), CueState::Running, "19:00 passed");
    assert!(!r.state("2").is_active(), "other date");
    assert!(
        !r.state("3").is_active(),
        "18:00 was before the show opened"
    );
    assert!(!r.state("4").is_active(), "invalid time never fires");

    // Manual run mode: only manual triggers (RUN-01).
    let wall = TestWall(Arc::new(Mutex::new(LocalTime {
        date: day,
        secs: 18 * 3600 + 59 * 60 + 59,
    })));
    let mut r = Rig::new(|d| push(d, vec![memo("1", vec![at("19:00", None)])]));
    r.runner.set_wall_clock(Box::new(wall.clone()));
    r.cmd(C::SetRunMode {
        mode: RunMode::Manual,
    })
    .unwrap();
    r.advance(TimeUs::from_millis(500));
    wall.0.lock().unwrap().secs = 19 * 3600 + 1;
    r.advance(TimeUs::from_millis(500));
    assert!(!r.state("1").is_active());
}

#[test]
fn run_06_jump_back_clears_layers_that_are_filled_later() {
    let mut r = Rig::new(|d| {
        Arc::make_mut(&mut d.library)
            .assets
            .push(asset(AssetKind::Image, "i1.png"));
        push(
            d,
            vec![
                memo("1", vec![]),
                Cue::new(kinds::MEDIA, "bg")
                    .with_number("2")
                    .with_params(json!({"asset":"i1.png","screen":"Main","layer":1})),
                memo("3", vec![]),
            ],
        )
    });
    for _ in 0..2 {
        r.cmd(C::Go).unwrap();
        r.advance(TimeUs::from_millis(100));
    }
    assert!(r.calls().iter().any(|c| matches!(c, Call::Show { .. })));
    let first = r.doc.sequences[0].find_by_number("1").unwrap().id.clone();
    r.cmd(C::CueGoto {
        cue: sd_model::CueRef::id(first),
    })
    .unwrap();
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Clear(s) if s.layer == 0)),
        "the image shown by cue 2 must not stay up when jumping back to cue 1"
    );
}

/// ARC-12: runtime commands return within 1 ms (heavy work lives in engine threads / jobs).
/// Measured on the runner itself with fake engines; debug build, generous for CI noise.
#[test]
fn arc_12_runtime_commands_complete_within_1_ms() {
    let mut r = Rig::new(|d| {
        three_tracks(d);
        let cues = (1..=50)
            .map(|i| {
                Cue::new(kinds::AUDIO, "a")
                    .with_number(&i.to_string())
                    .with_params(json!({"asset":"a1.wav","bus":"Music"}))
            })
            .collect();
        push(d, cues);
    });
    let mut worst = std::time::Duration::ZERO;
    let t0 = std::time::Instant::now();
    let mut n = 0u32;
    for _ in 0..40 {
        for p in [
            C::Go,
            C::PauseAll,
            C::ResumeAll,
            play(),
            C::PlayerNext {
                target: "Main".into(),
                mode: None,
            },
            C::StandbyPrev,
        ] {
            let t = std::time::Instant::now();
            let _ = r.cmd(p);
            worst = worst.max(t.elapsed());
            n += 1;
        }
        r.advance(TimeUs::from_millis(10));
    }
    let mean = t0.elapsed() / n;
    assert!(
        mean < std::time::Duration::from_millis(1),
        "mean runtime command {mean:?} (worst {worst:?})"
    );
}

/// §14.1 P0 cue kinds `screen` and `transport` (no requirement-named test before).
#[test]
fn cue_kinds_screen_and_transport_drive_outputs_and_other_cues() {
    let mut r = Rig::new(|d| {
        push(
            d,
            vec![
                Cue::new(kinds::SCREEN, "blackout")
                    .with_number("1")
                    .with_params(json!({"screen":"Main","action":"blackout","on":true})),
                Cue::new(kinds::TRANSPORT, "start 9")
                    .with_number("2")
                    .with_params(json!({"action":"start","cue":{"number":"9"}})),
                Cue::new(kinds::TRANSPORT, "stop 9")
                    .with_number("3")
                    .with_params(json!({"action":"stop","cue":{"number":"9"}})),
                Cue::new(kinds::AUDIO, "bed")
                    .with_number("9")
                    .with_params(json!({"asset":"a1.wav","bus":"Music"})),
            ],
        )
    });
    r.cmd(C::Go).unwrap();
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Blackout(_, true))),
        "screen cue → blackout"
    );
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state("9"), CueState::Running, "transport start");
    r.advance(TimeUs::from_millis(100));
    // Note: starting a top-level cue (also from a transport cue) moves standby after it —
    // current behaviour, listed in docs/release-0.1-audit.md for review. Run cue 3 directly.
    r.cmd(C::CueStart {
        cue: sd_model::CueRef::Number { number: "3".into() },
    })
    .unwrap();
    r.advance(TimeUs::from_millis(100));
    assert!(!r.state("9").is_active(), "transport stop");
}

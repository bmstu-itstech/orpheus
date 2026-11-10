//! Timeline playback with fake engines and virtual time (TL-01..06, TRG-01, scenario S2).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use sd_core::RuntimeHandler;
use sd_core::clock::{ManualClock, TimeSource};
use sd_core::engines::{LayerSlot, VoiceId};
use sd_engine::params::ControlMessage;
use sd_engine::testing::{Call, CallLog, FakeAudio, FakeDocs, FakeResolver, FakeVideo};
use sd_engine::timeline::TlState;
use sd_engine::{ControlOut, EngineSet, ShowRunner};
use sd_model::cue::{ContinueMode, Cue, CueState, Trigger, kinds};
use sd_model::entities::{Asset, AssetKind, MediaRef, Probe};
use sd_model::ids::AssetId;
use sd_model::timeline::*;
use sd_model::{Command, CommandPayload as C, CommandSource, CueRef, Document, TimeUs};
use serde_json::json;

#[derive(Default, Clone)]
struct RecordingControl(Arc<Mutex<Vec<ControlMessage>>>);

impl ControlOut for RecordingControl {
    fn send(&mut self, msg: &ControlMessage) -> Result<(), String> {
        self.0.lock().unwrap().push(msg.clone());
        Ok(())
    }
}

struct Rig {
    runner: ShowRunner,
    doc: Arc<Document>,
    clock: ManualClock,
    calls: CallLog,
    control: RecordingControl,
    telemetry: Arc<sd_core::telemetry::TelemetryHub>,
}

fn s(x: f64) -> TimeUs {
    TimeUs((x * 1_000_000.0).round() as i64)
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
        probe: Probe::default(),
        tags: vec![],
        extra: Default::default(),
    }
}

fn track(kind: TrackKind, id: &str) -> Track {
    let mut t = Track::new(kind, id);
    t.id = TrackId::from_raw(id);
    t
}

fn clip(id: &str, file: Option<&str>, start: f64, dur: f64) -> Clip {
    let mut c = Clip::new(s(start), s(dur));
    c.id = ClipId::from_raw(id);
    c.asset = file.map(AssetId::from_raw);
    c
}

fn marker(id: &str, t: f64, action: MarkerAction) -> Marker {
    let mut m = Marker::new(s(t), id, action);
    m.id = MarkerId::from_raw(id);
    m
}

const TL: &str = "tl";

impl Rig {
    fn new(tl: Timeline, build: impl FnOnce(&mut Document)) -> Self {
        let mut doc = Document::new_default("Test", "2026-01-01T00:00:00Z", "0.1.0");
        {
            let lib = Arc::make_mut(&mut doc.library);
            for (k, p) in [
                (AssetKind::Audio, "a1.wav"),
                (AssetKind::Audio, "a2.wav"),
                (AssetKind::Audio, "a3.wav"),
                (AssetKind::Video, "v1.mp4"),
                (AssetKind::Image, "i1.png"),
                (AssetKind::Pdf, "deck.pdf"),
            ] {
                lib.assets.push(asset(k, p));
            }
        }
        doc.timelines.push(Arc::new(tl));
        build(&mut doc);
        let issues = sd_model::validate::validate(&doc, &|_| true);
        assert!(
            !issues
                .iter()
                .any(|i| i.severity == sd_model::validate::Severity::Error),
            "{issues:?}"
        );
        let clock = ManualClock::new();
        // A non-zero epoch so that "relative to the anchor" errors cannot hide.
        clock.set(s(12.345_678));
        let calls: CallLog = Arc::default();
        let control = RecordingControl::default();
        let engines = EngineSet {
            audio: Box::new(FakeAudio::new(clock.clone(), calls.clone())),
            video: Box::new(FakeVideo::new(clock.clone(), calls.clone())),
            docs: Box::new(FakeDocs::new(calls.clone(), 5)),
            control: Box::new(control.clone()),
            plugins: None,
        };
        let doc = Arc::new(doc);
        let mut runner =
            ShowRunner::new(engines, Box::new(FakeResolver::default()), Arc::clone(&doc));
        let telemetry = sd_core::telemetry::TelemetryHub::new();
        runner.set_telemetry(Arc::clone(&telemetry));
        Self {
            runner,
            doc,
            clock,
            calls,
            control,
            telemetry,
        }
    }

    fn cmd(&mut self, p: C) -> Result<Vec<sd_model::Event>, sd_model::CommandError> {
        self.runner
            .handle(&Command::new(CommandSource::Ui, p), &self.doc)
    }
    fn tl(&mut self, p: TimelineRuntime) {
        self.cmd(C::TimelineRuntime(p)).unwrap();
    }
    fn play(&mut self) {
        self.tl(TimelineRuntime::Play {
            timeline: TL.into(),
            from_us: None,
        });
    }
    /// Advance virtual time in 2 ms ticks (the app ticks every 2 ms).
    fn advance(&mut self, d: TimeUs) {
        let end = self.clock.now() + d;
        while self.clock.now() < end {
            self.clock.advance(TimeUs::from_millis(2));
            self.runner.tick(&self.doc);
        }
    }
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
    fn clear_calls(&self) {
        self.calls.lock().unwrap().clear();
    }
    /// `(voice, file, at)` of every voice start.
    fn starts(&self) -> Vec<(VoiceId, String, Option<TimeUs>)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Start {
                    voice, path, at, ..
                } => Some((
                    voice,
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    at,
                )),
                _ => None,
            })
            .collect()
    }
    fn shows(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Show { content, .. } => Some(content),
                _ => None,
            })
            .collect()
    }
    fn status(&self) -> Option<(TlState, TimeUs)> {
        self.runner
            .timeline_status(&TimelineId::from_raw(TL))
            .map(|s| (s.state, s.position))
    }
    fn state(&self, number: &str) -> CueState {
        let c = self.doc.sequences[0].find_by_number(number).unwrap();
        self.runner.cue_state(&c.id)
    }
}

fn timeline(tracks: Vec<Track>, markers: Vec<Marker>) -> Timeline {
    let mut tl = Timeline::new("Concert");
    tl.id = TimelineId::from_raw(TL);
    tl.tracks = tracks;
    tl.markers = markers;
    tl
}

#[test]
fn tl_05_audio_clips_are_scheduled_ahead_on_the_master_clock() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![
        clip("x1", Some("a1.wav"), 2.0, 3.0),
        clip("x3", Some("a3.wav"), 5.5, 1.0),
    ];
    let mut b = track(TrackKind::Audio, "B");
    b.clips = vec![clip("x2", Some("a2.wav"), 2.0, 3.0)];
    let mut r = Rig::new(timeline(vec![a, b], vec![]), |_| {});
    let t0 = r.clock.now();
    r.play();
    r.advance(s(1.0));
    assert!(
        r.starts().is_empty(),
        "nothing is due within the lookahead yet"
    );
    r.advance(s(0.6));
    let starts = r.starts();
    assert_eq!(starts.len(), 2, "{starts:?}");
    // Both clips at timeline 2.000 s get the same absolute master-clock time: 0 µs apart
    // (TL-05 "звук↔звук ≤ 1 мс"), handed over ~400 ms in advance.
    for (_, _, at) in &starts {
        assert_eq!(*at, Some(t0 + s(2.0)));
    }
    r.advance(s(3.5));
    let starts = r.starts();
    assert_eq!(starts.len(), 3);
    assert_eq!(starts[2].1, "a3.wav");
    assert_eq!(
        starts[2].2,
        Some(t0 + s(5.5)),
        "sample-exact relative to the anchor"
    );
}

#[test]
fn tl_05_pause_resume_and_seek_keep_positions() {
    let mut a = track(TrackKind::Audio, "A");
    let mut c = clip("x1", Some("a1.wav"), 2.0, 5.0);
    c.offset_us = s(10.0);
    a.clips = vec![c];
    let mut r = Rig::new(timeline(vec![a], vec![]), |_| {});
    r.play();
    r.advance(s(3.0));
    let (voice, _, _) = r.starts()[0].clone();
    r.tl(TimelineRuntime::Pause {
        timeline: TL.into(),
    });
    let (st, pos) = r.status().unwrap();
    assert_eq!(st, TlState::Paused);
    assert!(r.calls().contains(&Call::Pause(voice)));
    r.advance(s(2.0));
    assert_eq!(
        r.status().unwrap().1,
        pos,
        "the playhead does not move while paused"
    );
    r.play();
    assert!(r.calls().contains(&Call::Resume(voice)));
    r.advance(s(0.5));
    let p = r.status().unwrap().1;
    assert!((p - pos - s(0.5)).0.abs() <= 2_000, "{p:?} vs {pos:?}");

    // Seek into the middle of the clip: the old voice is cut, a new one joins at the offset.
    r.clear_calls();
    r.tl(TimelineRuntime::Seek {
        timeline: TL.into(),
        position_us: s(5.0),
    });
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Stop { voice: v, .. } if *v == voice))
    );
    let (v2, _, at) = r.starts()[0].clone();
    assert_eq!(at, None, "joined immediately");
    let file_pos = r.runner.audio().position(v2).unwrap();
    assert_eq!(file_pos, s(13.0), "offset 10 s + (5 s − 2 s)");
    assert_eq!(r.status().unwrap().1, s(5.0));
}

#[test]
fn tl_05_media_clips_follow_the_playhead_within_one_frame() {
    let mut v = track(TrackKind::Media, "V");
    v.clips = vec![
        clip("m1", Some("v1.mp4"), 1.0, 2.0),
        clip("m2", Some("i1.png"), 3.0, 1.0),
    ];
    let mut r = Rig::new(timeline(vec![v], vec![]), |_| {});
    r.play();
    r.advance(s(0.996));
    assert!(r.shows().is_empty());
    assert!(
        r.calls().iter().any(|c| matches!(c, Call::Prepare(_))),
        "prepared ahead"
    );
    r.advance(s(0.006));
    // Shown on the first tick after 1.000 s: ≤ 2 ms late, well under one frame (33 ms).
    assert_eq!(r.shows(), ["/media/v1.mp4"]);
    r.advance(s(2.0));
    assert_eq!(
        r.shows(),
        ["/media/v1.mp4", "/media/i1.png"],
        "back-to-back: no clear"
    );
    assert!(!r.calls().iter().any(|c| matches!(c, Call::Clear(_))));
    r.advance(s(1.1));
    assert!(r.calls().iter().any(|c| matches!(c, Call::Clear(_))));
    assert!(r.status().is_none(), "stopped at the end");
}

#[test]
fn tl_05_loop_plays_the_whole_timeline_again() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![clip("x1", Some("a1.wav"), 0.0, 1.0)];
    let mut tl = timeline(vec![a], vec![]);
    tl.duration_us = Some(s(2.0));
    tl.looping = true;
    let mut r = Rig::new(tl, |_| {});
    let t0 = r.clock.now();
    r.play();
    r.advance(s(4.5));
    let ats: Vec<_> = r.starts().into_iter().map(|(_, _, at)| at).collect();
    assert_eq!(ats.len(), 3, "{ats:?}");
    assert_eq!(ats[0], Some(t0), "first clip starts with the timeline");
    // Later passes: scheduled ahead, ≤ one tick off the ideal loop point.
    for (i, at) in ats.iter().enumerate().skip(1) {
        let want = t0 + s(2.0 * i as f64);
        let got = at.unwrap();
        assert!(
            (got - want).0.abs() <= 2_000,
            "pass {i}: {got:?} vs {want:?}"
        );
    }
    assert_eq!(r.status().unwrap().0, TlState::Playing);
}

#[test]
fn tl_03_hold_marker_waits_for_go_and_nothing_starts_behind_it() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![clip("x1", Some("a1.wav"), 2.2, 1.0)];
    let tl = timeline(vec![a], vec![marker("hold", 2.0, MarkerAction::Hold)]);
    let mut r = Rig::new(tl, |d| {
        Arc::make_mut(&mut d.sequences[0])
            .children
            .push(Cue::new(kinds::MEMO, "next cue").with_number("1"));
    });
    r.play();
    r.advance(s(5.0));
    let st = r.runner.timeline_status(&TimelineId::from_raw(TL)).unwrap();
    assert_eq!(st.state, TlState::Holding);
    assert_eq!(st.position, s(2.0));
    assert_eq!(st.hold, Some(MarkerId::from_raw("hold")));
    assert!(
        r.starts().is_empty(),
        "the clip after the hold was not scheduled"
    );
    // Semi-auto GO releases the hold instead of advancing the Cue List.
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state("1"), CueState::Armed, "cue list untouched");
    r.advance(s(0.3));
    assert_eq!(r.starts().len(), 1);
    assert_eq!(r.status().unwrap().0, TlState::Playing);
    // With nothing holding, GO goes to the Cue List again.
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state("1"), CueState::Finished);
}

#[test]
fn tl_03_jump_loop_region_and_stop_markers() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![clip("x1", Some("a1.wav"), 1.0, 0.5)];
    let tl = timeline(
        vec![a],
        vec![
            marker(
                "loop",
                1.0,
                MarkerAction::Loop {
                    end_us: s(2.0),
                    times: Some(2),
                },
            ),
            marker("start", 3.0, MarkerAction::None),
            marker(
                "jump",
                4.0,
                MarkerAction::Jump {
                    to: MarkerId::from_raw("end"),
                },
            ),
            marker("skipped", 5.0, MarkerAction::Hold),
            marker("end", 6.0, MarkerAction::None),
            marker("stop", 6.5, MarkerAction::Stop),
        ],
    );
    let mut tl = tl;
    tl.duration_us = Some(s(10.0));
    let mut r = Rig::new(tl, |_| {});
    r.play();
    // 0→2 s, loop back twice (1→2, 1→2), then on: 4 s real time = timeline 2 s.
    r.advance(s(3.95));
    assert_eq!(
        r.starts().len(),
        3,
        "region played three times (two repeats)"
    );
    let pos = r.status().unwrap().1;
    assert!((pos - s(1.95)).0.abs() <= 4_000, "{pos:?}");
    // 2 s → 4 s (jump) → 6 s → 6.5 s stop (2.55 s); the hold at 5 s is jumped over.
    r.advance(s(2.5));
    assert_eq!(r.status().unwrap().0, TlState::Playing);
    r.advance(s(0.1));
    assert!(r.status().is_none(), "stopped by the stop marker");
}

#[test]
fn tl_03_open_loop_vamps_until_go() {
    let tl = {
        let mut tl = timeline(
            vec![],
            vec![marker(
                "vamp",
                1.0,
                MarkerAction::Loop {
                    end_us: s(2.0),
                    times: None,
                },
            )],
        );
        tl.duration_us = Some(s(3.0));
        tl
    };
    let mut r = Rig::new(tl, |_| {});
    r.play();
    r.advance(s(6.0));
    let pos = r.status().unwrap().1;
    assert!(pos >= s(1.0) && pos < s(2.0), "still vamping: {pos:?}");
    r.cmd(C::Go).unwrap();
    r.advance(s(2.1));
    assert!(r.status().is_none(), "released: played out to the end");
}

#[test]
fn trg_01_timeline_marker_triggers_a_cue() {
    let tl = timeline(vec![], vec![marker("m", 1.5, MarkerAction::None)]);
    let mut tl = tl;
    tl.duration_us = Some(s(3.0));
    let mut r = Rig::new(tl, |d| {
        let mut c = Cue::new(kinds::AUDIO, "sting")
            .with_number("7")
            .with_params(json!({"asset": "a2.wav"}));
        c.triggers.push(Trigger::TimelineMarker {
            timeline: TimelineId::from_raw(TL),
            marker: MarkerId::from_raw("m"),
        });
        Arc::make_mut(&mut d.sequences[0]).children.push(c);
    });
    r.play();
    r.advance(s(1.4));
    assert_ne!(r.state("7"), CueState::Running);
    r.advance(s(0.2));
    assert_eq!(r.state("7"), CueState::Running);
    assert_eq!(r.starts().last().unwrap().1, "a2.wav");
}

#[test]
fn tl_06_timeline_cue_runs_until_the_timeline_ends_then_auto_follows() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![clip("x1", Some("a1.wav"), 0.5, 1.0)];
    let mut r = Rig::new(timeline(vec![a], vec![]), |d| {
        let mut tc = Cue::new(kinds::TIMELINE, "Concert")
            .with_number("1")
            .with_params(json!({ "timeline": "Concert" }));
        tc.continue_mode = ContinueMode::AutoFollow;
        let next = Cue::new(kinds::AUDIO, "after")
            .with_number("2")
            .with_params(json!({ "asset": "a3.wav" }));
        Arc::make_mut(&mut d.sequences[0])
            .children
            .extend([tc, next]);
    });
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state("1"), CueState::Running);
    assert_eq!(r.status().unwrap().0, TlState::Playing);
    r.advance(s(1.0));
    assert_eq!(r.state("1"), CueState::Running);
    r.advance(s(0.6));
    assert_eq!(r.state("1"), CueState::Finished, "timeline ended at 1.5 s");
    assert_eq!(r.state("2"), CueState::Running, "auto-follow");
    assert_eq!(r.starts().last().unwrap().1, "a3.wav");

    // Stopping the cue stops its timeline.
    r.cmd(C::CueStart {
        cue: CueRef::number("1"),
    })
    .unwrap();
    r.advance(s(0.6));
    assert!(r.status().is_some());
    r.cmd(C::CueStop {
        cue: CueRef::number("1"),
        fade_us: None,
        hard: true,
    })
    .unwrap();
    assert!(r.status().is_none());
    assert_eq!(r.state("1"), CueState::Stopped);
}

#[test]
fn tl_01_document_and_control_events_fire_once_and_are_chased_on_seek() {
    let mut d = track(TrackKind::Document, "D");
    d.layer = Some(2);
    let mut open = clip("d1", Some("deck.pdf"), 1.0, 0.0);
    open.page = Some(2);
    let mut next = clip("d2", None, 2.0, 0.0);
    next.page = Some(3);
    d.clips = vec![open, next];
    let mut ctl = track(TrackKind::Control, "C");
    let mut send = clip("c1", None, 1.5, 0.0);
    send.messages =
        vec![json!({"protocol": "osc", "target": "127.0.0.1:9000", "address": "/go", "args": [1]})];
    ctl.clips = vec![send];
    let mut tl = timeline(vec![d, ctl], vec![]);
    tl.duration_us = Some(s(4.0));
    let mut r = Rig::new(tl, |_| {});
    r.play();
    r.advance(s(2.5));
    let deck = AssetId::from_raw("deck.pdf");
    let pages: Vec<u32> = r
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::RenderPage(a, p) if a == deck => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(pages, [2, 3]);
    let sent = r.control.0.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(matches!(&sent[0], ControlMessage::Osc { address, .. } if address == "/go"));
    let slot = LayerSlot {
        screen: r.doc.screens[0].id.clone(),
        layer: 1,
    };
    assert_eq!(r.runner.doc_state(&slot).unwrap().page, 3);

    // Seek back to 1.7 s: the document is chased to page 2, the control send is not repeated.
    r.clear_calls();
    r.tl(TimelineRuntime::Seek {
        timeline: TL.into(),
        position_us: s(1.7),
    });
    assert_eq!(r.runner.doc_state(&slot).unwrap().page, 2);
    r.advance(s(0.5));
    assert_eq!(r.runner.doc_state(&slot).unwrap().page, 3);
    assert_eq!(r.control.0.lock().unwrap().len(), 1);
    r.advance(s(2.0));
    assert!(
        r.runner.doc_state(&slot).is_none(),
        "cleared when the timeline stops"
    );
}

#[test]
fn tl_02_automation_track_drives_bus_gain_along_the_curve() {
    let mut auto = track(TrackKind::Automation, "Fade");
    auto.target = Some(AutomationTarget::BusGain {
        bus: "Music".into(),
    });
    auto.keyframes = vec![
        Keyframe::new(s(0.0), -60.0),
        Keyframe::new(s(2.0), 0.0).with(Interp::Step),
        Keyframe::new(s(3.0), -10.0),
    ];
    let mut r = Rig::new(timeline(vec![auto], vec![]), |_| {});
    let music = r.doc.buses.by_name_or_id("Music").unwrap().id.clone();
    r.play();
    let gain_at = |r: &Rig| {
        r.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::BusGain { bus, db, .. } if bus == music => Some(db),
                _ => None,
            })
            .next_back()
            .unwrap()
    };
    r.advance(s(1.0));
    assert!((gain_at(&r) + 30.0).abs() < 0.2, "{}", gain_at(&r));
    r.advance(s(1.5));
    assert!(
        (gain_at(&r) - 0.0).abs() < 0.01,
        "step holds 0 dB: {}",
        gain_at(&r)
    );
}

#[test]
fn tl_05_global_pause_and_panic_include_timelines() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![clip("x1", Some("a1.wav"), 0.0, 5.0)];
    let mut r = Rig::new(timeline(vec![a], vec![]), |_| {});
    r.play();
    r.advance(s(1.0));
    r.cmd(C::PauseAll).unwrap();
    assert_eq!(r.status().unwrap().0, TlState::Paused);
    r.advance(s(1.0));
    r.cmd(C::ResumeAll).unwrap();
    assert_eq!(r.status().unwrap().0, TlState::Playing);
    let p = r.status().unwrap().1;
    assert!((p - s(1.0)).0.abs() <= 2_000, "{p:?}");
    r.cmd(C::Panic { hard: true }).unwrap();
    assert!(r.status().is_none());
}

#[test]
fn tl_05_telemetry_publishes_the_playhead() {
    let mut a = track(TrackKind::Audio, "A");
    a.clips = vec![clip("x1", Some("a1.wav"), 0.0, 5.0)];
    let mut r = Rig::new(timeline(vec![a], vec![]), |_| {});
    r.play();
    r.advance(s(1.0));
    let v = r.telemetry.slot("timeline.tl").get().unwrap();
    assert_eq!(v["state"], "playing");
    assert_eq!(v["length_us"], 5_000_000);
    let p = v["position_us"].as_i64().unwrap();
    assert!((900_000..=1_000_000).contains(&p), "{p}");
    r.tl(TimelineRuntime::Stop {
        timeline: TL.into(),
    });
    assert_eq!(
        r.telemetry.slot("timeline.tl").get().unwrap()["state"],
        "stopped"
    );
}

/// Scenario S2 (§3.2): a prepared concert timeline — intro video, music, lyric slides — runs
/// from one button without intervention; the operator can pause, skip and correct.
#[test]
fn s2_concert_timeline_runs_unattended_from_one_go() {
    let mut video = track(TrackKind::Media, "Video");
    video.clips = vec![clip("intro", Some("v1.mp4"), 0.0, 5.0)];
    let mut music = track(TrackKind::Audio, "Music");
    let mut m = clip("song", Some("a1.wav"), 4.0, 16.0);
    m.fade_in_us = s(1.0);
    music.clips = vec![m];
    let mut slides = track(TrackKind::Document, "Lyrics");
    slides.layer = Some(2);
    let mut open = clip("s1", Some("deck.pdf"), 5.0, 0.0);
    open.page = Some(1);
    let mut p2 = clip("s2", None, 10.0, 0.0);
    p2.page = Some(2);
    let mut p3 = clip("s3", None, 15.0, 0.0);
    p3.page = Some(3);
    slides.clips = vec![open, p2, p3];
    let tl = timeline(vec![video, music, slides], vec![]);
    let mut r = Rig::new(tl, |d| {
        Arc::make_mut(&mut d.sequences[0]).children.push(
            Cue::new(kinds::TIMELINE, "Concert")
                .with_number("1")
                .with_params(json!({ "timeline": TL })),
        );
    });
    // One GO.
    r.cmd(C::Go).unwrap();
    r.advance(s(6.0));
    assert_eq!(r.shows()[0], "/media/v1.mp4");
    assert_eq!(r.starts().len(), 1);
    // The operator pauses for a moment, then continues.
    r.cmd(C::PauseAll).unwrap();
    r.advance(s(3.0));
    r.cmd(C::ResumeAll).unwrap();
    // …and skips ahead to the last verse.
    r.tl(TimelineRuntime::Seek {
        timeline: TL.into(),
        position_us: s(14.0),
    });
    r.advance(s(7.0));
    let deck = AssetId::from_raw("deck.pdf");
    let pages: Vec<u32> = r
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::RenderPage(a, p) if a == deck => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(pages.first(), Some(&1));
    assert_eq!(pages.last(), Some(&3));
    assert_eq!(
        r.state("1"),
        CueState::Finished,
        "the timeline cue completed"
    );
    assert!(r.status().is_none());
    let _ = PathBuf::new();
}

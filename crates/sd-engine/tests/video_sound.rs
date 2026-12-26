//! VID-40: the sound of videos plays through the audio engine on a bus, started at the same
//! planned master-clock time as the picture (CLK-03), and follows every transport action of
//! its layer. Fake engines with virtual time (§19.1).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use sd_core::RuntimeHandler;
use sd_core::clock::{ManualClock, TimeSource};
use sd_core::engines::{LayerSlot, VoiceId};
use sd_engine::testing::{Call, CallLog, FakeAudio, FakeDocs, FakeResolver, FakeVideo};
use sd_engine::video_sound::{AV_LEAD_ARMED, AV_LEAD_UNARMED};
use sd_engine::{EngineSet, NoControl, ShowRunner};
use sd_model::cue::{Cue, CueState, kinds};
use sd_model::entities::*;
use sd_model::ids::{AssetId, BusId};
use sd_model::{Command, CommandPayload as C, CommandSource, CueRef, Document, TimeUs};
use serde_json::{Value, json};

struct Rig {
    runner: ShowRunner,
    doc: Arc<Document>,
    clock: ManualClock,
    calls: CallLog,
    planned: Arc<Mutex<HashMap<LayerSlot, TimeUs>>>,
}

fn asset(id: &str, kind: AssetKind, probe: Probe) -> Asset {
    Asset {
        id: AssetId::from_raw(id),
        kind,
        name: None,
        media_ref: MediaRef {
            path_rel: format!("{id}.mp4"),
            ..Default::default()
        },
        probe,
        tags: vec![],
        extra: Default::default(),
    }
}

fn ms(v: i64) -> TimeUs {
    TimeUs::from_millis(v)
}

impl Rig {
    /// `cues`: params of media cues 1, 2, … (in order).
    fn new(cues: Vec<Value>, build: impl FnOnce(&mut Document)) -> Self {
        let mut doc = Document::new_default("Test", "2026-01-01T00:00:00Z", "0.1.0");
        {
            let lib = Arc::make_mut(&mut doc.library);
            // not probed (unknown: try the sound)
            lib.assets
                .push(asset("clip", AssetKind::Video, Probe::default()));
            // probed: picture only
            lib.assets.push(asset(
                "silent",
                AssetKind::Video,
                Probe {
                    width: Some(1280),
                    height: Some(720),
                    duration_us: Some(TimeUs::from_secs(5)),
                    ..Default::default()
                },
            ));
            // probed: picture and sound
            lib.assets.push(asset(
                "loud",
                AssetKind::Video,
                Probe {
                    width: Some(1280),
                    height: Some(720),
                    channels: Some(2),
                    sample_rate: Some(48_000),
                    duration_us: Some(TimeUs::from_secs(5)),
                    ..Default::default()
                },
            ));
        }
        let seq = Arc::make_mut(&mut doc.sequences[0]);
        for (i, p) in cues.into_iter().enumerate() {
            let n = (i + 1).to_string();
            seq.children.push(
                Cue::new(kinds::MEDIA, &format!("V{n}"))
                    .with_number(&n)
                    .with_params(p),
            );
        }
        build(&mut doc);
        let clock = ManualClock::new();
        let calls: CallLog = Arc::default();
        let mut video = FakeVideo::new(clock.clone(), calls.clone());
        video.video_duration = TimeUs::from_secs(5);
        let planned = Arc::clone(&video.planned);
        let engines = EngineSet {
            audio: Box::new(FakeAudio::new(clock.clone(), calls.clone())),
            video: Box::new(video),
            docs: Box::new(FakeDocs::new(calls.clone(), 5)),
            control: Box::new(NoControl),
            plugins: None,
        };
        let doc = Arc::new(doc);
        let runner = ShowRunner::new(engines, Box::new(FakeResolver::default()), doc.clone());
        Self {
            runner,
            doc,
            clock,
            calls,
            planned,
        }
    }
    fn cmd(&mut self, p: C) {
        self.runner
            .handle(&Command::new(CommandSource::Ui, p), &self.doc)
            .unwrap();
    }
    fn advance(&mut self, d: TimeUs) {
        let end = self.clock.now() + d;
        while self.clock.now() < end {
            self.clock.advance(ms(5));
            self.runner.tick(&self.doc);
        }
    }
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
    fn clear_calls(&self) {
        self.calls.lock().unwrap().clear();
    }
    fn slot(&self, layer: usize) -> LayerSlot {
        LayerSlot {
            screen: self.doc.screens[0].id.clone(),
            layer,
        }
    }
    fn bus(&self, name: &str) -> BusId {
        self.doc.buses.by_name_or_id(name).unwrap().id.clone()
    }
    /// `(voice, file, bus, at, gain, clock_locked)` of voice starts.
    fn starts(&self) -> Vec<(VoiceId, String, BusId, Option<TimeUs>, f32, bool)> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Start {
                    voice,
                    path,
                    bus,
                    at,
                    gain_db,
                    clock_locked,
                    ..
                } => Some((
                    voice,
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    bus,
                    at,
                    gain_db,
                    clock_locked,
                )),
                _ => None,
            })
            .collect()
    }
    fn voice(&self) -> VoiceId {
        self.starts().last().expect("a voice started").0
    }
    fn go(&mut self, n: &str) {
        self.cmd(C::CueStart {
            cue: CueRef::number(n),
        });
    }
    /// |audio position − video position| of layer `layer`.
    fn av_offset(&self, layer: usize) -> TimeUs {
        let v = self
            .runner
            .layer_media(&self.slot(layer))
            .unwrap()
            .audio
            .unwrap();
        let a = self.runner.audio().position(v).unwrap();
        let p = self.runner.video().position(&self.slot(layer)).unwrap();
        TimeUs((a - p).0.abs())
    }
}

fn media(asset: &str) -> Value {
    json!({ "asset": asset, "screen": "Main", "layer": 1 })
}

#[test]
fn vid_40_sound_starts_on_the_bus_at_the_pictures_planned_time() {
    let mut r = Rig::new(vec![media("clip")], |_| {});
    let t0 = r.clock.now();
    r.go("1");
    let starts = r.starts();
    assert_eq!(starts.len(), 1, "{starts:?}");
    let (_, file, bus, at, gain, locked) = starts[0].clone();
    assert_eq!(file, "clip.mp4");
    assert_eq!(bus, r.bus("Master"), "default bus: Master (no `Video` bus)");
    assert!(locked, "video sound is clock-locked");
    assert_eq!(gain, 0.0);
    assert_eq!(
        at,
        Some(t0 + AV_LEAD_ARMED),
        "the standby cue was armed automatically (VID-30): short lead"
    );
    let planned = r.planned.lock().unwrap().get(&r.slot(0)).copied();
    assert_eq!(
        planned, at,
        "picture and sound share the planned start (CLK-03)"
    );
    r.advance(ms(400));
    assert_eq!(r.av_offset(0), TimeUs::ZERO);
    let m = r.runner.layer_media(&r.slot(0)).unwrap();
    assert_eq!(m.audio, Some(r.voice()));
}

#[test]
fn vid_40_armed_video_preloads_its_sound_and_starts_with_a_short_lead() {
    let mut r = Rig::new(vec![media("clip")], |_| {});
    r.cmd(C::CueArm {
        cue: CueRef::number("1"),
    });
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Preload(p) if p.ends_with("clip.mp4"))),
        "sound preloaded with the decoder preroll: {:?}",
        r.calls()
    );
    let t0 = r.clock.now();
    r.go("1");
    assert_eq!(r.starts()[0].3, Some(t0 + AV_LEAD_ARMED));
    assert_eq!(
        r.planned.lock().unwrap().get(&r.slot(0)).copied(),
        Some(t0 + AV_LEAD_ARMED)
    );
}

#[test]
fn vid_40_bus_volume_mute_and_silent_files() {
    // explicit bus + volume
    let mut r = Rig::new(
        vec![
            json!({ "asset": "loud", "screen": "Main", "bus": "Presentation", "volume_db": -6.0 }),
        ],
        |_| {},
    );
    r.go("1");
    let (_, _, bus, _, gain, _) = r.starts()[0].clone();
    assert_eq!((bus, gain), (r.bus("Presentation"), -6.0));

    // a `Video` bus is the default when the project has one
    let mut r = Rig::new(vec![media("clip")], |d| {
        let b = Arc::make_mut(&mut d.buses);
        let master = b.master().unwrap().id.clone();
        b.buses.push(Bus::new("Video", Some(master)));
    });
    r.go("1");
    assert_eq!(r.starts()[0].2, r.bus("Video"));

    // mute → no sound; probed without an audio stream → no attempt
    let mut r = Rig::new(
        vec![
            json!({ "asset": "clip", "screen": "Main", "mute": true }),
            media("silent"),
        ],
        |_| {},
    );
    r.go("1");
    r.go("2");
    assert!(r.starts().is_empty(), "{:?}", r.starts());
    assert_eq!(
        r.runner.cue_state(&r.doc.sequences[0].children[1].id),
        CueState::Running
    );
}

#[test]
fn vid_40_layer_transport_moves_sound_with_picture() {
    let mut r = Rig::new(vec![], |_| {});
    let screen = r.doc.screens[0].id.as_str().to_owned();
    let t0 = r.clock.now();
    r.cmd(C::LayerPlay {
        screen: screen.clone(),
        layer: "1".into(),
        asset: AssetId::from_raw("loud"),
        looping: false,
        fade_us: None,
    });
    let (v, _, bus, at, _, _) = r.starts()[0].clone();
    assert_eq!(bus, r.bus("Master"), "Screens tab: default bus");
    assert_eq!(at, Some(t0 + AV_LEAD_UNARMED));
    r.advance(ms(1_000));
    assert_eq!(r.av_offset(0), TimeUs::ZERO);

    r.clear_calls();
    r.cmd(C::LayerPause {
        screen: screen.clone(),
        layer: "1".into(),
    });
    assert!(r.calls().contains(&Call::Pause(v)));
    r.advance(ms(700));
    r.cmd(C::LayerResume {
        screen: screen.clone(),
        layer: "1".into(),
    });
    assert!(r.calls().contains(&Call::Resume(v)));
    r.advance(ms(300));
    assert_eq!(r.av_offset(0), TimeUs::ZERO, "after pause/resume");

    r.cmd(C::LayerSeek {
        screen: screen.clone(),
        layer: "1".into(),
        position_us: ms(3_000),
    });
    assert!(r.calls().contains(&Call::Seek(v, ms(3_000))));
    r.advance(ms(200));
    assert_eq!(r.av_offset(0), TimeUs::ZERO, "after seek");

    // opacity is not volume
    r.cmd(C::LayerOpacity {
        screen: screen.clone(),
        layer: "1".into(),
        value: 0.2,
        fade_us: None,
    });
    assert!(!r.calls().iter().any(|c| matches!(c, Call::VoiceGain(..))));

    // loop on: the content is reopened → a new voice continues at the same position
    r.clear_calls();
    r.cmd(C::LayerLoop {
        screen: screen.clone(),
        layer: "1".into(),
        on: true,
    });
    let calls = r.calls();
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::Stop { voice, .. } if *voice == v))
    );
    let v2 = r.voice();
    assert_ne!(v2, v);
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, Call::Seek(x, _) if *x == v2))
    );
    r.advance(ms(500));
    assert_eq!(r.av_offset(0), TimeUs::ZERO, "after loop reopen");

    // clear with a fade: the sound fades with the picture
    r.clear_calls();
    r.cmd(C::LayerClear {
        screen,
        layer: "1".into(),
        fade_us: Some(ms(800)),
    });
    assert!(r.calls().contains(&Call::Stop {
        voice: v2,
        fade: ms(800)
    }));
    assert!(r.runner.layer_media(&r.slot(0)).is_none());
}

#[test]
fn vid_40_global_pause_stop_panic_and_end_of_picture() {
    let mut r = Rig::new(vec![media("clip"), media("loud")], |_| {});
    r.go("1");
    r.advance(ms(500));
    let v = r.voice();
    r.clear_calls();
    r.cmd(C::PauseAll);
    assert!(r.calls().contains(&Call::Pause(v)));
    r.advance(ms(400));
    r.cmd(C::ResumeAll);
    assert!(r.calls().contains(&Call::Resume(v)));
    r.advance(ms(100));
    assert_eq!(r.av_offset(0), TimeUs::ZERO, "after global pause");

    // soft panic: the sound fades over the panic fade
    r.cmd(C::Panic { hard: false });
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Stop { voice, fade } if *voice == v && *fade == ms(1_500))),
        "{:?}",
        r.calls()
    );

    // the picture ends → its sound ends (even if the track is longer)
    r.go("2");
    let v2 = r.voice();
    r.clear_calls();
    r.advance(TimeUs::from_secs(6));
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Stop { voice, .. } if *voice == v2)),
        "{:?}",
        r.calls()
    );
    assert_eq!(
        r.runner.cue_state(&r.doc.sequences[0].children[1].id),
        CueState::Finished
    );
}

#[test]
fn vid_40_cue_stop_fade_cue_and_document_takeover() {
    let mut r = Rig::new(
        vec![
            media("clip"),
            json!({ "target": { "cue": "PLACEHOLDER" }, "to": -20.0, "duration_us": 1_000_000 }),
        ],
        |_| {},
    );
    // the fade cue targets cue 1 by id
    let id = r.doc.sequences[0].children[0].id.clone();
    {
        let mut d = (*r.doc).clone();
        let seq = Arc::make_mut(&mut d.sequences[0]);
        seq.children[1].kind = kinds::FADE.into();
        seq.children[1].params =
            json!({ "target": { "cue": id.as_str() }, "to": -20.0, "duration_us": 1_000_000 });
        r.doc = Arc::new(d);
        r.runner
            .document_changed(&r.doc, &[sd_model::event::DocChange::All]);
    }
    r.go("1");
    let v = r.voice();
    r.go("2");
    assert!(
        r.calls().contains(&Call::VoiceGain(v, -20.0)),
        "a fade cue on a video cue fades its sound: {:?}",
        r.calls()
    );
    r.cmd(C::CueStop {
        cue: CueRef::number("1"),
        fade_us: Some(ms(600)),
        hard: false,
    });
    assert!(r.calls().contains(&Call::Stop {
        voice: v,
        fade: ms(600)
    }));

    // a document taking the layer silences the video
    r.go("1");
    let v2 = r.voice();
    r.clear_calls();
    let mut d = (*r.doc).clone();
    {
        let lib = Arc::make_mut(&mut d.library);
        let mut a = asset("deck", AssetKind::Pdf, Probe::default());
        a.media_ref.path_rel = "deck.pdf".into();
        lib.assets.push(a);
        let seq = Arc::make_mut(&mut d.sequences[0]);
        seq.children.push(
            Cue::new(kinds::DOCUMENT, "Deck")
                .with_number("3")
                .with_params(json!({ "asset": "deck", "screen": "Main", "layer": 1 })),
        );
    }
    r.doc = Arc::new(d);
    r.runner
        .document_changed(&r.doc, &[sd_model::event::DocChange::All]);
    r.go("3");
    assert!(
        r.calls()
            .iter()
            .any(|c| matches!(c, Call::Stop { voice, .. } if *voice == v2)),
        "{:?}",
        r.calls()
    );
}

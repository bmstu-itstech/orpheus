//! Screens workspace runtime: `layer.*` commands share the `media` cue engine path; slot
//! records follow layer reorders (VID-10/11/12/14, RUN-04/05).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use sd_core::RuntimeHandler;
use sd_core::clock::{ManualClock, TimeSource};
use sd_core::engines::LayerSlot;
use sd_core::telemetry::TelemetryHub;
use sd_engine::testing::{Call, CallLog, FakeAudio, FakeDocs, FakeResolver, FakeVideo};
use sd_engine::{EngineSet, NoControl, ShowRunner};
use sd_model::cue::{Cue, CueState, kinds};
use sd_model::entities::*;
use sd_model::event::DocChange;
use sd_model::ids::AssetId;
use sd_model::{Command, CommandPayload as C, CommandSource, CueRef, Document, TimeUs};
use serde_json::json;

struct Rig {
    runner: ShowRunner,
    doc: Arc<Document>,
    clock: ManualClock,
    calls: CallLog,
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
            duration_us: (kind == AssetKind::Video).then_some(TimeUs::from_secs(30)),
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
                (AssetKind::Video, "v1.mp4"),
                (AssetKind::Image, "i1.png"),
                (AssetKind::Audio, "a1.wav"),
            ] {
                lib.assets.push(asset(k, p));
            }
        }
        build(&mut doc);
        let clock = ManualClock::new();
        let calls: CallLog = Arc::default();
        let engines = EngineSet {
            audio: Box::new(FakeAudio::new(clock.clone(), calls.clone())),
            video: Box::new(FakeVideo::new(clock.clone(), calls.clone())),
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
    fn screen(&self) -> &Screen {
        &self.doc.screens[0]
    }
    fn slot(&self, layer: usize) -> LayerSlot {
        LayerSlot {
            screen: self.screen().id.clone(),
            layer,
        }
    }
    fn layer_id(&self, i: usize) -> String {
        self.screen().layers[i].id.as_str().to_owned()
    }
    fn edit(&mut self, f: impl FnOnce(&mut Screen)) {
        let mut d = (*self.doc).clone();
        let s = Arc::make_mut(&mut d.screens[0]);
        f(s);
        let id = s.id.clone();
        self.doc = Arc::new(d);
        self.runner
            .document_changed(&self.doc, &[DocChange::Screen(id)]);
    }
    fn play(&mut self, layer: usize, asset: &str) {
        let (screen, layer) = (self.screen().id.as_str().to_owned(), self.layer_id(layer));
        self.cmd(C::LayerPlay {
            screen,
            layer,
            asset: AssetId::from_raw(asset),
            looping: false,
            fade_us: Some(TimeUs::from_millis(500)),
        })
        .unwrap();
    }
}

#[test]
fn vid_11_layer_play_uses_the_media_cue_path_and_reports_media() {
    let mut r = Rig::new(|_| {});
    r.play(1, "v1.mp4");
    assert!(r.calls().iter().any(|c| matches!(
        c,
        Call::Show { slot, content } if slot.layer == 1 && content.ends_with("v1.mp4")
    )));
    let m = r.runner.layer_media(&r.slot(1)).unwrap();
    assert!(m.is_video && !m.paused && m.cue.is_none());
    // Not a video / image → refused with a message.
    let screen = r.screen().id.as_str().to_owned();
    let e = r
        .cmd(C::LayerPlay {
            screen,
            layer: "1".into(),
            asset: AssetId::from_raw("a1.wav"),
            looping: false,
            fade_us: None,
        })
        .unwrap_err();
    assert!(e.message.contains("not a video"), "{}", e.message);
}

#[test]
fn vid_14_layer_transport_pause_resume_seek_clear() {
    let mut r = Rig::new(|_| {});
    r.play(0, "v1.mp4");
    let (screen, layer) = (r.screen().id.as_str().to_owned(), r.layer_id(0));
    r.cmd(C::LayerPause {
        screen: screen.clone(),
        layer: layer.clone(),
    })
    .unwrap();
    assert!(r.runner.layer_media(&r.slot(0)).unwrap().paused);
    r.cmd(C::LayerSeek {
        screen: screen.clone(),
        layer: layer.clone(),
        position_us: TimeUs::from_secs(10),
    })
    .unwrap();
    r.cmd(C::LayerResume {
        screen: screen.clone(),
        layer: layer.clone(),
    })
    .unwrap();
    let calls = r.calls();
    assert!(calls.contains(&Call::VideoPause(r.slot(0))));
    assert!(calls.contains(&Call::VideoSeek(r.slot(0), TimeUs::from_secs(10))));
    assert!(calls.contains(&Call::VideoResume(r.slot(0))));
    assert!(!r.runner.layer_media(&r.slot(0)).unwrap().paused);
    r.cmd(C::LayerClear {
        screen,
        layer,
        fade_us: Some(TimeUs::from_millis(500)),
    })
    .unwrap();
    assert!(r.calls().contains(&Call::Clear(r.slot(0))));
    assert!(r.runner.layer_media(&r.slot(0)).is_none());
}

#[test]
fn vid_12_loop_toggle_reopens_at_the_current_position() {
    let mut r = Rig::new(|_| {});
    r.play(0, "v1.mp4");
    let (screen, layer) = (r.screen().id.as_str().to_owned(), r.layer_id(0));
    r.cmd(C::LayerLoop {
        screen: screen.clone(),
        layer: layer.clone(),
        on: true,
    })
    .unwrap();
    let shows = r
        .calls()
        .iter()
        .filter(|c| matches!(c, Call::Show { .. }))
        .count();
    assert_eq!(shows, 2, "reopened with the loop mode");
    assert!(r.runner.layer_media(&r.slot(0)).unwrap().params.looping != Default::default());
    // Looping video never finishes (fake: 30 s).
    r.advance(TimeUs::from_secs(31));
    assert!(!r.runner.layer_media(&r.slot(0)).unwrap().finished);
    // Images can't loop.
    r.play(1, "i1.png");
    assert!(
        r.cmd(C::LayerLoop {
            screen,
            layer: r.layer_id(1),
            on: true
        })
        .is_err()
    );
}

#[test]
fn vid_13_finished_video_is_reported_on_its_layer() {
    let mut r = Rig::new(|_| {});
    r.play(0, "v1.mp4");
    r.advance(TimeUs::from_secs(31));
    assert!(r.runner.layer_media(&r.slot(0)).unwrap().finished);
}

#[test]
fn vid_11_operator_takes_a_layer_from_a_cue_and_a_cue_takes_it_back() {
    let mut r = Rig::new(|d| {
        let c = Cue::new(kinds::MEDIA, "clip")
            .with_number("1")
            .with_params(json!({"asset":"v1.mp4","screen":"Main","layer":1}));
        Arc::make_mut(&mut d.sequences[0]).children.push(c);
    });
    let cue = r.doc.sequences[0].find_by_number("1").unwrap().id.clone();
    r.cmd(C::CueStart {
        cue: CueRef::id(cue.clone()),
    })
    .unwrap();
    assert_eq!(r.runner.cue_state(&cue), CueState::Running);
    assert_eq!(
        r.runner.layer_media(&r.slot(0)).unwrap().cue.as_ref(),
        Some(&cue),
        "cue media is visible to the Screens transport"
    );
    r.play(0, "i1.png");
    assert_eq!(r.runner.cue_state(&cue), CueState::Stopped);
    assert!(r.runner.layer_media(&r.slot(0)).unwrap().cue.is_none());
    r.cmd(C::CueStart {
        cue: CueRef::id(cue.clone()),
    })
    .unwrap();
    assert_eq!(
        r.runner.layer_media(&r.slot(0)).unwrap().cue.as_ref(),
        Some(&cue)
    );
}

#[test]
fn run_05_stop_all_clears_and_run_04_pause_all_pauses_operator_layers() {
    let mut r = Rig::new(|_| {});
    r.play(0, "v1.mp4");
    r.cmd(C::PauseAll).unwrap();
    assert!(r.runner.layer_media(&r.slot(0)).unwrap().paused);
    r.cmd(C::ResumeAll).unwrap();
    assert!(!r.runner.layer_media(&r.slot(0)).unwrap().paused);
    r.cmd(C::StopAll { fade_us: None }).unwrap();
    assert!(r.runner.layer_media(&r.slot(0)).is_none());
    assert!(r.calls().contains(&Call::Clear(r.slot(0))));
}

#[test]
fn vid_10_reorder_and_remove_layers_keep_slot_records_on_their_layer() {
    let mut r = Rig::new(|_| {});
    r.play(0, "v1.mp4");
    // Move the bottom layer to the top.
    r.edit(|s| s.layers.rotate_left(1));
    assert!(r.runner.layer_media(&r.slot(0)).is_none());
    assert_eq!(
        r.runner.layer_media(&r.slot(1)).unwrap().asset.as_str(),
        "v1.mp4"
    );
    // Commands addressed by layer id follow the layer.
    let (screen, layer) = (r.screen().id.as_str().to_owned(), r.layer_id(1));
    r.cmd(C::LayerPause { screen, layer }).unwrap();
    assert!(r.calls().contains(&Call::VideoPause(r.slot(1))));
    // Removing the layer drops its record.
    r.edit(|s| {
        s.layers.pop();
    });
    assert!(r.runner.layer_media(&r.slot(1)).is_none());
}

#[test]
fn vid_06_layer_telemetry_publishes_and_clears() {
    let mut r = Rig::new(|_| {});
    let hub = TelemetryHub::new();
    r.runner.set_telemetry(hub.clone());
    r.play(1, "v1.mp4");
    r.advance(TimeUs::from_millis(100));
    let key = format!("layer.{}", r.layer_id(1));
    let v = hub.slot(&key).get().unwrap();
    assert_eq!(v["asset"], "v1.mp4");
    assert_eq!(v["kind"], "video");
    assert_eq!(v["duration_us"], 30_000_000);
    let (screen, layer) = (r.screen().id.as_str().to_owned(), r.layer_id(1));
    r.cmd(C::LayerClear {
        screen,
        layer,
        fade_us: None,
    })
    .unwrap();
    r.advance(TimeUs::from_millis(100));
    assert_eq!(*hub.slot(&key).get().unwrap(), json!({}));
}

//! Deterministic layer tests with a fake source (virtual time).

use sd_core::engines::LoopMode;
use sd_model::entities::Curve;

use super::*;
use crate::source::SourceInfo;
use crate::source::timeline::Timeline;
use crate::texture::solid_image;

/// A "video" of known duration that becomes ready after `load_polls` status calls.
#[derive(Debug)]
struct Fake {
    tex: Texture,
    timeline: Timeline,
    load_polls: u32,
}

impl Fake {
    fn new(duration_ms: i64, looping: LoopMode, load_polls: u32) -> Box<Self> {
        let mut timeline = Timeline::new(TimeUs::ZERO, None, looping);
        timeline.set_duration(Some(TimeUs::from_millis(duration_ms)));
        Box::new(Self {
            tex: Texture::new(solid_image(4, 4, [255, 255, 255, 255])),
            timeline,
            load_polls,
        })
    }
}

impl VideoSource for Fake {
    fn status(&mut self) -> SourceStatus {
        if self.load_polls == 0 {
            SourceStatus::Ready
        } else {
            self.load_polls -= 1;
            SourceStatus::Loading
        }
    }
    fn info(&self) -> Option<SourceInfo> {
        None
    }
    fn play(&mut self, now: TimeUs) {
        self.timeline.play(now);
    }
    fn pause(&mut self, now: TimeUs) {
        self.timeline.pause(now);
    }
    fn seek(&mut self, p: TimeUs, now: TimeUs) {
        self.timeline.seek(p, now);
    }
    fn frame_at(&mut self, _now: TimeUs) -> Option<Texture> {
        (self.load_polls == 0).then(|| self.tex.clone())
    }
    fn position(&self, now: TimeUs) -> Option<TimeUs> {
        Some(self.timeline.locate(now).position)
    }
    fn remaining(&self, now: TimeUs) -> Option<TimeUs> {
        self.timeline.remaining(now)
    }
    fn is_finished(&self, now: TimeUs) -> bool {
        self.timeline.locate(now).finished
    }
}

fn video(on_end: OnEnd, looping: LoopMode) -> LayerContent {
    LayerContent::Video {
        path: "fake.mp4".into(),
        in_point: TimeUs::ZERO,
        out_point: None,
        looping,
        on_end,
        volume_db: 0.0,
        mute: false,
    }
}

fn ms(v: i64) -> TimeUs {
    TimeUs::from_millis(v)
}

fn step(l: &mut LayerState, t: i64) -> (LayerInput, Vec<LayerNote>) {
    let mut notes = Vec::new();
    let input = l.update(ms(t), (16, 16), &mut notes);
    (input, notes)
}

#[test]
fn vid_13_on_end_hold_keeps_last_frame_and_reports_once() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Once),
            Fake::new(500, LoopMode::Once, 0),
        ),
        Transition::Cut,
    );
    assert!(step(&mut l, 0).1.is_empty());
    let (input, notes) = step(&mut l, 600);
    assert_eq!(notes, vec![LayerNote::Finished]);
    assert_eq!(input.items.len(), 1, "held");
    assert!(step(&mut l, 700).1.is_empty(), "reported once");
}

const DEFAULT_FADE: TimeUs = TimeUs::from_millis(200);

#[test]
fn vid_13_on_end_clear_removes_content() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Clear, LoopMode::Once),
            Fake::new(500, LoopMode::Once, 0),
        ),
        Transition::Cut,
    );
    step(&mut l, 0);
    let (input, notes) = step(&mut l, 500);
    assert_eq!(notes, vec![LayerNote::Finished]);
    assert!(input.items.is_empty());
}

#[test]
fn vid_13_on_end_fade_out_ends_at_black() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::FadeOut, LoopMode::Once),
            Fake::new(1000, LoopMode::Once, 0),
        ),
        Transition::Cut,
    );
    step(&mut l, 0);
    assert_eq!(step(&mut l, 700).0.items[0].weight, 1.0);
    let (input, _) = step(&mut l, 800); // fade starts (200 ms before the end)
    assert_eq!(input.items[0].weight, 1.0);
    let w = step(&mut l, 900).0.items[0].weight;
    assert!((w - 0.5).abs() < 0.01, "{w}");
    let (input, notes) = step(&mut l, 1000);
    assert_eq!(notes, vec![LayerNote::Finished]);
    assert!(input.items.is_empty(), "faded out and removed");
}

#[test]
fn vid_12_loop_n_times_finishes_after_last_iteration() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    let c = video(OnEnd::Hold, LoopMode::Times(3));
    l.show(
        Item::new(&c, Fake::new(100, LoopMode::Times(3), 0)),
        Transition::Cut,
    );
    step(&mut l, 0);
    assert!(step(&mut l, 250).1.is_empty());
    assert_eq!(l.position(ms(250)), Some(ms(50)));
    assert_eq!(step(&mut l, 300).1, vec![LayerNote::Finished]);
}

#[test]
fn vid_31_dissolve_starts_when_incoming_is_ready_and_weights_sum_to_one() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Forever),
            Fake::new(100, LoopMode::Forever, 0),
        ),
        Transition::Cut,
    );
    step(&mut l, 0);
    let ramp = Ramp::new(ms(1000), Curve::SCurve);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Forever),
            Fake::new(100, LoopMode::Forever, 2),
        ),
        Transition::Dissolve(ramp),
    );
    // Two polls while loading: old content stays fully visible.
    assert_eq!(step(&mut l, 100).0.items.len(), 1);
    assert_eq!(step(&mut l, 200).0.items.len(), 1);
    // Ready at t=300 → dissolve runs 300..1300.
    for t in [300, 500, 800, 1100] {
        let input = step(&mut l, t).0;
        let sum: f32 = input.items.iter().map(|i| i.weight).sum();
        assert_eq!(input.items.len(), 2, "t={t}");
        assert!((sum - 1.0).abs() < 1e-4, "t={t} sum={sum}");
    }
    let mid = step(&mut l, 800).0;
    assert!((mid.items[1].weight - 0.5).abs() < 1e-3);
    let end = step(&mut l, 1300).0;
    assert_eq!(end.items.len(), 1, "outgoing released");
    assert_eq!(end.items[0].weight, 1.0);
}

#[test]
fn failed_pending_reports_and_keeps_old_content() {
    #[derive(Debug)]
    struct Broken;
    impl VideoSource for Broken {
        fn status(&mut self) -> SourceStatus {
            SourceStatus::Failed(VideoError::FfmpegMissing)
        }
        fn info(&self) -> Option<SourceInfo> {
            None
        }
        fn play(&mut self, _: TimeUs) {}
        fn pause(&mut self, _: TimeUs) {}
        fn seek(&mut self, _: TimeUs, _: TimeUs) {}
        fn frame_at(&mut self, _: TimeUs) -> Option<Texture> {
            None
        }
        fn position(&self, _: TimeUs) -> Option<TimeUs> {
            None
        }
        fn remaining(&self, _: TimeUs) -> Option<TimeUs> {
            None
        }
        fn is_finished(&self, _: TimeUs) -> bool {
            false
        }
    }
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Forever),
            Fake::new(100, LoopMode::Forever, 0),
        ),
        Transition::Cut,
    );
    step(&mut l, 0);
    l.show(
        Item::new(&video(OnEnd::Hold, LoopMode::Once), Box::new(Broken)),
        Transition::Cut,
    );
    let (input, notes) = step(&mut l, 10);
    assert_eq!(notes, vec![LayerNote::Failed(VideoError::FfmpegMissing)]);
    assert_eq!(input.items.len(), 1);
}

#[test]
fn pause_freezes_position_and_opacity_ramps() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Once),
            Fake::new(10_000, LoopMode::Once, 0),
        ),
        Transition::Cut,
    );
    step(&mut l, 0);
    l.pause(ms(100));
    step(&mut l, 500);
    assert_eq!(l.position(ms(500)), Some(ms(100)));
    l.resume(ms(500));
    assert_eq!(l.position(ms(600)), Some(ms(200)));
    l.set_opacity(0.0, Ramp::linear(ms(1000)), ms(600));
    let o = step(&mut l, 1100).0.opacity;
    assert!((o - 0.5).abs() < 1e-3, "{o}");
}

#[test]
fn vid_14_seek_moves_position_and_rearms_end() {
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Once),
            Fake::new(1000, LoopMode::Once, 0),
        ),
        Transition::Cut,
    );
    step(&mut l, 0);
    step(&mut l, 100);
    l.seek(ms(600), ms(100));
    let p = l.position(ms(200)).unwrap();
    assert_eq!(p, ms(700), "seeked + 100 ms of playback");
    assert_eq!(step(&mut l, 1100).1, vec![LayerNote::Finished]);
    l.seek(ms(0), ms(1100));
    assert!(
        step(&mut l, 1200).1.is_empty(),
        "plays again after a seek back"
    );
    assert_eq!(step(&mut l, 2200).1, vec![LayerNote::Finished]);
}

/// VID-40 / CLK-03: content shown with a planned start is anchored to it — ready early, it
/// waits on its first frame; ready late (slow decoder), it starts at the position it should
/// have reached, so it stays in sync with the sound scheduled for the same moment.
#[test]
fn vid_40_show_at_anchors_playback_to_the_planned_start() {
    // ready at once, planned 100 ms ahead
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Once),
            Fake::new(5000, LoopMode::Once, 0),
        )
        .starting_at(ms(1100)),
        Transition::Cut,
    );
    let (input, _) = step(&mut l, 1000);
    assert_eq!(input.items.len(), 1, "first frame on screen at once");
    assert_eq!(l.position(ms(1000)), Some(TimeUs::ZERO), "held until T");
    assert_eq!(l.position(ms(1350)), Some(ms(250)));

    // ready 3 polls late: starts at the planned position, not from 0
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Once),
            Fake::new(5000, LoopMode::Once, 3),
        )
        .starting_at(ms(1000)),
        Transition::Cut,
    );
    for t in [1000, 1040, 1080] {
        assert!(step(&mut l, t).0.items.is_empty(), "still loading at {t}");
    }
    step(&mut l, 1120);
    assert_eq!(l.position(ms(1120)), Some(ms(120)), "skipped the late part");

    // paused before it started: anchored at resume (the sound re-anchors the same way)
    let mut l = LayerState::new(None, DEFAULT_FADE);
    l.show(
        Item::new(
            &video(OnEnd::Hold, LoopMode::Once),
            Fake::new(5000, LoopMode::Once, 0),
        )
        .starting_at(ms(1000)),
        Transition::Cut,
    );
    l.pause(ms(900));
    step(&mut l, 1500);
    l.resume(ms(2000));
    step(&mut l, 2000);
    assert_eq!(l.position(ms(2200)), Some(ms(200)));
}

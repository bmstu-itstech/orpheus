//! The threaded engine end to end through the `VideoEngine` trait: render threads, output
//! routing (VID-04), presence events (VID-03), previews (VID-06), diagnostics (VID-32) and
//! non-blocking calls (ARC-12).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sd_core::clock::MonotonicClock;
use sd_core::engines::{
    EngineError, LayerContent, LayerSlot, LoopMode, OnEnd, Ramp, Transition, VideoEngine,
    VideoEvent,
};
use sd_model::TimeUs;
use sd_model::entities::{FitMode, Output, OutputKind, Outputs, Rect, Screen, ScreenMapping};
use sd_model::event::DeviceStatus;
use sd_model::ids::{OutputId, ScreenId};
use sd_video::engine::{SdVideoEngine, VideoEngineConfig};
use sd_video::output::{OutputFrame, OutputSink};
use sd_video::source::ffmpeg::FfmpegConfig;

#[derive(Default)]
struct Capture {
    frames: Mutex<HashMap<String, (u64, OutputFrame)>>,
}

impl OutputSink for Capture {
    fn present(&self, output: &OutputId, frame: OutputFrame) {
        let mut m = self.frames.lock().unwrap();
        let e = m.entry(output.to_string()).or_insert((0, frame.clone()));
        e.0 += 1;
        e.1 = frame;
    }
}

impl Capture {
    fn count(&self, id: &str) -> u64 {
        self.frames.lock().unwrap().get(id).map_or(0, |e| e.0)
    }
    fn last(&self, id: &str) -> Option<OutputFrame> {
        self.frames.lock().unwrap().get(id).map(|e| e.1.clone())
    }
}

fn display(id: &str) -> Output {
    Output {
        id: OutputId::from_raw(id),
        kind: OutputKind::Display,
        device_id: String::new(),
        name: id.into(),
        latency_ms: 0.0,
        enabled: true,
        fallback_to_default: false,
        extra: Default::default(),
    }
}

fn setup(ffmpeg: FfmpegConfig) -> (SdVideoEngine, Arc<Capture>, ScreenId) {
    let sink = Arc::new(Capture::default());
    let cfg = VideoEngineConfig {
        clock: Arc::new(MonotonicClock::new()),
        ffmpeg,
        ..VideoEngineConfig::default()
    };
    let mut engine = SdVideoEngine::new(cfg, sink.clone());
    let mut screen = Screen::new("Stage", 160, 90, 30);
    screen.mappings.push(ScreenMapping {
        output: OutputId::from_raw("A"),
        src: Rect::UNIT,
        dst: Rect::UNIT,
        fit: FitMode::Fit,
        warp: None,
    });
    screen.mappings.push(ScreenMapping {
        output: OutputId::from_raw("B"),
        src: Rect {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        },
        dst: Rect::UNIT,
        fit: FitMode::Stretch,
        warp: None,
    });
    let id = screen.id.clone();
    let outputs = Outputs {
        outputs: vec![display("A"), display("B")],
        extra: Default::default(),
    };
    engine.configure(&[Arc::new(screen)], &outputs).unwrap();
    engine.set_output_size(&OutputId::from_raw("B"), 80, 90);
    (engine, sink, id)
}

fn no_ffmpeg() -> FfmpegConfig {
    FfmpegConfig {
        paths: None,
        hw_decode: false,
        queue_frames: 4,
    }
}

fn wait_until(mut f: impl FnMut() -> bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn centre(img: &sd_core::engines::RgbaImage) -> [u8; 3] {
    let i = ((img.height / 2 * img.width + img.width / 2) * 4) as usize;
    [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2]]
}

#[test]
fn vid_04_frames_reach_all_mapped_outputs_and_previews() {
    let (mut engine, sink, screen) = setup(no_ffmpeg());
    let slot = LayerSlot {
        screen: screen.clone(),
        layer: 0,
    };
    engine
        .show(
            &slot,
            LayerContent::Color {
                rgba: "#ff0000".into(),
            },
            Transition::Cut,
        )
        .unwrap();
    assert!(wait_until(|| sink.last("A").is_some_and(|f| centre(
        &f.image
    ) == [
        255, 0, 0
    ])));
    let b = sink.last("B").unwrap();
    assert_eq!(
        (b.image.width, b.image.height),
        (80, 90),
        "output B uses its own size"
    );
    let p = engine.preview(&screen).unwrap();
    assert!(p.image.width <= 640 && p.image.height <= 360);
    assert!(wait_until(|| engine.diagnostics(&screen).is_some()));
    let d = engine.diagnostics(&screen).unwrap();
    assert!(d.fps > 20.0 && d.fps < 40.0, "fps={}", d.fps);
    assert_eq!(d.target_fps, 30);
    assert_eq!(d.compositor, "cpu");
}

#[test]
fn vid_03_missing_output_stops_receiving_frames_and_reports() {
    let (mut engine, sink, _screen) = setup(no_ffmpeg());
    assert!(wait_until(|| sink.count("B") > 2));
    let b = OutputId::from_raw("B");
    engine.set_output_present(&b, false, "monitor unplugged");
    let ev = engine.poll();
    assert!(ev.iter().any(|e| matches!(e, VideoEvent::Output { output, status: DeviceStatus::Missing, .. } if *output == b)));
    std::thread::sleep(Duration::from_millis(100));
    let frozen = sink.count("B");
    let a_before = sink.count("A");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        sink.count("B") <= frozen + 1,
        "missing output keeps getting frames"
    );
    assert!(sink.count("A") > a_before + 2, "other outputs continue");
    engine.set_output_present(&b, true, "back");
    assert!(engine.poll().iter().any(|e| matches!(
        e,
        VideoEvent::Output {
            status: DeviceStatus::Ok,
            ..
        }
    )));
    assert!(wait_until(|| sink.count("B") > frozen + 2));
}

#[test]
fn arc_12_engine_calls_are_non_blocking() {
    let (mut engine, _sink, screen) = setup(no_ffmpeg());
    let slot = LayerSlot { screen, layer: 1 };
    let t0 = Instant::now();
    for i in 0..1000 {
        let c = if i % 2 == 0 { "#00ff00" } else { "#0000ff" };
        engine
            .show(
                &slot,
                LayerContent::Color { rgba: c.into() },
                Transition::Cut,
            )
            .unwrap();
        engine.set_opacity(&slot, 0.5, Ramp::linear(TimeUs::from_millis(100)));
        let _ = engine.position(&slot);
    }
    let per_call = t0.elapsed() / 3000;
    println!("mean engine call: {per_call:?}");
    assert!(per_call < Duration::from_millis(1), "{per_call:?}");
}

#[test]
fn unknown_screen_and_bad_input_fail_fast() {
    let (mut engine, _sink, screen) = setup(no_ffmpeg());
    let bogus = LayerSlot {
        screen: ScreenId::from_raw("nope"),
        layer: 0,
    };
    let c = LayerContent::Color {
        rgba: "#ffffff".into(),
    };
    assert_eq!(
        engine.show(&bogus, c, Transition::Cut),
        Err(EngineError::UnknownHandle)
    );
    let slot = LayerSlot { screen, layer: 0 };
    let bad = LayerContent::Color {
        rgba: "white".into(),
    };
    assert!(matches!(
        engine.show(&slot, bad, Transition::Cut),
        Err(EngineError::Unsupported(_))
    ));
    let v = LayerContent::Video {
        path: "x.mp4".into(),
        in_point: TimeUs::ZERO,
        out_point: None,
        looping: LoopMode::Once,
        on_end: OnEnd::Hold,
        volume_db: 0.0,
        mute: false,
    };
    assert!(
        matches!(engine.show(&slot, v, Transition::Cut), Err(EngineError::Device(m)) if m.contains("FFmpeg"))
    );
    let mut huge = Screen::new("huge", 100_000, 10, 30);
    huge.fps = 30;
    assert!(
        engine
            .configure(&[Arc::new(huge)], &Outputs::default())
            .is_err()
    );
}

#[test]
fn video_plays_through_the_engine_and_reports_position_and_finish() {
    let Some(ff) = common::ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = common::testsrc(&ff, dir.path(), 1, "320x240", 30);
    let (mut engine, sink, screen) = setup(common::config(&ff));
    let slot = LayerSlot { screen, layer: 0 };
    let content = LayerContent::Video {
        path: clip,
        in_point: TimeUs::ZERO,
        out_point: None,
        looping: LoopMode::Once,
        on_end: OnEnd::Hold,
        volume_db: 0.0,
        mute: false,
    };
    engine.prepare(&slot, &content).unwrap();
    let mut events = Vec::new();
    assert!(wait_until(|| {
        events.extend(engine.poll());
        events
            .iter()
            .any(|e| matches!(e, VideoEvent::Prepared { ok: true, .. }))
    }));
    engine.show(&slot, content, Transition::Cut).unwrap();
    engine.set_volume(&slot, -6.0, Ramp::INSTANT); // documented no-op
    assert!(wait_until(|| engine
        .position(&slot)
        .is_some_and(|p| p > TimeUs::from_millis(300))));
    assert!(wait_until(|| {
        events.extend(engine.poll());
        events
            .iter()
            .any(|e| matches!(e, VideoEvent::ContentFinished { .. }))
    }));
    assert!(sink.count("A") > 20);
}

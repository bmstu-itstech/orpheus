//! ffmpeg pipe backend against real files generated with `ffmpeg -f lavfi` (skips when ffmpeg
//! is absent). VID-12/13/14/24/30/32, NFR-03/04.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use sd_core::engines::{LayerContent, LoopMode, OnEnd, Transition, VideoEvent};
use sd_model::TimeUs;
use sd_model::entities::Screen;
use sd_video::compositor::CpuCompositor;
use sd_video::error::VideoError;
use sd_video::screen::{ScreenCmd, ScreenRenderer};
use sd_video::source::ffmpeg::{FfmpegSource, VideoSpec, probe_with};
use sd_video::source::image::ImageCache;
use sd_video::source::{OpenParams, SourceFactory, SourceStatus, VideoSource};

const FRAME: i64 = 33_333;

fn params() -> OpenParams {
    OpenParams {
        canvas: (1920, 1080),
        display_fps: 30,
    }
}

fn spec(path: &std::path::Path, in_ms: i64, looping: LoopMode) -> VideoSpec {
    VideoSpec {
        path: path.to_path_buf(),
        in_point: TimeUs::from_millis(in_ms),
        out_point: None,
        looping,
    }
}

/// Calls `frame_at(t)` until the decoder has caught up (texture changes or 2 s pass).
fn frame_settled(
    src: &mut FfmpegSource,
    t: TimeUs,
    prev: Option<u64>,
) -> sd_video::texture::Texture {
    let t0 = Instant::now();
    loop {
        let f = src.frame_at(t);
        if let Some(f) = f {
            if prev != Some(f.id.0) || t0.elapsed() > Duration::from_secs(2) {
                return f;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn vid_24_probe_reports_stream_facts_and_friendly_errors() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = testsrc(&ff, dir.path(), 1, "320x240", 30);
    let p = probe_with(&ff.ffprobe, &clip).unwrap();
    assert_eq!((p.width, p.height), (Some(320), Some(240)));
    assert_eq!(p.frame_rate, Some((30, 1)));
    assert_eq!(p.video_codec.as_deref(), Some("h264"));
    assert!((p.duration.unwrap().as_secs_f64() - 1.0).abs() < 0.05);
    assert_eq!(p.to_model().width, Some(320));

    let broken = dir.path().join("broken.mp4");
    std::fs::write(&broken, b"definitely not a movie").unwrap();
    let e = probe_with(&ff.ffprobe, &broken).unwrap_err();
    assert!(
        matches!(&e, VideoError::Unsupported { message, .. } if !message.is_empty()),
        "{e:?}"
    );
    assert!(!e.hint().is_empty());
    let missing = probe_with(&ff.ffprobe, &dir.path().join("nope.mp4")).unwrap_err();
    assert!(matches!(missing, VideoError::NotFound(_)));
}

#[test]
fn nfr_04_decodes_every_frame_in_order_without_drops() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = testsrc(&ff, dir.path(), 1, "320x240", 30);
    let mut src =
        FfmpegSource::open(&config(&ff), spec(&clip, 0, LoopMode::Once), params()).unwrap();
    assert_eq!(wait_ready(&mut src), SourceStatus::Ready);
    let info = src.info().unwrap();
    assert_eq!(info.size, (320, 240));
    let first = src.frame_at(TimeUs::ZERO).unwrap();
    assert_eq!(first.size(), (320, 240));
    src.play(TimeUs::ZERO);
    let mut prev = Some(first.id.0);
    let mut distinct = 1;
    for i in 1..30 {
        let f = frame_settled(&mut src, TimeUs(i * FRAME + 1000), prev);
        if prev != Some(f.id.0) {
            distinct += 1;
        }
        prev = Some(f.id.0);
    }
    assert_eq!(distinct, 30, "one new frame per tick");
    assert_eq!(src.dropped_frames(), 0);
    assert!(src.is_finished(TimeUs::from_millis(1001)));
}

#[test]
fn vid_14_frame_timing_and_in_point() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = red_blue(&ff, dir.path());
    let mut src =
        FfmpegSource::open(&config(&ff), spec(&clip, 0, LoopMode::Once), params()).unwrap();
    assert_eq!(wait_ready(&mut src), SourceStatus::Ready);
    src.play(TimeUs::ZERO);
    let mut prev = None;
    let mut seen = Vec::new();
    for i in 0..30 {
        let f = frame_settled(&mut src, TimeUs(i * FRAME + 1000), prev);
        prev = Some(f.id.0);
        seen.push(centre_colour(&f.image.pixels, 64, 64));
    }
    let s: String = seen.iter().collect();
    assert_eq!(
        s,
        format!("{}{}", "r".repeat(15), "b".repeat(15)),
        "frame/time mapping"
    );

    let mut late =
        FfmpegSource::open(&config(&ff), spec(&clip, 500, LoopMode::Once), params()).unwrap();
    assert_eq!(wait_ready(&mut late), SourceStatus::Ready);
    let f = late.frame_at(TimeUs::ZERO).unwrap();
    assert_eq!(
        centre_colour(&f.image.pixels, 64, 64),
        'b',
        "in point 0.5 s starts on blue"
    );
    assert_eq!(late.position(TimeUs::ZERO), Some(TimeUs::from_millis(500)));
}

#[test]
fn vid_12_loops_restart_at_the_in_point() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = red_blue(&ff, dir.path());
    let mut src =
        FfmpegSource::open(&config(&ff), spec(&clip, 0, LoopMode::Times(2)), params()).unwrap();
    assert_eq!(wait_ready(&mut src), SourceStatus::Ready);
    src.play(TimeUs::ZERO);
    let mut prev = None;
    let mut seen = String::new();
    for i in 0..60 {
        let f = frame_settled(&mut src, TimeUs(i * FRAME + 1000), prev);
        prev = Some(f.id.0);
        seen.push(centre_colour(&f.image.pixels, 64, 64));
    }
    let one = format!("{}{}", "r".repeat(15), "b".repeat(15));
    assert_eq!(seen, format!("{one}{one}"));
    assert_eq!(
        src.position(TimeUs::from_millis(1250)),
        Some(TimeUs::from_millis(250))
    );
    assert!(!src.is_finished(TimeUs::from_millis(1990)));
    assert!(src.is_finished(TimeUs::from_millis(2000)));
    assert_eq!(src.dropped_frames(), 0);
}

#[test]
fn vid_32_skipped_frames_are_counted_as_dropped() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = testsrc(&ff, dir.path(), 1, "320x240", 30);
    let mut src =
        FfmpegSource::open(&config(&ff), spec(&clip, 0, LoopMode::Once), params()).unwrap();
    assert_eq!(wait_ready(&mut src), SourceStatus::Ready);
    src.play(TimeUs::ZERO);
    src.frame_at(TimeUs::ZERO);
    std::thread::sleep(Duration::from_millis(300)); // let the queue fill
    // The render thread stalls for 10 frames.
    src.frame_at(TimeUs(10 * FRAME + 1000));
    let dropped = src.dropped_frames();
    assert!(dropped >= 5, "dropped={dropped}");
}

#[test]
fn seek_restarts_decoding_at_the_new_position() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = red_blue(&ff, dir.path());
    let mut src =
        FfmpegSource::open(&config(&ff), spec(&clip, 0, LoopMode::Once), params()).unwrap();
    assert_eq!(wait_ready(&mut src), SourceStatus::Ready);
    let first = src.frame_at(TimeUs::ZERO).unwrap();
    src.seek(TimeUs::from_millis(700), TimeUs::ZERO);
    let f = frame_settled(&mut src, TimeUs::ZERO, Some(first.id.0));
    assert_eq!(centre_colour(&f.image.pixels, 64, 64), 'b');
    assert_eq!(src.position(TimeUs::ZERO), Some(TimeUs::from_millis(700)));
}

fn renderer(ff: &sd_video::source::ffmpeg::FfmpegPaths) -> ScreenRenderer {
    let factory = SourceFactory::new(ImageCache::new(64 << 20), config(ff));
    let screen = Arc::new(Screen::new("Main", 64, 64, 30));
    ScreenRenderer::new(screen, 1, factory, Box::new(CpuCompositor::new()))
}

fn video(path: &std::path::Path, on_end: OnEnd) -> LayerContent {
    LayerContent::Video {
        path: path.to_path_buf(),
        in_point: TimeUs::ZERO,
        out_point: None,
        looping: LoopMode::Once,
        on_end,
        volume_db: 0.0,
        mute: false,
    }
}

#[test]
fn vid_30_nfr_03_prepared_video_is_on_screen_in_the_first_frame_after_show() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = red_blue(&ff, dir.path());
    let mut r = renderer(&ff);
    let content = video(&clip, OnEnd::Hold);
    r.handle(ScreenCmd::Prepare(0, content.clone()), TimeUs::ZERO);
    let t0 = Instant::now();
    let mut ok = None;
    while ok.is_none() && t0.elapsed() < Duration::from_secs(20) {
        r.render(TimeUs::ZERO);
        ok = r.drain_events().into_iter().find_map(|e| match e {
            VideoEvent::Prepared { ok, .. } => Some(ok),
            _ => None,
        });
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(ok, Some(true));
    r.handle(
        ScreenCmd::Show(0, content, Transition::Cut),
        TimeUs(1_000_000),
    );
    let f = r.render(TimeUs(1_000_000 + FRAME));
    assert_eq!(
        centre_colour(&f.image.pixels, 64, 64),
        'r',
        "≤ 1 frame after GO"
    );
}

#[test]
fn vid_13_content_finished_and_clear_on_end() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = red_blue(&ff, dir.path());
    let mut r = renderer(&ff);
    r.handle(
        ScreenCmd::Show(0, video(&clip, OnEnd::Clear), Transition::Cut),
        TimeUs::ZERO,
    );
    let start = Instant::now();
    let mut finished_at = None;
    let mut last = 'x';
    while start.elapsed() < Duration::from_secs(20) {
        let now = TimeUs(i64::try_from(start.elapsed().as_micros()).unwrap());
        let f = r.render(now);
        last = centre_colour(&f.image.pixels, 64, 64);
        if r.drain_events()
            .iter()
            .any(|e| matches!(e, VideoEvent::ContentFinished { .. }))
        {
            finished_at = Some(start.elapsed());
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let at = finished_at.expect("ContentFinished");
    assert!(
        at >= Duration::from_millis(1000),
        "finished too early: {at:?}"
    );
    assert_eq!(last, '?', "cleared to the black background, got {last}");
}

/// VID-40 / CLK-03 with the real ffmpeg decoder: an unprepared clip shown with a planned start
/// is on the clip timeline of that start once the decoder is up (the slow process start is
/// skipped, not added), so the picture stays where its sound — scheduled for the same moment —
/// is. Prints the measured decoder start-up time.
#[test]
fn vid_40_show_at_real_decoder_keeps_the_planned_timeline() {
    let Some(ff) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let clip = red_blue(&ff, dir.path());
    let mut r = renderer(&ff);
    let start = Instant::now();
    let now = || TimeUs(i64::try_from(start.elapsed().as_micros()).unwrap());
    r.handle(
        ScreenCmd::ShowAt(0, video(&clip, OnEnd::Hold), Transition::Cut, TimeUs::ZERO),
        TimeUs::ZERO,
    );
    let mut ready = None;
    while start.elapsed() < Duration::from_secs(20) {
        let t = now();
        let f = r.render(t);
        if centre_colour(&f.image.pixels, 64, 64) != '?' {
            ready = Some(t);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let ready = ready.expect("first frame");
    eprintln!(
        "VID-40: ffmpeg first frame after {} ms",
        ready.as_micros() / 1000
    );
    let t = now();
    r.render(t);
    let pos = r.position(0, t).unwrap();
    assert!(
        (pos - t).0.abs() <= FRAME,
        "position {pos:?} must follow the planned start (now {t:?})"
    );
    // At 0.7 s of the planned timeline the clip shows its blue half, whenever it got ready.
    let at = TimeUs::from_millis(700).max(t + TimeUs::from_millis(50));
    if at < TimeUs::from_millis(950) {
        let f = frame_settled_at(&mut r, at);
        assert_eq!(f, 'b', "picture on the planned timeline");
    }
}

/// Renders `at` until the decoder has delivered that frame (≤ 2 s).
fn frame_settled_at(r: &mut ScreenRenderer, at: TimeUs) -> char {
    let t0 = Instant::now();
    loop {
        let c = centre_colour(&r.render(at).image.pixels, 64, 64);
        if c == 'b' || t0.elapsed() > Duration::from_secs(2) {
            return c;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

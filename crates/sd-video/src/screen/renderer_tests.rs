//! Screen-level tests driven with explicit (virtual) clock times.

use std::path::Path;

use sd_model::entities::{Curve, Layer};

use super::*;
use crate::compositor::CpuCompositor;
use crate::source::ffmpeg::{DEFAULT_QUEUE_FRAMES, FfmpegConfig};
use crate::source::image::ImageCache;

fn ms(v: i64) -> TimeUs {
    TimeUs::from_millis(v)
}

fn renderer(w: u32, h: u32) -> ScreenRenderer {
    let factory = SourceFactory::new(
        ImageCache::new(64 << 20),
        FfmpegConfig {
            paths: None,
            hw_decode: false,
            queue_frames: DEFAULT_QUEUE_FRAMES,
        },
    );
    let screen = Arc::new(Screen::new("Main", w, h, 30));
    ScreenRenderer::new(screen, 1, factory, Box::new(CpuCompositor::new()))
}

fn color(c: &str) -> LayerContent {
    LayerContent::Color { rgba: c.into() }
}

fn centre(f: &RenderedFrame) -> [u8; 3] {
    let i = ((f.image.height / 2 * f.image.width + f.image.width / 2) * 4) as usize;
    [
        f.image.pixels[i],
        f.image.pixels[i + 1],
        f.image.pixels[i + 2],
    ]
}

#[test]
fn background_and_layer_z_order() {
    let mut r = renderer(32, 18);
    r.screen = Arc::new(Screen {
        background: "#102030".into(),
        ..(*r.screen).clone()
    });
    r.configure(Arc::clone(&r.screen), 1, ms(0));
    assert_eq!(centre(&r.render(ms(0))), [0x10, 0x20, 0x30]);
    r.handle(ScreenCmd::Show(0, color("#ff0000"), Transition::Cut), ms(0));
    r.handle(ScreenCmd::Show(1, color("#00ff00"), Transition::Cut), ms(0));
    assert_eq!(
        centre(&r.render(ms(33))),
        [0, 255, 0],
        "layer 1 above layer 0"
    );
    r.handle(ScreenCmd::SetOpacity(1, 0.0, Ramp::INSTANT), ms(40));
    assert_eq!(centre(&r.render(ms(66))), [255, 0, 0]);
}

#[test]
fn vid_31_dissolve_progression_on_screen() {
    let mut r = renderer(32, 18);
    r.handle(ScreenCmd::Show(0, color("#ff0000"), Transition::Cut), ms(0));
    r.render(ms(0));
    let ramp = Ramp::new(ms(1000), Curve::Linear);
    r.handle(
        ScreenCmd::Show(0, color("#0000ff"), Transition::Dissolve(ramp)),
        ms(10),
    );
    assert_eq!(
        centre(&r.render(ms(100))),
        [255, 0, 0],
        "starts at first frame after ready"
    );
    let mid = centre(&r.render(ms(600)));
    assert!(
        (126..=130).contains(&mid[0]) && (126..=130).contains(&mid[2]) && mid[1] == 0,
        "{mid:?}"
    );
    assert_eq!(centre(&r.render(ms(1100))), [0, 0, 255]);
    r.handle(ScreenCmd::Clear(0, Transition::Dissolve(ramp)), ms(1200));
    let half = centre(&r.render(ms(1700)));
    assert!((126..=129).contains(&half[2]), "{half:?}");
    assert_eq!(centre(&r.render(ms(2200))), [0, 0, 0]);
}

#[test]
fn vid_05_blackout_fades_and_recovers() {
    let mut r = renderer(32, 18);
    r.handle(ScreenCmd::Show(0, color("#c86432"), Transition::Cut), ms(0));
    r.render(ms(0));
    r.handle(ScreenCmd::Blackout(true, Ramp::linear(ms(1000))), ms(0));
    let half = centre(&r.render(ms(500)));
    assert!(
        (half[0] as i32 - 100).abs() <= 1 && (half[1] as i32 - 50).abs() <= 1,
        "{half:?}"
    );
    let black = r.render(ms(1000));
    assert!(black.image.pixels.chunks(4).all(|p| p == [0, 0, 0, 255]));
    assert_eq!(r.state_flags(ms(1000)).0, 1.0);
    r.handle(ScreenCmd::Blackout(false, Ramp::INSTANT), ms(1100));
    assert_eq!(centre(&r.render(ms(1100))), [0xc8, 0x64, 0x32]);
}

#[test]
fn vid_05_freeze_holds_the_last_frame() {
    let mut r = renderer(32, 18);
    r.handle(ScreenCmd::Show(0, color("#ff0000"), Transition::Cut), ms(0));
    let before = r.render(ms(0));
    r.handle(ScreenCmd::Freeze(true), ms(10));
    r.handle(
        ScreenCmd::Show(0, color("#00ff00"), Transition::Cut),
        ms(10),
    );
    let frozen = r.render(ms(33));
    assert_eq!(frozen.image.pixels, before.image.pixels);
    // Blackout still applies on top of a frozen frame.
    r.handle(ScreenCmd::Blackout(true, Ramp::INSTANT), ms(40));
    assert_eq!(centre(&r.render(ms(66))), [0, 0, 0]);
    r.handle(ScreenCmd::Blackout(false, Ramp::INSTANT), ms(70));
    assert_eq!(centre(&r.render(ms(100))), [255, 0, 0]);
    r.handle(ScreenCmd::Freeze(false), ms(110));
    assert_eq!(centre(&r.render(ms(133))), [0, 255, 0], "live again");
}

#[test]
fn vid_05_test_pattern_overrides_content() {
    let mut r = renderer(320, 180);
    r.handle(ScreenCmd::Show(0, color("#ff0000"), Transition::Cut), ms(0));
    r.handle(ScreenCmd::TestPattern(true), ms(0));
    let f = r.render(ms(0));
    let expected = render_test_pattern(&PatternInfo {
        number: 1,
        name: "Main".into(),
        width: 320,
        height: 180,
        fps: 30,
    });
    assert_eq!(f.image.pixels, expected.pixels);
    r.handle(ScreenCmd::TestPattern(false), ms(10));
    assert_eq!(centre(&r.render(ms(33))), [255, 0, 0]);
}

#[test]
fn bad_colour_reports_content_failed() {
    let mut r = renderer(8, 8);
    r.handle(ScreenCmd::Show(2, color("nope"), Transition::Cut), ms(0));
    let ev = r.drain_events();
    assert!(matches!(&ev[..], [VideoEvent::ContentFailed { slot, .. }] if slot.layer == 2));
}

fn wait_prepared(r: &mut ScreenRenderer) -> bool {
    for i in 0..2000 {
        r.render(ms(i));
        for ev in r.drain_events() {
            if let VideoEvent::Prepared { ok, .. } = ev {
                return ok;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

#[test]
fn vid_30_nfr_03_show_after_prepare_is_visible_on_the_next_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arm.png");
    image::RgbaImage::from_pixel(64, 36, image::Rgba([0, 200, 0, 255]))
        .save(&path)
        .unwrap();
    let mut r = renderer(64, 36);
    let content = LayerContent::Image { path: path.clone() };
    r.handle(ScreenCmd::Prepare(0, content.clone()), ms(0));
    assert!(wait_prepared(&mut r), "prepared ok");
    r.handle(ScreenCmd::Show(0, content, Transition::Cut), ms(5000));
    assert_eq!(
        centre(&r.render(ms(5033))),
        [0, 200, 0],
        "first frame after show"
    );
    assert!(r.prepared.is_empty(), "prepared source consumed");
    let _ = Path::new(&path);
}

#[test]
fn prepare_failure_is_reported() {
    let mut r = renderer(8, 8);
    let content = LayerContent::Image {
        path: "/no/such/image.png".into(),
    };
    r.handle(ScreenCmd::Prepare(0, content), ms(0));
    assert!(!wait_prepared(&mut r));
}

#[test]
fn layers_grow_on_demand_and_configure_syncs_doc_props() {
    let mut r = renderer(8, 8);
    r.handle(ScreenCmd::Show(5, color("#ffffff"), Transition::Cut), ms(0));
    assert_eq!(r.layers.len(), 6);
    let mut s = (*r.screen).clone();
    s.layers = vec![sd_model::entities::Layer::new("bg")];
    s.layers[0].opacity = 0.25;
    r.handle(ScreenCmd::Configure(Arc::new(s), 1), ms(0));
    assert_eq!(r.layers[0].props.opacity, 0.25);
    assert_eq!(r.layers.len(), 6);
}

#[test]
fn vid_10_reordering_layers_moves_their_content() {
    let mut r = renderer(32, 18);
    let mut s = (*r.screen).clone();
    s.layers = vec![Layer::new("A"), Layer::new("B"), Layer::new("C")];
    r.configure(Arc::new(s.clone()), 1, ms(0));
    r.handle(ScreenCmd::Show(0, color("#ff0000"), Transition::Cut), ms(0));
    r.handle(ScreenCmd::Show(1, color("#00ff00"), Transition::Cut), ms(0));
    assert_eq!(centre(&r.render(ms(33))), [0, 255, 0]);
    // A (red) moves to the top: red is now visible, green below it.
    s.layers = vec![
        s.layers[1].clone(),
        s.layers[2].clone(),
        s.layers[0].clone(),
    ];
    r.configure(Arc::new(s.clone()), 1, ms(40));
    assert_eq!(centre(&r.render(ms(66))), [255, 0, 0], "red layer on top");
    // Remove the red layer: its content goes with it.
    s.layers.pop();
    r.configure(Arc::new(s.clone()), 1, ms(70));
    assert_eq!(centre(&r.render(ms(100))), [0, 255, 0]);
    r.handle(ScreenCmd::Clear(0, Transition::Cut), ms(110));
    assert_eq!(centre(&r.render(ms(133))), [0, 0, 0], "nothing left");
}

#[test]
fn vid_10_content_sizes_follow_layer_content() {
    let mut r = renderer(32, 18);
    r.configure(Arc::clone(&r.screen), 1, ms(0));
    assert!(
        r.content_sizes().iter().all(Option::is_none),
        "empty layers"
    );
    r.handle(ScreenCmd::Show(1, color("#ff0000"), Transition::Cut), ms(0));
    r.render(ms(0));
    let sizes = r.content_sizes();
    assert_eq!(
        sizes.get(1),
        Some(&Some((32.0, 18.0))),
        "a solid colour fills the canvas: {sizes:?}"
    );
    assert_eq!(sizes.first(), Some(&None));
}

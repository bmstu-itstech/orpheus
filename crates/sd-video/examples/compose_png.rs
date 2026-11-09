//! Composes one frame with the CPU reference compositor and writes it to a PNG:
//! gradient background, the VID-05 test pattern scaled and rotated on top, and a translucent
//! colour layer with Multiply blend.
//!
//! `cargo run -p sd-video --example compose_png -- [out.png]`

use std::sync::Arc;

use sd_core::engines::{LayerContent, LayerProps, Ramp, Transition};
use sd_model::TimeUs;
use sd_model::entities::{BlendMode, FitMode, Screen, Transform};
use sd_video::compositor::CpuCompositor;
use sd_video::compositor::pattern::{PatternInfo, render_test_pattern};
use sd_video::screen::{ScreenCmd, ScreenRenderer};
use sd_video::source::SourceFactory;
use sd_video::source::ffmpeg::FfmpegConfig;
use sd_video::source::image::ImageCache;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "compose.png".into());
    let screen = Arc::new(Screen::new("Main stage", 1280, 720, 30));
    let factory = SourceFactory::new(ImageCache::new(64 << 20), FfmpegConfig::detect());
    let mut r = ScreenRenderer::new(
        Arc::clone(&screen),
        1,
        factory,
        Box::new(CpuCompositor::new()),
    );

    // Layer 0: horizontal gradient raster.
    let (w, h) = (256u32, 16u32);
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let x = (i % w) as u8;
            [x, 40, 255 - x, 255]
        })
        .collect();
    let grad = sd_video::texture::rgba_image(w, h, px).ok_or("gradient")?;
    r.handle(
        ScreenCmd::Show(
            0,
            LayerContent::Raster {
                image: grad,
                key: "grad".into(),
            },
            Transition::Cut,
        ),
        TimeUs::ZERO,
    );
    r.handle(
        ScreenCmd::SetProps(
            0,
            LayerProps {
                fit: FitMode::Stretch,
                ..LayerProps::default()
            },
            Ramp::INSTANT,
        ),
        TimeUs::ZERO,
    );

    // Layer 1: test pattern of a 1920×1080 screen, half size, rotated 8°.
    let pattern = render_test_pattern(&PatternInfo {
        number: 2,
        name: "Projector left".into(),
        width: 1920,
        height: 1080,
        fps: 50,
    });
    r.handle(
        ScreenCmd::Show(
            1,
            LayerContent::Raster {
                image: pattern,
                key: "tp".into(),
            },
            Transition::Cut,
        ),
        TimeUs::ZERO,
    );
    let props = LayerProps {
        opacity: 0.9,
        blend: BlendMode::Normal,
        transform: Transform {
            scale_x: 0.6,
            scale_y: 0.6,
            rotation_deg: 8.0,
            x: -120.0,
            ..Transform::default()
        },
        fit: FitMode::Fit,
    };
    r.handle(ScreenCmd::SetProps(1, props, Ramp::INSTANT), TimeUs::ZERO);

    // Layer 2: translucent orange, Multiply.
    r.handle(
        ScreenCmd::Show(
            2,
            LayerContent::Color {
                rgba: "#ffa040c0".into(),
            },
            Transition::Cut,
        ),
        TimeUs::ZERO,
    );
    let mult = LayerProps {
        blend: BlendMode::Multiply,
        opacity: 0.5,
        ..LayerProps::default()
    };
    r.handle(ScreenCmd::SetProps(2, mult, Ramp::INSTANT), TimeUs::ZERO);

    let t0 = std::time::Instant::now();
    let frame = r.render(TimeUs::ZERO);
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    let img = image::RgbaImage::from_raw(
        frame.image.width,
        frame.image.height,
        frame.image.pixels.to_vec(),
    )
    .ok_or("buffer size")?;
    img.save(&out)?;
    println!(
        "wrote {out} ({}x{}, composed in {ms:.1} ms)",
        frame.image.width, frame.image.height
    );
    Ok(())
}

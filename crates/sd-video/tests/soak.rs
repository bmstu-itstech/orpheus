//! Soak-ish compositor benchmark: 300 frames of 1920×1080 with three layers (full-screen
//! background, a rotated semi-transparent 720p layer, a 50 % dissolve group). Prints ms/frame;
//! asserts a generous bound that also holds for debug builds.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Instant;

use sd_model::entities::{BlendMode, FitMode, Transform};
use sd_video::compositor::{Compositor, CpuCompositor};
use sd_video::plan::{ItemInput, LayerInput, screen_plan};
use sd_video::texture::{Texture, TextureSet, rgba_image};

fn gradient(w: u32, h: u32, alpha: u8) -> Texture {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 128, alpha]);
        }
    }
    Texture::new(rgba_image(w, h, px).unwrap())
}

fn item(t: &Texture, weight: f32) -> ItemInput {
    ItemInput {
        texture: t.id,
        tex_size: t.size(),
        content_size: (t.size().0 as f32, t.size().1 as f32),
        weight,
    }
}

fn layers(bg: &Texture, mid: &Texture, a: &Texture, b: &Texture, frame: u32) -> Vec<LayerInput> {
    let base = |fit, items| LayerInput {
        opacity: 1.0,
        blend: BlendMode::Normal,
        fit,
        transform: Transform::default(),
        items,
    };
    let mut l1 = base(FitMode::Fit, vec![item(mid, 1.0)]);
    l1.opacity = 0.8;
    l1.transform.scale_x = 0.6;
    l1.transform.scale_y = 0.6;
    l1.transform.rotation_deg = 5.0 + frame as f32 * 0.1;
    let mut l2 = base(FitMode::Original, vec![item(a, 0.5), item(b, 0.5)]);
    l2.transform.x = 500.0;
    l2.blend = BlendMode::Screen;
    vec![base(FitMode::Fill, vec![item(bg, 1.0)]), l1, l2]
}

fn bench(c: &mut dyn Compositor, frames: u32) -> f64 {
    let bg = gradient(1920, 1080, 255);
    let mid = gradient(1280, 720, 220);
    let a = gradient(640, 360, 255);
    let b = gradient(640, 360, 200);
    let mut set = TextureSet::new();
    for t in [&bg, &mid, &a, &b] {
        set.insert(t);
    }
    let t0 = Instant::now();
    let mut checksum = 0u64;
    for f in 0..frames {
        let plan = screen_plan(1920, 1080, [0, 0, 0, 255], &layers(&bg, &mid, &a, &b, f));
        let img = c.compose(&plan, &set);
        checksum += u64::from(img.pixels[(f as usize * 4097) % img.pixels.len()]);
    }
    assert!(checksum > 0);
    t0.elapsed().as_secs_f64() * 1000.0 / f64::from(frames)
}

#[test]
fn soak_1080p_three_layers_300_frames() {
    let par = bench(&mut CpuCompositor::new(), 300);
    let ser = bench(&mut CpuCompositor::serial(), 10);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!(
        "CPU compositor 1920x1080, 3 layers: parallel {par:.2} ms/frame ({threads} threads), serial {ser:.2} ms/frame (debug={})",
        cfg!(debug_assertions)
    );
    assert!(par < 200.0, "{par:.1} ms/frame");
}

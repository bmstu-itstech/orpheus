use sd_model::entities::{BlendMode, FitMode, Transform};

use super::*;
use crate::plan::{ItemInput, LayerInput, TextureId, blackout_op, screen_plan};
use crate::texture::{Texture, solid_image};

fn px(img: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    [
        img.pixels[i],
        img.pixels[i + 1],
        img.pixels[i + 2],
        img.pixels[i + 3],
    ]
}

fn layer_of(t: &Texture, fit: FitMode, weight: f32) -> LayerInput {
    LayerInput {
        opacity: 1.0,
        blend: BlendMode::Normal,
        fit,
        transform: Transform::default(),
        items: vec![ItemInput {
            texture: t.id,
            tex_size: t.size(),
            content_size: (t.size().0 as f32, t.size().1 as f32),
            weight,
        }],
    }
}

#[test]
fn clears_to_opaque_background() {
    let plan = screen_plan(8, 4, [10, 20, 30, 0], &[]);
    let img = CpuCompositor::new().compose(&plan, &TextureSet::new());
    assert!(img.pixels.chunks(4).all(|p| p == [10, 20, 30, 255]));
}

#[test]
fn vid_10_fit_letterbox_pixels() {
    let red = Texture::new(solid_image(40, 30, [255, 0, 0, 255]));
    let mut set = TextureSet::new();
    set.insert(&red);
    let plan = screen_plan(
        160,
        90,
        [0, 0, 0, 255],
        &[layer_of(&red, FitMode::Fit, 1.0)],
    );
    let img = CpuCompositor::serial().compose(&plan, &set);
    // Fitted 120×90 centred: x 20..140.
    assert_eq!(px(&img, 10, 45), [0, 0, 0, 255]);
    assert_eq!(px(&img, 20, 0), [255, 0, 0, 255]);
    assert_eq!(px(&img, 139, 89), [255, 0, 0, 255]);
    assert_eq!(px(&img, 140, 45), [0, 0, 0, 255]);
}

#[test]
fn vid_31_group_crossfade_has_no_background_dip() {
    let red = Texture::new(solid_image(10, 10, [255, 0, 0, 255]));
    let blue = Texture::new(solid_image(10, 10, [0, 0, 255, 255]));
    let mut set = TextureSet::new();
    set.insert(&red);
    set.insert(&blue);
    let mut l = layer_of(&red, FitMode::Stretch, 0.5);
    l.items.push(ItemInput {
        texture: blue.id,
        tex_size: (10, 10),
        content_size: (10.0, 10.0),
        weight: 0.5,
    });
    let plan = screen_plan(10, 10, [255, 255, 255, 255], &[l]);
    let img = CpuCompositor::new().compose(&plan, &set);
    let p = px(&img, 5, 5);
    assert!(
        (127..=129).contains(&p[0]) && p[1] <= 1 && (127..=129).contains(&p[2]),
        "{p:?}"
    );
}

#[test]
fn vid_05_blackout_fill() {
    let plan = RenderPlan {
        width: 4,
        height: 4,
        background: [200, 100, 50, 255],
        ops: blackout_op(0.5).into_iter().collect(),
    };
    let img = CpuCompositor::new().compose(&plan, &TextureSet::new());
    assert_eq!(px(&img, 1, 1), [100, 50, 25, 255]);
}

#[test]
fn rotation_90_degrees() {
    // 2×1 texture: left red, right green; rotated 90° cw around centre on a 3×3 canvas with
    // Original fit → red on top, green below.
    let tex = crate::texture::rgba_image(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
    let tex = Texture::new(tex.unwrap_or_else(|| solid_image(1, 1, [0; 4])));
    let mut set = TextureSet::new();
    set.insert(&tex);
    let mut l = layer_of(&tex, FitMode::Original, 1.0);
    l.transform.rotation_deg = 90.0;
    l.transform.scale_x = 2.0;
    l.transform.scale_y = 2.0;
    let plan = screen_plan(8, 8, [0, 0, 0, 255], &[l]);
    let img = CpuCompositor::serial().compose(&plan, &set);
    assert_eq!(px(&img, 4, 2)[..3], [255, 0, 0]);
    assert_eq!(px(&img, 4, 5)[..3], [0, 255, 0]);
    assert_eq!(px(&img, 1, 4)[..3], [0, 0, 0]);
}

#[test]
fn missing_texture_is_skipped_and_buffers_are_recycled() {
    let ghost = TextureId(u64::MAX);
    let plan = screen_plan(
        4,
        4,
        [1, 2, 3, 255],
        &[LayerInput {
            opacity: 1.0,
            blend: BlendMode::Normal,
            fit: FitMode::Fit,
            transform: Transform::default(),
            items: vec![ItemInput {
                texture: ghost,
                tex_size: (4, 4),
                content_size: (4.0, 4.0),
                weight: 1.0,
            }],
        }],
    );
    let mut c = CpuCompositor::new();
    let a = c.compose(&plan, &TextureSet::new());
    let ptr = a.pixels.as_ptr();
    drop(a);
    let b = c.compose(&plan, &TextureSet::new());
    assert_eq!(b.pixels.as_ptr(), ptr, "buffer reused once released");
    assert!(b.pixels.chunks(4).all(|p| p == [1, 2, 3, 255]));
    let c2 = c.compose(&plan, &TextureSet::new());
    assert_ne!(
        c2.pixels.as_ptr(),
        b.pixels.as_ptr(),
        "held buffer not reused"
    );
}

#[test]
fn parallel_and_serial_agree() {
    let mut pxs = Vec::new();
    for i in 0..(64 * 48) {
        let v = (i * 7 % 256) as u8;
        pxs.extend_from_slice(&[v, 255 - v, v / 2, if i % 5 == 0 { 128 } else { 255 }]);
    }
    let tex = Texture::new(
        crate::texture::rgba_image(64, 48, pxs).unwrap_or_else(|| solid_image(1, 1, [0; 4])),
    );
    let mut set = TextureSet::new();
    set.insert(&tex);
    let mut l = layer_of(&tex, FitMode::Fit, 1.0);
    l.transform.rotation_deg = 17.0;
    l.opacity = 0.7;
    let plan = screen_plan(640, 480, [9, 9, 9, 255], &[l]);
    let a = CpuCompositor::new().compose(&plan, &set);
    let b = CpuCompositor::serial().compose(&plan, &set);
    assert_eq!(a.pixels, b.pixels);
}

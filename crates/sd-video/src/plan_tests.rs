use sd_model::entities::Rect;
use sd_model::ids::OutputId;

use super::*;

fn item(tex: u64, w: u32, h: u32, weight: f32) -> ItemInput {
    ItemInput {
        texture: TextureId(tex),
        tex_size: (w, h),
        content_size: (w as f32, h as f32),
        weight,
    }
}

fn layer(fit: FitMode, items: Vec<ItemInput>) -> LayerInput {
    LayerInput {
        opacity: 1.0,
        blend: BlendMode::Normal,
        fit,
        transform: Transform::default(),
        items,
    }
}

fn corners(q: &Quad) -> ((f32, f32), (f32, f32)) {
    let b = q.transform.bounds(&q.src);
    ((b.x, b.y), (b.x + b.w, b.y + b.h))
}

#[test]
fn vid_10_plan_fit_modes_place_content() {
    let cases = [
        (FitMode::Fit, ((240.0, 0.0), (1680.0, 1080.0))),
        (FitMode::Fill, ((0.0, -180.0), (1920.0, 1260.0))),
        (FitMode::Stretch, ((0.0, 0.0), (1920.0, 1080.0))),
        (FitMode::Original, ((640.0, 300.0), (1280.0, 780.0))),
    ];
    for (fit, want) in cases {
        let plan = screen_plan(
            1920,
            1080,
            [0, 0, 0, 255],
            &[layer(fit, vec![item(1, 640, 480, 1.0)])],
        );
        let q = plan.quads().next().cloned();
        let q = q.unwrap_or_else(|| panic!("{fit:?}: no quad"));
        let got = corners(&q);
        assert!(
            (got.0.0 - want.0.0).abs() < 0.01
                && (got.0.1 - want.0.1).abs() < 0.01
                && (got.1.0 - want.1.0).abs() < 0.01
                && (got.1.1 - want.1.1).abs() < 0.01,
            "{fit:?}: {got:?} != {want:?}"
        );
    }
}

#[test]
fn vid_10_z_order_is_layer_index_and_opacity_multiplies() {
    let mut top = layer(FitMode::Fit, vec![item(2, 10, 10, 1.0)]);
    top.opacity = 0.5;
    top.blend = BlendMode::Add;
    let plan = screen_plan(
        100,
        100,
        [0, 0, 0, 255],
        &[layer(FitMode::Fit, vec![item(1, 10, 10, 1.0)]), top],
    );
    let qs: Vec<&Quad> = plan.quads().collect();
    assert_eq!(qs.len(), 2);
    assert_eq!(qs[0].texture, TextureId(1));
    assert_eq!(qs[1].texture, TextureId(2));
    assert_eq!(qs[1].opacity, 0.5);
    assert_eq!(qs[1].blend, BlendMode::Add);
}

#[test]
fn invisible_items_are_culled() {
    let mut l = layer(
        FitMode::Fit,
        vec![item(1, 10, 10, 1.0), item(2, 10, 10, 0.0)],
    );
    let plan = screen_plan(100, 100, [0, 0, 0, 255], std::slice::from_ref(&l));
    assert!(matches!(plan.ops.as_slice(), [DrawOp::Quad(_)]));
    l.opacity = 0.0;
    assert!(screen_plan(100, 100, [0, 0, 0, 255], &[l]).ops.is_empty());
}

#[test]
fn vid_31_dissolve_items_form_a_group_whose_opacities_sum_to_layer_opacity() {
    for step in 0..=10 {
        let p = step as f32 / 10.0;
        let mut l = layer(
            FitMode::Fit,
            vec![item(1, 10, 10, 1.0 - p), item(2, 10, 10, p)],
        );
        l.opacity = 0.8;
        let plan = screen_plan(100, 100, [0, 0, 0, 255], &[l]);
        let sum: f32 = plan.quads().map(|q| q.opacity).sum();
        assert!((sum - 0.8).abs() < 0.01, "p={p}: sum={sum}");
        if (1..10).contains(&step) {
            assert!(matches!(plan.ops.as_slice(), [DrawOp::Group(g)] if g.len() == 2));
        }
    }
}

#[test]
fn solid_colour_uses_one_pixel_texture_stretched_to_canvas() {
    let it = ItemInput {
        texture: TextureId(9),
        tex_size: (1, 1),
        content_size: (1920.0, 1080.0),
        weight: 1.0,
    };
    let plan = screen_plan(1920, 1080, [0, 0, 0, 255], &[layer(FitMode::Fit, vec![it])]);
    let q = plan.quads().next().cloned();
    let q = q.unwrap_or_else(|| panic!("no quad"));
    assert_eq!(corners(&q), ((0.0, 0.0), (1920.0, 1080.0)));
}

fn mapping(src: Rect, dst: Rect, fit: FitMode) -> ScreenMapping {
    ScreenMapping {
        output: OutputId::from_raw("o"),
        src,
        dst,
        fit,
        warp: None,
    }
}

#[test]
fn vid_04_output_fit_letterboxes_with_black() {
    let m = mapping(Rect::UNIT, Rect::UNIT, FitMode::Fit);
    let plan = output_plan(TextureId(1), (1920, 1080), (1024, 768), &[&m]);
    assert_eq!(plan.background, [0, 0, 0, 255]);
    let q = plan.quads().next().cloned();
    let q = q.unwrap_or_else(|| panic!("no quad"));
    let ((x0, y0), (x1, y1)) = corners(&q);
    assert!((x0 - 0.0).abs() < 0.01 && (x1 - 1024.0).abs() < 0.01);
    assert!(
        (y0 - 96.0).abs() < 0.01 && (y1 - 672.0).abs() < 0.01,
        "{y0} {y1}"
    );
}

#[test]
fn vid_04_split_screen_across_two_outputs() {
    let left = mapping(
        Rect {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        },
        Rect::UNIT,
        FitMode::Stretch,
    );
    let right = mapping(
        Rect {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        },
        Rect::UNIT,
        FitMode::Stretch,
    );
    let pl = output_plan(TextureId(1), (3840, 1080), (1920, 1080), &[&left]);
    let pr = output_plan(TextureId(1), (3840, 1080), (1920, 1080), &[&right]);
    let ql = pl
        .quads()
        .next()
        .cloned()
        .unwrap_or_else(|| panic!("no quad"));
    let qr = pr
        .quads()
        .next()
        .cloned()
        .unwrap_or_else(|| panic!("no quad"));
    assert_eq!(ql.src, RectF::new(0.0, 0.0, 1920.0, 1080.0));
    assert_eq!(qr.src, RectF::new(1920.0, 0.0, 1920.0, 1080.0));
    // Screen pixel 1920 (first of the right half) lands at output x = 0.
    assert_eq!(qr.transform.apply(1920.0, 0.0), (0.0, 0.0));
    assert_eq!(ql.transform.apply(1920.0, 1080.0), (1920.0, 1080.0));
}

#[test]
fn vid_04_fill_mapping_is_clipped_to_destination() {
    let m = mapping(
        Rect::UNIT,
        Rect {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        },
        FitMode::Fill,
    );
    let plan = output_plan(TextureId(1), (1000, 1000), (800, 400), &[&m]);
    let q = plan
        .quads()
        .next()
        .cloned()
        .unwrap_or_else(|| panic!("no quad"));
    assert_eq!(q.clip, Some(RectF::new(200.0, 100.0, 400.0, 200.0)));
    assert_eq!(q.dest_bounds(), RectF::new(200.0, 100.0, 400.0, 200.0));
}

#[test]
fn identity_output_detection() {
    let m = mapping(Rect::UNIT, Rect::UNIT, FitMode::Fit);
    assert!(is_identity_output((1920, 1080), (1920, 1080), &[&m]));
    assert!(!is_identity_output((1920, 1080), (1280, 720), &[&m]));
    let half = mapping(
        Rect {
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        },
        Rect::UNIT,
        FitMode::Fit,
    );
    assert!(!is_identity_output((1920, 1080), (1920, 1080), &[&half]));
}

#[test]
fn blackout_and_full_frame_helpers() {
    assert!(blackout_op(0.0).is_none());
    assert!(matches!(blackout_op(0.5), Some(DrawOp::Fill { opacity, .. }) if opacity == 0.5));
    let q = full_frame_quad(TextureId(3), (100, 50), (200, 100));
    assert_eq!(q.transform.apply(100.0, 50.0), (200.0, 100.0));
}

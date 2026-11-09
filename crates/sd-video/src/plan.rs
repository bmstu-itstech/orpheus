//! `RenderPlan`: a pure, backend-independent description of one frame — what to draw, in which
//! order, with which transform, opacity and blend. Generated from engine state by pure
//! functions (unit-tested here) and executed by a [`crate::compositor::Compositor`] (the CPU
//! reference compositor today; a GPU compositor — wgpu or Qt RHI — later).

use std::sync::atomic::{AtomicU64, Ordering};

use sd_model::entities::{BlendMode, FitMode, ScreenMapping, Transform};

use crate::color::Rgba;
use crate::geom::{Affine, RectF, fit_transform, layer_transform};

/// Identifies one immutable texture (one decoded frame / image). A new id is allocated for
/// every new pixel content, so GPU backends may cache uploads by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TextureId(pub u64);

static NEXT_TEXTURE: AtomicU64 = AtomicU64::new(1);

impl TextureId {
    pub fn fresh() -> Self {
        Self(NEXT_TEXTURE.fetch_add(1, Ordering::Relaxed))
    }
}

/// One textured quad.
#[derive(Debug, Clone, PartialEq)]
pub struct Quad {
    pub texture: TextureId,
    /// Texture size in pixels.
    pub tex_size: (u32, u32),
    /// Sub-rectangle of the texture that is sampled (texture pixels).
    pub src: RectF,
    /// Maps texture pixel coordinates to destination pixel coordinates.
    pub transform: Affine,
    /// 0..1, multiplied with the texture alpha.
    pub opacity: f32,
    pub blend: BlendMode,
    /// Destination clip rectangle (pixels); `None` = whole target.
    pub clip: Option<RectF>,
}

impl Quad {
    /// Destination-space bounding box, clipped.
    pub fn dest_bounds(&self) -> RectF {
        let b = self.transform.bounds(&self.src);
        match &self.clip {
            Some(c) => b.intersect(c),
            None => b,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrawOp {
    Quad(Quad),
    /// Quads blended against the *same* base (the target as it was before the group); their
    /// contributions add up: `out = base + Σ αᵢ·(blend(base, cᵢ) − base)`. Used for dissolves so
    /// that a 50 % crossfade of two opaque images shows 50/50 without the background "dip".
    Group(Vec<Quad>),
    /// Solid colour over the whole target (blackout fade).
    Fill {
        color: Rgba,
        opacity: f32,
    },
}

/// Everything needed to draw one frame of `width × height` pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderPlan {
    pub width: u32,
    pub height: u32,
    /// Opaque background colour the target is cleared to.
    pub background: Rgba,
    pub ops: Vec<DrawOp>,
}

impl RenderPlan {
    /// All quads in draw order (flattening groups).
    pub fn quads(&self) -> impl Iterator<Item = &Quad> {
        self.ops.iter().flat_map(|op| match op {
            DrawOp::Quad(q) => std::slice::from_ref(q).iter(),
            DrawOp::Group(qs) => qs.iter(),
            DrawOp::Fill { .. } => [].iter(),
        })
    }
}

/// One visible content item of a layer (the current content, or an outgoing one during a
/// dissolve).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemInput {
    pub texture: TextureId,
    pub tex_size: (u32, u32),
    /// Logical content size used for fitting (equals `tex_size` except for solid colours,
    /// which use a 1×1 texture stretched to the canvas).
    pub content_size: (f32, f32),
    /// Dissolve weight 0..1; the weights of a layer sum to ≤ 1.
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerInput {
    pub opacity: f32,
    pub blend: BlendMode,
    pub fit: FitMode,
    pub transform: Transform,
    pub items: Vec<ItemInput>,
}

const MIN_ALPHA: f32 = 1.0 / 512.0;

/// Plan for a screen canvas: background + layers bottom-to-top (z-order = index).
pub fn screen_plan(width: u32, height: u32, background: Rgba, layers: &[LayerInput]) -> RenderPlan {
    let canvas = (width as f32, height as f32);
    let mut ops = Vec::with_capacity(layers.len());
    for layer in layers {
        let opacity = layer.opacity.clamp(0.0, 1.0);
        let quads: Vec<Quad> = layer
            .items
            .iter()
            .filter_map(|it| {
                let a = opacity * it.weight.clamp(0.0, 1.0);
                if a < MIN_ALPHA || it.tex_size.0 == 0 || it.tex_size.1 == 0 {
                    return None;
                }
                let to_content = Affine::scale(
                    it.content_size.0 / it.tex_size.0 as f32,
                    it.content_size.1 / it.tex_size.1 as f32,
                );
                let m = layer_transform(layer.fit, it.content_size, canvas, &layer.transform);
                Some(Quad {
                    texture: it.texture,
                    tex_size: it.tex_size,
                    src: RectF::sized(it.tex_size.0, it.tex_size.1),
                    transform: m.then_after(&to_content),
                    opacity: a,
                    blend: layer.blend,
                    clip: None,
                })
            })
            .collect();
        match quads.len() {
            0 => {}
            1 => ops.extend(quads.into_iter().map(DrawOp::Quad)),
            _ => ops.push(DrawOp::Group(quads)),
        }
    }
    RenderPlan {
        width,
        height,
        background,
        ops,
    }
}

/// Plan that draws `texture` unchanged over the whole target (frozen frame, test pattern, base
/// of a post-processing pass).
pub fn full_frame_quad(texture: TextureId, size: (u32, u32), target: (u32, u32)) -> Quad {
    let src = RectF::sized(size.0, size.1);
    Quad {
        texture,
        tex_size: size,
        src,
        transform: fit_transform(
            FitMode::Stretch,
            src.w,
            src.h,
            &RectF::sized(target.0, target.1),
        ),
        opacity: 1.0,
        blend: BlendMode::Normal,
        clip: None,
    }
}

/// Blackout overlay op for level `0..1`, or `None` when invisible.
pub fn blackout_op(level: f32) -> Option<DrawOp> {
    (level >= MIN_ALPHA).then(|| DrawOp::Fill {
        color: crate::color::BLACK,
        opacity: level.min(1.0),
    })
}

/// VID-04: plan for one output of `out_size` pixels showing parts of a screen frame. Each
/// mapping crops `src` (normalised on the screen) and places it into `dst` (normalised on the
/// output) with its fit mode; the rest is black ("Fit with black bars").
pub fn output_plan(
    screen_tex: TextureId,
    screen_size: (u32, u32),
    out_size: (u32, u32),
    mappings: &[&ScreenMapping],
) -> RenderPlan {
    let ops = mappings
        .iter()
        .filter_map(|m| {
            let src = RectF::from_normalized(&m.src, screen_size.0, screen_size.1)
                .intersect(&RectF::sized(screen_size.0, screen_size.1));
            let dst = RectF::from_normalized(&m.dst, out_size.0, out_size.1);
            if src.is_empty() || dst.is_empty() {
                return None;
            }
            let place = fit_transform(m.fit, src.w, src.h, &dst);
            Some(DrawOp::Quad(Quad {
                texture: screen_tex,
                tex_size: screen_size,
                src,
                transform: place.then_after(&Affine::translate(-src.x, -src.y)),
                opacity: 1.0,
                blend: BlendMode::Normal,
                clip: Some(dst.intersect(&RectF::sized(out_size.0, out_size.1))),
            }))
        })
        .collect();
    RenderPlan {
        width: out_size.0,
        height: out_size.1,
        background: crate::color::BLACK,
        ops,
    }
}

/// True when the output shows the screen frame 1:1 (no compositing needed: the screen frame
/// itself can be handed to the output).
pub fn is_identity_output(
    screen_size: (u32, u32),
    out_size: (u32, u32),
    mappings: &[&ScreenMapping],
) -> bool {
    use sd_model::entities::Rect;
    screen_size == out_size
        && mappings.len() == 1
        && mappings[0].src == Rect::UNIT
        && mappings[0].dst == Rect::UNIT
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;

//! CPU reference compositor: RGBA8, straight alpha, bilinear sampling, arbitrary affine
//! transforms. Rows are processed in parallel with rayon for large quads (measured: see
//! README "Performance").

use std::sync::Arc;

use rayon::prelude::*;
use sd_core::engines::RgbaImage;

use super::Compositor;
use super::raster::{Sampler, column_table, draw_row, draw_row_axis};
use crate::color::Rgba;
use crate::geom::RectF;
use crate::plan::{DrawOp, Quad, RenderPlan};
use crate::texture::TextureSet;

/// Below this many destination pixels a quad is drawn on the calling thread.
const PARALLEL_MIN_PIXELS: usize = 64 * 1024;
/// Frame buffers kept for reuse (a buffer is reused once nobody else holds it).
const POOL_SIZE: usize = 6;

#[derive(Debug)]
pub struct CpuCompositor {
    parallel: bool,
    pool: Vec<Arc<[u8]>>,
}

impl Default for CpuCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuCompositor {
    pub fn new() -> Self {
        Self {
            parallel: true,
            pool: Vec::new(),
        }
    }

    /// Single-threaded variant (benchmarks, tiny previews).
    pub fn serial() -> Self {
        Self {
            parallel: false,
            pool: Vec::new(),
        }
    }

    /// A zero-length-checked buffer of `len` bytes, recycled from the pool when possible.
    fn buffer(&mut self, len: usize) -> Arc<[u8]> {
        self.pool.retain(|b| b.len() == len);
        if let Some(i) = self.pool.iter_mut().position(|b| Arc::get_mut(b).is_some()) {
            return self.pool.swap_remove(i);
        }
        std::iter::repeat_n(0u8, len).collect()
    }

    fn recycle(&mut self, buf: &Arc<[u8]>) {
        if self.pool.len() >= POOL_SIZE {
            // Drop a buffer that is still in use elsewhere first, if any.
            let i = self
                .pool
                .iter()
                .position(|b| Arc::strong_count(b) > 1)
                .unwrap_or(0);
            self.pool.swap_remove(i);
        }
        self.pool.push(Arc::clone(buf));
    }

    fn draw_quad(
        &self,
        buf: &mut [u8],
        base: Option<&[u8]>,
        size: (u32, u32),
        q: &Quad,
        tex: &RgbaImage,
    ) {
        let (w, h) = (size.0 as usize, size.1 as usize);
        let Some(inv) = q.transform.invert() else {
            return;
        };
        let b = q.dest_bounds().intersect(&RectF::sized(size.0, size.1));
        if b.is_empty() || tex.pixels.len() < tex.width as usize * tex.height as usize * 4 {
            return;
        }
        let x0 = (b.x.floor().max(0.0) as usize).min(w);
        let x1 = ((b.x + b.w).ceil().max(0.0) as usize).min(w);
        let y0 = (b.y.floor().max(0.0) as usize).min(h);
        let y1 = ((b.y + b.h).ceil().max(0.0) as usize).min(h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let src = q.src.intersect(&RectF::sized(tex.width, tex.height));
        if src.is_empty() {
            return;
        }
        let s = Sampler {
            tex: &tex.pixels,
            tw: tex.width as usize,
            x_lo: src.x.floor() as i32,
            x_hi: ((src.x + src.w).ceil() as i32 - 1).max(src.x.floor() as i32),
            y_lo: src.y.floor() as i32,
            y_hi: ((src.y + src.h).ceil() as i32 - 1).max(src.y.floor() as i32),
            cover: src,
            op16: (q.opacity.clamp(0.0, 1.0) * 65536.0).round() as u32,
        };
        let clip = q.clip.unwrap_or_else(|| RectF::sized(size.0, size.1));
        let row_bytes = w * 4;
        let cx0 = x0.max(clip.x.max(0.0).round() as usize);
        let cx1 = x1.min((clip.x + clip.w).max(0.0).round() as usize);
        if cx0 >= cx1 {
            return;
        }
        let cols = inv
            .is_axis_aligned()
            .then(|| column_table(&inv, &s, cx0, cx1));
        let draw = |(y, row): (usize, &mut [u8])| {
            let yc = y as f32 + 0.5;
            if yc < clip.y || yc >= clip.y + clip.h {
                return;
            }
            let base_row = base.map(|bb| &bb[y * row_bytes..(y + 1) * row_bytes]);
            match &cols {
                Some(c) => draw_row_axis(row, base_row, y, cx0, c, &inv, &s, q.blend),
                None => draw_row(row, base_row, y, cx0, cx1, &inv, &s, q.blend),
            }
        };
        let band = &mut buf[y0 * row_bytes..y1 * row_bytes];
        if self.parallel && (x1 - x0) * (y1 - y0) >= PARALLEL_MIN_PIXELS {
            band.par_chunks_mut(row_bytes)
                .enumerate()
                .for_each(|(i, r)| draw((y0 + i, r)));
        } else {
            band.chunks_mut(row_bytes)
                .enumerate()
                .for_each(|(i, r)| draw((y0 + i, r)));
        }
    }

    fn fill(&self, buf: &mut [u8], color: Rgba, opacity: f32) {
        let a = (opacity.clamp(0.0, 1.0) * f32::from(color[3])).round() as u32;
        let px = [
            u32::from(color[0]),
            u32::from(color[1]),
            u32::from(color[2]),
            a,
        ];
        let f =
            |p: &mut [u8]| super::raster::blend_pixel(sd_model::entities::BlendMode::Normal, p, px);
        if self.parallel && buf.len() >= PARALLEL_MIN_PIXELS * 4 {
            buf.par_chunks_mut(4).for_each(f);
        } else {
            buf.chunks_mut(4).for_each(f);
        }
    }
}

/// Fills the (opaque) background: first row pixel by pixel, then whole-row copies.
fn clear(buf: &mut [u8], width: usize, bg: Rgba) {
    let bg = [bg[0], bg[1], bg[2], 255];
    let row = (width * 4).min(buf.len());
    for p in buf[..row].chunks_exact_mut(4) {
        p.copy_from_slice(&bg);
    }
    if row == 0 {
        return;
    }
    let (first, rest) = buf.split_at_mut(row);
    for r in rest.chunks_exact_mut(row) {
        r.copy_from_slice(first);
    }
}

/// Returns `true` when every pixel in `rgba` is fully opaque (`alpha == 255`).
fn is_fully_opaque(rgba: &[u8], parallel: bool) -> bool {
    if parallel && rgba.len() >= PARALLEL_MIN_PIXELS * 4 {
        rgba.par_chunks(64 * 1024)
            .all(|chunk| chunk.chunks_exact(4).all(|p| p[3] == 255))
    } else {
        rgba.chunks_exact(4).all(|p| p[3] == 255)
    }
}

/// Returns the single texture directly (zero-copy `Arc::clone`) when the render plan is a
/// single full-frame, 1:1, opaque, normal-blended quad (the common full-screen video case).
fn identity_opaque_quad<'a>(
    plan: &RenderPlan,
    textures: &'a TextureSet,
    parallel: bool,
) -> Option<&'a RgbaImage> {
    if plan.ops.len() != 1 {
        return None;
    }
    let DrawOp::Quad(q) = &plan.ops[0] else {
        return None;
    };
    if q.opacity < 1.0 - 1e-6
        || q.blend != sd_model::entities::BlendMode::Normal
        || q.clip.is_some()
    {
        return None;
    }
    let t = textures.get(q.texture)?;
    if t.width != plan.width
        || t.height != plan.height
        || t.pixels.len() != plan.width as usize * plan.height as usize * 4
    {
        return None;
    }
    let tr = &q.transform;
    if (tr.a - 1.0).abs() > 1e-4
        || tr.b.abs() > 1e-4
        || tr.c.abs() > 1e-4
        || (tr.d - 1.0).abs() > 1e-4
        || tr.e.abs() > 1e-4
        || tr.f.abs() > 1e-4
    {
        return None;
    }
    if q.src.x.abs() > 1e-4
        || q.src.y.abs() > 1e-4
        || (q.src.w - t.width as f32).abs() > 1e-4
        || (q.src.h - t.height as f32).abs() > 1e-4
    {
        return None;
    }
    is_fully_opaque(&t.pixels, parallel).then_some(t)
}

impl Compositor for CpuCompositor {
    fn compose(&mut self, plan: &RenderPlan, textures: &TextureSet) -> RgbaImage {
        if let Some(t) = identity_opaque_quad(plan, textures, self.parallel) {
            return t.clone();
        }
        let size = (plan.width, plan.height);
        let len = plan.width as usize * plan.height as usize * 4;
        let mut arc = self.buffer(len);
        if let Some(buf) = Arc::get_mut(&mut arc) {
            clear(buf, plan.width as usize, plan.background);
            for op in &plan.ops {
                match op {
                    DrawOp::Quad(q) => {
                        if let Some(t) = textures.get(q.texture) {
                            self.draw_quad(buf, None, size, q, t);
                        }
                    }
                    DrawOp::Group(qs) => {
                        let base = buf.to_vec();
                        for q in qs {
                            if let Some(t) = textures.get(q.texture) {
                                self.draw_quad(buf, Some(&base), size, q, t);
                            }
                        }
                    }
                    DrawOp::Fill { color, opacity } => self.fill(buf, *color, *opacity),
                }
            }
        }
        self.recycle(&arc);
        RgbaImage {
            width: plan.width,
            height: plan.height,
            pixels: arc,
        }
    }

    fn name(&self) -> &'static str {
        "cpu"
    }
}

#[cfg(test)]
#[path = "cpu_tests.rs"]
mod tests;

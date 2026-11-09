//! Per-pixel kernels of the CPU compositor: bilinear sampling (straight alpha, interpolated
//! premultiplied to avoid dark fringes) and the four blend modes (VID-15). Targets are always
//! opaque, so only colour channels are blended.

use sd_model::entities::BlendMode;

use crate::geom::{Affine, RectF};

/// `x / 255` rounded, exact for `x ≤ 255·255`.
#[inline]
fn div255(x: u32) -> u32 {
    (x + 128 + ((x + 128) >> 8)) >> 8
}

/// Blend one opaque destination channel `d` with source channel `s` at mode `mode`.
#[inline]
fn blend_channel(mode: BlendMode, d: u32, s: u32) -> u32 {
    match mode {
        BlendMode::Normal => s,
        BlendMode::Add => (d + s).min(255),
        BlendMode::Multiply => div255(d * s),
        BlendMode::Screen => 255 - div255((255 - d) * (255 - s)),
    }
}

/// Composite straight-alpha `src` (alpha already multiplied by opacity) over opaque `dst`.
#[inline]
pub fn blend_pixel(mode: BlendMode, dst: &mut [u8], src: [u32; 4]) {
    let a = src[3];
    if a == 0 {
        return;
    }
    for i in 0..3 {
        let d = u32::from(dst[i]);
        let target = blend_channel(mode, d, src[i]);
        let v = if a >= 255 {
            target
        } else {
            div255(target * a + d * (255 - a))
        };
        dst[i] = v as u8;
    }
}

/// Group variant: `dst += α·(blend(base, s) − base)` (see `DrawOp::Group`).
#[inline]
pub fn blend_pixel_group(mode: BlendMode, dst: &mut [u8], base: &[u8], src: [u32; 4]) {
    let a = src[3] as i32;
    if a == 0 {
        return;
    }
    for i in 0..3 {
        let b = u32::from(base[i]);
        let target = blend_channel(mode, b, src[i]) as i32;
        let delta = (target - b as i32) * a;
        let delta = (delta + if delta >= 0 { 127 } else { -127 }) / 255;
        dst[i] = (i32::from(dst[i]) + delta).clamp(0, 255) as u8;
    }
}

/// Sampling parameters for one quad.
#[derive(Debug, Clone, Copy)]
pub struct Sampler<'a> {
    pub tex: &'a [u8],
    pub tw: usize,
    /// Inclusive pixel index range that may be sampled (from the quad's `src` rect).
    pub x_lo: i32,
    pub x_hi: i32,
    pub y_lo: i32,
    pub y_hi: i32,
    /// Coverage rectangle in texture coordinates.
    pub cover: RectF,
    /// Opacity in 1/65536 units (0..=65536).
    pub op16: u32,
}

impl Sampler<'_> {
    #[inline]
    fn px(&self, x: i32, y: i32) -> [u32; 4] {
        let x = x.clamp(self.x_lo, self.x_hi) as usize;
        let y = y.clamp(self.y_lo, self.y_hi) as usize;
        let i = (y * self.tw + x) * 4;
        let p = &self.tex[i..i + 4];
        [
            u32::from(p[0]),
            u32::from(p[1]),
            u32::from(p[2]),
            u32::from(p[3]),
        ]
    }

    /// Bilinear sample at texture coordinate `(u, v)` (pixel centres at `.5`). Returns straight
    /// RGBA with alpha multiplied by opacity, or `None` outside the coverage rectangle.
    #[inline]
    pub fn sample(&self, u: f32, v: f32) -> Option<[u32; 4]> {
        let c = &self.cover;
        if !(u >= c.x && u < c.x + c.w && v >= c.y && v < c.y + c.h) {
            return None;
        }
        let fu = u - 0.5;
        let fv = v - 0.5;
        let x0 = fu.floor();
        let y0 = fv.floor();
        let fx = ((fu - x0) * 256.0) as u32;
        let fy = ((fv - y0) * 256.0) as u32;
        let (x0, y0) = (x0 as i32, y0 as i32);
        let mut out = if fx == 0 && fy == 0 {
            self.px(x0, y0)
        } else {
            bilerp(
                [
                    self.px(x0, y0),
                    self.px(x0 + 1, y0),
                    self.px(x0, y0 + 1),
                    self.px(x0 + 1, y0 + 1),
                ],
                fx,
                fy,
            )
        };
        out[3] = (out[3] * self.op16 + 32768) >> 16;
        Some(out)
    }
}

#[inline]
fn bilerp(p: [[u32; 4]; 4], fx: u32, fy: u32) -> [u32; 4] {
    let w = [
        (256 - fx) * (256 - fy),
        fx * (256 - fy),
        (256 - fx) * fy,
        fx * fy,
    ];
    if p.iter().all(|q| q[3] == 255) {
        let mut o = [0u32, 0, 0, 255];
        for c in 0..3 {
            o[c] =
                (w[0] * p[0][c] + w[1] * p[1][c] + w[2] * p[2][c] + w[3] * p[3][c] + 32768) >> 16;
        }
        return o;
    }
    // Premultiplied interpolation.
    let wa: [u64; 4] = std::array::from_fn(|i| u64::from(w[i]) * u64::from(p[i][3]));
    let sa: u64 = wa.iter().sum();
    if sa == 0 {
        return [0, 0, 0, 0];
    }
    let mut o = [0u32; 4];
    for c in 0..3 {
        let s: u64 = (0..4).map(|i| wa[i] * u64::from(p[i][c])).sum();
        o[c] = ((s + sa / 2) / sa) as u32;
    }
    o[3] = ((sa + 32768) >> 16) as u32;
    o
}

/// Draws one destination row `y` (pixels `x0..x1`) of a quad.
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn draw_row(
    row: &mut [u8],
    base_row: Option<&[u8]>,
    y: usize,
    x0: usize,
    x1: usize,
    inv: &Affine,
    s: &Sampler<'_>,
    mode: BlendMode,
) {
    let (mut u, mut v) = inv.apply(x0 as f32 + 0.5, y as f32 + 0.5);
    for x in x0..x1 {
        if let Some(px) = s.sample(u, v) {
            let d = &mut row[x * 4..x * 4 + 4];
            match base_row {
                Some(b) => blend_pixel_group(mode, d, &b[x * 4..x * 4 + 4], px),
                None => blend_pixel(mode, d, px),
            }
        }
        u += inv.a;
        v += inv.b;
    }
}

/// Precomputed horizontal sampling for axis-aligned quads (shared by all rows).
#[derive(Debug, Clone, Copy)]
pub struct Col {
    /// Byte offsets of the left/right taps within a texture row.
    pub a: usize,
    pub b: usize,
    /// Horizontal weight of the right tap, 0..256.
    pub fx: u32,
}

/// Column table for destination pixels `x0..x1`; `None` entries are not covered.
pub fn column_table(inv: &Affine, s: &Sampler<'_>, x0: usize, x1: usize) -> Vec<Option<Col>> {
    (x0..x1)
        .map(|x| {
            let u = inv.a * (x as f32 + 0.5) + inv.e;
            if !(u >= s.cover.x && u < s.cover.x + s.cover.w) {
                return None;
            }
            let fu = u - 0.5;
            let xf = fu.floor();
            let fx = ((fu - xf) * 256.0) as u32;
            let xa = (xf as i32).clamp(s.x_lo, s.x_hi) as usize;
            let xb = (xf as i32 + 1).clamp(s.x_lo, s.x_hi) as usize;
            Some(Col {
                a: xa * 4,
                b: xb * 4,
                fx,
            })
        })
        .collect()
}

#[inline]
fn rgba_at(row: &[u8], off: usize) -> [u32; 4] {
    let p = &row[off..off + 4];
    [
        u32::from(p[0]),
        u32::from(p[1]),
        u32::from(p[2]),
        u32::from(p[3]),
    ]
}

/// Axis-aligned variant of [`draw_row`] using a [`column_table`].
#[allow(clippy::too_many_arguments)]
pub fn draw_row_axis(
    row: &mut [u8],
    base_row: Option<&[u8]>,
    y: usize,
    x0: usize,
    cols: &[Option<Col>],
    inv: &Affine,
    s: &Sampler<'_>,
    mode: BlendMode,
) {
    let v = inv.d * (y as f32 + 0.5) + inv.f;
    if !(v >= s.cover.y && v < s.cover.y + s.cover.h) {
        return;
    }
    let fv = v - 0.5;
    let yf = fv.floor();
    let fy = ((fv - yf) * 256.0) as u32;
    let stride = s.tw * 4;
    let ya = (yf as i32).clamp(s.y_lo, s.y_hi) as usize;
    let yb = (yf as i32 + 1).clamp(s.y_lo, s.y_hi) as usize;
    let ra = &s.tex[ya * stride..(ya + 1) * stride];
    let rb = &s.tex[yb * stride..(yb + 1) * stride];
    let opaque_copy = s.op16 >= 65536 && mode == BlendMode::Normal && base_row.is_none();
    for (i, col) in cols.iter().enumerate() {
        let Some(c) = col else { continue };
        let x = x0 + i;
        let d = &mut row[x * 4..x * 4 + 4];
        let mut px = if c.fx == 0 && fy == 0 {
            if opaque_copy && ra[c.a + 3] == 255 {
                d.copy_from_slice(&ra[c.a..c.a + 4]);
                continue;
            }
            rgba_at(ra, c.a)
        } else {
            bilerp(
                [
                    rgba_at(ra, c.a),
                    rgba_at(ra, c.b),
                    rgba_at(rb, c.a),
                    rgba_at(rb, c.b),
                ],
                c.fx,
                fy,
            )
        };
        px[3] = (px[3] * s.op16 + 32768) >> 16;
        match base_row {
            Some(b) => blend_pixel_group(mode, d, &b[x * 4..x * 4 + 4], px),
            None => blend_pixel(mode, d, px),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn div255_is_exact() {
        for x in 0..=255u32 * 255 {
            assert_eq!(div255(x), (x as f64 / 255.0).round() as u32, "x={x}");
        }
    }

    #[test]
    fn vid_15_blend_modes() {
        let d = [100u8, 200, 50, 255];
        let mut px = d;
        blend_pixel(BlendMode::Normal, &mut px, [0, 0, 0, 255]);
        assert_eq!(px, [0, 0, 0, 255]);
        let mut px = d;
        blend_pixel(BlendMode::Add, &mut px, [100, 100, 100, 255]);
        assert_eq!(&px[..3], &[200, 255, 150]);
        let mut px = d;
        blend_pixel(BlendMode::Multiply, &mut px, [255, 128, 0, 255]);
        assert_eq!(&px[..3], &[100, 100, 0]);
        let mut px = d;
        blend_pixel(BlendMode::Screen, &mut px, [0, 255, 255, 255]);
        assert_eq!(&px[..3], &[100, 255, 255]);
        let mut px = d;
        blend_pixel(BlendMode::Normal, &mut px, [200, 0, 250, 128]);
        assert_eq!(&px[..3], &[150, 100, 150]);
    }

    #[test]
    fn group_blend_sums_contributions() {
        let base = [0u8, 0, 0, 255];
        let mut px = base;
        blend_pixel_group(BlendMode::Normal, &mut px, &base, [255, 0, 0, 128]);
        blend_pixel_group(BlendMode::Normal, &mut px, &base, [0, 0, 255, 127]);
        assert_eq!(px, [128, 0, 127, 255]);
    }

    #[test]
    fn bilinear_premultiplies_transparent_neighbours() {
        // Opaque red next to transparent *green*: halfway must stay red (half alpha).
        let o = bilerp(
            [
                [255, 0, 0, 255],
                [0, 255, 0, 0],
                [255, 0, 0, 255],
                [0, 255, 0, 0],
            ],
            128,
            0,
        );
        assert_eq!(o, [255, 0, 0, 128]);
        let o = bilerp(
            [
                [0, 0, 0, 255],
                [255, 255, 255, 255],
                [0, 0, 0, 255],
                [255, 255, 255, 255],
            ],
            128,
            0,
        );
        assert_eq!(o, [128, 128, 128, 255]);
    }
}

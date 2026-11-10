//! 2-D geometry of layers and mappings (VID-04, VID-10): affine transforms, rectangles and fit
//! modes. It defines what `Transform` / `FitMode` mean, so the compositor (`sd-video`) and the
//! interactive transform editor (`sd-ui`) share one implementation — what the operator sees
//! over the preview is exactly what is drawn.
//! Coordinates are pixels, +x right, +y down; rotation is clockwise in degrees.

use crate::entities::{FitMode, Rect, Transform};

/// `x' = a·x + c·y + e`, `y' = b·x + d·y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub fn translate(x: f32, y: f32) -> Self {
        Self {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }

    pub fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            d: sy,
            ..Self::IDENTITY
        }
    }

    /// Clockwise rotation (screen coordinates, +y down).
    pub fn rotate_deg(deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Self {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        }
    }

    /// `self ∘ rhs`: apply `rhs` first, then `self`.
    pub fn then_after(&self, rhs: &Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    pub fn determinant(&self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    /// `None` when the transform collapses the plane (zero scale).
    pub fn invert(&self) -> Option<Self> {
        let det = self.determinant();
        if !det.is_finite() || det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let a = self.d * inv;
        let b = -self.b * inv;
        let c = -self.c * inv;
        let d = self.a * inv;
        Some(Self {
            a,
            b,
            c,
            d,
            e: -(a * self.e + c * self.f),
            f: -(b * self.e + d * self.f),
        })
    }

    /// No rotation/shear (the CPU compositor has a faster path for these).
    pub fn is_axis_aligned(&self) -> bool {
        self.b.abs() < 1e-6 && self.c.abs() < 1e-6
    }

    /// Image of the rectangle's four corners, as an axis-aligned bounding box.
    pub fn bounds(&self, r: &RectF) -> RectF {
        let pts = [
            self.apply(r.x, r.y),
            self.apply(r.x + r.w, r.y),
            self.apply(r.x, r.y + r.h),
            self.apply(r.x + r.w, r.y + r.h),
        ];
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        RectF::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// Pixel rectangle (float).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn sized(w: u32, h: u32) -> Self {
        Self::new(0.0, 0.0, w as f32, h as f32)
    }
    /// A normalised model rect (0..1) scaled to `w × h` pixels.
    pub fn from_normalized(r: &Rect, w: u32, h: u32) -> Self {
        Self::new(
            r.x * w as f32,
            r.y * h as f32,
            r.w * w as f32,
            r.h * h as f32,
        )
    }
    pub fn intersect(&self, o: &Self) -> Self {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = (self.x + self.w).min(o.x + o.w);
        let y1 = (self.y + self.h).min(o.y + o.h);
        Self::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// Size of content `(cw, ch)` placed into a box `(bw, bh)` using `fit`.
pub fn fit_size(fit: FitMode, cw: f32, ch: f32, bw: f32, bh: f32) -> (f32, f32) {
    if cw <= 0.0 || ch <= 0.0 {
        return (0.0, 0.0);
    }
    match fit {
        FitMode::Fit => {
            let s = (bw / cw).min(bh / ch);
            (cw * s, ch * s)
        }
        FitMode::Fill => {
            let s = (bw / cw).max(bh / ch);
            (cw * s, ch * s)
        }
        FitMode::Stretch => (bw, bh),
        FitMode::Original => (cw, ch),
    }
}

/// Transform mapping content pixels `[0,cw]×[0,ch]` into `bx` (box in destination pixels):
/// the content is fitted with `fit` and centred in the box.
pub fn fit_transform(fit: FitMode, cw: f32, ch: f32, bx: &RectF) -> Affine {
    let (fw, fh) = fit_size(fit, cw, ch, bx.w, bx.h);
    let ox = bx.x + (bx.w - fw) * 0.5;
    let oy = bx.y + (bx.h - fh) * 0.5;
    let (sx, sy) = if cw > 0.0 && ch > 0.0 {
        (fw / cw, fh / ch)
    } else {
        (0.0, 0.0)
    };
    Affine::translate(ox, oy).then_after(&Affine::scale(sx, sy))
}

/// Full layer transform (VID-10): content is fitted and centred on the canvas, then scaled
/// by `scale_x/y` and rotated clockwise by `rotation_deg` around the anchor (normalised point of
/// the fitted content box, 0.5/0.5 = centre), then moved by `(x, y)` canvas pixels.
pub fn layer_transform(
    fit: FitMode,
    content: (f32, f32),
    canvas: (f32, f32),
    t: &Transform,
) -> Affine {
    let (cw, ch) = content;
    let (fw, fh) = fit_size(fit, cw, ch, canvas.0, canvas.1);
    let base = fit_transform(fit, cw, ch, &RectF::new(0.0, 0.0, canvas.0, canvas.1));
    let ox = (canvas.0 - fw) * 0.5;
    let oy = (canvas.1 - fh) * 0.5;
    let px = ox + t.anchor_x * fw;
    let py = oy + t.anchor_y * fh;
    Affine::translate(t.x + px, t.y + py)
        .then_after(&Affine::rotate_deg(t.rotation_deg))
        .then_after(&Affine::scale(t.scale_x, t.scale_y))
        .then_after(&Affine::translate(-px, -py))
        .then_after(&base)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn vid_10_fit_modes() {
        // 4:3 content into 16:9 box.
        assert_eq!(
            fit_size(FitMode::Fit, 640.0, 480.0, 1920.0, 1080.0),
            (1440.0, 1080.0)
        );
        assert_eq!(
            fit_size(FitMode::Fill, 640.0, 480.0, 1920.0, 1080.0),
            (1920.0, 1440.0)
        );
        assert_eq!(
            fit_size(FitMode::Stretch, 640.0, 480.0, 1920.0, 1080.0),
            (1920.0, 1080.0)
        );
        assert_eq!(
            fit_size(FitMode::Original, 640.0, 480.0, 1920.0, 1080.0),
            (640.0, 480.0)
        );
        assert_eq!(fit_size(FitMode::Fit, 0.0, 480.0, 10.0, 10.0), (0.0, 0.0));
    }

    #[test]
    fn affine_compose_and_invert() {
        let m = Affine::translate(10.0, 5.0)
            .then_after(&Affine::rotate_deg(90.0))
            .then_after(&Affine::scale(2.0, 3.0));
        // (1,0) → scale (2,0) → rotate cw 90° (0,2) → translate (10,7)
        assert!(close(m.apply(1.0, 0.0), (10.0, 7.0)));
        let inv = m.invert().unwrap_or(Affine::IDENTITY);
        assert!(close(inv.apply(10.0, 7.0), (1.0, 0.0)));
        assert!(Affine::scale(0.0, 1.0).invert().is_none());
    }

    #[test]
    fn vid_10_layer_transform_default_is_centred_fit() {
        let t = Transform::default();
        let m = layer_transform(FitMode::Fit, (640.0, 480.0), (1920.0, 1080.0), &t);
        assert!(close(m.apply(0.0, 0.0), (240.0, 0.0)));
        assert!(close(m.apply(640.0, 480.0), (1680.0, 1080.0)));
    }

    #[test]
    fn vid_10_layer_transform_scale_rotate_anchor_position() {
        let t = Transform {
            x: 100.0,
            y: -50.0,
            scale_x: 0.5,
            scale_y: 0.5,
            rotation_deg: 90.0,
            anchor_x: 0.0,
            anchor_y: 0.0,
            ..Transform::default()
        };
        let m = layer_transform(FitMode::Stretch, (100.0, 100.0), (1000.0, 500.0), &t);
        // Anchor = top-left corner stays put (then moved by x/y).
        assert!(close(m.apply(0.0, 0.0), (100.0, -50.0)));
        // Right edge of content (width 1000 after stretch, ×0.5 = 500) rotates to point down.
        assert!(close(m.apply(100.0, 0.0), (100.0, 450.0)));
    }

    #[test]
    fn rect_ops() {
        let r = RectF::new(0.0, 0.0, 10.0, 10.0).intersect(&RectF::new(5.0, 5.0, 10.0, 10.0));
        assert_eq!(r, RectF::new(5.0, 5.0, 5.0, 5.0));
        assert!(
            RectF::new(0.0, 0.0, 1.0, 1.0)
                .intersect(&RectF::new(2.0, 2.0, 1.0, 1.0))
                .is_empty()
        );
        let b = Affine::rotate_deg(90.0).bounds(&RectF::new(0.0, 0.0, 2.0, 1.0));
        assert!(close((b.x, b.y), (-1.0, 0.0)) && close((b.w, b.h), (1.0, 2.0)));
    }
}

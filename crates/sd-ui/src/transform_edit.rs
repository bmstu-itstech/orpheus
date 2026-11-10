//! Interactive layer transform editor over the Screens preview (VID-10), Millumin-style:
//! drag the content to move it, corner / edge handles to scale (Shift = keep aspect, Alt = from
//! the anchor), the rotation handle (or just outside a corner) to rotate (Shift = 15° steps),
//! snapping to the canvas edges and centre with guides.
//!
//! Pure math, unit-tested without Qt. The geometry is [`sd_model::geom::layer_transform`] — the
//! very function the compositor draws with — so the outline drawn over the preview is exactly
//! where the content is. The Qt side is `bridge/screen_transform.rs`.
//!
//! Spaces: *canvas* = screen pixels (what `Transform::x/y` are in); *view* = pixels of the
//! preview item, where the canvas is letterboxed ([`ViewMap`]).

use sd_model::entities::Transform;
use sd_model::geom::{Affine, fit_size, layer_transform};

pub type Pt = (f32, f32);

/// Scale limits of the editor (the model clamps to 0…100; 0 would make the layer unpickable).
pub const MIN_SCALE: f32 = 0.01;
pub const MAX_SCALE: f32 = 100.0;

/// Placement of the canvas in the preview item: centred and scaled to fit (letterbox), the same
/// as the preview frame (`PreserveAspectFit`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewMap {
    /// View pixels per canvas pixel.
    pub scale: f32,
    /// Top-left of the canvas in the view.
    pub ox: f32,
    pub oy: f32,
}

impl ViewMap {
    pub fn fit(view: Pt, canvas: Pt) -> Self {
        if canvas.0 <= 0.0 || canvas.1 <= 0.0 || view.0 <= 0.0 || view.1 <= 0.0 {
            return Self {
                scale: 1.0,
                ox: 0.0,
                oy: 0.0,
            };
        }
        let scale = (view.0 / canvas.0).min(view.1 / canvas.1);
        Self {
            scale,
            ox: (view.0 - canvas.0 * scale) * 0.5,
            oy: (view.1 - canvas.1 * scale) * 0.5,
        }
    }
    /// [`ViewMap::fit`] into the view shrunk by `inset` on every side (the overlay is larger
    /// than the preview frame so handles past the canvas edges stay reachable).
    pub fn fit_inset(view: Pt, canvas: Pt, inset: f32) -> Self {
        let m = Self::fit((view.0 - 2.0 * inset, view.1 - 2.0 * inset), canvas);
        Self {
            ox: m.ox + inset,
            oy: m.oy + inset,
            ..m
        }
    }
    pub fn to_view(&self, p: Pt) -> Pt {
        (self.ox + p.0 * self.scale, self.oy + p.1 * self.scale)
    }
    pub fn to_canvas(&self, p: Pt) -> Pt {
        ((p.0 - self.ox) / self.scale, (p.1 - self.oy) / self.scale)
    }
    /// A view distance in canvas pixels.
    pub fn len_to_canvas(&self, d: f32) -> f32 {
        d / self.scale
    }
}

/// One layer as the compositor sees it: canvas size, content size, transform.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerGeom {
    pub canvas: Pt,
    pub content: Pt,
    pub t: Transform,
}

/// What a point of the overlay grabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    Move,
    /// 0 = top-left, 1 = top-right, 2 = bottom-right, 3 = bottom-left (of the content).
    Corner(u8),
    /// 0 = top, 1 = right, 2 = bottom, 3 = left.
    Edge(u8),
    Rotate,
}

impl Handle {
    pub fn name(self) -> String {
        match self {
            Handle::Move => "move".into(),
            Handle::Corner(i) => format!("c{i}"),
            Handle::Edge(i) => format!("e{i}"),
            Handle::Rotate => "rotate".into(),
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let n = |r: &str| r.parse::<u8>().ok().filter(|i| *i < 4);
        match s {
            "move" => Some(Handle::Move),
            "rotate" => Some(Handle::Rotate),
            _ => {
                if let Some(r) = s.strip_prefix('c') {
                    n(r).map(Handle::Corner)
                } else {
                    s.strip_prefix('e').and_then(n).map(Handle::Edge)
                }
            }
        }
    }
}

/// Fitted-box unit position of a handle (0…1 on each axis).
fn handle_unit(h: Handle) -> Pt {
    match h {
        Handle::Corner(0) => (0.0, 0.0),
        Handle::Corner(1) => (1.0, 0.0),
        Handle::Corner(2) => (1.0, 1.0),
        Handle::Corner(_) => (0.0, 1.0),
        Handle::Edge(0) => (0.5, 0.0),
        Handle::Edge(1) => (1.0, 0.5),
        Handle::Edge(2) => (0.5, 1.0),
        Handle::Edge(_) => (0.0, 0.5),
        Handle::Move | Handle::Rotate => (0.5, 0.5),
    }
}

fn opposite(h: Handle) -> Handle {
    match h {
        Handle::Corner(i) => Handle::Corner((i + 2) % 4),
        Handle::Edge(i) => Handle::Edge((i + 2) % 4),
        other => other,
    }
}

fn rot(deg: f32, v: Pt) -> Pt {
    let (s, c) = deg.to_radians().sin_cos();
    (c * v.0 - s * v.1, s * v.0 + c * v.1)
}

fn sub(a: Pt, b: Pt) -> Pt {
    (a.0 - b.0, a.1 - b.1)
}

fn dist(a: Pt, b: Pt) -> f32 {
    let d = sub(a, b);
    d.0.hypot(d.1)
}

/// Round to a multiple of `step`; decimal steps divide by an exact integer so `1.23` stays
/// the closest float to 1.23.
fn round_to(v: f32, step: f32) -> f32 {
    let inv = (1.0 / step).round();
    if step < 1.0 && inv >= 1.0 {
        (v * inv).round() / inv
    } else {
        (v / step).round() * step
    }
}

/// Angle normalised to (−180, 180].
fn norm_deg(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a <= -180.0 {
        a += 360.0;
    } else if a > 180.0 {
        a -= 360.0;
    }
    a
}

impl LayerGeom {
    /// Content pixels → canvas pixels (exactly the compositor's transform).
    pub fn matrix(&self) -> Affine {
        layer_transform(self.t.fit, self.content, self.canvas, &self.t)
    }

    /// Size of the fitted content box before scale / rotation, and its top-left on the canvas.
    fn fitted(&self) -> (f32, f32, f32, f32) {
        let (fw, fh) = fit_size(
            self.t.fit,
            self.content.0,
            self.content.1,
            self.canvas.0,
            self.canvas.1,
        );
        (
            fw,
            fh,
            (self.canvas.0 - fw) * 0.5,
            (self.canvas.1 - fh) * 0.5,
        )
    }

    /// Anchor point offset inside the fitted box (fitted pixels).
    fn anchor_local(&self) -> Pt {
        let (fw, fh, _, _) = self.fitted();
        (self.t.anchor_x * fw, self.t.anchor_y * fh)
    }

    /// The anchor on the canvas (the pivot of scale and rotation).
    pub fn pivot(&self) -> Pt {
        let (_, _, ox, oy) = self.fitted();
        let a = self.anchor_local();
        (ox + a.0 + self.t.x, oy + a.1 + self.t.y)
    }

    /// Fitted-box point (relative to the anchor) → canvas, for scale `s`, pivot `c`.
    fn place(&self, c: Pt, s: Pt, v: Pt) -> Pt {
        let r = rot(self.t.rotation_deg, (v.0 * s.0, v.1 * s.1));
        (c.0 + r.0, c.1 + r.1)
    }

    /// A handle position relative to the anchor, in fitted pixels.
    fn handle_local(&self, h: Handle) -> Pt {
        let (fw, fh, _, _) = self.fitted();
        let u = handle_unit(h);
        let a = self.anchor_local();
        (u.0 * fw - a.0, u.1 * fh - a.1)
    }

    /// Canvas position of a handle.
    pub fn handle_pos(&self, h: Handle) -> Pt {
        self.place(
            self.pivot(),
            (self.t.scale_x, self.t.scale_y),
            self.handle_local(h),
        )
    }

    /// Content corners on the canvas: top-left, top-right, bottom-right, bottom-left.
    pub fn corners(&self) -> [Pt; 4] {
        let m = self.matrix();
        let (w, h) = self.content;
        [
            m.apply(0.0, 0.0),
            m.apply(w, 0.0),
            m.apply(w, h),
            m.apply(0.0, h),
        ]
    }

    /// Is the canvas point on the content?
    pub fn contains(&self, p: Pt) -> bool {
        let Some(inv) = self.matrix().invert() else {
            return false;
        };
        let (u, v) = inv.apply(p.0, p.1);
        (0.0..=self.content.0).contains(&u) && (0.0..=self.content.1).contains(&v)
    }

    /// Position of the rotation handle: `gap` canvas pixels outward from the top edge centre.
    pub fn rotate_handle(&self, gap: f32) -> Pt {
        let top = self.handle_pos(Handle::Edge(0));
        let centre = self.handle_pos(Handle::Move);
        let d = sub(top, centre);
        let len = d.0.hypot(d.1);
        let dir = if len > 1e-3 {
            (d.0 / len, d.1 / len)
        } else {
            rot(self.t.rotation_deg, (0.0, -1.0))
        };
        // Flipped content would put "top" downwards; the handle follows the content.
        (top.0 + dir.0 * gap, top.1 + dir.1 * gap)
    }

    /// What is under the canvas point `p`. `grab` = handle radius, `rot_gap` = distance of the
    /// rotation handle (both canvas pixels). Corners beat edges beat the body; just outside a
    /// corner (within 3×`grab`) rotates.
    pub fn hit(&self, p: Pt, grab: f32, rot_gap: f32) -> Option<Handle> {
        if dist(p, self.rotate_handle(rot_gap)) <= grab * 1.2 {
            return Some(Handle::Rotate);
        }
        let corners = (0..4).map(Handle::Corner);
        let edges = (0..4).map(Handle::Edge);
        for h in corners.chain(edges) {
            if dist(p, self.handle_pos(h)) <= grab {
                return Some(h);
            }
        }
        if self.contains(p) {
            return Some(Handle::Move);
        }
        let near_corner = (0..4)
            .map(|i| self.handle_pos(Handle::Corner(i)))
            .any(|c| dist(p, c) <= grab * 3.0);
        near_corner.then_some(Handle::Rotate)
    }

    /// Same picture with another anchor: the position is compensated so the content does not
    /// jump (`t' = t + (R·S − I)(a' − a)`).
    pub fn with_anchor(&self, ax: f32, ay: f32) -> Transform {
        let (fw, fh, _, _) = self.fitted();
        let ax = ax.clamp(0.0, 1.0);
        let ay = ay.clamp(0.0, 1.0);
        let d = ((ax - self.t.anchor_x) * fw, (ay - self.t.anchor_y) * fh);
        let rs = rot(
            self.t.rotation_deg,
            (d.0 * self.t.scale_x, d.1 * self.t.scale_y),
        );
        let mut t = self.t.clone();
        t.x += rs.0 - d.0;
        t.y += rs.1 - d.1;
        t.anchor_x = ax;
        t.anchor_y = ay;
        tidy(t)
    }
}

/// Position, scale and rotation back to identity (anchor and fit stay).
pub fn reset(t: &Transform) -> Transform {
    Transform {
        x: 0.0,
        y: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        rotation_deg: 0.0,
        ..t.clone()
    }
}

/// Round to what the panel shows (0.01 px, 0.0001 scale, 0.01°) so the numeric fields stay tidy.
pub fn tidy(mut t: Transform) -> Transform {
    t.x = round_to(t.x, 0.01);
    t.y = round_to(t.y, 0.01);
    t.scale_x = round_to(t.scale_x.clamp(MIN_SCALE, MAX_SCALE), 0.0001);
    t.scale_y = round_to(t.scale_y.clamp(MIN_SCALE, MAX_SCALE), 0.0001);
    t.rotation_deg = round_to(norm_deg(t.rotation_deg), 0.01);
    t.anchor_x = round_to(t.anchor_x, 0.0001);
    t.anchor_y = round_to(t.anchor_y, 0.0001);
    t
}

/// Modifier keys of a drag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    /// Keep aspect (scale) / 15° steps (rotate) / one axis (move).
    pub shift: bool,
    /// Scale from the anchor instead of the opposite handle.
    pub alt: bool,
}

/// A snapping guide on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Guide {
    /// Vertical line at canvas x.
    V(f32),
    /// Horizontal line at canvas y.
    H(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub t: Transform,
    pub guides: Vec<Guide>,
}

/// One mouse gesture: the layer as it was at press, what was grabbed and where.
#[derive(Debug, Clone, PartialEq)]
pub struct Gesture {
    pub handle: Handle,
    pub start: Pt,
    pub geom: LayerGeom,
}

/// Best snap of any of `values` to any of `targets` within `threshold`: (delta, target).
fn snap_axis(values: &[f32], targets: &[f32], threshold: f32) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32)> = None;
    for v in values {
        for t in targets {
            let d = t - v;
            if d.abs() <= threshold && best.is_none_or(|(b, _)| d.abs() < b.abs()) {
                best = Some((d, *t));
            }
        }
    }
    best
}

impl Gesture {
    pub fn new(handle: Handle, start: Pt, geom: LayerGeom) -> Self {
        Self {
            handle,
            start,
            geom,
        }
    }

    /// Transform for the pointer at canvas point `p`. `snap` = snapping distance in canvas
    /// pixels (0 = off; applies to moving).
    pub fn update(&self, p: Pt, mods: Mods, snap: f32) -> Outcome {
        let g = &self.geom;
        let t0 = &g.t;
        let mut guides = Vec::new();
        let t = match self.handle {
            Handle::Move => {
                let (mut dx, mut dy) = sub(p, self.start);
                if mods.shift {
                    if dx.abs() >= dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                let mut t = t0.clone();
                t.x += dx;
                t.y += dy;
                if snap > 0.0 {
                    let moved = LayerGeom {
                        t: t.clone(),
                        ..g.clone()
                    };
                    let c = moved.corners();
                    let xs: Vec<f32> = c.iter().map(|p| p.0).collect();
                    let ys: Vec<f32> = c.iter().map(|p| p.1).collect();
                    let (x0, x1) = (
                        xs.iter().copied().fold(f32::MAX, f32::min),
                        xs.iter().copied().fold(f32::MIN, f32::max),
                    );
                    let (y0, y1) = (
                        ys.iter().copied().fold(f32::MAX, f32::min),
                        ys.iter().copied().fold(f32::MIN, f32::max),
                    );
                    let (w, h) = g.canvas;
                    if !(mods.shift && dx == 0.0) {
                        if let Some((d, at)) =
                            snap_axis(&[x0, (x0 + x1) * 0.5, x1], &[0.0, w * 0.5, w], snap)
                        {
                            t.x += d;
                            guides.push(Guide::V(at));
                        }
                    }
                    if !(mods.shift && dy == 0.0) {
                        if let Some((d, at)) =
                            snap_axis(&[y0, (y0 + y1) * 0.5, y1], &[0.0, h * 0.5, h], snap)
                        {
                            t.y += d;
                            guides.push(Guide::H(at));
                        }
                    }
                }
                t
            }
            Handle::Rotate => {
                let c = g.pivot();
                let a0 = (self.start.1 - c.1).atan2(self.start.0 - c.0);
                let a1 = (p.1 - c.1).atan2(p.0 - c.0);
                let mut r = t0.rotation_deg + (a1 - a0).to_degrees();
                if mods.shift {
                    r = round_to(r, 15.0);
                }
                Transform {
                    rotation_deg: norm_deg(r),
                    ..t0.clone()
                }
            }
            Handle::Corner(_) | Handle::Edge(_) => self.scale(p, mods),
        };
        Outcome { t: tidy(t), guides }
    }

    fn scale(&self, p: Pt, mods: Mods) -> Transform {
        let g = &self.geom;
        let t0 = &g.t;
        let s0 = (t0.scale_x, t0.scale_y);
        let c0 = g.pivot();
        let vh = g.handle_local(self.handle);
        // Fixed point: the anchor (Alt) or the opposite handle.
        let vo = if mods.alt {
            (0.0, 0.0)
        } else {
            g.handle_local(opposite(self.handle))
        };
        let fixed = g.place(c0, s0, vo);
        // Pointer relative to the fixed point, in the content's (unrotated) frame.
        let d = rot(-t0.rotation_deg, sub(p, fixed));
        let dv = sub(vh, vo);
        let (ux, uy) = match self.handle {
            Handle::Edge(0 | 2) => (false, true),
            Handle::Edge(_) => (true, false),
            _ => (true, true),
        };
        let axis = |d: f32, dv: f32, s0: f32| {
            if dv.abs() > 1e-4 {
                (d / dv).clamp(MIN_SCALE, MAX_SCALE)
            } else {
                s0
            }
        };
        let mut sx = if ux { axis(d.0, dv.0, s0.0) } else { s0.0 };
        let mut sy = if uy { axis(d.1, dv.1, s0.1) } else { s0.1 };
        if mods.shift {
            let k = match (ux, uy) {
                (true, true) => {
                    // Projection of the pointer on the diagonal through the fixed point.
                    let d0 = (dv.0 * s0.0, dv.1 * s0.1);
                    let n = d0.0 * d0.0 + d0.1 * d0.1;
                    if n > 1e-6 {
                        (d.0 * d0.0 + d.1 * d0.1) / n
                    } else {
                        1.0
                    }
                }
                (true, false) if s0.0 > 0.0 => sx / s0.0,
                (false, true) if s0.1 > 0.0 => sy / s0.1,
                _ => 1.0,
            };
            let k = k.max(MIN_SCALE / s0.0.min(s0.1).max(MIN_SCALE));
            sx = (s0.0 * k).clamp(MIN_SCALE, MAX_SCALE);
            sy = (s0.1 * k).clamp(MIN_SCALE, MAX_SCALE);
        }
        // Keep the fixed point where it was: pivot' = fixed − R·S'·vo.
        let r = rot(t0.rotation_deg, (vo.0 * sx, vo.1 * sy));
        let c = (fixed.0 - r.0, fixed.1 - r.1);
        Transform {
            x: t0.x + (c.0 - c0.0),
            y: t0.y + (c.1 - c0.1),
            scale_x: sx,
            scale_y: sy,
            ..t0.clone()
        }
    }
}

/// Topmost layer (highest index) whose content contains canvas point `p`. `layers` are
/// bottom-to-top; `None` content = empty layer (not pickable).
pub fn pick(layers: &[(Option<Pt>, Transform)], canvas: Pt, p: Pt) -> Option<usize> {
    layers.iter().enumerate().rev().find_map(|(i, (c, t))| {
        let content = (*c)?;
        LayerGeom {
            canvas,
            content,
            t: t.clone(),
        }
        .contains(p)
        .then_some(i)
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sd_model::entities::FitMode;

    fn close(a: Pt, b: Pt) -> bool {
        // Scales are rounded to 1e-4 (tidy), i.e. ≤ 0.2 px on a 1920 px canvas.
        (a.0 - b.0).abs() < 0.3 && (a.1 - b.1).abs() < 0.3
    }

    fn geom(t: Transform) -> LayerGeom {
        LayerGeom {
            canvas: (1920.0, 1080.0),
            content: (1280.0, 720.0),
            t,
        }
    }

    #[test]
    fn vid_10_view_map_letterbox_round_trip() {
        // 16:9 canvas in a square view → bars top and bottom.
        let m = ViewMap::fit((800.0, 800.0), (1920.0, 1080.0));
        assert!((m.scale - 800.0 / 1920.0).abs() < 1e-6);
        assert_eq!(m.ox, 0.0);
        assert!((m.oy - (800.0 - 450.0) / 2.0).abs() < 1e-3);
        let p = (960.0, 540.0);
        assert!(
            close(m.to_view(p), (400.0, 400.0)),
            "canvas centre = view centre"
        );
        assert!(close(m.to_canvas(m.to_view((13.0, 77.0))), (13.0, 77.0)));
        // Tall view: bars left and right.
        let m = ViewMap::fit((1000.0, 2000.0), (1920.0, 1080.0));
        assert!(close(m.to_view((0.0, 0.0)), (0.0, (2000.0 - 562.5) / 2.0)));
        assert!((m.len_to_canvas(10.0) - 19.2).abs() < 1e-3);
        // Overlay 20 px larger on each side than the preview box.
        let m = ViewMap::fit_inset((840.0, 490.0), (1920.0, 1080.0), 20.0);
        assert!(close(m.to_view((0.0, 0.0)), (20.0, 20.0)));
        assert!(close(m.to_view((1920.0, 1080.0)), (820.0, 470.0)));
    }

    #[test]
    fn vid_10_corners_match_compositor_transform() {
        let t = Transform {
            x: 100.0,
            y: -40.0,
            scale_x: 0.5,
            scale_y: 0.25,
            rotation_deg: 30.0,
            anchor_x: 0.2,
            anchor_y: 0.7,
            fit: FitMode::Fit,
        };
        let g = geom(t.clone());
        let m = layer_transform(FitMode::Fit, (1280.0, 720.0), (1920.0, 1080.0), &t);
        assert!(close(g.corners()[2], m.apply(1280.0, 720.0)));
        // Handles computed by the editor's own formula land on the compositor's corners.
        for i in 0..4u8 {
            assert!(
                close(g.handle_pos(Handle::Corner(i)), g.corners()[i as usize]),
                "corner {i}"
            );
        }
        // Default transform: fitted 16:9 content covers the canvas.
        let d = geom(Transform::default());
        assert!(close(d.corners()[0], (0.0, 0.0)));
        assert!(close(d.corners()[2], (1920.0, 1080.0)));
        assert!(close(d.pivot(), (960.0, 540.0)));
    }

    #[test]
    fn vid_10_hit_test_rotated_content() {
        let g = geom(Transform {
            scale_x: 0.5,
            scale_y: 0.5,
            rotation_deg: 45.0,
            ..Transform::default()
        });
        assert!(g.contains((960.0, 540.0)));
        // The unrotated half-size box would reach x = 480…1440 at y = 290 (its top edge);
        // rotated 45° about the centre, the point (500, 300) is outside.
        assert!(!g.contains((500.0, 300.0)));
        let c0 = g.handle_pos(Handle::Corner(0));
        assert_eq!(g.hit(c0, 10.0, 60.0), Some(Handle::Corner(0)));
        assert_eq!(
            g.hit(g.handle_pos(Handle::Edge(1)), 10.0, 60.0),
            Some(Handle::Edge(1))
        );
        assert_eq!(g.hit((960.0, 540.0), 10.0, 60.0), Some(Handle::Move));
        assert_eq!(
            g.hit(g.rotate_handle(60.0), 10.0, 60.0),
            Some(Handle::Rotate)
        );
        // Just outside a corner rotates; far away = nothing.
        let out = (c0.0 - 18.0, c0.1);
        assert_eq!(g.hit(out, 10.0, 60.0), Some(Handle::Rotate));
        assert_eq!(g.hit((5.0, 5.0), 10.0, 60.0), None);
        for h in ["move", "c0", "c3", "e2", "rotate"] {
            assert_eq!(Handle::parse(h).unwrap().name(), h);
        }
        assert_eq!(Handle::parse("c4"), None);
    }

    #[test]
    fn vid_10_pick_topmost_layer_with_content() {
        let small = Transform {
            scale_x: 0.25,
            scale_y: 0.25,
            ..Transform::default()
        };
        let layers = vec![
            (Some((1920.0, 1080.0)), Transform::default()),
            (Some((1920.0, 1080.0)), small),
            (None, Transform::default()), // empty top layer is not pickable
        ];
        let canvas = (1920.0, 1080.0);
        assert_eq!(pick(&layers, canvas, (960.0, 540.0)), Some(1));
        assert_eq!(pick(&layers, canvas, (100.0, 100.0)), Some(0));
        assert_eq!(pick(&layers, canvas, (-10.0, 100.0)), None);
    }

    #[test]
    fn vid_10_move_with_snapping_and_axis_lock() {
        let g = geom(Transform {
            scale_x: 0.5,
            scale_y: 0.5,
            ..Transform::default()
        });
        // Content spans 480…1440 × 270…810.
        let gs = Gesture::new(Handle::Move, (960.0, 540.0), g.clone());
        let o = gs.update((1060.0, 590.0), Mods::default(), 0.0);
        assert_eq!((o.t.x, o.t.y), (100.0, 50.0));
        assert!(o.guides.is_empty());
        // Left edge 6 px from the canvas edge → snaps to 0 with a vertical guide.
        let o = gs.update((960.0 - 474.0, 540.0 + 3.0), Mods::default(), 8.0);
        assert_eq!(o.t.x, -480.0);
        assert_eq!(o.guides, vec![Guide::V(0.0), Guide::H(540.0)]);
        // Shift: one axis only.
        let o = gs.update(
            (1060.0, 560.0),
            Mods {
                shift: true,
                ..Mods::default()
            },
            0.0,
        );
        assert_eq!((o.t.x, o.t.y), (100.0, 0.0));
    }

    #[test]
    fn vid_10_scale_corner_keeps_opposite_corner() {
        let t = Transform {
            rotation_deg: 30.0,
            anchor_x: 0.3,
            anchor_y: 0.6,
            ..Transform::default()
        };
        let g = geom(t);
        let fixed = g.handle_pos(Handle::Corner(0));
        let br = g.handle_pos(Handle::Corner(2));
        let target = (br.0 - 200.0, br.1 + 30.0);
        let gs = Gesture::new(Handle::Corner(2), br, g.clone());
        let o = gs.update(target, Mods::default(), 0.0);
        let after = LayerGeom {
            t: o.t.clone(),
            ..g.clone()
        };
        assert!(
            close(after.handle_pos(Handle::Corner(0)), fixed),
            "opposite corner stays: {:?} vs {fixed:?}",
            after.handle_pos(Handle::Corner(0))
        );
        assert!(
            close(after.handle_pos(Handle::Corner(2)), target),
            "dragged corner follows the pointer (free aspect)"
        );
        assert_eq!(o.t.rotation_deg, 30.0);
        // Shift keeps the aspect ratio.
        let o = gs.update(
            target,
            Mods {
                shift: true,
                ..Mods::default()
            },
            0.0,
        );
        assert!((o.t.scale_x - o.t.scale_y).abs() < 1e-3);
        let after = LayerGeom {
            t: o.t,
            ..g.clone()
        };
        assert!(close(after.handle_pos(Handle::Corner(0)), fixed));
    }

    #[test]
    fn vid_10_scale_edge_and_from_anchor() {
        let g = geom(Transform::default());
        // Right edge dragged 480 px left → half width, left edge fixed, height unchanged.
        let e1 = g.handle_pos(Handle::Edge(1));
        let o = Gesture::new(Handle::Edge(1), e1, g.clone()).update(
            (e1.0 - 960.0, e1.1 + 50.0),
            Mods::default(),
            0.0,
        );
        assert_eq!((o.t.scale_x, o.t.scale_y), (0.5, 1.0));
        let after = LayerGeom {
            t: o.t,
            ..g.clone()
        };
        assert!(close(after.corners()[0], (0.0, 0.0)));
        // Alt: from the anchor (centre) — both sides move, the centre stays.
        let c2 = g.handle_pos(Handle::Corner(2));
        let o = Gesture::new(Handle::Corner(2), c2, g.clone()).update(
            (960.0 + 480.0, 540.0 + 270.0),
            Mods {
                alt: true,
                ..Mods::default()
            },
            0.0,
        );
        assert_eq!((o.t.scale_x, o.t.scale_y), (0.5, 0.5));
        assert_eq!((o.t.x, o.t.y), (0.0, 0.0));
        // Never collapses or flips.
        let o = Gesture::new(Handle::Corner(2), c2, g.clone()).update(
            (-500.0, -500.0),
            Mods::default(),
            0.0,
        );
        assert_eq!((o.t.scale_x, o.t.scale_y), (MIN_SCALE, MIN_SCALE));
    }

    #[test]
    fn vid_10_rotate_about_anchor_with_15_degree_steps() {
        let g = geom(Transform::default());
        let start = g.rotate_handle(60.0);
        assert!(close(start, (960.0, -60.0)));
        let gs = Gesture::new(Handle::Rotate, start, g.clone());
        // Pointer to the right of the centre: +90° (clockwise).
        let o = gs.update((1500.0, 540.0), Mods::default(), 0.0);
        assert_eq!(o.t.rotation_deg, 90.0);
        assert_eq!((o.t.x, o.t.y), (0.0, 0.0), "rotates about the anchor");
        let o = gs.update((1000.0, 0.0), Mods::default(), 0.0);
        assert!(o.t.rotation_deg > 0.0 && o.t.rotation_deg < 15.0);
        let snapped = gs.update(
            (1200.0, 0.0),
            Mods {
                shift: true,
                ..Mods::default()
            },
            0.0,
        );
        assert_eq!(snapped.t.rotation_deg % 15.0, 0.0);
        // Left of the centre: −90°, normalised into (−180, 180].
        let o = gs.update((100.0, 540.0), Mods::default(), 0.0);
        assert_eq!(o.t.rotation_deg, -90.0);
    }

    #[test]
    fn vid_10_anchor_change_keeps_the_picture() {
        let g = geom(Transform {
            x: 33.0,
            y: -12.0,
            scale_x: 0.4,
            scale_y: 0.7,
            rotation_deg: 25.0,
            ..Transform::default()
        });
        let t = g.with_anchor(0.0, 0.0);
        assert_eq!((t.anchor_x, t.anchor_y), (0.0, 0.0));
        let after = LayerGeom { t, ..g.clone() };
        for (a, b) in after.corners().iter().zip(g.corners()) {
            assert!(close(*a, b), "{a:?} vs {b:?}");
        }
        assert!(
            close(after.pivot(), g.corners()[0]),
            "pivot moved to the corner"
        );
    }

    #[test]
    fn vid_10_reset_and_tidy() {
        let t = Transform {
            x: 1.23456,
            scale_x: 0.0,
            rotation_deg: 370.0,
            fit: FitMode::Fill,
            anchor_x: 0.0,
            ..Transform::default()
        };
        let r = reset(&t);
        assert_eq!((r.x, r.scale_x, r.rotation_deg), (0.0, 1.0, 0.0));
        assert_eq!((r.fit, r.anchor_x), (FitMode::Fill, 0.0));
        let t = tidy(t);
        assert_eq!((t.x, t.scale_x, t.rotation_deg), (1.23, MIN_SCALE, 10.0));
    }
}

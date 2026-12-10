//! `ScreenTransform` — the Millumin-style transform editor over the Screens preview (VID-10).
//! One instance per `TransformCanvas.qml`. The math (letterbox mapping, quads, hit-test,
//! gestures, snapping) is in [`crate::transform_edit`], tested without Qt; this module holds
//! the editor state and talks to the core.
//!
//! Live but one undo step per gesture: `begin` opens an undo group on the core
//! (`Core::begin_undo_group`), every drag step is a `layer.set` (→ `screen.update`, so the video
//! engine — and the outputs — follow in real time), `end` closes the group. Steps go through a
//! dedicated thread that keeps only the newest pending step (natural throttling: the output
//! follows as fast as the core applies edits, the Qt thread never waits).
//!
//! The content size of each layer comes from the video engine (telemetry
//! `video.content.<screen id>`), so the outline matches what is drawn even when the asset was
//! never probed.
//!
//! `unsafe` is allowed in this module only (see `bridge/mod.rs`) for the generated FFI glue.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type ScreenTransform = super::ScreenTransformRust;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        /// `code`: `show-mode` (edits are locked in Show mode) or an error text.
        #[qsignal]
        fn message(self: Pin<&mut ScreenTransform>, level: QString, code: QString);

        /// Which screen is edited and the size of the overlay item (view pixels).
        #[qinvokable]
        /// `inset`: margin between the overlay and the box the preview is fitted in.
        fn set_view(
            self: Pin<&mut ScreenTransform>,
            screen: &QString,
            width: f64,
            height: f64,
            inset: f64,
        );
        /// Outline of a layer in view pixels — see `geometry_json`.
        #[qinvokable]
        fn geometry(self: &ScreenTransform, layer: &QString) -> QString;
        /// Handle under the view point (`move`, `c0`…`c3`, `e0`…`e3`, `rotate`) or "".
        #[qinvokable]
        fn hit(self: &ScreenTransform, layer: &QString, x: f64, y: f64) -> QString;
        /// Topmost layer with content under the view point, or "".
        #[qinvokable]
        fn pick(self: &ScreenTransform, x: f64, y: f64) -> QString;
        /// Start a gesture on `handle` of `layer` at the view point.
        #[qinvokable]
        fn begin(
            self: Pin<&mut ScreenTransform>,
            layer: &QString,
            handle: &QString,
            x: f64,
            y: f64,
        ) -> bool;
        /// Pointer moved: `{"guides":[{"v":x}|{"h":y}],"t":{…}}` (view pixels).
        #[qinvokable]
        fn drag(
            self: Pin<&mut ScreenTransform>,
            x: f64,
            y: f64,
            shift: bool,
            alt: bool,
            snap: bool,
        ) -> QString;
        /// Release: commit (closes the undo group).
        #[qinvokable]
        fn end(self: Pin<&mut ScreenTransform>);
        /// Escape: back to the transform at press, then close the group.
        #[qinvokable]
        fn cancel(self: Pin<&mut ScreenTransform>);
        #[qinvokable]
        fn active(self: &ScreenTransform) -> bool;
        /// Move the anchor (0…1 of the content) without moving the picture (one undo step).
        #[qinvokable]
        fn set_anchor(self: Pin<&mut ScreenTransform>, layer: &QString, ax: f64, ay: f64);
    }

    impl cxx_qt::Threading for ScreenTransform {}
    impl cxx_qt::Initialize for ScreenTransform {}
}

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, unbounded};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};

use sd_model::entities::{Screen, Transform};
use sd_model::{Command, Document, ErrorCode};

use crate::context;
use crate::transform_edit::{Gesture, Guide, Handle, LayerGeom, Mods, Pt, ViewMap, pick};

/// Handle grab radius, rotation handle distance and snapping distance (view pixels).
const GRAB_PX: f32 = 8.0;
const ROT_GAP_PX: f32 = 28.0;
const SNAP_PX: f32 = 8.0;
/// How long a released gesture's transform is shown while the document catches up.
const HOLD: Duration = Duration::from_millis(1500);

enum Job {
    Begin,
    Edit {
        screen: String,
        layer: String,
        t: Transform,
    },
    End,
}

/// The next job to run. Consecutive edits of the same layer collapse into the newest one
/// (only the latest drag step matters); edits never move across a gesture boundary
/// (`Begin`/`End`, which delimit the undo step) or onto another layer.
fn next_job(pending: &mut VecDeque<Job>) -> Option<Job> {
    let mut job = pending.pop_front()?;
    while let (
        Job::Edit { screen, layer, .. },
        Some(Job::Edit {
            screen: s2,
            layer: l2,
            ..
        }),
    ) = (&job, pending.front())
    {
        if screen != s2 || layer != l2 {
            break;
        }
        job = pending.pop_front()?;
    }
    Some(job)
}

/// Layer id, content size (`None` = empty), transform shown.
type LayerRow = (String, Option<Pt>, Transform);
type Layers = (Arc<Document>, ViewMap, Vec<LayerRow>);

struct Active {
    screen: String,
    layer: String,
    gesture: Gesture,
}

#[derive(Default)]
pub struct ScreenTransformRust {
    screen: String,
    view: Pt,
    inset: f32,
    active: Option<Active>,
    /// Transform shown for a layer while dragging / until the document has it.
    shown: Option<(String, Transform, Instant)>,
    tx: Option<Sender<Job>>,
    qt: Option<Box<cxx_qt::CxxQtThread<qobject::ScreenTransform>>>,
}

impl Drop for ScreenTransformRust {
    fn drop(&mut self) {
        // Never leave an undo group open (QML destroyed mid-drag).
        if self.active.is_some() {
            if let Some(tx) = &self.tx {
                let _ = tx.send(Job::End);
            }
        }
    }
}

fn s(q: &QString) -> String {
    String::from(q)
}

fn snapshot() -> Option<Arc<Document>> {
    context::get().map(|c| c.core.snapshot())
}

fn layer_set_args(screen: &str, layer: &str, t: &Transform) -> Value {
    json!({
        "screen": screen, "layer": layer,
        "x": t.x, "y": t.y, "scaleX": t.scale_x, "scaleY": t.scale_y,
        "rotation": t.rotation_deg, "anchorX": t.anchor_x, "anchorY": t.anchor_y,
    })
}

fn queue_message(qt: &cxx_qt::CxxQtThread<qobject::ScreenTransform>, level: &str, code: String) {
    let level = level.to_owned();
    let _ = qt.queue(move |o| o.message(QString::from(&level), QString::from(&code)));
}

/// Content size of every layer of `screen` (index order) as published by the video engine.
fn content_sizes(screen: &Screen) -> Vec<Option<Pt>> {
    let Some(ctx) = context::get() else {
        return Vec::new();
    };
    let v = ctx
        .telemetry
        .slot(&format!("video.content.{}", screen.id))
        .get();
    let Some(Value::Array(items)) = v.as_deref() else {
        return Vec::new();
    };
    items
        .iter()
        .map(|i| {
            let w = i.get(0).and_then(Value::as_f64)?;
            let h = i.get(1).and_then(Value::as_f64)?;
            (w > 0.0 && h > 0.0).then_some((w as f32, h as f32))
        })
        .collect()
}

impl cxx_qt::Initialize for qobject::ScreenTransform {
    fn initialize(mut self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        let Some(ctx) = context::get() else {
            return;
        };
        let (tx, rx) = unbounded::<Job>();
        let core = ctx.core.clone();
        let msg_qt = qt.clone();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-transform".into())
            .spawn(move || {
                let mut pending: VecDeque<Job> = VecDeque::new();
                let mut reported = false;
                loop {
                    if pending.is_empty() {
                        match rx.recv() {
                            Ok(j) => pending.push_back(j),
                            Err(_) => break,
                        }
                    }
                    pending.extend(rx.try_iter());
                    let Some(job) = next_job(&mut pending) else {
                        continue;
                    };
                    match job {
                        Job::Begin => {
                            reported = false;
                            core.with_core(|c| c.begin_undo_group("transform layer"));
                        }
                        Job::End => {
                            core.with_core(|c| c.end_undo_group());
                        }
                        Job::Edit { screen, layer, t } => {
                            let doc = core.snapshot();
                            let args = layer_set_args(&screen, &layer, &t);
                            let cmds =
                                match crate::screen_actions::screen_op(&doc, "layer.set", &args) {
                                    Ok(c) => c,
                                    Err(e) => {
                                        if !reported {
                                            reported = true;
                                            queue_message(&msg_qt, "error", e);
                                        }
                                        continue;
                                    }
                                };
                            for c in cmds {
                                if let Err(e) = core.request(Command::ui(c)) {
                                    if !reported {
                                        reported = true;
                                        let code = if e.code == ErrorCode::ForbiddenInShow {
                                            "show-mode".to_owned()
                                        } else {
                                            e.message
                                        };
                                        queue_message(&msg_qt, "warning", code);
                                    }
                                }
                            }
                        }
                    }
                }
            });
        let mut r = self.as_mut().rust_mut();
        r.tx = Some(tx);
        r.qt = Some(Box::new(qt));
    }
}

impl ScreenTransformRust {
    fn send(&self, job: Job) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }

    /// The edited screen, its view mapping and the geometry of every layer (bottom to top),
    /// with the live transform substituted for the layer being dragged.
    fn layers(&self) -> Option<Layers> {
        let doc = snapshot()?;
        let screen = doc.screen(&self.screen)?.clone();
        let canvas = (screen.width as f32, screen.height as f32);
        let map = ViewMap::fit_inset(self.view, canvas, self.inset);
        let sizes = content_sizes(&screen);
        let layers = screen
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let t = match &self.shown {
                    Some((id, t, at))
                        if id == l.id.as_str()
                            && (self.active.is_some()
                                || (at.elapsed() < HOLD && l.transform != *t)) =>
                    {
                        t.clone()
                    }
                    _ => l.transform.clone(),
                };
                (l.id.as_str().to_owned(), sizes.get(i).copied().flatten(), t)
            })
            .collect();
        Some((doc, map, layers))
    }

    fn geom(&self, layer: &str) -> Option<(ViewMap, LayerGeom)> {
        let (doc, map, layers) = self.layers()?;
        let screen = doc.screen(&self.screen)?;
        let canvas = (screen.width as f32, screen.height as f32);
        let (_, content, t) = layers.into_iter().find(|(id, _, _)| id == layer)?;
        Some((
            map,
            LayerGeom {
                canvas,
                content: content?,
                t,
            },
        ))
    }
}

fn pt(p: Pt) -> Value {
    json!([p.0, p.1])
}

fn transform_json(t: &Transform) -> Value {
    json!({
        "x": t.x, "y": t.y, "scaleX": t.scale_x, "scaleY": t.scale_y,
        "rotation": t.rotation_deg, "anchorX": t.anchor_x, "anchorY": t.anchor_y,
    })
}

impl qobject::ScreenTransform {
    pub fn set_view(
        mut self: Pin<&mut Self>,
        screen: &QString,
        width: f64,
        height: f64,
        inset: f64,
    ) {
        let mut r = self.as_mut().rust_mut();
        r.screen = s(screen);
        r.view = (width as f32, height as f32);
        r.inset = inset.max(0.0) as f32;
    }

    /// `{"ok", "canvas":{x,y,w,h}, "scale"}` plus, for a layer with content, `"corners"`
    /// (TL, TR, BR, BL), `"edges"` (top, right, bottom, left midpoints), `"rotate"`,
    /// `"pivot"`, `"angle"` and `"t"` (the transform). View pixels.
    pub fn geometry(&self, layer: &QString) -> QString {
        let r = self.rust();
        let Some(doc) = snapshot() else {
            return QString::from("{\"ok\":false}");
        };
        let Some(screen) = doc.screen(&r.screen) else {
            return QString::from("{\"ok\":false}");
        };
        let canvas = (screen.width as f32, screen.height as f32);
        let map = ViewMap::fit_inset(r.view, canvas, r.inset);
        let (x0, y0) = map.to_view((0.0, 0.0));
        let mut out = json!({
            "ok": false,
            "canvas": {"x": x0, "y": y0, "w": canvas.0 * map.scale, "h": canvas.1 * map.scale},
            "scale": map.scale,
        });
        if let Some((map, g)) = r.geom(&s(layer)) {
            let v = |p: Pt| pt(map.to_view(p));
            out["ok"] = json!(true);
            out["corners"] = Value::Array(g.corners().iter().map(|p| v(*p)).collect());
            out["edges"] = Value::Array((0..4).map(|i| v(g.handle_pos(Handle::Edge(i)))).collect());
            out["rotate"] = v(g.rotate_handle(map.len_to_canvas(ROT_GAP_PX)));
            out["pivot"] = v(g.pivot());
            out["top"] = v(g.handle_pos(Handle::Edge(0)));
            out["angle"] = json!(g.t.rotation_deg);
            out["t"] = transform_json(&g.t);
        }
        QString::from(&out.to_string())
    }

    pub fn hit(&self, layer: &QString, x: f64, y: f64) -> QString {
        let r = self.rust();
        let Some((map, g)) = r.geom(&s(layer)) else {
            return QString::default();
        };
        let p = map.to_canvas((x as f32, y as f32));
        g.hit(p, map.len_to_canvas(GRAB_PX), map.len_to_canvas(ROT_GAP_PX))
            .map(|h| QString::from(&h.name()))
            .unwrap_or_default()
    }

    pub fn pick(&self, x: f64, y: f64) -> QString {
        let r = self.rust();
        let Some((doc, map, layers)) = r.layers() else {
            return QString::default();
        };
        let Some(screen) = doc.screen(&r.screen) else {
            return QString::default();
        };
        let canvas = (screen.width as f32, screen.height as f32);
        let list: Vec<(Option<Pt>, Transform)> =
            layers.iter().map(|(_, c, t)| (*c, t.clone())).collect();
        pick(&list, canvas, map.to_canvas((x as f32, y as f32)))
            .and_then(|i| layers.get(i))
            .map(|(id, _, _)| QString::from(id))
            .unwrap_or_default()
    }

    pub fn begin(
        mut self: Pin<&mut Self>,
        layer: &QString,
        handle: &QString,
        x: f64,
        y: f64,
    ) -> bool {
        if self.rust().active.is_some() {
            self.as_mut().end();
        }
        let layer = s(layer);
        let Some(handle) = Handle::parse(&s(handle)) else {
            return false;
        };
        // Starts from what is shown: the document, or the previous gesture's result while
        // the document is still catching up (quick successive gestures).
        let Some((map, g)) = self.rust().geom(&layer) else {
            return false;
        };
        let start = map.to_canvas((x as f32, y as f32));
        let screen = self.rust().screen.clone();
        let t = g.t.clone();
        let mut r = self.as_mut().rust_mut();
        r.active = Some(Active {
            screen,
            layer: layer.clone(),
            gesture: Gesture::new(handle, start, g),
        });
        r.shown = Some((layer, t, Instant::now()));
        r.send(Job::Begin);
        true
    }

    pub fn drag(
        mut self: Pin<&mut Self>,
        x: f64,
        y: f64,
        shift: bool,
        alt: bool,
        snap: bool,
    ) -> QString {
        let r = self.rust();
        let Some(a) = &r.active else {
            return QString::from("{}");
        };
        let canvas = a.gesture.geom.canvas;
        let map = ViewMap::fit_inset(r.view, canvas, r.inset);
        let p = map.to_canvas((x as f32, y as f32));
        let snap = if snap {
            map.len_to_canvas(SNAP_PX)
        } else {
            0.0
        };
        let o = a.gesture.update(p, Mods { shift, alt }, snap);
        let (screen, layer) = (a.screen.clone(), a.layer.clone());
        let guides: Vec<Value> = o
            .guides
            .iter()
            .map(|g| match g {
                Guide::V(x) => json!({"v": map.to_view((*x, 0.0)).0}),
                Guide::H(y) => json!({"h": map.to_view((0.0, *y)).1}),
            })
            .collect();
        let cur_geom = LayerGeom {
            canvas,
            content: a.gesture.geom.content,
            t: o.t.clone(),
        };
        let v = |p: Pt| pt(map.to_view(p));
        let geom = json!({
            "ok": true,
            "corners": Value::Array(cur_geom.corners().iter().map(|p| v(*p)).collect()),
            "edges": Value::Array((0..4).map(|i| v(cur_geom.handle_pos(Handle::Edge(i)))).collect()),
            "rotate": v(cur_geom.rotate_handle(map.len_to_canvas(ROT_GAP_PX))),
            "pivot": v(cur_geom.pivot()),
            "top": v(cur_geom.handle_pos(Handle::Edge(0))),
            "angle": cur_geom.t.rotation_deg,
            "t": transform_json(&cur_geom.t),
        });
        let out = json!({"guides": guides, "t": transform_json(&o.t), "geom": geom});
        let changed = r.shown.as_ref().is_none_or(|(_, t, _)| *t != o.t);
        if changed {
            let mut rm = self.as_mut().rust_mut();
            rm.shown = Some((layer.clone(), o.t.clone(), Instant::now()));
            rm.send(Job::Edit {
                screen,
                layer,
                t: o.t,
            });
        }
        QString::from(&out.to_string())
    }

    pub fn end(mut self: Pin<&mut Self>) {
        let mut r = self.as_mut().rust_mut();
        if let Some(a) = r.active.take() {
            let final_edit = if let Some((_, t, at)) = r.shown.as_mut() {
                *at = Instant::now();
                Some(t.clone())
            } else {
                None
            };
            if let Some(t) = final_edit {
                r.send(Job::Edit {
                    screen: a.screen,
                    layer: a.layer,
                    t,
                });
            }
            r.send(Job::End);
        }
    }

    pub fn cancel(mut self: Pin<&mut Self>) {
        let Some(a) = self.as_mut().rust_mut().active.take() else {
            return;
        };
        let t = a.gesture.geom.t.clone();
        let mut r = self.as_mut().rust_mut();
        r.shown = Some((a.layer.clone(), t.clone(), Instant::now()));
        r.send(Job::Edit {
            screen: a.screen,
            layer: a.layer,
            t,
        });
        r.send(Job::End);
    }

    pub fn active(&self) -> bool {
        self.rust().active.is_some()
    }

    pub fn set_anchor(mut self: Pin<&mut Self>, layer: &QString, ax: f64, ay: f64) {
        let layer = s(layer);
        let Some((_, g)) = self.rust().geom(&layer) else {
            return;
        };
        let t = g.with_anchor(ax as f32, ay as f32);
        let screen = self.rust().screen.clone();
        let mut r = self.as_mut().rust_mut();
        r.shown = Some((layer.clone(), t.clone(), Instant::now()));
        r.send(Job::Edit { screen, layer, t });
    }
}

#[cfg(test)]
mod job_tests {
    use super::*;

    fn edit(layer: &str, x: f32) -> Job {
        Job::Edit {
            screen: "S".into(),
            layer: layer.into(),
            t: Transform {
                x,
                ..Transform::default()
            },
        }
    }

    fn describe(q: &mut VecDeque<Job>) -> Vec<String> {
        std::iter::from_fn(|| next_job(q))
            .map(|j| match j {
                Job::Begin => "begin".to_owned(),
                Job::End => "end".to_owned(),
                Job::Edit { layer, t, .. } => format!("{layer}={}", t.x),
            })
            .collect()
    }

    #[test]
    fn edits_coalesce_per_layer_and_never_cross_gesture_boundaries() {
        let mut q: VecDeque<Job> = [
            Job::Begin,
            edit("a", 1.0),
            edit("a", 2.0),
            edit("a", 3.0),
            Job::End,
            Job::Begin,
            edit("b", 7.0),
            edit("a", 4.0),
            edit("a", 5.0),
            Job::End,
        ]
        .into();
        assert_eq!(
            describe(&mut q),
            ["begin", "a=3", "end", "begin", "b=7", "a=5", "end"]
        );
    }
}

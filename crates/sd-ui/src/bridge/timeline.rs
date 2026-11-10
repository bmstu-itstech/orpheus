//! `TimelineBackend` — QML singleton of the Timeline tab (TL-04) — and the draw-list function
//! the C++ `TimelineCanvas` calls on every paint (TL-07).
//!
//! Editor state ([`crate::timeline_view::View`]) lives in one process-wide mutex shared by the
//! QML thread (gestures, viewport) and the painter. All logic is in `timeline_view` (tested
//! without Qt); this module only forwards. Edits leave as commands through a dedicated thread
//! (P-4, never blocking the Qt thread); errors come back through the `message` signal.
//!
//! `unsafe` is allowed in this module only (see `bridge/mod.rs`) for the generated FFI glue.

#[cxx_qt::bridge]
pub mod qobject {
    /// One paint primitive (see `timeline_view::kind`).
    struct TlItem {
        kind: u8,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: u32,
        flags: u32,
        text: String,
    }

    extern "Rust" {
        fn timeline_paint() -> Vec<TlItem>;
    }

    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, revision)]
        type TimelineBackend = super::TimelineBackendRust;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qsignal]
        fn message(self: Pin<&mut TimelineBackend>, level: QString, text: QString);
        /// The document changed: QML re-reads `info()`.
        #[qsignal]
        fn doc_changed(self: Pin<&mut TimelineBackend>);

        #[qinvokable]
        fn info(self: &TimelineBackend) -> QString;
        #[qinvokable]
        fn open(self: Pin<&mut TimelineBackend>, id: &QString);
        #[qinvokable]
        fn set_viewport(
            self: Pin<&mut TimelineBackend>,
            origin_us: f64,
            px_per_sec: f64,
            scroll_y: f64,
            track_h: f64,
            width: f64,
            height: f64,
        );
        #[qinvokable]
        fn set_option(self: Pin<&mut TimelineBackend>, name: &QString, value: &QString);
        #[qinvokable]
        fn press(self: Pin<&mut TimelineBackend>, x: f64, y: f64, modifiers: i32);
        #[qinvokable]
        fn drag(self: Pin<&mut TimelineBackend>, x: f64, y: f64);
        #[qinvokable]
        fn release(self: Pin<&mut TimelineBackend>);
        #[qinvokable]
        fn hover(self: &TimelineBackend, x: f64, y: f64) -> QString;
        #[qinvokable]
        fn double_click(self: Pin<&mut TimelineBackend>, x: f64, y: f64);
        #[qinvokable]
        fn action(self: Pin<&mut TimelineBackend>, name: &QString, arg: &QString);
        #[qinvokable]
        fn poll(self: Pin<&mut TimelineBackend>) -> QString;
    }

    impl cxx_qt::Threading for TimelineBackend {}
    impl cxx_qt::Initialize for TimelineBackend {}
}

use std::pin::Pin;
use std::sync::{LazyLock, Mutex, MutexGuard};

use crossbeam_channel::{Sender, unbounded};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};

use sd_model::event::DocChange;
use sd_model::timeline::{ClipId, MarkerId, Timeline, TimelineEdit, TimelineRuntime, TrackKind};
use sd_model::{Command, CommandPayload, Document, Event, TimeUs};

use crate::context;
use crate::timeline_view::{self as tv, Mods, TimeMode, View};

static VIEW: LazyLock<Mutex<View>> = LazyLock::new(|| Mutex::new(View::new()));

fn view() -> MutexGuard<'static, View> {
    VIEW.lock().unwrap_or_else(|e| e.into_inner())
}

fn snapshot() -> Option<std::sync::Arc<Document>> {
    context::get().map(|c| c.core.snapshot())
}

/// The open timeline of the current snapshot.
fn current(doc: &Document, v: &View) -> Option<std::sync::Arc<Timeline>> {
    v.timeline
        .as_ref()
        .and_then(|id| doc.timeline_by_id(id))
        .cloned()
}

/// Called by `TimelineCanvas::paint` (Qt render or GUI thread).
fn timeline_paint() -> Vec<qobject::TlItem> {
    let Some(doc) = snapshot() else {
        return Vec::new();
    };
    let v = view();
    let Some(tl) = current(&doc, &v) else {
        return Vec::new();
    };
    tv::draw_list(&tl, &doc.library, &v)
        .into_iter()
        .map(|d| qobject::TlItem {
            kind: d.kind,
            x: d.x,
            y: d.y,
            w: d.w,
            h: d.h,
            color: d.color,
            flags: d.flags,
            text: d.text,
        })
        .collect()
}

#[derive(Default)]
pub struct TimelineBackendRust {
    revision: i32,
    cmd_tx: Option<Sender<Vec<CommandPayload>>>,
    last_status: String,
    qt: Option<Box<cxx_qt::CxxQtThread<qobject::TimelineBackend>>>,
}

fn s(q: &QString) -> String {
    String::from(q)
}

fn queue_message(qt: &cxx_qt::CxxQtThread<qobject::TimelineBackend>, level: &str, text: String) {
    let level = level.to_owned();
    let _ = qt.queue(move |b| b.message(QString::from(&level), QString::from(&text)));
}

impl cxx_qt::Initialize for qobject::TimelineBackend {
    fn initialize(mut self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        let Some(ctx) = context::get() else {
            return;
        };
        // A new project (new QML engine) starts with a fresh editor state.
        {
            let mut v = view();
            *v = View::new();
            v.timeline = ctx.core.snapshot().timelines.first().map(|t| t.id.clone());
        }
        // Commands keep their order and never block the Qt thread.
        let (tx, rx) = unbounded::<Vec<CommandPayload>>();
        let core = ctx.core.clone();
        let cmd_qt = qt.clone();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-timeline".into())
            .spawn(move || {
                for batch in rx {
                    for c in batch {
                        if let Err(e) = core.request(Command::ui(c)) {
                            let text = if e.hint.is_empty() {
                                e.message
                            } else {
                                format!("{} — {}", e.message, e.hint)
                            };
                            queue_message(&cmd_qt, "error", text);
                        }
                    }
                }
            });
        // Document changes → repaint + headers refresh.
        let events = ctx.core.subscribe();
        let ev_qt = qt.clone();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-timeline-events".into())
            .spawn(move || {
                for ev in events {
                    let Event::DocumentChanged { changes } = &*ev else {
                        continue;
                    };
                    let relevant = changes.iter().any(|c| {
                        matches!(
                            c,
                            DocChange::Timeline(_)
                                | DocChange::Timelines
                                | DocChange::All
                                | DocChange::Library(_)
                        )
                    });
                    if relevant && ev_qt.queue(|b| b.refresh(true)).is_err() {
                        break;
                    }
                }
            });
        let mut r = self.as_mut().rust_mut();
        r.cmd_tx = Some(tx);
        r.qt = Some(Box::new(qt));
    }
}

impl qobject::TimelineBackend {
    /// Repaint (and, when the document changed, tell QML to re-read `info()`).
    fn refresh(mut self: Pin<&mut Self>, doc: bool) {
        if doc {
            // Drop selection entries that no longer exist; open a timeline if none is.
            if let Some(d) = snapshot() {
                let mut v = view();
                if v.timeline
                    .as_ref()
                    .is_none_or(|id| d.timeline_by_id(id).is_none())
                {
                    v.timeline = d.timelines.first().map(|t| t.id.clone());
                    v.selection.clear();
                }
                if let Some(tl) = current(&d, &v) {
                    v.selection.retain(|c| tl.locate(c).is_some());
                    if v.selected_marker
                        .as_ref()
                        .is_some_and(|m| tl.marker(m).is_none())
                    {
                        v.selected_marker = None;
                    }
                }
            }
        }
        let next = self.rust().revision.wrapping_add(1);
        self.as_mut().set_revision(next);
        if doc {
            self.doc_changed();
        }
    }

    fn send(&self, cmds: Vec<CommandPayload>) {
        if cmds.is_empty() {
            return;
        }
        if let Some(tx) = &self.rust().cmd_tx {
            let _ = tx.send(cmds);
        }
    }

    fn say(self: Pin<&mut Self>, level: &str, text: &str) {
        self.message(QString::from(level), QString::from(text));
    }

    pub fn info(&self) -> QString {
        let Some(doc) = snapshot() else {
            return QString::from("{}");
        };
        let v = view();
        QString::from(&tv::info_json(&doc, &v).to_string())
    }

    pub fn open(mut self: Pin<&mut Self>, id: &QString) {
        {
            let mut v = view();
            v.timeline = Some(sd_model::timeline::TimelineId::from_raw(s(id)));
            v.selection.clear();
            v.selected_marker = None;
            v.selected_track = None;
            v.playhead = TimeUs::ZERO;
        }
        self.as_mut().rust_mut().last_status.clear();
        self.refresh(true);
    }

    pub fn set_viewport(
        self: Pin<&mut Self>,
        origin_us: f64,
        px_per_sec: f64,
        scroll_y: f64,
        track_h: f64,
        width: f64,
        height: f64,
    ) {
        {
            let mut v = view();
            v.vp = tv::Viewport {
                origin_us,
                px_per_sec: px_per_sec.max(1e-3),
                scroll_y: scroll_y.max(0.0),
                track_h: track_h.max(16.0),
                width: width.max(1.0),
                height: height.max(1.0),
            };
        }
        self.refresh(false);
    }

    pub fn set_option(self: Pin<&mut Self>, name: &QString, value: &QString) {
        {
            let mut v = view();
            match s(name).as_str() {
                "mode" => v.mode = TimeMode::parse(&s(value)),
                "snap" => v.snap = s(value) == "1",
                _ => {}
            }
        }
        self.refresh(true);
    }

    fn with_tl<T>(&self, f: impl FnOnce(&Document, &Timeline, &mut View) -> T) -> Option<T> {
        let doc = snapshot()?;
        let mut v = view();
        let tl = current(&doc, &v)?;
        Some(f(&doc, &tl, &mut v))
    }

    pub fn press(mut self: Pin<&mut Self>, x: f64, y: f64, modifiers: i32) {
        let cmds = self
            .with_tl(|_, tl, v| tv::press(tl, v, x, y, Mods::from_qt(modifiers)))
            .unwrap_or_default();
        self.send(cmds);
        self.as_mut().refresh(true);
    }

    pub fn drag(mut self: Pin<&mut Self>, x: f64, y: f64) {
        let cmds = self
            .with_tl(|_, tl, v| tv::drag_to(tl, v, x, y))
            .unwrap_or_default();
        self.send(cmds);
        self.as_mut().refresh(false);
    }

    pub fn release(mut self: Pin<&mut Self>) {
        let cmds = self
            .with_tl(|_, tl, v| tv::release(tl, v))
            .unwrap_or_default();
        self.send(cmds);
        self.as_mut().refresh(true);
    }

    pub fn hover(&self, x: f64, y: f64) -> QString {
        let h = self
            .with_tl(|_, tl, v| tv::hover(tl, v, x, y))
            .unwrap_or("");
        QString::from(h)
    }

    pub fn double_click(mut self: Pin<&mut Self>, x: f64, y: f64) {
        let cmd = self.with_tl(|_, tl, v| {
            if (tv::RULER_H..tv::RULER_H + tv::MARKER_H).contains(&y) {
                let mut at = v.clone();
                at.playhead = v.vp.t_of(x).clamp_non_negative();
                return Some(tv::add_marker(tl, &at));
            }
            tv::add_keyframe_at(tl, v, x, y)
        });
        if let Some(Some(c)) = cmd {
            self.send(vec![c]);
        }
        self.as_mut().refresh(false);
    }

    fn runtime(&self, f: impl FnOnce(String) -> TimelineRuntime) {
        let id = view().timeline.clone();
        if let Some(id) = id {
            self.send(vec![CommandPayload::TimelineRuntime(f(id
                .as_str()
                .to_owned()))]);
        }
    }

    /// Toolbar / keyboard / menu actions.
    pub fn action(mut self: Pin<&mut Self>, name: &QString, arg: &QString) {
        let (name, arg) = (s(name), s(arg));
        match name.as_str() {
            "play" => self.runtime(|timeline| TimelineRuntime::Play {
                timeline,
                from_us: None,
            }),
            "pause" => self.runtime(|timeline| TimelineRuntime::Pause { timeline }),
            "stop" => self.runtime(|timeline| TimelineRuntime::Stop { timeline }),
            "continue" => self.runtime(|timeline| TimelineRuntime::Continue {
                timeline: Some(timeline),
            }),
            "toStart" => {
                view().playhead = TimeUs::ZERO;
                self.runtime(|timeline| TimelineRuntime::Seek {
                    timeline,
                    position_us: TimeUs::ZERO,
                });
            }
            "seek" => {
                let t = TimeUs(arg.parse::<f64>().unwrap_or(0.0) as i64).clamp_non_negative();
                view().playhead = t;
                self.runtime(|timeline| TimelineRuntime::Seek {
                    timeline,
                    position_us: t,
                });
            }
            "new" => {
                let n = snapshot().map_or(0, |d| d.timelines.len()) + 1;
                let name = if arg.is_empty() {
                    format!("Timeline {n}")
                } else {
                    arg
                };
                let tl = Timeline::with_default_tracks(&name);
                view().timeline = Some(tl.id.clone());
                self.send(vec![CommandPayload::TimelineEdit(TimelineEdit::Add {
                    timeline: tl,
                })]);
            }
            "removeTimeline" => {
                if let Some(c) = self.with_tl(|_, tl, _| {
                    CommandPayload::TimelineEdit(TimelineEdit::Remove { id: tl.id.clone() })
                }) {
                    self.send(vec![c]);
                }
            }
            "rename" => {
                if let Some(c) = self.with_tl(|_, tl, _| {
                    let mut st = tl.settings();
                    st.name = arg.clone();
                    CommandPayload::TimelineEdit(TimelineEdit::Update {
                        id: tl.id.clone(),
                        settings: st,
                    })
                }) {
                    self.send(vec![c]);
                }
            }
            "loop" => {
                if let Some(c) = self.with_tl(|_, tl, _| {
                    let mut st = tl.settings();
                    st.looping = !st.looping;
                    CommandPayload::TimelineEdit(TimelineEdit::Update {
                        id: tl.id.clone(),
                        settings: st,
                    })
                }) {
                    self.send(vec![c]);
                }
            }
            "split" => {
                let cmds = self
                    .with_tl(|_, tl, v| tv::split_at_playhead(tl, v))
                    .unwrap_or_default();
                self.send(cmds);
            }
            "delete" | "rippleDelete" => {
                let ripple = name == "rippleDelete";
                let cmds = self
                    .with_tl(|_, tl, v| tv::delete_selected(tl, v, ripple))
                    .unwrap_or_default();
                self.send(cmds);
            }
            "copy" => {
                let n = self
                    .with_tl(|_, tl, v| tv::copy_selected(tl, v))
                    .unwrap_or(0);
                if n > 0 {
                    self.as_mut().say("info", &format!("copied:{n}"));
                }
            }
            "paste" => {
                let cmds = self
                    .with_tl(|_, tl, v| tv::paste(tl, v))
                    .unwrap_or_default();
                self.send(cmds);
            }
            "selectAll" => {
                self.with_tl(|_, tl, v| {
                    v.selection = tl
                        .tracks
                        .iter()
                        .flat_map(|t| t.clips.iter().map(|c| c.id.clone()))
                        .collect();
                });
            }
            "addMarker" => {
                if let Some(c) = self.with_tl(|_, tl, v| tv::add_marker(tl, v)) {
                    self.send(vec![c]);
                }
            }
            "markerAction" => {
                let c = self.with_tl(|_, tl, v| {
                    let id = v.selected_marker.clone()?;
                    tv::set_marker_action(tl, &id, &arg)
                });
                if let Some(Some(c)) = c {
                    self.send(vec![c]);
                }
            }
            "markerRename" => {
                let c = self.with_tl(|_, tl, v| {
                    let id: MarkerId = v.selected_marker.clone()?;
                    tv::marker_rename(tl, &id, &arg)
                });
                if let Some(Some(c)) = c {
                    self.send(vec![c]);
                }
            }
            "addTrack" => {
                let kind = match arg.as_str() {
                    "media" => TrackKind::Media,
                    "document" => TrackKind::Document,
                    "control" => TrackKind::Control,
                    "automation" => TrackKind::Automation,
                    _ => TrackKind::Audio,
                };
                if let Some(c) = self.with_tl(|_, tl, _| tv::add_track(tl, kind)) {
                    self.send(vec![c]);
                }
            }
            "removeTrack" => {
                let i: usize = arg.parse().unwrap_or(usize::MAX);
                let c = self.with_tl(|_, tl, v| {
                    v.selected_track = None;
                    tl.tracks.get(i).map(|t| {
                        CommandPayload::TimelineEdit(TimelineEdit::TrackRemove {
                            timeline: tl.id.clone(),
                            id: t.id.clone(),
                        })
                    })
                });
                if let Some(Some(c)) = c {
                    self.send(vec![c]);
                }
            }
            "toggleMute" | "toggleLock" => {
                let i: usize = arg.parse().unwrap_or(usize::MAX);
                let what = if name == "toggleMute" { "mute" } else { "lock" };
                if let Some(Some(c)) = self.with_tl(|_, tl, _| tv::toggle_track(tl, i, what)) {
                    self.send(vec![c]);
                }
            }
            "selectTrack" => {
                let i: usize = arg.parse().unwrap_or(usize::MAX);
                view().selected_track = Some(i);
            }
            "insertTime" => {
                let c = self.with_tl(|_, tl, v| {
                    CommandPayload::TimelineEdit(TimelineEdit::TimeInsert {
                        timeline: tl.id.clone(),
                        at_us: v.playhead,
                        duration_us: TimeUs::from_secs(1),
                    })
                });
                if let Some(c) = c {
                    self.send(vec![c]);
                }
            }
            "addToCueList" => {
                let c = self.with_tl(|doc, tl, _| tv::add_to_cue_list(doc, tl));
                match c {
                    Some(Ok(c)) => {
                        self.send(vec![c]);
                        self.as_mut().say("info", "cueAdded");
                    }
                    Some(Err(e)) => self.as_mut().say("error", &e),
                    None => {}
                }
            }
            "dropAsset" => {
                let v: Value = serde_json::from_str(&arg).unwrap_or(Value::Null);
                let (asset, x, y) = (
                    v["asset"].as_str().unwrap_or_default().to_owned(),
                    v["x"].as_f64().unwrap_or(0.0),
                    v["y"].as_f64().unwrap_or(0.0),
                );
                let r = self
                    .with_tl(|doc, tl, view| tv::drop_asset(tl, &doc.library, view, &asset, x, y));
                match r {
                    Some(Ok(c)) => self.send(vec![c]),
                    Some(Err(e)) => self.as_mut().say("error", &e),
                    None => {}
                }
            }
            "clipPatch" => {
                let patch: Value = serde_json::from_str(&arg).unwrap_or(Value::Null);
                let c = self.with_tl(|_, tl, v| {
                    let id: ClipId = v.selection.iter().next()?.clone();
                    tv::clip_patch(tl, &id, &patch)
                });
                if let Some(Some(c)) = c {
                    self.send(vec![c]);
                }
            }
            "deselect" => {
                let mut v = view();
                v.selection.clear();
                v.selected_marker = None;
            }
            _ => {}
        }
        self.as_mut().refresh(true);
    }

    /// Playhead from telemetry (`timeline.<id>`, ≈ 30 Hz). Returns
    /// `{state, position_us, position, hold}`; repaints when the playhead moved.
    pub fn poll(mut self: Pin<&mut Self>) -> QString {
        let Some(ctx) = context::get() else {
            return QString::from("{}");
        };
        let (id, mode, fps, scrubbing) = {
            let v = view();
            let fps = snapshot()
                .and_then(|d| current(&d, &v).map(|t| t.fps))
                .unwrap_or(30);
            (
                v.timeline.clone(),
                v.mode,
                fps,
                matches!(v.drag, Some(tv::Drag::Scrub)),
            )
        };
        let Some(id) = id else {
            return QString::from("{}");
        };
        let slot = ctx.telemetry.slot(&format!("timeline.{id}")).get();
        let (state, pos, hold) = match slot.as_deref() {
            Some(v) => (
                v["state"].as_str().unwrap_or("stopped").to_owned(),
                TimeUs(v["position_us"].as_i64().unwrap_or(0)),
                v["hold"].as_str().map(str::to_owned),
            ),
            None => ("stopped".to_owned(), view().playhead, None),
        };
        let changed = {
            let mut v = view();
            let playing = state == "playing";
            let moved = !scrubbing && v.playhead != pos && slot.is_some();
            if moved {
                v.playhead = pos;
            }
            let c = moved || v.playing != playing;
            v.playing = playing;
            c
        };
        let playhead = view().playhead;
        let out = json!({
            "state": state,
            "position_us": playhead.0,
            "position": tv::format_time(playhead, mode, fps),
            "hold": hold,
        })
        .to_string();
        if changed {
            self.as_mut().refresh(false);
        }
        self.as_mut().rust_mut().last_status = out.clone();
        QString::from(&out)
    }
}

//! Timeline editor logic without Qt (TL-04, TL-07): viewport maths, ruler ticks and time
//! formats, the virtualised draw list painted by the C++ `TimelineCanvas`, hit testing and
//! mouse gestures that turn into `timeline.*` commands.
//!
//! **Virtualisation (TL-07).** Only tracks inside the vertical viewport are visited; on each of
//! them [`Track::range`] finds the clips of the visible time span with two binary searches, and
//! clips narrower than [`DENSE_PX`] are merged into "dense" blocks. The draw list is therefore
//! bounded by *visible tracks × width / DENSE_PX* items no matter how many clips the timeline
//! has (see `tl_07_*` tests for the 100 × 1000 measurement).

use std::collections::BTreeSet;
use std::ops::Range;

use sd_core::timeline_edit::{snap, snap_points, snap_span};
use sd_model::cue::{Cue, kinds, number_between};
use sd_model::entities::{AssetKind, Library};
use sd_model::timeline::*;
use sd_model::{CommandPayload, Document, TimeUs};

/// Height of the time ruler.
pub const RULER_H: f64 = 26.0;
/// Height of the marker lane under the ruler.
pub const MARKER_H: f64 = 22.0;
/// Clips narrower than this (px) are drawn merged.
pub const DENSE_PX: f64 = 3.0;
/// Edge grab zone for trimming (px).
pub const EDGE_PX: f64 = 6.0;
/// Snap distance (px).
pub const SNAP_PX: f64 = 8.0;

// ───────────────────────────── time formats & ruler ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeMode {
    /// `mm:ss.mmm`
    #[default]
    Clock,
    /// `hh:mm:ss:ff`
    Frames,
    /// `12.345 s`
    Seconds,
}

impl TimeMode {
    pub fn parse(s: &str) -> Self {
        match s {
            "frames" => Self::Frames,
            "seconds" => Self::Seconds,
            _ => Self::Clock,
        }
    }
}

/// Formats a timeline time for the ruler, the position display and the inspector.
pub fn format_time(t: TimeUs, mode: TimeMode, fps: u32) -> String {
    match mode {
        TimeMode::Clock => t.display(),
        TimeMode::Seconds => {
            let sign = if t.0 < 0 { "-" } else { "" };
            let a = t.0.unsigned_abs();
            format!("{sign}{}.{:03} s", a / 1_000_000, (a / 1_000) % 1_000)
        }
        TimeMode::Frames => {
            let fps = u64::from(fps.max(1));
            let sign = if t.0 < 0 { "-" } else { "" };
            let a = t.0.unsigned_abs();
            // Frame index, floor (CLK-01: integer arithmetic only).
            let frames = (a as u128 * fps as u128 / 1_000_000) as u64;
            let ff = frames % fps;
            let secs = frames / fps;
            format!(
                "{sign}{:02}:{:02}:{:02}:{:02}",
                secs / 3600,
                (secs / 60) % 60,
                secs % 60,
                ff
            )
        }
    }
}

/// Short ruler label (drops leading zero hours, trailing millis when whole).
fn ruler_label(t: TimeUs, mode: TimeMode, fps: u32, step: TimeUs) -> String {
    match mode {
        TimeMode::Frames => format_time(t, mode, fps),
        TimeMode::Seconds => {
            if step.0 % 1_000_000 == 0 {
                format!("{}s", t.0 / 1_000_000)
            } else {
                format!("{:.1}s", t.as_secs_f64())
            }
        }
        TimeMode::Clock => {
            let full = t.display();
            if step.0 % 1_000_000 == 0 {
                full.trim_end_matches(".000").to_owned()
            } else {
                full
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub t: TimeUs,
    pub major: bool,
    pub label: Option<String>,
}

fn steps(mode: TimeMode, fps: u32) -> Vec<i64> {
    let s = 1_000_000i64;
    let mut v: Vec<i64> = match mode {
        TimeMode::Frames => {
            let f = s / i64::from(fps.max(1));
            vec![f, 2 * f, 5 * f, 10 * f]
        }
        _ => vec![
            1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000, 200_000, 500_000,
        ],
    };
    v.extend(
        [
            1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200,
        ]
        .iter()
        .map(|x| x * s),
    );
    v
}

/// Ruler ticks for `[t0, t1)`: labelled major ticks ≥ 90 px apart, minor ticks ≥ 8 px apart
/// that divide the major step.
pub fn ruler_ticks(t0: TimeUs, t1: TimeUs, px_per_sec: f64, mode: TimeMode, fps: u32) -> Vec<Tick> {
    if px_per_sec <= 0.0 || t1 <= t0 {
        return Vec::new();
    }
    let px = |step: i64| step as f64 / 1e6 * px_per_sec;
    let all = steps(mode, fps);
    let major = all
        .iter()
        .copied()
        .find(|s| px(*s) >= 90.0)
        .unwrap_or(*all.last().unwrap_or(&3_600_000_000));
    let minor = all
        .iter()
        .copied()
        .rfind(|s| *s < major && major % *s == 0 && px(*s) >= 8.0)
        .unwrap_or(major);
    let start = t0.0.max(0).div_euclid(minor) * minor;
    let mut out = Vec::new();
    let mut t = start;
    while t < t1.0 && out.len() < 2_000 {
        let is_major = t % major == 0;
        out.push(Tick {
            t: TimeUs(t),
            major: is_major,
            label: is_major.then(|| ruler_label(TimeUs(t), mode, fps, TimeUs(major))),
        });
        t += minor;
    }
    out
}

/// Grid for snapping: one frame in frames mode, otherwise the minor ruler step.
pub fn snap_grid(px_per_sec: f64, mode: TimeMode, fps: u32) -> TimeUs {
    let px = |step: i64| step as f64 / 1e6 * px_per_sec;
    if mode == TimeMode::Frames {
        let f = 1_000_000 / i64::from(fps.max(1));
        return TimeUs(
            steps(mode, fps)
                .into_iter()
                .find(|s| px(*s) >= 8.0)
                .unwrap_or(f),
        );
    }
    TimeUs(
        steps(mode, fps)
            .into_iter()
            .find(|s| px(*s) >= 8.0)
            .unwrap_or(1_000_000),
    )
}

// ───────────────────────────── viewport ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Viewport {
    /// Timeline time at x = 0 of the canvas, µs.
    pub origin_us: f64,
    pub px_per_sec: f64,
    /// Vertical scroll of the track area, px.
    pub scroll_y: f64,
    pub track_h: f64,
    pub width: f64,
    pub height: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            origin_us: 0.0,
            px_per_sec: 40.0,
            scroll_y: 0.0,
            track_h: 44.0,
            width: 1000.0,
            height: 600.0,
        }
    }
}

impl Viewport {
    pub fn x_of(&self, t: TimeUs) -> f64 {
        (t.0 as f64 - self.origin_us) / 1e6 * self.px_per_sec
    }
    pub fn t_of(&self, x: f64) -> TimeUs {
        TimeUs((self.origin_us + x / self.px_per_sec.max(1e-9) * 1e6).round() as i64)
    }
    pub fn us_per_px(&self) -> f64 {
        1e6 / self.px_per_sec.max(1e-9)
    }
    pub fn tracks_top(&self) -> f64 {
        RULER_H + MARKER_H
    }
    pub fn track_y(&self, i: usize) -> f64 {
        self.tracks_top() + i as f64 * self.track_h - self.scroll_y
    }
    /// Track index under `y` (may be ≥ the number of tracks).
    pub fn track_at(&self, y: f64) -> Option<usize> {
        if y < self.tracks_top() {
            return None;
        }
        let i = ((y - self.tracks_top() + self.scroll_y) / self.track_h).floor();
        (i >= 0.0).then_some(i as usize)
    }
    pub fn visible_time(&self) -> (TimeUs, TimeUs) {
        (self.t_of(0.0), self.t_of(self.width))
    }
    pub fn visible_tracks(&self, n: usize) -> Range<usize> {
        let first = (self.scroll_y / self.track_h).floor().max(0.0) as usize;
        let rows = ((self.height - self.tracks_top()) / self.track_h)
            .ceil()
            .max(0.0) as usize
            + 1;
        first.min(n)..(first + rows).min(n)
    }
}

// ───────────────────────────── view state ─────────────────────────────

/// Modifier keys (Qt values: Shift 0x02000000, Control 0x04000000, Alt 0x08000000,
/// Meta 0x10000000).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub shift: bool,
    /// Cmd on macOS (Qt reports it as Control), Ctrl elsewhere.
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    pub fn from_qt(m: i32) -> Self {
        Self {
            shift: m & 0x0200_0000 != 0,
            ctrl: m & 0x0400_0000 != 0 || m & 0x1000_0000 != 0,
            alt: m & 0x0800_0000 != 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Drag {
    Scrub,
    Move {
        grab_t: TimeUs,
        grab_track: usize,
        /// The clip under the mouse (its edges snap).
        lead: ClipId,
        /// `(clip, track index, start, length)` of every moving clip.
        items: Vec<(ClipId, usize, TimeUs, TimeUs)>,
        dt: TimeUs,
        dtrack: i64,
    },
    Trim {
        clip: ClipId,
        edge: Edge,
        to: TimeUs,
    },
    Marquee {
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        base: BTreeSet<ClipId>,
    },
    Marker {
        id: MarkerId,
        t: TimeUs,
        moved: bool,
    },
    Key {
        track: TrackId,
        index: usize,
        t: TimeUs,
        v: f64,
    },
}

/// Editor state shared by the bridge (QML) and the painter.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub timeline: Option<TimelineId>,
    pub vp: Viewport,
    pub mode: TimeMode,
    pub snap: bool,
    pub playhead: TimeUs,
    pub playing: bool,
    pub selection: BTreeSet<ClipId>,
    pub selected_marker: Option<MarkerId>,
    pub selected_track: Option<usize>,
    pub drag: Option<Drag>,
    /// Copied clips: `(track offset from the topmost copied track, clip with start relative to
    /// the earliest copied clip)`.
    pub clipboard: Vec<(usize, Clip)>,
}

impl View {
    pub fn new() -> Self {
        Self {
            snap: true,
            ..Self::default()
        }
    }

    fn snap_threshold(&self) -> TimeUs {
        TimeUs((SNAP_PX * self.vp.us_per_px()) as i64)
    }

    fn grid(&self, tl: &Timeline) -> Option<TimeUs> {
        self.snap
            .then(|| snap_grid(self.vp.px_per_sec, self.mode, tl.fps))
    }

    fn snap_t(&self, tl: &Timeline, t: TimeUs, exclude: &[ClipId]) -> TimeUs {
        if !self.snap {
            return t;
        }
        let pts = snap_points(tl, exclude, &[self.playhead]);
        snap(t, &pts, self.grid(tl), self.snap_threshold())
    }
}

// ───────────────────────────── hit testing ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Ruler,
    MarkerLane,
    Marker(MarkerId),
    Clip {
        track: usize,
        clip: ClipId,
        edge: Option<Edge>,
    },
    Keyframe {
        track: usize,
        index: usize,
    },
    Track(usize),
    Empty,
}

/// Value range used to draw / edit an automation track.
pub fn value_range(t: &Track) -> (f64, f64) {
    match &t.target {
        Some(AutomationTarget::LayerOpacity { .. }) => (0.0, 1.0),
        Some(AutomationTarget::BusGain { .. } | AutomationTarget::LayerVolume { .. }) => {
            (-60.0, 6.0)
        }
        None => {
            let lo = t.keyframes.iter().map(|k| k.value).fold(f64::MAX, f64::min);
            let hi = t.keyframes.iter().map(|k| k.value).fold(f64::MIN, f64::max);
            if lo < hi {
                (lo, hi)
            } else {
                (lo - 1.0, lo + 1.0)
            }
        }
    }
}

fn value_y(vp: &Viewport, row_y: f64, range: (f64, f64), v: f64) -> f64 {
    let pad = 6.0;
    let n = ((v - range.0) / (range.1 - range.0)).clamp(0.0, 1.0);
    row_y + pad + (1.0 - n) * (vp.track_h - 2.0 * pad)
}

fn y_value(vp: &Viewport, row_y: f64, range: (f64, f64), y: f64) -> f64 {
    let pad = 6.0;
    let n = 1.0 - ((y - row_y - pad) / (vp.track_h - 2.0 * pad)).clamp(0.0, 1.0);
    range.0 + n * (range.1 - range.0)
}

pub fn hit_test(tl: &Timeline, view: &View, x: f64, y: f64) -> Hit {
    let vp = &view.vp;
    if y < RULER_H {
        return Hit::Ruler;
    }
    if y < RULER_H + MARKER_H {
        let near = tl
            .markers
            .iter()
            .map(|m| (m, (vp.x_of(m.t_us) - x).abs()))
            .filter(|(_, d)| *d <= 6.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        return match near {
            Some((m, _)) => Hit::Marker(m.id.clone()),
            None => Hit::MarkerLane,
        };
    }
    let Some(ti) = vp.track_at(y).filter(|i| *i < tl.tracks.len()) else {
        return Hit::Empty;
    };
    let track = &tl.tracks[ti];
    let t = vp.t_of(x);
    if track.kind == TrackKind::Automation {
        let range = value_range(track);
        let row = vp.track_y(ti);
        if let Some(index) = track.keyframes.iter().position(|k| {
            (vp.x_of(k.t_us) - x).abs() <= 6.0
                && (value_y(vp, row, range, k.value) - y).abs() <= 6.0
        }) {
            return Hit::Keyframe { track: ti, index };
        }
        return Hit::Track(ti);
    }
    let slack = TimeUs((EDGE_PX * vp.us_per_px()) as i64);
    let r = track.range(t - slack, t + slack + TimeUs(1));
    // Prefer an edge, then the body under the cursor.
    let mut body = None;
    for c in &track.clips[r] {
        let (x0, x1) = (vp.x_of(c.start_us), vp.x_of(c.end()));
        let event = track.kind.is_event();
        let width = (x1 - x0).max(if event { 10.0 } else { 0.0 });
        let x1 = x0 + width;
        if !event && width > 2.0 * EDGE_PX {
            if (x - x0).abs() <= EDGE_PX / 2.0 + 1.0 && x >= x0 - 2.0 {
                return Hit::Clip {
                    track: ti,
                    clip: c.id.clone(),
                    edge: Some(Edge::Start),
                };
            }
            if (x - x1).abs() <= EDGE_PX / 2.0 + 1.0 && x <= x1 + 2.0 {
                return Hit::Clip {
                    track: ti,
                    clip: c.id.clone(),
                    edge: Some(Edge::End),
                };
            }
        }
        if x >= x0 && x <= x1 {
            body = Some(c.id.clone());
        }
    }
    match body {
        Some(clip) => Hit::Clip {
            track: ti,
            clip,
            edge: None,
        },
        None => Hit::Track(ti),
    }
}

/// Cursor hint for hovering: `"trim"`, `"move"`, `"marker"`, `"key"` or `""`.
pub fn hover(tl: &Timeline, view: &View, x: f64, y: f64) -> &'static str {
    match hit_test(tl, view, x, y) {
        Hit::Clip { edge: Some(_), .. } => "trim",
        Hit::Clip { .. } => "move",
        Hit::Marker(_) => "marker",
        Hit::Keyframe { .. } => "key",
        Hit::Ruler => "scrub",
        _ => "",
    }
}

// ───────────────────────────── gestures ─────────────────────────────

fn seek(tl: &Timeline, t: TimeUs) -> CommandPayload {
    CommandPayload::TimelineRuntime(TimelineRuntime::Seek {
        timeline: tl.id.as_str().to_owned(),
        position_us: t.clamp(TimeUs::ZERO, tl.length().max(TimeUs::ZERO)),
    })
}

fn edit(e: TimelineEdit) -> CommandPayload {
    CommandPayload::TimelineEdit(e)
}

/// Mouse press. Returns commands to send right away (scrubbing seeks).
pub fn press(tl: &Timeline, view: &mut View, x: f64, y: f64, mods: Mods) -> Vec<CommandPayload> {
    let hit = hit_test(tl, view, x, y);
    let t = view.vp.t_of(x);
    view.drag = None;
    match hit {
        Hit::Ruler => {
            view.drag = Some(Drag::Scrub);
            view.playhead = t.clamp_non_negative();
            return vec![seek(tl, t)];
        }
        Hit::Marker(id) => {
            view.selected_marker = Some(id.clone());
            if !mods.shift && !mods.ctrl {
                view.selection.clear();
            }
            let mt = tl.marker(&id).map_or(t, |m| m.t_us);
            view.drag = Some(Drag::Marker {
                id,
                t: mt,
                moved: false,
            });
        }
        Hit::MarkerLane => {
            view.selected_marker = None;
        }
        Hit::Clip { track, clip, edge } => {
            view.selected_marker = None;
            view.selected_track = Some(track);
            let additive = mods.shift || mods.ctrl;
            if additive {
                if !view.selection.remove(&clip) {
                    view.selection.insert(clip.clone());
                }
            } else if !view.selection.contains(&clip) || edge.is_some() {
                view.selection.clear();
                view.selection.insert(clip.clone());
            }
            if tl.tracks[track].locked || !view.selection.contains(&clip) {
                return Vec::new();
            }
            view.drag = Some(match edge {
                Some(edge) => Drag::Trim {
                    clip: clip.clone(),
                    edge,
                    to: tl.clip(&clip).map_or(t, |(_, c)| {
                        if edge == Edge::Start {
                            c.start_us
                        } else {
                            c.end()
                        }
                    }),
                },
                None => Drag::Move {
                    grab_t: t,
                    grab_track: track,
                    lead: clip,
                    items: view
                        .selection
                        .iter()
                        .filter_map(|id| {
                            let (ti, ci) = tl.locate(id)?;
                            let c = &tl.tracks[ti].clips[ci];
                            Some((id.clone(), ti, c.start_us, c.duration_us))
                        })
                        .collect(),
                    dt: TimeUs::ZERO,
                    dtrack: 0,
                },
            });
        }
        Hit::Keyframe { track, index } => {
            view.selected_track = Some(track);
            let tr = &tl.tracks[track];
            if let Some(k) = tr.keyframes.get(index) {
                if !tr.locked {
                    view.drag = Some(Drag::Key {
                        track: tr.id.clone(),
                        index,
                        t: k.t_us,
                        v: k.value,
                    });
                }
            }
        }
        Hit::Track(i) => {
            view.selected_track = Some(i);
            view.selected_marker = None;
            let base = if mods.shift || mods.ctrl {
                view.selection.clone()
            } else {
                BTreeSet::new()
            };
            view.selection = base.clone();
            view.drag = Some(Drag::Marquee {
                x0: x,
                y0: y,
                x1: x,
                y1: y,
                base,
            });
        }
        Hit::Empty => {
            view.selection.clear();
            view.selected_marker = None;
        }
    }
    Vec::new()
}

/// Mouse move with the button down. Returns commands to send right away (scrub seeks).
pub fn drag_to(tl: &Timeline, view: &mut View, x: f64, y: f64) -> Vec<CommandPayload> {
    let t = view.vp.t_of(x);
    let Some(mut drag) = view.drag.take() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match &mut drag {
        Drag::Scrub => {
            view.playhead = t.clamp_non_negative();
            out.push(seek(tl, t));
        }
        Drag::Move {
            grab_t,
            grab_track,
            lead,
            items,
            dt,
            dtrack,
        } => {
            let mut d = t - *grab_t;
            // Never before 0.
            let min_start = items.iter().map(|i| i.2).min().unwrap_or_default();
            if min_start + d < TimeUs::ZERO {
                d = -min_start;
            }
            if view.snap {
                if let Some((_, _, s0, len)) = items.iter().find(|i| &i.0 == lead) {
                    let exclude: Vec<ClipId> = items.iter().map(|i| i.0.clone()).collect();
                    let pts = snap_points(tl, &exclude, &[view.playhead]);
                    let s = snap_span(*s0 + d, *len, &pts, view.grid(tl), view.snap_threshold());
                    d = (s - *s0).max(-min_start);
                }
            }
            *dt = d;
            let n = tl.tracks.len() as i64;
            let lo = items.iter().map(|i| i.1 as i64).min().unwrap_or(0);
            let hi = items.iter().map(|i| i.1 as i64).max().unwrap_or(0);
            let want =
                view.vp.track_at(y).map_or(*grab_track as i64, |v| v as i64) - *grab_track as i64;
            *dtrack = want.clamp(-lo, n - 1 - hi);
        }
        Drag::Trim { clip, to, .. } => {
            *to = view.snap_t(tl, t, std::slice::from_ref(clip));
        }
        Drag::Marquee {
            x0,
            y0,
            x1,
            y1,
            base,
        } => {
            *x1 = x;
            *y1 = y;
            let (ta, tb) = (view.vp.t_of(x0.min(x)), view.vp.t_of(x0.max(x)));
            let (ya, yb) = (y0.min(y), y0.max(y));
            let mut sel = base.clone();
            for (i, track) in tl.tracks.iter().enumerate() {
                let ry = view.vp.track_y(i);
                if ry + view.vp.track_h < ya || ry > yb {
                    continue;
                }
                let r = track.range(ta, tb.max(ta + TimeUs(1)));
                sel.extend(track.clips[r].iter().map(|c| c.id.clone()));
            }
            view.selection = sel;
        }
        Drag::Marker { id, t: mt, moved } => {
            *mt = view.snap_t(tl, t.clamp_non_negative(), &[]);
            *moved = true;
            let _ = id;
        }
        Drag::Key {
            track,
            index,
            t: kt,
            v,
        } => {
            if let Some(tr) = tl.track(track) {
                let ti = tl.tracks.iter().position(|x| &x.id == track).unwrap_or(0);
                let lo = index
                    .checked_sub(1)
                    .and_then(|i| tr.keyframes.get(i))
                    .map_or(TimeUs::ZERO, |k| k.t_us);
                let hi = tr.keyframes.get(*index + 1).map_or(TimeUs::MAX, |k| k.t_us);
                *kt = view.snap_t(tl, t, &[]).clamp(lo, hi);
                *v = y_value(&view.vp, view.vp.track_y(ti), value_range(tr), y);
            }
        }
    }
    view.drag = Some(drag);
    out
}

/// Mouse release: the edit commands of the finished gesture.
pub fn release(tl: &Timeline, view: &mut View) -> Vec<CommandPayload> {
    let Some(drag) = view.drag.take() else {
        return Vec::new();
    };
    let id = tl.id.clone();
    match drag {
        Drag::Move {
            items, dt, dtrack, ..
        } if dt != TimeUs::ZERO || dtrack != 0 => {
            let moves = items
                .iter()
                .filter_map(|(clip, ti, start, _)| {
                    let dest = (*ti as i64 + dtrack) as usize;
                    Some(ClipMove {
                        clip: clip.clone(),
                        track: tl.tracks.get(dest)?.id.clone(),
                        start_us: *start + dt,
                    })
                })
                .collect();
            vec![edit(TimelineEdit::ClipsMove {
                timeline: id,
                moves,
            })]
        }
        Drag::Trim { clip, edge, to } => {
            let unchanged = tl.clip(&clip).is_some_and(|(_, c)| match edge {
                Edge::Start => c.start_us == to,
                Edge::End => c.end() == to,
            });
            if unchanged {
                return Vec::new();
            }
            vec![edit(TimelineEdit::ClipTrim {
                timeline: id,
                clip,
                edge,
                to_us: to,
            })]
        }
        Drag::Marker {
            id: mid,
            t,
            moved: true,
        } => match tl.marker(&mid) {
            Some(m) if m.t_us != t => {
                let mut m = m.clone();
                if let MarkerAction::Loop { end_us, .. } = &mut m.action {
                    *end_us = *end_us + (t - m.t_us);
                }
                m.t_us = t;
                vec![edit(TimelineEdit::MarkerSet {
                    timeline: id,
                    marker: m,
                })]
            }
            _ => Vec::new(),
        },
        Drag::Key { track, index, t, v } => {
            let Some(tr) = tl.track(&track) else {
                return Vec::new();
            };
            let mut keys = tr.keyframes.clone();
            if let Some(k) = keys.get_mut(index) {
                if k.t_us == t && (k.value - v).abs() < 1e-9 {
                    return Vec::new();
                }
                k.t_us = t;
                k.value = v;
            }
            vec![edit(TimelineEdit::KeyframesSet {
                timeline: id,
                track,
                keyframes: keys,
            })]
        }
        _ => Vec::new(),
    }
}

// ───────────────────────────── actions ─────────────────────────────

/// Split the selected clips (or the clips of the selected track) at the playhead.
pub fn split_at_playhead(tl: &Timeline, view: &View) -> Vec<CommandPayload> {
    let t = view.playhead;
    let mut out = Vec::new();
    for (ti, track) in tl.tracks.iter().enumerate() {
        if track.kind.is_event() || track.locked {
            continue;
        }
        if let Some(c) = track.clip_at(t) {
            let pick = if view.selection.is_empty() {
                view.selected_track.is_none_or(|s| s == ti)
            } else {
                view.selection.contains(&c.id)
            };
            if pick && t > c.start_us {
                out.push(edit(TimelineEdit::ClipSplit {
                    timeline: tl.id.clone(),
                    clip: c.id.clone(),
                    at_us: t,
                    new_id: ClipId::new(),
                }));
            }
        }
    }
    out
}

pub fn delete_selected(tl: &Timeline, view: &mut View, ripple: bool) -> Vec<CommandPayload> {
    if !view.selection.is_empty() {
        let ids: Vec<ClipId> = view.selection.iter().cloned().collect();
        view.selection.clear();
        return vec![edit(TimelineEdit::ClipsRemove {
            timeline: tl.id.clone(),
            ids,
            ripple,
        })];
    }
    if let Some(m) = view.selected_marker.take() {
        return vec![edit(TimelineEdit::MarkerRemove {
            timeline: tl.id.clone(),
            id: m,
        })];
    }
    Vec::new()
}

pub fn copy_selected(tl: &Timeline, view: &mut View) -> usize {
    let mut items: Vec<(usize, Clip)> = view
        .selection
        .iter()
        .filter_map(|id| {
            let (ti, ci) = tl.locate(id)?;
            Some((ti, tl.tracks[ti].clips[ci].clone()))
        })
        .collect();
    let (Some(top), Some(t0)) = (
        items.iter().map(|i| i.0).min(),
        items.iter().map(|i| i.1.start_us).min(),
    ) else {
        return 0;
    };
    for (ti, c) in &mut items {
        *ti -= top;
        c.start_us = c.start_us - t0;
    }
    view.clipboard = items;
    view.clipboard.len()
}

/// Paste at the playhead onto the selected track (or the topmost copied track index).
pub fn paste(tl: &Timeline, view: &mut View) -> Vec<CommandPayload> {
    if view.clipboard.is_empty() {
        return Vec::new();
    }
    let base = view.selected_track.unwrap_or(0);
    let mut items = Vec::new();
    let mut fresh = BTreeSet::new();
    for (off, c) in &view.clipboard {
        let Some(track) = tl.tracks.get(base + off) else {
            continue;
        };
        let mut c = c.clone();
        c.id = ClipId::new();
        c.start_us = c.start_us + view.playhead;
        fresh.insert(c.id.clone());
        items.push(ClipPlacement {
            track: track.id.clone(),
            clip: c,
        });
    }
    if items.is_empty() {
        return Vec::new();
    }
    view.selection = fresh;
    vec![edit(TimelineEdit::ClipsAdd {
        timeline: tl.id.clone(),
        items,
    })]
}

pub fn add_marker(tl: &Timeline, view: &View) -> CommandPayload {
    let n = tl.markers.len() + 1;
    edit(TimelineEdit::MarkerSet {
        timeline: tl.id.clone(),
        marker: Marker::new(view.playhead, &format!("M{n}"), MarkerAction::None),
    })
}

pub fn set_marker_action(tl: &Timeline, id: &MarkerId, action: &str) -> Option<CommandPayload> {
    let mut m = tl.marker(id)?.clone();
    m.action = match action {
        "hold" => MarkerAction::Hold,
        "stop" => MarkerAction::Stop,
        "loop" => MarkerAction::Loop {
            end_us: m.t_us + TimeUs::from_secs(4),
            times: None,
        },
        "jump" => {
            // Jump to the previous marker (editable in the inspector).
            let to = tl
                .markers
                .iter()
                .rev()
                .find(|x| x.t_us < m.t_us && x.id != m.id)
                .or_else(|| tl.markers.iter().find(|x| x.id != m.id))?;
            MarkerAction::Jump { to: to.id.clone() }
        }
        _ => MarkerAction::None,
    };
    Some(edit(TimelineEdit::MarkerSet {
        timeline: tl.id.clone(),
        marker: m,
    }))
}

pub fn add_track(tl: &Timeline, kind: TrackKind) -> CommandPayload {
    let base = match kind {
        TrackKind::Audio => "Audio",
        TrackKind::Media => "Video",
        TrackKind::Document => "Slides",
        TrackKind::Control => "Control",
        TrackKind::Automation => "Automation",
    };
    let n = tl.tracks.iter().filter(|t| t.kind == kind).count() + 1;
    let mut t = Track::new(kind, &format!("{base} {n}"));
    if kind == TrackKind::Automation {
        t.target = Some(AutomationTarget::BusGain {
            bus: "Master".into(),
        });
        t.keyframes = vec![Keyframe::new(TimeUs::ZERO, 0.0)];
    }
    edit(TimelineEdit::TrackAdd {
        timeline: tl.id.clone(),
        track: t,
        index: None,
    })
}

pub fn toggle_track(tl: &Timeline, index: usize, what: &str) -> Option<CommandPayload> {
    let mut t = tl.tracks.get(index)?.clone();
    match what {
        "mute" => t.mute = !t.mute,
        "lock" => t.locked = !t.locked,
        _ => return None,
    }
    t.clips.clear();
    t.keyframes.clear();
    Some(edit(TimelineEdit::TrackUpdate {
        timeline: tl.id.clone(),
        track: t,
    }))
}

/// Double click on an automation track adds a keyframe there.
pub fn add_keyframe_at(tl: &Timeline, view: &View, x: f64, y: f64) -> Option<CommandPayload> {
    let ti = view.vp.track_at(y)?;
    let tr = tl.tracks.get(ti)?;
    if tr.kind != TrackKind::Automation || tr.locked {
        return None;
    }
    let t = view.snap_t(tl, view.vp.t_of(x).clamp_non_negative(), &[]);
    let v = y_value(&view.vp, view.vp.track_y(ti), value_range(tr), y);
    let mut keys = tr.keyframes.clone();
    keys.retain(|k| k.t_us != t);
    let at = keys.partition_point(|k| k.t_us < t);
    keys.insert(at, Keyframe::new(t, v));
    Some(edit(TimelineEdit::KeyframesSet {
        timeline: tl.id.clone(),
        track: tr.id.clone(),
        keyframes: keys,
    }))
}

/// Drop a library asset at `(x, y)`: a clip on the track under the cursor (or the first
/// track of the matching kind).
pub fn drop_asset(
    tl: &Timeline,
    lib: &Library,
    view: &View,
    asset: &str,
    x: f64,
    y: f64,
) -> Result<CommandPayload, String> {
    let a = lib
        .assets
        .iter()
        .find(|a| a.id.as_str() == asset)
        .ok_or_else(|| format!("asset {asset} not found"))?;
    let kind = match a.kind {
        AssetKind::Audio => TrackKind::Audio,
        AssetKind::Video | AssetKind::Image => TrackKind::Media,
        AssetKind::Pdf | AssetKind::Pptx => TrackKind::Document,
        _ => return Err("this file type cannot be placed on a timeline".into()),
    };
    let under = view
        .vp
        .track_at(y)
        .and_then(|i| tl.tracks.get(i))
        .filter(|t| t.kind == kind);
    let track = under
        .or_else(|| tl.tracks.iter().find(|t| t.kind == kind))
        .ok_or_else(|| format!("add a {kind:?} track first"))?;
    let len = match kind {
        TrackKind::Document => TimeUs::ZERO,
        _ => a
            .probe
            .duration_us
            .unwrap_or(TimeUs::from_secs(if a.kind == AssetKind::Image {
                5
            } else {
                10
            })),
    };
    let start = view.snap_t(tl, view.vp.t_of(x).clamp_non_negative(), &[]);
    let mut clip = Clip::new(start, len).with_asset(a.id.clone());
    clip.name = a.display_name().to_owned();
    if kind == TrackKind::Document {
        clip.page = Some(1);
    }
    Ok(edit(TimelineEdit::ClipsAdd {
        timeline: tl.id.clone(),
        items: vec![ClipPlacement {
            track: track.id.clone(),
            clip,
        }],
    }))
}

/// TL-06: a `timeline` cue at the end of the active Cue List.
pub fn add_to_cue_list(doc: &Document, tl: &Timeline) -> Result<CommandPayload, String> {
    let seq = crate::cue_lists::current(doc).ok_or("no Cue List")?;
    let last = seq.children.iter().rev().find(|c| !c.number.is_empty());
    let number = number_between(last.map(|c| c.number.as_str()), None);
    let cue = Cue::new(kinds::TIMELINE, &tl.name)
        .with_number(&number)
        .with_params(serde_json::json!({ "timeline": tl.id.as_str() }));
    Ok(CommandPayload::CueInsert {
        sequence: seq.id.clone(),
        parent: None,
        index: None,
        cue,
    })
}

/// Zoom so that the whole timeline fits the width.
pub fn zoom_to_fit(tl: &Timeline, vp: &mut Viewport) {
    let len = tl.length().max(TimeUs::from_secs(10)).as_secs_f64();
    vp.px_per_sec = ((vp.width - 40.0).max(100.0) / len).clamp(0.01, 2_000.0);
    vp.origin_us = 0.0;
}

// ───────────────────────────── draw list ─────────────────────────────

/// Primitive kinds understood by the C++ painter.
pub mod kind {
    /// Filled rectangle.
    pub const RECT: u8 = 0;
    /// Filled rounded rectangle (clip body).
    pub const CLIP: u8 = 1;
    /// 1-px outline (`flags & 1` = 2 px).
    pub const FRAME: u8 = 2;
    /// Line from (x, y) to (x + w, y + h).
    pub const LINE: u8 = 3;
    /// Text in the box (x, y, w, h), left aligned, vertically centred, elided.
    pub const TEXT: u8 = 4;
    /// Diamond centred at (x, y), size w.
    pub const DIAMOND: u8 = 5;
    /// Dashed outline (marquee).
    pub const DASHED: u8 = 6;
    /// Triangle pointing down, top-left (x, y), size w × h (playhead / marker head).
    pub const HEAD: u8 = 7;
}

pub mod flag {
    pub const SELECTED: u32 = 1;
    pub const MUTED: u32 = 2;
    pub const BOLD: u32 = 4;
    pub const SMALL: u32 = 8;
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawItem {
    pub kind: u8,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// 0xAARRGGBB
    pub color: u32,
    pub flags: u32,
    pub text: String,
}

const fn argb(rgb: u32, a: u8) -> u32 {
    ((a as u32) << 24) | (rgb & 0x00ff_ffff)
}

/// Palette (matches `qml/theme/tokens.json`, dark theme).
mod col {
    pub const BG: u32 = 0xff12_1419;
    pub const PANEL: u32 = 0xff19_1c22;
    pub const ROW_ALT: u32 = 0xff16_191f;
    pub const BORDER: u32 = 0xff2a_2e38;
    pub const TEXT: u32 = 0xffe7_e9ee;
    pub const TEXT_DIM: u32 = 0xffa3_a9b6;
    pub const FAINT: u32 = 0xff6e_7584;
    pub const ACCENT: u32 = 0xff4d_8dff;
    pub const WARNING: u32 = 0xffe3_a53a;
    pub const ERROR: u32 = 0xffec_5257;
    pub const OK: u32 = 0xff34_b36b;
    pub const AUDIO: u32 = 0xff2f_7d5b;
    pub const MEDIA: u32 = 0xff3b_5fa8;
    pub const DOCUMENT: u32 = 0xff8a_5bb5;
    pub const CONTROL: u32 = 0xffb0_7a2a;
    pub const AUTO: u32 = 0xff4d_8dff;
}

fn track_color(k: TrackKind) -> u32 {
    match k {
        TrackKind::Audio => col::AUDIO,
        TrackKind::Media => col::MEDIA,
        TrackKind::Document => col::DOCUMENT,
        TrackKind::Control => col::CONTROL,
        TrackKind::Automation => col::AUTO,
    }
}

fn parse_color(s: &str) -> Option<u32> {
    let h = s.strip_prefix('#')?;
    match h.len() {
        6 => u32::from_str_radix(h, 16).ok().map(|v| 0xff00_0000 | v),
        8 => u32::from_str_radix(h, 16)
            .ok()
            .map(|v| ((v & 0xff) << 24) | (v >> 8)),
        _ => None,
    }
}

struct Out(Vec<DrawItem>);

impl Out {
    #[allow(clippy::too_many_arguments)]
    fn push(&mut self, kind: u8, x: f64, y: f64, w: f64, h: f64, color: u32, flags: u32) {
        self.0.push(DrawItem {
            kind,
            x,
            y,
            w,
            h,
            color,
            flags,
            text: String::new(),
        });
    }
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: f64, y: f64, w: f64, h: f64, color: u32, flags: u32, s: String) {
        if w > 8.0 && !s.is_empty() {
            self.0.push(DrawItem {
                kind: kind::TEXT,
                x,
                y,
                w,
                h,
                color,
                flags,
                text: s,
            });
        }
    }
}

fn clip_label(c: &Clip, track: &Track, lib: &Library) -> String {
    if !c.name.is_empty() {
        return c.name.clone();
    }
    match track.kind {
        TrackKind::Document => match (c.asset.as_ref().and_then(|a| lib.get(a)), c.page) {
            (Some(a), Some(p)) => format!("{} · {p}", a.display_name()),
            (Some(a), None) => a.display_name().to_owned(),
            (None, Some(p)) => format!("▸ {p}"),
            (None, None) => "▸".into(),
        },
        TrackKind::Control => format!("⇢ {}", c.messages.len()),
        _ => c
            .asset
            .as_ref()
            .and_then(|a| lib.get(a))
            .map_or_else(|| "?".into(), |a| a.display_name().to_owned()),
    }
}

/// Preview position of a clip while it is dragged: `(track index, start, end)`.
fn preview(view: &View, ti: usize, c: &Clip) -> Option<(usize, TimeUs, TimeUs)> {
    match &view.drag {
        Some(Drag::Move {
            items, dt, dtrack, ..
        }) if items.iter().any(|i| i.0 == c.id) => Some((
            (ti as i64 + dtrack).max(0) as usize,
            c.start_us + *dt,
            c.end() + *dt,
        )),
        Some(Drag::Trim { clip, edge, to }) if clip == &c.id => Some(match edge {
            Edge::Start => (ti, (*to).min(c.end() - TimeUs(1_000)), c.end()),
            Edge::End => (ti, c.start_us, (*to).max(c.start_us + TimeUs(1_000))),
        }),
        _ => None,
    }
}

/// Everything the canvas paints, top to bottom (TL-07: bounded by the viewport).
pub fn draw_list(tl: &Timeline, lib: &Library, view: &View) -> Vec<DrawItem> {
    let vp = &view.vp;
    let mut out = Out(Vec::with_capacity(512));
    let (t0, t1) = vp.visible_time();
    let top = vp.tracks_top();
    let visible = vp.visible_tracks(tl.tracks.len());

    // Track rows.
    out.push(kind::RECT, 0.0, top, vp.width, vp.height - top, col::BG, 0);
    for i in visible.clone() {
        let y = vp.track_y(i);
        let tr = &tl.tracks[i];
        let bg = if view.selected_track == Some(i) {
            0xff1b_2232
        } else if i % 2 == 1 {
            col::ROW_ALT
        } else {
            col::BG
        };
        out.push(kind::RECT, 0.0, y, vp.width, vp.track_h, bg, 0);
        out.push(
            kind::LINE,
            0.0,
            y + vp.track_h - 0.5,
            vp.width,
            0.0,
            col::BORDER,
            0,
        );
        let muted = if tr.mute { flag::MUTED } else { 0 };
        if tr.kind == TrackKind::Automation {
            draw_automation(&mut out, tl, view, i, muted);
            continue;
        }
        draw_clips(&mut out, tl, lib, view, i, t0, t1, muted);
    }
    // Clips dragged onto other tracks are drawn on top of all rows.
    if let Some(Drag::Move { items, dtrack, .. }) = &view.drag {
        if *dtrack != 0 {
            for (id, ti, _, _) in items {
                if let Some((_, c)) = tl.clip(id) {
                    if let Some((pti, s, e)) = preview(view, *ti, c) {
                        let y = vp.track_y(pti);
                        let (x0, x1) = (vp.x_of(s), vp.x_of(e).max(vp.x_of(s) + 8.0));
                        let colr = argb(track_color(tl.tracks[*ti].kind), 0xc0);
                        out.push(
                            kind::CLIP,
                            x0,
                            y + 3.0,
                            x1 - x0,
                            vp.track_h - 6.0,
                            colr,
                            flag::SELECTED,
                        );
                    }
                }
            }
        }
    }

    // Marker lines through the tracks, marker lane, ruler.
    for m in &tl.markers {
        let x = vp.x_of(m.t_us);
        if let MarkerAction::Loop { end_us, .. } = m.action {
            let xe = vp.x_of(end_us);
            if xe >= 0.0 && x <= vp.width {
                out.push(
                    kind::RECT,
                    x,
                    top,
                    xe - x,
                    vp.height - top,
                    argb(col::ACCENT, 0x14),
                    0,
                );
            }
        }
        if (-2.0..=vp.width + 2.0).contains(&x) {
            out.push(
                kind::LINE,
                x,
                top,
                0.0,
                vp.height - top,
                marker_color(m, 0x70),
                0,
            );
        }
    }
    out.push(kind::RECT, 0.0, RULER_H, vp.width, MARKER_H, col::PANEL, 0);
    out.push(kind::LINE, 0.0, top - 0.5, vp.width, 0.0, col::BORDER, 0);
    for m in &tl.markers {
        let mt = match &view.drag {
            Some(Drag::Marker { id, t, .. }) if id == &m.id => *t,
            _ => m.t_us,
        };
        let x = vp.x_of(mt);
        if let MarkerAction::Loop { end_us, .. } = m.action {
            let xe = vp.x_of(end_us + (mt - m.t_us));
            if xe >= 0.0 && x <= vp.width {
                out.push(
                    kind::RECT,
                    x,
                    RULER_H + 4.0,
                    xe - x,
                    MARKER_H - 8.0,
                    argb(col::ACCENT, 0x40),
                    0,
                );
            }
        }
        if !(-200.0..=vp.width + 2.0).contains(&x) {
            continue;
        }
        let sel = view.selected_marker.as_ref() == Some(&m.id);
        let c = marker_color(m, 0xff);
        out.push(
            kind::HEAD,
            x - 5.0,
            RULER_H + 2.0,
            10.0,
            8.0,
            c,
            if sel { flag::SELECTED } else { 0 },
        );
        let sym = match m.action {
            MarkerAction::Hold => "⏸ ",
            MarkerAction::Stop => "■ ",
            MarkerAction::Jump { .. } => "↷ ",
            MarkerAction::Loop { .. } => "⟲ ",
            MarkerAction::None => "",
        };
        out.text(
            x + 7.0,
            RULER_H,
            160.0,
            MARKER_H,
            if sel { col::TEXT } else { col::TEXT_DIM },
            flag::SMALL | if sel { flag::BOLD } else { 0 },
            format!("{sym}{}", m.name),
        );
    }

    out.push(kind::RECT, 0.0, 0.0, vp.width, RULER_H, col::PANEL, 0);
    out.push(
        kind::LINE,
        0.0,
        RULER_H - 0.5,
        vp.width,
        0.0,
        col::BORDER,
        0,
    );
    let len_x = vp.x_of(tl.length());
    if len_x < vp.width {
        out.push(
            kind::RECT,
            len_x.max(0.0),
            0.0,
            vp.width - len_x.max(0.0),
            RULER_H,
            0xff15_171c,
            0,
        );
    }
    for tick in ruler_ticks(t0, t1, vp.px_per_sec, view.mode, tl.fps) {
        let x = vp.x_of(tick.t).round() + 0.5;
        let h = if tick.major { 10.0 } else { 5.0 };
        out.push(
            kind::LINE,
            x,
            RULER_H - h,
            0.0,
            h,
            if tick.major {
                col::TEXT_DIM
            } else {
                col::FAINT
            },
            0,
        );
        if let Some(l) = tick.label {
            out.text(
                x + 3.0,
                1.0,
                100.0,
                RULER_H - 11.0,
                col::TEXT_DIM,
                flag::SMALL,
                l,
            );
        }
    }

    // Marquee.
    if let Some(Drag::Marquee { x0, y0, x1, y1, .. }) = &view.drag {
        out.push(
            kind::DASHED,
            x0.min(*x1),
            y0.min(*y1),
            (x1 - x0).abs(),
            (y1 - y0).abs(),
            col::ACCENT,
            0,
        );
    }
    // Playhead.
    let px = vp.x_of(view.playhead);
    if (-6.0..=vp.width + 6.0).contains(&px) {
        let c = if view.playing {
            col::ERROR
        } else {
            col::WARNING
        };
        out.push(kind::LINE, px.round() + 0.5, 0.0, 0.0, vp.height, c, 0);
        out.push(kind::HEAD, px - 6.0, 0.0, 12.0, 9.0, c, 0);
    }
    out.0
}

fn marker_color(m: &Marker, alpha: u8) -> u32 {
    let base = m
        .color
        .as_deref()
        .and_then(parse_color)
        .unwrap_or(match m.action {
            MarkerAction::Hold => col::WARNING,
            MarkerAction::Stop => col::ERROR,
            MarkerAction::Jump { .. } | MarkerAction::Loop { .. } => col::ACCENT,
            MarkerAction::None => col::OK,
        });
    argb(base, alpha)
}

#[allow(clippy::too_many_arguments)]
fn draw_clips(
    out: &mut Out,
    tl: &Timeline,
    lib: &Library,
    view: &View,
    ti: usize,
    t0: TimeUs,
    t1: TimeUs,
    muted: u32,
) {
    let vp = &view.vp;
    let tr = &tl.tracks[ti];
    let y = vp.track_y(ti) + 3.0;
    let h = vp.track_h - 6.0;
    let base = track_color(tr.kind);
    let event = tr.kind.is_event();
    let pad = TimeUs((10.0 * vp.us_per_px()) as i64);
    let mut dense: Option<(f64, f64)> = None;
    let flush = |out: &mut Out, d: &mut Option<(f64, f64)>| {
        if let Some((a, b)) = d.take() {
            out.push(
                kind::RECT,
                a,
                y + h * 0.25,
                (b - a).max(1.0),
                h * 0.5,
                argb(base, 0xb0),
                muted,
            );
        }
    };
    for c in &tr.clips[tr.range(t0 - pad, t1)] {
        let (mut s, mut e) = (c.start_us, c.end());
        let mut moved_away = false;
        if let Some((pti, ps, pe)) = preview(view, ti, c) {
            if pti != ti {
                moved_away = true;
            }
            s = ps;
            e = pe;
        }
        let x0 = vp.x_of(s);
        let mut x1 = vp.x_of(e);
        if event {
            x1 = x1.max(x0 + 10.0);
        }
        if x1 - x0 < DENSE_PX && !view.selection.contains(&c.id) {
            match &mut dense {
                Some((_, b)) if x0 - *b < 2.0 => *b = b.max(x1),
                _ => {
                    flush(out, &mut dense);
                    dense = Some((x0, x1));
                }
            }
            continue;
        }
        flush(out, &mut dense);
        let selected = view.selection.contains(&c.id);
        let mut colr = c.color.as_deref().and_then(parse_color).unwrap_or(base);
        if moved_away {
            colr = argb(colr, 0x50);
        }
        let flags = muted | if selected { flag::SELECTED } else { 0 };
        let w = x1 - x0;
        out.push(kind::CLIP, x0, y, w, h, colr, flags);
        if selected {
            out.push(kind::FRAME, x0, y, w, h, col::TEXT, 1);
        }
        if !event && w > 12.0 {
            // Fade handles (TL-01).
            let fi = vp.x_of(s + c.fade_in_us) - x0;
            if fi > 1.0 {
                out.push(kind::LINE, x0, y + h, fi, -h, argb(0xffffff, 0x90), 0);
            }
            let fo = x1 - vp.x_of(e - c.fade_out_us);
            if fo > 1.0 {
                out.push(kind::LINE, x1 - fo, y, fo, h, argb(0xffffff, 0x90), 0);
            }
            if !c.envelope.is_empty() && w > 30.0 {
                draw_envelope(out, vp, c, s, x0, x1, y, h);
            }
        }
        if w > 48.0 {
            let x_text = x0.max(0.0) + 5.0;
            out.text(
                x_text,
                y,
                (x1.min(vp.width) - x_text - 4.0).max(0.0),
                h.min(20.0),
                col::TEXT,
                flag::SMALL,
                clip_label(c, tr, lib),
            );
        }
    }
    flush(out, &mut dense);
}

#[allow(clippy::too_many_arguments)]
fn draw_envelope(
    out: &mut Out,
    vp: &Viewport,
    c: &Clip,
    s: TimeUs,
    x0: f64,
    x1: f64,
    y: f64,
    h: f64,
) {
    let range = (-60.0, 6.0);
    let to_y = |db: f64| y + (1.0 - ((db - range.0) / (range.1 - range.0)).clamp(0.0, 1.0)) * h;
    let a = x0.max(0.0);
    let b = x1.min(vp.width);
    let mut prev: Option<(f64, f64)> = None;
    let mut x = a;
    while x <= b {
        let t = vp.t_of(x) - s;
        let v = evaluate(&c.envelope, t).unwrap_or(0.0);
        let py = to_y(v);
        if let Some((qx, qy)) = prev {
            out.push(kind::LINE, qx, qy, x - qx, py - qy, argb(0xffd27f, 0xd0), 0);
        }
        prev = Some((x, py));
        x += 4.0;
    }
}

fn draw_automation(out: &mut Out, tl: &Timeline, view: &View, ti: usize, muted: u32) {
    let vp = &view.vp;
    let tr = &tl.tracks[ti];
    let row = vp.track_y(ti);
    let range = value_range(tr);
    let mut keys = tr.keyframes.clone();
    if let Some(Drag::Key { track, index, t, v }) = &view.drag {
        if track == &tr.id {
            if let Some(k) = keys.get_mut(*index) {
                k.t_us = *t;
                k.value = *v;
            }
        }
    }
    if keys.is_empty() {
        return;
    }
    let c = if muted != 0 { col::FAINT } else { col::AUTO };
    // Curve sampled every 3 px (TL-02 interpolation shown as evaluated).
    let mut prev: Option<(f64, f64)> = None;
    let mut x = 0.0;
    while x <= vp.width {
        let v = evaluate(&keys, vp.t_of(x)).unwrap_or(0.0);
        let y = value_y(vp, row, range, v);
        if let Some((px, py)) = prev {
            out.push(kind::LINE, px, py, x - px, y - py, c, 0);
        }
        prev = Some((x, y));
        x += 3.0;
    }
    for k in &keys {
        let x = vp.x_of(k.t_us);
        if (-6.0..=vp.width + 6.0).contains(&x) {
            out.push(
                kind::DIAMOND,
                x,
                value_y(vp, row, range, k.value),
                9.0,
                9.0,
                col::TEXT,
                0,
            );
        }
    }
}

// ───────────────────────────── info for QML ─────────────────────────────

fn track_kind_name(k: TrackKind) -> &'static str {
    match k {
        TrackKind::Audio => "audio",
        TrackKind::Media => "media",
        TrackKind::Document => "document",
        TrackKind::Control => "control",
        TrackKind::Automation => "automation",
    }
}

fn action_name(a: &MarkerAction) -> &'static str {
    match a {
        MarkerAction::None => "none",
        MarkerAction::Hold => "hold",
        MarkerAction::Jump { .. } => "jump",
        MarkerAction::Loop { .. } => "loop",
        MarkerAction::Stop => "stop",
    }
}

/// JSON for the QML side: timelines, tracks (headers), the selection (inspector strip).
pub fn info_json(doc: &Document, view: &View) -> serde_json::Value {
    use serde_json::json;
    let timelines: Vec<_> = doc
        .timelines
        .iter()
        .map(|t| json!({ "id": t.id.as_str(), "name": t.name }))
        .collect();
    let Some(tl) = view.timeline.as_ref().and_then(|id| doc.timeline_by_id(id)) else {
        return json!({ "timelines": timelines, "id": "" });
    };
    let tracks: Vec<_> = tl
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            json!({ "id": t.id.as_str(), "name": t.name, "kind": track_kind_name(t.kind),
                    "mute": t.mute, "locked": t.locked, "clips": t.clips.len(),
                    "selected": view.selected_track == Some(i) })
        })
        .collect();
    let clip = (view.selection.len() == 1)
        .then(|| view.selection.iter().next())
        .flatten()
        .and_then(|id| tl.clip(id))
        .map(|(t, c)| {
            json!({ "id": c.id.as_str(), "track": track_kind_name(t.kind),
                    "label": clip_label(c, t, &doc.library),
                    "start": format_time(c.start_us, view.mode, tl.fps),
                    "duration": format_time(c.duration_us, view.mode, tl.fps),
                    "start_us": c.start_us.0, "duration_us": c.duration_us.0,
                    "gain_db": c.gain_db, "fade_in_us": c.fade_in_us.0, "fade_out_us": c.fade_out_us.0,
                    "page": c.page, "name": c.name })
        });
    let marker = view
        .selected_marker
        .as_ref()
        .and_then(|m| tl.marker(m))
        .map(|m| {
            json!({ "id": m.id.as_str(), "name": m.name, "action": action_name(&m.action),
                    "at": format_time(m.t_us, view.mode, tl.fps) })
        });
    json!({
        "timelines": timelines,
        "id": tl.id.as_str(),
        "name": tl.name,
        "fps": tl.fps,
        "looping": tl.looping,
        "length_us": tl.length().0,
        "length": format_time(tl.length(), view.mode, tl.fps),
        "clipCount": tl.clip_count(),
        "tracks": tracks,
        "selectionCount": view.selection.len(),
        "clip": clip,
        "marker": marker,
        "trackH": view.vp.track_h,
        "top": view.vp.tracks_top(),
        "contentHeight": tl.tracks.len() as f64 * view.vp.track_h,
        "contentWidth": view.vp.x_of(tl.length()) + view.vp.origin_us / 1e6 * view.vp.px_per_sec,
    })
}

/// Apply a small inspector patch to the selected clip (`name`, `gain_db`, `fade_in_us`,
/// `fade_out_us`, `page`).
pub fn clip_patch(tl: &Timeline, id: &ClipId, patch: &serde_json::Value) -> Option<CommandPayload> {
    let (_, c) = tl.clip(id)?;
    let mut c = c.clone();
    if let Some(v) = patch.get("name").and_then(|v| v.as_str()) {
        c.name = v.to_owned();
    }
    if let Some(v) = patch.get("gain_db").and_then(|v| v.as_f64()) {
        c.gain_db = v as f32;
    }
    if let Some(v) = patch.get("fade_in_us").and_then(|v| v.as_i64()) {
        c.fade_in_us = TimeUs(v.clamp(0, c.duration_us.0));
    }
    if let Some(v) = patch.get("fade_out_us").and_then(|v| v.as_i64()) {
        c.fade_out_us = TimeUs(v.clamp(0, c.duration_us.0));
    }
    if let Some(v) = patch.get("page").and_then(|v| v.as_u64()) {
        c.page = Some(v.max(1) as u32);
    }
    Some(edit(TimelineEdit::ClipUpdate {
        timeline: tl.id.clone(),
        clip: c,
    }))
}

pub fn marker_rename(tl: &Timeline, id: &MarkerId, name: &str) -> Option<CommandPayload> {
    let mut m = tl.marker(id)?.clone();
    m.name = name.to_owned();
    Some(edit(TimelineEdit::MarkerSet {
        timeline: tl.id.clone(),
        marker: m,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn s(x: f64) -> TimeUs {
        TimeUs((x * 1e6).round() as i64)
    }

    #[test]
    fn tl_04_time_formats() {
        let t = s(83.52);
        assert_eq!(format_time(t, TimeMode::Clock, 25), "01:23.520");
        assert_eq!(format_time(t, TimeMode::Seconds, 25), "83.520 s");
        assert_eq!(format_time(t, TimeMode::Frames, 25), "00:01:23:13");
        assert_eq!(format_time(s(3723.0), TimeMode::Frames, 30), "01:02:03:00");
        assert_eq!(
            format_time(TimeUs(-1_500_000), TimeMode::Seconds, 30),
            "-1.500 s"
        );
    }

    #[test]
    fn tl_04_ruler_ticks_adapt_to_zoom() {
        // 40 px/s: majors every 5 s (200 px ≥ 90), minors every 1 s.
        let t = ruler_ticks(s(0.0), s(20.0), 40.0, TimeMode::Clock, 30);
        let majors: Vec<_> = t.iter().filter(|t| t.major).map(|t| t.t).collect();
        assert_eq!(majors, [s(0.0), s(5.0), s(10.0), s(15.0)]);
        assert_eq!(t.len(), 20);
        assert_eq!(t[1].label, None);
        assert_eq!(t[5].label.as_deref(), Some("00:05"));
        // 2000 px/s: millisecond labels.
        let t = ruler_ticks(s(1.0), s(1.2), 2000.0, TimeMode::Clock, 30);
        assert!(
            t.iter().any(|t| t.label.as_deref() == Some("00:01.050")),
            "{t:?}"
        );
        // Frames mode at high zoom: one tick per frame.
        let t = ruler_ticks(s(0.0), s(1.0), 600.0, TimeMode::Frames, 25);
        assert_eq!(t.len(), 25);
        assert_eq!(t[0].label.as_deref(), Some("00:00:00:00"));
        // Zoomed far out: still bounded.
        assert!(ruler_ticks(s(0.0), s(36_000.0), 0.02, TimeMode::Seconds, 30).len() < 200);
    }

    fn big(tracks: usize, clips: usize) -> Timeline {
        let mut tl = Timeline::new("Stress");
        for ti in 0..tracks {
            let mut t = Track::new(
                if ti % 2 == 0 {
                    TrackKind::Audio
                } else {
                    TrackKind::Media
                },
                &format!("T{ti}"),
            );
            for ci in 0..clips {
                let start = TimeUs((ci as i64) * 3_000_000 + (ti as i64 % 7) * 100_000);
                t.clips.push(
                    Clip::new(start, s(2.5)).with_asset(sd_model::ids::AssetId::from_raw("a")),
                );
            }
            tl.tracks.push(t);
        }
        tl
    }

    fn view(width: f64, height: f64, px_per_sec: f64, origin: f64) -> View {
        let mut v = View::new();
        v.timeline = None;
        v.vp = Viewport {
            origin_us: origin,
            px_per_sec,
            scroll_y: 0.0,
            track_h: 40.0,
            width,
            height,
        };
        v
    }

    #[test]
    fn tl_07_draw_list_is_bounded_by_the_viewport_for_100x1000() {
        let tl = big(100, 1000);
        assert_eq!(tl.clip_count(), 100_000);
        let lib = Library::default();
        // Fully zoomed out: 3000 s in 1600 px — clips are ~1.3 px wide → dense blocks.
        let mut v = view(1600.0, 900.0, 1600.0 / 3000.0, 0.0);
        let items = draw_list(&tl, &lib, &v);
        let rows = v.vp.visible_tracks(100).len();
        assert!(rows <= 23, "{rows}");
        assert!(
            items.len() < rows * 1600 / 3 + 600,
            "draw list must not grow with the clip count: {}",
            items.len()
        );
        // Typical editing zoom, scrolled to the middle, rows 50..: only visible clips.
        v.vp.px_per_sec = 50.0;
        v.vp.origin_us = 1_500_000_000.0;
        v.vp.scroll_y = 50.0 * 40.0;
        let items = draw_list(&tl, &lib, &v);
        let clips = items.iter().filter(|i| i.kind == kind::CLIP).count();
        // 1600 px / 50 px/s = 32 s → ≈ 11 clips per visible track.
        assert!((rows * 10..=rows * 13).contains(&clips), "{clips}");
    }

    /// TL-07 measurement: draw-list build time for a 100 × 1000 timeline while "scrolling"
    /// and "zooming" (60 frames each). Printed with `--nocapture`; the assertion is generous
    /// because tests run unoptimised — the release number is in the crate README.
    #[test]
    fn tl_07_draw_list_build_time_for_100x1000() {
        let tl = big(100, 1000);
        let lib = Library::default();
        let mut v = view(1600.0, 900.0, 50.0, 0.0);
        let mut worst = 0.0f64;
        let start = Instant::now();
        for f in 0..60 {
            v.vp.origin_us = f as f64 * 25_000_000.0;
            v.vp.scroll_y = (f as f64 * 60.0) % 3000.0;
            let t = Instant::now();
            let items = draw_list(&tl, &lib, &v);
            worst = worst.max(t.elapsed().as_secs_f64() * 1e3);
            assert!(!items.is_empty());
        }
        for f in 0..60 {
            v.vp.px_per_sec = 200.0 * 0.9f64.powi(f);
            let t = Instant::now();
            let _ = draw_list(&tl, &lib, &v);
            worst = worst.max(t.elapsed().as_secs_f64() * 1e3);
        }
        let avg = start.elapsed().as_secs_f64() * 1e3 / 120.0;
        println!("TL-07 draw_list 100x1000: avg {avg:.3} ms, worst {worst:.3} ms per frame");
        assert!(worst < 50.0, "worst {worst:.2} ms");
    }

    fn small() -> (Timeline, View) {
        let mut tl = Timeline::new("T");
        let mut a = Track::new(TrackKind::Audio, "A");
        let mut c1 = Clip::new(s(1.0), s(2.0)).with_asset(sd_model::ids::AssetId::from_raw("a"));
        c1.id = ClipId::from_raw("c1");
        let mut c2 = Clip::new(s(4.0), s(2.0)).with_asset(sd_model::ids::AssetId::from_raw("a"));
        c2.id = ClipId::from_raw("c2");
        a.clips = vec![c1, c2];
        let b = Track::new(TrackKind::Audio, "B");
        let mut auto = Track::new(TrackKind::Automation, "Auto");
        auto.target = Some(AutomationTarget::LayerOpacity {
            screen: None,
            layer: 1,
        });
        auto.keyframes = vec![Keyframe::new(s(0.0), 0.0), Keyframe::new(s(2.0), 1.0)];
        tl.tracks = vec![a, b, auto];
        tl.markers
            .push(Marker::new(s(8.0), "M", MarkerAction::Hold));
        let mut v = view(1000.0, 400.0, 100.0, 0.0);
        v.timeline = Some(tl.id.clone());
        (tl, v)
    }

    fn row_y(v: &View, i: usize) -> f64 {
        v.vp.track_y(i) + v.vp.track_h / 2.0
    }

    #[test]
    fn tl_04_hit_test_edges_bodies_markers_keys() {
        let (tl, v) = small();
        let y = row_y(&v, 0);
        assert_eq!(hit_test(&tl, &v, 5.0, 5.0), Hit::Ruler);
        assert_eq!(
            hit_test(&tl, &v, 800.0, RULER_H + 5.0),
            Hit::Marker(tl.markers[0].id.clone())
        );
        assert_eq!(
            hit_test(&tl, &v, 101.0, y),
            Hit::Clip {
                track: 0,
                clip: ClipId::from_raw("c1"),
                edge: Some(Edge::Start)
            }
        );
        assert_eq!(
            hit_test(&tl, &v, 299.0, y),
            Hit::Clip {
                track: 0,
                clip: ClipId::from_raw("c1"),
                edge: Some(Edge::End)
            }
        );
        assert_eq!(
            hit_test(&tl, &v, 200.0, y),
            Hit::Clip {
                track: 0,
                clip: ClipId::from_raw("c1"),
                edge: None
            }
        );
        assert_eq!(hit_test(&tl, &v, 350.0, y), Hit::Track(0));
        // Keyframe at (2 s, value 1.0) = top of the automation row.
        let ky = v.vp.track_y(2) + 6.0;
        assert_eq!(
            hit_test(&tl, &v, 200.0, ky),
            Hit::Keyframe { track: 2, index: 1 }
        );
    }

    #[test]
    fn tl_04_drag_move_snaps_and_produces_one_command_for_the_selection() {
        let (tl, mut v) = small();
        let y = row_y(&v, 0);
        // Select both clips (shift adds), then drag c1 by +1.02 s and one track down.
        press(&tl, &mut v, 200.0, y, Mods::default());
        press(
            &tl,
            &mut v,
            500.0,
            y,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
        assert_eq!(v.selection.len(), 2);
        press(&tl, &mut v, 200.0, y, Mods::default());
        let y1 = row_y(&v, 1);
        drag_to(&tl, &mut v, 302.0, y1);
        let cmds = release(&tl, &mut v);
        let [CommandPayload::TimelineEdit(TimelineEdit::ClipsMove { moves, .. })] = cmds.as_slice()
        else {
            panic!("{cmds:?}");
        };
        assert_eq!(moves.len(), 2);
        let tb = tl.tracks[1].id.clone();
        assert!(moves.iter().all(|m| m.track == tb), "moved down one track");
        let c1 = moves.iter().find(|m| m.clip.as_str() == "c1").unwrap();
        // +1.02 s raw; snapping is on: the grid at 100 px/s is 0.1 s → 2.0 s.
        assert_eq!(c1.start_us, s(2.0));
        let c2 = moves.iter().find(|m| m.clip.as_str() == "c2").unwrap();
        assert_eq!(c2.start_us, s(5.0), "same delta for the whole selection");
    }

    #[test]
    fn tl_04_trim_marquee_marker_and_keyframe_gestures() {
        let (tl, mut v) = small();
        let y = row_y(&v, 0);
        press(&tl, &mut v, 299.0, y, Mods::default());
        drag_to(&tl, &mut v, 352.0, y);
        let cmds = release(&tl, &mut v);
        assert!(
            matches!(
                cmds.as_slice(),
                [CommandPayload::TimelineEdit(TimelineEdit::ClipTrim { edge: Edge::End, to_us, .. })] if *to_us == s(3.5)
            ),
            "{cmds:?}"
        );
        // Marquee over both clips of track A.
        press(&tl, &mut v, 50.0, y, Mods::default());
        drag_to(&tl, &mut v, 450.0, y + 5.0);
        assert_eq!(v.selection.len(), 2);
        assert!(release(&tl, &mut v).is_empty());
        // Marker drag.
        press(&tl, &mut v, 800.0, RULER_H + 5.0, Mods::default());
        drag_to(&tl, &mut v, 700.0, RULER_H + 5.0);
        let cmds = release(&tl, &mut v);
        assert!(matches!(
            cmds.as_slice(),
            [CommandPayload::TimelineEdit(TimelineEdit::MarkerSet { marker, .. })] if marker.t_us == s(7.0)
        ));
        // Keyframe drag down to 0.5.
        let row = v.vp.track_y(2);
        press(&tl, &mut v, 200.0, row + 6.0, Mods::default());
        let mid = row + v.vp.track_h / 2.0;
        drag_to(&tl, &mut v, 200.0, mid);
        let cmds = release(&tl, &mut v);
        let [CommandPayload::TimelineEdit(TimelineEdit::KeyframesSet { keyframes, .. })] =
            cmds.as_slice()
        else {
            panic!("{cmds:?}");
        };
        assert!((keyframes[1].value - 0.5).abs() < 0.01);
        // Scrubbing the ruler seeks.
        let cmds = press(&tl, &mut v, 450.0, 5.0, Mods::default());
        assert!(matches!(
            cmds.as_slice(),
            [CommandPayload::TimelineRuntime(TimelineRuntime::Seek { position_us, .. })] if *position_us == s(4.5)
        ));
    }

    #[test]
    fn tl_04_split_copy_paste_and_delete() {
        let (tl, mut v) = small();
        v.playhead = s(2.0);
        v.selected_track = Some(0);
        let cmds = split_at_playhead(&tl, &v);
        assert!(matches!(
            cmds.as_slice(),
            [CommandPayload::TimelineEdit(TimelineEdit::ClipSplit { at_us, .. })] if *at_us == s(2.0)
        ));
        v.selection = [ClipId::from_raw("c1"), ClipId::from_raw("c2")].into();
        assert_eq!(copy_selected(&tl, &mut v), 2);
        v.playhead = s(10.0);
        v.selected_track = Some(1);
        let cmds = paste(&tl, &mut v);
        let [CommandPayload::TimelineEdit(TimelineEdit::ClipsAdd { items, .. })] = cmds.as_slice()
        else {
            panic!("{cmds:?}");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].track, tl.tracks[1].id);
        let starts: BTreeSet<_> = items.iter().map(|i| i.clip.start_us).collect();
        assert_eq!(starts, [s(10.0), s(13.0)].into());
        assert!(items.iter().all(|i| i.clip.id.as_str() != "c1"));
        let cmds = delete_selected(&tl, &mut v, true);
        assert!(matches!(
            cmds.as_slice(),
            [CommandPayload::TimelineEdit(TimelineEdit::ClipsRemove {
                ripple: true,
                ..
            })]
        ));
    }

    #[test]
    fn tl_06_add_to_cue_list_creates_a_timeline_cue() {
        let mut doc = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let tl = Timeline::new("Show");
        doc.timelines.push(std::sync::Arc::new(tl.clone()));
        let c = add_to_cue_list(&doc, &tl).unwrap();
        let CommandPayload::CueInsert { cue, .. } = c else {
            panic!()
        };
        assert_eq!(cue.kind, "timeline");
        assert_eq!(cue.params["timeline"], tl.id.as_str());
        assert_eq!(cue.number, "1");
    }

    #[test]
    fn tl_04_info_json_lists_tracks_and_selection() {
        let (tl, mut v) = small();
        let mut doc = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        doc.timelines.push(std::sync::Arc::new(tl.clone()));
        v.selection.insert(ClipId::from_raw("c2"));
        let j = info_json(&doc, &v);
        assert_eq!(j["tracks"].as_array().unwrap().len(), 3);
        assert_eq!(j["clip"]["start"], "00:04.000");
        assert_eq!(j["timelines"][0]["name"], "T");
    }
}

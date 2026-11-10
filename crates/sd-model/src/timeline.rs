//! Timeline (§14.5, TL-01..TL-07): multitrack timelines with clips, automation keyframes and
//! markers, plus the edit/runtime commands that change or drive them.
//!
//! Data rules (checked by [`crate::validate`], kept by `sd-core` edits):
//! * every time is integer µs (CLK-01), relative to the timeline start;
//! * clips of one track are sorted by `start_us` and **never overlap** (one piece of content per
//!   track at any moment — a media track is one screen layer); this keeps the visible-range
//!   query a pair of binary searches (TL-07);
//! * keyframes are sorted by time; markers live on the timeline itself and are shown as the
//!   marker lane (TL-01 "markers" track).
//!
//! Besides data this module holds the two pure queries every consumer needs: keyframe
//! evaluation ([`evaluate`], TL-02) and the visible range of a track ([`Track::range`], TL-07).

use std::ops::Range;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Extra;
use crate::entities::Curve;
use crate::ids::{AssetId, Id};
use crate::time::TimeUs;

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
fn default_fps() -> u32 {
    30
}

macro_rules! tl_ids {
    ($($marker:ident => $alias:ident),* $(,)?) => {
        $(
            #[doc = concat!("Marker type for [`", stringify!($alias), "`].")]
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub enum $marker {}
            pub type $alias = Id<$marker>;
        )*
    };
}

tl_ids! {
    TimelineTag => TimelineId,
    TrackTag => TrackId,
    ClipTag => ClipId,
    MarkerTag => MarkerId,
}

// ───────────────────────────── data ─────────────────────────────

/// A multitrack timeline (TL-01). Stored as `timelines/<stem>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Timeline {
    pub id: TimelineId,
    pub name: String,
    /// Explicit length; `None` = end of the last clip / marker / keyframe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_us: Option<TimeUs>,
    /// Frame rate of the ruler and of the frame grid (TL-04).
    #[serde(default = "default_fps")]
    pub fps: u32,
    /// Jump back to 0 at the end instead of stopping (TL-05 loop).
    #[serde(default, skip_serializing_if = "is_false")]
    pub looping: bool,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Settings replaced by `timeline.update`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelineSettings {
    pub name: String,
    #[serde(default)]
    pub duration_us: Option<TimeUs>,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default)]
    pub looping: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    /// Audio clips on a bus (waveform, fade handles, volume envelope).
    Audio,
    /// Video / image clips on a screen layer.
    Media,
    /// Instant events "open document / go to slide N" on a screen layer.
    Document,
    /// Instant events sending OSC / MIDI / HTTP.
    Control,
    /// Keyframes of one parameter.
    Automation,
}

impl TrackKind {
    /// Clips of this kind are instant events (duration is cosmetic).
    pub fn is_event(self) -> bool {
        matches!(self, Self::Document | Self::Control)
    }
}

/// Parameter driven by an automation track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "param", rename_all = "snake_case")]
pub enum AutomationTarget {
    /// Bus gain in dB.
    BusGain { bus: String },
    /// Layer opacity 0..1.
    LayerOpacity {
        #[serde(default)]
        screen: Option<String>,
        layer: u32,
    },
    /// Volume of the video on a layer, dB.
    LayerVolume {
        #[serde(default)]
        screen: Option<String>,
        layer: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Track {
    pub id: TrackId,
    #[serde(default)]
    pub name: String,
    pub kind: TrackKind,
    /// Skipped during playback.
    #[serde(default, skip_serializing_if = "is_false")]
    pub mute: bool,
    /// Edits of the track's content are rejected.
    #[serde(default, skip_serializing_if = "is_false")]
    pub locked: bool,
    /// Audio: bus id or name (default `Music`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<String>,
    /// Media / document: screen id or name (default: first screen).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen: Option<String>,
    /// Media / document: 1-based layer number (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<u32>,
    /// Automation: the driven parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<AutomationTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<Clip>,
    /// Automation keyframes (sorted by time).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<Keyframe>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One clip. Which fields matter depends on the track kind; the rest stay at defaults and are
/// not written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Clip {
    pub id: ClipId,
    pub start_us: TimeUs,
    /// Length on the timeline (cosmetic for event clips).
    #[serde(default)]
    pub duration_us: TimeUs,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Audio / media / document (open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<AssetId>,
    /// Audio / media: in-point inside the file.
    #[serde(default, skip_serializing_if = "is_default")]
    pub offset_us: TimeUs,
    /// Audio gain / video volume, dB.
    #[serde(default, skip_serializing_if = "is_default")]
    pub gain_db: f32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fade_in_us: TimeUs,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fade_out_us: TimeUs,
    #[serde(default, skip_serializing_if = "is_default")]
    pub curve: Curve,
    /// Audio volume envelope: dB offsets, times relative to the clip start (TL-01).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelope: Vec<Keyframe>,
    /// Media: dissolve-in duration (0 = cut).
    #[serde(default, skip_serializing_if = "is_default")]
    pub transition_us: TimeUs,
    /// Document: page to show (1-based). With `asset` = open the document at that page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// Control: outgoing messages (same shape as the `control` cue's `messages`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<serde_json::Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Clip {
    pub fn new(start: TimeUs, duration: TimeUs) -> Self {
        Self {
            id: ClipId::new(),
            start_us: start,
            duration_us: duration,
            name: String::new(),
            color: None,
            asset: None,
            offset_us: TimeUs::ZERO,
            gain_db: 0.0,
            fade_in_us: TimeUs::ZERO,
            fade_out_us: TimeUs::ZERO,
            curve: Curve::default(),
            envelope: Vec::new(),
            transition_us: TimeUs::ZERO,
            page: None,
            messages: Vec::new(),
            extra: Extra::new(),
        }
    }
    pub fn with_asset(mut self, asset: AssetId) -> Self {
        self.asset = Some(asset);
        self
    }
    pub fn end(&self) -> TimeUs {
        self.start_us + self.duration_us.clamp_non_negative()
    }
}

/// Interpolation from a keyframe to the next one (TL-02).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Interp {
    #[default]
    Linear,
    /// Hold the value until the next keyframe.
    Step,
    /// Smooth ease-in-out (cubic smoothstep).
    Ease,
    /// CSS-style cubic Bézier through (0,0), (x1,y1), (x2,y2), (1,1) in segment space;
    /// `x1`, `x2` ∈ [0, 1].
    Bezier { x1: f64, y1: f64, x2: f64, y2: f64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyframe {
    pub t_us: TimeUs,
    pub value: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub interp: Interp,
}

impl Keyframe {
    pub fn new(t: TimeUs, value: f64) -> Self {
        Self {
            t_us: t,
            value,
            interp: Interp::Linear,
        }
    }
    pub fn with(mut self, interp: Interp) -> Self {
        self.interp = interp;
        self
    }
}

/// What happens when the playhead reaches a marker (TL-03).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarkerAction {
    /// A named position only (snap target, trigger source).
    #[default]
    None,
    /// Pause here and wait for GO (semi-automatic shows).
    Hold,
    /// Continue playing from another marker.
    Jump { to: MarkerId },
    /// Region `[marker, end_us)` repeats `times` times (`None` = until GO releases it).
    Loop {
        end_us: TimeUs,
        #[serde(default)]
        times: Option<u32>,
    },
    /// Stop the timeline here.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Marker {
    pub id: MarkerId,
    pub t_us: TimeUs,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub action: MarkerAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Marker {
    pub fn new(t: TimeUs, name: &str, action: MarkerAction) -> Self {
        Self {
            id: MarkerId::new(),
            t_us: t,
            name: name.to_owned(),
            action,
            color: None,
            extra: Extra::new(),
        }
    }
}

impl Track {
    pub fn new(kind: TrackKind, name: &str) -> Self {
        Self {
            id: TrackId::new(),
            name: name.to_owned(),
            kind,
            mute: false,
            locked: false,
            bus: None,
            screen: None,
            layer: None,
            target: None,
            clips: Vec::new(),
            keyframes: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// TL-07: indices of the clips intersecting `[t0, t1)` — two binary searches, relies on the
    /// sorted / non-overlapping invariant. Event clips with zero length count as `[t, t]`.
    pub fn range(&self, t0: TimeUs, t1: TimeUs) -> Range<usize> {
        // First clip whose end is after t0 (ends are sorted because clips don't overlap).
        let a = self
            .clips
            .partition_point(|c| c.end() < t0 || (c.end() == t0 && c.duration_us.0 > 0));
        // First clip starting at/after t1.
        let b = self.clips.partition_point(|c| c.start_us < t1);
        a..b.max(a)
    }

    /// The clip playing at `t` (start ≤ t < end).
    pub fn clip_at(&self, t: TimeUs) -> Option<&Clip> {
        let i = self.clips.partition_point(|c| c.start_us <= t);
        let c = self.clips.get(i.checked_sub(1)?)?;
        (t < c.end()).then_some(c)
    }

    pub fn end(&self) -> TimeUs {
        let clips = self.clips.last().map_or(TimeUs::ZERO, Clip::end);
        let keys = self.keyframes.last().map_or(TimeUs::ZERO, |k| k.t_us);
        clips.max(keys)
    }
}

impl Timeline {
    pub fn new(name: &str) -> Self {
        Self {
            id: TimelineId::new(),
            name: name.to_owned(),
            duration_us: None,
            fps: default_fps(),
            looping: false,
            tracks: Vec::new(),
            markers: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// A fresh timeline with one track of every kind (UI "New timeline").
    pub fn with_default_tracks(name: &str) -> Self {
        let mut t = Self::new(name);
        t.tracks = vec![
            Track::new(TrackKind::Media, "Video"),
            Track::new(TrackKind::Audio, "Audio 1"),
            Track::new(TrackKind::Audio, "Audio 2"),
            Track::new(TrackKind::Document, "Slides"),
            Track::new(TrackKind::Control, "Control"),
        ];
        t
    }

    pub fn settings(&self) -> TimelineSettings {
        TimelineSettings {
            name: self.name.clone(),
            duration_us: self.duration_us,
            fps: self.fps,
            looping: self.looping,
        }
    }

    /// Playback length: `duration_us` or the end of the last clip / keyframe / marker.
    pub fn length(&self) -> TimeUs {
        if let Some(d) = self.duration_us {
            return d.clamp_non_negative();
        }
        let tracks = self.tracks.iter().map(Track::end).max().unwrap_or_default();
        let markers = self
            .markers
            .iter()
            .map(|m| match &m.action {
                MarkerAction::Loop { end_us, .. } => (*end_us).max(m.t_us),
                _ => m.t_us,
            })
            .max()
            .unwrap_or_default();
        tracks.max(markers)
    }

    pub fn track(&self, id: &TrackId) -> Option<&Track> {
        self.tracks.iter().find(|t| &t.id == id)
    }
    pub fn track_mut(&mut self, id: &TrackId) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| &t.id == id)
    }
    /// `(track index, clip index)` of a clip.
    pub fn locate(&self, clip: &ClipId) -> Option<(usize, usize)> {
        self.tracks.iter().enumerate().find_map(|(ti, t)| {
            t.clips
                .iter()
                .position(|c| &c.id == clip)
                .map(|ci| (ti, ci))
        })
    }
    pub fn clip(&self, id: &ClipId) -> Option<(&Track, &Clip)> {
        let (t, c) = self.locate(id)?;
        Some((&self.tracks[t], &self.tracks[t].clips[c]))
    }
    pub fn marker(&self, id: &MarkerId) -> Option<&Marker> {
        self.markers.iter().find(|m| &m.id == id)
    }
    /// Total number of clips (diagnostics, TL-07 measurements).
    pub fn clip_count(&self) -> usize {
        self.tracks.iter().map(|t| t.clips.len()).sum()
    }
}

// ───────────────────────────── keyframes (TL-02) ─────────────────────────────

/// Value of a keyframed parameter at `t`. Before the first keyframe the first value holds,
/// after the last one the last value holds; `None` if there are no keyframes.
pub fn evaluate(keys: &[Keyframe], t: TimeUs) -> Option<f64> {
    let first = keys.first()?;
    if t <= first.t_us {
        return Some(first.value);
    }
    let i = keys.partition_point(|k| k.t_us <= t);
    let a = &keys[i - 1];
    let Some(b) = keys.get(i) else {
        return Some(a.value);
    };
    let span = (b.t_us.0 - a.t_us.0) as f64;
    if span <= 0.0 {
        return Some(b.value);
    }
    let x = ((t.0 - a.t_us.0) as f64 / span).clamp(0.0, 1.0);
    Some(a.value + (b.value - a.value) * shape(a.interp, x))
}

/// Normalised progress `y(x)` of one segment, `x` ∈ [0, 1].
pub fn shape(interp: Interp, x: f64) -> f64 {
    match interp {
        Interp::Linear => x,
        Interp::Step => {
            if x >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
        Interp::Ease => x * x * (3.0 - 2.0 * x),
        Interp::Bezier { x1, y1, x2, y2 } => cubic_bezier(x1, y1, x2, y2, x),
    }
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` evaluated at `x` (solves x(s) = x by Newton steps with a
/// bisection fallback, then returns y(s)).
fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let x1 = x1.clamp(0.0, 1.0);
    let x2 = x2.clamp(0.0, 1.0);
    let bez = |p1: f64, p2: f64, s: f64| {
        let u = 1.0 - s;
        3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s
    };
    let dbez = |p1: f64, p2: f64, s: f64| {
        let u = 1.0 - s;
        3.0 * u * u * p1 + 6.0 * u * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2)
    };
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let mut s = x;
    for _ in 0..8 {
        let err = bez(x1, x2, s) - x;
        if err.abs() < 1e-9 {
            return bez(y1, y2, s);
        }
        let d = dbez(x1, x2, s);
        if d.abs() < 1e-9 {
            break;
        }
        s = (s - err / d).clamp(0.0, 1.0);
    }
    // x(s) is monotonic for x1, x2 ∈ [0, 1]: bisection always converges.
    let (mut lo, mut hi) = (0.0, 1.0);
    s = x;
    for _ in 0..60 {
        let v = bez(x1, x2, s);
        if (v - x).abs() < 1e-10 {
            break;
        }
        if v < x {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.0;
    }
    bez(y1, y2, s)
}

// ───────────────────────────── commands ─────────────────────────────

/// Which edge of a clip `timeline.clip.trim` moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipPlacement {
    pub track: TrackId,
    pub clip: Clip,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClipMove {
    pub clip: ClipId,
    /// Destination track (same kind as the source track).
    pub track: TrackId,
    pub start_us: TimeUs,
}

/// Edit commands on timelines (undoable, ARC-11). Part of [`crate::CommandPayload`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind")]
pub enum TimelineEdit {
    #[serde(rename = "timeline.add")]
    Add { timeline: Timeline },
    #[serde(rename = "timeline.remove")]
    Remove { id: TimelineId },
    #[serde(rename = "timeline.update")]
    Update {
        id: TimelineId,
        settings: TimelineSettings,
    },
    #[serde(rename = "timeline.track.add")]
    TrackAdd {
        timeline: TimelineId,
        track: Track,
        #[serde(default)]
        index: Option<usize>,
    },
    /// Replaces the track's settings; its clips and keyframes are kept.
    #[serde(rename = "timeline.track.update")]
    TrackUpdate { timeline: TimelineId, track: Track },
    #[serde(rename = "timeline.track.remove")]
    TrackRemove { timeline: TimelineId, id: TrackId },
    #[serde(rename = "timeline.track.move")]
    TrackMove {
        timeline: TimelineId,
        id: TrackId,
        index: usize,
    },
    /// Add clips (paste, drop from the library). Fails if any clip would overlap.
    #[serde(rename = "timeline.clips.add")]
    ClipsAdd {
        timeline: TimelineId,
        items: Vec<ClipPlacement>,
    },
    /// Replace a clip's fields (inspector). Position changes must not overlap.
    #[serde(rename = "timeline.clip.update")]
    ClipUpdate { timeline: TimelineId, clip: Clip },
    /// Move several clips at once (multi-selection drag = one undo step).
    #[serde(rename = "timeline.clips.move")]
    ClipsMove {
        timeline: TimelineId,
        moves: Vec<ClipMove>,
    },
    /// Move one edge; trimming the start also moves the in-point (`offset_us`).
    #[serde(rename = "timeline.clip.trim")]
    ClipTrim {
        timeline: TimelineId,
        clip: ClipId,
        edge: Edge,
        to_us: TimeUs,
    },
    /// Split at `at_us`; the right part gets `new_id` (chosen by the caller so that journal
    /// replay is deterministic).
    #[serde(rename = "timeline.clip.split")]
    ClipSplit {
        timeline: TimelineId,
        clip: ClipId,
        at_us: TimeUs,
        new_id: ClipId,
    },
    /// Delete clips; `ripple` closes the gaps on their tracks.
    #[serde(rename = "timeline.clips.remove")]
    ClipsRemove {
        timeline: TimelineId,
        ids: Vec<ClipId>,
        #[serde(default)]
        ripple: bool,
    },
    /// Ripple insert: shift everything at/after `at_us` (all tracks, markers, keyframes).
    #[serde(rename = "timeline.time.insert")]
    TimeInsert {
        timeline: TimelineId,
        at_us: TimeUs,
        duration_us: TimeUs,
    },
    /// Replace the keyframes of an automation track.
    #[serde(rename = "timeline.keyframes.set")]
    KeyframesSet {
        timeline: TimelineId,
        track: TrackId,
        keyframes: Vec<Keyframe>,
    },
    /// Add or replace a marker (by id).
    #[serde(rename = "timeline.marker.set")]
    MarkerSet {
        timeline: TimelineId,
        marker: Marker,
    },
    #[serde(rename = "timeline.marker.remove")]
    MarkerRemove { timeline: TimelineId, id: MarkerId },
}

/// Runtime commands driving timeline playback (TL-05). `timeline` = id or name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind")]
pub enum TimelineRuntime {
    #[serde(rename = "timeline.play")]
    Play {
        timeline: String,
        /// Start position; `None` = resume where paused / from 0.
        #[serde(default)]
        from_us: Option<TimeUs>,
    },
    #[serde(rename = "timeline.pause")]
    Pause { timeline: String },
    #[serde(rename = "timeline.stop")]
    Stop { timeline: String },
    #[serde(rename = "timeline.seek")]
    Seek {
        timeline: String,
        position_us: TimeUs,
    },
    /// Release a `hold` marker (or an open-ended loop region) — what GO does in semi-auto.
    #[serde(rename = "timeline.continue")]
    Continue {
        #[serde(default)]
        timeline: Option<String>,
    },
}

impl TimelineEdit {
    /// The edited timeline (`None` for `timeline.add`, whose id is inside the payload).
    pub fn timeline_id(&self) -> Option<&TimelineId> {
        use TimelineEdit::*;
        match self {
            Add { .. } => None,
            Remove { id } | Update { id, .. } => Some(id),
            TrackAdd { timeline, .. }
            | TrackUpdate { timeline, .. }
            | TrackRemove { timeline, .. }
            | TrackMove { timeline, .. }
            | ClipsAdd { timeline, .. }
            | ClipUpdate { timeline, .. }
            | ClipsMove { timeline, .. }
            | ClipTrim { timeline, .. }
            | ClipSplit { timeline, .. }
            | ClipsRemove { timeline, .. }
            | TimeInsert { timeline, .. }
            | KeyframesSet { timeline, .. }
            | MarkerSet { timeline, .. }
            | MarkerRemove { timeline, .. } => Some(timeline),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us(s: f64) -> TimeUs {
        TimeUs((s * 1_000_000.0) as i64)
    }

    fn keys(interp: Interp) -> Vec<Keyframe> {
        vec![
            Keyframe::new(us(1.0), 0.0).with(interp),
            Keyframe::new(us(3.0), 10.0),
        ]
    }

    #[test]
    fn tl_02_linear_interpolation_and_holds_outside() {
        let k = keys(Interp::Linear);
        assert_eq!(evaluate(&k, us(0.0)), Some(0.0));
        assert_eq!(evaluate(&k, us(1.0)), Some(0.0));
        assert_eq!(evaluate(&k, us(2.0)), Some(5.0));
        assert_eq!(evaluate(&k, us(2.5)), Some(7.5));
        assert_eq!(evaluate(&k, us(3.0)), Some(10.0));
        assert_eq!(evaluate(&k, us(99.0)), Some(10.0));
        assert_eq!(evaluate(&[], us(1.0)), None);
    }

    #[test]
    fn tl_02_step_interpolation_holds_until_next_key() {
        let k = keys(Interp::Step);
        assert_eq!(evaluate(&k, us(2.999)), Some(0.0));
        assert_eq!(evaluate(&k, us(3.0)), Some(10.0));
    }

    #[test]
    fn tl_02_ease_interpolation_is_symmetric_and_flat_at_ends() {
        let k = keys(Interp::Ease);
        let mid = evaluate(&k, us(2.0)).unwrap();
        assert!((mid - 5.0).abs() < 1e-9);
        let early = evaluate(&k, us(1.1)).unwrap();
        let late = evaluate(&k, us(2.9)).unwrap();
        assert!((early + late - 10.0).abs() < 1e-9, "symmetric");
        assert!(early < 0.5 * 0.5, "slow start: {early}");
    }

    #[test]
    fn tl_02_bezier_interpolation_matches_css_curves() {
        // cubic-bezier(0,0,1,1) == linear
        for i in 0..=20 {
            let x = i as f64 / 20.0;
            let y = shape(
                Interp::Bezier {
                    x1: 0.0,
                    y1: 0.0,
                    x2: 1.0,
                    y2: 1.0,
                },
                x,
            );
            assert!((y - x).abs() < 1e-6, "x={x} y={y}");
        }
        // CSS `ease-in-out` = cubic-bezier(0.42, 0, 0.58, 1): symmetric around (0.5, 0.5).
        let eio = Interp::Bezier {
            x1: 0.42,
            y1: 0.0,
            x2: 0.58,
            y2: 1.0,
        };
        assert!((shape(eio, 0.5) - 0.5).abs() < 1e-6);
        for i in 1..10 {
            let x = i as f64 / 10.0;
            assert!((shape(eio, x) + shape(eio, 1.0 - x) - 1.0).abs() < 1e-6);
        }
        // CSS `ease` = cubic-bezier(0.25, 0.1, 0.25, 1): known value y(0.5) ≈ 0.8024.
        let ease = Interp::Bezier {
            x1: 0.25,
            y1: 0.1,
            x2: 0.25,
            y2: 1.0,
        };
        assert!(
            (shape(ease, 0.5) - 0.8024).abs() < 1e-3,
            "{}",
            shape(ease, 0.5)
        );
        // Monotonic in x for monotonic control points.
        let mut prev = 0.0;
        for i in 0..=100 {
            let y = shape(ease, i as f64 / 100.0);
            assert!(y + 1e-12 >= prev);
            prev = y;
        }
        // Overshooting y control points are allowed (back-ease).
        let back = Interp::Bezier {
            x1: 0.3,
            y1: -0.5,
            x2: 0.7,
            y2: 1.5,
        };
        assert!(shape(back, 0.1) < 0.0);
        assert_eq!(shape(back, 0.0), 0.0);
        assert_eq!(shape(back, 1.0), 1.0);
    }

    #[test]
    fn tl_02_interpolation_kind_belongs_to_the_segment_start() {
        let k = vec![
            Keyframe::new(us(0.0), 0.0).with(Interp::Step),
            Keyframe::new(us(1.0), 1.0).with(Interp::Linear),
            Keyframe::new(us(2.0), 3.0),
        ];
        assert_eq!(evaluate(&k, us(0.5)), Some(0.0));
        assert_eq!(evaluate(&k, us(1.5)), Some(2.0));
    }

    fn track_with(clips: &[(f64, f64)]) -> Track {
        let mut t = Track::new(TrackKind::Audio, "a");
        for (s, d) in clips {
            t.clips.push(Clip::new(us(*s), us(*d)));
        }
        t
    }

    #[test]
    fn tl_07_visible_range_is_exact() {
        let t = track_with(&[(0.0, 1.0), (1.0, 1.0), (3.0, 1.0), (5.0, 0.0), (6.0, 2.0)]);
        assert_eq!(t.range(us(0.0), us(10.0)), 0..5);
        assert_eq!(
            t.range(us(1.0), us(3.0)),
            1..2,
            "touching edges are excluded"
        );
        assert_eq!(t.range(us(2.5), us(2.9)), 2..2);
        assert_eq!(t.range(us(3.5), us(5.0)), 2..3);
        assert_eq!(t.range(us(5.0), us(5.5)), 3..4, "zero-length event at 5 s");
        assert_eq!(t.range(us(7.9), us(100.0)), 4..5);
        assert_eq!(t.range(us(20.0), us(30.0)), 5..5);
        assert_eq!(t.clip_at(us(1.5)).map(|c| c.start_us), Some(us(1.0)));
        assert!(t.clip_at(us(2.5)).is_none());
        assert!(t.clip_at(us(8.0)).is_none());
    }

    #[test]
    fn tl_07_visible_range_matches_linear_scan() {
        // Deterministic pseudo-random layout.
        let mut seed = 0x2545_f491_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut t = Track::new(TrackKind::Media, "m");
        let mut at = 0i64;
        for _ in 0..500 {
            at += (next() % 3_000_000) as i64;
            let d = (next() % 2_000_000) as i64;
            t.clips.push(Clip::new(TimeUs(at), TimeUs(d)));
            at += d;
        }
        for _ in 0..500 {
            let a = (next() % at as u64) as i64;
            let b = a + (next() % 20_000_000) as i64;
            let r = t.range(TimeUs(a), TimeUs(b));
            let want: Vec<usize> = t
                .clips
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    if c.duration_us.0 == 0 {
                        c.start_us.0 >= a && c.start_us.0 < b
                    } else {
                        c.start_us.0 < b && c.end().0 > a
                    }
                })
                .map(|(i, _)| i)
                .collect();
            assert_eq!(r.clone().collect::<Vec<_>>(), want, "[{a}, {b})");
        }
    }

    #[test]
    fn tl_01_json_shape_round_trips_and_keeps_unknown_fields() {
        let json = serde_json::json!({
            "id": "tl1", "name": "Concert", "fps": 25, "future": 1,
            "tracks": [
                { "id": "t1", "name": "Music", "kind": "audio", "bus": "Music",
                  "clips": [{ "id": "c1", "start_us": 0, "duration_us": 5000000, "asset": "a1",
                              "fade_in_us": 500000,
                              "envelope": [{ "t_us": 0, "value": 0.0 },
                                           { "t_us": 1000000, "value": -6.0, "interp": "ease" }] }] },
                { "id": "t2", "kind": "automation",
                  "target": { "param": "layer_opacity", "layer": 1 },
                  "keyframes": [{ "t_us": 0, "value": 0.0,
                                  "interp": { "bezier": { "x1": 0.4, "y1": 0.0, "x2": 0.2, "y2": 1.0 } } }] },
                { "id": "t3", "kind": "control",
                  "clips": [{ "id": "c2", "start_us": 1000, "messages": [{ "protocol": "osc", "target": "x", "address": "/a" }] }] }
            ],
            "markers": [
                { "id": "m1", "t_us": 1000000, "name": "Wait", "action": { "kind": "hold" } },
                { "id": "m2", "t_us": 2000000, "name": "Vamp", "action": { "kind": "loop", "end_us": 3000000 } },
                { "id": "m3", "t_us": 4000000, "action": { "kind": "jump", "to": "m1" } }
            ]
        });
        let tl: Timeline = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(tl.tracks.len(), 3);
        assert_eq!(tl.markers[0].action, MarkerAction::Hold);
        assert_eq!(tl.tracks[0].clips[0].envelope[1].interp, Interp::Ease);
        assert!(matches!(
            tl.tracks[1].keyframes[0].interp,
            Interp::Bezier { .. }
        ));
        assert_eq!(tl.extra["future"], 1);
        let back = serde_json::to_value(&tl).unwrap();
        let again: Timeline = serde_json::from_value(back.clone()).unwrap();
        assert_eq!(again, tl);
        assert!(
            back["tracks"][0]["clips"][0].get("gain_db").is_none(),
            "defaults are not written"
        );
        assert_eq!(tl.length(), us(5.0));
    }

    #[test]
    fn tl_01_commands_parse_with_kind_tags() {
        let e: crate::CommandPayload = serde_json::from_value(serde_json::json!({
            "kind": "timeline.clip.split", "timeline": "tl", "clip": "c", "at_us": 5, "new_id": "c2"
        }))
        .unwrap();
        assert_eq!(e.class(), crate::CommandClass::Edit);
        assert_eq!(e.kind(), "timeline.clip.split");
        let r: crate::CommandPayload = serde_json::from_value(serde_json::json!({
            "kind": "timeline.play", "timeline": "Concert"
        }))
        .unwrap();
        assert_eq!(r.class(), crate::CommandClass::Runtime);
        assert!(r.allowed_in_show());
        // Plain commands still parse as before.
        let g: crate::CommandPayload =
            serde_json::from_value(serde_json::json!({"kind": "transport.go"})).unwrap();
        assert_eq!(g, crate::CommandPayload::Go);
        assert!(
            serde_json::from_value::<crate::CommandPayload>(serde_json::json!({"kind": "nope"}))
                .is_err()
        );
    }
}

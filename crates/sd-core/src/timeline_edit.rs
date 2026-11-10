//! Timeline editing (TL-04): pure algorithms on a [`Timeline`] — placement under the
//! no-overlap rule, multi-clip move, trim, split, ripple delete / insert, snapping — and
//! [`apply`] for the `timeline.*` edit commands (called from [`crate::apply::apply_edit`]).
//!
//! The core applies an edit to a *copy* of the document and drops it on error, so the helpers
//! may fail half-way without leaving partial state behind.

use std::sync::Arc;

use sd_model::entities::Library;
use sd_model::event::DocChange;
use sd_model::timeline::*;
use sd_model::{CommandError, Document, ErrorCode, TimeUs};

type R<T = ()> = Result<T, CommandError>;

/// Shortest clip a trim may leave (1 ms).
pub const MIN_CLIP: TimeUs = TimeUs(1_000);

fn invalid(msg: impl Into<String>) -> CommandError {
    CommandError::invalid(msg)
}

fn overlap_error(at: TimeUs) -> CommandError {
    CommandError::new(
        ErrorCode::Conflict,
        format!("clips would overlap at {}", at.display()),
        "A track plays one clip at a time: move the clip to a free spot or to another track.",
    )
}

fn locked(track: &Track) -> R {
    if track.locked {
        Err(CommandError::locked(&format!("track «{}»", track.name)))
    } else {
        Ok(())
    }
}

/// Half-open intervals overlap; zero-length events only collide with the inside of a clip.
fn intersects(a0: TimeUs, a1: TimeUs, b0: TimeUs, b1: TimeUs) -> bool {
    if a0 == a1 {
        return b0 < a0 && a0 < b1;
    }
    if b0 == b1 {
        return a0 < b0 && b0 < a1;
    }
    a0 < b1 && b0 < a1
}

/// First clip of `track` (other than `ignore`) colliding with `[start, end)`.
pub fn collision<'a>(
    track: &'a Track,
    start: TimeUs,
    end: TimeUs,
    ignore: &[ClipId],
) -> Option<&'a Clip> {
    track
        .clips
        .iter()
        .find(|c| !ignore.contains(&c.id) && intersects(start, end, c.start_us, c.end()))
}

/// Insert keeping the order; rejects negative times and overlaps.
pub fn insert_clip(track: &mut Track, clip: Clip) -> R {
    if clip.start_us.0 < 0 || clip.duration_us.0 < 0 {
        return Err(invalid("clip start and length must not be negative"));
    }
    if collision(track, clip.start_us, clip.end(), &[]).is_some() {
        return Err(overlap_error(clip.start_us));
    }
    let at = track
        .clips
        .partition_point(|c| (c.start_us, c.end()) <= (clip.start_us, clip.end()));
    track.clips.insert(at, clip);
    Ok(())
}

fn clip_exists(tl: &Timeline, id: &ClipId) -> bool {
    tl.locate(id).is_some()
}

/// Checks the invariants of a whole timeline coming from outside (`timeline.add`, track add).
pub fn normalize_track(track: &mut Track) -> R {
    track.clips.sort_by_key(|c| (c.start_us, c.end()));
    track.keyframes.sort_by_key(|k| k.t_us);
    for w in track.clips.windows(2) {
        if intersects(w[0].start_us, w[0].end(), w[1].start_us, w[1].end()) {
            return Err(overlap_error(w[1].start_us));
        }
    }
    if let Some(c) = track
        .clips
        .iter()
        .find(|c| c.start_us.0 < 0 || c.duration_us.0 < 0)
    {
        return Err(invalid(format!(
            "clip at {} has a negative start or length",
            c.start_us.display()
        )));
    }
    check_keys(&track.keyframes)
}

fn check_keys(keys: &[Keyframe]) -> R {
    for k in keys {
        if let Interp::Bezier { x1, x2, .. } = k.interp {
            if !(0.0..=1.0).contains(&x1) || !(0.0..=1.0).contains(&x2) {
                return Err(invalid("bezier handles x1/x2 must be within 0..1"));
            }
        }
        if !k.value.is_finite() {
            return Err(invalid("keyframe value must be a finite number"));
        }
    }
    Ok(())
}

/// Move several clips at once. All moving clips are lifted first, so clips may swap places;
/// destination tracks must have the same kind as the source.
pub fn move_clips(tl: &mut Timeline, moves: &[ClipMove]) -> R {
    let mut lifted = Vec::with_capacity(moves.len());
    for m in moves {
        let (ti, ci) = tl
            .locate(&m.clip)
            .ok_or_else(|| CommandError::not_found("clip", m.clip.as_str()))?;
        let kind = tl.tracks[ti].kind;
        locked(&tl.tracks[ti])?;
        let dest = tl
            .track(&m.track)
            .ok_or_else(|| CommandError::not_found("track", m.track.as_str()))?;
        locked(dest)?;
        if dest.kind != kind {
            return Err(invalid(format!(
                "a {kind:?} clip cannot be moved to a {:?} track",
                dest.kind
            )));
        }
        let clip = tl.tracks[ti].clips.remove(ci);
        lifted.push((m.track.clone(), m.start_us, clip));
    }
    for (track, start, mut clip) in lifted {
        clip.start_us = start;
        let t = tl
            .track_mut(&track)
            .ok_or_else(|| CommandError::not_found("track", track.as_str()))?;
        insert_clip(t, clip)?;
    }
    Ok(())
}

fn uses_media_offset(kind: TrackKind) -> bool {
    matches!(kind, TrackKind::Audio | TrackKind::Media)
}

/// Trim one edge to `to` (clamped: not before the file start, not into neighbours, not
/// shorter than [`MIN_CLIP`], not past the end of the media when its length is known).
pub fn trim(tl: &mut Timeline, lib: &Library, id: &ClipId, edge: Edge, to: TimeUs) -> R {
    let (ti, ci) = tl
        .locate(id)
        .ok_or_else(|| CommandError::not_found("clip", id.as_str()))?;
    let track = &mut tl.tracks[ti];
    locked(track)?;
    let kind = track.kind;
    let prev_end = ci
        .checked_sub(1)
        .map_or(TimeUs::ZERO, |i| track.clips[i].end());
    let next_start = track.clips.get(ci + 1).map(|c| c.start_us);
    let c = &mut track.clips[ci];
    let media_len = c
        .asset
        .as_ref()
        .and_then(|a| lib.get(a))
        .and_then(|a| a.probe.duration_us);
    let end = c.end();
    match edge {
        Edge::Start => {
            let mut lo = prev_end;
            if uses_media_offset(kind) {
                lo = lo.max(c.start_us - c.offset_us);
            }
            let hi = end - MIN_CLIP;
            if hi < lo {
                return Err(invalid("the clip is too short to trim"));
            }
            let new_start = to.clamp(lo, hi);
            let delta = new_start - c.start_us;
            if uses_media_offset(kind) {
                c.offset_us = (c.offset_us + delta).clamp_non_negative();
            }
            c.start_us = new_start;
            c.duration_us = end - new_start;
            for k in &mut c.envelope {
                k.t_us = k.t_us - delta;
            }
        }
        Edge::End => {
            let lo = c.start_us + MIN_CLIP;
            let mut hi = next_start.unwrap_or(TimeUs::MAX);
            if let (true, Some(len)) = (uses_media_offset(kind), media_len) {
                hi = hi.min(c.start_us + (len - c.offset_us));
            }
            if hi < lo {
                return Err(invalid("the clip cannot be trimmed here"));
            }
            c.duration_us = to.clamp(lo, hi) - c.start_us;
        }
    }
    c.fade_in_us = c.fade_in_us.min(c.duration_us);
    c.fade_out_us = c.fade_out_us.min(c.duration_us - c.fade_in_us);
    Ok(())
}

/// Split the envelope of a clip cut at `cut` (relative to the clip start).
fn split_keys(keys: &[Keyframe], cut: TimeUs) -> (Vec<Keyframe>, Vec<Keyframe>) {
    if keys.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let v = evaluate(keys, cut).unwrap_or(0.0);
    let interp = keys
        .iter()
        .rev()
        .find(|k| k.t_us <= cut)
        .map_or(Interp::Linear, |k| k.interp);
    let mut left: Vec<Keyframe> = keys.iter().copied().filter(|k| k.t_us < cut).collect();
    left.push(Keyframe::new(cut, v));
    let mut right = vec![Keyframe::new(TimeUs::ZERO, v).with(interp)];
    right.extend(keys.iter().filter(|k| k.t_us > cut).map(|k| Keyframe {
        t_us: k.t_us - cut,
        ..*k
    }));
    (left, right)
}

/// Split a clip at `at` (strictly inside it); the right part gets `new_id`.
pub fn split(tl: &mut Timeline, id: &ClipId, at: TimeUs, new_id: &ClipId) -> R {
    if clip_exists(tl, new_id) {
        return Err(CommandError::conflict(format!(
            "clip `{new_id}` already exists"
        )));
    }
    let (ti, ci) = tl
        .locate(id)
        .ok_or_else(|| CommandError::not_found("clip", id.as_str()))?;
    let track = &mut tl.tracks[ti];
    locked(track)?;
    if track.kind.is_event() {
        return Err(invalid("event clips (document, control) cannot be split"));
    }
    let c = &mut track.clips[ci];
    if at <= c.start_us || at >= c.end() {
        return Err(invalid("the split point must be inside the clip"));
    }
    let cut = at - c.start_us;
    let mut right = c.clone();
    right.id = new_id.clone();
    right.start_us = at;
    right.duration_us = c.end() - at;
    if uses_media_offset(track.kind) {
        right.offset_us = c.offset_us + cut;
    }
    right.fade_in_us = TimeUs::ZERO;
    right.fade_out_us = c.fade_out_us.min(right.duration_us);
    let (lk, rk) = split_keys(&c.envelope, cut);
    right.envelope = rk;
    c.envelope = lk;
    c.duration_us = cut;
    c.fade_out_us = TimeUs::ZERO;
    c.fade_in_us = c.fade_in_us.min(cut);
    track.clips.insert(ci + 1, right);
    Ok(())
}

/// Delete clips; with `ripple` later clips on the same track move left to close the gaps
/// (other tracks and markers are not touched).
pub fn remove_clips(tl: &mut Timeline, ids: &[ClipId], ripple: bool) -> R {
    for id in ids {
        let (ti, _) = tl
            .locate(id)
            .ok_or_else(|| CommandError::not_found("clip", id.as_str()))?;
        locked(&tl.tracks[ti])?;
    }
    for track in &mut tl.tracks {
        let mut removed: Vec<Clip> = Vec::new();
        track.clips.retain(|c| {
            if ids.contains(&c.id) {
                removed.push(c.clone());
                false
            } else {
                true
            }
        });
        if !ripple {
            continue;
        }
        removed.sort_by_key(|c| std::cmp::Reverse(c.start_us));
        for r in removed {
            for c in track.clips.iter_mut().filter(|c| c.start_us >= r.end()) {
                c.start_us = c.start_us - r.duration_us;
            }
        }
    }
    Ok(())
}

/// Ripple insert: everything at/after `at` (clips, keyframes, markers, loop ends, an explicit
/// length) moves right by `d`. Clips spanning `at` stay where they are.
pub fn insert_time(tl: &mut Timeline, at: TimeUs, d: TimeUs) -> R {
    if d <= TimeUs::ZERO {
        return Err(invalid("inserted time must be positive"));
    }
    if let Some(t) = tl.tracks.iter().find(|t| {
        t.locked
            && (t.clips.iter().any(|c| c.start_us >= at)
                || t.keyframes.iter().any(|k| k.t_us >= at))
    }) {
        return Err(CommandError::locked(&format!("track «{}»", t.name)));
    }
    for t in &mut tl.tracks {
        for c in t.clips.iter_mut().filter(|c| c.start_us >= at) {
            c.start_us = c.start_us + d;
        }
        for k in t.keyframes.iter_mut().filter(|k| k.t_us >= at) {
            k.t_us = k.t_us + d;
        }
    }
    for m in &mut tl.markers {
        if let MarkerAction::Loop { end_us, .. } = &mut m.action {
            if *end_us >= at {
                *end_us = *end_us + d;
            }
        }
        if m.t_us >= at {
            m.t_us = m.t_us + d;
        }
    }
    if let Some(len) = &mut tl.duration_us {
        if *len >= at {
            *len = *len + d;
        }
    }
    Ok(())
}

fn check_marker(tl: &Timeline, m: &Marker) -> R {
    if m.t_us.0 < 0 {
        return Err(invalid("marker time must not be negative"));
    }
    match &m.action {
        MarkerAction::Jump { to } if to == &m.id => Err(invalid("a marker cannot jump to itself")),
        MarkerAction::Jump { to } if tl.marker(to).is_none() => {
            Err(CommandError::not_found("marker", to.as_str()))
        }
        MarkerAction::Loop { end_us, .. } if *end_us <= m.t_us => {
            Err(invalid("the loop region must end after the marker"))
        }
        _ => Ok(()),
    }
}

// ───────────────────────────── snapping ─────────────────────────────

/// Sorted snap targets (TL-04): 0, clip edges (except `exclude`), markers, loop ends and
/// `extra` (e.g. the playhead).
pub fn snap_points(tl: &Timeline, exclude: &[ClipId], extra: &[TimeUs]) -> Vec<TimeUs> {
    let mut v = vec![TimeUs::ZERO];
    for t in &tl.tracks {
        for c in t.clips.iter().filter(|c| !exclude.contains(&c.id)) {
            v.push(c.start_us);
            v.push(c.end());
        }
    }
    for m in &tl.markers {
        v.push(m.t_us);
        if let MarkerAction::Loop { end_us, .. } = m.action {
            v.push(end_us);
        }
    }
    v.extend_from_slice(extra);
    v.sort_unstable();
    v.dedup();
    v
}

/// Nearest snap target (or grid line) within `threshold`; otherwise `t` unchanged.
pub fn snap(t: TimeUs, points: &[TimeUs], grid: Option<TimeUs>, threshold: TimeUs) -> TimeUs {
    let mut best: Option<TimeUs> = None;
    let mut consider = |p: TimeUs| {
        let d = (p.0 - t.0).abs();
        if d <= threshold.0 && best.is_none_or(|b| d < (b.0 - t.0).abs()) {
            best = Some(p);
        }
    };
    let i = points.partition_point(|p| *p < t);
    if let Some(p) = points.get(i) {
        consider(*p);
    }
    if let Some(p) = i.checked_sub(1).and_then(|j| points.get(j)) {
        consider(*p);
    }
    if let Some(g) = grid.filter(|g| g.0 > 0) {
        let k = (t.0 as f64 / g.0 as f64).round() as i64;
        consider(TimeUs(k.saturating_mul(g.0)));
    }
    best.unwrap_or(t)
}

/// New start for a span `[start, start + len)` dragged to `start`: whichever edge lands
/// closer to a target wins.
pub fn snap_span(
    start: TimeUs,
    len: TimeUs,
    points: &[TimeUs],
    grid: Option<TimeUs>,
    threshold: TimeUs,
) -> TimeUs {
    let s = snap(start, points, grid, threshold);
    let e = snap(start + len, points, grid, threshold);
    let ds = (s.0 - start.0).abs();
    let de = (e.0 - (start + len).0).abs();
    match (s != start, e != start + len) {
        (true, true) if de < ds => e - len,
        (true, _) => s,
        (false, true) => e - len,
        (false, false) => start,
    }
}

// ───────────────────────────── command application ─────────────────────────────

fn timeline_mut<'a>(doc: &'a mut Document, id: &TimelineId) -> R<&'a mut Timeline> {
    doc.timelines
        .iter_mut()
        .find(|t| &t.id == id)
        .map(Arc::make_mut)
        .ok_or_else(|| CommandError::not_found("timeline", id.as_str()))
}

fn track_mut<'a>(tl: &'a mut Timeline, id: &TrackId) -> R<&'a mut Track> {
    tl.track_mut(id)
        .ok_or_else(|| CommandError::not_found("track", id.as_str()))
}

fn check_settings(s: &TimelineSettings) -> R {
    if s.name.trim().is_empty() {
        return Err(invalid("timeline name must not be empty"));
    }
    if s.fps == 0 || s.fps > 240 {
        return Err(invalid("fps must be within 1..240"));
    }
    if s.duration_us.is_some_and(|d| d.0 < 0) {
        return Err(invalid("length must not be negative"));
    }
    Ok(())
}

/// Applies one `timeline.*` edit.
pub fn apply(doc: &mut Document, e: &TimelineEdit) -> R<Vec<DocChange>> {
    use TimelineEdit as E;
    if let E::Add { timeline } = e {
        if doc.timeline_by_id(&timeline.id).is_some() {
            return Err(CommandError::conflict(format!(
                "timeline `{}` already exists",
                timeline.id
            )));
        }
        check_settings(&timeline.settings())?;
        let mut tl = timeline.clone();
        for t in &mut tl.tracks {
            normalize_track(t)?;
        }
        let markers = tl.markers.clone();
        for m in &markers {
            check_marker(&tl, m)?;
        }
        tl.markers.sort_by_key(|m| m.t_us);
        doc.timelines.push(Arc::new(tl));
        return Ok(vec![DocChange::Timelines]);
    }
    if let E::Remove { id } = e {
        let pos = doc
            .timelines
            .iter()
            .position(|t| &t.id == id)
            .ok_or_else(|| CommandError::not_found("timeline", id.as_str()))?;
        doc.timelines.remove(pos);
        return Ok(vec![DocChange::Timelines]);
    }
    let Some(id) = e.timeline_id().cloned() else {
        return Err(invalid("timeline edit without a timeline"));
    };
    let lib = Arc::clone(&doc.library);
    let tl = timeline_mut(doc, &id)?;
    match e {
        E::Add { .. } | E::Remove { .. } => {}
        E::Update { settings, .. } => {
            check_settings(settings)?;
            tl.name = settings.name.clone();
            tl.duration_us = settings.duration_us;
            tl.fps = settings.fps;
            tl.looping = settings.looping;
        }
        E::TrackAdd { track, index, .. } => {
            if tl.track(&track.id).is_some() {
                return Err(CommandError::conflict(format!(
                    "track `{}` already exists",
                    track.id
                )));
            }
            let mut t = track.clone();
            normalize_track(&mut t)?;
            if let Some(c) = t.clips.iter().find(|c| clip_exists(tl, &c.id)) {
                return Err(CommandError::conflict(format!(
                    "clip `{}` already exists",
                    c.id
                )));
            }
            let at = index.map_or(tl.tracks.len(), |i| i.min(tl.tracks.len()));
            tl.tracks.insert(at, t);
        }
        E::TrackUpdate { track, .. } => {
            let t = track_mut(tl, &track.id)?;
            if t.kind != track.kind && (!t.clips.is_empty() || !t.keyframes.is_empty()) {
                return Err(invalid(
                    "the kind of a track with content cannot be changed; create a new track",
                ));
            }
            let clips = std::mem::take(&mut t.clips);
            let keys = std::mem::take(&mut t.keyframes);
            *t = track.clone();
            t.clips = clips;
            t.keyframes = keys;
        }
        E::TrackRemove { id: track, .. } => {
            let pos = tl
                .tracks
                .iter()
                .position(|t| &t.id == track)
                .ok_or_else(|| CommandError::not_found("track", track.as_str()))?;
            locked(&tl.tracks[pos])?;
            tl.tracks.remove(pos);
        }
        E::TrackMove {
            id: track, index, ..
        } => {
            let pos = tl
                .tracks
                .iter()
                .position(|t| &t.id == track)
                .ok_or_else(|| CommandError::not_found("track", track.as_str()))?;
            let t = tl.tracks.remove(pos);
            let at = (*index).min(tl.tracks.len());
            tl.tracks.insert(at, t);
        }
        E::ClipsAdd { items, .. } => {
            for p in items {
                if clip_exists(tl, &p.clip.id) {
                    return Err(CommandError::conflict(format!(
                        "clip `{}` already exists",
                        p.clip.id
                    )));
                }
                let t = track_mut(tl, &p.track)?;
                locked(t)?;
                insert_clip(t, p.clip.clone())?;
            }
        }
        E::ClipUpdate { clip, .. } => {
            let (ti, ci) = tl
                .locate(&clip.id)
                .ok_or_else(|| CommandError::not_found("clip", clip.id.as_str()))?;
            let t = &mut tl.tracks[ti];
            locked(t)?;
            check_keys(&clip.envelope)?;
            t.clips.remove(ci);
            insert_clip(t, clip.clone())?;
        }
        E::ClipsMove { moves, .. } => move_clips(tl, moves)?,
        E::ClipTrim {
            clip, edge, to_us, ..
        } => trim(tl, &lib, clip, *edge, *to_us)?,
        E::ClipSplit {
            clip,
            at_us,
            new_id,
            ..
        } => split(tl, clip, *at_us, new_id)?,
        E::ClipsRemove { ids, ripple, .. } => remove_clips(tl, ids, *ripple)?,
        E::TimeInsert {
            at_us, duration_us, ..
        } => insert_time(tl, *at_us, *duration_us)?,
        E::KeyframesSet {
            track, keyframes, ..
        } => {
            let t = track_mut(tl, track)?;
            locked(t)?;
            let mut keys = keyframes.clone();
            check_keys(&keys)?;
            keys.sort_by_key(|k| k.t_us);
            t.keyframes = keys;
        }
        E::MarkerSet { marker, .. } => {
            check_marker(tl, marker)?;
            tl.markers.retain(|m| m.id != marker.id);
            let at = tl.markers.partition_point(|m| m.t_us <= marker.t_us);
            tl.markers.insert(at, marker.clone());
        }
        E::MarkerRemove { id: marker, .. } => {
            if let Some(m) = tl
                .markers
                .iter()
                .find(|m| matches!(&m.action, MarkerAction::Jump { to } if to == marker))
            {
                return Err(CommandError::new(
                    ErrorCode::Conflict,
                    format!("marker «{}» jumps to this marker", m.name),
                    "Change or remove the jump first.",
                ));
            }
            let before = tl.markers.len();
            tl.markers.retain(|m| &m.id != marker);
            if tl.markers.len() == before {
                return Err(CommandError::not_found("marker", marker.as_str()));
            }
        }
    }
    Ok(vec![DocChange::Timeline(id)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Core, EventBus};
    use sd_model::ids::AssetId;
    use sd_model::{Command, CommandPayload};

    fn s(x: f64) -> TimeUs {
        TimeUs((x * 1_000_000.0) as i64)
    }

    fn clip(id: &str, start: f64, dur: f64) -> Clip {
        let mut c = Clip::new(s(start), s(dur)).with_asset(AssetId::from_raw("a"));
        c.id = ClipId::from_raw(id);
        c
    }

    fn audio_asset() -> sd_model::entities::Asset {
        sd_model::entities::Asset {
            id: AssetId::from_raw("a"),
            kind: sd_model::entities::AssetKind::Audio,
            name: None,
            media_ref: Default::default(),
            probe: Default::default(),
            tags: vec![],
            extra: Default::default(),
        }
    }

    fn timeline() -> Timeline {
        let mut tl = Timeline::new("T");
        tl.id = TimelineId::from_raw("tl");
        let mut a = Track::new(TrackKind::Audio, "A");
        a.id = TrackId::from_raw("A");
        a.clips = vec![
            clip("a1", 0.0, 2.0),
            clip("a2", 2.0, 2.0),
            clip("a3", 6.0, 1.0),
        ];
        let mut b = Track::new(TrackKind::Audio, "B");
        b.id = TrackId::from_raw("B");
        b.clips = vec![clip("b1", 1.0, 1.0)];
        let mut v = Track::new(TrackKind::Media, "V");
        v.id = TrackId::from_raw("V");
        tl.tracks = vec![a, b, v];
        tl
    }

    fn starts(tl: &Timeline, track: usize) -> Vec<(String, i64)> {
        tl.tracks[track]
            .clips
            .iter()
            .map(|c| (c.id.as_str().to_owned(), c.start_us.0 / 1000))
            .collect()
    }

    fn mv(clip: &str, track: &str, start: f64) -> ClipMove {
        ClipMove {
            clip: ClipId::from_raw(clip),
            track: TrackId::from_raw(track),
            start_us: s(start),
        }
    }

    #[test]
    fn tl_04_move_rejects_overlap_and_kind_mismatch_but_allows_swaps() {
        // (a failed edit may leave the working copy half-done — the core discards it)
        let err = move_clips(&mut timeline(), &[mv("a3", "A", 3.0)]).unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        let err = move_clips(&mut timeline(), &[mv("a1", "V", 10.0)]).unwrap_err();
        let mut tl = timeline();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        // Multi-selection: a1 and a2 swap places in one step.
        move_clips(&mut tl, &[mv("a1", "A", 2.0), mv("a2", "A", 0.0)]).unwrap();
        assert_eq!(
            starts(&tl, 0),
            [("a2".into(), 0), ("a1".into(), 2000), ("a3".into(), 6000)]
        );
        // Across tracks of the same kind.
        move_clips(&mut tl, &[mv("b1", "A", 4.0)]).unwrap();
        assert_eq!(tl.tracks[0].clips.len(), 4);
        assert!(tl.tracks[1].clips.is_empty());
    }

    #[test]
    fn tl_04_trim_moves_in_point_and_clamps_to_neighbours() {
        let lib = Library::default();
        let mut tl = timeline();
        // Start edge of a2 cannot go into a1 (ends at 2 s) — and not before file start.
        trim(&mut tl, &lib, &ClipId::from_raw("a2"), Edge::Start, s(1.0)).unwrap();
        let c = &tl.tracks[0].clips[1];
        assert_eq!(
            (c.start_us, c.duration_us, c.offset_us),
            (s(2.0), s(2.0), s(0.0))
        );
        trim(&mut tl, &lib, &ClipId::from_raw("a2"), Edge::Start, s(2.5)).unwrap();
        let c = &tl.tracks[0].clips[1];
        assert_eq!(
            (c.start_us, c.duration_us, c.offset_us),
            (s(2.5), s(1.5), s(0.5))
        );
        // ...and back out again restores the in-point.
        trim(&mut tl, &lib, &ClipId::from_raw("a2"), Edge::Start, s(0.0)).unwrap();
        assert_eq!(tl.tracks[0].clips[1].start_us, s(2.0));
        assert_eq!(tl.tracks[0].clips[1].offset_us, s(0.0));
        // End edge stops at the next clip (a3 at 6 s) and keeps MIN_CLIP.
        trim(&mut tl, &lib, &ClipId::from_raw("a2"), Edge::End, s(9.0)).unwrap();
        assert_eq!(tl.tracks[0].clips[1].end(), s(6.0));
        trim(&mut tl, &lib, &ClipId::from_raw("a2"), Edge::End, s(0.0)).unwrap();
        assert_eq!(tl.tracks[0].clips[1].duration_us, MIN_CLIP);
    }

    #[test]
    fn tl_04_trim_end_respects_media_length() {
        let mut lib = Library::default();
        let mut asset = audio_asset();
        asset.probe.duration_us = Some(s(3.0));
        lib.assets.push(asset);
        let mut tl = timeline();
        trim(&mut tl, &lib, &ClipId::from_raw("a3"), Edge::End, s(20.0)).unwrap();
        assert_eq!(tl.tracks[0].clips[2].end(), s(9.0));
    }

    #[test]
    fn tl_04_split_keeps_media_continuous_and_envelope_shape() {
        let mut tl = timeline();
        {
            let c = &mut tl.tracks[0].clips[0];
            c.offset_us = s(10.0);
            c.fade_in_us = s(0.5);
            c.fade_out_us = s(0.5);
            c.envelope = vec![Keyframe::new(s(0.0), 0.0), Keyframe::new(s(2.0), -10.0)];
        }
        split(
            &mut tl,
            &ClipId::from_raw("a1"),
            s(1.5),
            &ClipId::from_raw("a1b"),
        )
        .unwrap();
        let (l, r) = (&tl.tracks[0].clips[0], &tl.tracks[0].clips[1]);
        assert_eq!(
            (l.start_us, l.duration_us, l.offset_us),
            (s(0.0), s(1.5), s(10.0))
        );
        assert_eq!(
            (r.start_us, r.duration_us, r.offset_us),
            (s(1.5), s(0.5), s(11.5))
        );
        assert_eq!((l.fade_in_us, l.fade_out_us), (s(0.5), TimeUs::ZERO));
        assert_eq!((r.fade_in_us, r.fade_out_us), (TimeUs::ZERO, s(0.5)));
        // Envelope value at the cut is continuous: -7.5 dB on both sides.
        assert_eq!(evaluate(&l.envelope, s(1.5)), Some(-7.5));
        assert_eq!(evaluate(&r.envelope, s(0.0)), Some(-7.5));
        assert_eq!(evaluate(&r.envelope, s(0.5)), Some(-10.0));
        // Split point must be inside; ids unique.
        assert!(
            split(
                &mut tl,
                &ClipId::from_raw("a1"),
                s(1.5),
                &ClipId::from_raw("x")
            )
            .is_err()
        );
        assert!(
            split(
                &mut tl,
                &ClipId::from_raw("a2"),
                s(3.0),
                &ClipId::from_raw("a1b")
            )
            .is_err()
        );
    }

    #[test]
    fn tl_04_ripple_delete_closes_gaps_on_the_same_track_only() {
        let mut tl = timeline();
        remove_clips(&mut tl, &[ClipId::from_raw("a2")], true).unwrap();
        assert_eq!(starts(&tl, 0), [("a1".into(), 0), ("a3".into(), 4000)]);
        assert_eq!(starts(&tl, 1), [("b1".into(), 1000)]);
        let mut tl = timeline();
        remove_clips(
            &mut tl,
            &[ClipId::from_raw("a1"), ClipId::from_raw("a2")],
            true,
        )
        .unwrap();
        assert_eq!(starts(&tl, 0), [("a3".into(), 2000)]);
        let mut tl = timeline();
        remove_clips(&mut tl, &[ClipId::from_raw("a2")], false).unwrap();
        assert_eq!(starts(&tl, 0), [("a1".into(), 0), ("a3".into(), 6000)]);
    }

    #[test]
    fn tl_04_ripple_insert_shifts_clips_keys_and_markers() {
        let mut tl = timeline();
        tl.markers.push(Marker::new(
            s(5.0),
            "loop",
            MarkerAction::Loop {
                end_us: s(7.0),
                times: None,
            },
        ));
        tl.tracks[2].keyframes = vec![Keyframe::new(s(1.0), 0.0), Keyframe::new(s(3.0), 1.0)];
        insert_time(&mut tl, s(2.0), s(1.0)).unwrap();
        assert_eq!(
            starts(&tl, 0),
            [("a1".into(), 0), ("a2".into(), 3000), ("a3".into(), 7000)]
        );
        assert_eq!(tl.markers[0].t_us, s(6.0));
        assert_eq!(
            tl.markers[0].action,
            MarkerAction::Loop {
                end_us: s(8.0),
                times: None
            }
        );
        assert_eq!(tl.tracks[2].keyframes[1].t_us, s(4.0));
        assert_eq!(tl.tracks[2].keyframes[0].t_us, s(1.0));
    }

    #[test]
    fn tl_04_snap_to_edges_markers_and_grid() {
        let mut tl = timeline();
        tl.markers
            .push(Marker::new(s(4.5), "m", MarkerAction::None));
        let pts = snap_points(&tl, &[ClipId::from_raw("a3")], &[s(10.0)]);
        assert!(pts.contains(&s(4.0)) && pts.contains(&s(4.5)) && pts.contains(&s(10.0)));
        assert!(!pts.contains(&s(6.0)), "excluded clip edges");
        let th = s(0.1);
        assert_eq!(snap(s(4.05), &pts, None, th), s(4.0));
        assert_eq!(snap(s(4.45), &pts, None, th), s(4.5));
        assert_eq!(snap(s(5.0), &pts, None, th), s(5.0), "nothing near");
        assert_eq!(snap(s(5.02), &pts, Some(s(1.0)), th), s(5.0), "grid");
        // Span: the end edge is closer to a target than the start edge.
        assert_eq!(snap_span(s(8.97), s(1.0), &pts, None, th), s(9.0));
        assert_eq!(snap_span(s(3.98), s(0.3), &pts, None, th), s(4.0));
    }

    #[test]
    fn tl_04_edits_are_undoable_through_the_core() {
        let mut doc = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let mut lib = (*doc.library).clone();
        lib.assets.push(audio_asset());
        doc.library = Arc::new(lib);
        let mut core = Core::new(doc, EventBus::new());
        let run = |core: &mut Core, e: TimelineEdit| {
            core.execute(Command::ui(CommandPayload::TimelineEdit(e)))
        };
        run(
            &mut core,
            TimelineEdit::Add {
                timeline: timeline(),
            },
        )
        .unwrap();
        let tid = TimelineId::from_raw("tl");
        run(
            &mut core,
            TimelineEdit::ClipSplit {
                timeline: tid.clone(),
                clip: ClipId::from_raw("a1"),
                at_us: s(1.0),
                new_id: ClipId::from_raw("a1b"),
            },
        )
        .unwrap();
        let ev = run(
            &mut core,
            TimelineEdit::ClipsMove {
                timeline: tid.clone(),
                moves: vec![mv("a3", "A", 4.0)],
            },
        )
        .unwrap();
        assert!(ev.iter().any(|e| matches!(
            e,
            sd_model::Event::DocumentChanged { changes } if changes.contains(&DocChange::Timeline(tid.clone()))
        )));
        assert_eq!(core.document().timeline("T").unwrap().clip_count(), 5);
        core.execute(Command::ui(CommandPayload::Undo)).unwrap();
        core.execute(Command::ui(CommandPayload::Undo)).unwrap();
        let tl = Arc::clone(core.document().timeline("tl").unwrap());
        assert_eq!(tl.clip_count(), 4);
        assert_eq!(tl.tracks[0].clips[2].start_us, s(6.0));
        // Overlapping move is rejected and leaves the document untouched.
        let before = Arc::clone(core.document());
        let err = run(
            &mut core,
            TimelineEdit::ClipsMove {
                timeline: tid.clone(),
                moves: vec![mv("a3", "A", 1.0)],
            },
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        assert!(Arc::ptr_eq(&before, core.document()));
        // Locked tracks reject edits.
        let mut locked_track = tl.tracks[1].clone();
        locked_track.locked = true;
        run(
            &mut core,
            TimelineEdit::TrackUpdate {
                timeline: tid.clone(),
                track: locked_track,
            },
        )
        .unwrap();
        let err = run(
            &mut core,
            TimelineEdit::ClipsRemove {
                timeline: tid,
                ids: vec![ClipId::from_raw("b1")],
                ripple: false,
            },
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Locked);
    }

    #[test]
    fn tl_03_marker_rules() {
        let mut doc = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        doc.timelines.push(Arc::new(timeline()));
        let tid = TimelineId::from_raw("tl");
        let target = Marker::new(s(1.0), "A", MarkerAction::Hold);
        let jump = Marker::new(
            s(3.0),
            "J",
            MarkerAction::Jump {
                to: target.id.clone(),
            },
        );
        let bad = Marker::new(
            s(3.0),
            "J",
            MarkerAction::Jump {
                to: MarkerId::from_raw("nope"),
            },
        );
        let set = |doc: &mut Document, m: &Marker| {
            apply(
                doc,
                &TimelineEdit::MarkerSet {
                    timeline: tid.clone(),
                    marker: m.clone(),
                },
            )
        };
        assert!(set(&mut doc, &bad).is_err());
        set(&mut doc, &jump.clone()).unwrap_err();
        set(&mut doc, &target).unwrap();
        set(&mut doc, &jump).unwrap();
        let err = apply(
            &mut doc,
            &TimelineEdit::MarkerRemove {
                timeline: tid.clone(),
                id: target.id.clone(),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Conflict);
        // Markers stay sorted by time.
        set(&mut doc, &Marker::new(s(0.5), "first", MarkerAction::None)).unwrap();
        let names: Vec<_> = doc.timelines[0]
            .markers
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(names, ["first", "A", "J"]);
    }
}

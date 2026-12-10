//! Timeline playback (TL-03, TL-05, TL-06, TRG-01).
//!
//! Each playing timeline is a [`TlRun`]: an *anchor* `(clock, position)` on the master clock
//! (the audio engine's clock, CLK-02) from which the playhead is derived — never accumulated.
//! Every runner tick (≈ 2 ms):
//!
//! 1. markers crossed since the last tick fire their triggers (TRG-01) and actions — `hold`
//!    pauses until GO / `timeline.continue`, `jump` seeks, `loop` regions repeat, `stop` stops;
//! 2. instant events (document pages, control sends) whose time has come are fired;
//! 3. media clips are shown on / cleared from their layer as the playhead enters / leaves them
//!    (the next clip is prepared ≤ 1 s ahead, VID-30);
//! 4. audio clips starting within [`LOOKAHEAD`] are handed to the audio engine **in advance**
//!    with an absolute master-clock start time (`VoiceSpec::at`, CLK-03), so clips sharing a
//!    timeline time start sample-accurately together (TL-05 "звук↔звук ≤ 1 мс");
//! 5. automation tracks and clip volume envelopes are evaluated (TL-02) and applied with short
//!    ramps when the value changes.
//!
//! Scheduling never looks past the next stopping point (hold / stop / jump / active loop end),
//! so nothing starts "behind" a hold.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sd_core::engines::{LayerContent, LayerSlot, LoopMode, OnEnd, Ramp, Transition, VoiceSpec};
use sd_model::cue::{Cue, CueState, Trigger, kinds};
use sd_model::entities::AssetKind;
use sd_model::ids::{CueId, SequenceId};
use sd_model::timeline::{
    AutomationTarget, Clip, MarkerAction, MarkerId, Timeline, TimelineId, TimelineRuntime, TrackId,
    TrackKind, evaluate,
};
use sd_model::{AlertLevel, CommandError, CommandSource, ErrorCode, TimeUs};
use serde::{Deserialize, Serialize};

use crate::exec::Nav;
use crate::params::{ControlMessage, LayerRef, parse};
use crate::runner::ShowRunner;

/// Audio clips are scheduled this far ahead of the playhead.
pub const LOOKAHEAD: TimeUs = TimeUs(500_000);
/// Media clips are prepared (first frame decoded) this far ahead.
pub const PREPARE_AHEAD: TimeUs = TimeUs(1_000_000);
/// Ramp used when automation values change between ticks.
const AUTOMATION_RAMP: TimeUs = TimeUs(20_000);
/// Anti-click fade when voices are cut by a seek / jump / loop.
const CUT_FADE: TimeUs = TimeUs(15_000);
/// Telemetry rate limit (≈ 30 Hz).
const TELEMETRY_EVERY: TimeUs = TimeUs(33_000);

/// Playback state of a timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlState {
    Playing,
    Paused,
    /// Stopped at a `hold` marker, waiting for GO.
    Holding,
}

/// What [`ShowRunner::timeline_status`] reports.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineStatus {
    pub state: TlState,
    pub position: TimeUs,
    pub hold: Option<MarkerId>,
    pub owner: Option<CueId>,
}

/// Parameters of the `timeline` cue kind (TL-06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineCueParams {
    /// Timeline id or name.
    pub timeline: String,
    #[serde(default)]
    pub action: TimelineCueAction,
    /// Start position (µs) …
    #[serde(default)]
    pub from_us: Option<TimeUs>,
    /// … or a marker (id or name) to start from.
    #[serde(default)]
    pub from_marker: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineCueAction {
    /// Play the timeline; the cue runs until the timeline ends (auto-follow friendly).
    #[default]
    Play,
    Stop,
    Pause,
    Resume,
}

#[derive(Debug, Clone)]
pub(crate) struct TlRun {
    state: TlState,
    hold: Option<MarkerId>,
    anchor_clock: TimeUs,
    anchor_pos: TimeUs,
    paused_pos: TimeUs,
    /// Position processed by the last tick (marker crossings are `(last_pos, pos]`).
    last_pos: TimeUs,
    voices: HashMap<sd_model::timeline::ClipId, sd_core::engines::VoiceId>,
    /// Audio clips whose voice already ended (or failed) — not restarted until a seek.
    done: HashSet<sd_model::timeline::ClipId>,
    /// Instant events already fired in this pass.
    fired: HashSet<sd_model::timeline::ClipId>,
    media: HashMap<TrackId, (sd_model::timeline::ClipId, LayerSlot)>,
    prepared: HashSet<sd_model::timeline::ClipId>,
    doc_slots: HashSet<LayerSlot>,
    loops: HashMap<MarkerId, u32>,
    released_loops: HashSet<MarkerId>,
    automation: HashMap<TrackId, f64>,
    envelope: HashMap<sd_model::timeline::ClipId, f64>,
    owner: Option<CueId>,
    paused_by_global: bool,
}

impl TlRun {
    fn new(now: TimeUs, pos: TimeUs, owner: Option<CueId>) -> Self {
        Self {
            state: TlState::Playing,
            hold: None,
            anchor_clock: now,
            anchor_pos: pos,
            paused_pos: pos,
            last_pos: pos,
            voices: HashMap::new(),
            done: HashSet::new(),
            fired: HashSet::new(),
            media: HashMap::new(),
            prepared: HashSet::new(),
            doc_slots: HashSet::new(),
            loops: HashMap::new(),
            released_loops: HashSet::new(),
            automation: HashMap::new(),
            envelope: HashMap::new(),
            owner,
            paused_by_global: false,
        }
    }
    fn pos(&self, now: TimeUs) -> TimeUs {
        match self.state {
            TlState::Playing => self.anchor_pos + (now - self.anchor_clock),
            _ => self.paused_pos,
        }
    }
    /// Master-clock time at which the playhead reaches `t` (CLK-03).
    fn clock_at(&self, t: TimeUs) -> TimeUs {
        self.anchor_clock + (t - self.anchor_pos)
    }
}

/// All running timelines.
#[derive(Debug, Default)]
pub(crate) struct Timelines {
    runs: HashMap<TimelineId, TlRun>,
    last_telemetry: TimeUs,
}

/// A point where playback cannot simply continue.
#[derive(Debug, Clone)]
enum Stop {
    Hold(MarkerId, TimeUs),
    Halt(TimeUs),
    Jump(TimeUs, TimeUs),
    LoopBack(MarkerId, TimeUs, TimeUs),
    End(TimeUs),
}

impl Stop {
    fn at(&self) -> TimeUs {
        match self {
            Stop::Hold(_, t) | Stop::Halt(t) | Stop::End(t) => *t,
            Stop::Jump(t, _) | Stop::LoopBack(_, t, _) => *t,
        }
    }
}

fn synthetic_cue_id(clip: &sd_model::timeline::ClipId) -> CueId {
    CueId::from_raw(format!("timeline-clip:{clip}"))
}

impl ShowRunner {
    // ───────────────────────────── queries ─────────────────────────────

    pub fn timeline_status(&self, id: &TimelineId) -> Option<TimelineStatus> {
        let now = self.now();
        self.tl.runs.get(id).map(|r| TimelineStatus {
            state: r.state,
            position: r.pos(now),
            hold: r.hold.clone(),
            owner: r.owner.clone(),
        })
    }

    fn tl_lookup(&self, key: &str) -> Result<Arc<Timeline>, CommandError> {
        self.doc
            .timeline(key)
            .cloned()
            .ok_or_else(|| CommandError::not_found("timeline", key))
    }

    // ───────────────────────────── commands ─────────────────────────────

    pub(crate) fn timeline_command(
        &mut self,
        cmd: &TimelineRuntime,
        src: &CommandSource,
    ) -> Result<(), CommandError> {
        match cmd {
            TimelineRuntime::Play { timeline, from_us } => {
                let tl = self.tl_lookup(timeline)?;
                self.record(src, format!("timeline play «{}»", tl.name));
                match (self.tl.runs.get(&tl.id).map(|r| r.state), from_us) {
                    (Some(TlState::Playing), None) => {}
                    (Some(_), None) => self.tl_resume(&tl.id),
                    (Some(_), Some(at)) => {
                        self.tl_seek(&tl.id, *at);
                        self.tl_resume(&tl.id);
                    }
                    (None, from) => self.tl_play(&tl, from.unwrap_or_default(), None),
                }
            }
            TimelineRuntime::Pause { timeline } => {
                let tl = self.tl_lookup(timeline)?;
                self.tl_pause(&tl.id, TlState::Paused, None);
            }
            TimelineRuntime::Stop { timeline } => {
                let tl = self.tl_lookup(timeline)?;
                self.record(src, format!("timeline stop «{}»", tl.name));
                self.tl_stop(&tl.id, Ramp::linear(TimeUs::from_millis(300)), false);
            }
            TimelineRuntime::Seek {
                timeline,
                position_us,
            } => {
                let tl = self.tl_lookup(timeline)?;
                if self.tl.runs.contains_key(&tl.id) {
                    self.tl_seek(&tl.id, *position_us);
                } else {
                    // Seeking a stopped timeline cues it up paused at that position.
                    self.tl_play(&tl, *position_us, None);
                    self.tl_pause(&tl.id, TlState::Paused, None);
                }
            }
            TimelineRuntime::Continue { timeline } => {
                let id = match timeline {
                    Some(k) => Some(self.tl_lookup(k)?.id.clone()),
                    None => None,
                };
                if !self.tl_continue(id.as_ref()) {
                    return Err(CommandError::new(
                        ErrorCode::InvalidArgument,
                        "no timeline is waiting at a hold marker",
                        "Continue releases a hold marker or an open loop region.",
                    ));
                }
            }
        }
        Ok(())
    }

    /// GO in semi-auto (TL-03): a timeline waiting at a hold marker (or vamping in an open
    /// loop region) is released first; otherwise GO runs the Cue List as usual.
    pub(crate) fn go_or_release(&mut self, src: &CommandSource) -> Result<(), CommandError> {
        if self.tl_continue(None) {
            self.record(src, "GO (timeline continue)".into());
            return Ok(());
        }
        self.go(src)
    }

    /// Start `tl` at `from`. A timeline that is already running is restarted.
    pub(crate) fn tl_play(&mut self, tl: &Timeline, from: TimeUs, owner: Option<CueId>) {
        if self.tl.runs.contains_key(&tl.id) {
            self.tl_stop(&tl.id, Ramp::linear(CUT_FADE), false);
        }
        let now = self.now();
        let from = from.clamp(TimeUs::ZERO, tl.length());
        let mut run = TlRun::new(now, from, owner);
        // Events before the start point are history; document state is chased.
        self.chase_events(&mut run, tl, from);
        self.sync_media(&mut run, tl, from, true);
        self.tl.runs.insert(tl.id.clone(), run);
        self.tick_one(&tl.id);
        self.publish_timeline(&tl.id, true);
    }

    pub(crate) fn tl_pause(&mut self, id: &TimelineId, state: TlState, hold: Option<MarkerId>) {
        let now = self.now();
        let Some(mut run) = self.tl.runs.remove(id) else {
            return;
        };
        if run.state == TlState::Playing {
            let pos = run.pos(now);
            run.paused_pos = pos;
            let tl = self.doc.timeline_by_id(id).cloned();
            self.pause_content(&mut run, tl.as_deref(), pos);
        }
        run.state = state;
        run.hold = hold;
        self.tl.runs.insert(id.clone(), run);
        self.publish_timeline(id, true);
    }

    pub(crate) fn tl_resume(&mut self, id: &TimelineId) {
        let now = self.now();
        let Some(mut run) = self.tl.runs.remove(id) else {
            return;
        };
        if run.state != TlState::Playing {
            run.anchor_clock = now;
            run.anchor_pos = run.paused_pos;
            run.state = TlState::Playing;
            run.hold = None;
            run.paused_by_global = false;
            let fade = Ramp::linear(TimeUs::from_millis(50));
            for v in run.voices.values() {
                self.e.audio.resume(*v, fade);
            }
            for (_, slot) in run.media.values() {
                self.e.video.resume(slot);
            }
        }
        self.tl.runs.insert(id.clone(), run);
        self.tick_one(id);
        self.publish_timeline(id, true);
    }

    /// Release holds (or open loops) of `id` or of every timeline. Returns whether anything
    /// was released.
    pub(crate) fn tl_continue(&mut self, id: Option<&TimelineId>) -> bool {
        let now = self.now();
        let ids: Vec<TimelineId> = self
            .tl
            .runs
            .keys()
            .filter(|k| id.is_none_or(|i| i == *k))
            .cloned()
            .collect();
        let mut released = false;
        for k in ids {
            let Some(run) = self.tl.runs.get(&k) else {
                continue;
            };
            if run.state == TlState::Holding {
                self.tl_resume(&k);
                released = true;
                continue;
            }
            if run.state != TlState::Playing {
                continue;
            }
            let Some(tl) = self.doc.timeline_by_id(&k).cloned() else {
                continue;
            };
            let pos = run.pos(now);
            let open: Vec<MarkerId> = tl
                .markers
                .iter()
                .filter(|m| {
                    matches!(m.action, MarkerAction::Loop { end_us, times: None }
                        if m.t_us <= pos && pos < end_us)
                })
                .map(|m| m.id.clone())
                .collect();
            if let Some(run) = self.tl.runs.get_mut(&k) {
                for m in open {
                    released |= run.released_loops.insert(m);
                }
            }
        }
        released
    }

    pub(crate) fn tl_seek(&mut self, id: &TimelineId, pos: TimeUs) {
        let Some(tl) = self.doc.timeline_by_id(id).cloned() else {
            return;
        };
        let Some(mut run) = self.tl.runs.remove(id) else {
            return;
        };
        let pos = pos.clamp(TimeUs::ZERO, tl.length());
        self.seek_run(&mut run, &tl, pos);
        if run.state == TlState::Holding {
            run.state = TlState::Paused;
            run.hold = None;
        }
        self.tl.runs.insert(id.clone(), run);
        self.tick_one(id);
        self.publish_timeline(id, true);
    }

    /// Stop a timeline; `finished` = it reached its end (the owning cue finishes normally).
    pub(crate) fn tl_stop(&mut self, id: &TimelineId, fade: Ramp, finished: bool) {
        let Some(run) = self.tl.runs.remove(id) else {
            return;
        };
        self.stop_content(&run, fade);
        self.publish_stopped(id, run.pos(self.now()));
        if let Some(owner) = run.owner {
            if self.runs.get(&owner).is_some_and(|r| r.state.is_active()) {
                let state = if finished {
                    CueState::Finished
                } else {
                    CueState::Stopped
                };
                if finished {
                    self.finish_cue(&owner, state);
                } else {
                    self.set_state(&owner, state);
                }
            }
        }
    }

    // ───────────────────────────── hooks from the runner ─────────────────────────────

    /// The `timeline` cue `cue` was stopped: stop what it started (without touching the cue).
    pub(crate) fn timeline_cue_stopped(&mut self, cue: &CueId, fade: Ramp) {
        let owned: Vec<TimelineId> = self
            .tl
            .runs
            .iter()
            .filter(|(_, r)| r.owner.as_ref() == Some(cue))
            .map(|(k, _)| k.clone())
            .collect();
        for id in owned {
            if let Some(run) = self.tl.runs.remove(&id) {
                self.stop_content(&run, fade);
                self.publish_stopped(&id, run.pos(self.now()));
            }
        }
    }

    /// Pause / resume the timelines owned by a paused / resumed cue.
    pub(crate) fn timeline_cue_paused(&mut self, cue: &CueId, paused: bool) {
        let owned: Vec<TimelineId> = self
            .tl
            .runs
            .iter()
            .filter(|(_, r)| r.owner.as_ref() == Some(cue))
            .map(|(k, _)| k.clone())
            .collect();
        for id in owned {
            if paused {
                self.tl_pause(&id, TlState::Paused, None);
            } else {
                self.tl_resume(&id);
            }
        }
    }

    /// RUN-04 global pause.
    pub(crate) fn timelines_pause_all(&mut self) {
        let ids: Vec<TimelineId> = self
            .tl
            .runs
            .iter()
            .filter(|(_, r)| r.state == TlState::Playing)
            .map(|(k, _)| k.clone())
            .collect();
        for id in ids {
            self.tl_pause(&id, TlState::Paused, None);
            if let Some(r) = self.tl.runs.get_mut(&id) {
                r.paused_by_global = true;
            }
        }
    }

    pub(crate) fn timelines_resume_all(&mut self) {
        let ids: Vec<TimelineId> = self
            .tl
            .runs
            .iter()
            .filter(|(_, r)| r.paused_by_global)
            .map(|(k, _)| k.clone())
            .collect();
        for id in ids {
            self.tl_resume(&id);
        }
    }

    /// Stop all / panic.
    pub(crate) fn timelines_stop_all(&mut self, fade: Ramp) {
        let ids: Vec<TimelineId> = self.tl.runs.keys().cloned().collect();
        for id in ids {
            self.tl_stop(&id, fade, false);
        }
    }

    /// `timeline` cue (TL-06). `Ok(false)` = the cue keeps running until the timeline ends.
    pub(crate) fn exec_timeline(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let p: TimelineCueParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let tl = self.tl_lookup(&p.timeline)?;
        match p.action {
            TimelineCueAction::Play => {
                let from = match &p.from_marker {
                    Some(m) => tl
                        .markers
                        .iter()
                        .find(|x| x.id.as_str() == m || &x.name == m)
                        .map(|x| x.t_us)
                        .ok_or_else(|| CommandError::not_found("marker", m))?,
                    None => p.from_us.unwrap_or_default(),
                };
                if tl.length() <= from {
                    return Ok(true);
                }
                self.tl_play(&tl, from, Some(cue.id.clone()));
                Ok(!self.tl.runs.contains_key(&tl.id))
            }
            TimelineCueAction::Stop => {
                self.tl_stop(&tl.id, Ramp::linear(TimeUs::from_millis(300)), false);
                Ok(true)
            }
            TimelineCueAction::Pause => {
                self.tl_pause(&tl.id, TlState::Paused, None);
                Ok(true)
            }
            TimelineCueAction::Resume => {
                self.tl_resume(&tl.id);
                Ok(true)
            }
        }
    }

    // ───────────────────────────── tick ─────────────────────────────

    pub(crate) fn tick_timelines(&mut self) {
        let ids: Vec<TimelineId> = self
            .tl
            .runs
            .iter()
            .filter(|(_, r)| r.state == TlState::Playing)
            .map(|(k, _)| k.clone())
            .collect();
        for id in ids {
            self.tick_one(&id);
        }
        let now = self.now();
        if now.saturating_sub(self.tl.last_telemetry) >= TELEMETRY_EVERY {
            self.tl.last_telemetry = now;
            let ids: Vec<TimelineId> = self.tl.runs.keys().cloned().collect();
            for id in ids {
                self.publish_timeline(&id, false);
            }
        }
    }

    fn tick_one(&mut self, id: &TimelineId) {
        let Some(tl) = self.doc.timeline_by_id(id).cloned() else {
            // Removed from the document while playing.
            self.tl_stop(id, Ramp::linear(TimeUs::from_millis(300)), false);
            return;
        };
        // A jump / loop can cascade; bound the work per tick.
        for _ in 0..8 {
            let Some(mut run) = self.tl.runs.remove(id) else {
                return;
            };
            if run.state != TlState::Playing {
                self.tl.runs.insert(id.clone(), run);
                return;
            }
            let now = self.now();
            let pos = run.pos(now);
            let stop = self.first_stop(&run, &tl, pos);
            let upto = stop.as_ref().map_or(pos, Stop::at).min(pos);
            self.fire_marker_triggers(&run, &tl, upto);
            self.sync_content(&mut run, &tl, upto, stop.as_ref().map(Stop::at));
            run.last_pos = upto;
            match stop {
                None => {
                    self.tl.runs.insert(id.clone(), run);
                    return;
                }
                Some(Stop::Hold(m, t)) => {
                    run.paused_pos = t;
                    run.anchor_pos = t;
                    self.pause_content(&mut run, Some(&tl), t);
                    run.state = TlState::Holding;
                    run.hold = Some(m);
                    self.tl.runs.insert(id.clone(), run);
                    self.publish_timeline(id, true);
                    return;
                }
                Some(Stop::Halt(_)) => {
                    self.tl.runs.insert(id.clone(), run);
                    self.tl_stop(id, Ramp::linear(TimeUs::from_millis(300)), true);
                    return;
                }
                Some(Stop::End(_)) => {
                    if tl.looping && tl.length() > TimeUs::ZERO {
                        run.loops.clear();
                        run.released_loops.clear();
                        self.seek_run(&mut run, &tl, TimeUs::ZERO);
                        self.tl.runs.insert(id.clone(), run);
                        continue;
                    }
                    self.tl.runs.insert(id.clone(), run);
                    self.tl_stop(id, Ramp::linear(TimeUs::from_millis(50)), true);
                    return;
                }
                Some(Stop::Jump(_, to)) => {
                    self.seek_run(&mut run, &tl, to);
                    self.tl.runs.insert(id.clone(), run);
                }
                Some(Stop::LoopBack(m, _, to)) => {
                    *run.loops.entry(m).or_insert(0) += 1;
                    self.seek_run(&mut run, &tl, to);
                    self.tl.runs.insert(id.clone(), run);
                }
            }
        }
    }

    /// The earliest stopping point in `(last_pos, horizon]`.
    fn next_stop(&self, run: &TlRun, tl: &Timeline, horizon: TimeUs) -> Option<Stop> {
        let from = run.last_pos;
        let mut best: Option<Stop> = None;
        let mut offer = |s: Stop| {
            if best.as_ref().is_none_or(|b| s.at() < b.at()) {
                best = Some(s);
            }
        };
        for m in &tl.markers {
            if m.t_us > from && m.t_us <= horizon {
                match &m.action {
                    MarkerAction::Hold => offer(Stop::Hold(m.id.clone(), m.t_us)),
                    MarkerAction::Stop => offer(Stop::Halt(m.t_us)),
                    MarkerAction::Jump { to } => {
                        if let Some(t) = tl.marker(to) {
                            offer(Stop::Jump(m.t_us, t.t_us));
                        }
                    }
                    MarkerAction::Loop { .. } | MarkerAction::None => {}
                }
            }
            if let MarkerAction::Loop { end_us, times } = &m.action {
                let active = !run.released_loops.contains(&m.id)
                    && times.is_none_or(|n| run.loops.get(&m.id).copied().unwrap_or(0) < n);
                if active && from >= m.t_us && *end_us > from && *end_us <= horizon {
                    offer(Stop::LoopBack(m.id.clone(), *end_us, m.t_us));
                }
            }
        }
        let len = tl.length();
        if len <= horizon {
            offer(Stop::End(len.max(from)));
        }
        best
    }

    fn first_stop(&self, run: &TlRun, tl: &Timeline, pos: TimeUs) -> Option<Stop> {
        self.next_stop(run, tl, pos)
    }

    /// How far ahead audio may be scheduled from `pos`.
    fn horizon(&self, run: &TlRun, tl: &Timeline, pos: TimeUs) -> TimeUs {
        let probe = TlRun {
            last_pos: pos,
            ..run.clone()
        };
        let limit = pos + LOOKAHEAD;
        self.next_stop(&probe, tl, limit)
            .map_or(limit, |s| s.at())
            .min(tl.length())
    }

    fn fire_marker_triggers(&mut self, run: &TlRun, tl: &Timeline, upto: TimeUs) {
        let crossed: Vec<MarkerId> = tl
            .markers
            .iter()
            .filter(|m| m.t_us > run.last_pos && m.t_us <= upto)
            .map(|m| m.id.clone())
            .collect();
        if crossed.is_empty() {
            return;
        }
        let targets: Vec<(SequenceId, Cue)> = self
            .doc
            .sequences
            .iter()
            .flat_map(|s| {
                s.all_cues()
                    .into_iter()
                    .map(move |c| (s.id.clone(), c.clone()))
            })
            .filter(|(_, c)| {
                c.triggers.iter().any(|t| {
                    matches!(t, Trigger::TimelineMarker { timeline, marker }
                        if timeline == &tl.id && crossed.contains(marker))
                })
            })
            .collect();
        for (seq, c) in targets {
            self.start_cue(&c, Some(seq), None);
        }
    }

    // ───────────────────────────── content ─────────────────────────────

    /// `cap`: never schedule audio past this point (a stop is being processed).
    fn sync_content(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs, cap: Option<TimeUs>) {
        self.fire_events(run, tl, pos);
        self.sync_media(run, tl, pos, false);
        self.sync_audio(run, tl, pos, cap);
        self.sync_automation(run, tl, pos);
    }

    fn fire_events(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs) {
        for track in tl.tracks.iter().filter(|t| t.kind.is_event() && !t.mute) {
            let from = track.clips.partition_point(|c| c.start_us < run.last_pos);
            for clip in track.clips[from..].iter().take_while(|c| c.start_us <= pos) {
                if run.fired.insert(clip.id.clone()) {
                    self.fire_event(run, track, clip, None);
                }
            }
        }
    }

    fn track_slot(&self, track: &sd_model::timeline::Track) -> Result<LayerSlot, CommandError> {
        let layer = LayerRef::Number(track.layer.unwrap_or(1).max(1) as usize);
        self.resolve_slot(track.screen.as_deref(), &layer)
    }

    fn fire_event(
        &mut self,
        run: &mut TlRun,
        track: &sd_model::timeline::Track,
        clip: &Clip,
        page_override: Option<u32>,
    ) {
        let res = match track.kind {
            TrackKind::Document => self.fire_document(run, track, clip, page_override),
            TrackKind::Control => self.fire_control(clip),
            _ => Ok(()),
        };
        if let Err(e) = res {
            self.alert(
                AlertLevel::Error,
                "timeline.event_failed",
                format!(
                    "timeline event at {} on «{}»: {}",
                    clip.start_us.display(),
                    track.name,
                    e.message
                ),
                e.hint,
            );
        }
    }

    fn fire_document(
        &mut self,
        run: &mut TlRun,
        track: &sd_model::timeline::Track,
        clip: &Clip,
        page_override: Option<u32>,
    ) -> Result<(), CommandError> {
        let slot = self.track_slot(track)?;
        let page = page_override.or(clip.page);
        match &clip.asset {
            Some(asset) => {
                let mut params = serde_json::json!({
                    "asset": asset, "action": "open", "page": page.unwrap_or(1),
                    "layer": track.layer.unwrap_or(1),
                });
                if let Some(s) = &track.screen {
                    params["screen"] = serde_json::Value::String(s.clone());
                }
                let mut cue = Cue::new(kinds::DOCUMENT, &clip.name).with_params(params);
                cue.id = synthetic_cue_id(&clip.id);
                self.exec_document(&cue)?;
                run.doc_slots.insert(slot);
                Ok(())
            }
            None => {
                let n = page.ok_or_else(|| CommandError::invalid("event has no page"))?;
                self.navigate(&slot, Nav::Goto(n))
            }
        }
    }

    fn fire_control(&mut self, clip: &Clip) -> Result<(), CommandError> {
        let mut errors = Vec::new();
        for m in &clip.messages {
            match serde_json::from_value::<ControlMessage>(m.clone()) {
                Ok(msg) => {
                    if let Err(e) = self.e.control.send(&msg) {
                        errors.push(e);
                    }
                }
                Err(e) => errors.push(format!("invalid message: {e}")),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(CommandError::new(
                ErrorCode::Unavailable,
                errors.join("; "),
                "Check the control target and network settings.",
            ))
        }
    }

    /// Mark the events before `pos` as history and restore the slide each document track
    /// would show at `pos` (chase).
    fn chase_events(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs) {
        run.fired.clear();
        for track in tl.tracks.iter().filter(|t| t.kind.is_event()) {
            let past = track.clips.partition_point(|c| c.start_us < pos);
            for c in &track.clips[..past] {
                run.fired.insert(c.id.clone());
            }
            if track.kind != TrackKind::Document || track.mute || past == 0 {
                continue;
            }
            let history = &track.clips[..past];
            if let Some(open_i) = history.iter().rposition(|c| c.asset.is_some()) {
                let page = history[open_i..]
                    .iter()
                    .rev()
                    .find_map(|c| c.page)
                    .unwrap_or(1);
                let open = history[open_i].clone();
                self.fire_event(run, track, &open, Some(page));
            } else if let Some(last) = history.last() {
                let last = last.clone();
                self.fire_event(run, track, &last, None);
            }
        }
    }

    fn clip_media_content(&self, clip: &Clip, pos: TimeUs) -> Result<LayerContent, CommandError> {
        let id = clip
            .asset
            .as_ref()
            .ok_or_else(|| CommandError::invalid("media clip without asset"))?;
        let asset = self
            .doc
            .asset(id)
            .ok_or_else(|| CommandError::not_found("asset", id.as_str()))?;
        let path = self.resolver.resolve(asset).ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("media file «{}» is missing", asset.display_name()),
                "Open Relink media to locate it, or replace the file.",
            )
        })?;
        Ok(match asset.kind {
            AssetKind::Image => LayerContent::Image { path },
            _ => LayerContent::Video {
                path,
                in_point: clip.offset_us + (pos - clip.start_us).clamp_non_negative(),
                out_point: Some(clip.offset_us + clip.duration_us),
                looping: LoopMode::Once,
                on_end: OnEnd::Hold,
                volume_db: clip.gain_db,
                mute: false,
            },
        })
    }

    /// Detach a slot from the cue that owned it (the timeline takes the layer over).
    fn take_slot_for_timeline(&mut self, slot: &LayerSlot) {
        if let Some(prev) = self.slot_owner.remove(slot) {
            if let Some(r) = self.runs.get_mut(&prev) {
                r.slots.retain(|s| s != slot);
            }
            if self
                .runs
                .get(&prev)
                .is_some_and(|r| r.state.is_active() && r.voices.is_empty() && r.slots.is_empty())
            {
                self.set_state(&prev, CueState::Stopped);
            }
        }
        self.docs.remove(slot);
        self.cancel_quiz_timer(slot);
    }

    fn sync_media(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs, force: bool) {
        for track in tl
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Media && !t.mute)
        {
            let current = track.clip_at(pos);
            let shown = run.media.get(&track.id).cloned();
            match (current, shown) {
                (Some(c), Some((sid, _))) if sid == c.id && !force => {}
                (Some(c), _) => {
                    let res = self.track_slot(track).and_then(|slot| {
                        let content = self.clip_media_content(c, pos)?;
                        let fresh = pos - c.start_us < TimeUs::from_millis(50);
                        let transition = if fresh && c.transition_us > TimeUs::ZERO {
                            Transition::Dissolve(Ramp::linear(c.transition_us))
                        } else {
                            Transition::Cut
                        };
                        self.take_slot_for_timeline(&slot);
                        self.remove_layer_media(&slot, Ramp::INSTANT);
                        self.e
                            .video
                            .show(&slot, content, transition)
                            .map_err(|e| CommandError::invalid(e.to_string()))?;
                        Ok(slot)
                    });
                    match res {
                        Ok(slot) => {
                            run.media.insert(track.id.clone(), (c.id.clone(), slot));
                        }
                        Err(e) => {
                            // Remember the failure so the alert is raised once per clip.
                            if let Ok(slot) = self.track_slot(track) {
                                run.media.insert(track.id.clone(), (c.id.clone(), slot));
                            }
                            self.alert(
                                AlertLevel::Error,
                                "timeline.media_failed",
                                format!("timeline «{}»: {}", tl.name, e.message),
                                e.hint,
                            );
                        }
                    }
                }
                (None, Some((_, slot))) => {
                    self.e.video.clear(&slot, Transition::Cut);
                    run.media.remove(&track.id);
                }
                (None, None) => {}
            }
            // VID-30: prepare the next clip shortly before it starts.
            let next = track.clips.partition_point(|c| c.start_us <= pos);
            if let Some(n) = track.clips.get(next) {
                if n.start_us - pos <= PREPARE_AHEAD && run.prepared.insert(n.id.clone()) {
                    if let (Ok(slot), Ok(content)) = (
                        self.track_slot(track),
                        self.clip_media_content(n, n.start_us),
                    ) {
                        let _ = self.e.video.prepare(&slot, &content);
                    }
                }
            }
        }
    }

    fn sync_audio(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs, cap: Option<TimeUs>) {
        // Forget voices that ended.
        let ended: Vec<_> = run
            .voices
            .iter()
            .filter(|(_, v)| !self.e.audio.is_alive(**v))
            .map(|(c, _)| c.clone())
            .collect();
        for c in ended {
            run.voices.remove(&c);
            run.done.insert(c);
        }
        let mut horizon = self.horizon(run, tl, pos);
        if let Some(c) = cap {
            horizon = horizon.min(c);
        }
        for track in tl
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio && !t.mute)
        {
            let range = track.range(pos, horizon.max(pos + TimeUs(1)));
            for clip in &track.clips[range] {
                if clip.end() <= pos
                    || run.voices.contains_key(&clip.id)
                    || run.done.contains(&clip.id)
                {
                    continue;
                }
                match self.start_clip_voice(run, track, clip, pos) {
                    Ok(v) => {
                        run.voices.insert(clip.id.clone(), v);
                    }
                    Err(e) => {
                        run.done.insert(clip.id.clone());
                        self.alert(
                            AlertLevel::Error,
                            "timeline.audio_failed",
                            format!("timeline «{}»: {}", tl.name, e.message),
                            e.hint,
                        );
                    }
                }
            }
        }
        // Clip volume envelopes.
        let live: Vec<(sd_model::timeline::ClipId, sd_core::engines::VoiceId)> =
            run.voices.iter().map(|(c, v)| (c.clone(), *v)).collect();
        for (cid, v) in live {
            let Some((_, clip)) = tl.clip(&cid) else {
                continue;
            };
            if clip.envelope.is_empty() || clip.start_us > pos {
                continue;
            }
            let db =
                clip.gain_db as f64 + evaluate(&clip.envelope, pos - clip.start_us).unwrap_or(0.0);
            let prev = run.envelope.insert(cid, db);
            if prev.is_none_or(|p| (p - db).abs() > 0.01) {
                self.e
                    .audio
                    .set_voice_gain(v, db as f32, Ramp::linear(AUTOMATION_RAMP));
            }
        }
    }

    fn start_clip_voice(
        &mut self,
        run: &TlRun,
        track: &sd_model::timeline::Track,
        clip: &Clip,
        pos: TimeUs,
    ) -> Result<sd_core::engines::VoiceId, CommandError> {
        let id = clip
            .asset
            .as_ref()
            .ok_or_else(|| CommandError::invalid("audio clip without asset"))?;
        let asset = self
            .doc
            .asset(id)
            .ok_or_else(|| CommandError::not_found("asset", id.as_str()))?;
        let path = self.resolver.resolve(asset).ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("media file «{}» is missing", asset.display_name()),
                "Open Relink media to locate it, or replace the file.",
            )
        })?;
        let bus = self
            .bus_id(track.bus.as_deref().unwrap_or("Music"))
            .or_else(|_| {
                self.doc
                    .buses
                    .master()
                    .map(|b| b.id.clone())
                    .ok_or_else(|| CommandError::not_found("bus", "Master"))
            })?;
        let mut spec = VoiceSpec::new(path, bus);
        let env0 =
            evaluate(&clip.envelope, (pos - clip.start_us).clamp_non_negative()).unwrap_or(0.0);
        spec.gain_db = clip.gain_db + env0 as f32;
        spec.end = Some(clip.offset_us + clip.duration_us);
        spec.fade_out = Ramp::new(clip.fade_out_us, clip.curve);
        if clip.start_us >= pos {
            // Scheduled ahead: sample-accurate start on the master clock (CLK-03).
            spec.at = Some(run.clock_at(clip.start_us));
            spec.start = clip.offset_us;
            spec.fade_in = Ramp::new(clip.fade_in_us, clip.curve);
        } else {
            // Joining a clip in the middle (seek, start from a marker).
            spec.start = clip.offset_us + (pos - clip.start_us);
            spec.fade_in = Ramp::linear(CUT_FADE);
        }
        self.e
            .audio
            .start(spec)
            .map_err(|e| CommandError::invalid(e.to_string()))
    }

    fn sync_automation(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs) {
        for track in tl
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Automation && !t.mute)
        {
            let (Some(target), Some(v)) = (&track.target, evaluate(&track.keyframes, pos)) else {
                continue;
            };
            let prev = run.automation.insert(track.id.clone(), v);
            if prev.is_some_and(|p| (p - v).abs() <= 1e-4) {
                continue;
            }
            let ramp = if prev.is_some() {
                Ramp::linear(AUTOMATION_RAMP)
            } else {
                Ramp::INSTANT
            };
            match target {
                AutomationTarget::BusGain { bus } => {
                    if let Ok(b) = self.bus_id(bus) {
                        self.e.audio.set_bus_gain(&b, v as f32, ramp);
                    }
                }
                AutomationTarget::LayerOpacity { screen, layer } => {
                    let l = LayerRef::Number((*layer).max(1) as usize);
                    if let Ok(slot) = self.resolve_slot(screen.as_deref(), &l) {
                        self.e
                            .video
                            .set_opacity(&slot, (v as f32).clamp(0.0, 1.0), ramp);
                    }
                }
                AutomationTarget::LayerVolume { screen, layer } => {
                    let l = LayerRef::Number((*layer).max(1) as usize);
                    if let Ok(slot) = self.resolve_slot(screen.as_deref(), &l) {
                        self.set_slot_volume(&slot, v as f32, ramp);
                    }
                }
            }
        }
    }

    fn seek_run(&mut self, run: &mut TlRun, tl: &Timeline, pos: TimeUs) {
        let now = self.now();
        for v in run.voices.values() {
            self.e.audio.stop(*v, Ramp::linear(CUT_FADE));
        }
        run.voices.clear();
        run.done.clear();
        run.prepared.clear();
        run.envelope.clear();
        run.automation.clear();
        run.anchor_clock = now;
        run.anchor_pos = pos;
        run.paused_pos = pos;
        run.last_pos = pos;
        self.chase_events(run, tl, pos);
        self.sync_media(run, tl, pos, true);
        if run.state != TlState::Playing {
            // Show the paused frame of the new position.
            for (_, slot) in run.media.values() {
                self.e.video.pause(slot);
            }
        }
    }

    fn pause_content(&mut self, run: &mut TlRun, tl: Option<&Timeline>, pos: TimeUs) {
        let fade = Ramp::linear(TimeUs::from_millis(50));
        let ids: Vec<_> = run.voices.keys().cloned().collect();
        for cid in ids {
            let Some(v) = run.voices.get(&cid).copied() else {
                continue;
            };
            let started = tl
                .and_then(|t| t.clip(&cid))
                .is_none_or(|(_, c)| c.start_us <= pos);
            if started {
                self.e.audio.pause(v, fade);
            } else {
                // Scheduled but not yet audible: drop it, it is rescheduled on resume.
                self.e.audio.stop(v, Ramp::INSTANT);
                run.voices.remove(&cid);
            }
        }
        for (_, slot) in run.media.values() {
            self.e.video.pause(slot);
        }
    }

    fn stop_content(&mut self, run: &TlRun, fade: Ramp) {
        for v in run.voices.values() {
            self.e.audio.stop(*v, fade);
        }
        let transition = if fade.duration > TimeUs::ZERO {
            Transition::Dissolve(fade)
        } else {
            Transition::Cut
        };
        for (_, slot) in run.media.values() {
            if !self.slot_owner.contains_key(slot) {
                self.e.video.clear(slot, transition);
            }
        }
        for slot in &run.doc_slots {
            let ours = self
                .slot_owner
                .get(slot)
                .is_some_and(|o| o.as_str().starts_with("timeline-clip:"));
            if ours {
                self.e.video.clear(slot, transition);
                self.slot_owner.remove(slot);
                self.docs.remove(slot);
                if self.presenter.as_ref() == Some(slot) {
                    self.presenter = None;
                }
            }
        }
    }

    // ───────────────────────────── telemetry ─────────────────────────────

    /// `timeline.<id>` telemetry slot: `{state, position_us, length_us, hold}` (UI playhead).
    fn publish_timeline(&mut self, id: &TimelineId, _force: bool) {
        let Some(hub) = self.telemetry.as_ref().map(|(h, _)| Arc::clone(h)) else {
            return;
        };
        let now = self.now();
        let Some(run) = self.tl.runs.get(id) else {
            return;
        };
        let len = self
            .doc
            .timeline_by_id(id)
            .map_or(TimeUs::ZERO, |t| t.length());
        hub.slot(&format!("timeline.{id}")).set(serde_json::json!({
            "state": run.state,
            "position_us": run.pos(now).as_micros(),
            "length_us": len.as_micros(),
            "hold": run.hold.as_ref().map(|m| m.as_str().to_owned()),
        }));
    }

    fn publish_stopped(&mut self, id: &TimelineId, pos: TimeUs) {
        let Some(hub) = self.telemetry.as_ref().map(|(h, _)| Arc::clone(h)) else {
            return;
        };
        let len = self
            .doc
            .timeline_by_id(id)
            .map_or(TimeUs::ZERO, |t| t.length());
        hub.slot(&format!("timeline.{id}")).set(serde_json::json!({
            "state": "stopped",
            "position_us": pos.as_micros(),
            "length_us": len.as_micros(),
            "hold": null,
        }));
    }
}

//! The Show Runner state machine (§14.2, §14.3, §14.7, §14.9).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use sd_core::engines::{
    AudioEngine, AudioEvent, DocEvent, DocumentEngine, LayerSlot, Ramp, Transition, VideoEngine,
    VideoEvent, VoiceId,
};
use sd_core::{RuntimeHandler, Snapshot};
use sd_model::command::CommandPayload as C;
use sd_model::cue::{ContinueMode, Cue, CueState};
use sd_model::entities::{Curve, RunMode};
use sd_model::event::{DocChange, RuntimeEvent};
use sd_model::ids::{AssetId, BusId, CueId, PlayerId, ScreenId, SequenceId};
use sd_model::{
    Alert, AlertLevel, Command, CommandError, CommandSource, CueRef, Document, ErrorCode, Event,
    TimeUs,
};

use crate::player::{PlayerController, PlayerCtx, PlayerOutcome};
use crate::{ControlOut, MediaResolver};

/// The engines the runner drives.
pub struct EngineSet {
    pub audio: Box<dyn AudioEngine>,
    pub video: Box<dyn VideoEngine>,
    pub docs: Box<dyn DocumentEngine>,
    pub control: Box<dyn ControlOut>,
    /// Plugin-provided cue kinds (M7); `None` = plugins disabled.
    pub plugins: Option<std::sync::Arc<dyn sd_core::engines::PluginCueEngine>>,
}

impl std::fmt::Debug for EngineSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EngineSet")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Timer {
    /// Pre-wait elapsed: execute the cue's action.
    Fire { cue: CueId },
    /// Timed cue (wait, fade, image with duration) completes.
    Finish { cue: CueId },
    /// Continue to the cue after `after` in `seq` (auto-continue / auto-follow).
    Next { seq: SequenceId, after: CueId },
    /// After a fade with `stop_when_done`.
    StopTarget { cue: CueId },
    /// Recurring tick for an active quiz timer countdown.
    QuizTick {
        cue: CueId,
        slot: LayerSlot,
        end_time: TimeUs,
    },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CueRun {
    pub state: CueState,
    pub seq: Option<SequenceId>,
    pub voices: Vec<VoiceId>,
    pub slots: Vec<LayerSlot>,
    /// Group children still running (start-all) or remaining (sequential).
    pub pending_children: Vec<CueId>,
    pub parent: Option<CueId>,
    /// Executed by a plugin (PLG-23).
    pub plugin: bool,
}

/// Document state per layer slot (DOC-16/17).
#[derive(Debug, Clone, PartialEq)]
pub struct DocState {
    pub edition: sd_model::event::DocEdition,
    pub asset: sd_model::ids::AssetId,
    pub page: u32,
    pub total: u32,
    pub black: bool,
    pub white: bool,
    pub on_end: crate::params::DocEnd,
    pub owner: Option<CueId>,
    /// DOC-13: transition used when navigating between pages.
    pub page_transition: sd_core::engines::Transition,
}
impl DocState {
    pub(crate) fn page_event(&self, slot: &LayerSlot) -> RuntimeEvent {
        RuntimeEvent::DocPage {
            target: format!("{}/{}", slot.screen, slot.layer + 1),
            asset: Some(self.asset.clone()),
            page: self.page,
            total: self.total,
            black: self.black,
            white: self.white,
            edition: self.edition.clone(),
        }
    }
}

/// Active quiz timer state per layer slot.
#[derive(Debug, Clone)]
pub struct QuizTimerState {
    pub cue_id: CueId,
    pub params: crate::quiz_timer::QuizTimerParams,
    pub remaining_sec: u32,
    pub duration_sec: u32,
    pub end_time: TimeUs,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ScreenFlags {
    pub blackout: bool,
    pub freeze: bool,
    pub test_pattern: bool,
}

/// Entry of the show log (RUN-08).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct LogEntry {
    pub at: TimeUs,
    pub source: String,
    pub what: String,
}

pub struct ShowRunner {
    pub(crate) e: EngineSet,
    pub(crate) resolver: Box<dyn MediaResolver>,
    pub(crate) doc: Snapshot,
    pub(crate) run_mode: RunMode,
    pub(crate) standby: HashMap<SequenceId, Option<CueId>>,
    /// The Cue List GO / next / prev act on (`transport.list`); `None` = the first Cue List.
    pub(crate) active_list: Option<SequenceId>,
    pub(crate) runs: HashMap<CueId, CueRun>,
    pub(crate) timers: BTreeMap<(TimeUs, u64), Timer>,
    timer_seq: u64,
    pub(crate) paused_at: Option<TimeUs>,
    pub(crate) players: HashMap<PlayerId, PlayerController>,
    pub(crate) docs: HashMap<LayerSlot, DocState>,
    pub(crate) quiz_timers: HashMap<LayerSlot, QuizTimerState>,
    /// DOC-31: the "document under control" for the clicker (`presenter` target).
    pub(crate) presenter: Option<LayerSlot>,
    pub(crate) slot_owner: HashMap<LayerSlot, CueId>,
    pub(crate) screens: HashMap<ScreenId, ScreenFlags>,
    pub(crate) armed: HashSet<CueId>,
    pub(crate) last_nav: Option<(String, TimeUs)>,
    pub(crate) out: Vec<Event>,
    log: Vec<LogEntry>,
    /// Optional telemetry sink for player positions (UI progress bars, ARC-14).
    pub(crate) telemetry: Option<(std::sync::Arc<sd_core::telemetry::TelemetryHub>, TimeUs)>,
    /// Playing timelines (TL-05).
    pub(crate) tl: crate::timeline::Timelines,
    /// What is on every layer slot (Screens workspace, `layer.*` commands).
    pub(crate) layer_media: HashMap<LayerSlot, crate::layers::LayerMedia>,
    /// Active slide movies, including silent GIF loops.
    pub(crate) slide_audio: HashMap<LayerSlot, Option<VoiceId>>,
    // Transport pause is independent of the screen's freeze flag.
    pub(crate) slide_paused: HashMap<LayerSlot, bool>,
    /// Telemetry keys `layer.<id>` published last time (cleared when emptied).
    pub(crate) layer_published: HashSet<String>,
    /// TRG-01 time-of-day / show-start triggers.
    pub(crate) triggers: crate::triggers::TriggerState,
    /// Video sound bookkeeping (VID-40).
    pub(crate) vs: crate::video_sound::VideoSoundState,
    /// TRG-03: the slide each layer slot last fired slide triggers for (a re-render of the
    /// same page — blackout toggle, "next" held on the last page — does not fire again).
    pub(crate) slide_fired: HashMap<LayerSlot, (AssetId, u32)>,
    /// TRG-03: slides whose triggers are being fired right now (breaks trigger loops such as
    /// a triggered cue reopening the same slide).
    slide_firing: HashSet<(AssetId, u32)>,
}

impl std::fmt::Debug for ShowRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShowRunner")
            .field("run_mode", &self.run_mode)
            .field("running", &self.runs.len())
            .finish()
    }
}

impl ShowRunner {
    pub fn new(engines: EngineSet, resolver: Box<dyn MediaResolver>, doc: Snapshot) -> Self {
        let mut r = Self {
            e: engines,
            resolver,
            run_mode: doc.project.settings.run_mode,
            doc,
            standby: HashMap::new(),
            active_list: None,
            runs: HashMap::new(),
            timers: BTreeMap::new(),
            timer_seq: 0,
            paused_at: None,
            players: HashMap::new(),
            docs: HashMap::new(),
            quiz_timers: HashMap::new(),
            presenter: None,
            slot_owner: HashMap::new(),
            screens: HashMap::new(),
            armed: HashSet::new(),
            last_nav: None,
            out: Vec::new(),
            log: Vec::new(),
            telemetry: None,
            tl: Default::default(),
            layer_media: HashMap::new(),
            slide_audio: HashMap::new(),
            slide_paused: HashMap::new(),
            layer_published: HashSet::new(),
            triggers: Default::default(),
            vs: Default::default(),
            slide_fired: HashMap::new(),
            slide_firing: HashSet::new(),
        };
        r.sync_document(&[DocChange::All]);
        r
    }

    // ───────────────────────────── accessors (UI, tests) ─────────────────────────────

    pub fn now(&self) -> TimeUs {
        self.e.audio.clock()
    }
    pub fn run_mode(&self) -> RunMode {
        self.run_mode
    }
    pub fn cue_state(&self, id: &CueId) -> CueState {
        self.runs.get(id).map(|r| r.state).unwrap_or_else(|| {
            if self.armed.contains(id) {
                CueState::Armed
            } else {
                CueState::Idle
            }
        })
    }
    pub fn standby(&self, seq: &SequenceId) -> Option<&CueId> {
        self.standby.get(seq).and_then(Option::as_ref)
    }
    /// Standby of the active Cue List.
    pub fn main_standby(&self) -> Option<&CueId> {
        self.active_seq()
            .and_then(|s| self.standby.get(&s).and_then(Option::as_ref))
    }
    /// The Cue List GO acts on: the one chosen with `transport.list`, else the first one.
    pub fn active_seq(&self) -> Option<SequenceId> {
        self.doc
            .cue_list_or_main(self.active_list.as_ref())
            .map(|s| s.id.clone())
    }
    /// Make `seq` the active Cue List (no-op if it already is); arms its upcoming cues.
    pub(crate) fn set_active_list(&mut self, seq: &SequenceId) {
        if self.active_list.as_ref() == Some(seq) {
            return;
        }
        self.active_list = Some(seq.clone());
        self.emit(RuntimeEvent::ActiveCueList {
            sequence: Some(seq.clone()),
        });
        self.arm_upcoming();
    }
    pub fn player(&self, id: &PlayerId) -> Option<&PlayerController> {
        self.players.get(id)
    }
    pub fn doc_state(&self, slot: &LayerSlot) -> Option<&DocState> {
        self.docs.get(slot)
    }
    pub fn presenter_doc(&self) -> Option<&DocState> {
        self.presenter.as_ref().and_then(|s| self.docs.get(s))
    }
    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }
    pub fn show_log(&self) -> &[LogEntry] {
        &self.log
    }
    pub fn audio(&self) -> &dyn AudioEngine {
        &*self.e.audio
    }
    pub fn video(&self) -> &dyn VideoEngine {
        &*self.e.video
    }

    /// Publish player positions into `hub` (slot `player.<id>`, ≈ 20 Hz) for UIs and remotes:
    /// `{"state", "item", "position_us", "duration_us", "stop_after_current"}`.
    pub fn set_telemetry(&mut self, hub: std::sync::Arc<sd_core::telemetry::TelemetryHub>) {
        self.telemetry = Some((hub, TimeUs::ZERO));
    }

    fn publish_player_telemetry(&mut self) {
        let now = self.e.audio.clock();
        let Some((hub, last)) = self.telemetry.as_mut() else {
            return;
        };
        if now.saturating_sub(*last) < TimeUs::from_millis(50) {
            return;
        }
        *last = now;
        for (id, p) in &self.players {
            let voice = p.current_voice();
            let pos = voice.and_then(|v| self.e.audio.position(v));
            let dur = voice.and_then(|v| self.e.audio.duration(v));
            let state = match p.state() {
                crate::player::PlayState::Stopped => "stopped",
                crate::player::PlayState::Playing => "playing",
                crate::player::PlayState::Paused => "paused",
            };
            hub.slot(&format!("player.{}", id.as_str()))
                .set(serde_json::json!({
                    "state": state,
                    "item": p.current_item().or(p.standby_item()).map(|i| i.as_str().to_owned()),
                    "position_us": pos.map(TimeUs::as_micros),
                    "duration_us": dur.map(TimeUs::as_micros),
                    "stop_after_current": p.stop_after_current(),
                    "playlist_modes":p.mode_overrides(),
                }));
        }
        let hub = std::sync::Arc::clone(hub);
        let slide = self
            .presenter_doc()
            .map(|d| serde_json::json!({"page":d.page,"total":d.total}))
            .unwrap_or_default();
        let slot = hub.slot("presenter.slide");
        if slot.get().as_deref() != Some(&slide) {
            slot.set(slide);
        }
        self.publish_layer_telemetry(&hub);
    }

    // ───────────────────────────── helpers ─────────────────────────────

    pub(crate) fn emit(&mut self, ev: RuntimeEvent) {
        self.out.push(Event::RuntimeChanged(ev));
    }
    pub(crate) fn alert(
        &mut self,
        level: AlertLevel,
        code: &str,
        msg: impl Into<String>,
        hint: impl Into<String>,
    ) {
        self.out.push(Event::Alert(
            Alert::new(level, code, msg, hint).with_source("show"),
        ));
    }
    pub(crate) fn set_state(&mut self, cue: &CueId, state: CueState) {
        let run = self.runs.entry(cue.clone()).or_default();
        if run.state != state {
            run.state = state;
            self.out.push(Event::RuntimeChanged(RuntimeEvent::CueState {
                cue: cue.clone(),
                state,
            }));
        }
    }
    pub(crate) fn schedule(&mut self, at: TimeUs, t: Timer) {
        self.timer_seq += 1;
        self.timers.insert((at, self.timer_seq), t);
    }
    pub(crate) fn find_cue(&self, id: &CueId) -> Option<(SequenceId, Cue)> {
        self.doc
            .sequences
            .iter()
            .find_map(|s| s.find(id).map(|c| (s.id.clone(), c.clone())))
    }
    pub(crate) fn resolve_cue(&self, r: &CueRef) -> Result<(SequenceId, Cue), CommandError> {
        match r {
            CueRef::Id { id } => self
                .find_cue(id)
                .ok_or_else(|| CommandError::not_found("cue", id.as_str())),
            // Numbers may repeat across Cue Lists: the active list wins.
            CueRef::Number { number } => {
                let active = self.active_seq();
                let active = active.as_ref().and_then(|a| self.doc.sequence(a));
                active
                    .into_iter()
                    .chain(self.doc.sequences.iter())
                    .find_map(|s| s.find_by_number(number).map(|c| (s.id.clone(), c.clone())))
                    .ok_or_else(|| CommandError::not_found("cue", number))
            }
        }
    }
    fn top_level(&self, seq: &SequenceId) -> Vec<Cue> {
        self.doc
            .sequence(seq)
            .map(|s| s.children.clone())
            .unwrap_or_default()
    }
    /// Next enabled top-level cue after `after` (or the first one).
    pub(crate) fn next_cue(&self, seq: &SequenceId, after: Option<&CueId>) -> Option<Cue> {
        let list = self.top_level(seq);
        let start = match after {
            None => 0,
            Some(a) => list
                .iter()
                .position(|c| &c.id == a)
                .map_or(list.len(), |i| i + 1),
        };
        list.into_iter().skip(start).find(|c| c.enabled)
    }
    pub(crate) fn player_ctx_run<T>(
        &mut self,
        id: &PlayerId,
        f: impl FnOnce(&mut PlayerController, &mut PlayerCtx<'_>) -> T,
    ) -> Option<T> {
        let mut pc = self.players.remove(id)?;
        let mut events = Vec::new();
        let res = {
            let mut ctx = PlayerCtx {
                doc: &self.doc,
                audio: &mut *self.e.audio,
                resolver: &*self.resolver,
                events: &mut events,
            };
            f(&mut pc, &mut ctx)
        };
        self.players.insert(id.clone(), pc);
        self.out.extend(events);
        Some(res)
    }
    pub(crate) fn player_id(&self, key: &str) -> Result<PlayerId, CommandError> {
        self.doc
            .player(key)
            .map(|p| p.id.clone())
            .ok_or_else(|| CommandError::not_found("player", key))
    }
    pub(crate) fn bus_id(&self, key: &str) -> Result<BusId, CommandError> {
        self.doc
            .buses
            .by_name_or_id(key)
            .map(|b| b.id.clone())
            .ok_or_else(|| CommandError::not_found("bus", key))
    }
    pub(crate) fn screen_id(&self, key: &str) -> Result<ScreenId, CommandError> {
        self.doc
            .screen(key)
            .map(|s| s.id.clone())
            .ok_or_else(|| CommandError::not_found("screen", key))
    }

    // ───────────────────────────── document sync ─────────────────────────────

    fn sync_document(&mut self, changes: &[DocChange]) {
        let all = changes.contains(&DocChange::All);
        if all
            || changes
                .iter()
                .any(|c| matches!(c, DocChange::Buses | DocChange::Outputs))
        {
            if let Err(e) = self.e.audio.configure(&self.doc.buses, &self.doc.outputs) {
                self.alert(
                    AlertLevel::Error,
                    "audio.configure",
                    e.to_string(),
                    "Check audio devices in Settings.",
                );
            } else if let Some((hub, _)) = &self.telemetry {
                hub.bus_gains
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
            }
        }
        if all
            || changes.iter().any(|c| {
                matches!(
                    c,
                    DocChange::Screens | DocChange::Screen(_) | DocChange::Outputs
                )
            })
        {
            if let Err(e) = self.e.video.configure(&self.doc.screens, &self.doc.outputs) {
                self.alert(
                    AlertLevel::Error,
                    "video.configure",
                    e.to_string(),
                    "Check displays in Settings.",
                );
            }
        }
        // Players: add new, drop removed, keep running ones.
        let ids: Vec<_> = self.doc.players.iter().map(|p| p.id.clone()).collect();
        self.players.retain(|k, _| ids.contains(k));
        for p in self.doc.players.clone() {
            self.players
                .entry(p.id.clone())
                .or_insert_with(|| PlayerController::new(&p));
        }
        // Active Cue List: pinned to a concrete list; when it is removed (or on load) the
        // first Cue List becomes active.
        let valid = self
            .active_list
            .as_ref()
            .is_some_and(|a| self.doc.cue_lists().any(|s| &s.id == a));
        if !valid {
            let first = self.doc.main_cue_list().map(|s| s.id.clone());
            if first != self.active_list {
                self.active_list = first.clone();
                self.emit(RuntimeEvent::ActiveCueList { sequence: first });
            }
        }
        self.standby
            .retain(|k, _| self.doc.sequences.iter().any(|s| &s.id == k));
        // Standby: initialise to the first cue; drop pointers to removed cues.
        for s in self.doc.sequences.clone() {
            let valid = self
                .standby
                .get(&s.id)
                .and_then(Option::as_ref)
                .is_some_and(|c| s.find(c).is_some());
            if !valid {
                let first = self.next_cue(&s.id, None).map(|c| c.id);
                self.standby.insert(s.id.clone(), first.clone());
                self.emit(RuntimeEvent::Standby {
                    sequence: s.id.clone(),
                    cue: first,
                });
            }
        }
        self.arm_upcoming();
    }

    pub(crate) fn presentation_progress(&mut self, asset: &AssetId, progress: f32, done: bool) {
        self.out.push(Event::JobProgress {
            job: sd_model::ids::JobId::from_raw(format!("presentation:{asset}")),
            label: self
                .doc
                .asset(asset)
                .map(|a| a.display_name().to_owned())
                .unwrap_or_default(),
            progress,
            done,
            error: None,
        });
    }

    // ───────────────────────────── GO & continue ─────────────────────────────

    pub(crate) fn go(&mut self, source: &CommandSource) -> Result<(), CommandError> {
        let seq = self
            .active_seq()
            .ok_or_else(|| CommandError::not_found("cue list", "main"))?;
        let cue_id = self.standby(&seq).cloned().ok_or_else(|| {
            CommandError::new(
                ErrorCode::InvalidArgument,
                "nothing is on standby",
                "Select the cue to run next, or the end of the list was reached.",
            )
        })?;
        let (_, cue) = self
            .find_cue(&cue_id)
            .ok_or_else(|| CommandError::not_found("cue", cue_id.as_str()))?;
        self.record(source, format!("GO {} «{}»", cue.number, cue.name));
        self.start_in_sequence(&seq, &cue);
        self.fire_show_start_triggers();
        Ok(())
    }

    /// Start a top-level cue of a sequence, move standby and schedule continuation.
    pub(crate) fn start_in_sequence(&mut self, seq: &SequenceId, cue: &Cue) {
        let next = self.next_cue(seq, Some(&cue.id)).map(|c| c.id);
        self.standby.insert(seq.clone(), next.clone());
        self.emit(RuntimeEvent::Standby {
            sequence: seq.clone(),
            cue: next,
        });
        self.start_cue(cue, Some(seq.clone()), None);
        if self.run_mode != RunMode::Manual && cue.continue_mode == ContinueMode::AutoContinue {
            let at = self.now() + cue.timing.pre_wait_us + cue.timing.post_wait_us;
            self.schedule(
                at,
                Timer::Next {
                    seq: seq.clone(),
                    after: cue.id.clone(),
                },
            );
        }
        self.arm_upcoming();
    }

    /// BRD-02 / BRD-08: Launch a board column by index on the specified (or first) Board sequence.
    pub(crate) fn launch_board_column(
        &mut self,
        board: Option<&SequenceId>,
        column: usize,
        src: &CommandSource,
    ) -> Result<(), CommandError> {
        let b = match board {
            Some(id) => self
                .doc
                .sequence(id)
                .ok_or_else(|| CommandError::not_found("sequence", id.as_str()))?,
            None => self
                .doc
                .sequences
                .iter()
                .find(|s| s.kind == sd_model::cue::SequenceKind::Board)
                .ok_or_else(|| CommandError::not_found("sequence", "board"))?,
        };
        let col_cue = b.children.get(column).ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!(
                    "column index {column} out of range (board has {} columns)",
                    b.children.len()
                ),
                "Pick an existing column index",
            )
        })?;
        let col_cue = col_cue.clone();
        let seq_id = b.id.clone();
        self.record(
            src,
            format!("board column {} «{}»", col_cue.number, col_cue.name),
        );
        self.start_in_sequence(&seq_id, &col_cue);
        Ok(())
    }

    fn continue_after(&mut self, seq: &SequenceId, after: &CueId) {
        let Some(next) = self.next_cue(seq, Some(after)) else {
            return;
        };
        // Only continue if standby still points at it (the operator may have moved it).
        if self.standby(seq) != Some(&next.id) {
            return;
        }
        if next.hold && self.run_mode != RunMode::Auto {
            return; // CUE-03: wait for GO.
        }
        self.start_in_sequence(seq, &next);
    }

    /// Begin a cue: pre-wait, then execute (CUE-01).
    pub(crate) fn start_cue(&mut self, cue: &Cue, seq: Option<SequenceId>, parent: Option<CueId>) {
        if !cue.enabled {
            return;
        }
        let run = self.runs.entry(cue.id.clone()).or_default();
        run.seq = seq;
        run.parent = parent;
        run.voices.clear();
        run.slots.clear();
        self.set_state(&cue.id, CueState::Running);
        if cue.timing.pre_wait_us > TimeUs::ZERO {
            let at = self.now() + cue.timing.pre_wait_us;
            self.schedule(
                at,
                Timer::Fire {
                    cue: cue.id.clone(),
                },
            );
        } else {
            self.execute(cue);
        }
    }

    /// The cue's action completed (media ended, wait elapsed, …).
    pub(crate) fn finish_cue(&mut self, id: &CueId, state: CueState) {
        let Some(run) = self.runs.get(id).cloned() else {
            return;
        };
        if !run.state.is_active() {
            return;
        }
        self.set_state(id, state);
        if let Some(r) = self.runs.get_mut(id) {
            r.voices.clear();
        }
        // auto-follow (CUE-02)
        if let (Some(seq), Some((_, cue))) = (run.seq.clone(), self.find_cue(id)) {
            if run.parent.is_none()
                && self.run_mode != RunMode::Manual
                && cue.continue_mode == ContinueMode::AutoFollow
            {
                let at = self.now() + cue.timing.post_wait_us;
                self.schedule(
                    at,
                    Timer::Next {
                        seq,
                        after: id.clone(),
                    },
                );
            }
        }
        if let Some(parent) = run.parent {
            self.child_finished(&parent, id);
        }
        self.fire_cue_finished_triggers(id);
    }

    fn fire_cue_finished_triggers(&mut self, finished: &CueId) {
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
                c.triggers.iter().any(
                    |t| matches!(t, sd_model::cue::Trigger::CueFinished { cue } if cue == finished),
                )
            })
            .collect();
        for (seq, c) in targets {
            self.start_cue(&c, Some(seq), None);
        }
    }

    /// TRG-03: `slot` now shows `page` of `asset`; start the cues waiting for that slide.
    /// Fires once per slide reached (not on re-renders), never in Manual mode, and not
    /// recursively for a slide whose triggers are already being fired.
    pub(crate) fn fire_slide_triggers(&mut self, slot: &LayerSlot, asset: &AssetId, page: u32) {
        let key = (asset.clone(), page);
        if self.slide_fired.get(slot) == Some(&key) {
            return;
        }
        self.slide_fired.insert(slot.clone(), key.clone());
        if self.run_mode == RunMode::Manual || self.slide_firing.contains(&key) {
            return;
        }
        let targets: Vec<(SequenceId, Cue)> = self
            .doc
            .sequences
            .iter()
            .flat_map(|s| {
                s.all_cues()
                    .into_iter()
                    .filter(|c| c.enabled)
                    .map(move |c| (s.id.clone(), c.clone()))
            })
            .filter(|(_, c)| {
                let matches_trigger = c.triggers.iter().any(|t| match t {
                    sd_model::cue::Trigger::Slide { slide, asset: a } => {
                        *slide == page && a.as_ref().is_none_or(|a| a == asset)
                    }
                    _ => false,
                });
                let matches_param = c
                    .params
                    .get("trigger_slide")
                    .and_then(|v| {
                        v.as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u32>().ok()))
                    })
                    .is_some_and(|s| s == page);
                matches_trigger || matches_param
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        self.slide_firing.insert(key.clone());
        for (seq, c) in targets {
            self.record(
                &CommandSource::Internal,
                format!("trigger: slide {page} → {} «{}»", c.number, c.name),
            );
            self.start_cue(&c, Some(seq), None);
        }
        self.slide_firing.remove(&key);
    }

    // ───────────────────────────── stop / pause / panic ─────────────────────────────

    pub(crate) fn stop_cue(&mut self, id: &CueId, fade: Ramp) {
        let Some(run) = self.runs.get(id).cloned() else {
            return;
        };
        if !run.state.is_active() {
            return;
        }
        for v in &run.voices {
            self.e.audio.stop(*v, fade);
        }
        if run.plugin {
            if let Some(p) = &self.e.plugins {
                p.stop(id);
            }
        }
        for s in &run.slots {
            if self.slot_owner.get(s) == Some(id) {
                let t = if fade.duration > TimeUs::ZERO {
                    sd_core::engines::Transition::Dissolve(fade)
                } else {
                    sd_core::engines::Transition::Cut
                };
                self.e.video.clear(s, t);
                self.slot_owner.remove(s);
                self.docs.remove(s);
                self.quiz_timers.remove(s);
                self.remove_layer_media(s, fade);
            }
        }
        for c in &run.pending_children {
            self.stop_cue(c, fade);
        }
        self.timeline_cue_stopped(id, fade);
        self.timers
            .retain(|_, t| !matches!(t, Timer::Fire { cue } | Timer::Finish { cue } | Timer::QuizTick { cue, .. } if cue == id));
        self.quiz_timers.retain(|_, q| &q.cue_id != id);
        self.set_state(id, CueState::Stopped);
    }

    fn stop_all(&mut self, fade: Ramp, players_too: bool) {
        let active: Vec<CueId> = self
            .runs
            .iter()
            .filter(|(_, r)| r.state.is_active())
            .map(|(k, _)| k.clone())
            .collect();
        for id in active {
            self.stop_cue(&id, fade);
        }
        self.timers.clear();
        for slot in self.quiz_timers.keys() {
            self.e.video.clear(
                slot,
                if fade.duration > TimeUs::ZERO {
                    sd_core::engines::Transition::Dissolve(fade)
                } else {
                    sd_core::engines::Transition::Cut
                },
            );
        }
        self.quiz_timers.clear();
        self.timelines_stop_all(fade);
        self.clear_manual_layers(fade);
        self.slide_paused.clear();
        for (slot, voice) in std::mem::take(&mut self.slide_audio) {
            if let Some(v) = voice {
                self.e.audio.stop(v, fade);
            }
            self.e.video.clear(&slot, Transition::Cut);
            self.docs.remove(&slot);
        }
        if players_too {
            let ids: Vec<_> = self.players.keys().cloned().collect();
            for id in ids {
                self.player_ctx_run(&id, |p, ctx| {
                    p.stop(ctx, Some(fade.duration), fade.duration == TimeUs::ZERO)
                });
            }
        }
        self.paused_at = None;
    }

    /// RUN-05: soft = fade all sound over 1.5 s + blackout; hard = immediate.
    fn panic(&mut self, hard: bool, source: &CommandSource) {
        self.record(
            source,
            format!("PANIC ({})", if hard { "hard" } else { "soft" }),
        );
        let fade = if hard {
            Ramp::INSTANT
        } else {
            Ramp::new(TimeUs::from_millis(1_500), Curve::SCurve)
        };
        self.stop_all(fade, true);
        let screens: Vec<_> = self.doc.screens.iter().map(|s| s.id.clone()).collect();
        for s in screens {
            self.e.video.blackout(&s, true, fade);
            self.screens.entry(s.clone()).or_default().blackout = true;
            self.emit_screen(&s);
        }
        self.emit(RuntimeEvent::Panic { hard });
    }

    /// RUN-04: pause everything, keeping relative positions.
    fn pause_all(&mut self) {
        if self.paused_at.is_some() {
            return;
        }
        self.paused_at = Some(self.now());
        let fade = Ramp::new(TimeUs::from_millis(300), Curve::SCurve);
        let runs: Vec<_> = self
            .runs
            .iter()
            .filter(|(_, r)| r.state == CueState::Running)
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect();
        for (id, r) in runs {
            for v in &r.voices {
                self.e.audio.pause(*v, fade);
            }
            for s in &r.slots {
                self.pause_slot(s, true);
            }
            if r.plugin {
                if let Some(p) = &self.e.plugins {
                    p.pause(&id);
                }
            }
            self.set_state(&id, CueState::Paused);
        }
        let ids: Vec<_> = self.players.keys().cloned().collect();
        for id in ids {
            self.player_ctx_run(&id, |p, ctx| p.pause(ctx, Some(fade.duration)));
        }
        self.timelines_pause_all();
        self.pause_manual_layers(true);
        for slot in self.slide_audio.keys().cloned().collect::<Vec<_>>() {
            if !self
                .runs
                .values()
                .any(|r| r.state == CueState::Paused && r.slots.contains(&slot))
            {
                self.pause_slot(&slot, true);
            }
        }
        self.emit(RuntimeEvent::GlobalPause { paused: true });
    }

    fn resume_all(&mut self) {
        let Some(at) = self.paused_at.take() else {
            return;
        };
        let shift = self.now() - at;
        let timers = std::mem::take(&mut self.timers);
        self.timers = timers
            .into_iter()
            .map(|((t, n), v)| {
                let v = match v {
                    // The countdown's deadline moves with the pause too.
                    Timer::QuizTick {
                        cue,
                        slot,
                        end_time,
                    } => Timer::QuizTick {
                        cue,
                        slot,
                        end_time: end_time + shift,
                    },
                    other => other,
                };
                ((t + shift, n), v)
            })
            .collect();
        for q in self.quiz_timers.values_mut() {
            q.end_time = q.end_time + shift;
        }
        let fade = Ramp::new(TimeUs::from_millis(300), Curve::SCurve);
        let runs: Vec<_> = self
            .runs
            .iter()
            .filter(|(_, r)| r.state == CueState::Paused)
            .map(|(k, r)| (k.clone(), r.clone()))
            .collect();
        for (id, r) in runs {
            for v in &r.voices {
                self.e.audio.resume(*v, fade);
            }
            for s in &r.slots {
                self.pause_slot(s, false);
            }
            if r.plugin {
                if let Some(p) = &self.e.plugins {
                    p.resume(&id);
                }
            }
            self.set_state(&id, CueState::Running);
        }
        let ids: Vec<_> = self.players.keys().cloned().collect();
        for id in ids {
            self.player_ctx_run(&id, |p, ctx| p.resume(ctx));
        }
        self.timelines_resume_all();
        self.pause_manual_layers(false);
        for slot in self.slide_audio.keys().cloned().collect::<Vec<_>>() {
            if !self
                .runs
                .values()
                .any(|r| r.state == CueState::Running && r.slots.contains(&slot))
            {
                self.pause_slot(&slot, false);
            }
        }
        self.emit(RuntimeEvent::GlobalPause { paused: false });
    }

    pub(crate) fn emit_screen(&mut self, s: &ScreenId) {
        let f = self.screens.get(s).copied().unwrap_or_default();
        self.emit(RuntimeEvent::ScreenState {
            screen: s.clone(),
            blackout: f.blackout,
            freeze: f.freeze,
            test_pattern: f.test_pattern,
        });
    }

    pub(crate) fn record(&mut self, source: &CommandSource, what: String) {
        let at = self.now();
        self.log.push(LogEntry {
            at,
            source: source.to_string(),
            what,
        });
        if self.log.len() > 10_000 {
            self.log.drain(..1_000);
        }
    }

    // ───────────────────────────── arming (CUE-05) ─────────────────────────────

    pub(crate) fn arm_upcoming(&mut self) {
        let Some(seq) = self.active_seq() else {
            return;
        };
        let n = self.doc.project.settings.arm_lookahead as usize;
        let mut cur = self.standby(&seq).cloned();
        let mut upcoming = Vec::new();
        if let Some(c) = cur
            .as_ref()
            .and_then(|id| self.find_cue(id))
            .map(|(_, c)| c)
        {
            upcoming.push(c);
        }
        while upcoming.len() < n {
            let Some(next) = self.next_cue(&seq, cur.as_ref()) else {
                break;
            };
            cur = Some(next.id.clone());
            upcoming.push(next);
        }
        for cue in upcoming {
            if self.armed.contains(&cue.id)
                || self.runs.get(&cue.id).is_some_and(|r| r.state.is_active())
            {
                continue;
            }
            match self.arm(&cue) {
                Ok(()) => {
                    self.armed.insert(cue.id.clone());
                    self.out.push(Event::RuntimeChanged(RuntimeEvent::CueState {
                        cue: cue.id.clone(),
                        state: CueState::Armed,
                    }));
                }
                Err(e) => {
                    self.set_state(&cue.id, CueState::Broken);
                    self.alert(
                        AlertLevel::Warning,
                        "cue.arm_failed",
                        format!("cue {} «{}»: {}", cue.number, cue.name, e.message),
                        e.hint,
                    );
                }
            }
        }
    }

    fn handle_inner(&mut self, cmd: &Command) -> Result<(), CommandError> {
        let src = &cmd.source;
        match &cmd.payload {
            C::Go => self.go_or_release(src)?,
            C::PauseAll => self.pause_all(),
            C::ResumeAll => self.resume_all(),
            C::StopAll { fade_us } => {
                self.record(src, "STOP ALL".into());
                let f = fade_us.unwrap_or(self.doc.project.settings.default_fade_us);
                self.stop_all(Ramp::new(f, Curve::SCurve), true);
            }
            C::Panic { hard } => self.panic(*hard, src),
            C::StandbyNext | C::StandbyPrev => {
                let seq = self
                    .active_seq()
                    .ok_or_else(|| CommandError::not_found("cue list", "main"))?;
                let list = self.top_level(&seq);
                let cur = self
                    .standby(&seq)
                    .and_then(|id| list.iter().position(|c| &c.id == id));
                let new = match (&cmd.payload, cur) {
                    (C::StandbyNext, Some(i)) => list.iter().skip(i + 1).find(|c| c.enabled),
                    (C::StandbyNext, None) => None,
                    (_, Some(i)) => list[..i].iter().rev().find(|c| c.enabled),
                    (_, None) => list.iter().rev().find(|c| c.enabled),
                }
                .map(|c| c.id.clone());
                if new.is_some() {
                    self.standby.insert(seq.clone(), new.clone());
                    self.emit(RuntimeEvent::Standby {
                        sequence: seq,
                        cue: new,
                    });
                    self.arm_upcoming();
                }
            }
            C::SetStandby { sequence, cue } => {
                let (seq, c) = self.resolve_cue(cue)?;
                let seq = sequence.clone().unwrap_or(seq);
                // Putting a cue of another list on standby makes that list active.
                if self.doc.cue_lists().any(|s| s.id == seq) {
                    self.set_active_list(&seq);
                }
                self.standby.insert(seq.clone(), Some(c.id.clone()));
                self.emit(RuntimeEvent::Standby {
                    sequence: seq,
                    cue: Some(c.id),
                });
                self.arm_upcoming();
            }
            C::SetActiveCueList { sequence } => {
                if !self.doc.cue_lists().any(|s| &s.id == sequence) {
                    return Err(CommandError::not_found("cue list", sequence.as_str()));
                }
                self.set_active_list(sequence);
            }
            C::SetRunMode { mode } => {
                self.run_mode = *mode;
                self.emit(RuntimeEvent::RunMode { mode: *mode });
            }
            C::SetAppMode { .. } => {}
            C::CueStart { cue } => {
                let (seq, c) = self.resolve_cue(cue)?;
                self.record(src, format!("start {} «{}»", c.number, c.name));
                if self
                    .doc
                    .sequence(&seq)
                    .is_some_and(|s| s.children.iter().any(|x| x.id == c.id))
                {
                    self.start_in_sequence(&seq, &c);
                } else {
                    self.start_cue(&c, Some(seq), None);
                }
            }
            C::CueStop { cue, fade_us, hard } => {
                let (_, c) = self.resolve_cue(cue)?;
                let ramp = if *hard {
                    Ramp::INSTANT
                } else {
                    Ramp::new(
                        fade_us.unwrap_or(self.doc.project.settings.default_fade_us),
                        Curve::SCurve,
                    )
                };
                self.stop_cue(&c.id, ramp);
            }
            C::CuePause { cue } => {
                let (_, c) = self.resolve_cue(cue)?;
                if let Some(r) = self
                    .runs
                    .get(&c.id)
                    .cloned()
                    .filter(|r| r.state == CueState::Running)
                {
                    for v in &r.voices {
                        self.e
                            .audio
                            .pause(*v, Ramp::linear(TimeUs::from_millis(100)));
                    }
                    for s in &r.slots {
                        self.pause_slot(s, true);
                    }
                    if r.plugin {
                        if let Some(p) = &self.e.plugins {
                            p.pause(&c.id);
                        }
                    }
                    self.timeline_cue_paused(&c.id, true);
                    self.set_state(&c.id, CueState::Paused);
                }
            }
            C::CueResume { cue } => {
                let (_, c) = self.resolve_cue(cue)?;
                if let Some(r) = self
                    .runs
                    .get(&c.id)
                    .cloned()
                    .filter(|r| r.state == CueState::Paused)
                {
                    for v in &r.voices {
                        self.e
                            .audio
                            .resume(*v, Ramp::linear(TimeUs::from_millis(100)));
                    }
                    for s in &r.slots {
                        self.pause_slot(s, false);
                    }
                    if r.plugin {
                        if let Some(p) = &self.e.plugins {
                            p.resume(&c.id);
                        }
                    }
                    self.timeline_cue_paused(&c.id, false);
                    self.set_state(&c.id, CueState::Running);
                }
            }
            C::CueArm { cue } => {
                let (_, c) = self.resolve_cue(cue)?;
                self.arm(&c)?;
                self.armed.insert(c.id.clone());
                self.out.push(Event::RuntimeChanged(RuntimeEvent::CueState {
                    cue: c.id,
                    state: CueState::Armed,
                }));
            }
            C::CueDisarm { cue } => {
                let (_, c) = self.resolve_cue(cue)?;
                self.armed.remove(&c.id);
                self.set_state(&c.id, CueState::Idle);
            }
            C::CueGoto { cue } => {
                let (seq, c) = self.resolve_cue(cue)?;
                self.record(src, format!("goto {} «{}» (chase)", c.number, c.name));
                if self.doc.cue_lists().any(|s| s.id == seq) {
                    self.set_active_list(&seq);
                }
                self.chase_to(&seq, &c.id);
            }
            C::BoardColumnLaunch { board, column } => {
                self.launch_board_column(board.as_ref(), *column, src)?;
            }
            C::Action { name, args } if name == "board.column.launch" => {
                let col =
                    args.get("column").and_then(|v| v.as_u64()).ok_or_else(|| {
                        CommandError::invalid("`column` (0-based index) is required")
                    })? as usize;
                let board_id = args
                    .get("board")
                    .and_then(|v| v.as_str())
                    .map(sd_model::ids::SequenceId::from_raw);
                self.launch_board_column(board_id.as_ref(), col, src)?;
            }
            C::TimelineRuntime(t) => self.timeline_command(t, src)?,
            other => self.handle_media_command(other, src)?,
        }
        Ok(())
    }

    fn process_timers(&mut self) {
        if self.paused_at.is_some() {
            return;
        }
        let now = self.now();
        while let Some((&key, _)) = self.timers.first_key_value() {
            if key.0 > now {
                break;
            }
            let Some(t) = self.timers.remove(&key) else {
                break;
            };
            match t {
                Timer::Fire { cue } => {
                    if let Some((_, c)) = self.find_cue(&cue) {
                        if self
                            .runs
                            .get(&cue)
                            .is_some_and(|r| r.state == CueState::Running)
                        {
                            self.execute(&c);
                        }
                    }
                }
                Timer::Finish { cue } => self.finish_cue(&cue, CueState::Finished),
                Timer::Next { seq, after } => self.continue_after(&seq, &after),
                Timer::StopTarget { cue } => self.fade_stop_target(&cue),
                Timer::QuizTick {
                    cue,
                    slot,
                    end_time,
                } => {
                    let is_active = self
                        .quiz_timers
                        .get(&slot)
                        .is_some_and(|st| st.end_time == end_time);
                    if is_active {
                        let now = self.now();
                        if now >= end_time {
                            self.render_quiz_timer(&cue, &slot, 0);
                            if let Some(st) = self.quiz_timers.get_mut(&slot) {
                                st.remaining_sec = 0;
                            }
                            self.finish_cue(&cue, CueState::Finished);
                            self.quiz_timers.remove(&slot);
                        } else {
                            let remaining = ((end_time.0 - now.0).max(0) / 1_000_000) as u32 + 1;
                            if let Some(st) = self.quiz_timers.get_mut(&slot) {
                                st.remaining_sec = remaining;
                            }
                            self.render_quiz_timer(&cue, &slot, remaining);
                            let next_tick = now + TimeUs::from_millis(1000);
                            self.schedule(
                                next_tick,
                                Timer::QuizTick {
                                    cue,
                                    slot,
                                    end_time,
                                },
                            );
                        }
                    }
                }
            }
        }
    }

    fn process_engine_events(&mut self) {
        for ev in self.e.audio.poll() {
            match ev {
                AudioEvent::VoiceFinished(v) => {
                    if !self.layer_voice_ended(v, None) {
                        self.voice_finished(v);
                    }
                }
                AudioEvent::VoiceFailed(v, e) => {
                    if !self.layer_voice_ended(v, Some(&e)) {
                        self.alert(
                            AlertLevel::Error,
                            "audio.voice_failed",
                            e,
                            "Check the audio file and output device.",
                        );
                        if let Some(id) = self
                            .runs
                            .iter()
                            .find(|(_, r)| r.voices.contains(&v))
                            .map(|(id, _)| id.clone())
                        {
                            self.finish_cue(&id, CueState::Failed);
                        } else {
                            self.voice_finished(v);
                        }
                    }
                }
                AudioEvent::Device {
                    status, message, ..
                } => {
                    let level = if status == sd_model::event::DeviceStatus::Ok {
                        AlertLevel::Info
                    } else {
                        AlertLevel::Error
                    };
                    self.alert(
                        level,
                        "audio.device",
                        message,
                        if status == sd_model::event::DeviceStatus::Ok {
                            ""
                        } else {
                            "The show continues on the remaining outputs."
                        },
                    );
                }
                AudioEvent::Xrun { count } => self.alert(
                    AlertLevel::Warning,
                    "audio.xrun",
                    format!("audio dropouts: {count}"),
                    "Increase the buffer size in Settings.",
                ),
                AudioEvent::VoiceLimit { .. } => self.alert(
                    AlertLevel::Warning,
                    "audio.voice_limit",
                    "voice limit reached; oldest voice faded out",
                    "",
                ),
                AudioEvent::Preloaded {
                    ok: false,
                    error,
                    path,
                } if self.video_preload_failed(&path, error.as_deref().unwrap_or_default()) => {}
                AudioEvent::Preloaded {
                    ok: false,
                    error,
                    path,
                } => self.alert(
                    AlertLevel::Warning,
                    "audio.preload",
                    format!(
                        "cannot preload {}: {}",
                        path.display(),
                        error.unwrap_or_default()
                    ),
                    "Check the file.",
                ),
                AudioEvent::Preloaded { .. } => {}
            }
        }
        for ev in self.e.video.poll() {
            match ev {
                VideoEvent::ContentFinished { slot } => self.slot_finished(&slot),
                VideoEvent::ContentFailed { slot, error } => {
                    self.alert(
                        AlertLevel::Error,
                        "video.failed",
                        error,
                        "Check the media file.",
                    );
                    self.slot_finished(&slot);
                }
                VideoEvent::Output {
                    output,
                    status,
                    message,
                } => {
                    // UI status indicators (SAFE-03) follow the window owner's reports.
                    self.emit(RuntimeEvent::OutputStatus { output, status });
                    let level = if status == sd_model::event::DeviceStatus::Ok {
                        AlertLevel::Info
                    } else {
                        AlertLevel::Error
                    };
                    self.alert(
                        level,
                        "video.output",
                        message,
                        "The show continues on the remaining outputs.",
                    );
                }
                VideoEvent::Prepared { .. } | VideoEvent::DroppedFrames { .. } => {}
            }
        }
        let plugin_events = self
            .e
            .plugins
            .as_ref()
            .map(|p| p.poll())
            .unwrap_or_default();
        for ev in plugin_events {
            use sd_core::engines::PluginCueEvent as P;
            match ev {
                P::Finished(id) => self.finish_cue(&id, CueState::Finished),
                P::Failed(id, reason) => {
                    self.alert(
                        AlertLevel::Error,
                        "cue.failed",
                        format!("plugin cue failed: {reason}"),
                        "See the plugin log in the Plugins window.",
                    );
                    self.finish_cue(&id, CueState::Failed);
                }
                P::Running(_) | P::Progress(..) => {}
            }
        }
        for ev in self.e.docs.poll() {
            match ev {
                DocEvent::StillsReady { asset, info } => self.doc_opened(&asset, info.pages),
                DocEvent::Opened { asset, info } => {
                    self.presentation_progress(&asset, 1., true);
                    self.doc_opened(&asset, info.pages)
                }
                DocEvent::Reloaded {
                    asset,
                    previous_ids,
                    info,
                } => {
                    self.presentation_progress(&asset, 1., true);
                    self.finish_doc_reload(&asset, Some((&previous_ids, &info)))
                }
                DocEvent::Failed { asset, error, hint } => {
                    self.presentation_progress(&asset, 0., true);
                    self.finish_doc_reload(&asset, None);
                    self.alert(AlertLevel::Error, "doc.failed", error, hint)
                }
                DocEvent::Progress { asset, progress } => {
                    self.presentation_progress(&asset, progress, false)
                }
                DocEvent::PageReady { .. } => {}
            }
        }
    }

    pub(crate) fn render_quiz_timer(
        &mut self,
        cue_id: &CueId,
        slot: &LayerSlot,
        remaining_secs: u32,
    ) {
        let p = if let Some((_, cue)) = self.find_cue(cue_id) {
            serde_json::from_value::<crate::quiz_timer::QuizTimerParams>(cue.params.clone())
                .unwrap_or_default()
        } else if let Some(st) = self.quiz_timers.get(slot) {
            st.params.clone()
        } else {
            return;
        };
        let text_c = crate::quiz_timer::parse_color(&p.text_color);
        let bg_c = crate::quiz_timer::parse_color(&p.bg_color);
        let img = crate::quiz_timer::render_timer_frame(
            remaining_secs,
            text_c,
            bg_c,
            p.show_bg,
            &p.font_style,
        );
        let _ = self.e.video.show(
            slot,
            sd_core::engines::LayerContent::Raster {
                image: img,
                key: format!("quiz_timer#{remaining_secs}"),
            },
            sd_core::engines::Transition::Cut,
        );
    }

    fn voice_finished(&mut self, v: VoiceId) {
        let owner = self
            .players
            .iter()
            .find(|(_, p)| p.owns_voice(v))
            .map(|(k, _)| k.clone());
        if let Some(pid) = owner {
            let outcomes = self
                .player_ctx_run(&pid, |p, ctx| p.on_voice_finished(ctx, v))
                .unwrap_or_default();
            self.player_outcomes(outcomes);
            return;
        }
        let cue = self
            .runs
            .iter()
            .find(|(_, r)| r.voices.contains(&v))
            .map(|(k, _)| k.clone());
        if let Some(id) = cue {
            if let Some(r) = self.runs.get_mut(&id) {
                r.voices.retain(|x| *x != v);
                if r.voices.is_empty() && r.state.is_active() {
                    let stopped = r.state == CueState::Stopped;
                    let _ = stopped;
                    self.finish_cue(&id, CueState::Finished);
                }
            }
        }
    }

    fn slot_finished(&mut self, slot: &LayerSlot) {
        // The movie is an object on this slide, not the end of the document cue.
        if self.docs.contains_key(slot) {
            // Slide audio has the same container duration and ends naturally.
            // A queued finish from the previous picture has only a slot id:
            // it must not silence the slide now occupying that slot.
            return;
        }
        self.slot_content_ended(slot);
        self.layer_finished(slot);
        if let Some(id) = self.slot_owner.get(slot).cloned() {
            self.finish_cue(&id, CueState::Finished);
        }
    }

    pub(crate) fn player_outcomes(&mut self, outcomes: Vec<PlayerOutcome>) {
        for o in outcomes {
            match o {
                PlayerOutcome::StartCue(id) => {
                    if let Some((seq, c)) = self.find_cue(&id) {
                        self.start_cue(&c, Some(seq), None);
                    }
                }
            }
        }
    }
}

impl RuntimeHandler for ShowRunner {
    fn handle(&mut self, cmd: &Command, doc: &Snapshot) -> Result<Vec<Event>, CommandError> {
        self.doc = std::sync::Arc::clone(doc);
        self.out.clear();
        let r = self.handle_inner(cmd);
        let events = std::mem::take(&mut self.out);
        r.map(|()| events)
    }

    fn document_changed(&mut self, doc: &Snapshot, changes: &[DocChange]) {
        let old = std::sync::Arc::clone(&self.doc);
        self.remap_slots(&old, doc);
        self.doc = std::sync::Arc::clone(doc);
        self.sync_document(changes);
        for p in &doc.players {
            if let Some(prev) = old.player_by_id(&p.id)
                && !Arc::ptr_eq(prev, p)
                && let Some(runtime) = self.players.get_mut(&p.id)
                && runtime.sync_catalog_tail(prev, p)
            {
                self.out
                    .push(Event::RuntimeChanged(RuntimeEvent::PlayerQueue {
                        player: p.id.clone(),
                        queue: runtime.queue(),
                    }));
            }
        }
        if !Arc::ptr_eq(&old.library, &doc.library) {
            for a in &doc.library.assets {
                if a.kind == sd_model::entities::AssetKind::Pptx && old.asset(&a.id).is_none() {
                    match self.path(a).and_then(|p| {
                        self.e
                            .docs
                            .open(&a.id, &p)
                            .map_err(|e| CommandError::invalid(e.to_string()))
                    }) {
                        Ok(None) => self.presentation_progress(&a.id, 0., false),
                        Err(e) => self.alert(
                            AlertLevel::Warning,
                            "doc.prepare",
                            e.to_string(),
                            "Check the presentation file.",
                        ),
                        Ok(Some(_)) => {}
                    }
                }
            }
            for a in &old.library.assets {
                if a.kind == sd_model::entities::AssetKind::Pptx && doc.asset(&a.id).is_none() {
                    self.e.docs.close(&a.id);
                    self.presentation_progress(&a.id, 1., true);
                }
            }
        }
    }

    fn state_events(&self) -> Vec<RuntimeEvent> {
        let mut v = vec![
            RuntimeEvent::RunMode {
                mode: self.run_mode,
            },
            RuntimeEvent::GlobalPause {
                paused: self.paused_at.is_some(),
            },
        ];
        v.push(RuntimeEvent::ActiveCueList {
            sequence: self.active_seq(),
        });
        for (seq, cue) in &self.standby {
            v.push(RuntimeEvent::Standby {
                sequence: seq.clone(),
                cue: cue.clone(),
            });
        }
        for id in &self.armed {
            v.push(RuntimeEvent::CueState {
                cue: id.clone(),
                state: CueState::Armed,
            });
        }
        for (id, r) in &self.runs {
            v.push(RuntimeEvent::CueState {
                cue: id.clone(),
                state: r.state,
            });
        }
        for (s, f) in &self.screens {
            v.push(RuntimeEvent::ScreenState {
                screen: s.clone(),
                blackout: f.blackout,
                freeze: f.freeze,
                test_pattern: f.test_pattern,
            });
        }
        for (pid, p) in &self.players {
            v.push(RuntimeEvent::PlayerTrack {
                player: pid.clone(),
                playlist: p.active_playlist().cloned(),
                item: p.current_item().cloned(),
                playing: p.state() == crate::player::PlayState::Playing,
            });
            v.push(RuntimeEvent::PlayerQueue {
                player: pid.clone(),
                queue: p.queue(),
            });
        }
        // The controlled document last, so trackers end on the presenter target.
        let mut docs: Vec<_> = self.docs.iter().collect();
        docs.sort_by_key(|(slot, _)| Some(*slot) == self.presenter.as_ref());
        for (slot, d) in docs {
            v.push(d.page_event(slot));
        }
        v
    }

    fn tick(&mut self, doc: &Snapshot) -> Vec<Event> {
        self.doc = std::sync::Arc::clone(doc);
        self.process_engine_events();
        self.process_timers();
        self.tick_time_triggers();
        self.tick_timelines();
        let ids: Vec<_> = self.players.keys().cloned().collect();
        for id in ids {
            let outcomes = self
                .player_ctx_run(&id, |p, ctx| p.tick(ctx))
                .unwrap_or_default();
            self.player_outcomes(outcomes);
        }
        self.process_engine_events();
        self.publish_player_telemetry();
        std::mem::take(&mut self.out)
    }
}

/// Convenience for headless use: a document snapshot reference.
pub fn snapshot(doc: Document) -> Snapshot {
    std::sync::Arc::new(doc)
}

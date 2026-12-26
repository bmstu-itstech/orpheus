//! RUN-06 / S4: jump to a cue and reconstruct what "should" be active at that point.
//!
//! Walks the top-level cues before the target (group children included for start-all
//! groups) and builds a virtual state: layer contents and document pages, screen flags, bus
//! levels, players playing, looping audio. Then stops everything and applies that state with
//! cuts. One-shot sounds and non-looping videos are assumed finished.

use std::collections::{BTreeMap, HashMap};

use sd_core::engines::{LayerSlot, Ramp, Transition};
use sd_model::TimeUs;
use sd_model::cue::{Cue, CueState, kinds};
use sd_model::entities::Curve;
use sd_model::event::RuntimeEvent;
use sd_model::ids::{BusId, CueId, PlayerId, ScreenId, SequenceId};

use crate::params::*;
use crate::runner::{DocState, ShowRunner};

#[derive(Debug, Clone, PartialEq)]
pub enum SlotState {
    Media(Cue),
    Document(DocState, Cue),
    Empty,
}

/// The reconstructed state (exposed for tests and the UI "preview chase").
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChaseState {
    pub slots: HashMap<LayerSlot, SlotState>,
    pub blackout: BTreeMap<ScreenId, bool>,
    pub bus_db: BTreeMap<BusId, f32>,
    pub players: BTreeMap<PlayerId, Option<PlayerParams>>,
    pub loops: Vec<Cue>,
}

impl ShowRunner {
    /// Compute the state just before `target` in `seq`.
    pub fn compute_chase(&self, seq: &SequenceId, target: &CueId) -> ChaseState {
        let mut st = ChaseState::default();
        let Some(s) = self.doc.sequence(seq) else {
            return st;
        };
        for cue in s
            .children
            .iter()
            .take_while(|c| &c.id != target)
            .filter(|c| c.enabled)
        {
            self.chase_cue(cue, &mut st);
        }
        st
    }

    fn chase_cue(&self, cue: &Cue, st: &mut ChaseState) {
        match cue.kind.as_str() {
            kinds::GROUP => {
                for c in cue.children.iter().filter(|c| c.enabled) {
                    self.chase_cue(c, st);
                }
            }
            kinds::MEDIA => {
                let Ok(p) = parse::<MediaParams>(&cue.params) else {
                    return;
                };
                let Ok(slot) = self.resolve_slot(p.screen.as_deref(), &p.layer) else {
                    return;
                };
                let is_image = self
                    .doc
                    .asset(&p.asset)
                    .is_some_and(|a| a.kind == sd_model::entities::AssetKind::Image);
                let persists =
                    is_image || p.looping == LoopSpec::Forever || p.on_end == OnEndSpec::Hold;
                st.slots.insert(
                    slot,
                    if persists {
                        SlotState::Media(cue.clone())
                    } else {
                        SlotState::Empty
                    },
                );
            }
            kinds::DOCUMENT => self.chase_document(cue, st),
            kinds::SCREEN => {
                let Ok(p) = parse::<ScreenParams>(&cue.params) else {
                    return;
                };
                if p.action == ScreenAction::Blackout {
                    if let Ok(id) = self.screen_id(&p.screen) {
                        st.blackout.insert(id, p.on);
                    }
                }
            }
            kinds::FADE => {
                let Ok(p) = parse::<FadeParams>(&cue.params) else {
                    return;
                };
                match &p.target {
                    FadeTarget::Bus { bus } => {
                        let Ok(id) = self.bus_id(bus) else { return };
                        if p.stop_when_done {
                            let level = self
                                .doc
                                .buses
                                .buses
                                .iter()
                                .find(|b| b.id == id)
                                .map_or(0.0, |b| b.gain_db);
                            st.bus_db.insert(id.clone(), level);
                            let players: Vec<_> = self
                                .doc
                                .players
                                .iter()
                                .filter(|pl| {
                                    self.doc
                                        .buses
                                        .by_name_or_id(&pl.bus)
                                        .is_some_and(|b| b.id == id)
                                })
                                .map(|pl| pl.id.clone())
                                .collect();
                            for pid in players {
                                st.players.insert(pid, None);
                            }
                            st.loops.retain(|c| {
                                parse::<AudioParams>(&c.params)
                                    .ok()
                                    .and_then(|a| a.bus)
                                    .and_then(|b| self.bus_id(&b).ok())
                                    != Some(id.clone())
                            });
                        } else {
                            st.bus_db.insert(id, p.to);
                        }
                    }
                    FadeTarget::Layer { screen, layer } if p.stop_when_done => {
                        if let Ok(slot) = self.resolve_slot(Some(screen), layer) {
                            st.slots.insert(slot, SlotState::Empty);
                        }
                    }
                    FadeTarget::Cue { cue: c } if p.stop_when_done => {
                        st.loops.retain(|x| &x.id != c)
                    }
                    _ => {}
                }
            }
            kinds::PLAYER => {
                let Ok(p) = parse::<PlayerParams>(&cue.params) else {
                    return;
                };
                let Ok(pid) = self.player_id(&p.player) else {
                    return;
                };
                match p.action {
                    PlayerAction::Play | PlayerAction::Resume => {
                        st.players.insert(pid, Some(p));
                    }
                    PlayerAction::Stop | PlayerAction::Pause => {
                        st.players.insert(pid, None);
                    }
                    _ => {}
                }
            }
            kinds::AUDIO => {
                if parse::<AudioParams>(&cue.params).is_ok_and(|p| p.looping == LoopSpec::Forever) {
                    st.loops.push(cue.clone());
                }
            }
            kinds::TRANSPORT => {
                if let Ok(p) = parse::<TransportParams>(&cue.params) {
                    if p.action == TransportAction::Stop {
                        if let Some(Ok((_, c))) = p.cue.as_ref().map(|r| self.resolve_cue(r)) {
                            st.loops.retain(|x| x.id != c.id);
                        }
                    } else if p.action == TransportAction::StopAll {
                        st.loops.clear();
                        for v in st.players.values_mut() {
                            *v = None;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn chase_document(&self, cue: &Cue, st: &mut ChaseState) {
        let Ok(p) = parse::<DocumentParams>(&cue.params) else {
            return;
        };
        let Ok(slot) = self.resolve_slot(p.screen.as_deref(), &p.layer) else {
            return;
        };
        match p.action {
            DocAction::Open => {
                let Some(asset) = p.asset.clone() else { return };
                let total = self
                    .doc
                    .asset(&asset)
                    .and_then(|a| a.probe.pages)
                    .unwrap_or(0);
                let d = DocState {
                    edition: Default::default(),
                    asset,
                    page: p.page.unwrap_or(1).max(1),
                    total,
                    black: false,
                    white: false,
                    on_end: p.on_end,
                    owner: Some(cue.id.clone()),
                    page_transition: p.page_transition.page(),
                };
                st.slots.insert(slot, SlotState::Document(d, cue.clone()));
            }
            DocAction::Close => {
                st.slots.insert(slot, SlotState::Empty);
            }
            action => {
                if let Some(SlotState::Document(d, _)) = st.slots.get_mut(&slot) {
                    let max = if d.total == 0 { u32::MAX } else { d.total };
                    match action {
                        DocAction::Next => d.page = (d.page + 1).min(max),
                        DocAction::Prev => d.page = d.page.saturating_sub(1).max(1),
                        DocAction::First => d.page = 1,
                        DocAction::Last if d.total > 0 => d.page = d.total,
                        DocAction::Goto => d.page = p.page.unwrap_or(1).clamp(1, max),
                        DocAction::Black => d.black = !d.black,
                        DocAction::White => d.white = !d.white,
                        _ => {}
                    }
                }
            }
        }
    }

    /// Apply the chase state and put `target` on standby.
    pub(crate) fn chase_to(&mut self, seq: &SequenceId, target: &CueId) {
        let st = self.compute_chase(seq, target);
        // Stop what's running quickly (no long fades during rehearsal jumps).
        let quick = Ramp::new(TimeUs::from_millis(200), Curve::SCurve);
        let active: Vec<CueId> = self
            .runs
            .iter()
            .filter(|(_, r)| r.state.is_active())
            .map(|(k, _)| k.clone())
            .collect();
        for id in active {
            self.stop_cue(&id, quick);
        }
        self.timers.clear();
        self.paused_at = None;
        for b in self.doc.buses.buses.clone() {
            let db = st.bus_db.get(&b.id).copied().unwrap_or(b.gain_db);
            self.e
                .audio
                .set_bus_gain(&b.id, db, Ramp::linear(TimeUs::from_millis(50)));
        }
        for s in self.doc.screens.clone() {
            let on = st.blackout.get(&s.id).copied().unwrap_or(false);
            let _ = self.screen_action(s.id.as_str(), ScreenAction::Blackout, on, TimeUs::ZERO);
        }
        // Layers that cues filled *after* the target point must be empty there (S4: a jump
        // back removes a backdrop that only comes later).
        let mut stale: Vec<LayerSlot> = self
            .slot_owner
            .keys()
            .chain(self.docs.keys())
            .filter(|s| !st.slots.contains_key(*s))
            .cloned()
            .collect();
        stale.sort_by(|a, b| (a.screen.as_str(), a.layer).cmp(&(b.screen.as_str(), b.layer)));
        stale.dedup();
        for slot in stale {
            self.e.video.clear(&slot, Transition::Cut);
            self.docs.remove(&slot);
            self.slot_owner.remove(&slot);
            self.remove_layer_media(&slot, Ramp::INSTANT);
        }
        let mut slots: Vec<_> = st.slots.into_iter().collect();
        slots.sort_by(|a, b| {
            (a.0.screen.as_str(), a.0.layer).cmp(&(b.0.screen.as_str(), b.0.layer))
        });
        for (slot, s) in slots {
            match s {
                SlotState::Empty => {
                    self.e.video.clear(&slot, Transition::Cut);
                    self.docs.remove(&slot);
                    self.remove_layer_media(&slot, Ramp::INSTANT);
                }
                SlotState::Media(cue) => {
                    let mut c = cue.clone();
                    if let Ok(mut p) = parse::<MediaParams>(&c.params) {
                        p.transition = TransitionSpec::default();
                        if let Ok(v) = serde_json::to_value(&p) {
                            c.params = v;
                        }
                    }
                    self.start_cue(&c, Some(seq.clone()), None);
                }
                SlotState::Document(d, cue) => {
                    let mut c = cue.clone();
                    if let Ok(mut p) = parse::<DocumentParams>(&c.params) {
                        p.page = Some(d.page);
                        p.transition = TransitionSpec::default();
                        if let Ok(v) = serde_json::to_value(&p) {
                            c.params = v;
                        }
                    }
                    self.start_cue(&c, Some(seq.clone()), None);
                }
            }
        }
        for (pid, p) in st.players {
            match p {
                Some(p) => {
                    self.player_ctx_run(&pid, |pc, ctx| {
                        pc.play(ctx, p.playlist.as_deref(), p.item.as_ref())
                    });
                }
                None => {
                    self.player_ctx_run(&pid, |pc, ctx| pc.stop(ctx, None, true));
                }
            }
        }
        for c in st.loops {
            self.start_cue(&c, Some(seq.clone()), None);
        }
        self.standby.insert(seq.clone(), Some(target.clone()));
        self.emit(RuntimeEvent::Standby {
            sequence: seq.clone(),
            cue: Some(target.clone()),
        });
        let _ = CueState::Idle;
        self.arm_upcoming();
    }
}

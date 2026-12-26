//! Read side of the HTTP API: what `GET /state` and `GET /cues` return.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Serialize;

use sd_model::command::AppMode;
use sd_model::cue::{Cue, CueState, Sequence};
use sd_model::entities::RunMode;
use sd_model::event::RuntimeEvent;
use sd_model::ids::{AssetId, CueId, SequenceId};
use sd_model::{Document, Event};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CueSummary {
    pub id: CueId,
    pub number: String,
    pub name: String,
    pub kind: String,
    pub state: CueState,
    pub enabled: bool,
    pub hold: bool,
    /// Nesting level inside groups (0 = top level).
    pub depth: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NamedRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DocPageInfo {
    pub target: String,
    pub asset: Option<AssetId>,
    pub page: u32,
    pub total: u32,
    pub black: bool,
    pub white: bool,
}

/// `GET /api/v1/state`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StateSummary {
    pub project: NamedRef,
    pub app_mode: AppMode,
    pub run_mode: RunMode,
    pub paused: bool,
    /// The Cue List GO acts on.
    pub sequence: Option<NamedRef>,
    /// Standby ("next") cue.
    pub standby: Option<CueSummary>,
    /// Most recently started cue that is still running / paused.
    pub current: Option<CueSummary>,
    pub doc: Option<DocPageInfo>,
    pub cue_count: usize,
}

/// Source of the read-only state served over HTTP. `observe` is fed every core event by the
/// server's event bridge so that implementations can track runtime state.
pub trait StateProvider: Send + Sync + 'static {
    fn state(&self) -> StateSummary;
    fn cues(&self) -> Vec<CueSummary>;
    fn observe(&self, _event: &Event) {}
}

/// Runtime facts that are not part of the document, rebuilt from `RuntimeChanged` events.
#[derive(Debug, Clone, Default)]
pub struct RuntimeTracker {
    pub app_mode: AppMode,
    pub run_mode: Option<RunMode>,
    pub paused: bool,
    /// Standby of the active Cue List (what GO starts).
    pub standby: Option<(SequenceId, Option<CueId>)>,
    /// The active Cue List (`transport.list`) and the standby of every list.
    pub active: Option<SequenceId>,
    pub standbys: HashMap<SequenceId, Option<CueId>>,
    pub current: Option<CueId>,
    pub cue_states: HashMap<CueId, CueState>,
    pub doc: Option<DocPageInfo>,
}

impl RuntimeTracker {
    pub fn observe(&mut self, ev: &Event) {
        let Event::RuntimeChanged(rt) = ev else {
            return;
        };
        match rt {
            RuntimeEvent::CueState { cue, state } => {
                if *state == CueState::Running {
                    self.current = Some(cue.clone());
                } else if !state.is_active() && self.current.as_ref() == Some(cue) {
                    self.current = None;
                }
                if *state == CueState::Idle {
                    self.cue_states.remove(cue);
                } else {
                    if self.cue_states.len() > 100_000 {
                        self.cue_states.clear();
                    }
                    self.cue_states.insert(cue.clone(), *state);
                }
            }
            RuntimeEvent::Standby { sequence, cue } => {
                self.standbys.insert(sequence.clone(), cue.clone());
                if self.active.as_ref().is_none_or(|a| a == sequence) {
                    self.standby = Some((sequence.clone(), cue.clone()));
                }
            }
            RuntimeEvent::ActiveCueList { sequence } => {
                self.active = sequence.clone();
                self.standby = sequence
                    .as_ref()
                    .map(|s| (s.clone(), self.standbys.get(s).cloned().flatten()));
            }
            RuntimeEvent::RunMode { mode } => self.run_mode = Some(*mode),
            RuntimeEvent::AppMode { mode } => self.app_mode = *mode,
            RuntimeEvent::GlobalPause { paused } => self.paused = *paused,
            RuntimeEvent::Panic { .. } => {
                self.current = None;
                self.cue_states.clear();
            }
            RuntimeEvent::DocPage {
                target,
                asset,
                page,
                total,
                black,
                white,
                ..
            } => {
                self.doc = Some(DocPageInfo {
                    target: target.clone(),
                    asset: asset.clone(),
                    page: *page,
                    total: *total,
                    black: *black,
                    white: *white,
                });
            }
            _ => {}
        }
    }

    fn summarize(&self, cue: &Cue, depth: usize) -> CueSummary {
        CueSummary {
            id: cue.id.clone(),
            number: cue.number.clone(),
            name: cue.name.clone(),
            kind: cue.kind.clone(),
            state: self.cue_states.get(&cue.id).copied().unwrap_or_default(),
            enabled: cue.enabled,
            hold: cue.hold,
            depth,
            color: cue.color.clone(),
        }
    }

    fn flatten(&self, cues: &[Cue], depth: usize, out: &mut Vec<CueSummary>) {
        for c in cues {
            out.push(self.summarize(c, depth));
            self.flatten(&c.children, depth + 1, out);
        }
    }

    fn sequence<'a>(&self, doc: &'a Document) -> Option<&'a Arc<Sequence>> {
        self.standby
            .as_ref()
            .and_then(|(s, _)| doc.sequence(s))
            .or_else(|| doc.main_cue_list())
    }

    pub fn cues(&self, doc: &Document) -> Vec<CueSummary> {
        let mut out = Vec::new();
        if let Some(seq) = self.sequence(doc) {
            self.flatten(&seq.children, 0, &mut out);
        }
        out
    }

    pub fn state(&self, doc: &Document) -> StateSummary {
        let seq = self.sequence(doc);
        let cues = self.cues(doc);
        let pick =
            |id: Option<&CueId>| id.and_then(|id| cues.iter().find(|c| &c.id == id).cloned());
        let standby = pick(self.standby.as_ref().and_then(|(_, c)| c.as_ref()));
        let current = pick(self.current.as_ref());
        StateSummary {
            project: NamedRef {
                id: doc.project.id.to_string(),
                name: doc.project.name.clone(),
            },
            app_mode: self.app_mode,
            run_mode: self.run_mode.unwrap_or(doc.project.settings.run_mode),
            paused: self.paused,
            sequence: seq.map(|s| NamedRef {
                id: s.id.to_string(),
                name: s.name.clone(),
            }),
            standby,
            current,
            doc: self.doc.clone(),
            cue_count: cues.len(),
        }
    }
}

type SnapshotFn = Box<dyn Fn() -> Arc<Document> + Send + Sync>;

/// [`StateProvider`] over document snapshots plus a [`RuntimeTracker`].
pub struct DocState {
    snapshot: SnapshotFn,
    tracker: Mutex<RuntimeTracker>,
}

impl std::fmt::Debug for DocState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocState").finish_non_exhaustive()
    }
}

impl DocState {
    pub fn new(snapshot: impl Fn() -> Arc<Document> + Send + Sync + 'static) -> Self {
        Self {
            snapshot: Box::new(snapshot),
            tracker: Mutex::new(RuntimeTracker::default()),
        }
    }

    /// Production wiring: lock-free snapshots from the core (ARC-13).
    pub fn for_core(handle: sd_core::CoreHandle) -> Self {
        let initial = handle.runtime_state();
        let h = handle.clone();
        let state = Self::new(move || h.snapshot());
        {
            let mut t = state.tracker();
            for ev in initial {
                t.observe(&Event::RuntimeChanged(ev));
            }
        }
        state
    }

    /// A fixed document (tests, previews).
    pub fn fixed(doc: Document) -> Self {
        let doc = Arc::new(doc);
        Self::new(move || Arc::clone(&doc))
    }

    fn tracker(&self) -> std::sync::MutexGuard<'_, RuntimeTracker> {
        self.tracker.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl StateProvider for DocState {
    fn state(&self) -> StateSummary {
        let doc = (self.snapshot)();
        self.tracker().state(&doc)
    }
    fn cues(&self) -> Vec<CueSummary> {
        let doc = (self.snapshot)();
        self.tracker().cues(&doc)
    }
    fn observe(&self, event: &Event) {
        self.tracker().observe(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::cue::kinds;

    fn doc() -> (Document, Vec<CueId>) {
        let mut d = Document::new_default("Gala", "2026-01-01T00:00:00Z", "0");
        let mut seq = (*d.sequences[0]).clone();
        let a = Cue::new(kinds::AUDIO, "Intro").with_number("1");
        let mut g = Cue::new(kinds::GROUP, "Group").with_number("2");
        let child = Cue::new(kinds::WAIT, "Wait").with_number("2.1");
        let ids = vec![a.id.clone(), g.id.clone(), child.id.clone()];
        g.children.push(child);
        seq.children = vec![a, g];
        d.sequences[0] = Arc::new(seq);
        (d, ids)
    }

    #[test]
    fn ctl_30_state_follows_the_active_cue_list() {
        let (mut d, ids) = doc();
        let a = d.sequences[0].id.clone();
        let mut b = sd_model::cue::Sequence::new("B", sd_model::cue::SequenceKind::CueList);
        let b1 = Cue::new(kinds::MEMO, "Other").with_number("1");
        let b1_id = b1.id.clone();
        b.children.push(b1);
        let bid = b.id.clone();
        d.sequences.push(Arc::new(b));
        let s = DocState::fixed(d);
        let ev = |e| s.observe(&Event::RuntimeChanged(e));
        ev(RuntimeEvent::ActiveCueList {
            sequence: Some(a.clone()),
        });
        ev(RuntimeEvent::Standby {
            sequence: a,
            cue: Some(ids[0].clone()),
        });
        ev(RuntimeEvent::Standby {
            sequence: bid.clone(),
            cue: Some(b1_id),
        });
        let st = s.state();
        assert_eq!(st.standby.map(|c| c.name), Some("Intro".to_owned()));
        assert_eq!(st.cue_count, 3);
        ev(RuntimeEvent::ActiveCueList {
            sequence: Some(bid),
        });
        let st = s.state();
        assert_eq!(st.sequence.map(|r| r.name), Some("B".to_owned()));
        assert_eq!(st.standby.map(|c| c.name), Some("Other".to_owned()));
        assert_eq!(st.cue_count, 1);
    }

    #[test]
    fn ctl_30_state_tracks_runtime_events() {
        let (d, ids) = doc();
        let seq = d.sequences[0].id.clone();
        let s = DocState::fixed(d);
        let st = s.state();
        assert_eq!(st.project.name, "Gala");
        assert_eq!(st.cue_count, 3);
        assert_eq!(st.standby, None);
        assert_eq!(s.cues()[2].depth, 1);

        s.observe(&Event::RuntimeChanged(RuntimeEvent::Standby {
            sequence: seq,
            cue: Some(ids[1].clone()),
        }));
        s.observe(&Event::RuntimeChanged(RuntimeEvent::CueState {
            cue: ids[0].clone(),
            state: CueState::Running,
        }));
        s.observe(&Event::RuntimeChanged(RuntimeEvent::AppMode {
            mode: AppMode::Show,
        }));
        s.observe(&Event::RuntimeChanged(RuntimeEvent::RunMode {
            mode: RunMode::Manual,
        }));
        let st = s.state();
        assert_eq!(st.standby.map(|c| c.number), Some("2".to_owned()));
        assert_eq!(
            st.current.as_ref().map(|c| c.state),
            Some(CueState::Running)
        );
        assert_eq!(st.app_mode, AppMode::Show);
        assert_eq!(st.run_mode, RunMode::Manual);

        s.observe(&Event::RuntimeChanged(RuntimeEvent::CueState {
            cue: ids[0].clone(),
            state: CueState::Finished,
        }));
        assert_eq!(s.state().current, None);
        assert_eq!(s.cues()[0].state, CueState::Finished);
        s.observe(&Event::RuntimeChanged(RuntimeEvent::Panic { hard: true }));
        assert_eq!(s.cues()[0].state, CueState::Idle);
    }
}

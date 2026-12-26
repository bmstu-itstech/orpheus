//! Runtime state as the UI sees it, folded from `RuntimeEvent`s (seeded from
//! `CoreHandle::runtime_state()` and then updated live, ARC-14).

use std::collections::HashMap;

use sd_model::command::AppMode;
use sd_model::cue::CueState;
use sd_model::entities::RunMode;
use sd_model::event::{DeviceStatus, RuntimeEvent};
use sd_model::ids::{
    AssetId, CueId, OutputId, PlayerId, PlaylistId, PlaylistItemId, ScreenId, SequenceId,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocPage {
    pub edition: sd_model::event::DocEdition,
    pub target: String,
    pub asset: Option<AssetId>,
    pub page: u32,
    pub total: u32,
    pub black: bool,
    pub white: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScreenFlags {
    pub blackout: bool,
    pub freeze: bool,
    pub test_pattern: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerTrack {
    pub playlist: Option<PlaylistId>,
    pub item: Option<PlaylistItemId>,
    pub playing: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RuntimeView {
    pub app_mode: AppMode,
    pub run_mode: RunMode,
    pub paused: bool,
    pub cue_states: HashMap<CueId, CueState>,
    pub standby: HashMap<SequenceId, Option<CueId>>,
    /// The Cue List GO acts on (and the UI shows); `None` = the first Cue List.
    pub active_list: Option<SequenceId>,
    pub doc_pages: HashMap<String, DocPage>,
    pub screens: HashMap<ScreenId, ScreenFlags>,
    pub players: HashMap<PlayerId, PlayerTrack>,
    pub queues: HashMap<PlayerId, Vec<PlaylistItemId>>,
    pub outputs: HashMap<OutputId, DeviceStatus>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
    pub dirty: bool,
    pub panics: u32,
}

impl RuntimeView {
    pub fn cue_state(&self, id: &CueId) -> CueState {
        self.cue_states.get(id).copied().unwrap_or_default()
    }

    /// The document under control (DOC-31): the `presenter` target.
    pub fn presenter(&self) -> Option<&DocPage> {
        self.doc_pages.get("presenter")
    }

    pub fn apply(&mut self, ev: &RuntimeEvent) {
        match ev {
            RuntimeEvent::CueState { cue, state } => {
                if *state == CueState::Idle {
                    self.cue_states.remove(cue);
                } else {
                    self.cue_states.insert(cue.clone(), *state);
                }
            }
            RuntimeEvent::Standby { sequence, cue } => {
                self.standby.insert(sequence.clone(), cue.clone());
            }
            RuntimeEvent::ActiveCueList { sequence } => self.active_list = sequence.clone(),
            RuntimeEvent::RunMode { mode } => self.run_mode = *mode,
            RuntimeEvent::AppMode { mode } => self.app_mode = *mode,
            RuntimeEvent::GlobalPause { paused } => self.paused = *paused,
            RuntimeEvent::Panic { .. } => {
                self.panics += 1;
                self.paused = false;
            }
            RuntimeEvent::PlayerTrack {
                player,
                playlist,
                item,
                playing,
            } => {
                self.players.insert(
                    player.clone(),
                    PlayerTrack {
                        playlist: playlist.clone(),
                        item: item.clone(),
                        playing: *playing,
                    },
                );
            }
            RuntimeEvent::PlayerQueue { player, queue } => {
                self.queues.insert(player.clone(), queue.clone());
            }
            RuntimeEvent::DocPage {
                target,
                asset,
                page,
                total,
                black,
                white,
                edition,
            } => {
                let dp = DocPage {
                    edition: edition.clone(),
                    target: target.clone(),
                    asset: asset.clone(),
                    page: *page,
                    total: *total,
                    black: *black,
                    white: *white,
                };
                // The engine reports pages per layer (`Main/2`); the document it changed last
                // is the one under control (DOC-31: the last opened/navigated document — the
                // runner's snapshot also lists the controlled document last).
                self.doc_pages.insert("presenter".into(), dp.clone());
                self.doc_pages.insert(target.clone(), dp);
            }
            RuntimeEvent::OutputStatus { output, status } => {
                self.outputs.insert(output.clone(), *status);
            }
            RuntimeEvent::ScreenState {
                screen,
                blackout,
                freeze,
                test_pattern,
            } => {
                self.screens.insert(
                    screen.clone(),
                    ScreenFlags {
                        blackout: *blackout,
                        freeze: *freeze,
                        test_pattern: *test_pattern,
                    },
                );
            }
            RuntimeEvent::UndoState {
                can_undo,
                can_redo,
                undo_label,
                redo_label,
            } => {
                self.can_undo = *can_undo;
                self.can_redo = *can_redo;
                self.undo_label = undo_label.clone();
                self.redo_label = redo_label.clone();
            }
            RuntimeEvent::Saved { dirty } => self.dirty = *dirty,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_14_fold_runtime_events() {
        let mut v = RuntimeView::default();
        let cue = CueId::from_raw("c1");
        let seq = SequenceId::from_raw("s");
        v.apply(&RuntimeEvent::CueState {
            cue: cue.clone(),
            state: CueState::Running,
        });
        v.apply(&RuntimeEvent::Standby {
            sequence: seq.clone(),
            cue: Some(cue.clone()),
        });
        v.apply(&RuntimeEvent::AppMode {
            mode: AppMode::Show,
        });
        v.apply(&RuntimeEvent::DocPage {
            edition: Default::default(),
            target: "presenter".into(),
            asset: None,
            page: 3,
            total: 10,
            black: true,
            white: false,
        });
        assert_eq!(v.cue_state(&cue), CueState::Running);
        assert_eq!(v.standby[&seq], Some(cue.clone()));
        assert_eq!(v.app_mode, AppMode::Show);
        assert_eq!(v.presenter().map(|d| (d.page, d.black)), Some((3, true)));
        v.apply(&RuntimeEvent::CueState {
            cue: cue.clone(),
            state: CueState::Idle,
        });
        assert!(v.cue_states.is_empty());
    }

    #[test]
    fn doc_31_layer_doc_page_becomes_the_document_under_control() {
        let mut v = RuntimeView::default();
        v.apply(&RuntimeEvent::DocPage {
            edition: Default::default(),
            target: "Main/2".into(),
            asset: None,
            page: 2,
            total: 4,
            black: false,
            white: false,
        });
        assert_eq!(
            v.presenter().map(|d| (d.target.as_str(), d.page)),
            Some(("Main/2", 2))
        );
    }
}

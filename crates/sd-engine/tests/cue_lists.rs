//! Several Cue Lists in one project (CUE-10 per list): GO / next / prev act on the active list
//! (`transport.list`), every list keeps its own standby, cues of other lists keep running,
//! PANIC / STOP ALL stop everything (RUN-05).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use sd_core::RuntimeHandler;
use sd_core::clock::{ManualClock, TimeSource};
use sd_engine::testing::{CallLog, FakeAudio, FakeDocs, FakeResolver, FakeVideo};
use sd_engine::{EngineSet, NoControl, ShowRunner};
use sd_model::cue::{Cue, CueState, Sequence, SequenceKind, kinds};
use sd_model::entities::*;
use sd_model::event::RuntimeEvent;
use sd_model::ids::{AssetId, SequenceId};
use sd_model::{
    Command, CommandPayload as C, CommandSource, CueRef, DocChange, Document, Event, TimeUs,
};
use serde_json::json;

struct Rig {
    runner: ShowRunner,
    doc: Arc<Document>,
    clock: ManualClock,
}

fn audio_cue(n: &str, file: &str) -> Cue {
    Cue::new(kinds::AUDIO, file)
        .with_number(n)
        .with_params(json!({ "asset": file, "bus": "Music" }))
}

impl Rig {
    /// List A (sequences[0]): 1 a1, 2 a2. List B (sequences[1]): 1 b1, 2 b2.
    fn new() -> Self {
        let mut doc = Document::new_default("Test", "2026-01-01T00:00:00Z", "0.1.0");
        {
            let lib = Arc::make_mut(&mut doc.library);
            for p in ["a1.wav", "a2.wav", "b1.wav", "b2.wav"] {
                lib.assets.push(Asset {
                    id: AssetId::from_raw(p),
                    kind: AssetKind::Audio,
                    name: None,
                    media_ref: MediaRef {
                        path_rel: p.into(),
                        ..Default::default()
                    },
                    probe: Probe::default(),
                    tags: vec![],
                    extra: Default::default(),
                });
            }
        }
        Arc::make_mut(&mut doc.sequences[0])
            .children
            .extend([audio_cue("1", "a1.wav"), audio_cue("2", "a2.wav")]);
        let mut b = Sequence::new("B", SequenceKind::CueList);
        b.children
            .extend([audio_cue("1", "b1.wav"), audio_cue("2", "b2.wav")]);
        doc.sequences.push(Arc::new(b));
        let clock = ManualClock::new();
        let calls: CallLog = Arc::default();
        let engines = EngineSet {
            audio: Box::new(FakeAudio::new(clock.clone(), calls.clone())),
            video: Box::new(FakeVideo::new(clock.clone(), calls.clone())),
            docs: Box::new(FakeDocs::new(calls.clone(), 5)),
            control: Box::new(NoControl),
            plugins: None,
        };
        let doc = Arc::new(doc);
        let runner = ShowRunner::new(engines, Box::new(FakeResolver::default()), Arc::clone(&doc));
        Self { runner, doc, clock }
    }
    fn cmd(&mut self, p: C) -> Result<Vec<Event>, sd_model::CommandError> {
        self.runner
            .handle(&Command::new(CommandSource::Ui, p), &self.doc)
    }
    fn a(&self) -> SequenceId {
        self.doc.sequences[0].id.clone()
    }
    fn b(&self) -> SequenceId {
        self.doc.sequences[1].id.clone()
    }
    fn state(&self, list: usize, number: &str) -> CueState {
        let c = self.doc.sequences[list].find_by_number(number).unwrap();
        self.runner.cue_state(&c.id)
    }
    fn standby_of(&self, list: usize) -> Option<String> {
        let s = &self.doc.sequences[list];
        let id = self.runner.standby(&s.id)?;
        Some(s.find(id)?.number.clone())
    }
    fn advance(&mut self, d: TimeUs) {
        let end = self.clock.now() + d;
        while self.clock.now() < end {
            self.clock.advance(TimeUs::from_millis(5));
            self.runner.tick(&self.doc);
        }
    }
}

fn active_events(evs: &[Event]) -> Vec<Option<SequenceId>> {
    evs.iter()
        .filter_map(|e| match e {
            Event::RuntimeChanged(RuntimeEvent::ActiveCueList { sequence }) => {
                Some(sequence.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn cue_10_go_acts_on_the_active_cue_list_first_list_by_default() {
    let mut r = Rig::new();
    assert_eq!(r.runner.active_seq(), Some(r.a()));
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state(0, "1"), CueState::Running);
    assert_eq!(
        r.state(1, "1"),
        CueState::Idle,
        "only the active list is armed / started"
    );

    let evs = r.cmd(C::SetActiveCueList { sequence: r.b() }).unwrap();
    assert_eq!(active_events(&evs), vec![Some(r.b())]);
    assert_eq!(
        r.state(1, "1"),
        CueState::Armed,
        "the new active list is armed"
    );
    r.cmd(C::Go).unwrap();
    assert_eq!(r.state(1, "1"), CueState::Running);
    assert_eq!(
        r.state(0, "1"),
        CueState::Running,
        "cues of the other list keep playing"
    );
    assert_eq!(r.state(0, "2"), CueState::Armed, "A did not advance");
}

#[test]
fn cue_10_every_cue_list_keeps_its_own_standby() {
    let mut r = Rig::new();
    r.cmd(C::StandbyNext).unwrap();
    assert_eq!(r.standby_of(0).as_deref(), Some("2"));
    assert_eq!(r.standby_of(1).as_deref(), Some("1"));
    r.cmd(C::SetActiveCueList { sequence: r.b() }).unwrap();
    r.cmd(C::Go).unwrap();
    assert_eq!(r.standby_of(1).as_deref(), Some("2"));
    r.cmd(C::SetActiveCueList { sequence: r.a() }).unwrap();
    assert_eq!(
        r.standby_of(0).as_deref(),
        Some("2"),
        "A's pointer was kept"
    );
    assert_eq!(r.runner.main_standby(), r.runner.standby(&r.a()));
}

#[test]
fn cue_10_standby_or_goto_in_another_list_makes_it_active() {
    let mut r = Rig::new();
    let b2 = r.doc.sequences[1].find_by_number("2").unwrap().id.clone();
    let evs = r
        .cmd(C::SetStandby {
            sequence: None,
            cue: CueRef::id(b2.clone()),
        })
        .unwrap();
    assert_eq!(active_events(&evs), vec![Some(r.b())]);
    assert_eq!(r.runner.main_standby(), Some(&b2));
    // Unknown list → typed error, nothing changes.
    assert!(
        r.cmd(C::SetActiveCueList {
            sequence: SequenceId::from_raw("nope")
        })
        .is_err()
    );
    assert_eq!(r.runner.active_seq(), Some(r.b()));
    r.cmd(C::CueGoto {
        cue: CueRef::id(r.doc.sequences[0].children[1].id.clone()),
    })
    .unwrap();
    assert_eq!(r.runner.active_seq(), Some(r.a()));
}

#[test]
fn ctl_cue_numbers_resolve_in_the_active_list_first() {
    let mut r = Rig::new();
    r.cmd(C::SetActiveCueList { sequence: r.b() }).unwrap();
    r.cmd(C::CueStart {
        cue: CueRef::Number { number: "2".into() },
    })
    .unwrap();
    assert_eq!(r.state(1, "2"), CueState::Running);
    assert_ne!(r.state(0, "2"), CueState::Running);
}

#[test]
fn run_05_panic_and_stop_all_stop_cues_of_every_list() {
    let mut r = Rig::new();
    r.cmd(C::Go).unwrap();
    r.cmd(C::SetActiveCueList { sequence: r.b() }).unwrap();
    r.cmd(C::Go).unwrap();
    r.advance(TimeUs::from_millis(50));
    r.cmd(C::Panic { hard: true }).unwrap();
    r.advance(TimeUs::from_millis(50));
    assert!(!r.state(0, "1").is_active());
    assert!(!r.state(1, "1").is_active());

    r.cmd(C::Go).unwrap();
    r.cmd(C::SetActiveCueList { sequence: r.a() }).unwrap();
    r.cmd(C::Go).unwrap();
    r.cmd(C::StopAll {
        fade_us: Some(TimeUs::ZERO),
    })
    .unwrap();
    r.advance(TimeUs::from_millis(100));
    assert!(!r.state(0, "2").is_active());
    assert!(!r.state(1, "2").is_active());
}

#[test]
fn cue_10_removing_the_active_list_falls_back_to_the_first() {
    let mut r = Rig::new();
    r.cmd(C::SetActiveCueList { sequence: r.b() }).unwrap();
    let removed = r.b();
    let mut next = (*r.doc).clone();
    next.sequences.retain(|s| s.id != removed);
    let next = Arc::new(next);
    r.runner.document_changed(&next, &[DocChange::Sequences]);
    r.doc = next;
    assert_eq!(r.runner.active_seq(), Some(r.a()));
    let evs = r.runner.tick(&r.doc);
    assert_eq!(active_events(&evs), vec![Some(r.a())]);
    assert!(r.runner.standby(&removed).is_none());
    // Runtime state seeding reports the active list (UI start-up, ARC-14).
    assert!(r.runner.state_events().iter().any(
        |e| matches!(e, RuntimeEvent::ActiveCueList { sequence } if sequence.as_ref() == Some(&r.a()))
    ));
}

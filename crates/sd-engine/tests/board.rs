//! Board sequence execution (BRD-01..BRD-08):
//! Grid structure, column launch with transitions, empty cell inheritance,
//! independent layers filter, auto-follow and skip, runtime commands.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use sd_core::RuntimeHandler;
use sd_core::clock::{ManualClock, TimeSource};
use sd_engine::testing::{CallLog, FakeAudio, FakeDocs, FakeResolver, FakeVideo};
use sd_engine::{EngineSet, NoControl, ShowRunner};
use sd_model::cue::{ContinueMode, Cue, CueState, Sequence, SequenceKind, Timing, kinds};
use sd_model::entities::*;
use sd_model::ids::AssetId;
use sd_model::{Command, CommandPayload as C, CommandSource, CueRef, Document, Event, TimeUs};
use serde_json::json;

struct Rig {
    runner: ShowRunner,
    doc: Arc<Document>,
    clock: ManualClock,
    calls: CallLog,
}

impl Rig {
    fn new(board: Sequence) -> Self {
        let mut doc = Document::new_default("TestBoard", "2026-01-01T00:00:00Z", "0.1.0");
        {
            let lib = Arc::make_mut(&mut doc.library);
            for p in ["intro.mp4", "loop.mp4", "bg.png", "audio.wav", "slides.pdf"] {
                lib.assets.push(Asset {
                    id: AssetId::from_raw(p),
                    kind: if p.ends_with(".wav") {
                        AssetKind::Audio
                    } else if p.ends_with(".png") {
                        AssetKind::Image
                    } else if p.ends_with(".pdf") {
                        AssetKind::Pdf
                    } else {
                        AssetKind::Video
                    },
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
            // Screen with 2 layers: Layer 1 (normal), Layer 2 (independent)
            let mut screen = Screen::new("MainScreen", 1920, 1080, 60);
            let mut l1 = Layer::new("Media 1");
            l1.independent = false;
            let mut l2 = Layer::new("Overlay (Independent)");
            l2.independent = true;
            screen.layers = vec![l1, l2];
            doc.screens = vec![Arc::new(screen)];
        }
        doc.sequences.push(Arc::new(board));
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
        Self {
            runner,
            doc,
            clock,
            calls,
        }
    }

    fn run(&mut self, payload: C) -> Vec<Event> {
        let cmd = Command::new(CommandSource::Ui, payload);
        self.runner.handle(&cmd, &self.doc).unwrap()
    }

    fn advance(&mut self, d: TimeUs) {
        let end = self.clock.now() + d;
        while self.clock.now() < end {
            self.clock.advance(TimeUs::from_millis(5));
            self.runner.tick(&self.doc);
        }
    }
}

fn media_cell(name: &str, asset: &str, layer: usize) -> Cue {
    Cue::new(kinds::MEDIA, name).with_params(json!({
        "asset": asset,
        "screen": "MainScreen",
        "layer": layer,
    }))
}

#[test]
fn brd_01_grid_structure_and_column_cues() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);

    let mut col1 = Cue::new(kinds::BOARD_COLUMN, "Intro").with_number("1");
    col1.children = vec![media_cell("Intro Video", "intro.mp4", 1)];

    let mut col2 = Cue::new(kinds::BOARD_COLUMN, "Scene 1").with_number("2");
    col2.children = vec![media_cell("Loop Video", "loop.mp4", 1)];

    board.children = vec![col1, col2];

    assert_eq!(board.kind, SequenceKind::Board);
    assert_eq!(board.children.len(), 2);
    assert_eq!(board.children[0].name, "Intro");
    assert_eq!(board.children[0].children[0].name, "Intro Video");
}

#[test]
fn brd_02_03_column_launch_and_transition() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let mut col1 = Cue::new(kinds::BOARD_COLUMN, "Scene 1").with_number("1");
    col1.timing.duration_us = Some(TimeUs::from_millis(500));
    let cell1 = media_cell("Clip 1", "intro.mp4", 1);
    let cell1_id = cell1.id.clone();
    col1.children = vec![cell1];
    let col1_id = col1.id.clone();

    board.children = vec![col1];
    let mut rig = Rig::new(board);

    // Launch column 1 via CueStart
    rig.run(C::CueStart {
        cue: CueRef::id(col1_id.clone()),
    });

    // Both column cue and its child cell are running
    assert_eq!(rig.runner.cue_state(&col1_id), CueState::Running);
    assert_eq!(rig.runner.cue_state(&cell1_id), CueState::Running);

    // Video engine received Show call
    let calls = rig.calls.lock().unwrap().clone();
    assert!(
        calls
            .iter()
            .any(|c| matches!(c, sd_engine::testing::Call::Show { .. })),
        "Expected Call::Show call, got: {calls:?}"
    );
}

#[test]
fn brd_04_empty_cell_inheritance() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);

    // Column 0 sets Media on Layer 1
    let mut col0 = Cue::new(kinds::BOARD_COLUMN, "Col 0").with_number("1");
    let cell0 = media_cell("Intro", "intro.mp4", 1);
    col0.children = vec![cell0];

    // Column 1 has NO cell on Layer 1 (empty cell)
    let col1 = Cue::new(kinds::BOARD_COLUMN, "Col 1").with_number("2");

    // Column 2 sets new Media on Layer 1
    let mut col2 = Cue::new(kinds::BOARD_COLUMN, "Col 2").with_number("3");
    let cell2 = media_cell("Next", "loop.mp4", 1);
    col2.children = vec![cell2];

    board.children = vec![col0, col1, col2];

    // Check direct cell lookups
    assert!(board.board_cell_for_layer(0, "1").is_some());
    assert!(board.board_cell_for_layer(1, "1").is_none());
    assert!(board.board_cell_for_layer(2, "1").is_some());

    // Check BRD-04 effective cell inheritance
    let eff0 = board.board_effective_cell(0, "1");
    assert!(eff0.is_some());
    let (c0, inherited0) = eff0.unwrap();
    assert_eq!(c0.name, "Intro");
    assert!(!inherited0, "Col 0 defines cell directly");

    let eff1 = board.board_effective_cell(1, "1");
    assert!(eff1.is_some());
    let (c1, inherited1) = eff1.unwrap();
    assert_eq!(c1.name, "Intro");
    assert!(inherited1, "Col 1 inherits cell from Col 0");

    let eff2 = board.board_effective_cell(2, "1");
    assert!(eff2.is_some());
    let (c2, inherited2) = eff2.unwrap();
    assert_eq!(c2.name, "Next");
    assert!(!inherited2, "Col 2 defines cell directly");
}

#[test]
fn brd_06_independent_layers_are_not_affected_by_column_launch() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let mut col1 = Cue::new(kinds::BOARD_COLUMN, "Col 1").with_number("1");
    // Layer 1 is normal, Layer 2 is independent (configured in Rig::new)
    let normal_cell = media_cell("Normal", "intro.mp4", 1);
    let normal_id = normal_cell.id.clone();
    let independent_cell = media_cell("Independent Overlay", "bg.png", 2);
    let indep_id = independent_cell.id.clone();
    col1.children = vec![normal_cell, independent_cell];
    let col1_id = col1.id.clone();

    board.children = vec![col1];
    let mut rig = Rig::new(board);

    rig.run(C::CueStart {
        cue: CueRef::id(col1_id),
    });

    // Normal cell runs
    assert_eq!(rig.runner.cue_state(&normal_id), CueState::Running);
    // Independent layer cell is skipped by column launch (VID-16 / BRD-06)
    assert_eq!(rig.runner.cue_state(&indep_id), CueState::Idle);
}

#[test]
fn brd_07_auto_follow_and_skip_column() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);

    // Column 1 has AutoFollow and a short wait cue
    let mut col1 = Cue::new(kinds::BOARD_COLUMN, "Col 1").with_number("1");
    col1.continue_mode = ContinueMode::AutoFollow;
    let mut wait1 = Cue::new(kinds::WAIT, "Wait 10ms");
    wait1.timing = Timing {
        duration_us: Some(TimeUs::from_millis(10)),
        ..Default::default()
    };
    let wait1_id = wait1.id.clone();
    col1.children = vec![wait1];
    let col1_id = col1.id.clone();

    // Column 2 is disabled (skipped for rehearsal - BRD-07)
    let mut col2 = Cue::new(kinds::BOARD_COLUMN, "Col 2 Skipped").with_number("2");
    col2.enabled = false;
    let col2_id = col2.id.clone();

    // Column 3 is the destination column
    let mut col3 = Cue::new(kinds::BOARD_COLUMN, "Col 3 Target").with_number("3");
    let mut wait3 = Cue::new(kinds::WAIT, "Wait 50ms");
    wait3.timing = Timing {
        duration_us: Some(TimeUs::from_millis(50)),
        ..Default::default()
    };
    let wait3_id = wait3.id.clone();
    col3.children = vec![wait3];
    let col3_id = col3.id.clone();

    board.children = vec![col1, col2, col3];
    let board_id = board.id.clone();
    let mut rig = Rig::new(board);

    // Launch column 1
    rig.run(C::BoardColumnLaunch {
        board: Some(board_id.clone()),
        column: 0,
    });
    assert_eq!(rig.runner.cue_state(&col1_id), CueState::Running);

    // Advance clock past wait1 (25 ms)
    rig.advance(TimeUs::from_millis(25));

    // Column 1 finished
    assert_eq!(rig.runner.cue_state(&col1_id), CueState::Finished);
    assert_eq!(rig.runner.cue_state(&wait1_id), CueState::Finished);

    // Column 2 was skipped (disabled), so Column 3 was automatically launched!
    assert_eq!(rig.runner.cue_state(&col2_id), CueState::Idle);
    assert_eq!(rig.runner.cue_state(&col3_id), CueState::Running);
    assert_eq!(rig.runner.cue_state(&wait3_id), CueState::Running);
}

#[test]
fn brd_08_board_column_launch_command() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let mut col1 = Cue::new(kinds::BOARD_COLUMN, "Col 1").with_number("1");
    let c1 = media_cell("Media 1", "intro.mp4", 1);
    let c1_id = c1.id.clone();
    col1.children = vec![c1];

    let mut col2 = Cue::new(kinds::BOARD_COLUMN, "Col 2").with_number("2");
    let c2 = media_cell("Media 2", "loop.mp4", 1);
    let c2_id = c2.id.clone();
    col2.children = vec![c2];

    board.children = vec![col1, col2];
    let mut rig = Rig::new(board);

    // Launch column index 1 via BoardColumnLaunch
    rig.run(C::BoardColumnLaunch {
        board: None,
        column: 1,
    });
    assert_eq!(rig.runner.cue_state(&c2_id), CueState::Running);
    assert_eq!(rig.runner.cue_state(&c1_id), CueState::Idle);

    // Launch column index 0 via Action { name: "board.column.launch" }
    rig.run(C::Action {
        name: "board.column.launch".into(),
        args: json!({ "column": 0 }),
    });
    assert_eq!(rig.runner.cue_state(&c1_id), CueState::Running);
}

#[test]
fn brd_09_slide_trigger_starts_timer_on_specific_slide() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);

    // Column 1 opens presentation at slide 3
    let mut col1 = Cue::new(kinds::BOARD_COLUMN, "Col 1").with_number("1");
    let doc_cue = Cue::new(kinds::DOCUMENT, "Intro Presentation").with_params(json!({
        "asset": "slides.pdf",
        "action": "open",
        "page": 3,
        "screen": "MainScreen",
        "layer": 1,
    }));
    let doc_id = doc_cue.id.clone();
    col1.children = vec![doc_cue];

    // Quiz timer cue that triggers on slide 3
    let mut timer_cue = Cue::new(kinds::QUIZ_TIMER, "Quiz Timer 30s").with_params(json!({
        "screen": "MainScreen",
        "layer": 2,
        "duration_sec": 30,
        "trigger_slide": 3,
    }));
    timer_cue.triggers = vec![sd_model::cue::Trigger::Slide {
        slide: 3,
        asset: Some(AssetId::from_raw("slides.pdf")),
    }];
    let timer_id = timer_cue.id.clone();
    board.children = vec![col1, timer_cue];

    let mut rig = Rig::new(board);

    // Before launch: both cues are Idle
    assert_eq!(rig.runner.cue_state(&doc_id), CueState::Idle);
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Idle);

    // Launch Column 1 (which opens slide 3)
    rig.run(C::BoardColumnLaunch {
        board: None,
        column: 0,
    });

    // Document cue ran and finished (page opened), and the Slide trigger fired the Quiz Timer!
    assert_eq!(rig.runner.cue_state(&doc_id), CueState::Finished);
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Running);
}

fn doc_open(name: &str, page: u32, layer: usize) -> Cue {
    Cue::new(kinds::DOCUMENT, name).with_params(json!({
        "asset": "slides.pdf",
        "action": "open",
        "page": page,
        "screen": "MainScreen",
        "layer": layer,
    }))
}

fn quiz(name: &str, layer: usize, secs: u32) -> Cue {
    Cue::new(kinds::QUIZ_TIMER, name).with_params(json!({
        "screen": "MainScreen",
        "layer": layer,
        "duration_sec": secs,
    }))
}

fn on_slide(mut c: Cue, slide: u32) -> Cue {
    c.triggers = vec![sd_model::cue::Trigger::Slide {
        slide,
        asset: Some(AssetId::from_raw("slides.pdf")),
    }];
    c
}

fn shows_on(rig: &Rig, layer: usize) -> Vec<String> {
    rig.calls
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            sd_engine::testing::Call::Show { slot, content } if slot.layer == layer => {
                Some(content.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn trg_03_slide_trigger_reopening_the_same_slide_does_not_loop() {
    // A document cue triggered by slide 2 that itself opens slide 2 (same layer) used to
    // recurse until the stack overflowed.
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let opener = doc_open("Open p2", 2, 1);
    let opener_id = opener.id.clone();
    let again = on_slide(doc_open("Reopen p2", 2, 1), 2);
    let again_id = again.id.clone();
    board.children = vec![opener, again];
    let mut rig = Rig::new(board);
    rig.run(C::CueStart {
        cue: CueRef::id(opener_id),
    });
    assert_ne!(rig.runner.cue_state(&again_id), CueState::Idle);
    let renders = rig
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| matches!(c, sd_engine::testing::Call::RenderPage(..)))
        .count();
    assert!(renders <= 3, "{renders} page renders");
}

#[test]
fn trg_03_slide_trigger_fires_once_per_slide_reached_not_per_render() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let opener = doc_open("Deck", 3, 1);
    let opener_id = opener.id.clone();
    let timer = on_slide(quiz("Timer", 2, 30), 3);
    let timer_id = timer.id.clone();
    board.children = vec![opener, timer];
    let mut rig = Rig::new(board);
    rig.run(C::CueStart {
        cue: CueRef::id(opener_id),
    });
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Running);
    rig.run(C::CueStop {
        cue: CueRef::id(timer_id.clone()),
        fade_us: None,
        hard: false,
    });
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Stopped);
    // Re-rendering slide 3 (blackout on/off) is not "reaching" it again.
    for on in [true, false] {
        rig.run(C::DocBlack {
            target: "presenter".into(),
            on: Some(on),
        });
    }
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Stopped);
    // Leaving and coming back is.
    rig.run(C::DocNext {
        target: "presenter".into(),
    });
    rig.run(C::DocPrev {
        target: "presenter".into(),
    });
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Running);
}

#[test]
fn trg_03_slide_triggers_do_not_fire_in_manual_mode() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let opener = doc_open("Deck", 3, 1);
    let opener_id = opener.id.clone();
    let timer = on_slide(quiz("Timer", 2, 30), 3);
    let timer_id = timer.id.clone();
    board.children = vec![opener, timer];
    let mut rig = Rig::new(board);
    rig.run(C::SetRunMode {
        mode: RunMode::Manual,
    });
    rig.run(C::CueStart {
        cue: CueRef::id(opener_id),
    });
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Idle);
}

#[test]
fn quiz_timer_countdown_holds_during_global_pause() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let timer = quiz("Timer", 1, 20);
    let timer_id = timer.id.clone();
    board.children = vec![timer];
    let mut rig = Rig::new(board);
    rig.run(C::CueStart {
        cue: CueRef::id(timer_id.clone()),
    });
    rig.advance(TimeUs::from_secs(5));
    rig.run(C::PauseAll);
    rig.advance(TimeUs::from_secs(30));
    rig.run(C::ResumeAll);
    rig.advance(TimeUs::from_millis(2500));
    assert_eq!(
        rig.runner.cue_state(&timer_id),
        CueState::Running,
        "15 s of the countdown are left after the pause"
    );
    let last = shows_on(&rig, 0).last().cloned().unwrap();
    assert!(
        last == "quiz_timer#13" || last == "quiz_timer#14",
        "last frame {last}"
    );
    rig.advance(TimeUs::from_secs(14));
    assert_eq!(rig.runner.cue_state(&timer_id), CueState::Finished);
}

#[test]
fn quiz_timer_stops_ticking_when_other_content_takes_its_layer() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    let timer = quiz("Timer", 1, 30);
    let timer_id = timer.id.clone();
    let clip = media_cell("Clip", "bg.png", 1);
    let clip_id = clip.id.clone();
    board.children = vec![timer, clip];
    let mut rig = Rig::new(board);
    rig.run(C::CueStart {
        cue: CueRef::id(timer_id.clone()),
    });
    rig.advance(TimeUs::from_secs(2));
    rig.run(C::CueStart {
        cue: CueRef::id(clip_id),
    });
    rig.advance(TimeUs::from_secs(3));
    let last = shows_on(&rig, 0).last().cloned().unwrap();
    assert!(
        last.ends_with("bg.png"),
        "timer painted over the image: {last}"
    );
    assert_ne!(rig.runner.cue_state(&timer_id), CueState::Running);
}

#[test]
fn quick_layer_timer_replaces_a_playing_video_and_its_sound() {
    let mut board = Sequence::new("ShowBoard", SequenceKind::Board);
    board.children = vec![];
    let mut rig = Rig::new(board);
    rig.run(C::LayerPlay {
        screen: "MainScreen".into(),
        layer: "1".into(),
        asset: AssetId::from_raw("intro.mp4"),
        looping: true,
        fade_us: None,
    });
    rig.advance(TimeUs::from_secs(1));
    rig.run(C::LayerTimer {
        screen: "MainScreen".into(),
        layer: "1".into(),
        duration_sec: 10,
    });
    rig.advance(TimeUs::from_secs(2));
    let last = shows_on(&rig, 0).last().cloned().unwrap();
    assert!(last.starts_with("quiz_timer#"), "{last}");
    let calls = rig.calls.lock().unwrap().clone();
    let started = calls
        .iter()
        .filter(|c| matches!(c, sd_engine::testing::Call::Start { .. }))
        .count();
    let stopped = calls
        .iter()
        .filter(|c| matches!(c, sd_engine::testing::Call::Stop { .. }))
        .count();
    assert_eq!(
        started, stopped,
        "the video's sound keeps playing: {calls:?}"
    );
}

#[test]
fn quiz_timer_cue_runs_from_a_regular_cue_list() {
    // A quiz timer added through "+ Cue" lives in an ordinary cue list, not in a board.
    let mut list = Sequence::new("Main", SequenceKind::CueList);
    let timer = Cue::new(kinds::QUIZ_TIMER, "Quiz timer").with_params(json!({
        "screen": "MainScreen",
        "layer": 2,
        "duration_sec": 30,
    }));
    let alias = Cue::new("quiz_timer", "Legacy kind").with_params(json!({
        "screen": "MainScreen",
        "layer": 1,
        "duration_sec": 10,
    }));
    let (t_id, a_id) = (timer.id.clone(), alias.id.clone());
    list.children = vec![timer, alias];
    let mut rig = Rig::new(list);
    rig.run(C::CueStart {
        cue: CueRef::id(t_id.clone()),
    });
    rig.run(C::CueStart {
        cue: CueRef::id(a_id.clone()),
    });
    assert_eq!(rig.runner.cue_state(&t_id), CueState::Running);
    assert_eq!(rig.runner.cue_state(&a_id), CueState::Running);
}

#[test]
fn document_cue_defaults_written_by_the_ui_parse() {
    // The exact params `sd_ui::actions::new_cue` / `cue_for_asset` write for a presentation.
    let p: sd_engine::params::DocumentParams = sd_engine::params::parse(&json!({
        "action": "open",
        "asset": "slides.pdf",
        "page": 1,
        "screen": "MainScreen",
        "layer": 1,
        "on_end": "hold",
    }))
    .unwrap();
    assert_eq!(p.page, Some(1));
    // The legacy bare-string transition the UI used to write is rejected by strict parsing.
    assert!(
        sd_engine::params::parse::<sd_engine::params::DocumentParams>(
            &json!({"asset": "slides.pdf", "transition": "cut"})
        )
        .is_err()
    );
}

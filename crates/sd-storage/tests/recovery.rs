//! DAT-07 / NFR-06: autosave, journal and crash recovery.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sd_core::{Core, EventBus};
use sd_model::cue::{Cue, kinds};
use sd_model::{Command, CommandPayload, Document};
use sd_storage::autosave::{self, AUTOSAVE_DIR, JOURNAL_FILE};
use sd_storage::project::create_project;
use sd_storage::{
    Autosaver, JournalWriter, LoadOptions, RecoverySource, SaveOptions, detect_recovery,
    load_project, recover, save_project,
};

fn rename(n: &str) -> Command {
    Command::ui(CommandPayload::ProjectRename { name: n.into() })
}

fn insert_cue(core: &Core, name: &str) -> Command {
    let seq = core.document().sequences[0].id.clone();
    Command::ui(CommandPayload::CueInsert {
        sequence: seq,
        parent: None,
        index: None,
        cue: Cue::new(kinds::MEMO, name),
    })
}

/// Opens a project like the app does: core + journal observer.
fn open(root: &Path) -> (Core, JournalWriter) {
    let loaded = load_project(root, &LoadOptions::new()).unwrap();
    let journal = JournalWriter::start(root, &loaded.fingerprint).unwrap();
    let mut core = Core::new(loaded.document, EventBus::new());
    core.set_observer(Box::new(journal.clone()));
    (core, journal)
}

#[test]
fn edits_during_save_survive_recovery_once() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    let mut loaded = create_project(&root, "Show").unwrap();
    let (mut core, journal) = open(&root);
    core.execute(insert_cue(&core, "saved")).unwrap();
    let snapshot = core.document().clone();
    let checkpoint = journal.checkpoint().unwrap();
    core.execute(insert_cue(&core, "during save")).unwrap();
    let report =
        save_project(&root, &snapshot, &mut loaded.files, &SaveOptions::default()).unwrap();
    journal
        .rebase(&report.fingerprint, Some(checkpoint))
        .unwrap();
    let restored = recover(&root, &LoadOptions::new()).unwrap();
    assert_eq!(restored.project.document, **core.document());
    assert_eq!(
        restored.source,
        RecoverySource::Journal {
            applied: 1,
            failed: 0
        }
    );
}

#[test]
fn nfr_06_crash_without_save_is_fully_recovered_from_journal() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    create_project(&root, "Show").unwrap();

    let expected: Document = {
        let (mut core, journal) = open(&root);
        core.execute(rename("A")).unwrap();
        core.execute(insert_cue(&core, "one")).unwrap();
        core.execute(insert_cue(&core, "two")).unwrap();
        core.execute(Command::ui(CommandPayload::Undo)).unwrap(); // removes "two"
        core.execute(insert_cue(&core, "three")).unwrap();
        core.execute(Command::ui(CommandPayload::Undo)).unwrap();
        core.execute(Command::ui(CommandPayload::Redo)).unwrap(); // "three" back
        // Undo group (e.g. fader drag): one undo must revert all of it after replay too.
        autosave::begin_undo_group(&mut core, &journal, "drag");
        for i in 0..5 {
            core.execute(rename(&format!("drag{i}"))).unwrap();
        }
        autosave::end_undo_group(&mut core, &journal);
        core.execute(Command::ui(CommandPayload::Undo)).unwrap(); // back to "A"
        core.execute(rename("Final")).unwrap();
        // A rejected command is not journaled.
        assert!(
            core.execute(Command::ui(CommandPayload::AssetRemove {
                id: sd_model::ids::AssetId::from_raw("nope")
            }))
            .is_err()
        );
        assert!(journal.last_error().is_none());
        (**core.document()).clone()
        // core + journal dropped here without saving = crash (kill -9 keeps flushed lines).
    };

    let info = detect_recovery(&root).unwrap();
    assert!(info.needed());
    assert_eq!(info.journal_commands, 14);

    let rec = recover(&root, &LoadOptions::new()).unwrap();
    assert_eq!(
        rec.source,
        RecoverySource::Journal {
            applied: 14,
            failed: 0
        },
        "{:?}",
        rec.warnings
    );
    assert_eq!(rec.project.document, expected);
    assert_eq!(rec.project.document.project.name, "Final");
    let names: Vec<_> = rec.project.document.sequences[0]
        .children
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, vec!["one", "three"]);
}

#[test]
fn nfr_06_torn_last_line_is_ignored() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    create_project(&root, "Show").unwrap();
    {
        let (mut core, _j) = open(&root);
        core.execute(rename("Kept")).unwrap();
    }
    // Simulate a crash in the middle of writing the next line.
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(root.join(JOURNAL_FILE))
        .unwrap();
    std::io::Write::write_all(
        &mut f,
        br#"{"id":"x","source":"ui","payload":{"kind":"project.ren"#,
    )
    .unwrap();
    let rec = recover(&root, &LoadOptions::new()).unwrap();
    assert_eq!(rec.project.document.project.name, "Kept");
    assert!(rec.warnings.iter().any(|w| w.contains("unreadable")));
}

#[test]
fn dat_07_save_truncates_journal_and_stale_journal_is_ignored() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    let created = create_project(&root, "Show").unwrap();
    let mut files = created.files;
    let (mut core, journal) = open(&root);
    core.execute(rename("Saved")).unwrap();
    let stale_journal = fs::read(root.join(JOURNAL_FILE)).unwrap();
    let report = save_project(&root, core.document(), &mut files, &SaveOptions::default()).unwrap();
    journal.reset(&report.fingerprint).unwrap();
    core.mark_saved();
    assert!(!detect_recovery(&root).unwrap().needed());
    assert!(journal.is_empty());

    // Crash between save and journal reset: the old journal no longer matches the files.
    fs::write(root.join(JOURNAL_FILE), stale_journal).unwrap();
    assert!(
        !detect_recovery(&root).unwrap().needed(),
        "stale journal must not trigger recovery"
    );
    let rec = recover(&root, &LoadOptions::new()).unwrap();
    assert_eq!(rec.source, RecoverySource::Saved);
    assert_eq!(rec.project.document.project.name, "Saved");
}

#[test]
fn dat_07_autosave_every_interval_only_when_dirty_and_changed() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    create_project(&root, "Show").unwrap();
    let (mut core, _j) = open(&root);
    let mut a = Autosaver::new(&root).with_keep(3);
    let t0 = Instant::now();

    assert!(
        a.tick_at(core.document(), core.is_dirty(), t0)
            .unwrap()
            .is_none(),
        "clean → no autosave"
    );
    core.execute(rename("1")).unwrap();
    assert!(
        a.tick_at(core.document(), core.is_dirty(), t0)
            .unwrap()
            .is_some()
    );
    core.execute(rename("2")).unwrap();
    assert!(
        a.tick_at(core.document(), true, t0 + Duration::from_secs(5))
            .unwrap()
            .is_none(),
        "< 10 s"
    );
    assert!(
        a.tick_at(core.document(), true, t0 + Duration::from_secs(10))
            .unwrap()
            .is_some()
    );
    assert!(
        a.tick_at(core.document(), true, t0 + Duration::from_secs(30))
            .unwrap()
            .is_none(),
        "unchanged"
    );
    for i in 0..5 {
        core.execute(rename(&format!("n{i}"))).unwrap();
        a.tick_at(core.document(), true, t0 + Duration::from_secs(40 + 10 * i))
            .unwrap()
            .unwrap();
    }
    let kept = fs::read_dir(root.join(AUTOSAVE_DIR)).unwrap().count();
    assert_eq!(kept, 3, "keeps the last N snapshots");
}

#[test]
fn dat_07_recover_from_autosave_when_journal_is_missing() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    create_project(&root, "Show").unwrap();
    // Make sure the autosave timestamp is strictly newer than show.json's mtime.
    std::thread::sleep(Duration::from_millis(20));
    let expected = {
        let (mut core, _j) = open(&root);
        core.execute(rename("Autosaved")).unwrap();
        let mut a = Autosaver::new(&root);
        a.tick(core.document(), true).unwrap().unwrap();
        (**core.document()).clone()
    };
    fs::remove_file(root.join(JOURNAL_FILE)).unwrap();
    let info = detect_recovery(&root).unwrap();
    assert!(info.newer_autosave.is_some());
    let rec = recover(&root, &LoadOptions::new()).unwrap();
    assert!(matches!(rec.source, RecoverySource::Autosave(_)));
    assert_eq!(rec.project.document, expected);

    // A full save supersedes autosaves.
    let mut loaded = load_project(&root, &LoadOptions::new()).unwrap();
    save_project(
        &root,
        &rec.project.document,
        &mut loaded.files,
        &SaveOptions::default(),
    )
    .unwrap();
    assert!(detect_recovery(&root).unwrap().newer_autosave.is_none());
    autosave::discard_recovery(&root).unwrap();
}

#[test]
fn dat_07_journal_lines_are_commands() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Show.sdshow");
    create_project(&root, "Show").unwrap();
    let (mut core, _j) = open(&root);
    core.execute(rename("X")).unwrap();
    let text = fs::read_to_string(root.join(JOURNAL_FILE)).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 2, "header + one command");
    let cmd: Command = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(
        cmd.payload,
        CommandPayload::ProjectRename { name: "X".into() }
    );
    let _ = Arc::clone(core.document());
}

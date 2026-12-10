//! The single-writer core (ARC-12): executes commands in order, owns the document and the
//! undo stack, enforces Edit/Show rules (SAFE-01) and publishes events and snapshots.

use std::collections::BTreeSet;
use std::sync::Arc;

use arc_swap::ArcSwap;
use sd_model::command::{AppMode, CommandClass};
use sd_model::event::{DocChange, RuntimeEvent};
use sd_model::{Command, CommandError, CommandPayload, Document, ErrorCode, Event};

use crate::Snapshot;
use crate::apply::apply_edit;
use crate::events::EventBus;
use crate::undo::UndoStack;

/// Executes Runtime commands (GO, Stop, Next slide …). Implemented by `sd-engine`.
pub trait RuntimeHandler: Send {
    /// Must return within ~1 ms (ARC-12); heavy work goes to jobs/engine threads.
    fn handle(&mut self, cmd: &Command, doc: &Snapshot) -> Result<Vec<Event>, CommandError>;
    /// The document changed (edit, undo, open). Re-arm, re-route, etc.
    fn document_changed(&mut self, _doc: &Snapshot, _changes: &[DocChange]) {}
    /// Events that reconstruct the current runtime state (standby, cue states, run mode,
    /// pause, document pages…) for late subscribers (UI, HTTP `/state`).
    fn state_events(&self) -> Vec<RuntimeEvent> {
        Vec::new()
    }
    /// Called periodically by [`crate::CoreHandle`] (≈ every few ms).
    fn tick(&mut self, _doc: &Snapshot) -> Vec<Event> {
        Vec::new()
    }
}

/// Observes successful edits — used for the command journal (DAT-07, NFR-06).
pub trait EditObserver: Send {
    fn edit_applied(&mut self, cmd: &Command);
    /// An undo group started (e.g. a fader drag) — journal it so replay groups the same way.
    fn group_begun(&mut self, _label: &str) {}
    /// The current undo group ended.
    fn group_ended(&mut self) {}
}

pub struct Core {
    doc: Snapshot,
    published: Arc<ArcSwap<Document>>,
    undo: UndoStack,
    app_mode: AppMode,
    read_only: bool,
    dirty: bool,
    /// Edit command kinds still allowed in Show mode (SAFE-01 "allowed list").
    show_allowlist: BTreeSet<String>,
    bus: EventBus,
    runtime: Option<Box<dyn RuntimeHandler>>,
    observer: Option<Box<dyn EditObserver>>,
    /// Panics caught in the runtime tick (§8.7 "panic in the core").
    tick_panics: u64,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("project", &self.doc.project.name)
            .field("app_mode", &self.app_mode)
            .field("read_only", &self.read_only)
            .field("dirty", &self.dirty)
            .field("undo_depth", &self.undo.len())
            .finish()
    }
}

impl Core {
    pub fn new(doc: Document, bus: EventBus) -> Self {
        let doc = Arc::new(doc);
        Self {
            published: Arc::new(ArcSwap::new(Arc::clone(&doc))),
            doc,
            undo: UndoStack::default(),
            app_mode: AppMode::Edit,
            read_only: false,
            dirty: false,
            show_allowlist: BTreeSet::new(),
            bus,
            runtime: None,
            observer: None,
            tick_panics: 0,
        }
    }

    pub fn set_runtime(&mut self, rt: Box<dyn RuntimeHandler>) {
        self.runtime = Some(rt);
        if let Some(rt) = self.runtime.as_mut() {
            rt.document_changed(&self.doc, &[DocChange::All]);
        }
    }
    pub fn set_observer(&mut self, obs: Box<dyn EditObserver>) {
        self.observer = Some(obs);
    }
    pub fn set_read_only(&mut self, ro: bool) {
        self.read_only = ro;
    }
    pub fn read_only(&self) -> bool {
        self.read_only
    }
    pub fn allow_in_show(&mut self, kind: &str) {
        self.show_allowlist.insert(kind.to_owned());
    }
    pub fn app_mode(&self) -> AppMode {
        self.app_mode
    }
    pub fn document(&self) -> &Snapshot {
        &self.doc
    }
    /// Lock-free snapshot cell shared with readers (ARC-13).
    pub fn snapshot_cell(&self) -> Arc<ArcSwap<Document>> {
        Arc::clone(&self.published)
    }
    pub fn bus(&self) -> &EventBus {
        &self.bus
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    /// Mark the document as having unsaved changes (e.g. after crash recovery).
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
        self.bus
            .publish(Event::RuntimeChanged(RuntimeEvent::Saved { dirty: true }));
    }
    pub fn mark_saved(&mut self) {
        self.dirty = false;
        self.bus
            .publish(Event::RuntimeChanged(RuntimeEvent::Saved { dirty: false }));
    }
    pub fn undo_stack(&self) -> &UndoStack {
        &self.undo
    }
    /// Start/stop merging edits into one undo record (e.g. while dragging a fader).
    pub fn begin_undo_group(&mut self, label: &str) {
        self.undo.begin_group(label);
        if let Some(o) = self.observer.as_mut() {
            o.group_begun(label);
        }
    }
    pub fn end_undo_group(&mut self) {
        self.undo.end_group();
        if let Some(o) = self.observer.as_mut() {
            o.group_ended();
        }
    }

    /// Replace the whole document (open / recover). Clears undo history.
    pub fn replace_document(&mut self, doc: Document) {
        self.doc = Arc::new(doc);
        self.undo.clear();
        self.dirty = false;
        self.install_changes(vec![DocChange::All]);
        self.publish_undo_state();
    }

    /// Execute one command (ARC-10..15). Events are both returned and published.
    pub fn execute(&mut self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        let res =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.execute_inner(&cmd)));
        match res {
            Ok(r) => r,
            Err(_) => {
                let alert = sd_model::Alert::new(
                    sd_model::AlertLevel::Critical,
                    "core.panic",
                    format!("internal error while executing `{}`", cmd.payload.kind()),
                    "The show continues. Save the project and restart when convenient; a crash report was written.",
                )
                .with_source("core");
                self.bus.publish(Event::Alert(alert));
                Err(CommandError::new(
                    ErrorCode::Internal,
                    "internal error",
                    "See the crash report.",
                ))
            }
        }
    }

    fn execute_inner(&mut self, cmd: &Command) -> Result<Vec<Event>, CommandError> {
        let kind = cmd.payload.kind();
        match cmd.payload.class() {
            CommandClass::Edit => {
                self.check_editable(&kind)?;
                let mut next = (*self.doc).clone();
                let changes = apply_edit(&mut next, &cmd.payload)?;
                let before = Arc::clone(&self.doc);
                let after = Arc::new(next);
                self.undo.push(
                    &label_for(&cmd.payload),
                    before,
                    Arc::clone(&after),
                    changes.clone(),
                );
                self.doc = after;
                self.dirty = true;
                if let Some(o) = self.observer.as_mut() {
                    o.edit_applied(cmd);
                }
                let events = self.install_changes(changes);
                self.publish_undo_state();
                Ok(events)
            }
            CommandClass::Meta => {
                self.check_editable(&kind)?;
                let (target, changes) = match cmd.payload {
                    CommandPayload::Undo => {
                        let r = self.undo.undo().ok_or_else(|| {
                            CommandError::new(ErrorCode::NothingToUndo, "nothing to undo", "")
                        })?;
                        (r.before, r.changes)
                    }
                    _ => {
                        let r = self.undo.redo().ok_or_else(|| {
                            CommandError::new(ErrorCode::NothingToRedo, "nothing to redo", "")
                        })?;
                        (r.after, r.changes)
                    }
                };
                self.doc = target;
                self.dirty = true;
                if let Some(o) = self.observer.as_mut() {
                    o.edit_applied(cmd);
                }
                let events = self.install_changes(changes);
                self.publish_undo_state();
                Ok(events)
            }
            CommandClass::Runtime => {
                if let CommandPayload::SetAppMode { mode } = cmd.payload {
                    self.app_mode = mode;
                    let ev = Event::RuntimeChanged(RuntimeEvent::AppMode { mode });
                    self.bus.publish(ev.clone());
                    let mut events = vec![ev];
                    if let Some(rt) = self.runtime.as_mut() {
                        if let Ok(more) = rt.handle(cmd, &self.doc) {
                            self.bus.publish_all(more.clone());
                            events.extend(more);
                        }
                    }
                    return Ok(events);
                }
                let rt = self
                    .runtime
                    .as_mut()
                    .ok_or_else(|| CommandError::unavailable("playback engine is not running"))?;
                let events = rt.handle(cmd, &self.doc)?;
                self.bus.publish_all(events.clone());
                Ok(events)
            }
        }
    }

    /// Current runtime state as a replayable list of events (see
    /// [`RuntimeHandler::state_events`]); always starts with the app mode.
    pub fn runtime_state(&self) -> Vec<RuntimeEvent> {
        let mut v = vec![RuntimeEvent::AppMode {
            mode: self.app_mode,
        }];
        if let Some(rt) = self.runtime.as_ref() {
            v.extend(rt.state_events());
        }
        v.push(RuntimeEvent::UndoState {
            can_undo: self.undo.can_undo(),
            can_redo: self.undo.can_redo(),
            undo_label: self.undo.undo_label(),
            redo_label: self.undo.redo_label(),
        });
        v.push(RuntimeEvent::Saved { dirty: self.dirty });
        v
    }

    /// Ask the runtime to re-sync with the document (e.g. after plugins registered new cue
    /// kinds, so upcoming cues are re-armed).
    pub fn refresh_runtime(&mut self) {
        if let Some(rt) = self.runtime.as_mut() {
            rt.document_changed(&self.doc, &[DocChange::All]);
        }
    }

    /// Periodic tick forwarded to the runtime handler.
    ///
    /// A panic inside the runtime is caught (§8.7): the core thread survives, the crash report
    /// is written by the panic hook, and a critical alert is raised (first time and then every
    /// 1000th time, so a broken tick cannot flood the UI).
    pub fn tick(&mut self) {
        let doc = Arc::clone(&self.doc);
        let Some(rt) = self.runtime.as_mut() else {
            return;
        };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt.tick(&doc))) {
            Ok(events) => self.bus.publish_all(events),
            Err(_) => {
                self.tick_panics += 1;
                if self.tick_panics % 1000 == 1 {
                    let alert = sd_model::Alert::new(
                        sd_model::AlertLevel::Critical,
                        "core.panic",
                        "internal error in the show scheduler",
                        "The application keeps running. Save the project and restart when \
                         convenient; a crash report was written.",
                    )
                    .with_source("core");
                    self.bus.publish(Event::Alert(alert));
                }
            }
        }
    }

    /// How many runtime ticks panicked so far (diagnostics).
    pub fn tick_panics(&self) -> u64 {
        self.tick_panics
    }

    fn check_editable(&self, kind: &str) -> Result<(), CommandError> {
        if self.read_only {
            return Err(CommandError::new(
                ErrorCode::ReadOnly,
                "the project is open read-only",
                "It was saved by a newer Orpheus version. Use “Save as copy” to edit.",
            ));
        }
        if self.app_mode == AppMode::Show && !self.show_allowlist.contains(kind) {
            return Err(CommandError::forbidden_in_show(kind));
        }
        Ok(())
    }

    fn install_changes(&mut self, changes: Vec<DocChange>) -> Vec<Event> {
        self.published.store(Arc::clone(&self.doc));
        if let Some(rt) = self.runtime.as_mut() {
            rt.document_changed(&self.doc, &changes);
        }
        let ev = Event::DocumentChanged { changes };
        self.bus.publish(ev.clone());
        vec![ev]
    }

    fn publish_undo_state(&self) {
        self.bus
            .publish(Event::RuntimeChanged(RuntimeEvent::UndoState {
                can_undo: self.undo.can_undo(),
                can_redo: self.undo.can_redo(),
                undo_label: self.undo.undo_label(),
                redo_label: self.undo.redo_label(),
            }));
    }
}

fn label_for(p: &CommandPayload) -> String {
    match p {
        CommandPayload::Batch { label, .. } => label.clone(),
        other => other.kind(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::cue::{Cue, kinds};
    use sd_model::entities::*;

    fn core() -> Core {
        Core::new(
            Document::new_default("Test", "2026-01-01T00:00:00Z", "0.1.0"),
            EventBus::new(),
        )
    }

    fn rename(n: &str) -> Command {
        Command::ui(CommandPayload::ProjectRename { name: n.into() })
    }

    /// §8.7 "Паника в ядре": a panicking runtime tick does not kill the core; commands keep
    /// working and one critical alert is published.
    #[test]
    fn fail_core_panic_in_runtime_tick_is_caught_and_reported() {
        struct Boom;
        impl RuntimeHandler for Boom {
            fn handle(&mut self, _c: &Command, _d: &Snapshot) -> Result<Vec<Event>, CommandError> {
                Ok(Vec::new())
            }
            fn tick(&mut self, _d: &Snapshot) -> Vec<Event> {
                std::panic::panic_any("scheduler bug")
            }
        }
        let mut c = core();
        let rx = c.bus().subscribe();
        c.set_runtime(Box::new(Boom));
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {})); // keep the test output clean
        for _ in 0..5 {
            c.tick();
        }
        std::panic::set_hook(prev);
        assert_eq!(c.tick_panics(), 5);
        let alerts: Vec<_> = rx
            .try_iter()
            .filter(|e| matches!(&**e, Event::Alert(a) if a.code == "core.panic"))
            .collect();
        assert_eq!(alerts.len(), 1, "one alert, not one per tick");
        c.execute(rename("still alive")).unwrap();
        assert_eq!(c.document().project.name, "still alive");
    }

    #[test]
    fn arc_17_undo_redo_round_trip() {
        let mut c = core();
        let original = (**c.document()).clone();
        c.execute(rename("A")).unwrap();
        c.execute(rename("B")).unwrap();
        assert_eq!(c.document().project.name, "B");
        c.execute(Command::ui(CommandPayload::Undo)).unwrap();
        assert_eq!(c.document().project.name, "A");
        c.execute(Command::ui(CommandPayload::Undo)).unwrap();
        assert_eq!(**c.document(), original);
        c.execute(Command::ui(CommandPayload::Redo)).unwrap();
        assert_eq!(c.document().project.name, "A");
        let e = c.execute(Command::ui(CommandPayload::Redo)).unwrap();
        assert!(!e.is_empty());
        assert_eq!(
            c.execute(Command::ui(CommandPayload::Redo))
                .unwrap_err()
                .code,
            ErrorCode::NothingToRedo
        );
    }

    #[test]
    fn arc_17_depth_at_least_200_and_grouping() {
        let mut c = core();
        for i in 0..250 {
            c.execute(rename(&format!("n{i}"))).unwrap();
        }
        assert_eq!(c.undo_stack().len(), 200);
        c.begin_undo_group("drag");
        for i in 0..10 {
            c.execute(rename(&format!("drag{i}"))).unwrap();
        }
        c.end_undo_group();
        c.execute(Command::ui(CommandPayload::Undo)).unwrap();
        assert_eq!(
            c.document().project.name,
            "n249",
            "a drag is one undo record"
        );
    }

    #[test]
    fn safe_01_edits_blocked_in_show_runtime_allowed_list_works() {
        let mut c = core();
        c.execute(Command::ui(CommandPayload::SetAppMode {
            mode: AppMode::Show,
        }))
        .unwrap();
        let err = c.execute(rename("X")).unwrap_err();
        assert_eq!(err.code, ErrorCode::ForbiddenInShow);
        assert!(!err.hint.is_empty());
        c.allow_in_show("project.rename");
        c.execute(rename("X")).unwrap();
    }

    #[test]
    fn dat_04_read_only_blocks_edits() {
        let mut c = core();
        c.set_read_only(true);
        assert_eq!(
            c.execute(rename("X")).unwrap_err().code,
            ErrorCode::ReadOnly
        );
    }

    #[test]
    fn arc_15_errors_are_typed_and_state_unchanged() {
        let mut c = core();
        let before = Arc::clone(c.document());
        let err = c
            .execute(Command::ui(CommandPayload::AssetRemove {
                id: sd_model::ids::AssetId::from_raw("nope"),
            }))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert!(Arc::ptr_eq(&before, c.document()));
        assert!(!c.is_dirty());
    }

    #[test]
    fn runtime_without_engine_is_unavailable() {
        let mut c = core();
        assert_eq!(
            c.execute(Command::ui(CommandPayload::Go)).unwrap_err().code,
            ErrorCode::Unavailable
        );
    }

    #[test]
    fn structural_sharing_only_touched_parts_are_cloned() {
        let mut c = core();
        let lib_before = Arc::clone(&c.document().library);
        c.execute(rename("Z")).unwrap();
        assert!(Arc::ptr_eq(&lib_before, &c.document().library));
    }

    #[test]
    fn arc_13_snapshot_published_and_arc_14_events_emitted() {
        let mut c = core();
        let rx = c.bus().subscribe();
        let cell = c.snapshot_cell();
        let seq = c.document().sequences[0].id.clone();
        c.execute(Command::ui(CommandPayload::CueInsert {
            sequence: seq,
            parent: None,
            index: None,
            cue: Cue::new(kinds::MEMO, "hello"),
        }))
        .unwrap();
        assert_eq!(cell.load().sequences[0].children.len(), 1);
        let got: Vec<_> = rx.try_iter().collect();
        assert!(
            got.iter()
                .any(|e| matches!(&**e, Event::DocumentChanged { .. }))
        );
    }

    #[test]
    fn aud_16_locked_playlist_rejects_edits() {
        let mut c = core();
        let player = c.document().players[0].clone();
        let mut pl = player.playlists[0].clone();
        pl.locked = true;
        c.execute(Command::ui(CommandPayload::PlaylistUpdate {
            player: player.id.clone(),
            playlist: pl.clone(),
        }))
        .unwrap();
        let err = c
            .execute(Command::ui(CommandPayload::PlaylistItemsInsert {
                player: player.id.clone(),
                playlist: pl.id.clone(),
                index: None,
                items: vec![PlaylistItem::new(sd_model::ids::AssetId::from_raw("a"))],
            }))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Locked);
    }

    #[test]
    fn ctl_42_mapping_add_update_remove_with_undo() {
        use sd_model::ids::MappingId;
        let mut c = core();
        let id = MappingId::from_raw("m1");
        let m = Mapping::new(
            id.clone(),
            ControlSource::Unassigned,
            MappingContext::Global,
            CommandPayload::Go,
        );
        c.execute(Command::ui(CommandPayload::MappingAdd {
            mapping: m.clone(),
        }))
        .unwrap();
        let mut m2 = m.clone();
        m2.name = "GO button".into();
        m2.mode = TriggerMode::Toggle;
        m2.value = Some(ValueParams::default());
        c.execute(Command::ui(CommandPayload::MappingUpdate {
            mapping: m2.clone(),
        }))
        .unwrap();
        assert_eq!(c.document().mappings.mappings, vec![m2.clone()]);
        c.execute(Command::ui(CommandPayload::Undo)).unwrap();
        assert_eq!(c.document().mappings.mappings, vec![m.clone()]);
        c.execute(Command::ui(CommandPayload::Redo)).unwrap();
        assert_eq!(c.document().mappings.mappings[0].name, "GO button");
        // Unknown id → not found, document unchanged.
        let mut ghost = m2.clone();
        ghost.id = MappingId::from_raw("nope");
        let err = c
            .execute(Command::ui(CommandPayload::MappingUpdate {
                mapping: ghost,
            }))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        c.execute(Command::ui(CommandPayload::MappingRemove { id }))
            .unwrap();
        assert!(c.document().mappings.mappings.is_empty());
        // Show mode: mapping edits are edits (SAFE-01).
        c.execute(Command::ui(CommandPayload::SetAppMode {
            mode: AppMode::Show,
        }))
        .unwrap();
        let err = c
            .execute(Command::ui(CommandPayload::MappingAdd { mapping: m }))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::ForbiddenInShow);
    }
}

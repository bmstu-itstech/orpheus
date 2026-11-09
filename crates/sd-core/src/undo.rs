//! Command-level undo/redo (ARC-17): depth ≥ 200, grouping (a drag = one record).
//!
//! Each record stores the document before and after the edit. Thanks to `Arc`-shared parts
//! a record costs only the parts the edit touched.

use std::collections::VecDeque;

use sd_model::Document;
use sd_model::event::DocChange;

use crate::Snapshot;

pub const DEFAULT_DEPTH: usize = 200;

#[derive(Debug, Clone)]
pub struct UndoRecord {
    pub label: String,
    pub before: Snapshot,
    pub after: Snapshot,
    pub changes: Vec<DocChange>,
}

#[derive(Debug)]
pub struct UndoStack {
    undo: VecDeque<UndoRecord>,
    redo: Vec<UndoRecord>,
    depth: usize,
    /// Open group: subsequent pushes merge into the top record.
    group: Option<String>,
    group_started: bool,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(DEFAULT_DEPTH)
    }
}

impl UndoStack {
    pub fn new(depth: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            depth: depth.max(1),
            group: None,
            group_started: false,
        }
    }

    pub fn begin_group(&mut self, label: &str) {
        self.group = Some(label.to_owned());
        self.group_started = false;
    }

    pub fn end_group(&mut self) {
        self.group = None;
        self.group_started = false;
    }

    pub fn push(
        &mut self,
        label: &str,
        before: Snapshot,
        after: Snapshot,
        changes: Vec<DocChange>,
    ) {
        self.redo.clear();
        if let Some(glabel) = &self.group {
            if self.group_started {
                if let Some(top) = self.undo.back_mut() {
                    top.after = after;
                    for c in changes {
                        if !top.changes.contains(&c) {
                            top.changes.push(c);
                        }
                    }
                    return;
                }
            }
            self.group_started = true;
            let label = glabel.clone();
            self.undo.push_back(UndoRecord {
                label,
                before,
                after,
                changes,
            });
        } else {
            self.undo.push_back(UndoRecord {
                label: label.to_owned(),
                before,
                after,
                changes,
            });
        }
        while self.undo.len() > self.depth {
            self.undo.pop_front();
        }
    }

    /// Pops the last record; the caller installs `record.before`.
    pub fn undo(&mut self) -> Option<UndoRecord> {
        self.end_group();
        let r = self.undo.pop_back()?;
        self.redo.push(r.clone());
        Some(r)
    }

    /// Pops the last undone record; the caller installs `record.after`.
    pub fn redo(&mut self) -> Option<UndoRecord> {
        let r = self.redo.pop()?;
        self.undo.push_back(r.clone());
        Some(r)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo_label(&self) -> Option<String> {
        self.undo.back().map(|r| r.label.clone())
    }
    pub fn redo_label(&self) -> Option<String> {
        self.redo.last().map(|r| r.label.clone())
    }
    pub fn len(&self) -> usize {
        self.undo.len()
    }
    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.end_group();
    }

    /// True if `doc` is the state right after the newest record (used for dirty tracking).
    pub fn top_after_is(&self, doc: &Document) -> bool {
        self.undo.back().is_some_and(|r| *r.after == *doc)
    }
}

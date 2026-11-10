//! Several Cue Lists ("playlists" of cues) in one project: tabs above the Cue List, create /
//! rename / duplicate / reorder / delete (CUE-10..13), and which list the UI and GO act on.
//!
//! The **active** Cue List is runtime state owned by the Show Runner (`transport.list`,
//! [`RuntimeEvent::ActiveCueList`](sd_model::event::RuntimeEvent)): GO / next / prev, standby
//! and arming act on it, every list keeps its own standby, cues of other lists keep running.
//! The UI always shows the active list, so "the selected tab" and "the list GO runs" are the
//! same thing. It is not saved: a project opens on its first Cue List (reorder the tabs to
//! choose it).
//!
//! Edits are pure builders over a document snapshot (like [`crate::actions`]); every gesture
//! is one undoable command (`sequence.*`), followed by `transport.list` where the new list
//! should become active.

use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

use sd_model::cue::{Sequence, SequenceKind};
use sd_model::ids::SequenceId;
use sd_model::{CommandPayload, Document};

use crate::runtime_view::RuntimeView;

/// The active Cue List as last reported by the runtime (written by the model worker, read by
/// gesture builders that only get a document snapshot). One project is open at a time.
static CURRENT: RwLock<Option<SequenceId>> = RwLock::new(None);

/// Record the active Cue List (model worker).
pub fn set_current(id: Option<SequenceId>) {
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = id;
}

/// The active Cue List id as last reported (may be stale or unknown to `doc`).
pub fn current_id() -> Option<SequenceId> {
    CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The Cue List edits without an explicit target go to: the active one, else the first.
pub fn current(doc: &Document) -> Option<&Arc<Sequence>> {
    doc.cue_list_or_main(current_id().as_ref())
}

/// The active Cue List of a runtime view (falls back to the first Cue List).
pub fn active<'a>(doc: &'a Document, rt: &RuntimeView) -> Option<&'a Arc<Sequence>> {
    doc.cue_list_or_main(rt.active_list.as_ref())
}

/// Tabs: `{id, name, count, current, index, last}` for every Cue List in project order.
pub fn list_rows(doc: &Document, rt: &RuntimeView) -> Vec<Value> {
    let cur = active(doc, rt).map(|s| s.id.clone());
    let n = doc.cue_lists().count();
    doc.cue_lists()
        .enumerate()
        .map(|(i, s)| {
            json!({
                "id": s.id.as_str(),
                "name": s.name,
                "count": s.all_cues().len(),
                "current": cur.as_ref() == Some(&s.id),
                "index": i,
                "last": i + 1 == n,
            })
        })
        .collect()
}

fn arg<'a>(a: &'a Value, k: &str) -> Result<&'a str, String> {
    a.get(k)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("`{k}` is required"))
}

fn list<'a>(doc: &'a Document, a: &Value) -> Result<&'a Sequence, String> {
    let id = arg(a, "id")?;
    doc.cue_lists()
        .find(|s| s.id.as_str() == id)
        .map(|s| &**s)
        .ok_or_else(|| format!("cue list {id} not found"))
}

/// `base`, or `base 2`, `base 3`… — the first name no Cue List uses.
fn unique_name(doc: &Document, base: &str) -> String {
    let taken = |n: &str| doc.cue_lists().any(|s| s.name == n);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_owned())
}

/// Every Cue List gesture. `op`:
/// * `new` `{name}` — add an empty list (name made unique) and make it active;
/// * `rename` `{id, name}`;
/// * `remove` `{id}` — refused for the last Cue List;
/// * `duplicate` `{id, name?}` — copy with fresh cue ids right after the original, activate;
/// * `move` `{id, delta}` — swap with the neighbouring Cue List (`-1` left, `+1` right).
pub fn op(doc: &Document, op: &str, a: &Value) -> Result<Vec<CommandPayload>, String> {
    Ok(match op {
        "new" => {
            let base = a
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or("Cue List");
            let seq = Sequence::new(&unique_name(doc, base), SequenceKind::CueList);
            let id = seq.id.clone();
            vec![
                CommandPayload::SequenceAdd { sequence: seq },
                CommandPayload::SetActiveCueList { sequence: id },
            ]
        }
        "rename" => {
            let s = list(doc, a)?;
            let name = arg(a, "name").map_err(|_| "the name must not be empty".to_owned())?;
            if name == s.name {
                return Ok(Vec::new());
            }
            vec![CommandPayload::SequenceRename {
                id: s.id.clone(),
                name: name.to_owned(),
            }]
        }
        "remove" => {
            let s = list(doc, a)?;
            if doc.cue_lists().count() <= 1 {
                return Err("the last Cue List cannot be deleted".into());
            }
            vec![CommandPayload::SequenceRemove { id: s.id.clone() }]
        }
        "duplicate" => {
            let s = list(doc, a)?;
            let mut copy = Sequence::new("", SequenceKind::CueList);
            let base = a
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map_or_else(|| format!("{} (copy)", s.name), str::to_owned);
            copy.name = unique_name(doc, &base);
            copy.children = s
                .children
                .iter()
                .map(crate::clipboard::with_new_ids)
                .collect();
            copy.extra = s.extra.clone();
            let id = copy.id.clone();
            let at = doc
                .sequences
                .iter()
                .position(|x| x.id == s.id)
                .map_or(doc.sequences.len(), |i| i + 1);
            vec![
                CommandPayload::Batch {
                    label: "sequence.duplicate".to_owned(),
                    commands: vec![
                        CommandPayload::SequenceAdd { sequence: copy },
                        CommandPayload::SequenceMove {
                            id: id.clone(),
                            index: at,
                        },
                    ],
                },
                CommandPayload::SetActiveCueList { sequence: id },
            ]
        }
        "move" => {
            let s = list(doc, a)?;
            let delta = a.get("delta").and_then(Value::as_i64).unwrap_or(0);
            let lists: Vec<&Arc<Sequence>> = doc.cue_lists().collect();
            let Some(i) = lists.iter().position(|x| x.id == s.id) else {
                return Ok(Vec::new());
            };
            let j = i as i64 + delta.signum();
            if delta == 0 || j < 0 || j as usize >= lists.len() {
                return Ok(Vec::new());
            }
            // Position of the neighbour among *all* sequences (boards/timelines interleave).
            let index = doc
                .sequences
                .iter()
                .position(|x| x.id == lists[j as usize].id)
                .unwrap_or(0);
            vec![CommandPayload::SequenceMove {
                id: s.id.clone(),
                index,
            }]
        }
        other => return Err(format!("unknown cue list operation `{other}`")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_core::{Core, EventBus};
    use sd_model::cue::{Cue, kinds};
    use sd_model::event::RuntimeEvent;
    use sd_model::{Command, CommandClass};

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let seq = Arc::make_mut(&mut d.sequences[0]);
        seq.children
            .push(Cue::new(kinds::MEMO, "A").with_number("1"));
        d
    }

    fn snap(core: &Core) -> Arc<Document> {
        Arc::clone(core.document())
    }

    /// Apply the edit commands of `cmds` to a real core (undo, ARC-17); runtime ones skipped.
    fn apply(core: &mut Core, cmds: Vec<CommandPayload>) {
        for c in cmds {
            if c.class() != CommandClass::Runtime {
                core.execute(Command::ui(c)).unwrap();
            }
        }
    }

    #[test]
    fn cue_10_new_list_is_added_named_uniquely_and_activated() {
        let d = doc();
        let cmds = op(&d, "new", &json!({"name": "Main"})).unwrap();
        let [
            CommandPayload::SequenceAdd { sequence },
            CommandPayload::SetActiveCueList { sequence: active },
        ] = cmds.as_slice()
        else {
            panic!("expected sequence.add + transport.list, got {cmds:?}")
        };
        assert_eq!(sequence.name, "Main 2", "names are unique");
        assert_eq!(sequence.kind, SequenceKind::CueList);
        assert!(sequence.children.is_empty());
        assert_eq!(&sequence.id, active);
        let CommandPayload::SequenceAdd { sequence } = &op(&d, "new", &json!({})).unwrap()[0]
        else {
            panic!()
        };
        assert_eq!(sequence.name, "Cue List");
    }

    #[test]
    fn arc_17_add_rename_remove_move_are_undoable() {
        let mut core = Core::new(doc(), EventBus::new());
        let first = snap(&core).sequences[0].id.clone();
        let cmds = op(&snap(&core), "new", &json!({"name": "Encore"})).unwrap();
        apply(&mut core, cmds);
        let d = snap(&core);
        assert_eq!(d.cue_lists().count(), 2);
        let enc = d.sequences[1].id.clone();

        let cmds = op(&d, "rename", &json!({"id": enc.as_str(), "name": " Bis "})).unwrap();
        apply(&mut core, cmds);
        assert_eq!(snap(&core).sequences[1].name, "Bis");
        let cmds = op(
            &snap(&core),
            "move",
            &json!({"id": enc.as_str(), "delta": -1}),
        )
        .unwrap();
        apply(&mut core, cmds);
        assert_eq!(snap(&core).sequences[0].id, enc, "moved left");
        assert!(
            op(
                &snap(&core),
                "move",
                &json!({"id": enc.as_str(), "delta": -1})
            )
            .unwrap()
            .is_empty(),
            "already first"
        );
        let cmds = op(&snap(&core), "remove", &json!({"id": first.as_str()})).unwrap();
        apply(&mut core, cmds);
        assert_eq!(snap(&core).cue_lists().count(), 1);
        assert!(
            op(&snap(&core), "remove", &json!({"id": enc.as_str()})).is_err(),
            "the last Cue List stays"
        );

        // Undo remove → the list is back at its place, with its cue; undo move, rename, add.
        apply(&mut core, vec![CommandPayload::Undo]);
        let d = snap(&core);
        assert_eq!(d.sequences[1].id, first);
        assert_eq!(d.sequences[1].children.len(), 1);
        apply(&mut core, vec![CommandPayload::Undo]);
        assert_eq!(snap(&core).sequences[0].id, first);
        apply(&mut core, vec![CommandPayload::Undo]);
        assert_eq!(snap(&core).sequences[1].name, "Encore");
        apply(&mut core, vec![CommandPayload::Undo]);
        assert_eq!(snap(&core).cue_lists().count(), 1);
        apply(&mut core, vec![CommandPayload::Redo]);
        assert_eq!(snap(&core).cue_lists().count(), 2);
    }

    #[test]
    fn cue_13_duplicate_list_copies_cues_with_fresh_ids_after_original() {
        let mut core = Core::new(doc(), EventBus::new());
        let cmds = op(&snap(&core), "new", &json!({"name": "B"})).unwrap();
        apply(&mut core, cmds);
        let d = snap(&core);
        let main = d.sequences[0].clone();
        let cmds = op(&d, "duplicate", &json!({"id": main.id.as_str()})).unwrap();
        assert!(matches!(
            cmds.last(),
            Some(CommandPayload::SetActiveCueList { .. })
        ));
        apply(&mut core, cmds);
        let d = snap(&core);
        let names: Vec<_> = d.cue_lists().map(|s| s.name.clone()).collect();
        assert_eq!(names, vec!["Main", "Main (copy)", "B"]);
        let copy = &d.sequences[1];
        assert_ne!(copy.id, main.id);
        assert_eq!(copy.children.len(), 1);
        assert_eq!(copy.children[0].name, "A");
        assert_ne!(copy.children[0].id, main.children[0].id);
        apply(&mut core, vec![CommandPayload::Undo]);
        assert_eq!(snap(&core).cue_lists().count(), 2, "one undo step");
    }

    #[test]
    fn cue_10_tabs_mark_the_active_list() {
        let mut d = doc();
        let b = Sequence::new("B", SequenceKind::CueList);
        let bid = b.id.clone();
        d.sequences.push(Arc::new(b));
        d.sequences
            .push(Arc::new(Sequence::new("Board", SequenceKind::Board)));
        let mut rt = RuntimeView::default();
        let rows = list_rows(&d, &rt);
        assert_eq!(rows.len(), 2, "only Cue Lists are tabs");
        assert_eq!(rows[0]["current"], true, "first list by default");
        assert_eq!(rows[0]["count"], 1);
        rt.apply(&RuntimeEvent::ActiveCueList {
            sequence: Some(bid.clone()),
        });
        let rows = list_rows(&d, &rt);
        assert_eq!(rows[1]["current"], true);
        assert_eq!(rows[1]["last"], true);
        assert_eq!(active(&d, &rt).map(|s| s.id.clone()), Some(bid));
        assert!(op(&d, "rename", &json!({"id": "nope", "name": "x"})).is_err());
        assert!(op(&d, "bogus", &json!({})).is_err());
    }
}

//! Command palette (§17.3, `Ctrl/Cmd+K`): fuzzy search over menu commands, `ActionRegistry`
//! actions and the cues of the open project. Pure, unit tested; QML supplies the translated
//! command titles, Rust adds the cues and ranks.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use sd_model::{CommandPayload, CueRef, Document};

/// One palette entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// QML command id (`save`, `preshow`…), `action:<id>` or `cue:<id>`.
    pub id: String,
    pub title: String,
    /// Shortcut or subtitle shown on the right.
    #[serde(default)]
    pub hint: String,
    /// `command` | `action` | `cue`.
    #[serde(default)]
    pub kind: String,
    /// Ready-to-send command JSON (cues, actions); `None` = QML handles `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Value>,
}

/// A search result: the item and its score (higher = better).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hit {
    #[serde(flatten)]
    pub item: Item,
    pub score: i32,
}

/// Fuzzy score of `query` against `text`: every query character must appear in order
/// (case-insensitive). Consecutive runs, word starts and a prefix match score higher; gaps
/// cost a little. `None` = no match.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let mut qi = 0;
    let mut total = 0;
    let mut prev: Option<usize> = None;
    for (i, c) in t.iter().enumerate() {
        if qi == q.len() {
            break;
        }
        if *c != q[qi] {
            continue;
        }
        let mut s = 1;
        let word_start = i == 0 || !t[i - 1].is_alphanumeric();
        if word_start {
            s += 8;
        }
        match prev {
            Some(p) if p + 1 == i => s += 6,
            Some(p) => total -= ((i - p - 1) as i32).min(5),
            None if i == 0 => s += 10,
            None => total -= (i as i32).min(5),
        }
        total += s;
        prev = Some(i);
        qi += 1;
    }
    (qi == q.len()).then_some(total)
}

/// Rank `items` for `query` (title, then hint/id as a weaker match); at most `limit` hits.
/// An empty query keeps the given order.
pub fn search(query: &str, items: &[Item], limit: usize) -> Vec<Hit> {
    let mut hits: Vec<(usize, Hit)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let s = score(query, &it.title).or_else(|| {
                score(query, &it.hint)
                    .or_else(|| score(query, &it.id))
                    .map(|s| s / 2 - 5)
            })?;
            Some((
                i,
                Hit {
                    item: it.clone(),
                    score: s,
                },
            ))
        })
        .collect();
    hits.sort_by(|(ia, a), (ib, b)| b.score.cmp(&a.score).then(ia.cmp(ib)));
    hits.into_iter().take(limit).map(|(_, h)| h).collect()
}

/// The cues of every Cue List (the active one first): choosing one puts it on standby (next
/// GO) and makes its list active. With several lists, each list is an entry too (switch to it,
/// `transport.list`) and cue hints name their list.
pub fn cue_items(doc: &Document) -> Vec<Item> {
    let Some(cur) = crate::cue_lists::current(doc) else {
        return Vec::new();
    };
    let several = doc.cue_lists().count() > 1;
    let lists = std::iter::once(cur).chain(doc.cue_lists().filter(|s| s.id != cur.id));
    let mut out = Vec::new();
    for seq in lists {
        if several {
            let cmd = CommandPayload::SetActiveCueList {
                sequence: seq.id.clone(),
            };
            out.push(Item {
                id: format!("cuelist:{}", seq.id.as_str()),
                title: seq.name.clone(),
                hint: "Cue List".into(),
                kind: "cuelist".into(),
                command: serde_json::to_value(cmd).ok(),
            });
        }
        for c in seq.all_cues() {
            let cmd = CommandPayload::SetStandby {
                sequence: Some(seq.id.clone()),
                cue: CueRef::id(c.id.clone()),
            };
            out.push(Item {
                id: format!("cue:{}", c.id.as_str()),
                title: format!("{} · {}", c.number, c.name),
                hint: if several {
                    format!("{} · {}", seq.name, c.kind)
                } else {
                    c.kind.clone()
                },
                kind: "cue".into(),
                command: serde_json::to_value(cmd).ok(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::cue::{Cue, kinds};
    use std::sync::Arc;

    fn item(id: &str, title: &str) -> Item {
        Item {
            id: id.into(),
            title: title.into(),
            hint: String::new(),
            kind: "command".into(),
            command: None,
        }
    }

    #[test]
    fn ui_palette_fuzzy_ranking() {
        assert!(score("prs", "Pre-show check").is_some());
        assert!(score("xyz", "Pre-show check").is_none());
        assert!(
            score("сохр", "Сохранить").is_some(),
            "Cyrillic, case-insensitive"
        );
        // Prefix / word starts beat scattered matches.
        assert!(score("save", "Save") > score("save", "Show all values here"));
        assert!(score("ps", "Pre-show") > score("ps", "Plugins and settings oops"));
        let items = vec![
            item("settings", "Settings…"),
            item("save", "Save"),
            item("preshow", "Pre-show check…"),
            item("shortcuts", "Keyboard shortcuts"),
        ];
        let hits = search("sa", &items, 10);
        assert_eq!(hits[0].item.id, "save");
        let hits = search("", &items, 2);
        assert_eq!(
            hits.iter().map(|h| h.item.id.as_str()).collect::<Vec<_>>(),
            ["settings", "save"],
            "empty query keeps order, limited"
        );
        // Falls back to id/hint.
        let mut it = item("plugins", "Плагины…");
        it.hint = "⌘P".into();
        assert_eq!(search("plug", &[it], 5).len(), 1);
    }

    #[test]
    fn ui_palette_lists_cues_with_standby_command() {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let seq = Arc::make_mut(&mut d.sequences[0]);
        seq.children
            .push(Cue::new(kinds::MEMO, "Вступление").with_number("1"));
        let items = cue_items(&d);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "1 · Вступление");
        let cmd: CommandPayload =
            serde_json::from_value(items[0].command.clone().unwrap()).unwrap();
        assert!(matches!(cmd, CommandPayload::SetStandby { .. }));
        assert_eq!(search("вст", &items, 5).len(), 1);

        // A second list: its cues and a "switch to list" entry appear.
        let mut b = sd_model::cue::Sequence::new("Encore", sd_model::cue::SequenceKind::CueList);
        b.children
            .push(Cue::new(kinds::MEMO, "Bis").with_number("1"));
        let bid = b.id.clone();
        d.sequences.push(Arc::new(b));
        let items = cue_items(&d);
        assert_eq!(items.len(), 4);
        let sw = items.iter().find(|i| i.title == "Encore").unwrap();
        assert_eq!(
            serde_json::from_value::<CommandPayload>(sw.command.clone().unwrap()).unwrap(),
            CommandPayload::SetActiveCueList { sequence: bid }
        );
        let bis = items.iter().find(|i| i.title == "1 · Bis").unwrap();
        assert_eq!(bis.hint, "Encore · memo");
    }
}

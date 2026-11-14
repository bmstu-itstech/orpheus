//! Duplicate / copy / paste (CUE-13 cues, AUD-10 playlists). Pure builders over a document
//! snapshot, like [`crate::actions`]: every gesture is one undoable command (`edit.batch` when
//! it needs several).
//!
//! The clipboard format is self-contained JSON (`orpheus.clipboard` v1): the copied cues plus
//! the library assets they reference, so cues can be pasted into **another project** (assets
//! missing there are added; media paths stay as they were and are relinked as usual, DAT-06).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use sd_model::cue::{Cue, number_between};
use sd_model::entities::{Asset, Playlist};
use sd_model::ids::{AssetId, CueId, PlaylistId, PlaylistItemId};
use sd_model::{CommandPayload, Document};

/// Clipboard marker / version.
pub const CLIPBOARD_KIND: &str = "orpheus.clipboard";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clipboard {
    pub kind: String,
    pub version: u32,
    pub cues: Vec<Cue>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// Paste target: the active Cue List (see [`crate::cue_lists`]).
fn main_seq(doc: &Document) -> Result<&sd_model::Sequence, String> {
    crate::cue_lists::current(doc)
        .map(|s| &**s)
        .ok_or_else(|| "the project has no Cue List".to_owned())
}

/// The same cue tree with fresh ids (children included).
pub fn with_new_ids(cue: &Cue) -> Cue {
    let mut c = cue.clone();
    c.id = CueId::new();
    c.children = cue.children.iter().map(with_new_ids).collect();
    c
}

/// `(parent, index, siblings)` of a cue in the main list.
fn position<'a>(
    cues: &'a [Cue],
    id: &CueId,
    parent: Option<&CueId>,
) -> Option<(Option<CueId>, usize, &'a [Cue])> {
    for (i, c) in cues.iter().enumerate() {
        if &c.id == id {
            return Some((parent.cloned(), i, cues));
        }
        if let Some(r) = position(&c.children, id, Some(&c.id)) {
            return Some(r);
        }
    }
    None
}

/// CUE-13: duplicate a cue (with its children) right after itself, numbered between it and
/// the next cue without renumbering anything (CUE-04).
pub fn cue_duplicate(doc: &Document, id: &str) -> Result<CommandPayload, String> {
    let seq = crate::actions::list_of_cue(doc, id)?;
    let cid = CueId::from_raw(id);
    let (parent, idx, siblings) =
        position(&seq.children, &cid, None).ok_or_else(|| format!("cue {id} not found"))?;
    let orig = &siblings[idx];
    let mut copy = with_new_ids(orig);
    let mut used = used_numbers(seq);
    if !orig.number.is_empty() {
        let next = siblings.get(idx + 1).map(|c| c.number.as_str());
        let mut n = number_between(Some(&orig.number), next);
        for _ in 0..20 {
            if !used.contains(&n) {
                break;
            }
            n = number_between(Some(&n), next);
        }
        while used.contains(&n) {
            n.push_str(".1");
        }
        used.push(n.clone());
        copy.number = n;
    }
    for c in &mut copy.children {
        free_numbers(c, &mut used);
    }
    Ok(CommandPayload::CueInsert {
        sequence: seq.id.clone(),
        parent,
        index: Some(idx + 1),
        cue: copy,
    })
}

fn used_numbers(seq: &sd_model::Sequence) -> Vec<String> {
    seq.all_cues()
        .iter()
        .filter(|c| !c.number.is_empty())
        .map(|c| c.number.clone())
        .collect()
}

/// Copied children keep their numbers only where those are still free; otherwise they become
/// unnumbered (allowed, CUE-04) instead of clashing.
fn free_numbers(cue: &mut Cue, used: &mut Vec<String>) {
    if !cue.number.is_empty() {
        if used.contains(&cue.number) {
            cue.number.clear();
        } else {
            used.push(cue.number.clone());
        }
    }
    for c in &mut cue.children {
        free_numbers(c, used);
    }
}

/// Asset ids referenced by cue params (`"asset": "<id>"`, at any depth), children included.
fn referenced_assets(cue: &Cue, out: &mut Vec<AssetId>) {
    fn walk(v: &Value, out: &mut Vec<AssetId>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    if k == "asset" {
                        if let Some(s) = v.as_str() {
                            let id = AssetId::from_raw(s);
                            if !out.contains(&id) {
                                out.push(id);
                            }
                        }
                    } else {
                        walk(v, out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    walk(&cue.params, out);
    for c in &cue.children {
        referenced_assets(c, out);
    }
}

/// CUE-13: copy cues (by id, in list order) with the assets they use, as clipboard JSON.
pub fn cues_copy(doc: &Document, ids: &[String]) -> Result<String, String> {
    let cues: Vec<Cue> = doc
        .cue_lists()
        .flat_map(|s| s.all_cues())
        .filter(|c| ids.iter().any(|i| i == c.id.as_str()))
        .cloned()
        .collect();
    if cues.is_empty() {
        return Err("nothing to copy".to_owned());
    }
    // A selected group already contains its selected children: copy each tree once.
    let nested = |c: &Cue| {
        cues.iter()
            .any(|p| p.id != c.id && p.walk().iter().any(|d| d.id == c.id))
    };
    let top: Vec<Cue> = cues.iter().filter(|c| !nested(c)).cloned().collect();
    let mut asset_ids = Vec::new();
    for c in &top {
        referenced_assets(c, &mut asset_ids);
    }
    let assets = asset_ids
        .iter()
        .filter_map(|id| doc.asset(id).cloned())
        .collect();
    let clip = Clipboard {
        kind: CLIPBOARD_KIND.to_owned(),
        version: 1,
        cues: top,
        assets,
    };
    serde_json::to_string(&clip).map_err(|e| e.to_string())
}

/// CUE-13: paste clipboard JSON before `before` (or at the end) — into this or another project.
/// Cues get fresh ids and new numbers; assets the project lacks are added (same id), one undo
/// step.
pub fn cues_paste(
    doc: &Document,
    json: &str,
    before: Option<&str>,
) -> Result<CommandPayload, String> {
    let clip: Clipboard =
        serde_json::from_str(json).map_err(|e| format!("not Orpheus cues: {e}"))?;
    if clip.kind != CLIPBOARD_KIND || clip.version != 1 {
        return Err("not Orpheus cues (unknown clipboard format)".to_owned());
    }
    let seq = match before.filter(|b| !b.is_empty()) {
        Some(b) => crate::actions::list_of_cue(doc, b)?,
        None => main_seq(doc)?,
    };
    let (parent, mut index) = match before.filter(|b| !b.is_empty()) {
        Some(b) => {
            let (p, i, _) = position(&seq.children, &CueId::from_raw(b), None)
                .ok_or_else(|| format!("cue {b} not found"))?;
            (p, Some(i))
        }
        None => (None, None),
    };
    let mut commands: Vec<CommandPayload> = clip
        .assets
        .into_iter()
        .filter(|a| doc.asset(&a.id).is_none())
        .map(|asset| CommandPayload::AssetAdd { asset })
        .collect();
    let mut next = crate::actions::next_number_in(seq)
        .parse::<u64>()
        .unwrap_or(1);
    let mut used = used_numbers(seq);
    for cue in &clip.cues {
        let mut c = with_new_ids(cue);
        if !c.number.is_empty() {
            c.number = next.to_string();
            used.push(c.number.clone());
            next += 1;
        }
        for ch in &mut c.children {
            free_numbers(ch, &mut used);
        }
        commands.push(CommandPayload::CueInsert {
            sequence: seq.id.clone(),
            parent: parent.clone(),
            index,
            cue: c,
        });
        index = index.map(|i| i + 1);
    }
    Ok(CommandPayload::Batch {
        label: "Paste cues".to_owned(),
        commands,
    })
}

/// AUD-10: duplicate a playlist (items and settings, fresh ids) right after it.
pub fn playlist_duplicate(
    doc: &Document,
    player: &str,
    playlist: &str,
) -> Result<CommandPayload, String> {
    let p = doc
        .player(player)
        .ok_or_else(|| format!("player {player} not found"))?;
    let idx = p
        .playlists
        .iter()
        .position(|pl| pl.id.as_str() == playlist || pl.name == playlist)
        .ok_or_else(|| format!("playlist {playlist} not found"))?;
    let orig = &p.playlists[idx];
    let mut copy: Playlist = orig.clone();
    copy.id = PlaylistId::new();
    copy.name = copy_name(&orig.name, |n| p.playlists.iter().any(|pl| pl.name == n));
    copy.locked = false;
    for it in &mut copy.items {
        it.id = PlaylistItemId::new();
    }
    Ok(CommandPayload::PlaylistAdd {
        player: p.id.clone(),
        playlist: copy,
        index: Some(idx + 1),
    })
}

fn copy_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let base = format!("{name} (copy)");
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{name} (copy {n})"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

use std::sync::Mutex;
static CLIPBOARD_BUFFER: Mutex<Option<String>> = Mutex::new(None);

pub fn set_clipboard_text(text: &str) {
    if let Ok(mut guard) = CLIPBOARD_BUFFER.lock() {
        *guard = Some(text.to_owned());
    }
}

pub fn get_clipboard_text() -> Option<String> {
    CLIPBOARD_BUFFER.lock().ok().and_then(|g| g.clone())
}

pub fn has_clipboard_text() -> bool {
    CLIPBOARD_BUFFER
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::cue::kinds;
    use sd_model::entities::{AssetKind, MediaRef, PlaylistItem, Probe};
    use serde_json::json;
    use std::sync::Arc;

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        Arc::make_mut(&mut d.library).assets.push(Asset {
            id: AssetId::from_raw("song"),
            kind: AssetKind::Audio,
            name: Some("Song".into()),
            media_ref: MediaRef {
                path_rel: "media/song.wav".into(),
                ..Default::default()
            },
            probe: Probe::default(),
            tags: vec![],
            extra: Default::default(),
        });
        let seq = Arc::make_mut(&mut d.sequences[0]);
        seq.children
            .push(Cue::new(kinds::MEMO, "a").with_number("1"));
        let mut g = Cue::new(kinds::GROUP, "group").with_number("2");
        g.children.push(
            Cue::new(kinds::AUDIO, "song")
                .with_number("2.1")
                .with_params(json!({"asset":"song","bus":"Music"})),
        );
        seq.children.push(g);
        seq.children
            .push(Cue::new(kinds::MEMO, "c").with_number("3"));
        d
    }

    fn apply(d: &mut Document, cmd: CommandPayload) {
        let mut core = sd_core::Core::new(d.clone(), sd_core::EventBus::new());
        core.execute(sd_model::Command::ui(cmd)).unwrap();
        *d = (**core.document()).clone();
    }

    #[test]
    fn cue_13_duplicate_group_with_new_ids_and_number_between() {
        let mut d = doc();
        let g = d.sequences[0].children[1].clone();
        let cmd = cue_duplicate(&d, g.id.as_str()).unwrap();
        apply(&mut d, cmd);
        let s = &d.sequences[0];
        let numbers: Vec<_> = s.children.iter().map(|c| c.number.as_str()).collect();
        assert_eq!(numbers, ["1", "2", "2.2", "3"], "2.1 is taken by the child");
        let copy = &s.children[2];
        assert_ne!(copy.id, g.id);
        assert_eq!(copy.children.len(), 1);
        assert_ne!(
            copy.children[0].id, g.children[0].id,
            "children get fresh ids too"
        );
        assert_eq!(
            copy.children[0].number, "",
            "a clashing child number is cleared"
        );
        assert_eq!(copy.children[0].params, g.children[0].params);
        let errors = sd_model::validate::validate(&d, &|_| true)
            .into_iter()
            .filter(|i| i.severity == sd_model::validate::Severity::Error)
            .count();
        assert_eq!(errors, 0, "no duplicate ids / numbers");
    }

    #[test]
    fn cue_13_copy_paste_into_another_project_brings_assets() {
        let src = doc();
        let group = src.sequences[0].children[1].id.as_str().to_owned();
        let child = src.sequences[0].children[1].children[0]
            .id
            .as_str()
            .to_owned();
        let json = cues_copy(&src, &[group, child]).unwrap();
        let clip: Clipboard = serde_json::from_str(&json).unwrap();
        assert_eq!(
            clip.cues.len(),
            1,
            "the selected child travels inside its group"
        );
        assert_eq!(clip.assets.len(), 1);

        let mut dst = Document::new_default("Other", "2026-01-01T00:00:00Z", "0");
        Arc::make_mut(&mut dst.sequences[0])
            .children
            .push(Cue::new(kinds::MEMO, "existing").with_number("1"));
        let cmd = cues_paste(&dst, &json, None).unwrap();
        apply(&mut dst, cmd);
        assert!(
            dst.asset(&AssetId::from_raw("song")).is_some(),
            "asset added"
        );
        let s = &dst.sequences[0];
        assert_eq!(s.children.len(), 2);
        assert_eq!(
            s.children[1].number, "2",
            "renumbered after the existing cues"
        );
        assert_eq!(s.children[1].children[0].params["asset"], "song");
        // Pasting again does not add the asset twice and keeps ids unique.
        let cmd = cues_paste(&dst, &json, Some(s.children[0].id.as_str())).unwrap();
        apply(&mut dst, cmd);
        assert_eq!(dst.library.assets.len(), 1);
        assert_eq!(dst.sequences[0].children.len(), 3);
        assert_eq!(
            dst.sequences[0].children[0].name, "group",
            "pasted before the target"
        );
        assert!(cues_paste(&dst, "{\"kind\":\"x\"}", None).is_err());
        assert!(cues_paste(&dst, "garbage", None).is_err());
    }

    #[test]
    fn aud_10_duplicate_playlist_with_fresh_item_ids() {
        let mut d = doc();
        {
            let p = Arc::make_mut(&mut d.players[0]);
            p.playlists[0]
                .items
                .push(PlaylistItem::new(AssetId::from_raw("song")));
            p.playlists[0].locked = true;
        }
        let pl = d.players[0].playlists[0].clone();
        let cmd = playlist_duplicate(&d, "Main", pl.id.as_str()).unwrap();
        apply(&mut d, cmd);
        let cmd = playlist_duplicate(&d, "Main", pl.id.as_str()).unwrap();
        apply(&mut d, cmd);
        let names: Vec<_> = d.players[0]
            .playlists
            .iter()
            .map(|p| p.name.clone())
            .collect();
        assert_eq!(
            names,
            [
                pl.name.clone(),
                format!("{} (copy 2)", pl.name),
                format!("{} (copy)", pl.name)
            ]
        );
        let copy = &d.players[0].playlists[2];
        assert_ne!(copy.items[0].id, pl.items[0].id);
        assert!(!copy.locked, "a copy is editable");
    }
}

//! UI gestures → commands (P-4). Pure builders over a document snapshot; unit tested.

use serde_json::{Value, json};

use sd_model::cue::{ContinueMode, Cue, kinds};
use sd_model::entities::{Asset, Playlist, PlaylistItem, PluginRef};
use sd_model::ids::{AssetId, CueId, PlayerId, PlaylistId, PlaylistItemId, SequenceId};
use sd_model::{CommandPayload, Document, Sequence, TimeUs};

use crate::rows;

/// The Cue List `list` (the active one, from [`crate::cue_lists::current_id`]); the first
/// Cue List when `list` is `None` or unknown.
pub fn target_list<'a>(
    doc: &'a Document,
    list: Option<&SequenceId>,
) -> Result<&'a Sequence, String> {
    doc.cue_list_or_main(list)
        .map(|s| &**s)
        .ok_or_else(|| "the project has no Cue List".to_owned())
}

/// The Cue List that contains cue `id`.
pub fn list_of_cue<'a>(doc: &'a Document, id: &str) -> Result<&'a Sequence, String> {
    let cid = CueId::from_raw(id);
    doc.cue_lists()
        .find(|s| s.find(&cid).is_some())
        .map(|s| &**s)
        .ok_or_else(|| format!("cue {id} not found"))
}

fn find_cue<'a>(doc: &'a Document, id: &str) -> Result<&'a Cue, String> {
    list_of_cue(doc, id)?
        .find(&CueId::from_raw(id))
        .ok_or_else(|| format!("cue {id} not found"))
}

fn secs_to_us(v: &Value) -> Option<TimeUs> {
    v.as_f64()
        .or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().replace(',', ".").parse().ok())
        })
        .filter(|s: &f64| s.is_finite() && *s >= 0.0)
        .map(|s| TimeUs((s * 1_000_000.0).round() as i64))
}

/// Convert an inspector param edit back to JSON using the original type.
fn param_value(ty: &str, text: &str) -> Result<Value, String> {
    Ok(match ty {
        "number" => text
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .map(|f| {
                if f.fract() == 0.0 && f.abs() < 9.0e15 {
                    json!(f as i64)
                } else {
                    json!(f)
                }
            })
            .map_err(|_| format!("`{text}` is not a number"))?,
        "bool" => json!(matches!(text.trim(), "true" | "1" | "yes" | "on")),
        "json" => serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?,
        "null" if text.trim().is_empty() => Value::Null,
        _ => json!(text),
    })
}

/// CUE-14: apply an Inspector patch (`{"name": "...", "preWait": 1.5, "param": {...}}`) to the
/// cue and build `cue.update`.
pub fn cue_update(doc: &Document, cue_id: &str, patch: &Value) -> Result<CommandPayload, String> {
    let seq = list_of_cue(doc, cue_id)?;
    let mut cue = find_cue(doc, cue_id)?.clone();
    cue.children.clear(); // cue.update keeps existing children
    let obj = patch.as_object().ok_or("patch must be an object")?;
    for (k, v) in obj {
        let s = || v.as_str().unwrap_or_default().to_owned();
        match k.as_str() {
            "number" => cue.number = s(),
            "name" => cue.name = s(),
            "notes" => cue.notes = s(),
            "color" => cue.color = Some(s()).filter(|c| !c.is_empty()),
            "enabled" => cue.enabled = v.as_bool().unwrap_or(cue.enabled),
            "hold" => cue.hold = v.as_bool().unwrap_or(cue.hold),
            "continueMode" => {
                cue.continue_mode = serde_json::from_value::<ContinueMode>(v.clone())
                    .map_err(|_| format!("unknown continue mode {v}"))?;
            }
            "preWait" => cue.timing.pre_wait_us = secs_to_us(v).unwrap_or(TimeUs::ZERO),
            "postWait" => cue.timing.post_wait_us = secs_to_us(v).unwrap_or(TimeUs::ZERO),
            "duration" => cue.timing.duration_us = secs_to_us(v),
            "param" => {
                let key = v["key"].as_str().ok_or("param.key missing")?;
                let ty = v["type"].as_str().unwrap_or("string");
                let text = v["value"].as_str().unwrap_or_default();
                let val = param_value(ty, text)?;
                if !cue.params.is_object() {
                    cue.params = json!({});
                }
                if let Some(m) = cue.params.as_object_mut() {
                    m.insert(key.to_owned(), val);
                }
            }
            other => return Err(format!("unknown field `{other}`")),
        }
    }
    Ok(CommandPayload::CueUpdate {
        sequence: seq.id.clone(),
        cue,
    })
}

/// Next free integer cue number in the active Cue List (each list numbers its own cues;
/// numbers resolve in the active list first, see `sd-engine`).
pub fn next_number(doc: &Document) -> String {
    crate::cue_lists::current(doc).map_or_else(|| "1".to_owned(), |s| next_number_in(s))
}

/// Next free integer cue number in `seq`.
pub fn next_number_in(seq: &Sequence) -> String {
    let max = seq
        .all_cues()
        .iter()
        .filter_map(|c| c.number.split('.').next()?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    (max + 1).to_string()
}

/// The list to insert into: the one holding `before`, else `list` (the active one).
fn insert_list<'a>(
    doc: &'a Document,
    list: Option<&SequenceId>,
    before: Option<&str>,
) -> Result<&'a Sequence, String> {
    match before.filter(|b| !b.is_empty()) {
        Some(b) => list_of_cue(doc, b),
        None => target_list(doc, list),
    }
}

/// `(parent, index)` in `seq` to insert before `before` (or append at top level).
fn insert_position(
    seq: &Sequence,
    before: Option<&str>,
) -> Result<(Option<CueId>, Option<usize>), String> {
    let Some(before) = before.filter(|b| !b.is_empty()) else {
        return Ok((None, None));
    };
    let target = CueId::from_raw(before);
    fn locate(cues: &[Cue], id: &CueId, parent: Option<&CueId>) -> Option<(Option<CueId>, usize)> {
        for (i, c) in cues.iter().enumerate() {
            if &c.id == id {
                return Some((parent.cloned(), i));
            }
            if let Some(r) = locate(&c.children, id, Some(&c.id)) {
                return Some(r);
            }
        }
        None
    }
    let (parent, idx) =
        locate(&seq.children, &target, None).ok_or_else(|| format!("cue {before} not found"))?;
    Ok((parent, Some(idx)))
}

/// CUE-12: a cue for an asset dropped onto the Cue List `list` (kind from the asset kind).
pub fn cue_for_asset(
    doc: &Document,
    list: Option<&SequenceId>,
    asset: &Asset,
    before: Option<&str>,
) -> Result<CommandPayload, String> {
    let seq = insert_list(doc, list, before)?;
    let kind = rows::cue_kind_for_asset(asset.kind)
        .ok_or_else(|| format!("«{}» cannot be played by a cue", asset.display_name()))?;
    let params = match kind {
        kinds::AUDIO => json!({"asset": asset.id.as_str(), "bus": "Music"}),
        kinds::MEDIA => json!({
            "asset": asset.id.as_str(),
            "screen": doc.screens.first().map(|s| s.name.clone()).unwrap_or_default(),
        }),
        _ => json!({
            "asset": asset.id.as_str(),
            "screen": doc.screens.first().map(|s| s.name.clone()).unwrap_or_default(),
        }),
    };
    let name = asset
        .display_name()
        .rsplit_once('.')
        .map(|(n, _)| n)
        .unwrap_or(asset.display_name());
    let cue = Cue::new(kind, name)
        .with_number(&next_number_in(seq))
        .with_params(params);
    let (parent, index) = insert_position(seq, before)?;
    Ok(CommandPayload::CueInsert {
        sequence: seq.id.clone(),
        parent,
        index,
        cue,
    })
}

/// New empty cue of `kind` in Cue List `list` before `before` (or at the end).
pub fn new_cue(
    doc: &Document,
    list: Option<&SequenceId>,
    kind: &str,
    name: &str,
    before: Option<&str>,
) -> Result<CommandPayload, String> {
    let seq = insert_list(doc, list, before)?;
    let (parent, index) = insert_position(seq, before)?;
    let mut cue = Cue::new(kind, name).with_number(&next_number_in(seq));
    if kind == "quiz_timer" || kind == sd_model::cue::kinds::QUIZ_TIMER {
        cue.kind = sd_model::cue::kinds::QUIZ_TIMER.to_owned();
        cue.name = if name.is_empty() || name == "quiz_timer" { "Таймер квиза".to_owned() } else { name.to_owned() };
        cue.params = serde_json::json!({
            "screen": "Main",
            "layer": "2",
            "duration_sec": 30,
            "text_color": "#ffcc00",
            "bg_color": "#181824ee",
            "show_bg": true,
            "font_style": "digital",
            "action": "start"
        });
    }
    Ok(CommandPayload::CueInsert {
        sequence: seq.id.clone(),
        parent,
        index,
        cue,
    })
}

/// Drag-reorder: move `id` so that it ends up before `before` (or last at top level) — within
/// the cue's own Cue List.
pub fn cue_move(doc: &Document, id: &str, before: Option<&str>) -> Result<CommandPayload, String> {
    let seq = list_of_cue(doc, id)?;
    if before == Some(id) {
        return Err("cue dropped onto itself".to_owned());
    }
    let (parent, index) = match insert_position(seq, before)? {
        (p, Some(i)) => (p, i),
        (p, None) => (p, seq.children.len()),
    };
    // Moving down within the same parent: the removal shifts the target index by one.
    let cur = insert_position(seq, Some(id))?;
    let index = if cur.0 == parent && cur.1.is_some_and(|c| c < index) {
        index - 1
    } else {
        index
    };
    Ok(CommandPayload::CueMove {
        sequence: seq.id.clone(),
        id: CueId::from_raw(id),
        parent,
        index,
    })
}

pub fn cue_remove(doc: &Document, id: &str) -> Result<CommandPayload, String> {
    let seq = list_of_cue(doc, id)?;
    Ok(CommandPayload::CueRemove {
        sequence: seq.id.clone(),
        id: CueId::from_raw(id),
    })
}

/// Add assets to a playlist (drag from the library, AUD-10/UI-11).
pub fn playlist_add(
    doc: &Document,
    player: &str,
    playlist: &str,
    assets: &[AssetId],
) -> Result<CommandPayload, String> {
    let p = doc
        .player_by_id(&PlayerId::from_raw(player))
        .or_else(|| doc.players.first())
        .ok_or("no player")?;
    let pl = p
        .playlists
        .iter()
        .find(|x| x.id.as_str() == playlist)
        .or_else(|| p.playlists.first())
        .ok_or("the player has no playlist")?;
    Ok(CommandPayload::PlaylistItemsInsert {
        player: p.id.clone(),
        playlist: PlaylistId::from_raw(pl.id.as_str()),
        index: None,
        items: assets.iter().cloned().map(PlaylistItem::new).collect(),
    })
}

/// Create a new playlist for player.
pub fn playlist_create(doc: &Document, player: &str, name: &str) -> Result<CommandPayload, String> {
    let p = doc
        .player_by_id(&PlayerId::from_raw(player))
        .or_else(|| doc.players.iter().find(|p| p.name == player))
        .or_else(|| doc.players.first())
        .ok_or("no player")?;
    let mut playlist_name = name.trim().to_owned();
    if playlist_name.is_empty() {
        let count = p.playlists.len() + 1;
        playlist_name = format!("Playlist {count}");
    }
    let pl = Playlist::new(&playlist_name);
    Ok(CommandPayload::PlaylistAdd {
        player: p.id.clone(),
        playlist: pl,
        index: None,
    })
}

/// Rename an existing playlist.
pub fn playlist_rename(
    doc: &Document,
    player: &str,
    playlist: &str,
    name: &str,
) -> Result<CommandPayload, String> {
    let p = doc
        .player_by_id(&PlayerId::from_raw(player))
        .or_else(|| doc.players.iter().find(|p| p.name == player))
        .or_else(|| doc.players.first())
        .ok_or("no player")?;
    let pl = p
        .playlists
        .iter()
        .find(|x| x.id.as_str() == playlist || x.name == playlist)
        .ok_or("playlist not found")?;
    let mut updated = pl.clone();
    let trimmed = name.trim();
    if !trimmed.is_empty() {
        updated.name = trimmed.to_owned();
    }
    Ok(CommandPayload::PlaylistUpdate {
        player: p.id.clone(),
        playlist: updated,
    })
}

/// Remove a playlist from player.
pub fn playlist_remove(
    doc: &Document,
    player: &str,
    playlist: &str,
) -> Result<CommandPayload, String> {
    let p = doc
        .player_by_id(&PlayerId::from_raw(player))
        .or_else(|| doc.players.iter().find(|p| p.name == player))
        .or_else(|| doc.players.first())
        .ok_or("no player")?;
    let pl = p
        .playlists
        .iter()
        .find(|x| x.id.as_str() == playlist || x.name == playlist)
        .ok_or("playlist not found")?;
    Ok(CommandPayload::PlaylistRemove {
        player: p.id.clone(),
        id: pl.id.clone(),
    })
}

/// Move a playlist item to a new index within the playlist.
pub fn playlist_item_move(
    doc: &Document,
    player: &str,
    playlist: &str,
    item_id: &str,
    new_index: usize,
) -> Result<CommandPayload, String> {
    let p = doc
        .player_by_id(&PlayerId::from_raw(player))
        .or_else(|| doc.players.iter().find(|p| p.name == player))
        .or_else(|| doc.players.first())
        .ok_or("no player")?;
    let pl = p
        .playlists
        .iter()
        .find(|x| x.id.as_str() == playlist || x.name == playlist)
        .ok_or("playlist not found")?;
    let item_uuid = PlaylistItemId::from_raw(item_id);
    if !pl.items.iter().any(|i| i.id == item_uuid) {
        return Err("item not found in playlist".to_owned());
    }
    Ok(CommandPayload::PlaylistItemsMove {
        player: p.id.clone(),
        ids: vec![item_uuid],
        to_playlist: pl.id.clone(),
        index: Some(new_index),
    })
}

/// Enable/disable a plugin for this project (PLG-30).
pub fn plugin_set(doc: &Document, id: &str, enabled: bool) -> CommandPayload {
    let plugin = doc
        .project
        .plugins
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .map(|mut p| {
            p.enabled = enabled;
            p
        })
        .unwrap_or_else(|| PluginRef {
            id: id.to_owned(),
            version_req: "*".to_owned(),
            enabled,
            config: Value::Null,
            granted: Vec::new(),
            extra: Default::default(),
        });
    CommandPayload::PluginSet { plugin }
}

/// What a mixer gesture changes on a bus (AUD-52, persisted in the project).
#[derive(Debug, Clone, PartialEq)]
pub enum BusChange {
    /// Fader position `0..=1` (fader law in [`crate::fader`]).
    Fader(f64),
    Mute(bool),
    Solo(bool),
    Eq(Vec<f32>),
}

/// Mixer gesture → `bus.update` (an Edit command: one undo step, marks the project dirty).
/// The gain is stored rounded to 0.1 dB; −∞ is stored as [`crate::fader::SILENCE_DB`].
/// Returns `Ok(None)` when nothing would change.
pub fn bus_update(
    doc: &Document,
    bus: &str,
    change: BusChange,
) -> Result<Option<CommandPayload>, String> {
    let mut b = doc
        .buses
        .by_name_or_id(bus)
        .cloned()
        .ok_or_else(|| format!("bus {bus} not found"))?;
    let before = b.clone();
    match change {
        BusChange::Fader(pos) => {
            let db = crate::fader::db_for_command(crate::fader::pos_to_db(pos));
            b.gain_db = (db * 10.0).round() / 10.0;
        }
        BusChange::Mute(on) => b.mute = on,
        BusChange::Solo(on) => b.solo = on,
        BusChange::Eq(eq) => b.eq = eq,
    }
    Ok((b != before).then_some(CommandPayload::BusUpdate { bus: b }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::entities::{AssetKind, MediaRef};
    use std::sync::Arc;

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let seq = Arc::make_mut(&mut d.sequences[0]);
        for (n, name) in [("1", "A"), ("2", "B"), ("3", "C")] {
            let mut c = Cue::new(kinds::MEMO, name).with_number(n);
            c.id = CueId::from_raw(name);
            seq.children.push(c);
        }
        d
    }

    fn asset(kind: AssetKind, name: &str) -> Asset {
        Asset {
            id: AssetId::from_raw("x"),
            kind,
            name: None,
            media_ref: MediaRef {
                path_rel: format!("media/{name}"),
                ..Default::default()
            },
            probe: Default::default(),
            tags: vec![],
            extra: Default::default(),
        }
    }

    #[test]
    fn cue_14_inspector_patch() {
        let d = doc();
        let p = json!({"name": "Renamed", "preWait": "1,5", "continueMode": "auto_follow",
                       "param": {"key": "level", "type": "number", "value": "3"}});
        let CommandPayload::CueUpdate { cue, .. } = cue_update(&d, "B", &p).unwrap() else {
            panic!("expected cue.update")
        };
        assert_eq!(cue.name, "Renamed");
        assert_eq!(cue.timing.pre_wait_us, TimeUs::from_millis(1_500));
        assert_eq!(cue.continue_mode, ContinueMode::AutoFollow);
        assert_eq!(cue.params["level"], 3);
        assert!(cue_update(&d, "B", &json!({"bogus": 1})).is_err());
        assert!(cue_update(&d, "missing", &json!({})).is_err());
    }

    #[test]
    fn cue_12_drop_asset_inserts_typed_cue_before_target() {
        let d = doc();
        let CommandPayload::CueInsert {
            cue, index, parent, ..
        } = cue_for_asset(&d, None, &asset(AssetKind::Pdf, "talk.pdf"), Some("B")).unwrap()
        else {
            panic!("expected cue.insert")
        };
        assert_eq!(cue.kind, "document");
        assert_eq!(cue.name, "talk");
        assert_eq!(cue.number, "4");
        assert_eq!((parent, index), (None, Some(1)));
        assert!(cue_for_asset(&d, None, &asset(AssetKind::Other, "x.bin"), None).is_err());
    }

    /// Two Cue Lists: gestures without an anchor go to the active list, gestures on a cue go
    /// to that cue's list; numbering is per list.
    #[test]
    fn cue_12_edits_target_the_active_cue_list() {
        let mut d = doc();
        let mut b = Sequence::new("B", sd_model::cue::SequenceKind::CueList);
        let mut x = Cue::new(kinds::MEMO, "X").with_number("7");
        x.id = CueId::from_raw("X");
        b.children.push(x);
        let bid = b.id.clone();
        d.sequences.push(Arc::new(b));
        let main = d.sequences[0].id.clone();

        let CommandPayload::CueInsert { sequence, cue, .. } =
            new_cue(&d, Some(&bid), kinds::WAIT, "W", None).unwrap()
        else {
            panic!()
        };
        assert_eq!((sequence, cue.number.as_str()), (bid.clone(), "8"));
        let CommandPayload::CueInsert { sequence, cue, .. } =
            cue_for_asset(&d, Some(&bid), &asset(AssetKind::Audio, "s.wav"), None).unwrap()
        else {
            panic!()
        };
        assert_eq!((sequence, cue.number.as_str()), (bid.clone(), "8"));
        // No / unknown list → the first one.
        let CommandPayload::CueInsert { sequence, cue, .. } =
            new_cue(&d, None, kinds::WAIT, "W", None).unwrap()
        else {
            panic!()
        };
        assert_eq!((sequence, cue.number.as_str()), (main.clone(), "4"));
        // Dropped before a cue of list A while B is active → list A.
        let CommandPayload::CueInsert {
            sequence, index, ..
        } = new_cue(&d, Some(&bid), kinds::WAIT, "W", Some("B")).unwrap()
        else {
            panic!()
        };
        assert_eq!((sequence, index), (main, Some(1)));
        // Update / remove / move find the cue's own list.
        let CommandPayload::CueUpdate { sequence, .. } =
            cue_update(&d, "X", &json!({"name": "Y"})).unwrap()
        else {
            panic!()
        };
        assert_eq!(sequence, bid);
        let CommandPayload::CueRemove { sequence, .. } = cue_remove(&d, "X").unwrap() else {
            panic!()
        };
        assert_eq!(sequence, bid);
        let CommandPayload::CueMove {
            sequence, index, ..
        } = cue_move(&d, "X", None).unwrap()
        else {
            panic!()
        };
        assert_eq!((sequence, index), (bid, 0));
    }

    #[test]
    fn drag_reorder_indices() {
        let d = doc();
        // A before C → A ends up at index 1 (after removal of A, C is at 1).
        let CommandPayload::CueMove { index, .. } = cue_move(&d, "A", Some("C")).unwrap() else {
            panic!()
        };
        assert_eq!(index, 1);
        let CommandPayload::CueMove { index, .. } = cue_move(&d, "C", Some("A")).unwrap() else {
            panic!()
        };
        assert_eq!(index, 0);
        let CommandPayload::CueMove { index, .. } = cue_move(&d, "A", None).unwrap() else {
            panic!()
        };
        assert_eq!(index, 2);
        assert!(cue_move(&d, "A", Some("A")).is_err());
    }

    #[test]
    fn aud_52_mixer_gestures_persist_as_bus_update() {
        let d = doc();
        let music = d.buses.by_name_or_id("Music").unwrap().id.clone();
        let Some(CommandPayload::BusUpdate { bus }) =
            bus_update(&d, music.as_str(), BusChange::Fader(0.5)).unwrap()
        else {
            panic!("expected bus.update")
        };
        assert_eq!(bus.id, music);
        let expect = crate::fader::pos_to_db(0.5);
        assert!(
            (f64::from(bus.gain_db) - expect).abs() < 0.06,
            "{}",
            bus.gain_db
        );
        assert_eq!(
            bus.gain_db,
            (bus.gain_db * 10.0).round() / 10.0,
            "0.1 dB steps"
        );
        let Some(CommandPayload::BusUpdate { bus }) =
            bus_update(&d, "Music", BusChange::Fader(0.0)).unwrap()
        else {
            panic!()
        };
        assert_eq!(f64::from(bus.gain_db), crate::fader::SILENCE_DB);
        let Some(CommandPayload::BusUpdate { bus }) =
            bus_update(&d, "Music", BusChange::Mute(true)).unwrap()
        else {
            panic!()
        };
        assert!(bus.mute && !bus.solo);
        let Some(CommandPayload::BusUpdate { bus }) =
            bus_update(&d, "Music", BusChange::Solo(true)).unwrap()
        else {
            panic!()
        };
        assert!(bus.solo);
        // EQ change
        let eq = vec![1.0, 2.0, 3.0, 0.0, 0.0, -1.0, -2.0, 0.0, 1.0, 2.0];
        let Some(CommandPayload::BusUpdate { bus }) =
            bus_update(&d, "Music", BusChange::Eq(eq.clone())).unwrap()
        else {
            panic!()
        };
        assert_eq!(bus.eq, eq);

        // No change → no command (no empty undo steps).
        assert_eq!(
            bus_update(&d, "Music", BusChange::Mute(false)).unwrap(),
            None
        );
        assert_eq!(
            bus_update(&d, "Music", BusChange::Fader(crate::fader::UNITY_POS)).unwrap(),
            None
        );
        assert!(bus_update(&d, "nope", BusChange::Mute(true)).is_err());
    }

    #[test]
    fn playlist_actions_test() {
        let mut d = doc();
        let p = Arc::make_mut(&mut d.players[0]);
        let pl_id = p.playlists[0].id.as_str().to_owned();
        let item1 = PlaylistItem::new(AssetId::from_raw("track1"));
        let item2 = PlaylistItem::new(AssetId::from_raw("track2"));
        let it1_id = item1.id.as_str().to_owned();
        p.playlists[0].items.push(item1);
        p.playlists[0].items.push(item2);

        // Create
        let cmd = playlist_create(&d, "Main", "Ambient").unwrap();
        let CommandPayload::PlaylistAdd { playlist, .. } = cmd else {
            panic!()
        };
        assert_eq!(playlist.name, "Ambient");

        // Rename
        let cmd = playlist_rename(&d, "Main", &pl_id, "Heavy Metal").unwrap();
        let CommandPayload::PlaylistUpdate { playlist, .. } = cmd else {
            panic!()
        };
        assert_eq!(playlist.name, "Heavy Metal");

        // Move item
        let cmd = playlist_item_move(&d, "Main", &pl_id, &it1_id, 1).unwrap();
        let CommandPayload::PlaylistItemsMove { ids, index, .. } = cmd else {
            panic!()
        };
        assert_eq!(ids[0].as_str(), it1_id);
        assert_eq!(index, Some(1));

        // Remove
        let cmd = playlist_remove(&d, "Main", &pl_id).unwrap();
        let CommandPayload::PlaylistRemove { id, .. } = cmd else {
            panic!()
        };
        assert_eq!(id.as_str(), pl_id);
    }

    #[test]
    fn plugin_toggle_keeps_grants() {
        let mut d = doc();
        Arc::make_mut(&mut d.project).plugins.push(PluginRef {
            id: "p".into(),
            version_req: "*".into(),
            enabled: true,
            config: Value::Null,
            granted: vec!["net".into()],
            extra: Default::default(),
        });
        let CommandPayload::PluginSet { plugin } = plugin_set(&d, "p", false) else {
            panic!()
        };
        assert!(!plugin.enabled);
        assert_eq!(plugin.granted, vec!["net".to_owned()]);
    }
}

//! UI gestures → commands (P-4). Pure builders over a document snapshot; unit tested.

use serde_json::{Value, json};

use sd_model::cue::{ContinueMode, Cue, kinds};
use sd_model::entities::{Asset, PlaylistItem, PluginRef};
use sd_model::ids::{AssetId, CueId, PlayerId, PlaylistId};
use sd_model::{CommandPayload, Document, TimeUs};

use crate::rows;

fn main_seq(doc: &Document) -> Result<&sd_model::Sequence, String> {
    doc.main_cue_list()
        .map(|s| &**s)
        .ok_or_else(|| "the project has no Cue List".to_owned())
}

fn find_cue<'a>(doc: &'a Document, id: &str) -> Result<&'a Cue, String> {
    main_seq(doc)?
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
    let seq = main_seq(doc)?;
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

/// Next free integer cue number in the main list.
pub fn next_number(doc: &Document) -> String {
    let max = doc
        .main_cue_list()
        .map(|s| {
            s.all_cues()
                .iter()
                .filter_map(|c| c.number.split('.').next()?.parse::<u64>().ok())
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    (max + 1).to_string()
}

/// `(parent, index)` to insert before `before` (or append at top level).
fn insert_position(
    doc: &Document,
    before: Option<&str>,
) -> Result<(Option<CueId>, Option<usize>), String> {
    let seq = main_seq(doc)?;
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

/// CUE-12: a cue for an asset dropped onto the Cue List (kind from the asset kind).
pub fn cue_for_asset(
    doc: &Document,
    asset: &Asset,
    before: Option<&str>,
) -> Result<CommandPayload, String> {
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
        .with_number(&next_number(doc))
        .with_params(params);
    let (parent, index) = insert_position(doc, before)?;
    Ok(CommandPayload::CueInsert {
        sequence: main_seq(doc)?.id.clone(),
        parent,
        index,
        cue,
    })
}

/// New empty cue of `kind` before `before` (or at the end).
pub fn new_cue(
    doc: &Document,
    kind: &str,
    name: &str,
    before: Option<&str>,
) -> Result<CommandPayload, String> {
    let (parent, index) = insert_position(doc, before)?;
    Ok(CommandPayload::CueInsert {
        sequence: main_seq(doc)?.id.clone(),
        parent,
        index,
        cue: Cue::new(kind, name).with_number(&next_number(doc)),
    })
}

/// Drag-reorder: move `id` so that it ends up before `before` (or last at top level).
pub fn cue_move(doc: &Document, id: &str, before: Option<&str>) -> Result<CommandPayload, String> {
    let seq = main_seq(doc)?;
    find_cue(doc, id)?;
    if before == Some(id) {
        return Err("cue dropped onto itself".to_owned());
    }
    let (parent, index) = match insert_position(doc, before)? {
        (p, Some(i)) => (p, i),
        (p, None) => (p, seq.children.len()),
    };
    // Moving down within the same parent: the removal shifts the target index by one.
    let cur = insert_position(doc, Some(id))?;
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
    let seq = main_seq(doc)?;
    find_cue(doc, id)?;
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
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BusChange {
    /// Fader position `0..=1` (fader law in [`crate::fader`]).
    Fader(f64),
    Mute(bool),
    Solo(bool),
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
        } = cue_for_asset(&d, &asset(AssetKind::Pdf, "talk.pdf"), Some("B")).unwrap()
        else {
            panic!("expected cue.insert")
        };
        assert_eq!(cue.kind, "document");
        assert_eq!(cue.name, "talk");
        assert_eq!(cue.number, "4");
        assert_eq!((parent, index), (None, Some(1)));
        assert!(cue_for_asset(&d, &asset(AssetKind::Other, "x.bin"), None).is_err());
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

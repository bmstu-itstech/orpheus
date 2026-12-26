//! UI gestures → commands (P-4). Pure builders over a document snapshot; unit tested.

use serde_json::{Value, json};

use sd_model::cue::{ContinueMode, Cue, SequenceKind, kinds};
use sd_model::entities::{Asset, AssetKind, Playlist, PlaylistItem, PluginRef};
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

/// The Cue List — or Board — that contains cue `id` (Board cells and columns are edited
/// through the same Inspector / `cue.update` path).
pub fn list_of_cue<'a>(doc: &'a Document, id: &str) -> Result<&'a Sequence, String> {
    let cid = CueId::from_raw(id);
    doc.sequences
        .iter()
        .filter(|s| matches!(s.kind, SequenceKind::CueList | SequenceKind::Board))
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
        kinds::DOCUMENT => json!({
            "action": "open",
            "asset": asset.id.as_str(),
            "page": 1,
            "screen": doc.screens.first().map(|s| s.name.clone()),
            "layer": 1,
            "on_end": "hold",
        }),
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
    // The first screen by name (the engine falls back to the first screen without one).
    let screen = doc.screens.first().map(|s| s.name.clone());
    if kind == "document" || kind == sd_model::cue::kinds::DOCUMENT {
        cue.kind = sd_model::cue::kinds::DOCUMENT.to_owned();
        let first_doc_asset = doc
            .library
            .assets
            .iter()
            .find(|a| matches!(a.kind, AssetKind::Pdf | AssetKind::Pptx));
        if name.is_empty() || name == "document" || name == "Presentation (Document)" {
            cue.name = first_doc_asset
                .map(|a| a.display_name().to_string())
                .unwrap_or_else(|| "Presentation".to_owned());
        }
        let mut params = json!({
            "action": "open",
            "page": 1,
            "layer": 1,
            "on_end": "hold"
        });
        // No document in the library yet: leave the asset unset (the cue reports "`asset`
        // is required") instead of pointing at an asset that does not exist.
        if let Some(a) = first_doc_asset {
            params["asset"] = json!(a.id.as_str());
        }
        if let Some(sc) = &screen {
            params["screen"] = json!(sc);
        }
        cue.params = params;
    } else if kind == "quiz_timer" || kind == sd_model::cue::kinds::QUIZ_TIMER {
        cue.kind = sd_model::cue::kinds::QUIZ_TIMER.to_owned();
        if name.is_empty() || name == "quiz_timer" || name == sd_model::cue::kinds::QUIZ_TIMER {
            cue.name = "Quiz timer".to_owned();
        }
        let mut params = json!({
            "layer": "2",
            "duration_sec": 30,
            "text_color": "#ffcc00",
            "bg_color": "#181824ee",
            "show_bg": true,
            "font_style": "digital",
            "action": "start"
        });
        if let Some(sc) = &screen {
            params["screen"] = json!(sc);
        }
        cue.params = params;
    }
    Ok(CommandPayload::CueInsert {
        sequence: seq.id.clone(),
        parent,
        index,
        cue,
    })
}

// ───────────────────────────── Board cells (BRD-*) ─────────────────────────────

fn first_board(doc: &Document) -> Result<&Sequence, String> {
    doc.sequences
        .iter()
        .map(|s| &**s)
        .find(|s| s.kind == SequenceKind::Board)
        .ok_or_else(|| "no board sequence found".to_owned())
}

fn board_column(board: &Sequence, col_idx: usize) -> Result<&Cue, String> {
    board
        .children
        .get(col_idx)
        .ok_or_else(|| format!("column index {col_idx} not found"))
}

/// A Board row: screen `screen` (id or name; empty = the project's first screen, as in the
/// engine) and 1-based layer `layer` → `(screen index, 0-based layer index)`.
fn board_slot(doc: &Document, screen: &str, layer: usize) -> Result<(usize, usize), String> {
    if layer == 0 {
        return Err("invalid board row 0".to_owned());
    }
    let s_idx = if screen.trim().is_empty() {
        (!doc.screens.is_empty()).then_some(0)
    } else {
        doc.screens
            .iter()
            .position(|s| s.id.as_str() == screen || s.name == screen)
    }
    .ok_or_else(|| format!("screen `{screen}` not found"))?;
    Ok((s_idx, layer - 1))
}

/// The `screen` param naming screen `s_idx`: its name (readable, what the engine resolves
/// first), or its id when another screen shares the name.
fn screen_param(doc: &Document, s_idx: usize) -> Value {
    let s = &doc.screens[s_idx];
    if doc.screens.iter().filter(|o| o.name == s.name).count() > 1 {
        json!(s.id.as_str())
    } else {
        json!(s.name)
    }
}

/// The cell of `col` on Board row `slot` — the row its `screen` / `layer` params resolve to.
fn board_cell<'a>(doc: &Document, col: &'a Cue, slot: (usize, usize)) -> Option<&'a Cue> {
    col.children
        .iter()
        .find(|c| doc.layer_slot_of(&c.params) == Some(slot))
}

/// Put `cue` into column `col_idx`, row (`screen`, `layer`) of the first Board: replaces the
/// cell that is already there in place (one undo step, same position) or appends a new one.
pub fn board_put_cell(
    doc: &Document,
    col_idx: usize,
    screen: &str,
    layer: usize,
    mut cue: Cue,
) -> Result<CommandPayload, String> {
    let board = first_board(doc)?;
    let col = board_column(board, col_idx)?;
    let slot = board_slot(doc, screen, layer)?;
    // Cell number = column.row, rows counted across all screens (unique on multi-screen boards).
    let row = doc.screens[..slot.0]
        .iter()
        .map(|s| s.layers.len())
        .sum::<usize>()
        + slot.1
        + 1;
    cue.number = format!("{}.{row}", col.number);
    Ok(match board_cell(doc, col, slot) {
        Some(existing) => {
            cue.id = existing.id.clone();
            CommandPayload::CueUpdate {
                sequence: board.id.clone(),
                cue,
            }
        }
        None => CommandPayload::CueInsert {
            sequence: board.id.clone(),
            parent: Some(col.id.clone()),
            index: None,
            cue,
        },
    })
}

/// Remove the cell of column `col_idx`, row (`screen`, `layer`) of the first Board.
pub fn board_clear_cell(
    doc: &Document,
    col_idx: usize,
    screen: &str,
    layer: usize,
) -> Result<CommandPayload, String> {
    let board = first_board(doc)?;
    let col = board_column(board, col_idx)?;
    let slot = board_slot(doc, screen, layer)?;
    let cell = board_cell(doc, col, slot).ok_or_else(|| "the cell is already empty".to_owned())?;
    Ok(CommandPayload::CueRemove {
        sequence: board.id.clone(),
        id: cell.id.clone(),
    })
}

/// A Board cell playing `asset` on row (`screen`, `layer`); empty `screen` = the first one.
pub fn board_cell_for_asset(
    doc: &Document,
    asset: &str,
    screen: &str,
    layer: usize,
) -> Result<Cue, String> {
    let a = doc
        .asset(&AssetId::from_raw(asset))
        .ok_or_else(|| format!("asset {asset} not found"))?;
    let screen = screen_param(doc, board_slot(doc, screen, layer)?.0);
    let (kind, params) = match a.kind {
        // Audio has no picture, but the cell still sits on (and is keyed by) a screen row.
        AssetKind::Audio => (
            kinds::AUDIO,
            json!({"asset": asset, "layer": layer, "screen": screen, "bus": "Music"}),
        ),
        AssetKind::Pdf | AssetKind::Pptx => (
            kinds::DOCUMENT,
            json!({"asset": asset, "layer": layer, "action": "open", "screen": screen}),
        ),
        AssetKind::Video | AssetKind::Image => (
            kinds::MEDIA,
            json!({"asset": asset, "layer": layer, "screen": screen, "loop": "forever"}),
        ),
        _ => return Err(format!("«{}» cannot be played by a cue", a.display_name())),
    };
    Ok(Cue::new(kind, a.display_name()).with_params(params))
}

/// A Board cell with a quiz timer of `secs` seconds on row (`screen`, `layer`); empty
/// `screen` = the first one.
pub fn board_timer_cell(
    doc: &Document,
    screen: &str,
    layer: usize,
    secs: u32,
) -> Result<Cue, String> {
    let screen = screen_param(doc, board_slot(doc, screen, layer)?.0);
    Ok(
        Cue::new(kinds::QUIZ_TIMER, &format!("Timer {secs}s")).with_params(json!({
            "screen": screen,
            "layer": layer,
            "duration_sec": secs,
            "text_color": "#ffcc00",
            "bg_color": "#181824ee",
            "show_bg": true,
            "font_style": "digital",
            "action": "start"
        })),
    )
}

/// Rename Board column `col_idx` (one `cue.update`; its cells are kept).
pub fn board_column_rename(
    doc: &Document,
    col_idx: usize,
    name: &str,
) -> Result<CommandPayload, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the column name is empty".to_owned());
    }
    let board = first_board(doc)?;
    let mut col = board_column(board, col_idx)?.clone();
    col.children.clear(); // cue.update keeps existing children
    col.name = name.to_owned();
    Ok(CommandPayload::CueUpdate {
        sequence: board.id.clone(),
        cue: col,
    })
}

/// Delete Board column `col_idx` with its cells (one `cue.remove`, one undo step).
pub fn board_column_remove(doc: &Document, col_idx: usize) -> Result<CommandPayload, String> {
    let board = first_board(doc)?;
    let col = board_column(board, col_idx)?;
    Ok(CommandPayload::CueRemove {
        sequence: board.id.clone(),
        id: col.id.clone(),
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

/// A library drop reuses matching playlist items and creates only the missing ones.
pub fn queue_assets(
    doc: &Document,
    player: &str,
    playlist: &str,
    assets: &[AssetId],
    index: Option<usize>,
    mut edits: Vec<CommandPayload>,
) -> Result<Vec<CommandPayload>, String> {
    let p = doc
        .player_by_id(&PlayerId::from_raw(player))
        .ok_or("no player")?;
    let pl = p
        .playlists
        .iter()
        .find(|pl| pl.id.as_str() == playlist)
        .ok_or("no playlist")?;
    let mut known = std::collections::HashMap::new();
    for i in &pl.items {
        known.entry(i.asset.clone()).or_insert_with(|| i.id.clone());
    }
    let mut new = Vec::new();
    let items = assets
        .iter()
        .map(|a| {
            known
                .entry(a.clone())
                .or_insert_with(|| {
                    let i = PlaylistItem::new(a.clone());
                    let id = i.id.clone();
                    new.push(i);
                    id
                })
                .clone()
        })
        .collect();
    if !new.is_empty() {
        edits.push(CommandPayload::PlaylistItemsInsert {
            player: p.id.clone(),
            playlist: pl.id.clone(),
            index: None,
            items: new,
        });
    }
    let mut cmds = Vec::new();
    if !edits.is_empty() {
        cmds.push(CommandPayload::Batch {
            label: "Import queued tracks".into(),
            commands: edits,
        });
    }
    cmds.push(CommandPayload::QueueInsert {
        target: player.into(),
        items,
        index,
    });
    Ok(cmds)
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

/// Sort the whole playlist in a single undoable move, retaining item and queue IDs.
pub fn playlist_sort(
    doc: &Document,
    player: &str,
    playlist: &str,
    mode: &str,
) -> Result<Vec<CommandPayload>, String> {
    let p = doc.player(player).ok_or("player not found")?;
    let pl = p
        .playlists
        .iter()
        .find(|pl| pl.id.as_str() == playlist)
        .ok_or("playlist not found")?;
    if pl.locked {
        return Err("playlist is locked".into());
    }
    let (by_file, desc) = match mode {
        "fileAsc" => (true, false),
        "fileDesc" => (true, true),
        "titleAsc" => (false, false),
        "titleDesc" => (false, true),
        _ => return Err("unknown playlist sort order".into()),
    };
    let keys: std::collections::HashMap<_, _> = doc
        .library
        .assets
        .iter()
        .map(|a| {
            let file = a
                .media_ref
                .path_rel
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default();
            let key = if by_file {
                file
            } else {
                a.probe
                    .title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(a.display_name())
            };
            (
                &a.id,
                (crate::rows::folder_from_path(&a.media_ref.path_rel), key),
            )
        })
        .collect();
    // Keep folder blocks in first-appearance order, even when a previous
    // global sort has interleaved them. Use the same folder as the row header.
    let mut folder_indices = std::collections::HashMap::new();
    let mut groups = Vec::<Vec<_>>::new();
    for item in &pl.items {
        let key = keys.get(&item.asset);
        let folder = key.map_or("", |(folder, _)| folder.as_str());
        let index = *folder_indices.entry(folder).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[index].push((item, key.map(|(_, name)| *name)));
    }
    let mut sorted = Vec::with_capacity(pl.items.len());
    for mut group in groups {
        group.sort_by(|(_, a), (_, b)| match (a, b) {
            (Some(a), Some(b)) => {
                let ord = crate::fsbrowse::natural_cmp(a, b);
                if desc { ord.reverse() } else { ord }
            }
            (a, b) => b.is_some().cmp(&a.is_some()),
        });
        sorted.extend(group.into_iter().map(|(item, _)| item));
    }
    let sort_mode = serde_json::from_value(serde_json::json!(mode)).ok();
    Ok(
        if sorted.iter().copied().eq(&pl.items) && pl.sort_mode == sort_mode {
            vec![]
        } else {
            vec![CommandPayload::PlaylistItemsMove {
                sort_mode,
                player: p.id.clone(),
                to_playlist: pl.id.clone(),
                ids: sorted.iter().map(|i| i.id.clone()).collect(),
                index: Some(0),
            }]
        },
    )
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
        sort_mode: None,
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
    fn queue_file_drop_reuses_items_and_preserves_duplicate_occurrences() {
        let mut d = doc();
        let p = Arc::make_mut(&mut d.players[0]);
        let pid = p.id.clone();
        let pl = &mut p.playlists[0];
        let a = AssetId::from_raw("existing");
        let b = AssetId::from_raw("new");
        let first = PlaylistItem::new(a.clone());
        let existing = first.id.clone();
        pl.items.push(first);
        let plid = pl.id.clone();
        let cmds = queue_assets(
            &d,
            pid.as_str(),
            plid.as_str(),
            &[b.clone(), a, b],
            Some(1),
            vec![],
        )
        .unwrap();
        let CommandPayload::Batch { commands, .. } = &cmds[0] else {
            panic!("expected import edit")
        };
        let CommandPayload::PlaylistItemsInsert { items, .. } = &commands[0] else {
            panic!("expected playlist insertion")
        };
        assert_eq!(items.len(), 1);
        let added = items[0].id.clone();
        let CommandPayload::QueueInsert { items, index, .. } = &cmds[1] else {
            panic!("expected queue insertion")
        };
        assert_eq!(*index, Some(1));
        assert_eq!(*items, [added.clone(), existing, added]);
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

    #[test]
    fn new_document_and_quiz_cues_use_the_project_screen_and_real_assets() {
        let mut d = doc();
        Arc::make_mut(&mut d.screens[0]).name = "Stage".into();
        // No document in the library: no made-up asset id.
        let CommandPayload::CueInsert { cue, .. } =
            new_cue(&d, None, kinds::DOCUMENT, "", None).unwrap()
        else {
            panic!("expected cue.insert")
        };
        assert!(cue.params.get("asset").is_none(), "{}", cue.params);
        assert_eq!(cue.params["screen"], "Stage");
        assert_eq!(cue.name, "Presentation");
        Arc::make_mut(&mut d.library)
            .assets
            .push(asset(AssetKind::Pdf, "talk.pdf"));
        let CommandPayload::CueInsert { cue, .. } =
            new_cue(&d, None, kinds::DOCUMENT, "", None).unwrap()
        else {
            panic!("expected cue.insert")
        };
        assert_eq!(cue.params["asset"], "x");
        assert_eq!(cue.name, "talk.pdf");
        let CommandPayload::CueInsert { cue, .. } =
            new_cue(&d, None, kinds::QUIZ_TIMER, "", None).unwrap()
        else {
            panic!("expected cue.insert")
        };
        assert_eq!(cue.params["screen"], "Stage");
        assert_eq!(cue.name, "Quiz timer");
        let CommandPayload::CueInsert { cue, .. } =
            cue_for_asset(&d, None, &asset(AssetKind::Pdf, "talk.pdf"), None).unwrap()
        else {
            panic!("expected cue.insert")
        };
        assert_eq!(cue.params["screen"], "Stage");
    }

    #[test]
    fn brd_board_cells_replace_in_place_and_clear() {
        let mut d = doc();
        let mut board = Sequence::new("Board", sd_model::cue::SequenceKind::Board);
        let mut col = Cue::new(kinds::BOARD_COLUMN, "Intro").with_number("1");
        col.children
            .push(Cue::new(kinds::MEDIA, "old").with_params(json!({"asset": "x", "layer": "2"})));
        col.children
            .push(Cue::new(kinds::MEDIA, "other").with_params(json!({"asset": "x", "layer": 1})));
        let old_id = col.children[0].id.clone();
        board.children.push(col);
        d.sequences.push(Arc::new(board));
        Arc::make_mut(&mut d.library)
            .assets
            .push(asset(AssetKind::Video, "clip.mp4"));
        let cell = board_cell_for_asset(&d, "x", "", 2).unwrap();
        assert_eq!(cell.kind, kinds::MEDIA);
        let CommandPayload::CueUpdate { cue, .. } = board_put_cell(&d, 0, "", 2, cell).unwrap()
        else {
            panic!("an occupied cell is replaced in place")
        };
        assert_eq!(cue.id, old_id);
        assert_eq!(cue.number, "1.2");
        let t = board_timer_cell(&d, "", 3, 45).unwrap();
        assert_eq!(t.params["duration_sec"], 45);
        assert!(matches!(
            board_put_cell(&d, 0, "", 3, t).unwrap(),
            CommandPayload::CueInsert {
                parent: Some(_),
                ..
            }
        ));
        let CommandPayload::CueRemove { id, .. } = board_clear_cell(&d, 0, "", 2).unwrap() else {
            panic!("expected cue.remove")
        };
        assert_eq!(id, old_id);
        assert!(board_clear_cell(&d, 0, "", 7).is_err());
        assert!(board_put_cell(&d, 5, "", 1, Cue::new(kinds::MEMO, "m")).is_err());
        assert!(board_put_cell(&d, 0, "Nope", 1, Cue::new(kinds::MEMO, "m")).is_err());
    }

    /// A doc with screens «Main» (2 layers) and «Side» (2 layers) and a one-column Board whose
    /// cells sit on Main/1 (no `screen` param = first screen) and Side/1 (by name).
    fn two_screen_board() -> Document {
        let mut d = doc();
        let mut side = sd_model::entities::Screen::new("Side", 1280, 720, 30);
        side.layers.push(sd_model::entities::Layer::new("Back"));
        side.layers.push(sd_model::entities::Layer::new("Front"));
        d.screens.push(Arc::new(side));
        let mut board = Sequence::new("Board", SequenceKind::Board);
        let mut col = Cue::new(kinds::BOARD_COLUMN, "Intro").with_number("1");
        let mut a = Cue::new(kinds::MEDIA, "main").with_params(json!({"asset": "x", "layer": 1}));
        a.id = CueId::from_raw("main1");
        let mut b = Cue::new(kinds::MEDIA, "side")
            .with_params(json!({"asset": "x", "layer": 1, "screen": "Side"}));
        b.id = CueId::from_raw("side1");
        col.children.push(a);
        col.children.push(b);
        board.children.push(col);
        board
            .children
            .push(Cue::new(kinds::BOARD_COLUMN, "Next").with_number("2"));
        d.sequences.push(Arc::new(board));
        Arc::make_mut(&mut d.library)
            .assets
            .push(asset(AssetKind::Video, "clip.mp4"));
        d
    }

    /// BRD multi-screen: a row is (screen, layer) — edits on screen B's row N never touch
    /// screen A's layer-N cell.
    #[test]
    fn brd_board_cells_are_keyed_by_screen_and_layer() {
        let d = two_screen_board();
        let side_id = d.screens[1].id.as_str().to_owned();
        // Replace in place on Side/1 (addressed by id or by name) → the Side cell.
        for key in [side_id.as_str(), "Side"] {
            let cell = board_cell_for_asset(&d, "x", key, 1).unwrap();
            assert_eq!(cell.params["screen"], "Side");
            let CommandPayload::CueUpdate { cue, .. } =
                board_put_cell(&d, 0, key, 1, cell).unwrap()
            else {
                panic!("Side/1 is occupied")
            };
            assert_eq!(cue.id.as_str(), "side1");
            assert_eq!(cue.number, "1.3", "rows are numbered across screens");
        }
        // Main/1 (explicit name or default) → the Main cell.
        for key in ["", "Main"] {
            let cell = board_cell_for_asset(&d, "x", key, 1).unwrap();
            let CommandPayload::CueUpdate { cue, .. } =
                board_put_cell(&d, 0, key, 1, cell).unwrap()
            else {
                panic!("Main/1 is occupied")
            };
            assert_eq!(cue.id.as_str(), "main1");
        }
        // Side/2 is empty even though Main/2 … and clearing targets the right screen.
        let t = board_timer_cell(&d, "Side", 2, 10).unwrap();
        assert_eq!(t.params["screen"], "Side");
        assert!(matches!(
            board_put_cell(&d, 0, "Side", 2, t).unwrap(),
            CommandPayload::CueInsert { .. }
        ));
        let CommandPayload::CueRemove { id, .. } = board_clear_cell(&d, 0, "Side", 1).unwrap()
        else {
            panic!()
        };
        assert_eq!(id.as_str(), "side1");
        assert!(board_clear_cell(&d, 0, "Side", 2).is_err());
        // Audio cells carry their screen too (they are keyed by the row they sit on).
        let mut d2 = d.clone();
        Arc::make_mut(&mut d2.library).assets[0].kind = AssetKind::Audio;
        let a = board_cell_for_asset(&d2, "x", "Side", 2).unwrap();
        assert_eq!(a.params["screen"], "Side");
    }

    /// Board cells and columns are found by the Inspector path (`cue.update`), and columns can
    /// be renamed / deleted — each a single undoable command.
    #[test]
    fn brd_board_cues_edit_rename_and_delete_column_undoably() {
        use sd_core::{Core, EventBus};
        use sd_model::Command;
        let d = two_screen_board();
        let board_id = d.sequences[1].id.clone();
        // Inspector edit of a board cell.
        let CommandPayload::CueUpdate { sequence, cue } =
            cue_update(&d, "side1", &json!({"name": "Renamed"})).unwrap()
        else {
            panic!()
        };
        assert_eq!(sequence, board_id);
        assert_eq!(cue.name, "Renamed");
        assert_eq!(list_of_cue(&d, "side1").unwrap().id, board_id);

        let mut core = Core::new(d, EventBus::new());
        let board = |c: &Core| (*c.document().sequences[1]).clone();
        let run = |core: &mut Core, build: &dyn Fn(&Document) -> Result<CommandPayload, String>| {
            let p = build(core.document()).unwrap();
            core.execute(Command::ui(p)).unwrap();
        };

        // An Inspector param edit (e.g. a timer's duration) applies to the board cell.
        let patch = json!({"param": {"key": "duration_sec", "type": "number", "value": "90"}});
        run(&mut core, &|d| cue_update(d, "side1", &patch));
        assert_eq!(
            board(&core).children[0].children[1].params["duration_sec"],
            90
        );

        assert!(board_column_rename(core.document(), 0, "  ").is_err());
        run(&mut core, &|d| board_column_rename(d, 0, "Opening"));
        let b = board(&core);
        assert_eq!(b.children[0].name, "Opening");
        assert_eq!(b.children[0].children.len(), 2, "rename keeps the cells");

        run(&mut core, &|d| board_column_remove(d, 0));
        let b = board(&core);
        assert_eq!(b.children.len(), 1);
        assert_eq!(b.children[0].name, "Next");
        assert!(board_column_remove(core.document(), 4).is_err());

        run(&mut core, &|_| Ok(CommandPayload::Undo));
        let b = board(&core);
        assert_eq!(b.children.len(), 2, "one undo restores the column");
        assert_eq!(b.children[0].children.len(), 2, "with its cells");
        run(&mut core, &|_| Ok(CommandPayload::Undo));
        assert_eq!(board(&core).children[0].name, "Intro");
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
    fn playlist_sort_uses_basename_or_tag() {
        let mut d = doc();
        let mut a = asset(AssetKind::Audio, "a/10.wav");
        a.probe.title = Some("Alpha".into());
        let mut b = asset(AssetKind::Audio, "a/2.wav");
        b.id = AssetId::from_raw("b");
        b.probe.title = Some("Zulu".into());
        let items = vec![
            PlaylistItem::new(a.id.clone()),
            PlaylistItem::new(b.id.clone()),
        ];
        Arc::make_mut(&mut d.library).assets.extend([a, b]);
        let pl = &mut Arc::make_mut(&mut d.players[0]).playlists[0];
        let pl_id = pl.id.to_string();
        pl.items = items.clone();
        for mode in ["fileAsc", "titleDesc"] {
            let cmd = playlist_sort(&d, "Main", &pl_id, mode).unwrap();
            let [CommandPayload::PlaylistItemsMove { ids, .. }] = cmd.as_slice() else {
                panic!("expected a move")
            };
            assert_eq!(ids, &[items[1].id.clone(), items[0].id.clone()]);
        }
        for mode in ["titleAsc", "fileDesc"] {
            let cmd = playlist_sort(&d, "Main", &pl_id, mode).unwrap();
            assert!(
                matches!(&cmd[..],[CommandPayload::PlaylistItemsMove{ids,sort_mode:Some(_),..}] if ids==&[items[0].id.clone(),items[1].id.clone()])
            );
        }
    }

    #[test]
    fn playlist_sort_regroups_interleaved_folders_in_original_folder_order() {
        let mut d = doc();
        let mut items = Vec::new();
        for (i, path) in [
            "round2/Q/2.mp3",
            "round1/Q/2.mp3",
            "round2/Q/1.mp3",
            "round1/Q/1.mp3",
        ]
        .iter()
        .enumerate()
        {
            let mut a = asset(AssetKind::Audio, path);
            a.id = AssetId::new();
            a.probe.title = Some(if i < 2 { "Alpha" } else { "Zulu" }.into());
            items.push(PlaylistItem::new(a.id.clone()));
            Arc::make_mut(&mut d.library).assets.push(a);
        }
        let pl = &mut Arc::make_mut(&mut d.players[0]).playlists[0];
        let id = pl.id.to_string();
        pl.items = items.clone();
        for (mode, expected) in [
            ("fileAsc", [2, 0, 3, 1]),
            ("fileDesc", [0, 2, 1, 3]),
            ("titleAsc", [0, 2, 1, 3]),
            ("titleDesc", [2, 0, 3, 1]),
        ] {
            let cmds = playlist_sort(&d, "Main", &id, mode).unwrap();
            let [CommandPayload::PlaylistItemsMove { ids, .. }] = cmds.as_slice() else {
                panic!("expected sort")
            };
            assert_eq!(ids, &expected.map(|i| items[i].id.clone()));
        }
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

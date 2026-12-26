//! Row building: document snapshot + runtime view → plain JSON rows for the QML views.
//! Pure functions (unit tested); the model worker calls them off the UI thread (UI-01).

use serde_json::{Value, json};

use sd_model::cue::{ContinueMode, Cue, CueState, SequenceKind, kinds};
use sd_model::entities::{AssetKind, OutputKind};
use sd_model::event::{Alert, AlertLevel, DeviceStatus};
use sd_model::ids::{CueId, PlayerId, PlaylistId, ScreenId};
use sd_model::{Document, TimeUs};

use crate::fader;
use crate::runtime_view::RuntimeView;

/// View parameters chosen in the UI (selected playlist, filters…).
#[derive(Debug, Clone, Default)]
pub struct ViewParams {
    pub player: Option<PlayerId>,
    pub playlist: Option<PlaylistId>,
    pub playlist_filter: String,
    pub library_filter: String,
    pub screen: Option<ScreenId>,
    pub selected_cue: Option<CueId>,
}

/// `m:ss.d` (or `h:mm:ss`) — compact durations for tables; empty for `None`.
pub fn fmt_dur(t: Option<TimeUs>) -> String {
    let Some(t) = t else {
        return String::new();
    };
    let us = t.as_micros().max(0);
    let tenths = (us / 100_000) % 10;
    let s = us / 1_000_000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}.{}", s / 60, s % 60, tenths)
    }
}

/// Like [`fmt_dur`] but empty for zero (pre/post waits).
fn fmt_wait(t: TimeUs) -> String {
    if t == TimeUs::ZERO {
        String::new()
    } else {
        fmt_dur(Some(t))
    }
}

/// Library group of an asset kind (Library panel sections).
pub fn asset_group(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
        AssetKind::Image => "image",
        AssetKind::Pdf | AssetKind::Pptx => "document",
        AssetKind::Other => "other",
    }
}

/// CUE-12: cue kind for an asset dropped onto the cue list.
pub fn cue_kind_for_asset(kind: AssetKind) -> Option<&'static str> {
    match kind {
        AssetKind::Audio => Some(kinds::AUDIO),
        AssetKind::Video | AssetKind::Image => Some(kinds::MEDIA),
        AssetKind::Pdf | AssetKind::Pptx => Some(kinds::DOCUMENT),
        AssetKind::Other => None,
    }
}

fn state_name(s: CueState) -> &'static str {
    match s {
        CueState::Idle => "idle",
        CueState::Arming => "arming",
        CueState::Armed => "armed",
        CueState::Running => "running",
        CueState::Paused => "paused",
        CueState::Finished => "finished",
        CueState::Stopped => "stopped",
        CueState::Failed => "failed",
        CueState::Broken => "broken",
    }
}

/// Human target of a cue (media name, player, screen, bus…) from its params.
pub fn cue_target(doc: &Document, cue: &Cue) -> String {
    let p = &cue.params;
    let s = |k: &str| p.get(k).and_then(Value::as_str);
    if let Some(a) = s("asset") {
        let id = sd_model::ids::AssetId::from_raw(a);
        return doc
            .asset(&id)
            .map(|a| a.display_name().to_owned())
            .unwrap_or_else(|| format!("? {a}"));
    }
    for k in ["player", "target", "screen", "bus", "document", "address"] {
        if let Some(v) = s(k) {
            if let Some(pl) = doc.player(v) {
                return pl.name.clone();
            }
            if let Some(sc) = doc.screen(v) {
                return sc.name.clone();
            }
            return v.to_owned();
        }
    }
    if let Some(c) = p.get("cue") {
        if let Some(n) = c.get("number").and_then(Value::as_str) {
            return format!("№ {n}");
        }
    }
    String::new()
}

/// Duration shown in the cue list: explicit timing, else the asset's probed duration.
fn cue_duration(doc: &Document, cue: &Cue) -> Option<TimeUs> {
    cue.timing.duration_us.or_else(|| {
        let a = cue.params.get("asset").and_then(Value::as_str)?;
        doc.asset(&sd_model::ids::AssetId::from_raw(a))?
            .probe
            .duration_us
    })
}

fn continue_symbol(c: ContinueMode) -> &'static str {
    match c {
        ContinueMode::None => "",
        ContinueMode::AutoContinue => "↓",
        ContinueMode::AutoFollow => "↧",
    }
}

/// CUE-11 rows of the active Cue List (groups flattened with `depth`).
pub fn cue_rows(doc: &Document, rt: &RuntimeView, view: &ViewParams) -> Vec<Value> {
    let Some(seq) = crate::cue_lists::active(doc, rt) else {
        return Vec::new();
    };
    let standby = rt.standby.get(&seq.id).cloned().flatten();
    let mut out = Vec::new();
    #[allow(clippy::too_many_arguments)] // recursive helper over the same context
    fn walk(
        doc: &Document,
        rt: &RuntimeView,
        view: &ViewParams,
        standby: &Option<CueId>,
        cues: &[Cue],
        depth: usize,
        parent: Option<&CueId>,
        out: &mut Vec<Value>,
    ) {
        for (i, c) in cues.iter().enumerate() {
            let st = rt.cue_state(&c.id);
            out.push(json!({
                "id": c.id.as_str(),
                "parent": parent.map(|p| p.as_str().to_owned()).unwrap_or_default(),
                "indexInParent": i,
                "row": out.len(),
                "number": c.number,
                "cueColor": c.color.clone().unwrap_or_default(),
                "name": c.name,
                "kind": c.kind,
                "target": cue_target(doc, c),
                "preWait": fmt_wait(c.timing.pre_wait_us),
                "duration": fmt_dur(cue_duration(doc, c)),
                "postWait": fmt_wait(c.timing.post_wait_us),
                "cont": continue_symbol(c.continue_mode),
                "cueState": state_name(st),
                "symbol": st.symbol(),
                "standby": standby.as_ref() == Some(&c.id),
                "selected": view.selected_cue.as_ref() == Some(&c.id),
                "depth": depth,
                "isEnabled": c.enabled,
                "hold": c.hold,
                "isGroup": c.kind == kinds::GROUP,
                "hasNotes": !c.notes.is_empty(),
            }));
            walk(
                doc,
                rt,
                view,
                standby,
                &c.children,
                depth + 1,
                Some(&c.id),
                out,
            );
        }
    }
    walk(doc, rt, view, &standby, &seq.children, 0, None, &mut out);
    out
}

/// Library rows (assets) filtered by the search text, sorted by group then name.
pub fn asset_rows(doc: &Document, filter: &str) -> Vec<Value> {
    let f = filter.trim().to_lowercase();
    let mut v: Vec<_> = doc
        .library
        .assets
        .iter()
        .filter(|a| f.is_empty() || a.display_name().to_lowercase().contains(&f))
        .collect();
    let order = |k: AssetKind| match asset_group(k) {
        "audio" => 0,
        "video" => 1,
        "image" => 2,
        "document" => 3,
        _ => 4,
    };
    v.sort_by_cached_key(|a| (order(a.kind), a.display_name().to_lowercase()));
    v.into_iter()
        .map(|a| {
            let p = &a.probe;
            let info = match a.kind {
                AssetKind::Audio => fmt_dur(p.duration_us),
                AssetKind::Video => match (p.width, p.height) {
                    (Some(w), Some(h)) => format!("{w}×{h} {}", fmt_dur(p.duration_us)),
                    _ => fmt_dur(p.duration_us),
                },
                AssetKind::Image => match (p.width, p.height) {
                    (Some(w), Some(h)) => format!("{w}×{h}"),
                    _ => String::new(),
                },
                AssetKind::Pdf | AssetKind::Pptx => {
                    p.pages.map(|n| format!("{n} p.")).unwrap_or_default()
                }
                AssetKind::Other => String::new(),
            };
            json!({
                "id": a.id.as_str(),
                "kind": format!("{:?}", a.kind).to_lowercase(),
                "group": asset_group(a.kind),
                "name": a.display_name(),
                "info": info,
                "path": a.media_ref.path_rel,
            })
        })
        .collect()
}

/// The player shown in the Player tab: the chosen one, else the first.
pub fn current_player<'a>(
    doc: &'a Document,
    view: &ViewParams,
) -> Option<&'a sd_model::entities::Player> {
    view.player
        .as_ref()
        .and_then(|id| doc.player_by_id(id))
        .or_else(|| doc.players.first())
        .map(|p| &**p)
}

pub(crate) fn current_playlist<'a>(
    player: &'a sd_model::entities::Player,
    view: &ViewParams,
) -> Option<&'a sd_model::entities::Playlist> {
    view.playlist
        .as_ref()
        .and_then(|id| player.playlists.iter().find(|p| &p.id == id))
        .or_else(|| {
            player
                .active_playlist
                .as_ref()
                .and_then(|id| player.playlists.iter().find(|p| &p.id == id))
        })
        .or_else(|| player.playlists.first())
}

/// Playlist tabs of the current player (AUD-10).
pub fn playlist_rows(doc: &Document, view: &ViewParams) -> Vec<Value> {
    let Some(player) = current_player(doc, view) else {
        return Vec::new();
    };
    let cur = current_playlist(player, view).map(|p| p.id.clone());
    player
        .playlists
        .iter()
        .map(|p| {
            json!({
                "id": p.id.as_str(),
                "name": p.name,
                "count": p.items.len(),
                "current": Some(&p.id) == cur.as_ref(),
                "mode": serde_json::to_value(p.mode).unwrap_or(Value::Null),
                "locked": p.locked,
                "sortMode": serde_json::to_value(&p.sort_mode).ok().and_then(|v|v.as_str().map(str::to_owned)).unwrap_or_default(),
            })
        })
        .collect()
}

/// Extract folder name from a relative media path (e.g. "Music/Rock/Queen/song.mp3" -> "Rock/Queen").
pub fn folder_from_path(path_rel: &str) -> String {
    let p = path_rel.replace('\\', "/");
    let p = p.strip_prefix("{MEDIA}/").unwrap_or(&p);
    let p = p.strip_prefix("media/").unwrap_or(p);
    if let Some((dir, _file)) = p.rsplit_once('/') {
        let dir = dir.trim_matches('/');
        if !dir.is_empty() {
            return dir.to_owned();
        }
    }
    String::new()
}

/// AUD-12 rows of the current playlist, AUD-13 live filter, queue numbers (AUD-14).
pub fn playlist_item_rows(doc: &Document, rt: &RuntimeView, view: &ViewParams) -> Vec<Value> {
    let Some(player) = current_player(doc, view) else {
        return Vec::new();
    };
    let Some(pl) = current_playlist(player, view) else {
        return Vec::new();
    };
    let f = view.playlist_filter.trim().to_lowercase();
    let track = rt.players.get(&player.id);
    let queue = rt.queues.get(&player.id).unwrap_or(&player.queue);
    let mut positions = std::collections::HashMap::with_capacity(queue.len());
    for (i, id) in queue.iter().enumerate() {
        positions.entry(id).or_insert(i + 1);
    }

    struct ItemData<'a> {
        it: &'a sd_model::entities::PlaylistItem,
        asset_present: bool,
        num: usize,
        title: String,
        filename: String,
        artist: String,
        duration: Option<TimeUs>,
        gain_db: f32,
        current: bool,
        playing: bool,
        queue_pos: Option<usize>,
        folder: String,
    }

    let mut filtered = Vec::new();
    let assets: std::collections::HashMap<_, _> =
        doc.library.assets.iter().map(|a| (&a.id, a)).collect();
    for (i, it) in pl.items.iter().enumerate() {
        let asset = assets.get(&it.asset).copied();
        let title = asset
            .map(|a| {
                a.probe
                    .title
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| a.display_name().to_owned())
            })
            .unwrap_or_else(|| "?".to_owned());
        let artist = asset
            .and_then(|a| a.probe.artist.clone())
            .unwrap_or_default();
        let filename = asset
            .and_then(|a| a.media_ref.path_rel.rsplit(['/', '\\']).next())
            .unwrap_or("?")
            .to_owned();
        if !f.is_empty()
            && !filename.to_lowercase().contains(&f)
            && !title.to_lowercase().contains(&f)
            && !artist.to_lowercase().contains(&f)
        {
            continue;
        }
        let dur = asset.and_then(|a| a.probe.duration_us).map(|d| {
            let end = it.end_us.unwrap_or(d);
            end.saturating_sub(it.start_us)
        });
        let current = track.is_some_and(|t| t.item.as_ref() == Some(&it.id));
        let qpos = positions.get(&it.id).copied();
        let folder = asset
            .map(|a| folder_from_path(&a.media_ref.path_rel))
            .unwrap_or_default();

        filtered.push(ItemData {
            it,
            asset_present: asset.is_some(),
            num: i + 1,
            title,
            filename,
            artist,
            duration: dur,
            gain_db: it.gain_db,
            current,
            playing: current && track.is_some_and(|t| t.playing),
            queue_pos: qpos,
            folder,
        });
    }

    let n = filtered.len();
    let mut group_header = vec![false; n];
    let mut group_count = vec![0usize; n];
    let mut group_duration = vec![TimeUs::ZERO; n];

    let mut idx = 0;
    while idx < n {
        let folder = &filtered[idx].folder;
        if folder.is_empty() {
            idx += 1;
            continue;
        }
        let start = idx;
        let mut total_dur = TimeUs::ZERO;
        while idx < n && &filtered[idx].folder == folder {
            if let Some(d) = filtered[idx].duration {
                total_dur = total_dur.saturating_add(d);
            }
            idx += 1;
        }
        group_header[start] = true;
        group_count[start] = idx - start;
        group_duration[start] = total_dur;
    }

    filtered
        .into_iter()
        .enumerate()
        .map(|(k, item)| {
            let is_header = group_header[k];
            json!({
                "id": item.it.id.as_str(),
                "num": item.num,
                "title": item.title,
                "filename":item.filename,
                "artist": item.artist,
                "duration": fmt_dur(item.duration),
                "gain": if item.gain_db == 0.0 { String::new() } else { format!("{:+.1}", item.gain_db) },
                "status": if item.asset_present { "ok" } else { "missing" },
                "current": item.current,
                "playing": item.playing,
                "queuePos": item.queue_pos.unwrap_or(0),
                "stopAfter": item.it.stop_after,
                "folder": item.folder,
                "showFolderHeader": is_header,
                "folderTrackCount": group_count[k],
                "folderDuration": if is_header { fmt_dur(Some(group_duration[k])) } else { String::new() },
            })
        })
        .collect()
}

/// AUD-14 queue panel rows.
pub fn queue_rows(doc: &Document, rt: &RuntimeView, view: &ViewParams) -> Vec<Value> {
    let Some(player) = current_player(doc, view) else {
        return Vec::new();
    };
    let queue = rt.queues.get(&player.id).unwrap_or(&player.queue);
    if queue.is_empty() {
        return Vec::new();
    }
    let items: std::collections::HashMap<_, _> = player
        .playlists
        .iter()
        .flat_map(|pl| pl.items.iter().map(|it| (&it.id, &it.asset)))
        .collect();
    let assets: std::collections::HashMap<_, _> =
        doc.library.assets.iter().map(|a| (&a.id, a)).collect();
    queue
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let (title, dur) = items
                .get(id)
                .and_then(|a| assets.get(a))
                .map(|a| {
                    (
                        a.probe
                            .title
                            .clone()
                            .unwrap_or_else(|| a.display_name().to_owned()),
                        fmt_dur(a.probe.duration_us),
                    )
                })
                .unwrap_or_else(|| ("?".to_owned(), String::new()));
            json!({"pos": i + 1, "id": id.as_str(), "title": title, "duration": dur})
        })
        .collect()
}

/// Mixer strips (AUD-52), master last.
pub fn bus_rows(doc: &Document) -> Vec<Value> {
    let mut v: Vec<_> = doc.buses.buses.iter().collect();
    v.sort_by_key(|b| b.parent.is_none());
    v.into_iter()
        .map(|b| {
            let db = f64::from(b.gain_db);
            let eq_active = !b.eq.is_empty() && b.eq.iter().any(|&g| g.abs() > 0.01);
            json!({
                "id": b.id.as_str(),
                "name": b.name,
                "gainDb": db,
                "gainLabel": fader::db_label(db),
                "pos": fader::db_to_pos(db),
                "mute": b.mute,
                "solo": b.solo,
                "master": b.parent.is_none(),
                "eq": b.eq,
                "eqActive": eq_active,
            })
        })
        .collect()
}

/// Screens (VID-01/05/06).
pub fn screen_rows(doc: &Document, rt: &RuntimeView) -> Vec<Value> {
    doc.screens
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let f = rt.screens.get(&s.id).copied().unwrap_or_default();
            json!({
                "id": s.id.as_str(),
                "number": i + 1,
                "name": s.name,
                "resolution": format!("{}×{}", s.width, s.height),
                "width": s.width,
                "height": s.height,
                "background": s.background,
                "fps": s.fps,
                "aspect": if s.height > 0 { f64::from(s.width) / f64::from(s.height) } else { 16.0 / 9.0 },
                "blackout": f.blackout,
                "freeze": f.freeze,
                "testPattern": f.test_pattern,
                "layers": s.layers.len(),
                "outputs": s.mappings.len(),
            })
        })
        .collect()
}

/// Layers of the selected screen, top layer first (as in Millumin).
pub fn layer_rows(doc: &Document, view: &ViewParams) -> Vec<Value> {
    let screen = view
        .screen
        .as_ref()
        .and_then(|id| doc.screens.iter().find(|s| &s.id == id))
        .or_else(|| doc.screens.first());
    let Some(s) = screen else {
        return Vec::new();
    };
    s.layers
        .iter()
        .enumerate()
        .rev()
        .enumerate()
        .map(|(row, (i, l))| {
            json!({
                "id": l.id.as_str(),
                "row": row,
                "index": i,
                "number": i + 1,
                "name": l.name,
                "level": l.opacity,
                "blend": serde_json::to_value(l.blend).unwrap_or(Value::Null),
                "fit": serde_json::to_value(l.transform.fit).unwrap_or(Value::Null),
                "x": l.transform.x,
                "y": l.transform.y,
                "scaleX": l.transform.scale_x,
                "scaleY": l.transform.scale_y,
                "rotation": l.transform.rotation_deg,
                "independent": l.independent,
                "screen": s.id.as_str(),
            })
        })
        .collect()
}

fn status_name(s: DeviceStatus) -> &'static str {
    match s {
        DeviceStatus::Ok => "ok",
        DeviceStatus::Missing => "missing",
        DeviceStatus::Fallback => "fallback",
        DeviceStatus::Error => "error",
    }
}

/// Outputs (VID-02/03): display outputs carry their screen mapping for the output windows.
pub fn output_rows(doc: &Document, rt: &RuntimeView) -> Vec<Value> {
    let mut display_index = 0usize;
    doc.outputs
        .outputs
        .iter()
        .map(|o| {
            let screen = doc
                .screens
                .iter()
                .find(|s| s.mappings.iter().any(|m| m.output == o.id));
            let idx = if o.kind == OutputKind::Display {
                display_index += 1;
                display_index
            } else {
                0
            };
            let status = rt
                .outputs
                .get(&o.id)
                .copied()
                .map(status_name)
                .unwrap_or(if o.enabled { "unknown" } else { "disabled" });
            json!({
                "id": o.id.as_str(),
                "name": o.name,
                "kind": if o.kind == OutputKind::Display { "display" } else { "audio" },
                "deviceId": o.device_id,
                "enabled": o.enabled,
                "displayIndex": idx,
                "status": status,
                "screen": screen.map(|s| s.name.clone()).unwrap_or_default(),
                "screenId": screen.map(|s| s.id.as_str().to_owned()).unwrap_or_default(),
            })
        })
        .collect()
}

/// Notification centre row (UI-16).
pub fn alert_row(a: &Alert, seq: u64, time: &str) -> Value {
    json!({
        "seq": seq,
        "level": format!("{:?}", a.level).to_lowercase(),
        "critical": a.level >= AlertLevel::Error,
        "code": a.code,
        "message": crate::messages::tr_ui(&a.message),
        "hint": crate::messages::tr_ui(&a.hint),
        "source": a.source,
        "time": time,
    })
}

/// Next cue to GO (standby) as `{id, number, name}`.
pub fn standby_info(doc: &Document, rt: &RuntimeView) -> Value {
    let Some(seq) = crate::cue_lists::active(doc, rt) else {
        return Value::Null;
    };
    let Some(Some(id)) = rt.standby.get(&seq.id) else {
        return Value::Null;
    };
    seq.find(id)
        .map(|c| json!({"id": c.id.as_str(), "number": c.number, "name": c.name, "kind": c.kind}))
        .unwrap_or(Value::Null)
}

/// Running/paused cues (Show mode "current"): the active list first, then cues still running
/// in other Cue Lists (they keep playing when the operator switches lists).
pub fn active_cues(doc: &Document, rt: &RuntimeView) -> Vec<Value> {
    let Some(seq) = crate::cue_lists::active(doc, rt) else {
        return Vec::new();
    };
    std::iter::once(seq)
        .chain(doc.cue_lists().filter(|s| s.id != seq.id))
        .flat_map(|s| s.all_cues())
        .filter(|c| rt.cue_state(&c.id).is_active())
        .map(|c| {
            let st = rt.cue_state(&c.id);
            json!({"id": c.id.as_str(), "number": c.number, "name": c.name, "kind": c.kind,
                   "symbol": st.symbol(), "state": state_name(st)})
        })
        .collect()
}

/// The selected cue for the Inspector (CUE-14): its fields without children, plus the
/// kind-specific params as an editable key/value list.
pub fn inspector_cue(doc: &Document, view: &ViewParams) -> Value {
    let Some(id) = &view.selected_cue else {
        return Value::Null;
    };
    // Cue List cues and Board cells / columns alike (the Board edits through the Inspector).
    let Some(c) = doc
        .sequences
        .iter()
        .filter(|s| matches!(s.kind, SequenceKind::CueList | SequenceKind::Board))
        .find_map(|s| s.find(id))
    else {
        return Value::Null;
    };
    let params: Vec<Value> = c
        .params
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    let (ty, text) = match v {
                        Value::String(s) => ("string", s.clone()),
                        Value::Number(n) => ("number", n.to_string()),
                        Value::Bool(b) => ("bool", b.to_string()),
                        Value::Null => ("null", String::new()),
                        other => ("json", other.to_string()),
                    };
                    json!({"key": k, "type": ty, "value": text})
                })
                .collect()
        })
        .unwrap_or_default();
    let ms = |t: TimeUs| t.as_micros() as f64 / 1_000_000.0;
    json!({
        "id": c.id.as_str(),
        "number": c.number,
        "name": c.name,
        "kind": c.kind,
        "notes": c.notes,
        "color": c.color.clone().unwrap_or_default(),
        "enabled": c.enabled,
        "hold": c.hold,
        "continueMode": serde_json::to_value(c.continue_mode).unwrap_or(Value::Null),
        "preWait": ms(c.timing.pre_wait_us),
        "postWait": ms(c.timing.post_wait_us),
        "duration": c.timing.duration_us.map(ms),
        "target": cue_target(doc, c),
        "params": params,
    })
}

/// Whether the project has any Cue List.
pub fn has_cue_list(doc: &Document) -> bool {
    doc.sequences
        .iter()
        .any(|s| s.kind == SequenceKind::CueList)
}

/// Millumin-style Board dashboard view (§17, BRD-01..BRD-08).
/// Returns `[{ id, name, rows, columns }]` or `[]` if no board sequence exists.
pub fn board_rows(doc: &Document, rt: &RuntimeView) -> Vec<Value> {
    let Some(board) = doc.sequences.iter().find(|s| s.kind == SequenceKind::Board) else {
        return Vec::new();
    };

    // A row is one (screen, layer) slot; cells are matched to it the way the engine resolves
    // their `screen` / `layer` params (`Document::layer_slot_of`).
    let mut slots = Vec::new();
    let mut row_defs = Vec::new();
    for (s_idx, screen) in doc.screens.iter().enumerate() {
        for (l_idx, layer) in screen.layers.iter().enumerate() {
            slots.push((s_idx, l_idx));
            row_defs.push(json!({
                "screen_id": screen.id.as_str(),
                "screen_name": screen.name,
                "screen_index": s_idx,
                "layer_index": l_idx,
                "layer_num": (l_idx + 1).to_string(),
                "layer_id": layer.id.as_str(),
                "layer_name": layer.name,
                "independent": layer.independent,
            }));
        }
    }

    let standby_id = rt.standby.get(&board.id).and_then(Option::as_ref);

    let columns: Vec<Value> = board
        .children
        .iter()
        .enumerate()
        .map(|(col_idx, col)| {
            let col_st = rt.cue_state(&col.id);
            let is_standby = standby_id == Some(&col.id);

            let mut cells = Vec::new();
            for slot in &slots {
                let effective = board.board_effective_cell_where(col_idx, |c| {
                    doc.layer_slot_of(&c.params) == Some(*slot)
                });
                let cell_json = match effective {
                    Some((cell, is_inherited)) => {
                        let st = rt.cue_state(&cell.id);
                        json!({
                            "id": cell.id.as_str(),
                            "name": cell.name,
                            "kind": cell.kind,
                            "cueState": state_name(st),
                            "symbol": st.symbol(),
                            "is_inherited": is_inherited,
                            "duration": fmt_dur(cell.timing.duration_us),
                        })
                    }
                    None => json!(null),
                };
                cells.push(cell_json);
            }

            json!({
                "id": col.id.as_str(),
                "number": col.number,
                "name": col.name,
                "cueState": state_name(col_st),
                "symbol": col_st.symbol(),
                "is_standby": is_standby,
                "enabled": col.enabled,
                "duration": fmt_dur(col.timing.duration_us),
                "cellCount": col.children.len(),
                "cells": cells,
            })
        })
        .collect();

    vec![json!({
        "id": board.id.as_str(),
        "name": board.name,
        "rows": row_defs,
        "columns": columns,
    })]
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::Cue;
    use sd_model::entities::{Asset, MediaRef, PlaylistItem, Probe};
    use sd_model::event::RuntimeEvent;
    use std::sync::Arc;

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let asset = Asset {
            id: sd_model::ids::AssetId::from_raw("a1"),
            kind: AssetKind::Audio,
            name: None,
            media_ref: MediaRef {
                path_rel: "media/intro.wav".into(),
                ..Default::default()
            },
            probe: Probe {
                duration_us: Some(TimeUs::from_millis(192_500)),
                title: Some("Intro".into()),
                ..Default::default()
            },
            tags: vec![],
            extra: Default::default(),
        };
        Arc::make_mut(&mut d.library).assets.push(asset);
        let seq = Arc::make_mut(&mut d.sequences[0]);
        let mut g = Cue::new(kinds::GROUP, "Group").with_number("2");
        g.children
            .push(Cue::new(kinds::MEMO, "Child").with_number("2.1"));
        seq.children.push(
            Cue::new(kinds::AUDIO, "Music")
                .with_number("1")
                .with_params(json!({"asset": "a1"})),
        );
        seq.children.push(g);
        let player = Arc::make_mut(&mut d.players[0]);
        player.playlists[0]
            .items
            .push(PlaylistItem::new(sd_model::ids::AssetId::from_raw("a1")));
        player.playlists[0]
            .items
            .push(PlaylistItem::new(sd_model::ids::AssetId::from_raw("gone")));
        d
    }

    #[test]
    fn cue_11_rows_have_columns_state_and_depth() {
        let d = doc();
        let mut rt = RuntimeView::default();
        let first = d.sequences[0].children[0].id.clone();
        rt.apply(&RuntimeEvent::CueState {
            cue: first.clone(),
            state: CueState::Running,
        });
        rt.apply(&RuntimeEvent::Standby {
            sequence: d.sequences[0].id.clone(),
            cue: Some(d.sequences[0].children[1].id.clone()),
        });
        let rows = cue_rows(&d, &rt, &ViewParams::default());
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["number"], "1");
        assert_eq!(rows[0]["target"], "intro.wav");
        assert_eq!(rows[0]["duration"], "3:12.5", "probed asset duration");
        assert_eq!(rows[0]["symbol"], "▶");
        assert_eq!(rows[0]["cueState"], "running");
        assert_eq!(rows[1]["standby"], true);
        assert_eq!(rows[1]["isGroup"], true);
        assert_eq!(rows[2]["depth"], 1);
        assert_eq!(rows[2]["parent"], rows[1]["id"]);
        assert_eq!(rows[2]["symbol"], "○");
        let next = standby_info(&d, &rt);
        assert_eq!(next["number"], "2");
        assert_eq!(active_cues(&d, &rt).len(), 1);
    }

    #[test]
    fn cue_12_kind_from_asset() {
        assert_eq!(cue_kind_for_asset(AssetKind::Audio), Some("audio"));
        assert_eq!(cue_kind_for_asset(AssetKind::Image), Some("media"));
        assert_eq!(cue_kind_for_asset(AssetKind::Video), Some("media"));
        assert_eq!(cue_kind_for_asset(AssetKind::Pptx), Some("document"));
        assert_eq!(cue_kind_for_asset(AssetKind::Other), None);
    }

    #[test]
    fn aud_12_13_playlist_rows_status_and_filter() {
        let d = doc();
        let rt = RuntimeView::default();
        let mut view = ViewParams::default();
        let rows = playlist_item_rows(&d, &rt, &view);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["title"], "Intro");
        assert_eq!(rows[0]["status"], "ok");
        assert_eq!(rows[1]["status"], "missing");
        view.playlist_filter = "INT".into();
        assert_eq!(playlist_item_rows(&d, &rt, &view).len(), 1);
        assert_eq!(playlist_rows(&d, &view)[0]["current"], true);
    }

    #[test]
    fn folder_from_path_and_playlist_grouping() {
        assert_eq!(folder_from_path("media/Rock/Queen/01.mp3"), "Rock/Queen");
        assert_eq!(folder_from_path("{MEDIA}/Abbey Road/02.wav"), "Abbey Road");
        assert_eq!(folder_from_path("media/loose.mp3"), "");
        assert_eq!(folder_from_path("single.flac"), "");

        let mut d = doc();
        let a2 = Asset {
            id: sd_model::ids::AssetId::from_raw("a2"),
            kind: AssetKind::Audio,
            name: None,
            media_ref: MediaRef {
                path_rel: "media/Queen/02.mp3".into(),
                ..Default::default()
            },
            probe: Probe {
                duration_us: Some(TimeUs::from_secs(120)),
                title: Some("Song 2".into()),
                ..Default::default()
            },
            tags: vec![],
            extra: Default::default(),
        };
        let a3 = Asset {
            id: sd_model::ids::AssetId::from_raw("a3"),
            kind: AssetKind::Audio,
            name: None,
            media_ref: MediaRef {
                path_rel: "media/Queen/03.mp3".into(),
                ..Default::default()
            },
            probe: Probe {
                duration_us: Some(TimeUs::from_secs(180)),
                title: Some("Song 3".into()),
                ..Default::default()
            },
            tags: vec![],
            extra: Default::default(),
        };
        Arc::make_mut(&mut d.library).assets.push(a2);
        Arc::make_mut(&mut d.library).assets.push(a3);

        let player = Arc::make_mut(&mut d.players[0]);
        player.playlists[0].items.clear();
        player.playlists[0]
            .items
            .push(PlaylistItem::new(sd_model::ids::AssetId::from_raw("a2")));
        player.playlists[0]
            .items
            .push(PlaylistItem::new(sd_model::ids::AssetId::from_raw("a3")));

        let rt = RuntimeView::default();
        let view = ViewParams::default();
        let rows = playlist_item_rows(&d, &rt, &view);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["folder"], "Queen");
        assert_eq!(rows[0]["showFolderHeader"], true);
        assert_eq!(rows[0]["folderTrackCount"], 2);
        assert_eq!(rows[0]["folderDuration"], "5:00.0");
        assert_eq!(rows[1]["folder"], "Queen");
        assert_eq!(rows[1]["showFolderHeader"], false);
    }

    #[test]
    fn library_and_buses_and_inspector() {
        let d = doc();
        let rows = asset_rows(&d, "");
        assert_eq!(rows[0]["group"], "audio");
        assert_eq!(rows[0]["info"], "3:12.5");
        assert!(asset_rows(&d, "zzz").is_empty());
        let buses = bus_rows(&d);
        assert_eq!(buses.last().map(|b| b["master"].clone()), Some(json!(true)));
        assert_eq!(buses[0]["gainLabel"], "0.0");
        let view = ViewParams {
            selected_cue: Some(d.sequences[0].children[0].id.clone()),
            ..Default::default()
        };
        let insp = inspector_cue(&d, &view);
        assert_eq!(insp["name"], "Music");
        assert_eq!(insp["params"][0]["key"], "asset");
    }

    /// BRD multi-screen: rows are (screen, layer) slots; a cell shows only on the row its
    /// `screen` / `layer` params resolve to (no screen = first screen; layer by number, numeric
    /// string or name); inheritance (BRD-04) is per slot. Board cells open in the Inspector.
    #[test]
    fn brd_board_rows_are_keyed_by_screen_and_layer() {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let mut side = sd_model::entities::Screen::new("Side", 1280, 720, 30);
        side.layers.push(sd_model::entities::Layer::new("Back"));
        side.layers.push(sd_model::entities::Layer::new("Front"));
        let side_id = side.id.as_str().to_owned();
        d.screens.push(Arc::new(side));
        let mut board = sd_model::Sequence::new("Board", SequenceKind::Board);
        let cell = |name: &str, p: Value| {
            let mut c = Cue::new(sd_model::cue::kinds::MEDIA, name).with_params(p);
            c.id = CueId::from_raw(name);
            c
        };
        let mut c1 = Cue::new(sd_model::cue::kinds::BOARD_COLUMN, "A");
        c1.children.push(cell("main1", json!({"layer": 1})));
        c1.children
            .push(cell("side1", json!({"layer": "1", "screen": "Side"})));
        c1.children
            .push(cell("front", json!({"layer": "Front", "screen": side_id})));
        let mut c2 = Cue::new(sd_model::cue::kinds::BOARD_COLUMN, "B");
        c2.children
            .push(cell("side1b", json!({"layer": 1, "screen": "Side"})));
        c2.children
            .push(cell("ghost", json!({"layer": 1, "screen": "Nope"})));
        board.children.push(c1);
        board.children.push(c2);
        d.sequences.push(Arc::new(board));

        let rows = board_rows(&d, &RuntimeView::default());
        let b = &rows[0];
        let row_keys: Vec<(String, String)> = b["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["screen_name"].as_str().unwrap().to_owned(),
                    r["layer_num"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let k = |s: &str, l: &str| (s.to_owned(), l.to_owned());
        assert_eq!(
            row_keys,
            [
                k("Main", "1"),
                k("Main", "2"),
                k("Side", "1"),
                k("Side", "2")
            ]
        );
        assert_eq!(b["rows"][2]["screen_id"], side_id.as_str());
        let cell_at = |col: usize, row: usize| b["columns"][col]["cells"][row].clone();
        // Column A: Main/1, Side/1, Side/2 (by layer name, screen by id); Main/2 empty.
        assert_eq!(cell_at(0, 0)["id"], "main1");
        assert!(cell_at(0, 1).is_null());
        assert_eq!(cell_at(0, 2)["id"], "side1");
        assert_eq!(cell_at(0, 3)["id"], "front");
        // Column B: its own Side/1; Main/1 and Side/2 inherited per (screen, layer); the cell
        // on an unknown screen shows nowhere.
        assert_eq!(cell_at(1, 0)["id"], "main1");
        assert_eq!(cell_at(1, 0)["is_inherited"], true);
        assert_eq!(cell_at(1, 2)["id"], "side1b");
        assert_eq!(cell_at(1, 2)["is_inherited"], false);
        assert_eq!(cell_at(1, 3)["id"], "front");
        assert!(cell_at(1, 1).is_null());

        let view = ViewParams {
            selected_cue: Some(CueId::from_raw("side1b")),
            ..Default::default()
        };
        assert_eq!(inspector_cue(&d, &view)["name"], "side1b");
    }

    #[test]
    fn durations_format() {
        assert_eq!(fmt_dur(None), "");
        assert_eq!(fmt_dur(Some(TimeUs::from_millis(3_000))), "0:03.0");
        assert_eq!(fmt_dur(Some(TimeUs::from_secs(3_725))), "1:02:05");
    }
}

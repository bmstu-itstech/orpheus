//! Pure application of Edit commands to a [`Document`]. Returns the changed scopes.
//! Only the touched `Arc` parts are cloned (`Arc::make_mut`).

use std::sync::Arc;

use sd_model::command::CommandPayload as C;
use sd_model::cue::{find_cue_mut, remove_cue};
use sd_model::event::DocChange;
use sd_model::ids::*;
use sd_model::{CommandError, Document};

type R = Result<Vec<DocChange>, CommandError>;

fn idx_or_end(index: Option<usize>, len: usize) -> usize {
    index.map_or(len, |i| i.min(len))
}

fn ensure_unique<T: PartialEq>(
    exists: bool,
    what: &str,
    id: &T,
    show: impl Fn(&T) -> String,
) -> Result<(), CommandError> {
    if exists {
        Err(CommandError::conflict(format!(
            "{what} `{}` already exists",
            show(id)
        )))
    } else {
        Ok(())
    }
}

fn player_mut<'a>(
    doc: &'a mut Document,
    id: &PlayerId,
) -> Result<&'a mut sd_model::entities::Player, CommandError> {
    doc.players
        .iter_mut()
        .find(|p| &p.id == id)
        .map(Arc::make_mut)
        .ok_or_else(|| CommandError::not_found("player", id.as_str()))
}

fn playlist_mut<'a>(
    p: &'a mut sd_model::entities::Player,
    id: &PlaylistId,
) -> Result<&'a mut sd_model::entities::Playlist, CommandError> {
    p.playlists
        .iter_mut()
        .find(|pl| &pl.id == id)
        .ok_or_else(|| CommandError::not_found("playlist", id.as_str()))
}

fn unlocked(pl: &sd_model::entities::Playlist) -> Result<(), CommandError> {
    if pl.locked {
        Err(CommandError::locked(&format!("playlist «{}»", pl.name)))
    } else {
        Ok(())
    }
}

fn seq_mut<'a>(
    doc: &'a mut Document,
    id: &SequenceId,
) -> Result<&'a mut sd_model::cue::Sequence, CommandError> {
    doc.sequences
        .iter_mut()
        .find(|s| &s.id == id)
        .map(Arc::make_mut)
        .ok_or_else(|| CommandError::not_found("sequence", id.as_str()))
}

fn replace_by_id<T, K: PartialEq>(
    items: &mut [T],
    key: impl Fn(&T) -> &K,
    new: T,
    what: &str,
    show: impl Fn(&K) -> String,
) -> Result<(), CommandError> {
    let k = key(&new);
    let pos = items
        .iter()
        .position(|x| key(x) == k)
        .ok_or_else(|| CommandError::not_found(what, &show(k)))?;
    items[pos] = new;
    Ok(())
}

fn remove_by_id<T, K: PartialEq>(
    items: &mut Vec<T>,
    key: impl Fn(&T) -> &K,
    id: &K,
    what: &str,
    show: impl Fn(&K) -> String,
) -> Result<T, CommandError> {
    let pos = items
        .iter()
        .position(|x| key(x) == id)
        .ok_or_else(|| CommandError::not_found(what, &show(id)))?;
    Ok(items.remove(pos))
}

/// Applies one Edit command. Non-edit payloads return `InvalidArgument`.
pub fn apply_edit(doc: &mut Document, cmd: &C) -> R {
    let s = |id: &dyn std::fmt::Display| id.to_string();
    match cmd {
        C::ProjectRename { name } => {
            if name.trim().is_empty() {
                return Err(CommandError::invalid("project name must not be empty"));
            }
            Arc::make_mut(&mut doc.project).name = name.clone();
            Ok(vec![DocChange::Project])
        }
        C::ProjectSettingsSet { settings } => {
            Arc::make_mut(&mut doc.project).settings = settings.clone();
            Ok(vec![DocChange::Project])
        }
        C::Batch { commands, .. } => {
            // Bulk media import. Check IDs with one index rather than scanning the
            // library and the accumulated change list once for every track.
            if commands.len() > 1 && commands.iter().all(|c| matches!(c, C::AssetAdd { .. })) {
                let mut ids: std::collections::HashSet<_> =
                    doc.library.assets.iter().map(|a| &a.id).collect();
                for c in commands {
                    if let C::AssetAdd { asset } = c
                        && !ids.insert(&asset.id)
                    {
                        return Err(CommandError::conflict(format!(
                            "asset `{}` already exists",
                            asset.id
                        )));
                    }
                }
                let lib = Arc::make_mut(&mut doc.library);
                lib.assets.reserve(commands.len());
                for c in commands {
                    if let C::AssetAdd { asset } = c {
                        lib.assets.push(asset.clone());
                    }
                }
                return Ok(vec![DocChange::Library(None)]);
            }
            let mut all = Vec::new();
            for c in commands {
                for ch in apply_edit(doc, c)? {
                    if !all.contains(&ch) {
                        all.push(ch);
                    }
                }
            }
            Ok(all)
        }

        // ── library
        C::AssetAdd { asset } => {
            ensure_unique(
                doc.library.get(&asset.id).is_some(),
                "asset",
                &asset.id,
                |i| s(i),
            )?;
            Arc::make_mut(&mut doc.library).assets.push(asset.clone());
            Ok(vec![DocChange::Library(Some(asset.id.clone()))])
        }
        C::AssetUpdate { asset } => {
            let lib = Arc::make_mut(&mut doc.library);
            replace_by_id(&mut lib.assets, |a| &a.id, asset.clone(), "asset", |i| s(i))?;
            Ok(vec![DocChange::Library(Some(asset.id.clone()))])
        }
        C::AssetRemove { id } => {
            let lib = Arc::make_mut(&mut doc.library);
            remove_by_id(&mut lib.assets, |a| &a.id, id, "asset", |i| s(i))?;
            Ok(vec![DocChange::Library(Some(id.clone()))])
        }

        // ── buses
        C::BusAdd { bus } => {
            if bus
                .name
                .eq_ignore_ascii_case(sd_model::entities::Buses::PRESENTATION)
            {
                return Err(CommandError::invalid(
                    "the presentation strip already exists",
                ));
            }
            ensure_unique(
                doc.buses.buses.iter().any(|b| b.id == bus.id),
                "bus",
                &bus.id,
                |i| s(i),
            )?;
            if bus.parent.is_none() {
                return Err(CommandError::invalid(
                    "only one Master bus is allowed; set `parent`",
                ));
            }
            Arc::make_mut(&mut doc.buses).buses.push(bus.clone());
            Ok(vec![DocChange::Buses])
        }
        C::BusUpdate { bus } => {
            let b = Arc::make_mut(&mut doc.buses);
            if let Some(old) = b.buses.iter().find(|x| x.id == bus.id) {
                let reserved = sd_model::entities::Buses::PRESENTATION;
                if old.name.eq_ignore_ascii_case(reserved)
                    != bus.name.eq_ignore_ascii_case(reserved)
                    || (old.name.eq_ignore_ascii_case(reserved) && bus.parent != old.parent)
                {
                    return Err(CommandError::invalid(
                        "the presentation strip has a reserved name and route",
                    ));
                }
            }
            replace_by_id(&mut b.buses, |x| &x.id, bus.clone(), "bus", |i| s(i))?;
            Ok(vec![DocChange::Buses])
        }
        C::BusRemove { id } => {
            if doc.buses.buses.iter().any(|b| {
                &b.id == id
                    && b.name
                        .eq_ignore_ascii_case(sd_model::entities::Buses::PRESENTATION)
            }) {
                return Err(CommandError::invalid(
                    "the presentation strip cannot be removed",
                ));
            }
            if doc
                .buses
                .buses
                .iter()
                .any(|b| &b.id == id && b.parent.is_none())
            {
                return Err(CommandError::invalid("the Master bus cannot be removed"));
            }
            // Removing a bus something still routes to would leave a project that fails
            // validation and a player / bus that cannot play.
            if let Some(bus) = doc.buses.buses.iter().find(|b| &b.id == id) {
                let routes_here =
                    |key: &str| key == id.as_str() || key.eq_ignore_ascii_case(&bus.name);
                let mut users: Vec<String> = doc
                    .buses
                    .buses
                    .iter()
                    .filter(|b| b.parent.as_ref() == Some(id))
                    .map(|b| format!("bus «{}»", b.name))
                    .collect();
                users.extend(
                    doc.players
                        .iter()
                        .filter(|p| routes_here(&p.bus))
                        .map(|p| format!("player «{}»", p.name)),
                );
                users.extend(
                    doc.sequences
                        .iter()
                        .flat_map(|s| s.all_cues())
                        .filter(|c| {
                            c.params
                                .get("bus")
                                .and_then(|v| v.as_str())
                                .is_some_and(routes_here)
                        })
                        .map(|c| format!("cue {} «{}»", c.number, c.name)),
                );
                if !users.is_empty() {
                    return Err(CommandError::new(
                        sd_model::ErrorCode::Conflict,
                        format!("bus «{}» is in use by {}", bus.name, users.join(", ")),
                        "Route them to another bus first.",
                    ));
                }
            }
            let b = Arc::make_mut(&mut doc.buses);
            remove_by_id(&mut b.buses, |x| &x.id, id, "bus", |i| s(i))?;
            Ok(vec![DocChange::Buses])
        }

        // ── players
        C::PlayerAdd { player } => {
            ensure_unique(
                doc.player_by_id(&player.id).is_some(),
                "player",
                &player.id,
                |i| s(i),
            )?;
            doc.players.push(Arc::new(player.clone()));
            Ok(vec![DocChange::Players])
        }
        C::PlayerUpdate { player } => {
            let p = player_mut(doc, &player.id)?;
            *p = player.clone();
            Ok(vec![DocChange::Player(player.id.clone())])
        }
        C::PlayerRemove { id } => {
            remove_by_id(&mut doc.players, |p| &p.id, id, "player", |i| s(i))?;
            Ok(vec![DocChange::Players])
        }
        C::PlaylistAdd {
            player,
            playlist,
            index,
        } => {
            let p = player_mut(doc, player)?;
            ensure_unique(
                p.playlists.iter().any(|x| x.id == playlist.id),
                "playlist",
                &playlist.id,
                |i| s(i),
            )?;
            let at = idx_or_end(*index, p.playlists.len());
            p.playlists.insert(at, playlist.clone());
            if p.active_playlist.is_none() {
                p.active_playlist = Some(playlist.id.clone());
            }
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistUpdate { player, playlist } => {
            let p = player_mut(doc, player)?;
            let pl = playlist_mut(p, &playlist.id)?;
            // Toggling the lock itself is allowed even when locked.
            let items = std::mem::take(&mut pl.items);
            *pl = playlist.clone();
            pl.items = items;
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistMove { player, id, before } => {
            let p = player_mut(doc, player)?;
            let locate = |key: &PlaylistId| {
                p.playlists
                    .iter()
                    .position(|pl| &pl.id == key)
                    .ok_or_else(|| CommandError::not_found("playlist", key.as_str()))
            };
            let from = locate(id)?;
            let gap = before
                .as_ref()
                .map(locate)
                .transpose()?
                .unwrap_or(p.playlists.len());
            let to = gap - usize::from(from < gap);
            if from != to {
                let playlist = p.playlists.remove(from);
                p.playlists.insert(to, playlist);
            }
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistRemove { player, id } => {
            let p = player_mut(doc, player)?;
            let removed = remove_by_id(&mut p.playlists, |x| &x.id, id, "playlist", |i| s(i))?;
            if removed.locked {
                p.playlists.push(removed);
                return Err(CommandError::locked("playlist"));
            }
            if p.active_playlist.as_ref() == Some(id) {
                p.active_playlist = p.playlists.first().map(|x| x.id.clone());
            }
            let gone: Vec<_> = removed.items.iter().map(|i| i.id.clone()).collect();
            p.queue.retain(|q| !gone.contains(q));
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistItemsInsert {
            player,
            playlist,
            index,
            items,
        } => {
            let p = player_mut(doc, player)?;
            let pl = playlist_mut(p, playlist)?;
            unlocked(pl)?;
            let at = idx_or_end(*index, pl.items.len());
            // Copies next to the source compare equal for both display/sort keys.
            if !items.is_empty()
                && !pl
                    .items
                    .get(..at)
                    .and_then(|prefix| prefix.last())
                    .is_some_and(|prev| items.iter().all(|it| it.asset == prev.asset))
            {
                pl.sort_mode = None;
            }
            for (k, it) in items.iter().enumerate() {
                pl.items.insert(at + k, it.clone());
            }
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistItemsRemove {
            player,
            playlist,
            ids,
        } => {
            let p = player_mut(doc, player)?;
            let pl = playlist_mut(p, playlist)?;
            unlocked(pl)?;
            let before = pl.items.len();
            pl.items.retain(|i| !ids.contains(&i.id));
            if pl.items.len() == before {
                return Err(CommandError::not_found(
                    "playlist item",
                    &ids.iter()
                        .map(|i| i.to_string())
                        .collect::<Vec<_>>()
                        .join(","),
                ));
            }
            p.queue.retain(|q| !ids.contains(q));
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistItemsMove {
            sort_mode,
            player,
            ids,
            to_playlist,
            index,
        } => {
            let p = player_mut(doc, player)?;
            // Sorting submits a permutation of this playlist. Apply it in one pass
            // instead of searching and shifting the remaining rows for each item.
            if sort_mode.is_some() && *index == Some(0) {
                let target = playlist_mut(p, to_playlist)?;
                unlocked(target)?;
                let wanted: std::collections::HashSet<_> = ids.iter().collect();
                if ids.len() != target.items.len()
                    || wanted.len() != ids.len()
                    || !target.items.iter().all(|i| wanted.contains(&i.id))
                {
                    return Err(CommandError::invalid("playlist changed while sorting"));
                }
                let mut items: std::collections::HashMap<_, _> =
                    target.items.drain(..).map(|i| (i.id.clone(), i)).collect();
                target
                    .items
                    .extend(ids.iter().filter_map(|id| items.remove(id)));
                target.sort_mode = sort_mode.clone();
                return Ok(vec![DocChange::Player(player.clone())]);
            }
            if p.playlists.iter().any(|pl| {
                pl.locked && (pl.id == *to_playlist || pl.items.iter().any(|i| ids.contains(&i.id)))
            }) {
                return Err(CommandError::locked("playlist"));
            }
            playlist_mut(p, to_playlist)?;
            // Collect in the requested order, remembering positions in the target playlist so
            // that the insertion index refers to the list *after* removal.
            let mut moving = Vec::new();
            let mut target_index = index.unwrap_or(usize::MAX);
            for id in ids {
                for pl in p.playlists.iter_mut() {
                    if let Some(pos) = pl.items.iter().position(|i| &i.id == id) {
                        if pl.id == *to_playlist && pos < target_index {
                            target_index = target_index.saturating_sub(1);
                        }
                        moving.push(pl.items.remove(pos));
                        break;
                    }
                }
            }
            if moving.len() != ids.len() {
                return Err(CommandError::not_found("playlist item", "…"));
            }
            let target = playlist_mut(p, to_playlist)?;
            target.sort_mode = sort_mode.clone();
            let at = target_index.min(target.items.len());
            for (k, it) in moving.into_iter().enumerate() {
                target.items.insert(at + k, it);
            }
            Ok(vec![DocChange::Player(player.clone())])
        }
        C::PlaylistItemUpdate {
            player,
            playlist,
            item,
        } => {
            let p = player_mut(doc, player)?;
            let pl = playlist_mut(p, playlist)?;
            unlocked(pl)?;
            replace_by_id(
                &mut pl.items,
                |i| &i.id,
                item.clone(),
                "playlist item",
                |i| s(i),
            )?;
            Ok(vec![DocChange::Player(player.clone())])
        }

        // ── outputs / screens
        C::OutputAdd { output } => {
            ensure_unique(
                doc.outputs.outputs.iter().any(|o| o.id == output.id),
                "output",
                &output.id,
                |i| s(i),
            )?;
            Arc::make_mut(&mut doc.outputs).outputs.push(output.clone());
            Ok(vec![DocChange::Outputs])
        }
        C::OutputUpdate { output } => {
            let o = Arc::make_mut(&mut doc.outputs);
            replace_by_id(
                &mut o.outputs,
                |x| &x.id,
                output.clone(),
                "output",
                |i| s(i),
            )?;
            Ok(vec![DocChange::Outputs])
        }
        C::OutputRemove { id } => {
            let o = Arc::make_mut(&mut doc.outputs);
            remove_by_id(&mut o.outputs, |x| &x.id, id, "output", |i| s(i))?;
            Ok(vec![DocChange::Outputs])
        }
        C::ScreenAdd { screen } => {
            ensure_unique(
                doc.screens.iter().any(|x| x.id == screen.id),
                "screen",
                &screen.id,
                |i| s(i),
            )?;
            if screen.width == 0 || screen.height == 0 {
                return Err(CommandError::invalid("screen resolution must be positive"));
            }
            doc.screens.push(Arc::new(screen.clone()));
            Ok(vec![DocChange::Screens])
        }
        C::ScreenUpdate { screen } => {
            let pos = doc
                .screens
                .iter()
                .position(|x| x.id == screen.id)
                .ok_or_else(|| CommandError::not_found("screen", screen.id.as_str()))?;
            doc.screens[pos] = Arc::new(screen.clone());
            Ok(vec![DocChange::Screen(screen.id.clone())])
        }
        C::ScreenRemove { id } => {
            remove_by_id(&mut doc.screens, |x| &x.id, id, "screen", |i| s(i))?;
            Ok(vec![DocChange::Screens])
        }

        // ── sequences / cues
        C::SequenceAdd { sequence } => {
            ensure_unique(
                doc.sequence(&sequence.id).is_some(),
                "sequence",
                &sequence.id,
                |i| s(i),
            )?;
            doc.sequences.push(Arc::new(sequence.clone()));
            Ok(vec![DocChange::Sequences])
        }
        C::SequenceRename { id, name } => {
            seq_mut(doc, id)?.name = name.clone();
            Ok(vec![DocChange::Sequence(id.clone())])
        }
        C::SequenceRemove { id } => {
            remove_by_id(&mut doc.sequences, |x| &x.id, id, "sequence", |i| s(i))?;
            Ok(vec![DocChange::Sequences])
        }
        C::SequenceMove { id, index } => {
            let from = doc
                .sequences
                .iter()
                .position(|x| &x.id == id)
                .ok_or_else(|| CommandError::not_found("sequence", id.as_str()))?;
            let seq = doc.sequences.remove(from);
            let to = (*index).min(doc.sequences.len());
            doc.sequences.insert(to, seq);
            Ok(vec![DocChange::Sequences])
        }
        C::CueInsert {
            sequence,
            parent,
            index,
            cue,
        } => {
            let seq = seq_mut(doc, sequence)?;
            if seq.find(&cue.id).is_some() {
                return Err(CommandError::conflict(format!(
                    "cue `{}` already exists",
                    cue.id
                )));
            }
            let list = match parent {
                None => &mut seq.children,
                Some(pid) => {
                    &mut find_cue_mut(&mut seq.children, pid)
                        .ok_or_else(|| CommandError::not_found("cue", pid.as_str()))?
                        .children
                }
            };
            let at = idx_or_end(*index, list.len());
            list.insert(at, cue.clone());
            Ok(vec![DocChange::Sequence(sequence.clone())])
        }
        C::CueUpdate { sequence, cue } => {
            let seq = seq_mut(doc, sequence)?;
            let target = find_cue_mut(&mut seq.children, &cue.id)
                .ok_or_else(|| CommandError::not_found("cue", cue.id.as_str()))?;
            let children = std::mem::take(&mut target.children);
            *target = cue.clone();
            target.children = children;
            Ok(vec![DocChange::Sequence(sequence.clone())])
        }
        C::CueRemove { sequence, id } => {
            let seq = seq_mut(doc, sequence)?;
            remove_cue(&mut seq.children, id)
                .ok_or_else(|| CommandError::not_found("cue", id.as_str()))?;
            Ok(vec![DocChange::Sequence(sequence.clone())])
        }
        C::CueMove {
            sequence,
            id,
            parent,
            index,
        } => {
            let seq = seq_mut(doc, sequence)?;
            if let Some(pid) = parent {
                if pid == id
                    || seq
                        .find(id)
                        .is_some_and(|c| c.walk().iter().any(|d| &d.id == pid))
                {
                    return Err(CommandError::invalid("a cue cannot be moved into itself"));
                }
            }
            let (_, _, cue) = remove_cue(&mut seq.children, id)
                .ok_or_else(|| CommandError::not_found("cue", id.as_str()))?;
            let list = match parent {
                None => &mut seq.children,
                Some(pid) => {
                    &mut find_cue_mut(&mut seq.children, pid)
                        .ok_or_else(|| CommandError::not_found("cue", pid.as_str()))?
                        .children
                }
            };
            let at = (*index).min(list.len());
            list.insert(at, cue);
            Ok(vec![DocChange::Sequence(sequence.clone())])
        }

        // ── mappings / plugins
        C::MappingAdd { mapping } => {
            let m = Arc::make_mut(&mut doc.mappings);
            ensure_unique(
                m.mappings.iter().any(|x| x.id == mapping.id),
                "mapping",
                &mapping.id,
                |i| s(i),
            )?;
            m.mappings.push(mapping.clone());
            Ok(vec![DocChange::Mappings])
        }
        C::MappingRemove { id } => {
            let m = Arc::make_mut(&mut doc.mappings);
            remove_by_id(&mut m.mappings, |x| &x.id, id, "mapping", |i| s(i))?;
            Ok(vec![DocChange::Mappings])
        }
        C::MappingUpdate { mapping } => {
            let m = Arc::make_mut(&mut doc.mappings);
            replace_by_id(
                &mut m.mappings,
                |x| &x.id,
                mapping.clone(),
                "mapping",
                |i| s(i),
            )?;
            Ok(vec![DocChange::Mappings])
        }
        C::PluginSet { plugin } => {
            let p = Arc::make_mut(&mut doc.project);
            match p.plugins.iter_mut().find(|x| x.id == plugin.id) {
                Some(existing) => *existing = plugin.clone(),
                None => p.plugins.push(plugin.clone()),
            }
            Ok(vec![DocChange::Plugins])
        }
        C::PluginRemove { id } => {
            let p = Arc::make_mut(&mut doc.project);
            remove_by_id(&mut p.plugins, |x| &x.id, id, "plugin", |i| i.clone())?;
            doc.plugin_settings.remove(id);
            Ok(vec![DocChange::Plugins])
        }
        C::PluginSettingsSet { id, value } => {
            doc.plugin_settings.insert(id.clone(), value.clone());
            Ok(vec![DocChange::Plugins])
        }
        C::TimelineEdit(e) => crate::timeline_edit::apply(doc, e),
        other => Err(CommandError::invalid(format!(
            "`{}` is not an edit command",
            other.kind()
        ))),
    }
}

#[cfg(test)]
mod bus_remove_tests {
    use super::*;
    use sd_model::entities::Bus;

    #[test]
    fn bus_remove_refuses_a_bus_players_or_buses_route_to() {
        let mut doc = Document::new_default("T", "2026-01-01T00:00:00Z", "0.1.0");
        let player_bus = doc.players[0].bus.clone();
        let used = doc.buses.by_name_or_id(&player_bus).unwrap().id.clone();
        let err = apply_edit(&mut doc, &C::BusRemove { id: used.clone() }).unwrap_err();
        assert!(err.message.contains("in use"), "{}", err.message);
        assert!(doc.buses.buses.iter().any(|b| b.id == used));

        let master = doc.buses.master().unwrap().id.clone();
        let group = Bus::new("Group", Some(master));
        let group_id = group.id.clone();
        apply_edit(&mut doc, &C::BusAdd { bus: group }).unwrap();
        let child = Bus::new("Child", Some(group_id.clone()));
        let child_id = child.id.clone();
        apply_edit(&mut doc, &C::BusAdd { bus: child }).unwrap();
        assert!(
            apply_edit(
                &mut doc,
                &C::BusRemove {
                    id: group_id.clone()
                }
            )
            .is_err()
        );
        apply_edit(&mut doc, &C::BusRemove { id: child_id }).unwrap();
        // A cue playing into the bus blocks the removal too.
        let mut cue = sd_model::cue::Cue::new("audio", "Jingle");
        cue.params = serde_json::json!({"asset": "a", "bus": "group"});
        Arc::make_mut(&mut doc.sequences[0]).children.push(cue);
        let err = apply_edit(
            &mut doc,
            &C::BusRemove {
                id: group_id.clone(),
            },
        )
        .unwrap_err();
        assert!(err.message.contains("Jingle"), "{}", err.message);
        Arc::make_mut(&mut doc.sequences[0]).children.clear();
        apply_edit(&mut doc, &C::BusRemove { id: group_id }).unwrap();
    }
}

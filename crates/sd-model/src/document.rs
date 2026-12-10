//! The in-memory project document. Parts are `Arc`-shared so that undo snapshots and query
//! snapshots (ARC-13) only copy what an edit actually touched.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::cue::Sequence;
use crate::entities::*;
use crate::ids::*;
use crate::timeline::{Timeline, TimelineId};

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub project: Arc<Project>,
    pub library: Arc<Library>,
    pub buses: Arc<Buses>,
    pub players: Vec<Arc<Player>>,
    pub outputs: Arc<Outputs>,
    pub screens: Vec<Arc<Screen>>,
    pub sequences: Vec<Arc<Sequence>>,
    /// TL-01: timelines, `timelines/<stem>.json`.
    pub timelines: Vec<Arc<Timeline>>,
    pub mappings: Arc<Mappings>,
    /// PLG-15: per-project plugin settings, `plugins/<id>.json`.
    pub plugin_settings: BTreeMap<String, serde_json::Value>,
}

impl Document {
    /// An empty project with the recommended defaults: buses Music/Speech/SFX → Master, one
    /// player with one playlist, a 1080p30 screen and an empty Cue List.
    pub fn new_default(name: &str, created: &str, app_version: &str) -> Self {
        let buses = Buses::default_set();
        let mut player = Player::new("Main", "Music");
        let pl = Playlist::new("Playlist 1");
        player.active_playlist = Some(pl.id.clone());
        player.playlists.push(pl);
        let mut screen = Screen::new("Main", 1920, 1080, 30);
        screen.layers.push(Layer::new("Layer 1"));
        screen.layers.push(Layer::new("Layer 2"));
        Self {
            project: Arc::new(Project::new(name, created, app_version)),
            library: Arc::new(Library::default()),
            buses: Arc::new(buses),
            players: vec![Arc::new(player)],
            outputs: Arc::new(Outputs::default()),
            screens: vec![Arc::new(screen)],
            sequences: vec![Arc::new(Sequence::new(
                "Main",
                crate::cue::SequenceKind::CueList,
            ))],
            timelines: Vec::new(),
            mappings: Arc::new(Mappings::default()),
            plugin_settings: BTreeMap::new(),
        }
    }

    pub fn player(&self, key: &str) -> Option<&Arc<Player>> {
        self.players
            .iter()
            .find(|p| p.id.as_str() == key || p.name == key || slug(&p.name) == key)
    }
    pub fn player_by_id(&self, id: &PlayerId) -> Option<&Arc<Player>> {
        self.players.iter().find(|p| &p.id == id)
    }
    pub fn screen(&self, key: &str) -> Option<&Arc<Screen>> {
        self.screens
            .iter()
            .find(|s| s.id.as_str() == key || s.name == key || slug(&s.name) == key)
    }
    /// Where a cue's `screen` / `layer` params point, resolved the way the engine does
    /// (`resolve_slot`): `(screen index, 0-based layer index)`. A missing / non-string `screen`
    /// means the first screen; `layer` is a 1-based number, or a layer name / id, or a numeric
    /// string. `None` when the screen is unknown or `layer` is missing / unresolvable.
    pub fn layer_slot_of(&self, params: &serde_json::Value) -> Option<(usize, usize)> {
        let s_idx = match params.get("screen").and_then(|v| v.as_str()) {
            Some(k) => self
                .screens
                .iter()
                .position(|s| s.id.as_str() == k || s.name == k || slug(&s.name) == k)?,
            None if self.screens.is_empty() => return None,
            None => 0,
        };
        let l = params.get("layer")?;
        let l_idx = match (l.as_u64(), l.as_str()) {
            (Some(n), _) => (n as usize).saturating_sub(1),
            (None, Some(name)) => {
                match self.screens[s_idx]
                    .layers
                    .iter()
                    .position(|l| l.name == name || l.id.as_str() == name)
                {
                    Some(i) => i,
                    None => name.trim().parse::<usize>().ok().filter(|n| *n >= 1)? - 1,
                }
            }
            _ => return None,
        };
        Some((s_idx, l_idx))
    }
    pub fn sequence(&self, id: &SequenceId) -> Option<&Arc<Sequence>> {
        self.sequences.iter().find(|s| &s.id == id)
    }
    /// First Cue List — the default target of GO.
    pub fn main_cue_list(&self) -> Option<&Arc<Sequence>> {
        self.sequences
            .iter()
            .find(|s| s.kind == crate::cue::SequenceKind::CueList)
    }
    /// All Cue Lists in project order.
    pub fn cue_lists(&self) -> impl Iterator<Item = &Arc<Sequence>> {
        self.sequences
            .iter()
            .filter(|s| s.kind == crate::cue::SequenceKind::CueList)
    }
    /// The Cue List `id` if it exists, else the first Cue List.
    pub fn cue_list_or_main(&self, id: Option<&SequenceId>) -> Option<&Arc<Sequence>> {
        id.and_then(|id| self.cue_lists().find(|s| &s.id == id))
            .or_else(|| self.main_cue_list())
    }
    /// Timeline by id, name or slug of the name.
    pub fn timeline(&self, key: &str) -> Option<&Arc<Timeline>> {
        self.timelines
            .iter()
            .find(|t| t.id.as_str() == key)
            .or_else(|| {
                self.timelines
                    .iter()
                    .find(|t| t.name == key || slug(&t.name) == key)
            })
    }
    pub fn timeline_by_id(&self, id: &TimelineId) -> Option<&Arc<Timeline>> {
        self.timelines.iter().find(|t| &t.id == id)
    }
    pub fn asset(&self, id: &AssetId) -> Option<&Asset> {
        self.library.get(id)
    }
}

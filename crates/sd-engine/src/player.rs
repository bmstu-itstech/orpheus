//! AIMP-like player logic (§11.3–11.5): playlists, queue, modes, crossfade / gapless, gaps,
//! stop-after, end-of-playlist actions. Drives voices through the `AudioEngine` trait.

use std::collections::{HashMap, VecDeque};

use sd_core::engines::{AudioEngine, Ramp, VoiceId, VoiceSpec};
use sd_model::entities::{
    Curve, EndAction, Player, Playlist, PlaylistItem, PlaylistMode, SwitchMode,
};
use sd_model::event::RuntimeEvent;
use sd_model::ids::{BusId, CueId, PlayerId, PlaylistId, PlaylistItemId};
use sd_model::{CommandError, Document, Event, TimeUs};

use crate::MediaResolver;
use crate::shuffle::{Rng, ShuffleBag};

/// Start scheduling the next gapless track this long before the current one ends.
const GAPLESS_LOOKAHEAD: TimeUs = TimeUs::from_millis(300);
/// Restart the current track instead of going back if played longer than this.
const PREV_RESTART_THRESHOLD: TimeUs = TimeUs::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone)]
struct Track {
    playlist: PlaylistId,
    item: PlaylistItemId,
    voice: VoiceId,
    /// Next track scheduled/started already?
    successor_started: bool,
}

/// Something the runner must do on behalf of the player.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerOutcome {
    StartCue(CueId),
}

#[allow(missing_debug_implementations)]
pub struct PlayerCtx<'a> {
    pub doc: &'a Document,
    pub audio: &'a mut dyn AudioEngine,
    pub resolver: &'a dyn MediaResolver,
    pub events: &'a mut Vec<Event>,
}

#[derive(Debug)]
pub struct PlayerController {
    pub id: PlayerId,
    state: PlayState,
    current: Option<Track>,
    /// Track that has been scheduled gaplessly / is fading in.
    upcoming: Option<Track>,
    /// Voices fading out — their `VoiceFinished` is ignored.
    outgoing: Vec<VoiceId>,
    queue: VecDeque<PlaylistItemId>,
    bags: HashMap<PlaylistId, ShuffleBag<PlaylistItemId>>,
    history: Vec<(PlaylistId, PlaylistItemId)>,
    mode_override: HashMap<PlaylistId, PlaylistMode>,
    stop_after_current: bool,
    active_playlist: Option<PlaylistId>,
    standby: Option<(PlaylistId, PlaylistItemId)>,
}

impl PlayerController {
    pub fn new(player: &Player) -> Self {
        Self {
            id: player.id.clone(),
            state: PlayState::Stopped,
            current: None,
            upcoming: None,
            outgoing: Vec::new(),
            queue: player.queue.iter().cloned().collect(),
            bags: HashMap::new(),
            history: Vec::new(),
            mode_override: HashMap::new(),
            stop_after_current: false,
            active_playlist: player
                .active_playlist
                .clone()
                .or_else(|| player.playlists.first().map(|p| p.id.clone())),
            standby: None,
        }
    }

    pub fn state(&self) -> PlayState {
        self.state
    }
    pub fn current_item(&self) -> Option<&PlaylistItemId> {
        self.current.as_ref().map(|t| &t.item)
    }
    pub fn standby_item(&self) -> Option<&PlaylistItemId> {
        self.standby.as_ref().map(|(_, i)| i)
    }
    pub fn current_voice(&self) -> Option<VoiceId> {
        self.current.as_ref().map(|t| t.voice)
    }
    pub fn queue(&self) -> Vec<PlaylistItemId> {
        self.queue.iter().cloned().collect()
    }
    pub fn active_playlist(&self) -> Option<&PlaylistId> {
        self.active_playlist.as_ref()
    }

    fn player<'d>(&self, doc: &'d Document) -> Result<&'d Player, CommandError> {
        doc.player_by_id(&self.id)
            .map(|p| &**p)
            .ok_or_else(|| CommandError::not_found("player", self.id.as_str()))
    }

    fn mode(&self, pl: &Playlist) -> PlaylistMode {
        self.mode_override.get(&pl.id).copied().unwrap_or(pl.mode)
    }

    fn bus(&self, doc: &Document, player: &Player) -> Result<BusId, CommandError> {
        doc.buses
            .by_name_or_id(&player.bus)
            .or_else(|| doc.buses.master())
            .map(|b| b.id.clone())
            .ok_or_else(|| CommandError::not_found("bus", &player.bus))
    }

    fn spec(
        &self,
        ctx: &PlayerCtx<'_>,
        pl: &Playlist,
        item: &PlaylistItem,
    ) -> Result<VoiceSpec, CommandError> {
        let player = self.player(ctx.doc)?;
        let asset = ctx
            .doc
            .asset(&item.asset)
            .ok_or_else(|| CommandError::not_found("asset", item.asset.as_str()))?;
        let path = ctx.resolver.resolve(asset).ok_or_else(|| {
            CommandError::new(
                sd_model::ErrorCode::NotFound,
                format!("media file for «{}» is missing", asset.display_name()),
                "Use Relink media to locate the file.",
            )
        })?;
        let mut spec = VoiceSpec::new(path, self.bus(ctx.doc, player)?);
        spec.gain_db = item.gain_db;
        spec.start = item.start_us;
        spec.end = item.end_us;
        let fin = item
            .fade_in_us
            .or(pl.fade_in_us)
            .unwrap_or(player.settings.fade_in_us);
        let fout = item
            .fade_out_us
            .or(pl.fade_out_us)
            .unwrap_or(player.settings.fade_out_us);
        spec.fade_in = Ramp::new(fin, Curve::SCurve);
        spec.fade_out = Ramp::new(fout, Curve::SCurve);
        Ok(spec)
    }

    fn lookup<'d>(
        &self,
        doc: &'d Document,
        item: &PlaylistItemId,
    ) -> Option<(&'d Playlist, &'d PlaylistItem)> {
        doc.player_by_id(&self.id)?.find_item(item)
    }

    fn emit_track(&self, ctx: &mut PlayerCtx<'_>) {
        let (pl, item) = if let Some(t) = &self.current {
            (Some(t.playlist.clone()), Some(t.item.clone()))
        } else if let Some((p, i)) = &self.standby {
            (Some(p.clone()), Some(i.clone()))
        } else {
            (None, None)
        };
        ctx.events
            .push(Event::RuntimeChanged(RuntimeEvent::PlayerTrack {
                player: self.id.clone(),
                playlist: pl,
                item,
                playing: self.state == PlayState::Playing,
            }));
    }

    fn emit_queue(&self, ctx: &mut PlayerCtx<'_>) {
        ctx.events
            .push(Event::RuntimeChanged(RuntimeEvent::PlayerQueue {
                player: self.id.clone(),
                queue: self.queue(),
            }));
    }

    /// Start a track (optionally at a scheduled clock time) with a fade-in override.
    fn start_track(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        playlist: &PlaylistId,
        item: &PlaylistItemId,
        at: Option<TimeUs>,
        fade_in: Option<Ramp>,
    ) -> Result<Track, CommandError> {
        let (pl, it) = self
            .lookup(ctx.doc, item)
            .ok_or_else(|| CommandError::not_found("playlist item", item.as_str()))?;
        let mut spec = self.spec(ctx, pl, it)?;
        spec.at = at;
        if let Some(f) = fade_in {
            spec.fade_in = f;
        }
        let voice = ctx
            .audio
            .start(spec)
            .map_err(|e| CommandError::invalid(e.to_string()))?;
        self.active_playlist = Some(playlist.clone());
        let track = Track {
            playlist: pl.id.clone(),
            item: it.id.clone(),
            voice,
            successor_started: false,
        };
        self.preload_next(ctx, &track);
        Ok(track)
    }

    /// Preload the likely next track (P-5).
    fn preload_next(&mut self, ctx: &mut PlayerCtx<'_>, after: &Track) {
        if let Some((pl_id, it_id)) = self.peek_next(ctx.doc, after) {
            if let Some((pl, it)) = self.lookup(ctx.doc, &it_id) {
                if pl.id == pl_id {
                    if let Ok(spec) = self.spec(ctx, pl, it) {
                        let _ = ctx.audio.preload(&spec);
                    }
                }
            }
        }
    }

    /// Next item without consuming the queue / shuffle state (best effort for preloading).
    fn peek_next(&self, doc: &Document, after: &Track) -> Option<(PlaylistId, PlaylistItemId)> {
        if let Some(q) = self.queue.front() {
            let (pl, _) = self.lookup(doc, q)?;
            return Some((pl.id.clone(), q.clone()));
        }
        let (pl, _) = self.lookup(doc, &after.item)?;
        match self.mode(pl) {
            PlaylistMode::RepeatOne => Some((pl.id.clone(), after.item.clone())),
            PlaylistMode::Shuffle => None,
            PlaylistMode::Sequential | PlaylistMode::RepeatAll => {
                let idx = pl.items.iter().position(|i| i.id == after.item)?;
                let next = pl.items.get(idx + 1).or_else(|| {
                    (self.mode(pl) == PlaylistMode::RepeatAll)
                        .then(|| pl.items.first())
                        .flatten()
                })?;
                Some((pl.id.clone(), next.id.clone()))
            }
        }
    }

    /// Decide what plays after `after` (consumes queue / shuffle). `None` = end of playlist.
    fn choose_next(&mut self, doc: &Document, after: Option<&Track>) -> Choice {
        if let Some(q) = self.queue.pop_front() {
            if let Some((pl, _)) = self.lookup(doc, &q) {
                return Choice::Play(pl.id.clone(), q);
            }
        }
        let Ok(player) = self.player(doc) else {
            return Choice::End(EndAction::Stop);
        };
        let pl = match after
            .and_then(|t| player.playlists.iter().find(|p| p.id == t.playlist))
            .or_else(|| {
                self.active_playlist
                    .as_ref()
                    .and_then(|a| player.playlists.iter().find(|p| &p.id == a))
            }) {
            Some(p) => p,
            None => return Choice::End(EndAction::Stop),
        };
        if pl.items.is_empty() {
            return Choice::End(pl.end_action.clone());
        }
        let mode = self.mode(pl);
        let Some(after) = after else {
            let first = match mode {
                PlaylistMode::Shuffle => self.bag(&pl.id).next(&ids(pl)),
                _ => pl.items.first().map(|i| i.id.clone()),
            };
            return first.map_or(Choice::End(EndAction::Stop), |i| {
                Choice::Play(pl.id.clone(), i)
            });
        };
        match mode {
            PlaylistMode::RepeatOne => Choice::Play(pl.id.clone(), after.item.clone()),
            PlaylistMode::Shuffle => {
                let all = ids(pl);
                let bag = self.bag(&pl.id);
                // A full round finished when the bag would restart; treat as end only if the
                // end action is not Repeat (shuffle repeats by default, like AIMP).
                bag.next(&all)
                    .map_or(Choice::End(pl.end_action.clone()), |i| {
                        Choice::Play(pl.id.clone(), i)
                    })
            }
            PlaylistMode::Sequential | PlaylistMode::RepeatAll => {
                let idx = pl.items.iter().position(|i| i.id == after.item);
                match idx.and_then(|i| pl.items.get(i + 1)) {
                    Some(n) => Choice::Play(pl.id.clone(), n.id.clone()),
                    None if mode == PlaylistMode::RepeatAll => {
                        pl.items.first().map_or(Choice::End(EndAction::Stop), |f| {
                            Choice::Play(pl.id.clone(), f.id.clone())
                        })
                    }
                    None => Choice::End(pl.end_action.clone()),
                }
            }
        }
    }

    fn bag(&mut self, pl: &PlaylistId) -> &mut ShuffleBag<PlaylistItemId> {
        self.bags
            .entry(pl.clone())
            .or_insert_with(|| ShuffleBag::new(Rng::from_time()))
    }

    /// Resolve an end-of-playlist action into the next thing to play, or an outcome.
    fn resolve_end(
        &mut self,
        doc: &Document,
        action: EndAction,
        finished_pl: &PlaylistId,
    ) -> (Option<(PlaylistId, PlaylistItemId)>, Option<PlayerOutcome>) {
        let Ok(player) = self.player(doc) else {
            return (None, None);
        };
        match action {
            EndAction::Stop => (None, None),
            EndAction::Repeat => {
                let pl = player.playlists.iter().find(|p| &p.id == finished_pl);
                (
                    pl.and_then(|p| p.items.first().map(|i| (p.id.clone(), i.id.clone()))),
                    None,
                )
            }
            EndAction::NextPlaylist => {
                let idx = player
                    .playlists
                    .iter()
                    .position(|p| &p.id == finished_pl)
                    .map_or(0, |i| i + 1);
                let next = player
                    .playlists
                    .iter()
                    .skip(idx)
                    .find(|p| !p.items.is_empty());
                (
                    next.and_then(|p| p.items.first().map(|i| (p.id.clone(), i.id.clone()))),
                    None,
                )
            }
            EndAction::Cue { cue } => (None, Some(PlayerOutcome::StartCue(cue))),
        }
    }

    // ───────────────────────────── commands ─────────────────────────────

    /// Play: resume if paused; otherwise start `item`, or the first item of `playlist`/active.
    pub fn play(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        playlist: Option<&str>,
        item: Option<&PlaylistItemId>,
    ) -> Result<(), CommandError> {
        if self.state == PlayState::Paused && playlist.is_none() && item.is_none() {
            return self.resume(ctx);
        }
        let player = self.player(ctx.doc)?;
        if let Some(key) = playlist {
            let pl = player
                .playlist(key)
                .ok_or_else(|| CommandError::not_found("playlist", key))?;
            self.active_playlist = Some(pl.id.clone());
        }
        let target = match item {
            Some(i) => {
                let (pl, _) = self
                    .lookup(ctx.doc, i)
                    .ok_or_else(|| CommandError::not_found("playlist item", i.as_str()))?;
                Some((pl.id.clone(), i.clone()))
            }
            None => {
                if let Some((pl, it)) = self.standby.take() {
                    Some((pl, it))
                } else {
                    match self.choose_next(ctx.doc, None) {
                        Choice::Play(p, i) => Some((p, i)),
                        Choice::End(_) => None,
                    }
                }
            }
        };
        let Some((pl, it)) = target else {
            return Err(CommandError::invalid("the playlist is empty"));
        };
        self.switch_to(ctx, &pl, &it, Some(SwitchMode::Crossfade))
    }

    /// Replace whatever plays with `item`, using a switch mode (AUD-33).
    fn switch_to(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        pl: &PlaylistId,
        item: &PlaylistItemId,
        mode: Option<SwitchMode>,
    ) -> Result<(), CommandError> {
        let player = self.player(ctx.doc)?;
        let mode = mode.unwrap_or(player.settings.switch_mode);
        let fade = player.settings.fade_us;
        let xf = self
            .lookup(ctx.doc, item)
            .map(|(p, _)| {
                if p.crossfade_us > TimeUs::ZERO {
                    p.crossfade_us
                } else {
                    fade
                }
            })
            .unwrap_or(fade);
        let has_current = self.current.is_some() && self.state != PlayState::Stopped;
        let (stop_ramp, at, fade_in) = match (has_current, mode) {
            (false, _) | (true, SwitchMode::Cut) => (Ramp::INSTANT, None, None),
            (true, SwitchMode::FadeThenNext) => (
                Ramp::new(fade, Curve::SCurve),
                Some(ctx.audio.clock() + fade),
                None,
            ),
            (true, SwitchMode::Crossfade) => (
                Ramp::new(xf, Curve::EqualPower),
                None,
                Some(Ramp::new(xf, Curve::EqualPower)),
            ),
        };
        self.retire_all(ctx, stop_ramp);
        self.standby = None;
        if let Some(prev) = &self.current {
            self.history
                .push((prev.playlist.clone(), prev.item.clone()));
        }
        let track = self.start_track(ctx, pl, item, at, fade_in)?;
        self.current = Some(track);
        self.state = PlayState::Playing;
        self.emit_track(ctx);
        Ok(())
    }

    fn retire_all(&mut self, ctx: &mut PlayerCtx<'_>, ramp: Ramp) {
        for t in [self.current.take(), self.upcoming.take()]
            .into_iter()
            .flatten()
        {
            ctx.audio.stop(t.voice, ramp);
            self.outgoing.push(t.voice);
            self.current = None;
        }
    }

    pub fn pause(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        fade: Option<TimeUs>,
    ) -> Result<(), CommandError> {
        if self.state != PlayState::Playing {
            return Ok(());
        }
        let fade = fade.unwrap_or(self.player(ctx.doc)?.settings.fade_us);
        for t in self.current.iter().chain(self.upcoming.iter()) {
            ctx.audio.pause(t.voice, Ramp::new(fade, Curve::SCurve));
        }
        self.state = PlayState::Paused;
        self.emit_track(ctx);
        Ok(())
    }

    pub fn resume(&mut self, ctx: &mut PlayerCtx<'_>) -> Result<(), CommandError> {
        if self.state != PlayState::Paused {
            return Ok(());
        }
        let fade = self.player(ctx.doc)?.settings.fade_us;
        for t in self.current.iter().chain(self.upcoming.iter()) {
            ctx.audio.resume(
                t.voice,
                Ramp::new(fade.min(TimeUs::from_millis(500)), Curve::SCurve),
            );
        }
        self.state = PlayState::Playing;
        self.emit_track(ctx);
        Ok(())
    }

    /// Stop (AUD-23): fades by default, `hard` = immediate (with the engine's micro-fade).
    pub fn stop(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        fade: Option<TimeUs>,
        hard: bool,
    ) -> Result<(), CommandError> {
        let ramp = if hard {
            Ramp::INSTANT
        } else {
            Ramp::new(
                fade.unwrap_or(self.player(ctx.doc)?.settings.fade_us),
                Curve::SCurve,
            )
        };
        if let Some(t) = &self.current {
            self.history.push((t.playlist.clone(), t.item.clone()));
        }
        self.retire_all(ctx, ramp);
        self.state = PlayState::Stopped;
        self.emit_track(ctx);
        Ok(())
    }

    pub fn next(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        mode: Option<SwitchMode>,
    ) -> Result<(), CommandError> {
        let after = self.current.clone();
        match self.choose_next(ctx.doc, after.as_ref()) {
            Choice::Play(pl, it) => self.switch_to(ctx, &pl, &it, mode),
            Choice::End(action) => {
                let finished = after
                    .map(|t| t.playlist)
                    .or_else(|| self.active_playlist.clone());
                let (target, _) =
                    finished.map_or((None, None), |f| self.resolve_end(ctx.doc, action, &f));
                match target {
                    Some((pl, it)) => self.switch_to(ctx, &pl, &it, mode),
                    None => self.stop(ctx, None, false),
                }
            }
        }
    }

    pub fn prev(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        mode: Option<SwitchMode>,
    ) -> Result<(), CommandError> {
        if let Some(cur) = &self.current {
            let played = ctx.audio.position(cur.voice).unwrap_or(TimeUs::ZERO);
            let start = self
                .lookup(ctx.doc, &cur.item)
                .map_or(TimeUs::ZERO, |(_, i)| i.start_us);
            if played - start > PREV_RESTART_THRESHOLD {
                ctx.audio.seek(cur.voice, start);
                return Ok(());
            }
        }
        if let Some((pl, it)) = self.history.pop() {
            let r = self.switch_to(ctx, &pl, &it, mode);
            self.history.pop(); // switch_to pushed the track we left
            return r;
        }
        // No history: previous index in the playlist.
        let Some(cur) = self.current.clone() else {
            return Ok(());
        };
        let Some((pl, _)) = self.lookup(ctx.doc, &cur.item) else {
            return Ok(());
        };
        let idx = pl.items.iter().position(|i| i.id == cur.item).unwrap_or(0);
        let target = if idx == 0 {
            pl.items.last()
        } else {
            pl.items.get(idx - 1)
        };
        match target.map(|t| (pl.id.clone(), t.id.clone())) {
            Some((p, i)) => self.switch_to(ctx, &p, &i, mode),
            None => Ok(()),
        }
    }

    pub fn seek(&mut self, ctx: &mut PlayerCtx<'_>, pos: TimeUs) -> Result<(), CommandError> {
        let t = self
            .current
            .as_mut()
            .ok_or_else(|| CommandError::invalid("nothing is playing"))?;
        ctx.audio.seek(t.voice, pos);
        // A scheduled successor no longer matches the new end time.
        if let Some(up) = self.upcoming.take() {
            ctx.audio.stop(up.voice, Ramp::INSTANT);
            self.outgoing.push(up.voice);
            if let Some(item) = Some(up.item) {
                self.queue.push_front(item);
            }
        }
        if let Some(t) = self.current.as_mut() {
            t.successor_started = false;
        }
        Ok(())
    }

    pub fn set_mode(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        playlist: Option<&str>,
        mode: PlaylistMode,
    ) -> Result<(), CommandError> {
        let player = self.player(ctx.doc)?;
        let pl = match playlist {
            Some(k) => player
                .playlist(k)
                .ok_or_else(|| CommandError::not_found("playlist", k))?,
            None => self
                .active_playlist
                .as_ref()
                .and_then(|a| player.playlists.iter().find(|p| &p.id == a))
                .ok_or_else(|| CommandError::invalid("no active playlist"))?,
        };
        self.mode_override.insert(pl.id.clone(), mode);
        self.bags.remove(&pl.id);
        Ok(())
    }

    pub fn queue_add(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        item: PlaylistItemId,
        next: bool,
    ) -> Result<(), CommandError> {
        if self.lookup(ctx.doc, &item).is_none() {
            return Err(CommandError::not_found("playlist item", item.as_str()));
        }
        if next {
            self.queue.push_front(item)
        } else {
            self.queue.push_back(item)
        }
        self.emit_queue(ctx);
        Ok(())
    }
    pub fn queue_remove(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        index: usize,
    ) -> Result<(), CommandError> {
        self.queue
            .remove(index)
            .ok_or_else(|| CommandError::invalid("queue index out of range"))?;
        self.emit_queue(ctx);
        Ok(())
    }
    pub fn queue_move(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        from: usize,
        to: usize,
    ) -> Result<(), CommandError> {
        let it = self
            .queue
            .remove(from)
            .ok_or_else(|| CommandError::invalid("queue index out of range"))?;
        let to = to.min(self.queue.len());
        self.queue.insert(to, it);
        self.emit_queue(ctx);
        Ok(())
    }
    pub fn queue_clear(&mut self, ctx: &mut PlayerCtx<'_>) {
        self.queue.clear();
        self.emit_queue(ctx);
    }
    /// AUD-21
    pub fn set_stop_after_current(&mut self, on: bool) {
        self.stop_after_current = on;
    }
    pub fn stop_after_current(&self) -> bool {
        self.stop_after_current
    }

    // ───────────────────────────── automation ─────────────────────────────

    /// Called every runner tick: starts crossfades / schedules gapless successors.
    pub fn tick(&mut self, ctx: &mut PlayerCtx<'_>) -> Vec<PlayerOutcome> {
        let mut out = Vec::new();
        if self.state != PlayState::Playing {
            return out;
        }
        let Some(cur) = self.current.clone() else {
            return out;
        };
        if cur.successor_started || self.wants_stop_after(ctx.doc, &cur) {
            return out;
        }
        let Some((pl, item)) = self.lookup(ctx.doc, &cur.item) else {
            return out;
        };
        let end = match item.end_us.or_else(|| ctx.audio.duration(cur.voice)) {
            Some(e) => e,
            None => return out,
        };
        let Some(pos) = ctx.audio.position(cur.voice) else {
            return out;
        };
        let remaining = end - pos;
        let (xf, curve, gap) = (pl.crossfade_us, pl.crossfade_curve, pl.gap_us);
        let threshold = if xf > TimeUs::ZERO {
            xf
        } else {
            GAPLESS_LOOKAHEAD
        };
        if remaining > threshold {
            return out;
        }
        if let Some(c) = self.current.as_mut() {
            c.successor_started = true;
        }
        let next = match self.choose_next(ctx.doc, Some(&cur)) {
            Choice::Play(p, i) => Some((p, i)),
            Choice::End(action) => {
                let (t, o) = self.resolve_end(ctx.doc, action, &cur.playlist);
                out.extend(o);
                t
            }
        };
        let Some((npl, nit)) = next else { return out };
        let result = if xf > TimeUs::ZERO && gap == TimeUs::ZERO {
            let ramp = Ramp::new(remaining.max(TimeUs::from_millis(10)), curve);
            ctx.audio.stop(cur.voice, ramp);
            self.outgoing.push(cur.voice);
            self.start_track(ctx, &npl, &nit, None, Some(ramp))
                .map(|t| {
                    self.history.push((cur.playlist.clone(), cur.item.clone()));
                    self.current = Some(t);
                    self.emit_track(ctx);
                })
        } else {
            // Gapless (AUD-31) or with a pause between tracks (AUD-34). Joins are sample-exact
            // without the playlist/global fade; an item's own fade-in still applies (AUD-30).
            let at = ctx.audio.clock() + remaining.clamp_non_negative() + gap;
            let own_fade = self
                .lookup(ctx.doc, &nit)
                .is_some_and(|(_, i)| i.fade_in_us.is_some());
            let fade_in = (!own_fade).then_some(Ramp::INSTANT);
            self.start_track(ctx, &npl, &nit, Some(at), fade_in)
                .map(|t| self.upcoming = Some(t))
        };
        if let Err(e) = result {
            ctx.events.push(Event::Alert(sd_model::Alert::new(
                sd_model::AlertLevel::Warning,
                "player.next_failed",
                e.message,
                e.hint,
            )));
        }
        out
    }

    fn wants_stop_after(&self, doc: &Document, cur: &Track) -> bool {
        self.stop_after_current
            || self
                .lookup(doc, &cur.item)
                .is_some_and(|(_, i)| i.stop_after)
    }

    /// Engine reported a finished voice. Returns outcomes (e.g. a cue to start).
    pub fn on_voice_finished(
        &mut self,
        ctx: &mut PlayerCtx<'_>,
        voice: VoiceId,
    ) -> Vec<PlayerOutcome> {
        if let Some(pos) = self.outgoing.iter().position(|v| *v == voice) {
            self.outgoing.swap_remove(pos);
            return Vec::new();
        }
        let Some(cur) = self.current.clone() else {
            return Vec::new();
        };
        if cur.voice != voice {
            return Vec::new();
        }
        self.history.push((cur.playlist.clone(), cur.item.clone()));
        if let Some(up) = self.upcoming.take() {
            self.current = Some(up);
            self.emit_track(ctx);
            return Vec::new();
        }
        let mut out = Vec::new();
        let next = match self.choose_next(ctx.doc, Some(&cur)) {
            Choice::Play(p, i) => Some((p, i)),
            Choice::End(action) => {
                let (t, o) = self.resolve_end(ctx.doc, action, &cur.playlist);
                out.extend(o);
                t
            }
        };
        if self.wants_stop_after(ctx.doc, &cur) {
            self.current = None;
            self.state = PlayState::Stopped;
            self.standby = next;
            self.emit_track(ctx);
            return Vec::new();
        }
        // Successor not scheduled (unknown duration): pick it now.
        self.current = None;
        match next {
            Some((p, i)) => match self.start_track(ctx, &p, &i, None, None) {
                Ok(t) => self.current = Some(t),
                Err(_) => self.state = PlayState::Stopped,
            },
            None => self.state = PlayState::Stopped,
        }
        self.emit_track(ctx);
        out
    }

    pub fn owns_voice(&self, v: VoiceId) -> bool {
        self.current.as_ref().is_some_and(|t| t.voice == v)
            || self.upcoming.as_ref().is_some_and(|t| t.voice == v)
            || self.outgoing.contains(&v)
    }
}

enum Choice {
    Play(PlaylistId, PlaylistItemId),
    End(EndAction),
}

fn ids(pl: &Playlist) -> Vec<PlaylistItemId> {
    pl.items.iter().map(|i| i.id.clone()).collect()
}

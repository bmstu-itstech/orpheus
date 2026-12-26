//! Per-kind cue execution and media commands (§14.1, §13.3, §11.4, §12.5).

use sd_core::engines::{LayerContent, LayerSlot, Ramp, Transition, VoiceSpec};
use sd_model::command::CommandPayload as C;
use sd_model::cue::{Cue, CueState, GroupMode, kinds};
use sd_model::entities::{Asset, AssetKind, Curve};
use sd_model::ids::{AssetId, CueId};
use sd_model::{AlertLevel, CommandError, CommandSource, CueRef, ErrorCode, TimeUs};

use crate::params::*;
use crate::runner::{DocState, ShowRunner, Timer};

impl ShowRunner {
    fn asset(&self, id: &AssetId) -> Result<Asset, CommandError> {
        self.doc
            .asset(id)
            .cloned()
            .ok_or_else(|| CommandError::not_found("asset", id.as_str()))
    }

    pub(crate) fn path(&self, asset: &Asset) -> Result<std::path::PathBuf, CommandError> {
        self.resolver.resolve(asset).ok_or_else(|| {
            CommandError::new(
                ErrorCode::NotFound,
                format!("media file «{}» is missing", asset.display_name()),
                "Open Relink media to locate it, or replace the file.",
            )
        })
    }

    pub(crate) fn resolve_slot(
        &self,
        screen: Option<&str>,
        layer: &LayerRef,
    ) -> Result<LayerSlot, CommandError> {
        let s = match screen {
            Some(k) => self
                .doc
                .screen(k)
                .ok_or_else(|| CommandError::not_found("screen", k))?,
            None => self
                .doc
                .screens
                .first()
                .ok_or_else(|| CommandError::not_found("screen", "default"))?,
        };
        let idx = match layer {
            LayerRef::Number(n) => n.saturating_sub(1),
            // A layer's own name / id wins over the numeric reading ("2" may be a name).
            LayerRef::Name(name) => match s
                .layers
                .iter()
                .position(|l| &l.name == name || l.id.as_str() == name)
            {
                Some(i) => i,
                None => name
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n >= 1)
                    .map(|n| n - 1)
                    .ok_or_else(|| CommandError::not_found("layer", name))?,
            },
        };
        Ok(LayerSlot {
            screen: s.id.clone(),
            layer: idx,
        })
    }

    fn screen_px(&self, slot: &LayerSlot) -> (u32, u32) {
        self.doc
            .screens
            .iter()
            .find(|s| s.id == slot.screen)
            .map_or((1920, 1080), |s| (s.width, s.height))
    }

    fn audio_spec(&self, p: &AudioParams) -> Result<VoiceSpec, CommandError> {
        let asset = self.asset(&p.asset)?;
        let path = self.path(&asset)?;
        let bus = self
            .bus_id(p.bus.as_deref().unwrap_or("Music"))
            .or_else(|_| {
                self.doc
                    .buses
                    .master()
                    .map(|b| b.id.clone())
                    .ok_or_else(|| CommandError::not_found("bus", "Master"))
            })?;
        let mut spec = VoiceSpec::new(path, bus);
        spec.gain_db = p.gain_db;
        spec.start = p.start_us;
        spec.end = p.end_us;
        spec.fade_in = Ramp::new(p.fade_in_us, p.curve);
        spec.fade_out = Ramp::new(p.fade_out_us, p.curve);
        spec.looping = p.looping.into();
        Ok(spec)
    }

    pub(crate) fn media_content(&self, p: &MediaParams) -> Result<LayerContent, CommandError> {
        let asset = self.asset(&p.asset)?;
        let path = self.path(&asset)?;
        Ok(match asset.kind {
            AssetKind::Image => LayerContent::Image { path },
            _ => LayerContent::Video {
                path,
                in_point: p.in_us,
                out_point: p.out_us,
                looping: p.looping.into(),
                on_end: p.on_end.into(),
                volume_db: p.volume_db,
                mute: p.mute,
            },
        })
    }

    /// Prepare a cue for instant start (P-5, CUE-05, VID-30).
    pub(crate) fn arm(&mut self, cue: &Cue) -> Result<(), CommandError> {
        match cue.kind.as_str() {
            kinds::AUDIO => {
                let p: AudioParams = parse(&cue.params).map_err(CommandError::invalid)?;
                let spec = self.audio_spec(&p)?;
                self.e
                    .audio
                    .preload(&spec)
                    .map_err(|e| CommandError::invalid(e.to_string()))
            }
            kinds::MEDIA => {
                let p: MediaParams = parse(&cue.params).map_err(CommandError::invalid)?;
                let slot = self.resolve_slot(p.screen.as_deref(), &p.layer)?;
                let content = self.media_content(&p)?;
                self.e
                    .video
                    .prepare(&slot, &content)
                    .map_err(|e| CommandError::invalid(e.to_string()))?;
                // VID-40: preload the video's sound next to the decoder preroll (P-5).
                if let LayerContent::Video { path, .. } = &content {
                    let asset = self.asset(&p.asset)?;
                    if let Some(spec) = self.video_voice_spec(&p, &asset, path) {
                        self.preload_video_sound(&spec);
                    }
                }
                Ok(())
            }
            kinds::DOCUMENT => {
                let p: DocumentParams = parse(&cue.params).map_err(CommandError::invalid)?;
                if let (DocAction::Open, Some(a)) = (p.action, &p.asset) {
                    let asset = self.asset(a)?;
                    let path = self.path(&asset)?;
                    self.e
                        .docs
                        .open(a, &path)
                        .map_err(|e| CommandError::invalid(e.to_string()))?;
                }
                Ok(())
            }
            k if self.is_builtin(k) => Ok(()),
            k if self.e.plugins.as_ref().is_some_and(|p| p.handles(k)) => match &self.e.plugins {
                Some(p) => p
                    .arm(&cue.id, k, &cue.params)
                    .map_err(|e| CommandError::invalid(e.to_string())),
                None => Ok(()),
            },
            other => Err(CommandError::new(
                ErrorCode::Unsupported,
                format!("cue kind `{other}` is not available (plugin missing?)"),
                "Install/enable the plugin; the cue is kept and skipped.",
            )),
        }
    }

    fn is_builtin(&self, k: &str) -> bool {
        matches!(
            k,
            kinds::AUDIO
                | kinds::PLAYER
                | kinds::MEDIA
                | kinds::DOCUMENT
                | kinds::FADE
                | kinds::SCREEN
                | kinds::CONTROL
                | kinds::TRANSPORT
                | kinds::GROUP
                | kinds::WAIT
                | kinds::MEMO
                | kinds::TIMELINE
                | kinds::BOARD_COLUMN
                | kinds::QUIZ_TIMER
                | "quiz_timer"
        )
    }

    /// Execute a cue's action after its pre-wait. Failures mark the cue `Broken`, raise an
    /// alert and let the show continue (§8.7).
    pub(crate) fn execute(&mut self, cue: &Cue) {
        let was_armed = self.armed.remove(&cue.id);
        let res = match cue.kind.as_str() {
            kinds::AUDIO => self.exec_audio(cue),
            kinds::PLAYER => self.exec_player(cue).map(|()| true),
            kinds::MEDIA => self.exec_media(cue, was_armed),
            kinds::DOCUMENT => self.exec_document(cue).map(|()| true),
            kinds::FADE => self.exec_fade(cue),
            kinds::SCREEN => self.exec_screen(cue).map(|()| true),
            kinds::CONTROL => self.exec_control(cue).map(|()| true),
            kinds::TRANSPORT => self.exec_transport(cue).map(|()| true),
            kinds::GROUP => self.exec_group(cue),
            kinds::BOARD_COLUMN => self.exec_board_column(cue),
            kinds::QUIZ_TIMER | "quiz_timer" => self.exec_quiz_timer(cue),
            kinds::WAIT => {
                let d = cue
                    .timing
                    .duration_us
                    .or_else(|| {
                        cue.params
                            .get("duration_us")
                            .and_then(|v| v.as_i64())
                            .map(TimeUs)
                    })
                    .unwrap_or(TimeUs::ZERO);
                let at = self.now() + d;
                self.schedule(
                    at,
                    Timer::Finish {
                        cue: cue.id.clone(),
                    },
                );
                Ok(false)
            }
            kinds::MEMO => Ok(true),
            kinds::TIMELINE => self.exec_timeline(cue),
            k if self.e.plugins.as_ref().is_some_and(|p| p.handles(k)) => self.exec_plugin(cue),
            other => Err(CommandError::new(
                ErrorCode::Unsupported,
                format!("cue kind `{other}` is not available (plugin missing?)"),
                "Install/enable the plugin; the cue was skipped.",
            )),
        };
        match res {
            Ok(true) => self.finish_cue(&cue.id, CueState::Finished),
            Ok(false) => {}
            Err(e) => {
                self.alert(
                    AlertLevel::Error,
                    "cue.failed",
                    format!("cue {} «{}»: {}", cue.number, cue.name, e.message),
                    e.hint,
                );
                self.set_state(&cue.id, CueState::Running);
                self.finish_cue(&cue.id, CueState::Broken);
            }
        }
    }

    fn exec_plugin(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let Some(p) = self.e.plugins.clone() else {
            return Err(CommandError::unavailable("plugins are disabled"));
        };
        p.start(&cue.id, &cue.kind, &cue.params, None)
            .map_err(|e| {
                CommandError::new(
                    ErrorCode::Unsupported,
                    e.to_string(),
                    "Install / enable / approve the plugin; the cue was skipped.",
                )
            })?;
        if let Some(r) = self.runs.get_mut(&cue.id) {
            r.plugin = true;
        }
        Ok(false)
    }

    /// Returns `Ok(true)` if the cue finished immediately.
    fn exec_audio(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let p: AudioParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let spec = self.audio_spec(&p)?;
        let v = self
            .e
            .audio
            .start(spec)
            .map_err(|e| CommandError::invalid(e.to_string()))?;
        if let Some(r) = self.runs.get_mut(&cue.id) {
            r.voices.push(v);
        }
        Ok(false)
    }

    fn exec_player(&mut self, cue: &Cue) -> Result<(), CommandError> {
        let p: PlayerParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let id = self.player_id(&p.player)?;
        let r = self.player_ctx_run(&id, |pc, ctx| match p.action {
            PlayerAction::Play => pc.play(ctx, p.playlist.as_deref(), p.item.as_ref()),
            PlayerAction::Pause => pc.pause(ctx, p.fade_us),
            PlayerAction::Resume => pc.resume(ctx),
            PlayerAction::Stop => pc.stop(ctx, p.fade_us, false),
            PlayerAction::Next => pc.next(ctx, None),
            PlayerAction::Prev => pc.prev(ctx, None),
            PlayerAction::Mode => match p.mode {
                Some(m) => pc.set_mode(ctx, p.playlist.as_deref(), m),
                None => Err(CommandError::invalid("`mode` is required")),
            },
            PlayerAction::QueueAdd => match &p.item {
                Some(i) => pc.queue_add(ctx, i.clone(), false),
                None => Err(CommandError::invalid("`item` is required")),
            },
        });
        r.unwrap_or_else(|| Err(CommandError::not_found("player", &p.player)))
    }

    fn take_slot(&mut self, slot: &LayerSlot, cue: &CueId) {
        self.cancel_quiz_timer(slot);
        if let Some(prev) = self.slot_owner.insert(slot.clone(), cue.clone()) {
            if &prev != cue {
                if let Some(r) = self.runs.get_mut(&prev) {
                    r.slots.retain(|s| s != slot);
                }
                if self.runs.get(&prev).is_some_and(|r| {
                    r.state.is_active() && r.voices.is_empty() && r.slots.is_empty()
                }) {
                    self.set_state(&prev, CueState::Stopped);
                }
            }
        }
        if let Some(r) = self.runs.get_mut(cue) {
            if !r.slots.contains(slot) {
                r.slots.push(slot.clone());
            }
        }
    }

    fn exec_media(&mut self, cue: &Cue, armed: bool) -> Result<bool, CommandError> {
        let p: MediaParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let slot = self.resolve_slot(p.screen.as_deref(), &p.layer)?;
        let is_image = self.show_media(&slot, &p, Some(&cue.id), armed)?;
        self.take_slot(&slot, &cue.id);
        if is_image {
            if let Some(d) = cue.timing.duration_us {
                let at = self.now() + d;
                self.schedule(
                    at,
                    Timer::Finish {
                        cue: cue.id.clone(),
                    },
                );
                return Ok(false);
            }
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn exec_document(&mut self, cue: &Cue) -> Result<(), CommandError> {
        let p: DocumentParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let slot = self.resolve_slot(p.screen.as_deref(), &p.layer)?;
        match p.action {
            DocAction::Open => {
                let asset_id = p
                    .asset
                    .clone()
                    .ok_or_else(|| CommandError::invalid("`asset` is required"))?;
                let asset = self.asset(&asset_id)?;
                if !matches!(asset.kind, AssetKind::Pdf | AssetKind::Pptx) {
                    return Err(CommandError::invalid("asset is not a PDF/PPTX document"));
                }
                let path = self.path(&asset)?;
                let info = self
                    .e
                    .docs
                    .open(&asset_id, &path)
                    .map_err(|e| CommandError::invalid(e.to_string()))?;
                let total = info.map_or(0, |i| i.pages);
                let page = p.page.unwrap_or(1).max(1);
                self.docs.insert(
                    slot.clone(),
                    DocState {
                        edition: Default::default(),
                        asset: asset_id,
                        page,
                        total,
                        black: false,
                        white: false,
                        on_end: p.on_end,
                        owner: Some(cue.id.clone()),
                        page_transition: p.page_transition.page(),
                    },
                );
                self.take_slot(&slot, &cue.id);
                self.remove_layer_media(
                    &slot,
                    crate::video_sound::transition_fade(p.transition.to_engine()),
                );
                self.slide_fired.remove(&slot);
                self.presenter = Some(slot.clone());
                if total > 0 {
                    self.show_page(&slot, p.transition.to_engine())?;
                } else if asset.kind == AssetKind::Pptx
                    && let Some(d) = self.docs.get(&slot)
                {
                    self.emit(d.page_event(&slot));
                }
                Ok(())
            }
            DocAction::Close => {
                let t = p.transition.to_engine();
                self.e.video.clear(&slot, t);
                self.docs.remove(&slot);
                self.remove_layer_media(&slot, crate::video_sound::transition_fade(t));
                Ok(())
            }
            action => {
                let cmd = match action {
                    DocAction::Goto => Nav::Goto(p.page.unwrap_or(1)),
                    DocAction::Next => Nav::Next,
                    DocAction::Prev => Nav::Prev,
                    DocAction::First => Nav::First,
                    DocAction::Last => Nav::Last,
                    DocAction::Black => Nav::Black(None),
                    _ => Nav::White(None),
                };
                self.navigate(&slot, cmd)
            }
        }
    }

    /// The document finished opening asynchronously (PPTX conversion).
    pub(crate) fn doc_opened(&mut self, asset: &AssetId, pages: u32) {
        let slots: Vec<_> = self
            .docs
            .iter()
            .filter(|(_, d)| &d.asset == asset)
            .map(|(s, _)| s.clone())
            .collect();
        for s in slots {
            if let Some(d) = self.docs.get_mut(&s) {
                let first_time = d.total == 0;
                d.total = pages;
                d.page = d.page.min(pages.max(1));
                if first_time
                    || (!d.black
                        && !d.white
                        && !self.slide_audio.contains_key(&s)
                        && self.e.docs.page_movie(asset, d.page).is_some())
                {
                    let _ = self.show_page(&s, Transition::Cut);
                }
            }
        }
    }

    pub(crate) fn finish_doc_reload(
        &mut self,
        asset: &AssetId,
        ready: Option<(&[u32], &sd_core::engines::DocInfo)>,
    ) {
        let revision = self.e.docs.revision(asset).unwrap_or_default();
        let mut notify = None;
        for (slot, d) in &mut self.docs {
            if &d.asset != asset {
                continue;
            }
            if ready.is_none() && !d.edition.loading {
                continue;
            }
            d.edition.loading = false;
            if let Some((before, info)) = ready {
                let id = before
                    .get(d.page.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or_default();
                d.total = info.pages;
                let relocated = info.slide_ids.iter().position(|v| id != 0 && *v == id);
                if id != 0 && relocated.is_none() && !info.slide_ids.is_empty() {
                    d.edition.next_at_cursor = true;
                }
                d.page =
                    relocated.map_or_else(|| d.page.clamp(1, info.pages.max(1)), |i| i as u32 + 1);
                d.edition.ready = revision.clone();
            }
            if Some(slot) == self.presenter.as_ref() {
                notify = Some(d.page_event(slot));
            }
        }
        if let Some(event) = notify {
            self.emit(event);
        }
    }

    pub(crate) fn show_page(
        &mut self,
        slot: &LayerSlot,
        transition: Transition,
    ) -> Result<(), CommandError> {
        let Some(d) = self.docs.get(slot).cloned() else {
            return Err(CommandError::invalid("no document on this layer"));
        };
        let (w, h) = self.screen_px(slot);
        let movie = if d.black || d.white {
            None
        } else {
            self.e.docs.page_movie(&d.asset, d.page)
        };
        let content = if d.black {
            LayerContent::Color {
                rgba: "#000000".into(),
            }
        } else if d.white {
            LayerContent::Color {
                rgba: "#ffffff".into(),
            }
        } else if let Some((path, repeat)) = &movie {
            LayerContent::Video {
                path: path.clone(),
                in_point: TimeUs::ZERO,
                out_point: None,
                looping: if *repeat {
                    sd_core::engines::LoopMode::Forever
                } else {
                    sd_core::engines::LoopMode::Once
                },
                on_end: sd_core::engines::OnEnd::Hold,
                volume_db: 0.0,
                mute: true,
            }
        } else {
            let img = self
                .e
                .docs
                .render_page(&d.asset, d.page, w, h)
                .map_err(|e| CommandError::invalid(e.to_string()))?;
            let near: Vec<u32> = (d.page.saturating_sub(3)..=d.page + 3)
                .filter(|p| *p >= 1 && *p <= d.total && *p != d.page)
                .collect();
            self.e.docs.prefetch(&d.asset, &near, w, h);
            LayerContent::Raster {
                image: img,
                key: self.e.docs.revision(&d.asset).map_or_else(
                    || format!("{}#{}", d.asset, d.page),
                    |revision| format!("{}@{}#{}", d.asset, revision, d.page),
                ),
            }
        };
        let lead = crate::video_sound::AV_LEAD_UNARMED;
        if movie.is_some() {
            self.e.video.show_at(slot, content, transition, lead)
        } else {
            self.e.video.show(slot, content, transition)
        }
        .map_err(|e| CommandError::invalid(e.to_string()))?;
        self.stop_slot_audio(slot, crate::video_sound::transition_fade(transition));
        if let Some((path, repeat)) = movie {
            let mut audio = None;
            if !repeat
                && let Some(bus) = self
                    .doc
                    .buses
                    .buses
                    .iter()
                    .find(|b| {
                        b.parent.is_some()
                            && b.name
                                .eq_ignore_ascii_case(sd_model::entities::Buses::PRESENTATION)
                    })
                    .map(|b| b.id.clone())
            {
                let mut voice = VoiceSpec::new(path, bus);
                voice.clock_locked = true;
                audio = self.start_video_sound(voice, self.now() + lead);
            }
            self.slide_audio.insert(slot.clone(), audio);
            if self.paused_at.is_some() || self.screens.get(&slot.screen).is_some_and(|s| s.freeze)
            {
                self.sync_slide_pause(slot);
            }
        }
        if let Some(state) = self.docs.get_mut(slot) {
            state.edition.ready = self.e.docs.revision(&d.asset).unwrap_or_default();
            state.edition.shown = state.edition.ready.clone();
            state.edition.shown_page = d.page;
            state.edition.next_at_cursor = false;
            let event = state.page_event(slot);
            self.emit(event);
        }
        self.fire_slide_triggers(slot, &d.asset, d.page);
        Ok(())
    }

    pub(crate) fn navigate(&mut self, slot: &LayerSlot, nav: Nav) -> Result<(), CommandError> {
        let Some(mut d) = self.docs.get(slot).cloned() else {
            return Err(CommandError::new(
                ErrorCode::NotFound,
                "no document is open on this layer",
                "Run a document cue first.",
            ));
        };
        let mut go_next_cue = false;
        let mut clear = false;
        match nav {
            Nav::Next if d.edition.next_at_cursor => {}
            Nav::Next if d.page < d.total => d.page += 1,
            Nav::Next => match d.on_end {
                DocEnd::Hold if !d.black && !d.white => return Ok(()),
                DocEnd::Hold => {}
                DocEnd::Loop => d.page = 1,
                DocEnd::Stop => clear = true,
                DocEnd::NextCue => go_next_cue = true,
            },
            Nav::Prev => d.page = d.page.saturating_sub(1).max(1),
            Nav::First => d.page = 1,
            Nav::Last => d.page = d.total.max(1),
            Nav::Goto(n) => d.page = n.clamp(1, d.total.max(1)),
            Nav::Black(on) => {
                d.black = on.unwrap_or(!d.black);
                d.white = false;
            }
            Nav::White(on) => {
                d.white = on.unwrap_or(!d.white);
                d.black = false;
            }
        }
        if !matches!(nav, Nav::Black(_) | Nav::White(_)) {
            d.black = false;
            d.white = false;
        }
        let d_transition = d.page_transition;
        self.docs.insert(slot.clone(), d);
        if clear {
            self.stop_slot_audio(slot, Ramp::INSTANT);
            self.e.video.clear(slot, Transition::Cut);
            if let Some(owner) = self.docs.remove(slot).and_then(|d| d.owner) {
                self.finish_cue(&owner, CueState::Finished);
            }
            return Ok(());
        }
        if go_next_cue {
            return self.handle_inner_go_internal();
        }
        // DOC-13: slide transitions (Cut by default); blanking to black/white always cuts.
        let transition = match nav {
            Nav::Black(_) | Nav::White(_) => Transition::Cut,
            _ => d_transition,
        };
        self.show_page(slot, transition)
    }

    fn handle_inner_go_internal(&mut self) -> Result<(), CommandError> {
        let Some(seq) = self.active_seq() else {
            return Ok(());
        };
        if let Some((_, c)) = self
            .standby(&seq)
            .cloned()
            .and_then(|id| self.find_cue(&id))
        {
            self.start_in_sequence(&seq, &c);
        }
        Ok(())
    }

    fn exec_fade(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let p: FadeParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let ramp = Ramp::new(p.duration_us, p.curve);
        match &p.target {
            FadeTarget::Bus { bus } => {
                let id = self.bus_id(bus)?;
                self.e.audio.set_bus_gain(&id, p.to, ramp);
            }
            FadeTarget::Layer { screen, layer } => {
                let slot = self.resolve_slot(Some(screen), layer)?;
                self.e.video.set_opacity(&slot, p.to.clamp(0.0, 1.0), ramp);
                // Opacity is not volume — but a fade that ends the layer takes its sound
                // along over the same time (VID-40).
                if p.stop_when_done {
                    self.stop_slot_audio(&slot, ramp);
                }
            }
            FadeTarget::Cue { cue: target } => {
                let mut voices = self
                    .runs
                    .get(target)
                    .map(|r| r.voices.clone())
                    .unwrap_or_default();
                // The sound of videos the cue shows (VID-40).
                let slots = self.runs.get(target).map(|r| r.slots.clone());
                for s in slots.unwrap_or_default() {
                    voices.extend(self.slot_audio(&s));
                }
                for v in voices {
                    self.e.audio.set_voice_gain(v, p.to, ramp);
                }
            }
        }
        let at = self.now() + p.duration_us;
        if p.stop_when_done {
            self.schedule(
                at,
                Timer::StopTarget {
                    cue: cue.id.clone(),
                },
            );
        }
        self.schedule(
            at,
            Timer::Finish {
                cue: cue.id.clone(),
            },
        );
        Ok(false)
    }

    /// After a `stop_when_done` fade: stop what was faded and restore the bus level.
    pub(crate) fn fade_stop_target(&mut self, fade_cue: &CueId) {
        let Some((_, cue)) = self.find_cue(fade_cue) else {
            return;
        };
        let Ok(p) = parse::<FadeParams>(&cue.params) else {
            return;
        };
        match p.target {
            FadeTarget::Bus { bus } => {
                let Ok(bus_id) = self.bus_id(&bus) else {
                    return;
                };
                let players: Vec<_> = self
                    .doc
                    .players
                    .iter()
                    .filter(|pl| {
                        self.doc
                            .buses
                            .by_name_or_id(&pl.bus)
                            .is_some_and(|b| b.id == bus_id)
                    })
                    .map(|pl| pl.id.clone())
                    .collect();
                for id in players {
                    self.player_ctx_run(&id, |pc, ctx| pc.stop(ctx, None, true));
                }
                let cues: Vec<CueId> = self
                    .runs
                    .iter()
                    .filter(|(_, r)| r.state.is_active() && !r.voices.is_empty())
                    .map(|(k, _)| k.clone())
                    .collect();
                for c in cues {
                    if let Some((_, cc)) = self.find_cue(&c) {
                        if let Ok(ap) = parse::<AudioParams>(&cc.params) {
                            if ap
                                .bus
                                .as_deref()
                                .and_then(|b| self.bus_id(b).ok())
                                .is_some_and(|b| b == bus_id)
                            {
                                self.stop_cue(&c, Ramp::INSTANT);
                            }
                        }
                    }
                }
                let level = self
                    .doc
                    .buses
                    .buses
                    .iter()
                    .find(|b| b.id == bus_id)
                    .map_or(0.0, |b| b.gain_db);
                self.e
                    .audio
                    .set_bus_gain(&bus_id, level, Ramp::linear(TimeUs::from_millis(50)));
            }
            FadeTarget::Cue { cue } => self.stop_cue(&cue, Ramp::INSTANT),
            FadeTarget::Layer { screen, layer } => {
                if let Ok(slot) = self.resolve_slot(Some(&screen), &layer) {
                    self.e.video.clear(&slot, Transition::Cut);
                    self.e.video.set_opacity(&slot, 1.0, Ramp::INSTANT);
                    if let Some(owner) = self.slot_owner.remove(&slot) {
                        self.set_state(&owner, CueState::Stopped);
                    }
                    self.docs.remove(&slot);
                    self.remove_layer_media(&slot, Ramp::INSTANT);
                }
            }
        }
    }

    fn exec_screen(&mut self, cue: &Cue) -> Result<(), CommandError> {
        let p: ScreenParams = parse(&cue.params).map_err(CommandError::invalid)?;
        self.screen_action(&p.screen, p.action, p.on, p.fade_us)
    }

    pub(crate) fn screen_action(
        &mut self,
        key: &str,
        action: ScreenAction,
        on: bool,
        fade: TimeUs,
    ) -> Result<(), CommandError> {
        let id = self.screen_id(key)?;
        let flags = self.screens.entry(id.clone()).or_default();
        match action {
            ScreenAction::Blackout => {
                flags.blackout = on;
                self.e
                    .video
                    .blackout(&id, on, Ramp::new(fade, Curve::Linear));
            }
            ScreenAction::Freeze => {
                let changed = flags.freeze != on;
                flags.freeze = on;
                self.e.video.freeze(&id, on);
                if changed {
                    for slot in self
                        .slide_audio
                        .keys()
                        .filter(|s| s.screen == id)
                        .cloned()
                        .collect::<Vec<_>>()
                    {
                        self.sync_slide_pause(&slot);
                    }
                }
            }
            ScreenAction::TestPattern => {
                flags.test_pattern = on;
                self.e.video.test_pattern(&id, on);
            }
        }
        self.emit_screen(&id);
        Ok(())
    }

    fn exec_control(&mut self, cue: &Cue) -> Result<(), CommandError> {
        let p: ControlParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let mut errors = Vec::new();
        for m in &p.messages {
            if let Err(e) = self.e.control.send(m) {
                errors.push(e);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(CommandError::new(
                ErrorCode::Unavailable,
                errors.join("; "),
                "Check the control target and network settings.",
            ))
        }
    }

    fn exec_transport(&mut self, cue: &Cue) -> Result<(), CommandError> {
        let p: TransportParams = parse(&cue.params).map_err(CommandError::invalid)?;
        let target = || {
            p.cue
                .clone()
                .ok_or_else(|| CommandError::invalid("`cue` is required"))
        };
        let payload = match p.action {
            TransportAction::Start => C::CueStart { cue: target()? },
            TransportAction::Stop => C::CueStop {
                cue: target()?,
                fade_us: p.fade_us,
                hard: false,
            },
            TransportAction::Pause => C::CuePause { cue: target()? },
            TransportAction::Resume => C::CueResume { cue: target()? },
            TransportAction::Arm => C::CueArm { cue: target()? },
            TransportAction::Disarm => C::CueDisarm { cue: target()? },
            TransportAction::Goto => C::CueGoto { cue: target()? },
            TransportAction::StopAll => C::StopAll { fade_us: p.fade_us },
        };
        if let C::CueStart {
            cue: CueRef::Id { id },
        }
        | C::CueStop {
            cue: CueRef::Id { id },
            ..
        } = &payload
        {
            if id == &cue.id {
                return Err(CommandError::invalid(
                    "a transport cue cannot target itself",
                ));
            }
        }
        let cmd = sd_model::Command::new(CommandSource::Internal, payload);
        let doc = std::sync::Arc::clone(&self.doc);
        let saved = std::mem::take(&mut self.out);
        let r = sd_core::RuntimeHandler::handle(self, &cmd, &doc);
        let mut out = saved;
        if let Ok(ev) = &r {
            out.extend(ev.iter().cloned());
        }
        self.out = out;
        r.map(|_| ())
    }

    fn exec_group(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let p: GroupParams = parse(&cue.params).unwrap_or_default();
        let children: Vec<Cue> = cue.children.iter().filter(|c| c.enabled).cloned().collect();
        if children.is_empty() {
            return Ok(true);
        }
        let seq = self.runs.get(&cue.id).and_then(|r| r.seq.clone());
        match p.mode {
            GroupMode::StartAll => {
                if let Some(r) = self.runs.get_mut(&cue.id) {
                    r.pending_children = children.iter().map(|c| c.id.clone()).collect();
                }
                for c in &children {
                    self.start_cue(c, seq.clone(), Some(cue.id.clone()));
                }
            }
            GroupMode::Sequential => {
                if let Some(r) = self.runs.get_mut(&cue.id) {
                    r.pending_children = children.iter().map(|c| c.id.clone()).collect();
                }
                self.start_cue(&children[0], seq, Some(cue.id.clone()));
            }
            GroupMode::Random => {
                let idx = crate::shuffle::Rng::from_time().below(children.len());
                if let Some(r) = self.runs.get_mut(&cue.id) {
                    r.pending_children = vec![children[idx].id.clone()];
                }
                self.start_cue(&children[idx], seq, Some(cue.id.clone()));
            }
        }
        Ok(false)
    }

    /// BRD-01..BRD-08: Execute a Board column by firing its active cells.
    fn exec_board_column(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let mut active_children = Vec::new();
        for child in &cue.children {
            if !child.enabled {
                continue;
            }
            // VID-16 / BRD-06: skip cell if it targets an independent layer
            if let Some(target_layer) = self.cue_target_layer(child) {
                if target_layer.independent {
                    continue;
                }
            }
            active_children.push(child.clone());
        }

        if active_children.is_empty() {
            return Ok(true);
        }

        if let Some(r) = self.runs.get_mut(&cue.id) {
            r.pending_children = active_children.iter().map(|c| c.id.clone()).collect();
        }

        let seq = self.runs.get(&cue.id).and_then(|r| r.seq.clone());
        for mut cell in active_children {
            // BRD-02 / BRD-03: inherit column transition duration and curve if not explicitly set
            self.apply_column_transition_to_cell(cue, &mut cell);
            self.start_cue(&cell, seq.clone(), Some(cue.id.clone()));
        }

        Ok(false)
    }

    fn cue_target_layer(&self, cue: &Cue) -> Option<sd_model::entities::Layer> {
        let l = cue.params.get("layer")?;
        let layer_ref = match (l.as_u64(), l.as_str()) {
            (Some(n), _) => LayerRef::Number(n as usize),
            (None, Some(s)) => LayerRef::Name(s.to_string()),
            _ => return None,
        };
        let screen_name = cue.params.get("screen").and_then(|v| v.as_str());
        let slot = self.resolve_slot(screen_name, &layer_ref).ok()?;
        let screen = self.doc.screens.iter().find(|s| s.id == slot.screen)?;
        screen.layers.get(slot.layer).cloned()
    }

    fn apply_column_transition_to_cell(&self, col_cue: &Cue, cell: &mut Cue) {
        let col_dur = col_cue.timing.duration_us.or_else(|| {
            col_cue
                .params
                .get("transition_us")
                .and_then(|v| v.as_i64())
                .map(TimeUs)
        });
        let col_curve = col_cue
            .params
            .get("curve")
            .and_then(|v| serde_json::from_value::<Curve>(v.clone()).ok());

        if let Some(dur) = col_dur {
            if cell.kind == kinds::MEDIA {
                if let Ok(mut p) = parse::<MediaParams>(&cell.params) {
                    if p.transition.duration_us == TimeUs::ZERO && dur > TimeUs::ZERO {
                        p.transition.kind = TransitionKind::Dissolve;
                        p.transition.duration_us = dur;
                        if let Some(c) = col_curve {
                            p.transition.curve = c;
                        }
                        if let Ok(val) = serde_json::to_value(&p) {
                            cell.params = val;
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn exec_quiz_timer(&mut self, cue: &Cue) -> Result<bool, CommandError> {
        let p: crate::quiz_timer::QuizTimerParams =
            parse(&cue.params).map_err(CommandError::invalid)?;
        let slot = self.resolve_slot(p.screen.as_deref(), &p.layer)?;
        match p.action.as_str() {
            "stop" | "clear" => {
                self.quiz_timers.remove(&slot);
                self.timers.retain(|_, t| !matches!(t, crate::runner::Timer::QuizTick { slot: s, .. } if s == &slot));
                self.e.video.clear(&slot, sd_core::engines::Transition::Cut);
                self.release_slot(&slot);
                Ok(true)
            }
            _ => {
                let dur = TimeUs::from_secs(p.duration_sec as i64);
                self.clear_slot_for_timer(&slot, Some(&cue.id));
                let end_time = self.now() + dur;
                self.take_slot(&slot, &cue.id);
                self.quiz_timers.insert(
                    slot.clone(),
                    crate::runner::QuizTimerState {
                        cue_id: cue.id.clone(),
                        params: p.clone(),
                        remaining_sec: p.duration_sec,
                        duration_sec: p.duration_sec,
                        end_time,
                    },
                );
                self.render_quiz_timer(&cue.id, &slot, p.duration_sec);
                let next_tick = self.now() + TimeUs::from_millis(1000);
                self.schedule(
                    next_tick,
                    crate::runner::Timer::QuizTick {
                        cue: cue.id.clone(),
                        slot,
                        end_time,
                    },
                );
                Ok(false)
            }
        }
    }

    pub(crate) fn child_finished(&mut self, parent: &CueId, child: &CueId) {
        let Some((_, group)) = self.find_cue(parent) else {
            return;
        };
        let mode = parse::<GroupParams>(&group.params).unwrap_or_default().mode;
        let Some(run) = self.runs.get_mut(parent) else {
            return;
        };
        if !run.state.is_active() {
            return;
        }
        run.pending_children.retain(|c| c != child);
        let seq = run.seq.clone();
        if run.pending_children.is_empty() {
            self.finish_cue(parent, CueState::Finished);
            return;
        }
        if mode == GroupMode::Sequential {
            let next_id = run.pending_children[0].clone();
            if let Some(c) = group.children.iter().find(|c| c.id == next_id).cloned() {
                self.start_cue(&c, seq, Some(parent.clone()));
            }
        }
    }

    fn doc_slot_for(&self, target: &str) -> Result<LayerSlot, CommandError> {
        if target == "presenter" || target.is_empty() {
            return self.presenter.clone().ok_or_else(|| {
                CommandError::new(
                    ErrorCode::NotFound,
                    "no document is under control",
                    "Start a document cue or pick the controlled document.",
                )
            });
        }
        // `<screen>/<layer>` or an asset id / name of an open document.
        if let Some((s, l)) = target.split_once('/') {
            if let Ok(n) = l.parse::<usize>() {
                return self.resolve_slot(Some(s), &LayerRef::Number(n));
            }
        }
        self.docs
            .iter()
            .find(|(_, d)| {
                d.asset.as_str() == target
                    || self
                        .doc
                        .asset(&d.asset)
                        .is_some_and(|a| sd_model::entities::slug(a.display_name()) == target)
            })
            .map(|(s, _)| s.clone())
            .ok_or_else(|| CommandError::not_found("document", target))
    }

    /// DOC-32: ignore repeated clicker commands within the debounce window.
    fn debounced(&mut self, kind: &str, source: &CommandSource) -> bool {
        if matches!(
            source,
            CommandSource::Internal | CommandSource::Script | CommandSource::Plugin(_)
        ) {
            return false;
        }
        let now = self.now();
        let window = self.doc.project.settings.clicker_debounce_us;
        let hit = self
            .last_nav
            .as_ref()
            .is_some_and(|(k, t)| k == kind && now - *t < window);
        if !hit {
            self.last_nav = Some((kind.to_owned(), now));
        }
        hit
    }

    pub(crate) fn handle_media_command(
        &mut self,
        cmd: &C,
        source: &CommandSource,
    ) -> Result<(), CommandError> {
        match cmd {
            C::PlayerPlay {
                target,
                playlist,
                item,
            } => self.with_player(target, |p, c| p.play(c, playlist.as_deref(), item.as_ref())),
            C::PlayerPause { target, fade_us } => {
                self.with_player(target, |p, c| p.pause(c, *fade_us))
            }
            C::PlayerResume { target } => self.with_player(target, |p, c| p.resume(c)),
            C::PlayerStop {
                target,
                fade_us,
                hard,
            } => self.with_player(target, |p, c| p.stop(c, *fade_us, *hard)),
            C::PlayerNext { target, mode } => self.with_player(target, |p, c| p.next(c, *mode)),
            C::PlayerPrev { target, mode } => self.with_player(target, |p, c| p.prev(c, *mode)),
            C::PlayerSeek {
                target,
                position_us,
            } => self.with_player(target, |p, c| p.seek(c, *position_us)),
            C::PlayerMode {
                target,
                playlist,
                mode,
            } => self.with_player(target, |p, c| p.set_mode(c, playlist.as_deref(), *mode)),
            C::QueueAdd { target, item, next } => {
                self.with_player(target, |p, c| p.queue_add(c, item.clone(), *next))
            }
            C::QueueRemove { target, index } => {
                self.with_player(target, |p, c| p.queue_remove(c, *index))
            }
            C::QueueInsert {
                target,
                items,
                index,
            } => self.with_player(target, |p, c| p.queue_insert(c, items, *index)),
            C::QueueMove { target, from, to } => {
                self.with_player(target, |p, c| p.queue_move(c, *from, *to))
            }
            C::QueueClear { target } => self.with_player(target, |p, c| {
                p.queue_clear(c);
                Ok(())
            }),
            C::StopAfterCurrent { target, enabled } => self.with_player(target, |p, _| {
                p.set_stop_after_current(*enabled);
                Ok(())
            }),
            C::BusGain {
                target,
                db,
                ramp_us,
            } => {
                let id = self.bus_id(target)?;
                self.e.audio.set_bus_gain(
                    &id,
                    db.clamp(-144.0, 12.0),
                    Ramp::linear(ramp_us.unwrap_or(TimeUs::from_millis(20))),
                );
                if let Some((hub, _)) = &self.telemetry {
                    hub.bus_gains
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(id.to_string(), db.clamp(-144.0, 12.0));
                }
                Ok(())
            }
            C::BusMute { target, on } => {
                let id = self.bus_id(target)?;
                self.e.audio.set_bus_mute(&id, *on);
                Ok(())
            }
            C::BusSolo { target, on } => {
                let id = self.bus_id(target)?;
                self.e.audio.set_bus_solo(&id, *on);
                Ok(())
            }
            C::BusTestSignal { target, on, signal } => {
                let id = self.bus_id(target)?;
                self.e.audio.test_signal(&id, on.then_some(*signal));
                Ok(())
            }
            C::ScreenBlackout {
                target,
                on,
                fade_us,
            } => self.screen_action(
                target,
                ScreenAction::Blackout,
                *on,
                fade_us.unwrap_or(TimeUs::ZERO),
            ),
            C::ScreenFreeze { target, on } => {
                self.screen_action(target, ScreenAction::Freeze, *on, TimeUs::ZERO)
            }
            C::ScreenTestPattern { target, on } => {
                self.screen_action(target, ScreenAction::TestPattern, *on, TimeUs::ZERO)
            }
            C::LayerPlay { .. }
            | C::LayerPause { .. }
            | C::LayerResume { .. }
            | C::LayerClear { .. }
            | C::LayerSeek { .. }
            | C::LayerLoop { .. }
            | C::LayerTimer { .. } => self.layer_command(cmd),
            C::LayerOpacity {
                screen,
                layer,
                value,
                fade_us,
            } => {
                let slot = self.resolve_slot(Some(screen), &crate::layers::layer_ref(layer))?;
                self.e.video.set_opacity(
                    &slot,
                    value.clamp(0.0, 1.0),
                    Ramp::linear(fade_us.unwrap_or(TimeUs::ZERO)),
                );
                Ok(())
            }
            C::DocNext { target }
            | C::DocPrev { target }
            | C::DocFirst { target }
            | C::DocLast { target } => {
                if self.debounced(&cmd.kind(), source) {
                    return Ok(());
                }
                let slot = self.doc_slot_for(target)?;
                let nav = match cmd {
                    C::DocNext { .. } => Nav::Next,
                    C::DocPrev { .. } => Nav::Prev,
                    C::DocFirst { .. } => Nav::First,
                    _ => Nav::Last,
                };
                self.navigate(&slot, nav)
            }
            C::DocReload { target } => {
                let slot = self.doc_slot_for(target)?;
                let d = self
                    .docs
                    .get(&slot)
                    .ok_or_else(|| CommandError::invalid("no active presentation"))?;
                let asset = self.asset(&d.asset)?;
                let path = self.path(&asset)?;
                self.e
                    .docs
                    .reload(&asset.id, &path)
                    .map_err(|e| CommandError::invalid(e.to_string()))?;
                self.presentation_progress(&asset.id, 0., false);
                for d in self.docs.values_mut().filter(|d| d.asset == asset.id) {
                    d.edition.loading = true;
                }
                if let Some(d) = self.docs.get(&slot) {
                    self.emit(d.page_event(&slot));
                }
                Ok(())
            }
            C::DocGoto { target, page } => {
                let slot = self.doc_slot_for(target)?;
                self.navigate(&slot, Nav::Goto(*page))
            }
            C::DocBlack { target, on } => {
                let slot = self.doc_slot_for(target)?;
                self.navigate(&slot, Nav::Black(*on))
            }
            C::DocWhite { target, on } => {
                let slot = self.doc_slot_for(target)?;
                self.navigate(&slot, Nav::White(*on))
            }
            C::Action { name, .. } => Err(CommandError::new(
                ErrorCode::Unsupported,
                format!("action `{name}` is not registered"),
                "Enable the plugin that provides it.",
            )),
            other => Err(CommandError::invalid(format!(
                "`{}` is not a runtime command",
                other.kind()
            ))),
        }
    }

    fn with_player(
        &mut self,
        target: &str,
        f: impl FnOnce(
            &mut crate::player::PlayerController,
            &mut crate::player::PlayerCtx<'_>,
        ) -> Result<(), CommandError>,
    ) -> Result<(), CommandError> {
        let id = self.player_id(target)?;
        self.player_ctx_run(&id, f)
            .unwrap_or_else(|| Err(CommandError::not_found("player", target)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nav {
    Next,
    Prev,
    First,
    Last,
    Goto(u32),
    Black(Option<bool>),
    White(Option<bool>),
}

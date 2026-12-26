//! Media on layers outside the cue flow: the Screens workspace transport (`layer.*` runtime
//! commands, VID-11/12/14) and what is currently on every layer slot (cue- or operator-started)
//! for the UI. `layer.play` and `media` cues share one engine path: [`ShowRunner::show_media`].

use std::collections::HashMap;

use sd_core::engines::{LayerContent, LayerSlot, Ramp, Transition, VoiceId};
use sd_model::command::CommandPayload as C;
use sd_model::cue::CueState;
use sd_model::entities::{AssetKind, Curve};
use sd_model::ids::{AssetId, CueId};
use sd_model::{CommandError, Document, TimeUs};

use crate::params::{LayerRef, LoopSpec, MediaParams, TransitionKind, TransitionSpec};
use crate::runner::{ShowRunner, Timer};
use crate::video_sound::{AV_LEAD_ARMED, AV_LEAD_UNARMED, transition_fade};

/// What a layer slot shows (video / image started by a cue or by `layer.play`).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerMedia {
    pub asset: AssetId,
    /// Parameters it was started with (loop changes are written back here).
    pub params: MediaParams,
    pub is_video: bool,
    pub paused: bool,
    /// Paused by the global pause (RUN-04), resumed by "resume all".
    pub(crate) global_pause: bool,
    /// A non-looping video reached its end (last frame held / cleared by its on-end mode).
    pub finished: bool,
    /// Owning cue; `None` = started by the operator in the Screens workspace.
    pub cue: Option<CueId>,
    /// The video's own sound playing on a bus (VID-40); `None` = silent / muted / ended.
    pub audio: Option<VoiceId>,
    /// File the sound comes from (for one-time failure reports).
    pub(crate) audio_path: Option<std::path::PathBuf>,
}

/// `layer` argument of `layer.*` commands: 1-based number, else layer id or name.
pub(crate) fn layer_ref(s: &str) -> LayerRef {
    s.parse::<usize>()
        .map_or_else(|_| LayerRef::Name(s.to_owned()), LayerRef::Number)
}

/// Transition for an operator action: dissolve of `fade` (cut when zero / absent).
fn fade_transition(fade: Option<TimeUs>) -> Transition {
    match fade {
        Some(d) if d > TimeUs::ZERO => Transition::Dissolve(Ramp::new(d, Curve::Linear)),
        _ => Transition::Cut,
    }
}

impl ShowRunner {
    /// Show media on a slot — the single path for `media` cues and `layer.play`.
    /// A video's sound starts on its bus at the same planned time as the picture (VID-40,
    /// CLK-03); `armed` = decoder and sound were prepared (shorter lead).
    /// Returns `true` for still images.
    pub(crate) fn show_media(
        &mut self,
        slot: &LayerSlot,
        p: &MediaParams,
        cue: Option<&CueId>,
        armed: bool,
    ) -> Result<bool, CommandError> {
        let content = self.media_content(p)?;
        let is_image = matches!(content, LayerContent::Image { .. });
        let transition = p.transition.to_engine();
        let sound = match &content {
            LayerContent::Video { path, .. } => {
                let path = path.clone();
                let asset = self.doc.asset(&p.asset).cloned();
                asset.and_then(|a| self.video_voice_spec(p, &a, &path))
            }
            _ => None,
        };
        let lead = if armed {
            AV_LEAD_ARMED
        } else {
            AV_LEAD_UNARMED
        };
        let shown = if is_image {
            self.e.video.show(slot, content, transition)
        } else {
            self.e.video.show_at(slot, content, transition, lead)
        };
        shown.map_err(|e| CommandError::invalid(e.to_string()))?;
        // The previous content's sound goes with its picture (crossfades on a dissolve).
        self.stop_slot_audio(slot, transition_fade(transition));
        self.cancel_quiz_timer(slot);
        let audio_path = sound.as_ref().map(|s| s.path.clone());
        let at = self.now() + lead;
        let audio = sound.and_then(|s| self.start_video_sound(s, at));
        self.docs.remove(slot);
        self.layer_media.insert(
            slot.clone(),
            LayerMedia {
                asset: p.asset.clone(),
                params: p.clone(),
                is_video: !is_image,
                paused: false,
                global_pause: false,
                finished: false,
                cue: cue.cloned(),
                audio,
                audio_path,
            },
        );
        Ok(is_image)
    }

    /// Stop the countdown of a quiz timer on `slot` (new content replaces it): without this
    /// the next tick would paint the timer over the new picture.
    pub(crate) fn cancel_quiz_timer(&mut self, slot: &LayerSlot) {
        if self.quiz_timers.remove(slot).is_some() {
            self.timers
                .retain(|_, tm| !matches!(tm, Timer::QuizTick { slot: s, .. } if s == slot));
        }
    }

    /// Prepare `slot` for a quiz timer: whatever was on it (video and its sound, document,
    /// previous timer, owning cue other than `cue`) goes away.
    pub(crate) fn clear_slot_for_timer(&mut self, slot: &LayerSlot, cue: Option<&CueId>) {
        if self.slot_owner.contains_key(slot) && self.slot_owner.get(slot) != cue {
            self.release_slot(slot);
        } else {
            self.cancel_quiz_timer(slot);
        }
        self.remove_layer_media(slot, Ramp::INSTANT);
        if self.docs.remove(slot).is_some() && self.presenter.as_ref() == Some(slot) {
            self.presenter = None;
        }
        self.slide_fired.remove(slot);
    }

    /// The operator takes a slot away from the cue that owns it (the cue stops when it has
    /// nothing else running).
    pub(crate) fn release_slot(&mut self, slot: &LayerSlot) {
        self.cancel_quiz_timer(slot);
        let Some(prev) = self.slot_owner.remove(slot) else {
            return;
        };
        if let Some(r) = self.runs.get_mut(&prev) {
            r.slots.retain(|s| s != slot);
        }
        if self
            .runs
            .get(&prev)
            .is_some_and(|r| r.state.is_active() && r.voices.is_empty() && r.slots.is_empty())
        {
            self.set_state(&prev, CueState::Stopped);
        }
    }

    pub(crate) fn layer_command(&mut self, cmd: &C) -> Result<(), CommandError> {
        match cmd {
            C::LayerPlay {
                screen,
                layer,
                asset,
                looping,
                fade_us,
            } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                let a = self
                    .doc
                    .asset(asset)
                    .ok_or_else(|| CommandError::not_found("asset", asset.as_str()))?;
                if matches!(a.kind, AssetKind::Pdf | AssetKind::Pptx) {
                    let path = self.path(a)?;
                    let info = self
                        .e
                        .docs
                        .open(asset, &path)
                        .map_err(|e| CommandError::invalid(e.to_string()))?;
                    let total = info.map_or(0, |i| i.pages);
                    self.docs.insert(
                        slot.clone(),
                        crate::runner::DocState {
                            edition: Default::default(),
                            asset: asset.clone(),
                            page: 1,
                            total,
                            black: false,
                            white: false,
                            on_end: crate::params::DocEnd::default(),
                            owner: None,
                            page_transition: sd_core::engines::Transition::Cut,
                        },
                    );
                    self.release_slot(&slot);
                    self.remove_layer_media(&slot, Ramp::INSTANT);
                    self.slide_fired.remove(&slot);
                    self.presenter = Some(slot.clone());
                    if total > 0 {
                        self.show_page(&slot, sd_core::engines::Transition::Cut)?;
                    }
                    return Ok(());
                }
                if !matches!(a.kind, AssetKind::Video | AssetKind::Image) {
                    return Err(CommandError::invalid(format!(
                        "«{}» is not a video, image, or document",
                        a.display_name()
                    )));
                }
                let p = MediaParams {
                    asset: asset.clone(),
                    screen: Some(slot.screen.as_str().to_owned()),
                    layer: LayerRef::Number(slot.layer + 1),
                    transition: match fade_us {
                        Some(d) if *d > TimeUs::ZERO => TransitionSpec {
                            kind: TransitionKind::Dissolve,
                            duration_us: *d,
                            curve: Curve::Linear,
                        },
                        _ => TransitionSpec::default(),
                    },
                    looping: if *looping {
                        LoopSpec::Forever
                    } else {
                        LoopSpec::None
                    },
                    on_end: Default::default(),
                    in_us: TimeUs::ZERO,
                    out_us: None,
                    volume_db: 0.0,
                    mute: false,
                    bus: None,
                };
                self.release_slot(&slot);
                self.show_media(&slot, &p, None, false)?;
                Ok(())
            }
            C::LayerPause { screen, layer } | C::LayerResume { screen, layer } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                let pause = matches!(cmd, C::LayerPause { .. });
                self.pause_slot(&slot, pause);
                if let Some(m) = self.layer_media.get_mut(&slot) {
                    m.paused = pause;
                    m.global_pause = false;
                }
                Ok(())
            }
            C::LayerClear {
                screen,
                layer,
                fade_us,
            } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                let t = fade_transition(*fade_us);
                self.e.video.clear(&slot, t);
                self.release_slot(&slot);
                self.remove_layer_media(&slot, transition_fade(t));
                self.docs.remove(&slot);
                self.quiz_timers.remove(&slot);
                self.timers
                    .retain(|_, tm| !matches!(tm, Timer::QuizTick { slot: s, .. } if s == &slot));
                if self.presenter.as_ref() == Some(&slot) {
                    self.presenter = None;
                }
                Ok(())
            }
            C::LayerTimer {
                screen,
                layer,
                duration_sec,
            } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                let dur = (*duration_sec).max(1);
                self.clear_slot_for_timer(&slot, None);
                let end_time = self.now() + TimeUs::from_secs(dur as i64);
                let params = crate::quiz_timer::QuizTimerParams {
                    screen: Some(screen.clone()),
                    layer: LayerRef::Name(layer.clone()),
                    duration_sec: dur,
                    text_color: "#ffcc00".to_string(),
                    bg_color: "#181824ee".to_string(),
                    show_bg: true,
                    font_style: "digital".to_string(),
                    action: "start".to_string(),
                };
                let cue_id = sd_model::ids::CueId::new();
                self.quiz_timers.insert(
                    slot.clone(),
                    crate::runner::QuizTimerState {
                        cue_id: cue_id.clone(),
                        params,
                        remaining_sec: dur,
                        duration_sec: dur,
                        end_time,
                    },
                );
                self.render_quiz_timer(&cue_id, &slot, dur);
                let next_tick = self.now() + TimeUs::from_millis(1000);
                self.schedule(
                    next_tick,
                    Timer::QuizTick {
                        cue: cue_id,
                        slot,
                        end_time,
                    },
                );
                Ok(())
            }
            C::LayerSeek {
                screen,
                layer,
                position_us,
            } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                self.seek_slot(&slot, (*position_us).max(TimeUs::ZERO));
                if let Some(m) = self.layer_media.get_mut(&slot) {
                    m.finished = false;
                }
                Ok(())
            }
            C::LayerLoop { screen, layer, on } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                let Some(m) = self.layer_media.get(&slot).cloned() else {
                    return Err(CommandError::invalid("nothing is playing on this layer"));
                };
                if !m.is_video {
                    return Err(CommandError::invalid("only videos can loop"));
                }
                let mut p = m.params.clone();
                p.looping = if *on {
                    LoopSpec::Forever
                } else {
                    LoopSpec::None
                };
                if p.looping == m.params.looping {
                    return Ok(());
                }
                // Loop mode is part of the decoder setup: reopen at the current position
                // (the old picture stays until the new one has its first frame).
                let pos = self.e.video.position(&slot);
                p.transition = TransitionSpec::default();
                self.show_media(&slot, &p, m.cue.as_ref(), false)?;
                if let Some(pos) = pos {
                    self.seek_slot(&slot, pos);
                }
                if m.paused {
                    self.pause_slot(&slot, true);
                    if let Some(x) = self.layer_media.get_mut(&slot) {
                        x.paused = true;
                    }
                }
                Ok(())
            }
            other => Err(CommandError::invalid(format!(
                "`{}` is not a layer command",
                other.kind()
            ))),
        }
    }

    /// Media on a slot (UI, tests).
    pub fn layer_media(&self, slot: &LayerSlot) -> Option<&LayerMedia> {
        self.layer_media.get(slot)
    }

    /// Content on the slot ended (non-looping video).
    pub(crate) fn layer_finished(&mut self, slot: &LayerSlot) {
        if let Some(m) = self.layer_media.get_mut(slot) {
            m.finished = true;
        }
    }

    /// STOP ALL / panic: also clear what the operator started by hand.
    pub(crate) fn clear_manual_layers(&mut self, fade: Ramp) {
        let t = if fade.duration > TimeUs::ZERO {
            Transition::Dissolve(fade)
        } else {
            Transition::Cut
        };
        let manual: Vec<LayerSlot> = self
            .layer_media
            .iter()
            .filter(|(_, m)| m.cue.is_none())
            .map(|(s, _)| s.clone())
            .collect();
        for s in manual {
            self.e.video.clear(&s, t);
            self.remove_layer_media(&s, fade);
        }
    }

    /// Global pause / resume of operator-started layers (RUN-04).
    pub(crate) fn pause_manual_layers(&mut self, pause: bool) {
        let mut todo = Vec::new();
        for (s, m) in &mut self.layer_media {
            if m.cue.is_some() {
                continue;
            }
            if pause && !m.paused {
                m.paused = true;
                m.global_pause = true;
                todo.push(s.clone());
            } else if !pause && m.global_pause {
                m.paused = false;
                m.global_pause = false;
                todo.push(s.clone());
            }
        }
        for s in todo {
            self.pause_slot(&s, pause);
        }
    }

    /// Layers were reordered / removed or screens removed: move every slot-keyed runtime
    /// record with its layer (the video engine does the same, VID-10).
    pub(crate) fn remap_slots(&mut self, old: &Document, new: &Document) {
        let mut map: HashMap<LayerSlot, Option<LayerSlot>> = HashMap::new();
        for os in &old.screens {
            let slot = |layer: usize| LayerSlot {
                screen: os.id.clone(),
                layer,
            };
            match new.screens.iter().find(|s| s.id == os.id) {
                None => {
                    let used = self
                        .layer_media
                        .keys()
                        .chain(self.slot_owner.keys())
                        .chain(self.docs.keys())
                        .filter(|s| s.screen == os.id)
                        .map(|s| s.layer)
                        .max();
                    let n = used.map_or(0, |m| m + 1).max(os.layers.len());
                    for i in 0..n {
                        map.insert(slot(i), None);
                    }
                }
                Some(ns) => {
                    for (i, m) in os.layer_moves(ns).into_iter().enumerate() {
                        if m != Some(i) {
                            map.insert(slot(i), m.map(slot));
                        }
                    }
                }
            }
        }
        if map.is_empty() {
            return;
        }
        let remap = |s: &LayerSlot| map.get(s).cloned().unwrap_or_else(|| Some(s.clone()));
        // Stop audio and clear video for any layer slots being removed
        for (slot, lm) in &self.layer_media {
            if remap(slot).is_none() {
                if let Some(voice) = lm.audio {
                    self.e.audio.stop(voice, Ramp::INSTANT);
                }
                self.e.video.clear(slot, Transition::Cut);
            }
        }
        for slot in self.docs.keys() {
            if remap(slot).is_none() {
                self.e.video.clear(slot, Transition::Cut);
            }
        }
        for slot in self.quiz_timers.clone().keys() {
            if remap(slot).is_none() {
                self.e.video.clear(slot, Transition::Cut);
            }
        }
        for slot in self.slot_owner.clone().keys() {
            if remap(slot).is_none() {
                self.release_slot(slot);
            }
        }
        self.timers.retain(|_, tm| match tm {
            Timer::QuizTick { slot: s, .. } => remap(s).is_some(),
            _ => true,
        });
        fn rekey<V>(
            m: &mut HashMap<LayerSlot, V>,
            remap: &impl Fn(&LayerSlot) -> Option<LayerSlot>,
        ) {
            *m = std::mem::take(m)
                .into_iter()
                .filter_map(|(k, v)| remap(&k).map(|k| (k, v)))
                .collect();
        }
        for (slot, voice) in &self.slide_audio {
            if remap(slot).is_none()
                && let Some(v) = voice
            {
                self.e.audio.stop(*v, Ramp::INSTANT);
            }
        }
        rekey(&mut self.slide_audio, &remap);
        rekey(&mut self.slide_paused, &remap);
        rekey(&mut self.layer_media, &remap);
        rekey(&mut self.slot_owner, &remap);
        rekey(&mut self.docs, &remap);
        rekey(&mut self.quiz_timers, &remap);
        rekey(&mut self.slide_fired, &remap);
        self.presenter = self.presenter.as_ref().and_then(&remap);
        for r in self.runs.values_mut() {
            r.slots = r.slots.iter().filter_map(&remap).collect();
        }
    }

    /// Publish what is on every document layer as telemetry slot `layer.<layer id>`
    /// (`{asset, name, kind, position_us, duration_us, paused, loop, finished, cue, sound}`;
    /// `{}` = empty) for the Screens transport.
    pub(crate) fn publish_layer_telemetry(&mut self, hub: &sd_core::telemetry::TelemetryHub) {
        let mut now_published = std::collections::HashSet::new();
        for s in &self.doc.screens {
            for (i, l) in s.layers.iter().enumerate() {
                let slot = LayerSlot {
                    screen: s.id.clone(),
                    layer: i,
                };
                if let Some(timer_st) = self.quiz_timers.get(&slot) {
                    let key = format!("layer.{}", l.id.as_str());
                    let mins = timer_st.remaining_sec / 60;
                    let secs = timer_st.remaining_sec % 60;
                    hub.slot(&key).set(serde_json::json!({
                        "asset": "",
                        "name": format!("⏱ Timer {:02}:{:02}", mins, secs),
                        "kind": "timer",
                        "page": timer_st.remaining_sec,
                        "pages": timer_st.duration_sec,
                        "position_us": (timer_st.duration_sec.saturating_sub(timer_st.remaining_sec) as i64) * 1_000_000,
                        "duration_us": (timer_st.duration_sec as i64) * 1_000_000,
                        "paused": false,
                        "loop": false,
                        "finished": timer_st.remaining_sec == 0,
                    }));
                    now_published.insert(key);
                    continue;
                }
                if let Some(doc_st) = self.docs.get(&slot) {
                    let key = format!("layer.{}", l.id.as_str());
                    let asset = self.doc.asset(&doc_st.asset);
                    hub.slot(&key).set(serde_json::json!({
                        "asset": doc_st.asset.as_str(),
                        "name": asset.map(|a| a.display_name().to_owned()).unwrap_or_default(),
                        "kind": "document",
                        "page": doc_st.page,
                        "pages": doc_st.total,
                        "paused": false,
                        "loop": false,
                        "finished": false,
                    }));
                    now_published.insert(key);
                    continue;
                }
                let Some(m) = self.layer_media.get(&slot) else {
                    continue;
                };
                let key = format!("layer.{}", l.id.as_str());
                let asset = self.doc.asset(&m.asset);
                let cue = m
                    .cue
                    .as_ref()
                    .and_then(|c| self.doc.sequences.iter().find_map(|q| q.find(c)));
                hub.slot(&key).set(serde_json::json!({
                    "asset": m.asset.as_str(),
                    "name": asset.map(|a| a.display_name().to_owned()).unwrap_or_default(),
                    "kind": if m.is_video { "video" } else { "image" },
                    "position_us": self.e.video.position(&slot).map(TimeUs::as_micros),
                    "duration_us": asset
                        .and_then(|a| a.probe.duration_us)
                        .or_else(|| self.e.video.duration(&slot))
                        .map(TimeUs::as_micros),
                    "paused": m.paused,
                    "loop": m.params.looping != LoopSpec::None,
                    "finished": m.finished,
                    "cue": cue.map(|c| c.number.clone()).unwrap_or_default(),
                    "sound": m.audio.is_some(),
                }));
                now_published.insert(key);
            }
        }
        for gone in self.layer_published.difference(&now_published) {
            hub.slot(gone).set(serde_json::json!({}));
        }
        self.layer_published = now_published;
    }
}

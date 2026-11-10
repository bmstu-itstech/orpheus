//! Media on layers outside the cue flow: the Screens workspace transport (`layer.*` runtime
//! commands, VID-11/12/14) and what is currently on every layer slot (cue- or operator-started)
//! for the UI. `layer.play` and `media` cues share one engine path: [`ShowRunner::show_media`].

use std::collections::HashMap;

use sd_core::engines::{LayerContent, LayerSlot, Ramp, Transition};
use sd_model::command::CommandPayload as C;
use sd_model::cue::CueState;
use sd_model::entities::{AssetKind, Curve};
use sd_model::ids::{AssetId, CueId};
use sd_model::{CommandError, Document, TimeUs};

use crate::params::{LayerRef, LoopSpec, MediaParams, TransitionKind, TransitionSpec};
use crate::runner::ShowRunner;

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
    /// Returns `true` for still images.
    pub(crate) fn show_media(
        &mut self,
        slot: &LayerSlot,
        p: &MediaParams,
        cue: Option<&CueId>,
    ) -> Result<bool, CommandError> {
        let content = self.media_content(p)?;
        let is_image = matches!(content, LayerContent::Image { .. });
        self.e
            .video
            .show(slot, content, p.transition.to_engine())
            .map_err(|e| CommandError::invalid(e.to_string()))?;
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
            },
        );
        Ok(is_image)
    }

    /// The operator takes a slot away from the cue that owns it (the cue stops when it has
    /// nothing else running).
    fn release_slot(&mut self, slot: &LayerSlot) {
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
                if !matches!(a.kind, AssetKind::Video | AssetKind::Image) {
                    return Err(CommandError::invalid(format!(
                        "«{}» is not a video or an image",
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
                };
                self.release_slot(&slot);
                self.show_media(&slot, &p, None)?;
                Ok(())
            }
            C::LayerPause { screen, layer } | C::LayerResume { screen, layer } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                let pause = matches!(cmd, C::LayerPause { .. });
                if pause {
                    self.e.video.pause(&slot);
                } else {
                    self.e.video.resume(&slot);
                }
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
                self.e.video.clear(&slot, fade_transition(*fade_us));
                self.release_slot(&slot);
                self.layer_media.remove(&slot);
                self.docs.remove(&slot);
                if self.presenter.as_ref() == Some(&slot) {
                    self.presenter = None;
                }
                Ok(())
            }
            C::LayerSeek {
                screen,
                layer,
                position_us,
            } => {
                let slot = self.resolve_slot(Some(screen), &layer_ref(layer))?;
                self.e.video.seek(&slot, (*position_us).max(TimeUs::ZERO));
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
                self.show_media(&slot, &p, m.cue.as_ref())?;
                if let Some(pos) = pos {
                    self.e.video.seek(&slot, pos);
                }
                if m.paused {
                    self.e.video.pause(&slot);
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
            self.layer_media.remove(&s);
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
            if pause {
                self.e.video.pause(&s);
            } else {
                self.e.video.resume(&s);
            }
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
        fn rekey<V>(
            m: &mut HashMap<LayerSlot, V>,
            remap: &impl Fn(&LayerSlot) -> Option<LayerSlot>,
        ) {
            *m = std::mem::take(m)
                .into_iter()
                .filter_map(|(k, v)| remap(&k).map(|k| (k, v)))
                .collect();
        }
        rekey(&mut self.layer_media, &remap);
        rekey(&mut self.slot_owner, &remap);
        rekey(&mut self.docs, &remap);
        self.presenter = self.presenter.as_ref().and_then(&remap);
        for r in self.runs.values_mut() {
            r.slots = r.slots.iter().filter_map(&remap).collect();
        }
    }

    /// Publish what is on every document layer as telemetry slot `layer.<layer id>`
    /// (`{asset, name, kind, position_us, duration_us, paused, loop, finished, cue}`;
    /// `{}` = empty) for the Screens transport.
    pub(crate) fn publish_layer_telemetry(&mut self, hub: &sd_core::telemetry::TelemetryHub) {
        let mut now_published = std::collections::HashSet::new();
        for s in &self.doc.screens {
            for (i, l) in s.layers.iter().enumerate() {
                let slot = LayerSlot {
                    screen: s.id.clone(),
                    layer: i,
                };
                let Some(m) = self.layer_media.get(&slot) else {
                    continue;
                };
                let key = format!("layer.{}", l.id.as_str());
                let asset = self.doc.asset(&m.asset);
                let cue = m
                    .cue
                    .as_ref()
                    .and_then(|c| self.doc.main_cue_list().and_then(|q| q.find(c)));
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

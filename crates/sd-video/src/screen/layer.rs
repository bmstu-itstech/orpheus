//! Runtime state of one layer: current content, outgoing contents during a dissolve (VID-31),
//! opacity ramps, on-end behaviour (VID-13) and pause/resume.

use sd_core::engines::{LayerContent, LayerProps, OnEnd, Ramp, Transition};
use sd_model::TimeUs;
use sd_model::entities::Layer;

use crate::anim::Animated;
use crate::error::VideoError;
use crate::plan::{ItemInput, LayerInput};
use crate::source::{SourceStatus, VideoSource};
use crate::texture::Texture;

/// Something the layer wants the engine to report.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerNote {
    Finished,
    Failed(VideoError),
}

#[derive(Debug)]
pub struct Item {
    source: Box<dyn VideoSource>,
    weight: Animated,
    started: bool,
    finished: bool,
    fading_out: bool,
    on_end: OnEnd,
    last: Option<Texture>,
    /// Planned start on the render clock (CLK-03, `show_at`): playback is anchored here even
    /// if the source becomes ready later (it then starts at the position it should be at).
    start_at: Option<TimeUs>,
}

impl Item {
    pub fn new(content: &LayerContent, source: Box<dyn VideoSource>) -> Self {
        let on_end = match content {
            LayerContent::Video { on_end, .. } => *on_end,
            _ => OnEnd::Hold,
        };
        Self {
            source,
            weight: Animated::new(0.0),
            started: false,
            finished: false,
            fading_out: false,
            on_end,
            last: None,
            start_at: None,
        }
    }

    /// Anchor playback at `at` on the render clock (VID-40: in sync with the sound).
    pub fn starting_at(mut self, at: TimeUs) -> Self {
        self.start_at = Some(at);
        self
    }

    pub fn status(&mut self) -> SourceStatus {
        self.source.status()
    }
}

#[derive(Debug)]
struct Pending {
    item: Item,
    transition: Transition,
}

#[derive(Debug)]
pub struct LayerState {
    pub props: LayerProps,
    opacity: Animated,
    /// Document layer the props were last taken from.
    doc: Option<Layer>,
    /// Visible items, bottom to top; the last one is the current content.
    items: Vec<Item>,
    pending: Option<Pending>,
    paused: bool,
    /// Duration of the automatic fade for `OnEnd::FadeOut`.
    end_fade: TimeUs,
    /// Dropped frames of items that are gone (keeps the counter monotonic).
    dropped_retired: u64,
}

fn props_from_layer(l: &Layer) -> LayerProps {
    LayerProps {
        opacity: l.opacity,
        blend: l.blend,
        transform: l.transform.clone(),
        fit: l.transform.fit,
    }
}

impl LayerState {
    pub fn new(doc: Option<&Layer>, end_fade: TimeUs) -> Self {
        let props = doc.map(props_from_layer).unwrap_or_default();
        Self {
            opacity: Animated::new(props.opacity),
            props,
            doc: doc.cloned(),
            items: Vec::new(),
            pending: None,
            paused: false,
            end_fade,
            dropped_retired: 0,
        }
    }

    /// Re-read props from the document only when the document layer actually changed, so a
    /// runtime fade isn't reset by unrelated edits.
    pub fn sync_doc(&mut self, doc: Option<&Layer>, now: TimeUs) {
        if doc == self.doc.as_ref() {
            return;
        }
        if let Some(l) = doc {
            self.props = props_from_layer(l);
            self.opacity.ramp_to(now, l.opacity, Ramp::INSTANT);
        }
        self.doc = doc.cloned();
    }

    pub fn show(&mut self, item: Item, transition: Transition) {
        if let Some(p) = self.pending.take() {
            self.retire(&p.item);
        }
        self.pending = Some(Pending { item, transition });
    }

    pub fn clear(&mut self, transition: Transition, now: TimeUs) {
        if let Some(p) = self.pending.take() {
            self.retire(&p.item);
        }
        match transition {
            Transition::Cut => {
                let items = std::mem::take(&mut self.items);
                items.iter().for_each(|i| self.retire(i));
            }
            Transition::Dissolve(r) => {
                for it in &mut self.items {
                    it.weight.ramp_to(now, 0.0, r);
                }
            }
        }
    }

    pub fn pause(&mut self, now: TimeUs) {
        self.paused = true;
        for it in &mut self.items {
            if it.started {
                it.source.pause(now);
            } else {
                // Not started yet: starts on resume (the sound is re-anchored the same way).
                it.start_at = None;
            }
        }
        if let Some(p) = self.pending.as_mut() {
            p.item.start_at = None;
        }
    }

    pub fn resume(&mut self, now: TimeUs) {
        self.paused = false;
        for it in self.items.iter_mut().filter(|i| i.started) {
            it.source.play(now);
        }
    }

    /// Seek the current content (or the content about to appear) to a media position.
    pub fn seek(&mut self, position: TimeUs, now: TimeUs) {
        if let Some(p) = self.pending.as_mut() {
            p.item.source.seek(position, now);
            p.item.finished = false;
        } else if let Some(it) = self.items.last_mut() {
            it.source.seek(position, now);
            it.finished = false;
            if it.fading_out && it.on_end == OnEnd::FadeOut {
                it.fading_out = false;
                it.weight.ramp_to(now, 1.0, Ramp::INSTANT);
            }
        }
    }

    pub fn set_props(&mut self, props: &LayerProps, ramp: Ramp, now: TimeUs) {
        self.opacity
            .ramp_to(now, props.opacity.clamp(0.0, 1.0), ramp);
        self.props = props.clone();
    }

    pub fn set_opacity(&mut self, opacity: f32, ramp: Ramp, now: TimeUs) {
        let o = opacity.clamp(0.0, 1.0);
        self.opacity.ramp_to(now, o, ramp);
        self.props.opacity = o;
    }

    /// Returns `false` when the backend can't control embedded audio.
    pub fn set_volume(&mut self, volume_db: f32, ramp: Ramp) -> bool {
        match self.items.last_mut() {
            Some(it) => it.source.set_volume(volume_db, false, ramp),
            None => true,
        }
    }

    pub fn position(&self, now: TimeUs) -> Option<TimeUs> {
        self.items.last().and_then(|i| i.source.position(now))
    }

    /// Logical size of the current content — the size the layer transform fits onto the
    /// canvas (VID-10) — or `None` while the layer shows nothing. Read by the UI transform
    /// editor so its overlay matches what is drawn.
    pub fn content_size(&self, canvas: (u32, u32)) -> Option<(f32, f32)> {
        let it = self.items.last()?;
        let t = it.last.as_ref()?;
        Some(if it.source.fills_canvas() {
            (canvas.0 as f32, canvas.1 as f32)
        } else {
            (t.size().0 as f32, t.size().1 as f32)
        })
    }

    pub fn duration(&self) -> Option<TimeUs> {
        self.items
            .last()
            .and_then(|i| i.source.info())
            .and_then(|i| i.duration)
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_retired
            + self
                .items
                .iter()
                .map(|i| i.source.dropped_frames())
                .sum::<u64>()
    }

    fn retire(&mut self, it: &Item) {
        self.dropped_retired += it.source.dropped_frames();
    }

    /// Promote the pending content once it is ready (transition starts *now*, so a dissolve
    /// never fades from an empty frame while the decoder is still opening).
    fn update_pending(&mut self, now: TimeUs, notes: &mut Vec<LayerNote>) {
        let Some(p) = self.pending.as_mut() else {
            return;
        };
        match p.item.status() {
            SourceStatus::Loading => {}
            SourceStatus::Failed(e) => {
                notes.push(LayerNote::Failed(e));
                if let Some(p) = self.pending.take() {
                    self.retire(&p.item);
                }
            }
            SourceStatus::Ready => {
                let Some(Pending {
                    mut item,
                    transition,
                }) = self.pending.take()
                else {
                    return;
                };
                match transition {
                    Transition::Cut => {
                        let old = std::mem::take(&mut self.items);
                        old.iter().for_each(|i| self.retire(i));
                        item.weight = Animated::new(1.0);
                    }
                    Transition::Dissolve(r) => {
                        for it in &mut self.items {
                            it.weight.ramp_to(now, 0.0, r);
                        }
                        item.weight.ramp_to(now, 1.0, r);
                    }
                }
                self.items.push(item);
            }
        }
    }

    /// End-of-content handling for the current item (VID-13).
    fn update_end(&mut self, now: TimeUs, notes: &mut Vec<LayerNote>) {
        let end_fade = self.end_fade;
        let Some(cur) = self.items.last_mut() else {
            return;
        };
        if cur.on_end == OnEnd::FadeOut && !cur.fading_out {
            if let Some(rem) = cur.source.remaining(now) {
                if rem <= end_fade {
                    cur.fading_out = true;
                    cur.weight.ramp_to(now, 0.0, Ramp::linear(rem));
                }
            }
        }
        if cur.finished || !cur.source.is_finished(now) {
            return;
        }
        cur.finished = true;
        notes.push(LayerNote::Finished);
        match cur.on_end {
            OnEnd::Hold => {}
            OnEnd::FadeOut => {
                if !cur.fading_out {
                    // Duration unknown in advance: fade after the end, holding the last frame.
                    cur.fading_out = true;
                    cur.weight.ramp_to(now, 0.0, Ramp::linear(end_fade));
                }
            }
            OnEnd::Clear => self.clear(Transition::Cut, now),
        }
    }

    /// Advance to `now` and describe what to draw.
    pub fn update(
        &mut self,
        now: TimeUs,
        canvas: (u32, u32),
        notes: &mut Vec<LayerNote>,
    ) -> LayerInput {
        self.update_pending(now, notes);
        let paused = self.paused;
        for it in &mut self.items {
            if !it.started && !paused {
                it.source.play(it.start_at.unwrap_or(now));
                it.started = true;
            }
            if let Some(t) = it.source.frame_at(now) {
                it.last = Some(t);
            }
        }
        self.update_end(now, notes);
        // Drop items that have faded out completely.
        let (keep, gone): (Vec<Item>, Vec<Item>) = std::mem::take(&mut self.items)
            .into_iter()
            .partition(|i| i.weight.target() > 0.0 || i.weight.is_animating(now));
        gone.iter().for_each(|i| self.retire(i));
        self.items = keep;
        let items = self
            .items
            .iter()
            .filter_map(|it| {
                let t = it.last.as_ref()?;
                let content_size = if it.source.fills_canvas() {
                    (canvas.0 as f32, canvas.1 as f32)
                } else {
                    (t.size().0 as f32, t.size().1 as f32)
                };
                Some(ItemInput {
                    texture: t.id,
                    tex_size: t.size(),
                    content_size,
                    weight: it.weight.value(now),
                })
            })
            .collect();
        LayerInput {
            opacity: self.opacity.value(now),
            blend: self.props.blend,
            fit: self.props.fit,
            transform: self.props.transform.clone(),
            items,
        }
    }

    /// Textures referenced by the last `update`.
    pub fn textures(&self) -> impl Iterator<Item = &Texture> {
        self.items.iter().filter_map(|i| i.last.as_ref())
    }
}

#[cfg(test)]
#[path = "layer_tests.rs"]
mod tests;

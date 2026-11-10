//! `ScreenRenderer`: the complete, synchronous state of one screen. It is ticked with explicit
//! clock times, which makes it deterministic in tests; [`super::worker`] runs it on a thread.

use std::sync::Arc;

use sd_core::engines::{
    LayerContent, LayerProps, LayerSlot, Ramp, RgbaImage, Transition, VideoEvent,
};
use sd_model::TimeUs;
use sd_model::entities::Screen;

use super::layer::{Item, LayerNote, LayerState};
use crate::anim::Animated;
use crate::color::{Rgba, parse_color_or_black};
use crate::compositor::Compositor;
use crate::compositor::pattern::{PatternInfo, render_test_pattern};
use crate::plan::{RenderPlan, blackout_op, full_frame_quad, screen_plan};
use crate::source::{OpenParams, SourceFactory, SourceStatus, VideoSource};
use crate::texture::{Texture, TextureSet, solid_image};

/// Upper bound for layers created on demand (cues may address layers the document lacks).
pub const MAX_LAYERS: usize = 64;
/// Prepared (armed) sources kept per screen (VID-30, default look-ahead is 3).
const MAX_PREPARED: usize = 8;
/// Default `OnEnd::FadeOut` duration.
pub const DEFAULT_END_FADE: TimeUs = TimeUs::from_millis(1_000);

/// Commands for a screen (sent by the engine, applied at the render thread's clock time).
#[derive(Debug)]
pub enum ScreenCmd {
    Configure(Arc<Screen>, usize),
    Prepare(usize, LayerContent),
    Show(usize, LayerContent, Transition),
    /// Show with playback anchored at a render-clock time (CLK-03, VID-40).
    ShowAt(usize, LayerContent, Transition, TimeUs),
    Clear(usize, Transition),
    Pause(usize),
    Resume(usize),
    SetProps(usize, LayerProps, Ramp),
    SetOpacity(usize, f32, Ramp),
    SetVolume(usize, f32, Ramp),
    Seek(usize, TimeUs),
    Blackout(bool, Ramp),
    Freeze(bool),
    TestPattern(bool),
    Shutdown,
}

#[derive(Debug)]
struct Prepared {
    layer: usize,
    content: LayerContent,
    source: Box<dyn VideoSource>,
    reported: bool,
}

/// One rendered screen frame.
#[derive(Debug, Clone)]
pub struct RenderedFrame {
    pub image: RgbaImage,
    pub time: TimeUs,
    pub seq: u64,
}

#[derive(Debug)]
pub struct ScreenRenderer {
    screen: Arc<Screen>,
    number: usize,
    background: Rgba,
    layers: Vec<LayerState>,
    prepared: Vec<Prepared>,
    blackout: Animated,
    frozen: bool,
    held: Option<Texture>,
    test_pattern: bool,
    pattern: Option<Texture>,
    black: Option<RgbaImage>,
    factory: SourceFactory,
    compositor: Box<dyn Compositor>,
    events: Vec<VideoEvent>,
    seq: u64,
    volume_warned: bool,
}

impl ScreenRenderer {
    /// `number` is the 1-based screen number printed on the test pattern.
    pub fn new(
        screen: Arc<Screen>,
        number: usize,
        factory: SourceFactory,
        compositor: Box<dyn Compositor>,
    ) -> Self {
        let mut r = Self {
            background: parse_color_or_black(&screen.background),
            screen: Arc::clone(&screen),
            number,
            layers: Vec::new(),
            prepared: Vec::new(),
            blackout: Animated::new(0.0),
            frozen: false,
            held: None,
            test_pattern: false,
            pattern: None,
            black: None,
            factory,
            compositor,
            events: Vec::new(),
            seq: 0,
            volume_warned: false,
        };
        r.configure(screen, number, TimeUs::ZERO);
        r
    }

    pub fn screen(&self) -> &Arc<Screen> {
        &self.screen
    }

    pub fn size(&self) -> (u32, u32) {
        (self.screen.width.max(1), self.screen.height.max(1))
    }

    fn configure(&mut self, screen: Arc<Screen>, number: usize, now: TimeUs) {
        if (screen.width, screen.height) != (self.screen.width, self.screen.height)
            || screen.name != self.screen.name
            || number != self.number
        {
            self.pattern = None;
            self.black = None;
            self.held = None;
        }
        self.background = parse_color_or_black(&screen.background);
        self.follow_layer_moves(&screen);
        let want = screen.layers.len().max(self.layers.len()).min(MAX_LAYERS);
        while self.layers.len() < want {
            let doc = screen.layers.get(self.layers.len());
            self.layers.push(LayerState::new(doc, DEFAULT_END_FADE));
        }
        for (i, l) in self.layers.iter_mut().enumerate() {
            l.sync_doc(screen.layers.get(i), now);
        }
        self.screen = screen;
        self.number = number;
    }

    /// Layers were reordered/removed in the document: move runtime states (content, fades)
    /// with their document layer (matched by id) so the picture stays on its layer (VID-10).
    /// States of removed layers are dropped; layers beyond the document keep their index.
    fn follow_layer_moves(&mut self, new: &Screen) {
        let moves = self.screen.layer_moves(new);
        if moves.iter().enumerate().all(|(i, m)| *m == Some(i)) {
            return;
        }
        let target =
            |i: usize| -> Option<usize> { if i < moves.len() { moves[i] } else { Some(i) } };
        let n = new.layers.len().max(self.layers.len()).min(MAX_LAYERS);
        let mut out: Vec<Option<LayerState>> = (0..n).map(|_| None).collect();
        for (i, st) in std::mem::take(&mut self.layers).into_iter().enumerate() {
            if let Some(t) = target(i).filter(|t| *t < n) {
                if out[t].is_none() {
                    out[t] = Some(st);
                }
            }
        }
        self.layers = out
            .into_iter()
            .map(|o| o.unwrap_or_else(|| LayerState::new(None, DEFAULT_END_FADE)))
            .collect();
        self.prepared.retain_mut(|p| match target(p.layer) {
            Some(t) => {
                p.layer = t;
                true
            }
            None => false,
        });
    }

    fn layer(&mut self, idx: usize) -> Option<&mut LayerState> {
        if idx >= MAX_LAYERS {
            return None;
        }
        while self.layers.len() <= idx {
            self.layers.push(LayerState::new(None, DEFAULT_END_FADE));
        }
        self.layers.get_mut(idx)
    }

    fn slot(&self, layer: usize) -> LayerSlot {
        LayerSlot {
            screen: self.screen.id.clone(),
            layer,
        }
    }

    fn params(&self) -> OpenParams {
        OpenParams {
            canvas: self.size(),
            display_fps: self.screen.fps.max(1),
        }
    }

    fn open(&mut self, layer: usize, content: &LayerContent) -> Option<Box<dyn VideoSource>> {
        if let Some(i) = self
            .prepared
            .iter()
            .position(|p| p.layer == layer && &p.content == content)
        {
            return Some(self.prepared.remove(i).source);
        }
        match self.factory.open(content, self.params()) {
            Ok(s) => Some(s),
            Err(e) => {
                let slot = self.slot(layer);
                self.events.push(VideoEvent::ContentFailed {
                    slot,
                    error: format!("{e}. {}", e.hint()),
                });
                None
            }
        }
    }

    pub fn handle(&mut self, cmd: ScreenCmd, now: TimeUs) {
        match cmd {
            ScreenCmd::Configure(s, n) => self.configure(s, n, now),
            ScreenCmd::Prepare(l, c) => self.prepare(l, c),
            ScreenCmd::Show(l, c, t) => {
                if let Some(src) = self.open(l, &c) {
                    if let Some(layer) = self.layer(l) {
                        layer.show(Item::new(&c, src), t);
                    }
                }
            }
            ScreenCmd::ShowAt(l, c, t, at) => {
                if let Some(src) = self.open(l, &c) {
                    if let Some(layer) = self.layer(l) {
                        layer.show(Item::new(&c, src).starting_at(at), t);
                    }
                }
            }
            ScreenCmd::Clear(l, t) => self.with_layer(l, |x| x.clear(t, now)),
            ScreenCmd::Pause(l) => self.with_layer(l, |x| x.pause(now)),
            ScreenCmd::Resume(l) => self.with_layer(l, |x| x.resume(now)),
            ScreenCmd::SetProps(l, p, r) => self.with_layer(l, |x| x.set_props(&p, r, now)),
            ScreenCmd::SetOpacity(l, o, r) => self.with_layer(l, |x| x.set_opacity(o, r, now)),
            ScreenCmd::SetVolume(l, v, r) => {
                let ok = self.layer(l).is_none_or(|x| x.set_volume(v, r));
                if !ok && !self.volume_warned {
                    self.volume_warned = true;
                    tracing::info!(
                        "embedded video audio is played by the audio engine, not this backend (VID-40)"
                    );
                }
            }
            ScreenCmd::Seek(l, p) => self.with_layer(l, |x| x.seek(p, now)),
            ScreenCmd::Blackout(on, r) => self.blackout.ramp_to(now, if on { 1.0 } else { 0.0 }, r),
            ScreenCmd::Freeze(on) => self.frozen = on,
            ScreenCmd::TestPattern(on) => self.test_pattern = on,
            ScreenCmd::Shutdown => {}
        }
    }

    fn with_layer(&mut self, l: usize, f: impl FnOnce(&mut LayerState)) {
        if let Some(x) = self.layer(l) {
            f(x);
        }
    }

    fn prepare(&mut self, layer: usize, content: LayerContent) {
        if self
            .prepared
            .iter()
            .any(|p| p.layer == layer && p.content == content)
        {
            return;
        }
        match self.factory.open(&content, self.params()) {
            Ok(source) => {
                if self.prepared.len() >= MAX_PREPARED {
                    self.prepared.remove(0);
                }
                self.prepared.push(Prepared {
                    layer,
                    content,
                    source,
                    reported: false,
                });
            }
            Err(e) => {
                tracing::warn!("prepare failed: {e}");
                let slot = self.slot(layer);
                self.events.push(VideoEvent::Prepared { slot, ok: false });
            }
        }
    }

    /// Report prepared sources that became ready / failed; drop failed ones.
    fn poll_prepared(&mut self) {
        let id = self.screen.id.clone();
        let mut events = Vec::new();
        self.prepared.retain_mut(|p| {
            if p.reported {
                return true;
            }
            let slot = LayerSlot {
                screen: id.clone(),
                layer: p.layer,
            };
            match p.source.status() {
                SourceStatus::Loading => true,
                SourceStatus::Ready => {
                    p.reported = true;
                    // Pre-decode the first frame so show() is instant.
                    let _ = p.source.frame_at(TimeUs::ZERO);
                    events.push(VideoEvent::Prepared { slot, ok: true });
                    true
                }
                SourceStatus::Failed(e) => {
                    tracing::warn!("prepare failed: {e}");
                    events.push(VideoEvent::Prepared { slot, ok: false });
                    false
                }
            }
        });
        self.events.extend(events);
    }

    pub fn drain_events(&mut self) -> Vec<VideoEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn position(&self, layer: usize, now: TimeUs) -> Option<TimeUs> {
        self.layers.get(layer).and_then(|l| l.position(now))
    }

    pub fn positions(&self, now: TimeUs) -> Vec<Option<TimeUs>> {
        self.layers.iter().map(|l| l.position(now)).collect()
    }

    /// Content size of every layer (see [`LayerState::content_size`]).
    pub fn content_sizes(&self) -> Vec<Option<(f32, f32)>> {
        let canvas = self.size();
        self.layers.iter().map(|l| l.content_size(canvas)).collect()
    }

    /// Duration of the current content of every layer (`None` = still / unknown).
    pub fn durations(&self) -> Vec<Option<TimeUs>> {
        self.layers.iter().map(LayerState::duration).collect()
    }

    /// Frames dropped by sources (decoder late / skipped).
    pub fn source_dropped(&self) -> u64 {
        self.layers.iter().map(LayerState::dropped_frames).sum()
    }

    pub fn state_flags(&self, now: TimeUs) -> (f32, bool, bool) {
        (self.blackout.value(now), self.frozen, self.test_pattern)
    }

    fn pattern_texture(&mut self) -> Texture {
        if let Some(t) = &self.pattern {
            return t.clone();
        }
        let (w, h) = self.size();
        let t = Texture::new(render_test_pattern(&PatternInfo {
            number: self.number,
            name: self.screen.name.clone(),
            width: w,
            height: h,
            fps: self.screen.fps,
        }));
        self.pattern = Some(t.clone());
        t
    }

    /// Advance all layers to `now` and build the content plan.
    fn content_plan(&mut self, now: TimeUs, textures: &mut TextureSet) -> RenderPlan {
        let size = self.size();
        let mut notes = Vec::new();
        let mut inputs = Vec::with_capacity(self.layers.len());
        for (i, l) in self.layers.iter_mut().enumerate() {
            let input = l.update(now, size, &mut notes);
            l.textures().for_each(|t| textures.insert(t));
            for n in notes.drain(..) {
                let slot = LayerSlot {
                    screen: self.screen.id.clone(),
                    layer: i,
                };
                self.events.push(match n {
                    LayerNote::Finished => VideoEvent::ContentFinished { slot },
                    LayerNote::Failed(e) => VideoEvent::ContentFailed {
                        slot,
                        error: format!("{e}. {}", e.hint()),
                    },
                });
            }
            inputs.push(input);
        }
        let override_tex = if self.test_pattern {
            Some(self.pattern_texture())
        } else if self.frozen {
            self.held.clone()
        } else {
            None
        };
        match override_tex {
            Some(t) => {
                textures.insert(&t);
                RenderPlan {
                    width: size.0,
                    height: size.1,
                    background: crate::color::BLACK,
                    ops: vec![crate::plan::DrawOp::Quad(full_frame_quad(
                        t.id,
                        t.size(),
                        size,
                    ))],
                }
            }
            None => screen_plan(size.0, size.1, self.background, &inputs),
        }
    }

    /// Render the frame for clock time `now`.
    pub fn render(&mut self, now: TimeUs) -> RenderedFrame {
        self.poll_prepared();
        let size = self.size();
        let mut textures = TextureSet::new();
        let plan = self.content_plan(now, &mut textures);
        let level = self.blackout.value(now);
        let image = if level >= 1.0 {
            self.black
                .get_or_insert_with(|| solid_image(size.0, size.1, crate::color::BLACK))
                .clone()
        } else {
            let content = self.compositor.compose(&plan, &textures);
            if !self.frozen && !self.test_pattern {
                self.held = Some(Texture::new(content.clone()));
            }
            match blackout_op(level) {
                None => content,
                Some(op) => {
                    let base = Texture::new(content);
                    let mut set = TextureSet::new();
                    set.insert(&base);
                    let post = RenderPlan {
                        width: size.0,
                        height: size.1,
                        background: crate::color::BLACK,
                        ops: vec![
                            crate::plan::DrawOp::Quad(full_frame_quad(base.id, size, size)),
                            op,
                        ],
                    };
                    self.compositor.compose(&post, &set)
                }
            }
        };
        self.seq += 1;
        RenderedFrame {
            image,
            time: now,
            seq: self.seq,
        }
    }
}

#[cfg(test)]
#[path = "renderer_tests.rs"]
mod tests;

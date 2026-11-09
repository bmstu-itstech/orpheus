//! Outputs (§12.2, VID-03/04): the engine composes screens; whoever owns the physical windows
//! (the Qt UI) implements [`OutputSink`] and reports presence and pixel size back.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use sd_core::engines::RgbaImage;
use sd_model::TimeUs;
use sd_model::entities::{OutputKind, Outputs, Screen, ScreenMapping};
use sd_model::ids::{OutputId, ScreenId};

use crate::compositor::Compositor;
use crate::plan::{is_identity_output, output_plan};
use crate::texture::{Texture, TextureSet};

/// A finished frame for one output window.
#[derive(Debug, Clone)]
pub struct OutputFrame {
    pub image: RgbaImage,
    pub screen: ScreenId,
    /// Frame number of the screen.
    pub seq: u64,
    /// Render clock time the frame was composed for.
    pub time: TimeUs,
}

/// Implemented by the window owner (UI). Called from screen render threads: must not block —
/// typically store the frame in a "latest wins" slot and request a repaint at the next vsync.
pub trait OutputSink: Send + Sync {
    fn present(&self, output: &OutputId, frame: OutputFrame);
}

/// Sink that drops everything (headless runs).
#[derive(Debug, Default)]
pub struct NullSink;

impl OutputSink for NullSink {
    fn present(&self, _output: &OutputId, _frame: OutputFrame) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputState {
    pub enabled: bool,
    pub present: bool,
    /// Window size in pixels, once reported; until then the screen size is used.
    pub size: Option<(u32, u32)>,
}

/// Shared table of display outputs (written by the engine, read by render threads).
#[derive(Debug, Default)]
pub struct OutputRegistry {
    map: RwLock<HashMap<OutputId, OutputState>>,
}

impl OutputRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Sync with the project's outputs; keeps presence/size of known ones.
    pub fn configure(&self, outputs: &Outputs) {
        let mut m = self.map.write().unwrap_or_else(|e| e.into_inner());
        let mut next = HashMap::new();
        for o in outputs
            .outputs
            .iter()
            .filter(|o| o.kind == OutputKind::Display)
        {
            let prev = m.get(&o.id).cloned();
            next.insert(
                o.id.clone(),
                OutputState {
                    enabled: o.enabled,
                    present: prev.as_ref().is_none_or(|p| p.present),
                    size: prev.and_then(|p| p.size),
                },
            );
        }
        *m = next;
    }

    /// Returns `true` if presence changed.
    pub fn set_present(&self, id: &OutputId, present: bool) -> bool {
        let mut m = self.map.write().unwrap_or_else(|e| e.into_inner());
        let st = m.entry(id.clone()).or_insert(OutputState {
            enabled: true,
            present: !present,
            size: None,
        });
        let changed = st.present != present;
        st.present = present;
        changed
    }

    pub fn set_size(&self, id: &OutputId, w: u32, h: u32) {
        let mut m = self.map.write().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = m.get_mut(id) {
            st.size = Some((w.max(1), h.max(1)));
        }
    }

    pub fn get(&self, id: &OutputId) -> Option<OutputState> {
        self.map
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    /// Outputs that should receive frames (known, enabled and present).
    fn active(&self, id: &OutputId) -> Option<OutputState> {
        self.get(id).filter(|s| s.enabled && s.present)
    }
}

/// Outputs a screen maps to (deduplicated, in mapping order).
pub fn mapped_outputs(screen: &Screen) -> Vec<OutputId> {
    let mut v: Vec<OutputId> = Vec::new();
    for m in &screen.mappings {
        if !v.contains(&m.output) {
            v.push(m.output.clone());
        }
    }
    v
}

/// Produces per-output frames from a screen frame (VID-04) and hands them to the sink.
#[derive(Debug)]
pub struct OutputRouter {
    compositor: Box<dyn Compositor>,
}

impl OutputRouter {
    pub fn new(compositor: Box<dyn Compositor>) -> Self {
        Self { compositor }
    }

    /// Returns the number of outputs presented to.
    pub fn route(
        &mut self,
        screen: &Screen,
        frame: &RgbaImage,
        seq: u64,
        time: TimeUs,
        registry: &OutputRegistry,
        sink: &dyn OutputSink,
    ) -> usize {
        let screen_size = (frame.width, frame.height);
        let mut tex: Option<Texture> = None;
        let mut n = 0;
        for out in mapped_outputs(screen) {
            let Some(state) = registry.active(&out) else {
                continue;
            };
            let maps: Vec<&ScreenMapping> =
                screen.mappings.iter().filter(|m| m.output == out).collect();
            let out_size = state.size.unwrap_or(screen_size);
            let image = if is_identity_output(screen_size, out_size, &maps) {
                frame.clone()
            } else {
                let t = tex.get_or_insert_with(|| Texture::new(frame.clone()));
                let mut set = TextureSet::new();
                set.insert(t);
                self.compositor
                    .compose(&output_plan(t.id, screen_size, out_size, &maps), &set)
            };
            sink.present(
                &out,
                OutputFrame {
                    image,
                    screen: screen.id.clone(),
                    seq,
                    time,
                },
            );
            n += 1;
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use sd_model::entities::{FitMode, Output, Rect};

    use super::*;
    use crate::compositor::CpuCompositor;
    use crate::texture::solid_image;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(OutputId, OutputFrame)>>);
    impl OutputSink for Capture {
        fn present(&self, output: &OutputId, frame: OutputFrame) {
            self.0.lock().unwrap().push((output.clone(), frame));
        }
    }

    fn display(id: &str) -> Output {
        Output {
            id: OutputId::from_raw(id),
            kind: OutputKind::Display,
            device_id: String::new(),
            name: id.into(),
            latency_ms: 0.0,
            enabled: true,
            fallback_to_default: false,
            extra: Default::default(),
        }
    }

    #[test]
    fn vid_03_04_one_screen_to_many_outputs_skips_missing() {
        let mut screen = Screen::new("S", 40, 20, 30);
        for (id, src) in [
            ("a", Rect::UNIT),
            (
                "b",
                Rect {
                    x: 0.5,
                    y: 0.0,
                    w: 0.5,
                    h: 1.0,
                },
            ),
            ("c", Rect::UNIT),
        ] {
            screen.mappings.push(ScreenMapping {
                output: OutputId::from_raw(id),
                src,
                dst: Rect::UNIT,
                fit: FitMode::Fit,
                warp: None,
            });
        }
        let reg = OutputRegistry::new();
        reg.configure(&Outputs {
            outputs: vec![display("a"), display("b"), display("c")],
            extra: Default::default(),
        });
        assert!(reg.set_present(&OutputId::from_raw("c"), false));
        assert!(!reg.set_present(&OutputId::from_raw("c"), false));
        reg.set_size(&OutputId::from_raw("b"), 20, 20);
        let sink = Capture::default();
        let frame = solid_image(40, 20, [9, 9, 9, 255]);
        let mut router = OutputRouter::new(Box::new(CpuCompositor::new()));
        assert_eq!(router.route(&screen, &frame, 7, TimeUs(1), &reg, &sink), 2);
        let got = sink.0.lock().unwrap();
        assert_eq!(got[0].0.as_str(), "a");
        assert!(
            Arc::ptr_eq(&got[0].1.image.pixels, &frame.pixels),
            "identity fast path"
        );
        assert_eq!((got[1].1.image.width, got[1].1.image.height), (20, 20));
        // Half of a 40×20 screen = 20×20 → fills the 20×20 output exactly.
        assert!(got[1].1.image.pixels.chunks(4).all(|p| p == [9, 9, 9, 255]));
        assert_eq!(got[1].1.seq, 7);
    }
}

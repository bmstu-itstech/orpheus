//! A video engine that accepts everything and shows nothing — for headless runs until a real
//! output is attached (and for machines without displays).

use std::collections::HashMap;
use std::sync::Arc;

use sd_core::engines::*;
use sd_model::TimeUs;
use sd_model::entities::{Outputs, Screen};
use sd_model::ids::ScreenId;

#[derive(Debug, Default)]
pub struct NullVideo {
    shown: HashMap<LayerSlot, String>,
}

impl NullVideo {
    pub fn shown(&self) -> &HashMap<LayerSlot, String> {
        &self.shown
    }
}

impl VideoEngine for NullVideo {
    fn configure(&mut self, _s: &[Arc<Screen>], _o: &Outputs) -> Result<(), EngineError> {
        Ok(())
    }
    fn prepare(&mut self, _s: &LayerSlot, _c: &LayerContent) -> Result<(), EngineError> {
        Ok(())
    }
    fn show(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        _t: Transition,
    ) -> Result<(), EngineError> {
        let d = match &content {
            LayerContent::Video { path, .. } | LayerContent::Image { path } => {
                path.display().to_string()
            }
            LayerContent::Raster { key, .. } => key.clone(),
            LayerContent::Color { rgba } => rgba.clone(),
        };
        self.shown.insert(slot.clone(), d);
        Ok(())
    }
    fn clear(&mut self, slot: &LayerSlot, _t: Transition) {
        self.shown.remove(slot);
    }
    fn pause(&mut self, _s: &LayerSlot) {}
    fn resume(&mut self, _s: &LayerSlot) {}
    fn set_props(&mut self, _s: &LayerSlot, _p: &LayerProps, _r: Ramp) {}
    fn set_opacity(&mut self, _s: &LayerSlot, _o: f32, _r: Ramp) {}
    fn set_volume(&mut self, _s: &LayerSlot, _v: f32, _r: Ramp) {}
    fn blackout(&mut self, _s: &ScreenId, _on: bool, _r: Ramp) {}
    fn freeze(&mut self, _s: &ScreenId, _on: bool) {}
    fn test_pattern(&mut self, _s: &ScreenId, _on: bool) {}
    fn position(&self, _s: &LayerSlot) -> Option<TimeUs> {
        None
    }
    fn poll(&mut self) -> Vec<VideoEvent> {
        Vec::new()
    }
}

//! Preview frames (VID-06) and diagnostics (VID-32) published by render threads into
//! "latest value wins" slots (`sd_core::telemetry::Slot`) that the UI samples at its own rate.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use sd_core::engines::RgbaImage;
use sd_core::telemetry::Slot;
use sd_model::TimeUs;
use sd_model::ids::ScreenId;

/// Downscaled copy of a screen frame (GL-01: previews never re-render at full size).
#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub screen: ScreenId,
    pub image: RgbaImage,
    pub seq: u64,
    pub time: TimeUs,
}

/// Data for the diagnostics overlay (VID-32).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ScreenDiagnostics {
    pub screen: String,
    pub target_fps: u32,
    /// Measured render rate over the last second.
    pub fps: f32,
    /// Mean compose+route time per frame over the last second, ms.
    pub frame_ms: f32,
    /// Worst frame time over the last second, ms.
    pub frame_ms_max: f32,
    /// Render ticks missed because a frame took too long.
    pub render_dropped: u64,
    /// Frames dropped by decoders (late or skipped video frames).
    pub decoder_dropped: u64,
    pub frames: u64,
    pub blackout: f32,
    pub frozen: bool,
    pub test_pattern: bool,
    pub compositor: String,
}

impl ScreenDiagnostics {
    pub fn dropped_total(&self) -> u64 {
        self.render_dropped + self.decoder_dropped
    }
}

/// Per-screen slots, created on demand.
#[derive(Debug, Default)]
pub struct PreviewHub {
    previews: RwLock<HashMap<ScreenId, Arc<Slot<PreviewFrame>>>>,
    diagnostics: RwLock<HashMap<ScreenId, Arc<Slot<ScreenDiagnostics>>>>,
}

fn slot_in<T>(m: &RwLock<HashMap<ScreenId, Arc<Slot<T>>>>, id: &ScreenId) -> Arc<Slot<T>> {
    if let Some(s) = m.read().unwrap_or_else(|e| e.into_inner()).get(id) {
        return Arc::clone(s);
    }
    let mut w = m.write().unwrap_or_else(|e| e.into_inner());
    Arc::clone(w.entry(id.clone()).or_default())
}

impl PreviewHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub fn preview_slot(&self, id: &ScreenId) -> Arc<Slot<PreviewFrame>> {
        slot_in(&self.previews, id)
    }
    pub fn diagnostics_slot(&self, id: &ScreenId) -> Arc<Slot<ScreenDiagnostics>> {
        slot_in(&self.diagnostics, id)
    }
    /// Latest preview of a screen.
    pub fn preview(&self, id: &ScreenId) -> Option<Arc<PreviewFrame>> {
        self.previews
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .and_then(|s| s.get())
    }
    pub fn diagnostics(&self, id: &ScreenId) -> Option<Arc<ScreenDiagnostics>> {
        self.diagnostics
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .and_then(|s| s.get())
    }
    pub fn remove(&self, id: &ScreenId) {
        self.previews
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        self.diagnostics
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }
}

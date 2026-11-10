//! [`SdVideoEngine`]: the `VideoEngine` implementation. Every trait method only validates and
//! sends a message to the screen's render thread (non-blocking, ARC-12); results come back
//! through `poll()`.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use sd_core::clock::{MonotonicClock, TimeSource};
use sd_core::engines::{
    EngineError, LayerContent, LayerProps, LayerSlot, Ramp, Transition, VideoEngine, VideoEvent,
};
use sd_core::telemetry::{Slot, TelemetryHub};
use sd_model::TimeUs;
use sd_model::entities::{Outputs, Screen};
use sd_model::event::DeviceStatus;
use sd_model::ids::{OutputId, ScreenId};

use crate::color::parse_color;
use crate::compositor::{Compositor, CpuCompositor};
use crate::error::VideoError;
use crate::output::{OutputRegistry, OutputRouter, OutputSink};
use crate::preview::{PreviewFrame, PreviewHub, ScreenDiagnostics};
use crate::screen::worker::{PreviewSettings, WorkerCtx, run};
use crate::screen::{ScreenCmd, ScreenRenderer};
use crate::source::SourceFactory;
use crate::source::ffmpeg::FfmpegConfig;
use crate::source::image::{CacheStats, DEFAULT_IMAGE_BUDGET, ImageCache};

/// Largest accepted canvas edge.
pub const MAX_CANVAS: u32 = 8192;

/// Engine construction parameters.
#[derive(Clone)]
pub struct VideoEngineConfig {
    /// Render clock (the app passes the master clock, CLK-02).
    pub clock: Arc<dyn TimeSource>,
    pub ffmpeg: FfmpegConfig,
    /// Decoded image cache budget in bytes (VID-34).
    pub image_budget: usize,
    pub preview: PreviewSettings,
    /// Optional telemetry hub; diagnostics are published as `video.screen.<id>`.
    pub telemetry: Option<Arc<TelemetryHub>>,
    /// Creates a compositor per render thread (CPU by default; a GPU one later).
    pub compositor: fn() -> Box<dyn Compositor>,
}

fn cpu_compositor() -> Box<dyn Compositor> {
    Box::new(CpuCompositor::new())
}

impl Default for VideoEngineConfig {
    fn default() -> Self {
        Self {
            clock: Arc::new(MonotonicClock::new()),
            ffmpeg: FfmpegConfig::detect(),
            image_budget: DEFAULT_IMAGE_BUDGET,
            preview: PreviewSettings::default(),
            telemetry: None,
            compositor: cpu_compositor,
        }
    }
}

impl std::fmt::Debug for VideoEngineConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VideoEngineConfig")
            .field("ffmpeg", &self.ffmpeg)
            .field("image_budget", &self.image_budget)
            .field("preview", &self.preview)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct ScreenHandle {
    tx: Sender<ScreenCmd>,
    thread: Option<JoinHandle<()>>,
    positions: Arc<Slot<Vec<Option<TimeUs>>>>,
    durations: Arc<Slot<Vec<Option<TimeUs>>>>,
}

impl ScreenHandle {
    fn shutdown(&mut self) {
        let _ = self.tx.send(ScreenCmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub struct SdVideoEngine {
    cfg: VideoEngineConfig,
    factory: SourceFactory,
    sink: Arc<dyn OutputSink>,
    registry: Arc<OutputRegistry>,
    hub: Arc<PreviewHub>,
    screens: HashMap<ScreenId, ScreenHandle>,
    events_tx: Sender<VideoEvent>,
    events_rx: Receiver<VideoEvent>,
}

impl std::fmt::Debug for SdVideoEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SdVideoEngine")
            .field("screens", &self.screens.len())
            .finish_non_exhaustive()
    }
}

impl SdVideoEngine {
    /// Creates the engine. `sink` receives finished output frames (implemented by the UI).
    pub fn new(cfg: VideoEngineConfig, sink: Arc<dyn OutputSink>) -> Self {
        let images = ImageCache::new(cfg.image_budget);
        let factory = SourceFactory::new(images, cfg.ffmpeg.clone());
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        Self {
            cfg,
            factory,
            sink,
            registry: OutputRegistry::new(),
            hub: PreviewHub::new(),
            screens: HashMap::new(),
            events_tx,
            events_rx,
        }
    }

    /// Shared preview/diagnostics slots (hand this to the UI).
    pub fn preview_hub(&self) -> Arc<PreviewHub> {
        Arc::clone(&self.hub)
    }

    pub fn preview(&self, screen: &ScreenId) -> Option<Arc<PreviewFrame>> {
        self.hub.preview(screen)
    }

    pub fn diagnostics(&self, screen: &ScreenId) -> Option<Arc<ScreenDiagnostics>> {
        self.hub.diagnostics(screen)
    }

    pub fn image_cache_stats(&self) -> CacheStats {
        self.factory.images.stats()
    }

    /// Called by the window owner when a monitor/output appears or disappears (VID-03, §8.7).
    /// Missing outputs stop receiving frames; the others keep running.
    pub fn set_output_present(&mut self, output: &OutputId, present: bool, message: &str) {
        if self.registry.set_present(output, present) {
            let status = if present {
                DeviceStatus::Ok
            } else {
                DeviceStatus::Missing
            };
            let _ = self.events_tx.send(VideoEvent::Output {
                output: output.clone(),
                status,
                message: message.to_owned(),
            });
        }
    }

    /// Cloneable UI handle (presence, sizes, previews) — see `sd_core::engines::VideoOutputs`.
    pub fn outputs_handle(&self) -> Arc<dyn sd_core::engines::VideoOutputs> {
        Arc::new(OutputsHandle {
            registry: Arc::clone(&self.registry),
            hub: Arc::clone(&self.hub),
            events_tx: self.events_tx.clone(),
        })
    }

    /// Window size of an output in pixels (frames are produced at this size, VID-04).
    pub fn set_output_size(&self, output: &OutputId, width: u32, height: u32) {
        self.registry.set_size(output, width, height);
    }

    fn spawn_screen(
        &mut self,
        screen: Arc<Screen>,
        number: usize,
    ) -> Result<ScreenHandle, VideoError> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let positions = Arc::new(Slot::default());
        let durations = Arc::new(Slot::default());
        let renderer = ScreenRenderer::new(
            Arc::clone(&screen),
            number,
            self.factory.clone(),
            (self.cfg.compositor)(),
        );
        let output_compositor = (self.cfg.compositor)();
        let ctx = WorkerCtx {
            rx,
            events: self.events_tx.clone(),
            clock: Arc::clone(&self.cfg.clock),
            sink: Arc::clone(&self.sink),
            registry: Arc::clone(&self.registry),
            compositor_name: output_compositor.name().to_owned(),
            router: OutputRouter::new(output_compositor),
            preview: self.hub.preview_slot(&screen.id),
            diagnostics: self.hub.diagnostics_slot(&screen.id),
            positions: Arc::clone(&positions),
            durations: Arc::clone(&durations),
            telemetry: self.cfg.telemetry.clone(),
            preview_settings: self.cfg.preview,
        };
        let thread = std::thread::Builder::new()
            .name(format!("sd-video-screen-{number}"))
            .spawn(move || run(renderer, ctx))
            .map_err(|e| {
                VideoError::BackendUnavailable(format!("cannot spawn render thread: {e}"))
            })?;
        Ok(ScreenHandle {
            tx,
            thread: Some(thread),
            positions,
            durations,
        })
    }

    fn send(&self, screen: &ScreenId, cmd: ScreenCmd) -> Result<(), EngineError> {
        let h = self.screens.get(screen).ok_or(EngineError::UnknownHandle)?;
        h.tx.send(cmd).map_err(|_| VideoError::ShutDown.into())
    }

    fn send_quiet(&self, screen: &ScreenId, cmd: ScreenCmd) {
        if let Err(e) = self.send(screen, cmd) {
            tracing::debug!(screen = %screen, "video command dropped: {e}");
        }
    }

    /// Cheap synchronous checks so obvious mistakes fail at the call site.
    fn validate(&self, content: &LayerContent) -> Result<(), EngineError> {
        match content {
            LayerContent::Color { rgba } => parse_color(rgba).map(|_| ()).map_err(Into::into),
            LayerContent::Video { .. } if self.cfg.ffmpeg.paths.is_none() => {
                Err(VideoError::FfmpegMissing.into())
            }
            _ => Ok(()),
        }
    }
}

fn check_screen(s: &Screen) -> Result<(), EngineError> {
    if s.width == 0 || s.height == 0 || s.width > MAX_CANVAS || s.height > MAX_CANVAS {
        return Err(EngineError::Unsupported(format!(
            "screen {}: size {}x{} must be 1..={MAX_CANVAS}",
            s.name, s.width, s.height
        )));
    }
    Ok(())
}

impl VideoEngine for SdVideoEngine {
    fn configure(&mut self, screens: &[Arc<Screen>], outputs: &Outputs) -> Result<(), EngineError> {
        for s in screens {
            check_screen(s)?;
        }
        self.registry.configure(outputs);
        let keep: Vec<ScreenId> = screens.iter().map(|s| s.id.clone()).collect();
        let gone: Vec<ScreenId> = self
            .screens
            .keys()
            .filter(|id| !keep.contains(id))
            .cloned()
            .collect();
        for id in gone {
            if let Some(mut h) = self.screens.remove(&id) {
                h.shutdown();
            }
            self.hub.remove(&id);
        }
        for (i, s) in screens.iter().enumerate() {
            if let Some(h) = self.screens.get(&s.id) {
                let _ = h.tx.send(ScreenCmd::Configure(Arc::clone(s), i + 1));
            } else {
                let h = self.spawn_screen(Arc::clone(s), i + 1)?;
                self.screens.insert(s.id.clone(), h);
            }
        }
        Ok(())
    }

    fn prepare(&mut self, slot: &LayerSlot, content: &LayerContent) -> Result<(), EngineError> {
        self.validate(content)?;
        self.send(
            &slot.screen,
            ScreenCmd::Prepare(slot.layer, content.clone()),
        )
    }

    fn show(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        transition: Transition,
    ) -> Result<(), EngineError> {
        self.validate(&content)?;
        self.send(
            &slot.screen,
            ScreenCmd::Show(slot.layer, content, transition),
        )
    }

    /// CLK-03: `start_in` is translated to this engine's render clock right here, so the
    /// planned start is the same moment as the runner's (and the sound's) "now + start_in".
    fn show_at(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        transition: Transition,
        start_in: TimeUs,
    ) -> Result<(), EngineError> {
        self.validate(&content)?;
        let at = self.cfg.clock.now() + start_in.clamp_non_negative();
        self.send(
            &slot.screen,
            ScreenCmd::ShowAt(slot.layer, content, transition, at),
        )
    }

    fn clear(&mut self, slot: &LayerSlot, transition: Transition) {
        self.send_quiet(&slot.screen, ScreenCmd::Clear(slot.layer, transition));
    }

    fn pause(&mut self, slot: &LayerSlot) {
        self.send_quiet(&slot.screen, ScreenCmd::Pause(slot.layer));
    }

    fn resume(&mut self, slot: &LayerSlot) {
        self.send_quiet(&slot.screen, ScreenCmd::Resume(slot.layer));
    }

    fn set_props(&mut self, slot: &LayerSlot, props: &LayerProps, ramp: Ramp) {
        self.send_quiet(
            &slot.screen,
            ScreenCmd::SetProps(slot.layer, props.clone(), ramp),
        );
    }

    fn set_opacity(&mut self, slot: &LayerSlot, opacity: f32, ramp: Ramp) {
        self.send_quiet(
            &slot.screen,
            ScreenCmd::SetOpacity(slot.layer, opacity, ramp),
        );
    }

    /// The ffmpeg backend has no embedded audio: video sound is played by `sd-audio` on a bus
    /// (VID-40, coordinated by the Show Runner) — accepted and ignored here.
    fn set_volume(&mut self, slot: &LayerSlot, volume_db: f32, ramp: Ramp) {
        self.send_quiet(
            &slot.screen,
            ScreenCmd::SetVolume(slot.layer, volume_db, ramp),
        );
    }

    fn blackout(&mut self, screen: &ScreenId, on: bool, ramp: Ramp) {
        self.send_quiet(screen, ScreenCmd::Blackout(on, ramp));
    }

    fn freeze(&mut self, screen: &ScreenId, on: bool) {
        self.send_quiet(screen, ScreenCmd::Freeze(on));
    }

    fn test_pattern(&mut self, screen: &ScreenId, on: bool) {
        self.send_quiet(screen, ScreenCmd::TestPattern(on));
    }

    /// Position as of the last rendered frame (≤ 1 frame old).
    fn position(&self, slot: &LayerSlot) -> Option<TimeUs> {
        let h = self.screens.get(&slot.screen)?;
        h.positions.get()?.get(slot.layer).copied().flatten()
    }

    fn duration(&self, slot: &LayerSlot) -> Option<TimeUs> {
        let h = self.screens.get(&slot.screen)?;
        h.durations.get()?.get(slot.layer).copied().flatten()
    }

    fn seek(&mut self, slot: &LayerSlot, position: TimeUs) {
        self.send_quiet(&slot.screen, ScreenCmd::Seek(slot.layer, position));
    }

    fn poll(&mut self) -> Vec<VideoEvent> {
        self.events_rx.try_iter().collect()
    }
}

impl Drop for SdVideoEngine {
    fn drop(&mut self) {
        for h in self.screens.values_mut() {
            h.shutdown();
        }
    }
}

/// Implementation of [`sd_core::engines::VideoOutputs`] shared with the UI.
struct OutputsHandle {
    registry: Arc<OutputRegistry>,
    hub: Arc<PreviewHub>,
    events_tx: Sender<VideoEvent>,
}

impl sd_core::engines::VideoOutputs for OutputsHandle {
    fn set_output_present(&self, output: &OutputId, present: bool, message: &str) {
        if self.registry.set_present(output, present) {
            let status = if present {
                DeviceStatus::Ok
            } else {
                DeviceStatus::Missing
            };
            let _ = self.events_tx.send(VideoEvent::Output {
                output: output.clone(),
                status,
                message: message.to_owned(),
            });
        }
    }
    fn set_output_size(&self, output: &OutputId, width: u32, height: u32) {
        self.registry.set_size(output, width, height);
    }
    fn preview(&self, screen: &sd_model::ids::ScreenId) -> Option<sd_core::engines::RgbaImage> {
        self.hub.preview(screen).map(|p| p.image.clone())
    }
}

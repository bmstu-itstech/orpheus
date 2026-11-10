//! Render thread of one screen (§8.4 GL-01, §12.2): ticks at the screen's fps on the engine
//! clock, applies commands between ticks, composes, routes frames to outputs, publishes the
//! preview, positions and diagnostics.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use sd_core::clock::TimeSource;
use sd_core::engines::VideoEvent;
use sd_core::telemetry::{Slot, TelemetryHub};
use sd_model::TimeUs;

use super::renderer::{ScreenCmd, ScreenRenderer};
use crate::compositor::scale::downscale;
use crate::output::{OutputRegistry, OutputRouter, OutputSink, mapped_outputs};
use crate::preview::{PreviewFrame, ScreenDiagnostics};

/// Preview publishing settings (VID-06).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewSettings {
    pub max_size: (u32, u32),
    /// Publish rate cap (≥ 15 fps per VID-06; never above the screen rate).
    pub fps: u32,
}

impl Default for PreviewSettings {
    fn default() -> Self {
        Self {
            max_size: (640, 360),
            fps: 20,
        }
    }
}

/// Everything a render thread needs besides its renderer.
pub struct WorkerCtx {
    pub rx: Receiver<ScreenCmd>,
    pub events: Sender<VideoEvent>,
    pub clock: Arc<dyn TimeSource>,
    pub sink: Arc<dyn OutputSink>,
    pub registry: Arc<OutputRegistry>,
    pub router: OutputRouter,
    pub preview: Arc<Slot<PreviewFrame>>,
    pub diagnostics: Arc<Slot<ScreenDiagnostics>>,
    pub positions: Arc<Slot<Vec<Option<TimeUs>>>>,
    /// Duration of the current content per layer (for transport UIs).
    pub durations: Arc<Slot<Vec<Option<TimeUs>>>>,
    pub telemetry: Option<Arc<TelemetryHub>>,
    pub preview_settings: PreviewSettings,
    pub compositor_name: String,
}

impl std::fmt::Debug for WorkerCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerCtx").finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct Stats {
    window_start: Option<TimeUs>,
    frames_in_window: u32,
    busy_us: i64,
    busy_max_us: i64,
    render_dropped: u64,
    frames: u64,
    last_reported_drops: u64,
}

fn tick_time(t0: TimeUs, n: u64, fps: u32) -> TimeUs {
    let n = i64::try_from(n).unwrap_or(i64::MAX / 2);
    t0 + TimeUs(n.saturating_mul(1_000_000) / i64::from(fps.max(1)))
}

/// Runs until `Shutdown` or until the engine side disconnects.
pub fn run(mut r: ScreenRenderer, mut ctx: WorkerCtx) {
    let mut fps = r.screen().fps.clamp(1, 240);
    let mut t0 = ctx.clock.now();
    let mut n: u64 = 0;
    let mut stats = Stats::default();
    let mut last_preview: Option<TimeUs> = None;
    loop {
        let now = ctx.clock.now();
        let deadline = tick_time(t0, n, fps);
        if now >= deadline {
            let started = Instant::now();
            tick(&mut r, &mut ctx, now, &mut last_preview);
            let busy = i64::try_from(started.elapsed().as_micros()).unwrap_or(i64::MAX);
            n += 1;
            let after = ctx.clock.now();
            while tick_time(t0, n, fps) <= after {
                n += 1;
                stats.render_dropped += 1;
            }
            account(&mut stats, &r, &ctx, after, busy, fps);
            continue;
        }
        let wait = Duration::from_micros(u64::try_from((deadline - now).0).unwrap_or(0));
        match ctx.rx.recv_timeout(wait) {
            Ok(ScreenCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(cmd) => {
                r.handle(cmd, ctx.clock.now());
                let new_fps = r.screen().fps.clamp(1, 240);
                if new_fps != fps {
                    fps = new_fps;
                    t0 = ctx.clock.now();
                    n = 0;
                }
                forward_events(&mut r, &ctx);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn forward_events(r: &mut ScreenRenderer, ctx: &WorkerCtx) {
    for ev in r.drain_events() {
        let _ = ctx.events.send(ev);
    }
}

fn tick(
    r: &mut ScreenRenderer,
    ctx: &mut WorkerCtx,
    now: TimeUs,
    last_preview: &mut Option<TimeUs>,
) {
    let frame = r.render(now);
    let screen = Arc::clone(r.screen());
    ctx.router.route(
        &screen,
        &frame.image,
        frame.seq,
        frame.time,
        &ctx.registry,
        ctx.sink.as_ref(),
    );
    let period = TimeUs(1_000_000 / i64::from(ctx.preview_settings.fps.clamp(1, 240)));
    if last_preview.is_none_or(|t| now - t >= period - TimeUs(2_000)) {
        *last_preview = Some(now);
        let (w, h) = ctx.preview_settings.max_size;
        ctx.preview.set(PreviewFrame {
            screen: screen.id.clone(),
            image: downscale(&frame.image, w, h),
            seq: frame.seq,
            time: now,
        });
        // Content size per layer (index order) for the UI transform editor (VID-10):
        // telemetry `video.content.<screen id>` = `[[w, h] | null, …]`.
        if let Some(hub) = &ctx.telemetry {
            let sizes: Vec<serde_json::Value> = r
                .content_sizes()
                .into_iter()
                .map(|c| c.map_or(serde_json::Value::Null, |(w, h)| serde_json::json!([w, h])))
                .collect();
            hub.slot(&format!("video.content.{}", screen.id))
                .set(serde_json::Value::Array(sizes));
        }
    }
    ctx.positions.set(r.positions(now));
    ctx.durations.set(r.durations());
    forward_events(r, ctx);
}

fn account(
    stats: &mut Stats,
    r: &ScreenRenderer,
    ctx: &WorkerCtx,
    now: TimeUs,
    busy_us: i64,
    fps: u32,
) {
    stats.frames += 1;
    stats.frames_in_window += 1;
    stats.busy_us += busy_us;
    stats.busy_max_us = stats.busy_max_us.max(busy_us);
    let start = *stats.window_start.get_or_insert(now);
    let span = now - start;
    if span < TimeUs::from_secs(1) {
        return;
    }
    let (blackout, frozen, test_pattern) = r.state_flags(now);
    let d = ScreenDiagnostics {
        screen: r.screen().id.to_string(),
        target_fps: fps,
        fps: stats.frames_in_window as f32 / span.as_secs_f64() as f32,
        frame_ms: stats.busy_us as f32 / 1000.0 / stats.frames_in_window.max(1) as f32,
        frame_ms_max: stats.busy_max_us as f32 / 1000.0,
        render_dropped: stats.render_dropped,
        decoder_dropped: r.source_dropped(),
        frames: stats.frames,
        blackout,
        frozen,
        test_pattern,
        compositor: ctx.compositor_name.clone(),
    };
    let total = d.dropped_total();
    if total != stats.last_reported_drops {
        stats.last_reported_drops = total;
        for output in mapped_outputs(r.screen()) {
            let _ = ctx.events.send(VideoEvent::DroppedFrames { output, total });
        }
    }
    if let Some(hub) = &ctx.telemetry {
        if let Ok(v) = serde_json::to_value(&d) {
            hub.slot(&format!("video.screen.{}", d.screen)).set(v);
        }
    }
    ctx.diagnostics.set(d);
    stats.window_start = Some(now);
    stats.frames_in_window = 0;
    stats.busy_us = 0;
    stats.busy_max_us = 0;
}

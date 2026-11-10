# sd-video

Модуль «Экраны и видео» (§12 of `ORPHEUS_SPEC.md`): sources, the per-Screen layer compositor,
output frames for Output windows, previews. Implements `sd_core::engines::VideoEngine` as
`SdVideoEngine`.

> Status: **M3 core implemented** with the FFmpeg fallback path (§7.1) and a CPU reference
> compositor. Spike S-2 (libmpv inside a Qt window on 3 OSes, 1080p60, two monitors) is still
> open; libmpv is a skeleton behind the `mpv` feature.

### Changes vs. the original placeholder plan

* Output windows and monitor enumeration are **not** created here (the placeholder planned a
  `platform/` window layer): physical windows are Qt windows owned by `sd-ui`, so this crate
  stays Qt-free and hands finished frames to an `OutputSink`. `platform/` only holds tool search
  paths.
* Video decoding currently uses the FFmpeg CLI (fallback path of §7.1, "FFmpeg + own
  compositor"); the libmpv render-API source is designed but not implemented (see
  `src/source/mpv.rs`). An ADR should record the outcome of S-2.

## Responsibility

* **Compositing** of every `Screen` (canvas `width×height@fps`, background colour) from its layers
  (z-order = layer index): opacity, position/scale/rotation/anchor, fit Fit/Fill/Stretch/Original
  (VID-10), blend Normal/Add/Multiply/Screen (VID-15).
* **Content** per layer (VID-11): video, image (PNG/APNG, JPEG, WebP, BMP, GIF incl. animation —
  VID-22), raster (`LayerContent::Raster`, e.g. a rendered PDF page from `sd-docs`), solid colour.
* **Playback**: arm/preroll (VID-30), Cut/Dissolve with duration and curve (VID-31), opacity
  ramps, loop once/forever/N (VID-12), on-end hold/clear/fade-out (VID-13), in/out points
  (VID-14), pause/resume, `ContentFinished`/`ContentFailed`/`Prepared` events.
* **Screen controls** (VID-05): blackout with fade, freeze, test pattern (grid, colour bars,
  centre cross/circle, screen number, name, resolution/fps).
* **Outputs** (VID-03/04): Screen → Output mappings with src/dst rectangles and fit (black bars),
  one screen → many outputs; presence reported by the window owner → `VideoEvent::Output`.
* **Previews** (VID-06) and **diagnostics** (VID-32): downscaled frames and fps / frame time /
  dropped-frame counters, published into "latest value wins" slots.
* **Probe** for the importer (VID-24): `sd_video::probe(path)` → `MediaProbe` (+ `to_model()` →
  `sd_model::entities::Probe`), typed errors with operator hints.

## Public API

```rust
use sd_video::{SdVideoEngine, VideoEngineConfig, OutputSink, OutputFrame};

// App (sd-app) wiring:
let cfg = VideoEngineConfig {
    clock: master_clock,                 // Arc<dyn sd_core::clock::TimeSource> (CLK-02)
    telemetry: Some(telemetry_hub),      // optional: diagnostics as `video.screen.<id>`
    ..VideoEngineConfig::default()       // ffmpeg auto-detected, 1 GiB image cache, CPU compositor
};
let engine = SdVideoEngine::new(cfg, ui_sink /* Arc<dyn OutputSink> */);
let previews = engine.preview_hub();     // Arc<PreviewHub>: preview(&screen_id), diagnostics(&screen_id)
Box::new(engine) as Box<dyn sd_core::engines::VideoEngine>;
```

* `trait OutputSink: Send + Sync { fn present(&self, output: &OutputId, frame: OutputFrame); }` —
  called from render threads; must not block (store into a slot and request a repaint at vsync).
* `SdVideoEngine::set_output_present(&OutputId, bool, message)` — window owner reports a monitor
  appearing/disappearing (§8.7); missing outputs get no frames, others keep running.
* `SdVideoEngine::set_output_size(&OutputId, w, h)` — window size in pixels (default: screen
  size); per-output frames are produced at this size.
* `SdVideoEngine::preview(&ScreenId)` / `diagnostics(&ScreenId)` / `image_cache_stats()`.
* `sd_video::probe(&Path) -> Result<MediaProbe, VideoError>` — blocking (20–100 ms), run it in a
  job. `VideoError::hint()` gives the "what to do" line.
* Lower level (tests, tools, future GPU path): `plan::{screen_plan, output_plan}`,
  `compositor::{Compositor, CpuCompositor}`, `screen::ScreenRenderer` (deterministic, ticked
  with explicit clock times), `source::{VideoSource, SourceFactory}`.

### Behaviour notes

* `show()` keeps the previous content on screen until the new source has its first frame; the
  transition (Cut or Dissolve) starts at that moment — no black flash, no dissolve from empty.
  If the new source fails, `ContentFailed` is reported and the old content stays.
* A prepared (armed) source is matched by `(layer, content)` and consumed by `show()`; it is on
  screen in the first composed frame after `show()` (tested: NFR-03 proxy ≤ 1 frame).
* Dissolves are drawn as a *group*: `out = base + Σ wᵢ·(blend(base, cᵢ) − base)` with weights
  summing to 1, so a 50 % crossfade of two opaque images is exactly 50/50 (no background dip).
  Curves ease the progress (`EqualPower` = sine ease for video).
* `LoopMode::Times(n)` = n plays in total. `OnEnd::FadeOut` fades during the last 1 s before the
  end (or after the end if the duration is unknown); `ContentFinished` fires once at the end.
* Layer props come from `Screen.layers` (`Layer.opacity/blend/transform`, fit =
  `transform.fit`) and are re-applied only when the document layer changes; `set_props` /
  `set_opacity` are runtime overrides. Layers beyond the document are created on demand (≤ 64).
* Transform: content is fitted and centred, then scaled and rotated (clockwise, degrees) about
  the anchor (normalised point of the fitted box), then moved by `(x, y)` canvas pixels.
* Freeze holds the last *content* frame; sources keep running underneath. Blackout is applied on
  top of everything (also over freeze/test pattern). Test pattern replaces the content.
* `position()` is as of the last rendered frame (≤ 1 frame old).

## Threading model (§8.4 GL-01, §12.2)

```
runner thread ──VideoEngine calls (non-blocking: validate + channel send, ~1.5 µs)──┐
                                                                                     ▼
          one render thread per Screen ("sd-video-screen-N"), ticks at screen fps on the engine clock
            ├─ applies commands between ticks
            ├─ sources: frame_at(now) (never blocks)  ◄── decoder threads (ffmpeg / image decode)
            ├─ RenderPlan → Compositor (CPU, rows in parallel via rayon)
            ├─ per-output frames (crop/scale per mapping; identity mapping = same Arc, no copy)
            │     └─► OutputSink::present (UI thread shows it at the next vsync)
            ├─ preview (downscaled, ≤ 20 fps) → Slot<PreviewFrame>
            └─ positions, diagnostics → slots; events → channel → VideoEngine::poll()
```

* Each video has its own decoder thread (and `ffmpeg` process) feeding a bounded queue (6 frames)
  — back-pressure keeps memory bounded; images decode on short-lived threads into the shared LRU
  cache (VID-34 basic, default budget 1 GiB, stats for the pre-show check).
* Missed render ticks (a frame took longer than the frame period) and decoder drops (late or
  skipped frames when video fps ≤ screen fps) are counted (VID-32/NFR-04), shown in
  `ScreenDiagnostics` and reported as `VideoEvent::DroppedFrames { output, total }` (≤ 1/s, only
  on change) for every output of the screen.
* Real vsync belongs to the window owner: render threads tick on the clock; the UI presents the
  latest frame at its vsync (GL-01). A GPU compositor would move composition into the window's
  render context.

## Backends & status

| Backend | Status |
|---|---|
| CPU compositor (`CpuCompositor`) | Done. RGBA8 straight alpha, bilinear (premultiplied interpolation), any affine transform, 4 blend modes, group/dissolve, fills. Axis-aligned fast path. |
| GPU compositor | Not started. Implement `Compositor` for the same `RenderPlan` (texture ids are unique per frame → upload cache by id). |
| Images (`image` 0.25) | Done: PNG/APNG, JPEG, WebP (incl. animated), BMP, GIF (animated). Decoded off-thread, LRU cache. |
| Raster / Colour | Done. |
| Video: ffmpeg CLI pipe | Done for picture: `ffprobe` probe, `ffmpeg -ss … -i … -f rawvideo -pix_fmt rgba` (+ `-hwaccel auto`, VID-33), CFR at the probed rate, decoded at most at canvas size, loops/seek restart the process. |
| Video: libmpv | Skeleton only (`--features mpv`), see `src/source/mpv.rs` for the plan. libmpv is not installed on the dev machine. |

### Performance (CPU compositor, Apple Silicon dev Mac, 10 threads)

`tests/soak.rs`: 300 frames 1920×1080, 3 layers (full-screen background, rotated 60 % 720p
layer at 80 % opacity, 50/50 dissolve group with Screen blend):

| Build | rayon (parallel) | single thread |
|---|---|---|
| release | ~5 ms/frame | ~24 ms/frame |
| debug | ~70 ms/frame | ~500 ms/frame |

rayon is justified: ~5× on 1080p; single-threaded release would not leave headroom at 60 fps.
Small quads (< 64 K pixels) stay on the calling thread.

## Limitations (honest list)

* **No embedded audio** in this crate (by design, ADR 0011): the Show Runner plays the video's
  sound through `sd-audio` on a bus (VID-40). `set_volume` is accepted and ignored here.
  `VideoEngine::show_at(…, start_in)` (`ScreenCmd::ShowAt`) anchors the new content's timeline
  at a planned render-clock time (`clock.now() + start_in` at the call), so a decoder that is
  ready late starts at the position it should have reached — in sync with sound scheduled for
  the same moment. Content paused before it started is anchored at the resume. The render
  clock is the monotonic clock, not the audio device clock: their drift (ppm) is not
  corrected (CLK-05).
* One `ffmpeg` process per playing video; restarting at a loop point can hold the last frame for
  a frame or two (counted as dropped). Raw RGBA through a pipe costs ~250 MB/s for 1080p30;
  fine for 1–2 HD streams, not for many 4K streams — the GPU/libmpv path is the long-term answer.
* Frame-rate conversion is ffmpeg's CFR (`-fps_mode cfr`); VFR sources get duplicated/dropped
  frames there. Rotation metadata (phone videos) and non-square pixels are ignored
  (`-noautorotate`, coded size) — use the layer rotation.
* Speed (VID-15 0.25–4×), crop, ping-pong loops, HDR tone mapping (VID-23), HAP (VID-21),
  corner-pin/warp (VID-08) are not implemented. `ScreenMapping.warp` is ignored.
* Image cache keys are paths (call `invalidate` after a relink/edit); very large images are
  decoded at full size.
* The test pattern font is 8×8 ASCII/Latin-1; Cyrillic names are transliterated.
* CLK-04 per-output latency compensation (`Output.latency_ms`) is not applied yet.
* Not verified on real multi-monitor output (no window layer exists yet) nor on Windows/Linux;
  real outputs need the manual checklist (`docs/release-checklist.md`, risk R13) because CI
  has no displays.

## Platform notes (VID-09)

Output windows are created by the UI, so most platform differences live there; record them here
as they are found:

* **macOS**: borderless window per output above the menu bar; do not use native fullscreen
  Spaces. Menu bar / Dock may appear on the projector — hide via presentation options in the UI.
* **Windows**: per-monitor DPI scaling — report the window size in *physical* pixels via
  `set_output_size`.
* **Linux/Wayland**: clients can't position windows; outputs must use fullscreen-on-output.
* ffmpeg search order: `$ORPHEUS_FFMPEG` (folder or binary), `PATH`, then
  `platform/{macos,linux,windows}.rs` folders (Homebrew, MacPorts, /usr/bin, snap/flatpak,
  `C:\ffmpeg\bin`, `%ProgramFiles%\ffmpeg\bin`, WinGet links).

## What must NOT be here

* No Qt / window / GL-context code — windows belong to `sd-ui`; this crate only hands frames to
  an `OutputSink`.
* No dependency on `sd-audio`, `sd-docs`, `sd-engine` (§8.8): documents arrive as
  `LayerContent::Raster`.
* No project I/O or document mutation; no cue logic (the Show Runner decides *what* to show).
* No blocking work in `VideoEngine` methods; no `unsafe`.
* No reading of the project document on render threads — they get immutable `Arc<Screen>`
  snapshots and commands.
* No PDF/PPTX rendering (that is `sd-docs`; pages arrive as ready `RgbaImage`s).
* Internal deps only `sd-model`, `sd-core` (+ `sd-plugin-api` later), checked by
  `cargo xtask check-deps`.

## Dependencies

| Crate | Version | License | Why |
|---|---|---|---|
| `image` (png, jpeg, webp, bmp, gif only) | 0.25.10 | MIT OR Apache-2.0 | VID-22 decoding |
| `rayon` | 1.12.0 | MIT OR Apache-2.0 | parallel CPU compositing (measured above) |
| `font8x8` (no default features) | 0.3.1 | MIT | test-pattern text |
| `tempfile` (dev) | 3.27.0 | MIT OR Apache-2.0 | test fixtures |

External tools: FFmpeg ≥ 5 (`-fps_mode`), LGPL/GPL depending on the build (§18.5) — used as a
separate process, not linked.

## Tests

`cargo test -p sd-video` — unit tests (plan generation, geometry, blend kernels, timeline,
layers with a fake source, renderer with virtual time, image decode with generated fixtures,
LRU), `tests/ffmpeg_backend.rs` (generates clips with `ffmpeg -f lavfi`, skips if ffmpeg is
absent), `tests/engine.rs` (threads, outputs, previews, presence, non-blocking calls),
`tests/soak.rs` (performance; run with `--release -- --nocapture` for real numbers).
Example: `cargo run -p sd-video --example compose_png -- out.png`.

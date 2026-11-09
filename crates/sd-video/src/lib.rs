//! # sd-video
//!
//! Orpheus screens & video (§12): the [`SdVideoEngine`] implementation of
//! `sd_core::engines::VideoEngine`.
//!
//! * per [`Screen`](sd_model::entities::Screen) a render thread composes layers into a canvas
//!   ([`screen`]); what to draw is a pure [`plan::RenderPlan`] executed by a
//!   [`compositor::Compositor`] (CPU reference implementation today);
//! * content comes from [`source::VideoSource`]s: images (`image` crate), rasters, colours and
//!   videos (ffmpeg CLI pipe; libmpv skeleton behind the `mpv` feature);
//! * finished frames go to an [`OutputSink`] implemented by whoever owns the windows (the Qt
//!   UI); downscaled previews and diagnostics are published into "latest wins" slots.
//!
//! See `README.md` for the threading model, backends and limitations.

pub mod anim;
pub mod color;
pub mod compositor;
pub mod engine;
pub mod error;
pub mod geom;
pub mod output;
pub mod plan;
mod platform;
pub mod preview;
pub mod screen;
pub mod source;
pub mod texture;

pub use engine::{SdVideoEngine, VideoEngineConfig};
pub use error::VideoError;
pub use output::{NullSink, OutputFrame, OutputSink};
pub use preview::{PreviewFrame, PreviewHub, ScreenDiagnostics};
pub use source::ffmpeg::probe::{MediaProbe, probe};

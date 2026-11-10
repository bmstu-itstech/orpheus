//! Content sources behind the [`VideoSource`] trait (§7.1: libmpv is the hypothesis, ffmpeg the
//! fallback — both are just implementations of this trait).
//!
//! Sources are created by [`SourceFactory::open`], which never blocks: decoding happens on
//! background threads and readiness is polled with [`VideoSource::status`].

pub mod ffmpeg;
pub mod image;
#[cfg(feature = "mpv")]
pub mod mpv;
mod still;
pub mod timeline;

use std::sync::Arc;

use sd_core::engines::{LayerContent, Ramp};
use sd_model::TimeUs;

use crate::error::VideoError;
use crate::texture::Texture;

pub use still::StillSource;

/// Static facts about an opened source.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceInfo {
    /// Natural size in pixels.
    pub size: (u32, u32),
    pub duration: Option<TimeUs>,
    pub fps: Option<f64>,
    pub has_audio: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SourceStatus {
    /// Opening / decoding the first frame.
    Loading,
    /// First frame available: `show()` is instant (VID-30).
    Ready,
    Failed(VideoError),
}

/// One piece of layer content: an image, a video, a raster or a colour.
///
/// All methods are non-blocking. Clock times (`now`) come from the screen's render clock.
pub trait VideoSource: Send + std::fmt::Debug {
    fn status(&mut self) -> SourceStatus;
    /// Available once `status()` is `Ready`.
    fn info(&self) -> Option<SourceInfo>;
    /// Start or resume playback; the current frame is shown at clock time `now`.
    fn play(&mut self, now: TimeUs);
    fn pause(&mut self, now: TimeUs);
    /// Seek to a media position.
    fn seek(&mut self, position: TimeUs, now: TimeUs);
    /// The frame to display at `now` (`None` = nothing decoded yet).
    fn frame_at(&mut self, now: TimeUs) -> Option<Texture>;
    /// Current media position.
    fn position(&self, now: TimeUs) -> Option<TimeUs>;
    /// Remaining play time over all loop iterations; `None` = infinite or unknown.
    fn remaining(&self, now: TimeUs) -> Option<TimeUs>;
    /// Reached the out point of the last iteration.
    fn is_finished(&self, now: TimeUs) -> bool;
    /// Frames that should have been shown but were skipped or late (VID-32, NFR-04).
    fn dropped_frames(&self) -> u64 {
        0
    }
    /// Embedded audio control (VID-14). Returns `false` when the backend does not play audio
    /// (ffmpeg pipe backend: the sound is played by sd-audio instead, VID-40 / ADR 0011).
    fn set_volume(&mut self, _volume_db: f32, _mute: bool, _ramp: Ramp) -> bool {
        false
    }
    /// True for content that covers the whole canvas regardless of its pixel size (colours).
    fn fills_canvas(&self) -> bool {
        false
    }
}

/// Settings and shared services for creating sources.
#[derive(Debug, Clone)]
pub struct SourceFactory {
    pub images: Arc<image::ImageCache>,
    pub ffmpeg: ffmpeg::FfmpegConfig,
}

/// Per-open parameters derived from the target screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenParams {
    /// Canvas size; videos larger than this are decoded downscaled to save bandwidth.
    pub canvas: (u32, u32),
    /// Screen refresh rate (to tell skipped frames from dropped ones).
    pub display_fps: u32,
}

impl SourceFactory {
    pub fn new(images: Arc<image::ImageCache>, ffmpeg: ffmpeg::FfmpegConfig) -> Self {
        Self { images, ffmpeg }
    }

    /// Creates a source for `content`. Cheap and non-blocking; errors only for content that
    /// can be rejected immediately (bad colour, missing ffmpeg).
    pub fn open(
        &self,
        content: &LayerContent,
        params: OpenParams,
    ) -> Result<Box<dyn VideoSource>, VideoError> {
        match content {
            LayerContent::Color { rgba } => Ok(Box::new(StillSource::color(rgba)?)),
            LayerContent::Raster { image, .. } => Ok(Box::new(StillSource::raster(image.clone()))),
            LayerContent::Image { path } => {
                Ok(Box::new(image::ImageSource::open(&self.images, path)))
            }
            LayerContent::Video {
                path,
                in_point,
                out_point,
                looping,
                ..
            } => {
                let spec = ffmpeg::VideoSpec {
                    path: path.clone(),
                    in_point: *in_point,
                    out_point: *out_point,
                    looping: *looping,
                };
                Ok(Box::new(ffmpeg::FfmpegSource::open(
                    &self.ffmpeg,
                    spec,
                    params,
                )?))
            }
        }
    }
}

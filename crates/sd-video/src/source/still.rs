//! Raster (`LayerContent::Raster`, e.g. a rendered PDF page) and solid colour sources.

use sd_core::engines::RgbaImage;
use sd_model::TimeUs;

use super::{SourceInfo, SourceStatus, VideoSource};
use crate::color::parse_color;
use crate::error::VideoError;
use crate::texture::{Texture, solid_image};

#[derive(Debug)]
pub struct StillSource {
    texture: Texture,
    fills_canvas: bool,
}

impl StillSource {
    pub fn raster(image: RgbaImage) -> Self {
        Self {
            texture: Texture::new(image),
            fills_canvas: false,
        }
    }

    /// `#rrggbb[aa]` colour covering the whole canvas (1×1 texture stretched).
    pub fn color(rgba: &str) -> Result<Self, VideoError> {
        Ok(Self {
            texture: Texture::new(solid_image(1, 1, parse_color(rgba)?)),
            fills_canvas: true,
        })
    }
}

impl VideoSource for StillSource {
    fn status(&mut self) -> SourceStatus {
        SourceStatus::Ready
    }
    fn info(&self) -> Option<SourceInfo> {
        Some(SourceInfo {
            size: self.texture.size(),
            duration: None,
            fps: None,
            has_audio: false,
        })
    }
    fn play(&mut self, _now: TimeUs) {}
    fn pause(&mut self, _now: TimeUs) {}
    fn seek(&mut self, _position: TimeUs, _now: TimeUs) {}
    fn frame_at(&mut self, _now: TimeUs) -> Option<Texture> {
        Some(self.texture.clone())
    }
    fn position(&self, _now: TimeUs) -> Option<TimeUs> {
        None
    }
    fn remaining(&self, _now: TimeUs) -> Option<TimeUs> {
        None
    }
    fn is_finished(&self, _now: TimeUs) -> bool {
        false
    }
    fn fills_canvas(&self) -> bool {
        self.fills_canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_and_raster_are_ready_immediately() {
        let mut c = StillSource::color("#11223344").unwrap();
        assert_eq!(c.status(), SourceStatus::Ready);
        assert!(c.fills_canvas());
        let f = c.frame_at(TimeUs::ZERO).unwrap();
        assert_eq!(&*f.image.pixels, &[0x11, 0x22, 0x33, 0x44]);
        assert_eq!(
            c.frame_at(TimeUs(5)).map(|t| t.id),
            Some(f.id),
            "same texture id"
        );
        assert!(StillSource::color("red").is_err());
        let r = StillSource::raster(solid_image(3, 2, [0; 4]));
        assert_eq!(r.info().map(|i| i.size), Some((3, 2)));
        assert!(!r.fills_canvas());
    }
}

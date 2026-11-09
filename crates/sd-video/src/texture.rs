//! Texture handles shared between sources, plans and compositors.

use std::collections::HashMap;
use std::sync::Arc;

use sd_core::engines::RgbaImage;

use crate::plan::TextureId;

/// A frame/image with its unique texture id. Cloning is cheap (pixels are shared).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texture {
    pub id: TextureId,
    pub image: RgbaImage,
}

impl Texture {
    pub fn new(image: RgbaImage) -> Self {
        Self {
            id: TextureId::fresh(),
            image,
        }
    }
    pub fn size(&self) -> (u32, u32) {
        (self.image.width, self.image.height)
    }
}

/// Builds an [`RgbaImage`] from a tightly packed RGBA8 buffer. Returns `None` when the
/// buffer length does not match.
pub fn rgba_image(width: u32, height: u32, pixels: Vec<u8>) -> Option<RgbaImage> {
    (pixels.len() == width as usize * height as usize * 4).then(|| RgbaImage {
        width,
        height,
        pixels: Arc::from(pixels),
    })
}

/// Solid-colour image.
pub fn solid_image(width: u32, height: u32, rgba: [u8; 4]) -> RgbaImage {
    let n = width as usize * height as usize;
    let pixels: Arc<[u8]> = rgba.iter().copied().cycle().take(n * 4).collect();
    RgbaImage {
        width,
        height,
        pixels,
    }
}

/// The textures referenced by a [`crate::plan::RenderPlan`].
#[derive(Debug, Default, Clone)]
pub struct TextureSet {
    map: HashMap<TextureId, RgbaImage>,
}

impl TextureSet {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, t: &Texture) {
        self.map.insert(t.id, t.image.clone());
    }
    pub fn insert_image(&mut self, id: TextureId, image: RgbaImage) {
        self.map.insert(id, image);
    }
    pub fn get(&self, id: TextureId) -> Option<&RgbaImage> {
        self.map.get(&id)
    }
    pub fn clear(&mut self) {
        self.map.clear();
    }
    pub fn len(&self) -> usize {
        self.map.len()
    }
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert!(rgba_image(2, 2, vec![0; 15]).is_none());
        let s = solid_image(2, 1, [1, 2, 3, 4]);
        assert_eq!(&*s.pixels, &[1, 2, 3, 4, 1, 2, 3, 4]);
        let t = Texture::new(s);
        let mut set = TextureSet::new();
        set.insert(&t);
        assert_eq!(set.get(t.id).map(|i| i.width), Some(2));
        assert_ne!(Texture::new(solid_image(1, 1, [0; 4])).id, t.id);
    }
}

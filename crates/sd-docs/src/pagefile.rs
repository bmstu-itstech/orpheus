//! Reusable RGBA rasters inside an immutable converted deck's directory.
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use sd_core::engines::RgbaImage;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub fn file(pdf: &Path, page: u32, w: u32, h: u32) -> PathBuf {
    pdf.with_file_name("rasters-v1")
        .join(format!("{page}-{w}x{h}.z"))
}

pub fn load(path: &Path, max_w: u32, max_h: u32) -> Option<RgbaImage> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut b = [0; 4];
    f.read_exact(&mut b).ok()?;
    let width = u32::from_le_bytes(b);
    f.read_exact(&mut b).ok()?;
    let height = u32::from_le_bytes(b);
    if width == 0 || height == 0 || width > max_w || height > max_h {
        return None;
    }
    let n = width as u64 * height as u64 * 4;
    let mut pixels = Vec::new();
    ZlibDecoder::new(f)
        .take(n + 1)
        .read_to_end(&mut pixels)
        .ok()?;
    (pixels.len() as u64 == n).then(|| RgbaImage {
        width,
        height,
        pixels: pixels.into(),
    })
}

pub fn save(path: &Path, img: &RgbaImage) {
    let mut dst = Vec::from(img.width.to_le_bytes());
    dst.extend(img.height.to_le_bytes());
    let mut enc = ZlibEncoder::new(dst, Compression::fast());
    if enc.write_all(&img.pixels).is_ok()
        && let Ok(data) = enc.finish()
    {
        let _ = crate::util::write_atomic(path, &data);
    }
}

//! Fast downscaling for previews (VID-06, GL-01 "previews get a reduced copy").

use sd_core::engines::RgbaImage;

/// Largest size with the aspect ratio of `(w, h)` that fits into `(max_w, max_h)` without
/// upscaling. Never returns 0.
pub fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w <= max_w && h <= max_h {
        return (w.max(1), h.max(1));
    }
    let s = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
    (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    )
}

/// Box-filter downscale with at most 4×4 taps per destination pixel (cheap and alias-free
/// enough for monitoring). Returns the input unchanged if it already fits.
pub fn downscale(img: &RgbaImage, max_w: u32, max_h: u32) -> RgbaImage {
    let (dw, dh) = fit_within(img.width, img.height, max_w, max_h);
    if (dw, dh) == (img.width, img.height) {
        return img.clone();
    }
    let (sw, sh) = (img.width as usize, img.height as usize);
    let (dw_u, dh_u) = (dw as usize, dh as usize);
    let mut out = vec![0u8; dw_u * dh_u * 4];
    let taps = |d: usize, dn: usize, sn: usize| -> ([usize; 4], usize) {
        let s0 = d * sn / dn;
        let s1 = ((d + 1) * sn / dn).max(s0 + 1).min(sn);
        let span = s1 - s0;
        let n = span.min(4);
        let mut t = [s0; 4];
        for (i, v) in t.iter_mut().enumerate().take(n) {
            *v = s0 + (i * span + span / 2) / n.max(1);
            *v = (*v).min(sn - 1);
        }
        (t, n)
    };
    let cols: Vec<([usize; 4], usize)> = (0..dw_u).map(|x| taps(x, dw_u, sw)).collect();
    for y in 0..dh_u {
        let (ry, ny) = taps(y, dh_u, sh);
        for (x, (rx, nx)) in cols.iter().enumerate() {
            let mut acc = [0u32; 4];
            for &sy in &ry[..ny] {
                for &sx in &rx[..*nx] {
                    let i = (sy * sw + sx) * 4;
                    for (a, p) in acc.iter_mut().zip(&img.pixels[i..i + 4]) {
                        *a += u32::from(*p);
                    }
                }
            }
            let n = (ny * nx) as u32;
            let o = (y * dw_u + x) * 4;
            for (d, a) in out[o..o + 4].iter_mut().zip(acc) {
                *d = ((a + n / 2) / n) as u8;
            }
        }
    }
    RgbaImage {
        width: dw,
        height: dh,
        pixels: out.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::solid_image;

    #[test]
    fn fit_within_keeps_aspect() {
        assert_eq!(fit_within(1920, 1080, 480, 480), (480, 270));
        assert_eq!(fit_within(100, 50, 480, 480), (100, 50));
        assert_eq!(fit_within(10_000, 1, 100, 100), (100, 1));
    }

    #[test]
    fn vid_06_downscale_averages() {
        let img = solid_image(1920, 1080, [10, 20, 30, 255]);
        let small = downscale(&img, 480, 270);
        assert_eq!((small.width, small.height), (480, 270));
        assert!(small.pixels.chunks(4).all(|p| p == [10, 20, 30, 255]));
        // Checkerboard 2×2 → mid grey.
        let mut px = Vec::new();
        for y in 0..4u32 {
            for x in 0..4u32 {
                let v = if (x + y) % 2 == 0 { 0 } else { 254 };
                px.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let cb = crate::texture::rgba_image(4, 4, px).unwrap_or_else(|| solid_image(1, 1, [0; 4]));
        let half = downscale(&cb, 2, 2);
        assert!(
            half.pixels.chunks(4).all(|p| p[0] == 127),
            "{:?}",
            half.pixels
        );
    }
}

//! VID-05 test pattern: grid, colour bars, centre cross and circle, screen number, name and
//! resolution. Rendered once per screen into a texture, so every compositor backend can show
//! it as an ordinary quad.

use sd_core::engines::RgbaImage;

use crate::color::Rgba;

const BG: Rgba = [24, 24, 24, 255];
const GRID: Rgba = [110, 110, 110, 255];
const WHITE: Rgba = [255, 255, 255, 255];
/// 75 % SMPTE-style bars: white, yellow, cyan, green, magenta, red, blue.
const BARS: [Rgba; 7] = [
    [191, 191, 191, 255],
    [191, 191, 0, 255],
    [0, 191, 191, 255],
    [0, 191, 0, 255],
    [191, 0, 191, 255],
    [191, 0, 0, 255],
    [0, 0, 191, 255],
];

/// What to print on the pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct PatternInfo {
    /// 1-based screen number.
    pub number: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Canvas {
    fn rect(&mut self, x: i64, y: i64, w: i64, h: i64, c: Rgba) {
        let x0 = x.clamp(0, self.w as i64) as usize;
        let x1 = (x + w).clamp(0, self.w as i64) as usize;
        let y0 = y.clamp(0, self.h as i64) as usize;
        let y1 = (y + h).clamp(0, self.h as i64) as usize;
        for yy in y0..y1 {
            for xx in x0..x1 {
                let i = (yy * self.w + xx) * 4;
                self.px[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, thickness: f32, c: Rgba) {
        let steps = (r * 8.0).max(64.0) as usize;
        for i in 0..steps {
            let t = i as f32 / steps as f32 * std::f32::consts::TAU;
            let (s, co) = t.sin_cos();
            let x = (cx + co * r - thickness / 2.0) as i64;
            let y = (cy + s * r - thickness / 2.0) as i64;
            let th = thickness.max(1.0) as i64;
            self.rect(x, y, th, th, c);
        }
    }

    /// Draws `text` with the 8×8 font scaled by `scale`, centred at `(cx, y)`.
    fn text_centered(&mut self, text: &str, cx: i64, y: i64, scale: i64, c: Rgba) {
        let glyphs: Vec<[u8; 8]> = text.chars().map(glyph).collect();
        let total = glyphs.len() as i64 * 8 * scale;
        let mut x = cx - total / 2;
        // Dark box behind the text for legibility.
        self.rect(
            x - scale * 2,
            y - scale * 2,
            total + scale * 4,
            12 * scale,
            BG,
        );
        for g in glyphs {
            for (row, bits) in g.iter().enumerate() {
                for col in 0..8 {
                    if bits & (1 << col) != 0 {
                        self.rect(x + col * scale, y + row as i64 * scale, scale, scale, c);
                    }
                }
            }
            x += 8 * scale;
        }
    }
}

/// 8×8 glyph; Cyrillic is transliterated, other unsupported characters become `?`.
fn glyph(ch: char) -> [u8; 8] {
    let code = ch as u32;
    if code < 128 {
        return font8x8::legacy::BASIC_LEGACY[code as usize];
    }
    if (0xA0..=0xFF).contains(&code) {
        return font8x8::legacy::LATIN_LEGACY[(code - 0xA0) as usize];
    }
    match translit(ch) {
        Some(c) => font8x8::legacy::BASIC_LEGACY[c as usize],
        None => font8x8::legacy::BASIC_LEGACY[b'?' as usize],
    }
}

fn translit(ch: char) -> Option<u8> {
    const UP: &[u8; 32] = b"ABVGDEZZIJKLMNOPRSTUFHCCSS'Y'EUY";
    let lower = ch.to_lowercase().next().unwrap_or(ch);
    let code = lower as u32;
    let idx = match code {
        0x430..=0x44F => (code - 0x430) as usize,
        0x451 => 5, // ё → e
        _ => return None,
    };
    let c = UP[idx];
    Some(if ch.is_uppercase() {
        c
    } else {
        c.to_ascii_lowercase()
    })
}

/// Renders the test pattern for a screen.
pub fn render_test_pattern(info: &PatternInfo) -> RgbaImage {
    let (w, h) = (info.width.max(1) as usize, info.height.max(1) as usize);
    let mut c = Canvas {
        w,
        h,
        px: BG.iter().copied().cycle().take(w * h * 4).collect(),
    };
    let (wi, hi) = (w as i64, h as i64);
    let cell = (hi / 9).max(8);
    let line = (hi / 540).max(1);
    // Grid centred on the canvas.
    let mut x = (wi / 2) % cell;
    while x < wi {
        c.rect(x, 0, line, hi, GRID);
        x += cell;
    }
    let mut y = (hi / 2) % cell;
    while y < hi {
        c.rect(0, y, wi, line, GRID);
        y += cell;
    }
    // Border, centre cross and circle.
    c.rect(0, 0, wi, line * 2, WHITE);
    c.rect(0, hi - line * 2, wi, line * 2, WHITE);
    c.rect(0, 0, line * 2, hi, WHITE);
    c.rect(wi - line * 2, 0, line * 2, hi, WHITE);
    c.rect(wi / 2 - line, 0, line * 2, hi, WHITE);
    c.rect(0, hi / 2 - line, wi, line * 2, WHITE);
    c.circle(
        w as f32 / 2.0,
        h as f32 / 2.0,
        h as f32 * 0.42,
        (line * 2) as f32,
        WHITE,
    );
    // Colour bars band.
    let bars_w = wi * 2 / 3;
    let bars_x = (wi - bars_w) / 2;
    let bars_y = hi * 58 / 100;
    let bar_w = bars_w / BARS.len() as i64;
    for (i, col) in BARS.iter().enumerate() {
        c.rect(bars_x + i as i64 * bar_w, bars_y, bar_w, hi / 7, *col);
    }
    // Number, name, resolution.
    let big = (hi / 60).max(1);
    c.text_centered(&info.number.to_string(), wi / 2, hi * 12 / 100, big, WHITE);
    let small = (hi / 200).max(1);
    c.text_centered(&info.name, wi / 2, hi * 33 / 100, small * 2, WHITE);
    let res = format!("{}x{} @ {} fps", info.width, info.height, info.fps);
    c.text_centered(&res, wi / 2, hi * 45 / 100, small * 2, WHITE);
    RgbaImage {
        width: w as u32,
        height: h as u32,
        pixels: c.px.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vid_05_test_pattern_renders_bars_grid_and_text() {
        let info = PatternInfo {
            number: 2,
            name: "Главный экран".into(),
            width: 640,
            height: 360,
            fps: 30,
        };
        let img = render_test_pattern(&info);
        assert_eq!((img.width, img.height), (640, 360));
        assert_eq!(img.pixels.len(), 640 * 360 * 4);
        let px = |x: usize, y: usize| {
            let i = (y * 640 + x) * 4;
            [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2]]
        };
        // Second bar (yellow) of the bars band.
        let bar_w = 640 * 2 / 3 / 7;
        let bx = (640 - 640 * 2 / 3) / 2 + bar_w + bar_w / 2;
        assert_eq!(px(bx, 360 * 58 / 100 + 5), [191, 191, 0]);
        // Border is white.
        assert_eq!(px(0, 100), [255, 255, 255]);
        // Text region contains white glyph pixels.
        let y0 = 360 * 12 / 100;
        let lit = (y0..y0 + 48)
            .flat_map(|y| (300..340).map(move |x| (x, y)))
            .filter(|&(x, y)| px(x, y) == [255, 255, 255])
            .count();
        assert!(lit > 20, "number not drawn ({lit})");
    }

    #[test]
    fn cyrillic_is_transliterated() {
        assert_eq!(translit('Э'), Some(b'E'));
        assert_eq!(translit('к'), Some(b'k'));
        assert_eq!(translit('ё'), Some(b'e'));
        assert_eq!(translit('漢'), None);
        assert_eq!(glyph('漢'), font8x8::legacy::BASIC_LEGACY[b'?' as usize]);
    }
}

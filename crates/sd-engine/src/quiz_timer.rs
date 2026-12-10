//! Vector Quiz Timer renderer and cue parameters (§15 / VID / CUE).
//! Generates anti-aliased vector digital numbers on screen layers for quiz countdowns,
//! presentations, and stage events.
#![allow(clippy::too_many_arguments)] // pixel helpers take a rectangle + colour

use crate::params::LayerRef;
use sd_core::engines::RgbaImage;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuizTimerParams {
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub layer: LayerRef,
    #[serde(default = "default_duration")]
    pub duration_sec: u32,
    #[serde(default = "default_text_color")]
    pub text_color: String,
    #[serde(default = "default_bg_color")]
    pub bg_color: String,
    #[serde(default = "default_true")]
    pub show_bg: bool,
    #[serde(default = "default_font_style")]
    pub font_style: String,
    #[serde(default = "default_action")]
    pub action: String,
}

fn default_duration() -> u32 {
    30
}
fn default_text_color() -> String {
    "#ffcc00".to_owned()
}
fn default_bg_color() -> String {
    "#181824ee".to_owned()
}
fn default_true() -> bool {
    true
}
fn default_font_style() -> String {
    "digital".to_owned()
}
fn default_action() -> String {
    "start".to_owned()
}

impl Default for QuizTimerParams {
    fn default() -> Self {
        Self {
            screen: None,
            layer: LayerRef::Number(2),
            duration_sec: default_duration(),
            text_color: default_text_color(),
            bg_color: default_bg_color(),
            show_bg: default_true(),
            font_style: default_font_style(),
            action: default_action(),
        }
    }
}

pub fn parse_color(s: &str) -> [u8; 4] {
    let s = s.trim().trim_start_matches('#');
    if s.eq_ignore_ascii_case("transparent") || s.is_empty() {
        return [0, 0, 0, 0];
    }
    if !s.is_ascii() {
        // Byte slicing below would panic on a multi-byte character.
        return [255, 255, 255, 255];
    }
    if s.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        ) {
            return [r, g, b, 255];
        }
    } else if s.len() == 8 {
        if let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
            u8::from_str_radix(&s[6..8], 16),
        ) {
            return [r, g, b, a];
        }
    }
    [255, 255, 255, 255]
}

/// Renders a vector timer frame into an RgbaImage (640x260).
pub fn render_timer_frame(
    seconds_remaining: u32,
    text_color: [u8; 4],
    bg_color: [u8; 4],
    show_bg: bool,
    font_style: &str,
) -> RgbaImage {
    let width = 640u32;
    let height = 260u32;
    let mut buf = vec![0u8; (width * height * 4) as usize];

    // Background card with rounded corners (radius 24)
    if show_bg && bg_color[3] > 0 {
        let r = 24.0f32;
        let pad = 8.0f32;
        let min_x = pad;
        let max_x = width as f32 - pad;
        let min_y = pad;
        let max_y = height as f32 - pad;

        for y in 0..height {
            let py = y as f32 + 0.5;
            for x in 0..width {
                let px = x as f32 + 0.5;
                if px >= min_x && px <= max_x && py >= min_y && py <= max_y {
                    let mut inside = true;
                    if px < min_x + r && py < min_y + r {
                        inside = ((px - (min_x + r)).powi(2) + (py - (min_y + r)).powi(2)) <= r * r;
                    } else if px > max_x - r && py < min_y + r {
                        inside = ((px - (max_x - r)).powi(2) + (py - (min_y + r)).powi(2)) <= r * r;
                    } else if px < min_x + r && py > max_y - r {
                        inside = ((px - (min_x + r)).powi(2) + (py - (max_y - r)).powi(2)) <= r * r;
                    } else if px > max_x - r && py > max_y - r {
                        inside = ((px - (max_x - r)).powi(2) + (py - (max_y - r)).powi(2)) <= r * r;
                    }
                    if inside {
                        let idx = ((y * width + x) * 4) as usize;
                        buf[idx..idx + 4].copy_from_slice(&bg_color);
                    }
                }
            }
        }
    }

    // The frame has room for MM:SS only: longer countdowns show 99:59 until under 100 min.
    let seconds_remaining = seconds_remaining.min(99 * 60 + 59);
    let min = seconds_remaining / 60;
    let sec = seconds_remaining % 60;
    let time_str = format!("{:02}:{:02}", min, sec);

    let char_w = 76.0f32;
    let char_h = 160.0f32;
    let colon_w = 36.0f32;
    let spacing = 16.0f32;

    let total_w = 4.0 * char_w + colon_w + 4.0 * spacing;
    let start_x = (width as f32 - total_w) / 2.0;
    let start_y = (height as f32 - char_h) / 2.0;

    let mut cur_x = start_x;
    for ch in time_str.chars() {
        if ch == ':' {
            draw_colon(
                &mut buf, width, height, cur_x, start_y, colon_w, char_h, text_color,
            );
            cur_x += colon_w + spacing;
        } else if let Some(digit) = ch.to_digit(10) {
            draw_digit(
                &mut buf,
                width,
                height,
                cur_x,
                start_y,
                char_w,
                char_h,
                digit as usize,
                text_color,
                font_style,
            );
            cur_x += char_w + spacing;
        }
    }

    RgbaImage {
        width,
        height,
        pixels: Arc::from(buf.into_boxed_slice()),
    }
}

fn blend_pixel(buf: &mut [u8], width: u32, height: u32, x: i32, y: i32, color: [u8; 4]) {
    if x < 0 || x >= width as i32 || y < 0 || y >= height as i32 {
        return;
    }
    let idx = ((y as u32 * width + x as u32) * 4) as usize;
    let src_a = color[3] as f32 / 255.0;
    if src_a >= 0.99 {
        buf[idx..idx + 4].copy_from_slice(&color);
    } else if src_a > 0.0 {
        let dst_r = buf[idx] as f32;
        let dst_g = buf[idx + 1] as f32;
        let dst_b = buf[idx + 2] as f32;
        let dst_a = buf[idx + 3] as f32 / 255.0;

        let out_a = src_a + dst_a * (1.0 - src_a);
        if out_a > 0.0 {
            buf[idx] = ((color[0] as f32 * src_a + dst_r * dst_a * (1.0 - src_a)) / out_a) as u8;
            buf[idx + 1] =
                ((color[1] as f32 * src_a + dst_g * dst_a * (1.0 - src_a)) / out_a) as u8;
            buf[idx + 2] =
                ((color[2] as f32 * src_a + dst_b * dst_a * (1.0 - src_a)) / out_a) as u8;
            buf[idx + 3] = (out_a * 255.0) as u8;
        }
    }
}

fn fill_rect(
    buf: &mut [u8],
    width: u32,
    height: u32,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    color: [u8; 4],
) {
    let ix1 = x1.floor() as i32;
    let iy1 = y1.floor() as i32;
    let ix2 = x2.ceil() as i32;
    let iy2 = y2.ceil() as i32;

    for y in iy1..iy2 {
        for x in ix1..ix2 {
            blend_pixel(buf, width, height, x, y, color);
        }
    }
}

fn draw_colon(
    buf: &mut [u8],
    width: u32,
    height: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    color: [u8; 4],
) {
    let cx = x + w / 2.0;
    let cy1 = y + h * 0.35;
    let cy2 = y + h * 0.65;
    let r = 8.0f32;

    for iy in (y as i32)..((y + h) as i32) {
        let py = iy as f32 + 0.5;
        for ix in (x as i32)..((x + w) as i32) {
            let px = ix as f32 + 0.5;
            let d1 = (px - cx).powi(2) + (py - cy1).powi(2);
            let d2 = (px - cx).powi(2) + (py - cy2).powi(2);
            if d1 <= r * r || d2 <= r * r {
                blend_pixel(buf, width, height, ix, iy, color);
            }
        }
    }
}

fn draw_digit(
    buf: &mut [u8],
    width: u32,
    height: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    digit: usize,
    color: [u8; 4],
    font_style: &str,
) {
    // 7-segment layout:
    //   --0--
    //  |     |
    //  1     2
    //  |     |
    //   --3--
    //  |     |
    //  4     5
    //  |     |
    //   --6--
    let segs: [[bool; 7]; 10] = [
        [true, true, true, false, true, true, true],     // 0
        [false, false, true, false, false, true, false], // 1
        [true, false, true, true, true, false, true],    // 2
        [true, false, true, true, false, true, true],    // 3
        [false, true, true, true, false, true, false],   // 4
        [true, true, false, true, false, true, true],    // 5
        [true, true, false, true, true, true, true],     // 6
        [true, false, true, false, false, true, false],  // 7
        [true, true, true, true, true, true, true],      // 8
        [true, true, true, true, false, true, true],     // 9
    ];

    let active = segs[digit % 10];
    let thick = if font_style == "bold" {
        16.0f32
    } else if font_style == "mono" {
        10.0f32
    } else {
        13.0f32
    };
    let gap = if font_style == "digital" {
        3.0f32
    } else {
        1.5f32
    };
    let half_h = h / 2.0;

    // Segment 0: Top horizontal
    if active[0] {
        fill_rect(
            buf,
            width,
            height,
            x + thick + gap,
            y,
            x + w - thick - gap,
            y + thick,
            color,
        );
    }
    // Segment 1: Top-Left vertical
    if active[1] {
        fill_rect(
            buf,
            width,
            height,
            x,
            y + thick + gap,
            x + thick,
            y + half_h - gap,
            color,
        );
    }
    // Segment 2: Top-Right vertical
    if active[2] {
        fill_rect(
            buf,
            width,
            height,
            x + w - thick,
            y + thick + gap,
            x + w,
            y + half_h - gap,
            color,
        );
    }
    // Segment 3: Middle horizontal
    if active[3] {
        fill_rect(
            buf,
            width,
            height,
            x + thick + gap,
            y + half_h - thick / 2.0,
            x + w - thick - gap,
            y + half_h + thick / 2.0,
            color,
        );
    }
    // Segment 4: Bottom-Left vertical
    if active[4] {
        fill_rect(
            buf,
            width,
            height,
            x,
            y + half_h + gap,
            x + thick,
            y + h - thick - gap,
            color,
        );
    }
    // Segment 5: Bottom-Right vertical
    if active[5] {
        fill_rect(
            buf,
            width,
            height,
            x + w - thick,
            y + half_h + gap,
            x + w,
            y + h - thick - gap,
            color,
        );
    }
    // Segment 6: Bottom horizontal
    if active[6] {
        fill_rect(
            buf,
            width,
            height,
            x + thick + gap,
            y + h - thick,
            x + w - thick - gap,
            y + h,
            color,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_color_accepts_hex_and_survives_non_ascii_input() {
        assert_eq!(parse_color("#ffcc00"), [255, 204, 0, 255]);
        assert_eq!(parse_color("#181824ee"), [0x18, 0x18, 0x24, 0xee]);
        assert_eq!(parse_color("transparent"), [0, 0, 0, 0]);
        // 6 bytes but 2 characters: slicing at byte 2 used to panic the engine thread.
        assert_eq!(parse_color("€€"), [255, 255, 255, 255]);
        assert_eq!(parse_color("#жёлтый!"), [255, 255, 255, 255]);
    }
}

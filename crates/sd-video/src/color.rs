//! `#rrggbb[aa]` colour parsing.

use crate::error::VideoError;

/// Straight-alpha RGBA8 colour.
pub type Rgba = [u8; 4];

pub const BLACK: Rgba = [0, 0, 0, 255];

/// Parses `#rrggbb` or `#rrggbbaa` (the leading `#` is optional, case-insensitive).
pub fn parse_color(s: &str) -> Result<Rgba, VideoError> {
    let hex = s.trim().trim_start_matches('#');
    let bad = || VideoError::BadColor(s.to_owned());
    if !(hex.len() == 6 || hex.len() == 8) || !hex.is_ascii() {
        return Err(bad());
    }
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| bad());
    let a = if hex.len() == 8 { byte(6)? } else { 255 };
    Ok([byte(0)?, byte(2)?, byte(4)?, a])
}

/// Like [`parse_color`] but falls back to opaque black (used for screen backgrounds, which
/// are validated by `sd-model`).
pub fn parse_color_or_black(s: &str) -> Rgba {
    parse_color(s).unwrap_or(BLACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rgb_and_rgba() {
        assert_eq!(parse_color("#ff8000").ok(), Some([255, 128, 0, 255]));
        assert_eq!(parse_color("#FF800080").ok(), Some([255, 128, 0, 128]));
        assert!(parse_color("#fff").is_err());
        assert!(parse_color("#gg0000").is_err());
        assert!(parse_color("#ффф000").is_err());
        assert_eq!(parse_color_or_black("nope"), BLACK);
    }
}

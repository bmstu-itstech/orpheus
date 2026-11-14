//! DOC-10 / DOC-11: pixel size of a page rendered inside a box, preserving aspect ratio.
//! Pages of different proportions are each fitted independently.

/// Size in pixels of a `page_w × page_h` (points) page fitted inside `max_w × max_h` pixels,
/// preserving the aspect ratio. At least one side touches the box; both sides are ≥ 1.
/// `None` for degenerate input (non-finite / non-positive page size, empty box).
pub fn fit_inside(page_w: f32, page_h: f32, max_w: u32, max_h: u32) -> Option<(u32, u32)> {
    if !(page_w.is_finite() && page_h.is_finite()) || page_w <= 0.0 || page_h <= 0.0 {
        return None;
    }
    if max_w == 0 || max_h == 0 {
        return None;
    }
    let (pw, ph) = (f64::from(page_w), f64::from(page_h));
    let scale = (f64::from(max_w) / pw).min(f64::from(max_h) / ph);
    let w = (pw * scale).round().clamp(1.0, f64::from(max_w)) as u32;
    let h = (ph * scale).round().clamp(1.0, f64::from(max_h)) as u32;
    Some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn doc_11_landscape_and_portrait_pages_fit_the_same_box() {
        // 16:9 slide into a 1920×1080 screen
        assert_eq!(fit_inside(960.0, 540.0, 1920, 1080), Some((1920, 1080)));
        // A4 portrait into a 1920×1080 screen → pillarboxed
        assert_eq!(fit_inside(595.0, 842.0, 1920, 1080), Some((763, 1080)));
        // 4:3 slide into 16:9
        assert_eq!(fit_inside(720.0, 540.0, 1920, 1080), Some((1440, 1080)));
        // very wide page
        assert_eq!(fit_inside(10_000.0, 1.0, 100, 100), Some((100, 1)));
    }

    #[test]
    fn degenerate_inputs_are_rejected() {
        assert_eq!(fit_inside(0.0, 10.0, 10, 10), None);
        assert_eq!(fit_inside(f32::NAN, 10.0, 10, 10), None);
        assert_eq!(fit_inside(10.0, 10.0, 0, 10), None);
    }

    proptest! {
        #[test]
        fn doc_10_fit_preserves_aspect_and_stays_inside(
            pw in 1.0f32..5000.0, ph in 1.0f32..5000.0, mw in 1u32..8000, mh in 1u32..8000
        ) {
            let (w, h) = fit_inside(pw, ph, mw, mh).unwrap();
            prop_assert!(w >= 1 && h >= 1 && w <= mw && h <= mh);
            prop_assert!(w == mw || h == mh || w == 1 || h == 1);
            // aspect error bounded by rounding (one pixel on either side), unless clamped to 1 px min
            let (pw_f, ph_f) = (f64::from(pw), f64::from(ph));
            let scale = (f64::from(mw) / pw_f).min(f64::from(mh) / ph_f);
            if pw_f * scale >= 0.5 && ph_f * scale >= 0.5 {
                let target = pw_f / ph_f;
                let lo = (f64::from(w) - 1.0).max(0.5) / (f64::from(h) + 1.0);
                let hi = (f64::from(w) + 1.0) / (f64::from(h) - 1.0).max(0.5);
                prop_assert!(lo <= target * 1.0001 && target <= hi * 1.0001);
            }
        }
    }
}

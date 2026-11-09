use std::time::{Duration, Instant};

use image::{Delay, Frame, ImageFormat};

use super::*;

fn solid(w: u32, h: u32, c: [u8; 4]) -> image::RgbaImage {
    image::RgbaImage::from_pixel(w, h, image::Rgba(c))
}

fn wait_ready(src: &mut dyn VideoSource) -> SourceStatus {
    let t0 = Instant::now();
    loop {
        let s = src.status();
        if s != SourceStatus::Loading || t0.elapsed() > Duration::from_secs(10) {
            return s;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn write_gif(path: &Path, colors: &[[u8; 4]], delay_ms: u32) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = image::codecs::gif::GifEncoder::new(file);
    let frames = colors.iter().map(|c| {
        Frame::from_parts(
            solid(8, 6, *c),
            0,
            0,
            Delay::from_numer_denom_ms(delay_ms, 1),
        )
    });
    enc.encode_frames(frames).unwrap();
}

#[test]
fn vid_22_still_formats_decode() {
    let dir = tempfile::tempdir().unwrap();
    let img = solid(16, 9, [200, 10, 20, 255]);
    let cache = ImageCache::new(DEFAULT_IMAGE_BUDGET);
    for (ext, fmt) in [
        ("png", ImageFormat::Png),
        ("jpg", ImageFormat::Jpeg),
        ("bmp", ImageFormat::Bmp),
        ("webp", ImageFormat::WebP),
    ] {
        let p = dir.path().join(format!("img.{ext}"));
        if fmt == ImageFormat::Jpeg {
            image::DynamicImage::ImageRgba8(img.clone())
                .into_rgb8()
                .save_with_format(&p, fmt)
                .unwrap();
        } else {
            img.save_with_format(&p, fmt).unwrap();
        }
        let mut src = ImageSource::open(&cache, &p);
        assert_eq!(wait_ready(&mut src), SourceStatus::Ready, "{ext}");
        assert_eq!(src.info().unwrap().size, (16, 9));
        let f = src.frame_at(TimeUs::ZERO).unwrap();
        let px = &f.image.pixels[..4];
        assert!(px[0] > 180 && px[1] < 40 && px[3] == 255, "{ext}: {px:?}");
    }
}

#[test]
fn vid_22_gif_animation_frames_follow_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("anim.gif");
    write_gif(
        &p,
        &[[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]],
        100,
    );
    let cache = ImageCache::new(DEFAULT_IMAGE_BUDGET);
    let mut src = ImageSource::open(&cache, &p);
    assert_eq!(wait_ready(&mut src), SourceStatus::Ready);
    assert_eq!(src.info().unwrap().duration, Some(TimeUs::from_millis(300)));
    src.play(TimeUs::ZERO);
    let colour = |s: &mut ImageSource, ms: i64| {
        let f = s.frame_at(TimeUs::from_millis(ms)).unwrap();
        [f.image.pixels[0], f.image.pixels[1], f.image.pixels[2]]
    };
    assert_eq!(colour(&mut src, 50), [255, 0, 0]);
    assert_eq!(colour(&mut src, 150), [0, 255, 0]);
    assert_eq!(colour(&mut src, 250), [0, 0, 255]);
    assert_eq!(colour(&mut src, 350), [255, 0, 0], "loops forever");
    src.pause(TimeUs::from_millis(350));
    assert_eq!(colour(&mut src, 999), [255, 0, 0], "paused");
}

#[test]
fn vid_24_broken_and_missing_files_fail_with_typed_errors() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.png");
    std::fs::write(&bad, b"\x89PNG\r\n\x1a\nthis is not a png").unwrap();
    let cache = ImageCache::new(DEFAULT_IMAGE_BUDGET);
    let mut src = ImageSource::open(&cache, &bad);
    assert!(matches!(
        wait_ready(&mut src),
        SourceStatus::Failed(VideoError::Decode { .. } | VideoError::Unsupported { .. })
    ));
    let txt = dir.path().join("notes.txt");
    std::fs::write(&txt, b"hello").unwrap();
    let mut src = ImageSource::open(&cache, &txt);
    assert!(matches!(
        wait_ready(&mut src),
        SourceStatus::Failed(VideoError::Unsupported { .. })
    ));
    let mut src = ImageSource::open(&cache, &dir.path().join("missing.png"));
    assert!(matches!(
        wait_ready(&mut src),
        SourceStatus::Failed(VideoError::NotFound(_))
    ));
}

#[test]
fn vid_34_lru_budget_evicts_least_recently_used() {
    let dir = tempfile::tempdir().unwrap();
    // Each image = 32×32×4 = 4096 bytes; budget fits two.
    let cache = ImageCache::new(2 * 4096);
    let paths: Vec<PathBuf> = (0..3)
        .map(|i| {
            let p = dir.path().join(format!("{i}.png"));
            solid(32, 32, [i as u8, 0, 0, 255]).save(&p).unwrap();
            p
        })
        .collect();
    let load = |p: &Path| {
        let rx = cache.request(p);
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap()
    };
    load(&paths[0]);
    load(&paths[1]);
    load(&paths[0]); // touch 0 → 1 is now LRU
    load(&paths[2]);
    assert!(cache.get(&paths[0]).is_some());
    assert!(cache.get(&paths[1]).is_none(), "LRU entry evicted");
    assert!(cache.get(&paths[2]).is_some());
    let s = cache.stats();
    assert_eq!((s.entries, s.bytes, s.hits), (2, 8192, 1));
    cache.invalidate(&paths[0]);
    assert_eq!(cache.stats().bytes, 4096);
}

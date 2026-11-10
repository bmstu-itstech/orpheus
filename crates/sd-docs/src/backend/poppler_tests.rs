//! Tests of the poppler CLI backend. Pure parts always run; `*_real_poppler_*` tests run the
//! installed tools and are skipped (with a note) when poppler is not available.

use super::*;
use crate::testutil::{build_pdf, build_pdf_rotated};

const PDFINFO_SAMPLE: &str = "\
Title:           Deck
Producer:        LibreOffice 25.8
JavaScript:      no
Pages:           3
Encrypted:       no
Page    1 size:  960 x 540 pts
Page    1 rot:   0
Page    2 size:  595.276 x 841.89 pts (A4)
Page    2 rot:   90
Page    3 size:  612 x 792 pts (letter)
Page    3 rot:   -90
File size:       564 bytes
PDF version:     1.4
";

#[test]
fn doc_01_poppler_version_parsing() {
    assert_eq!(
        parse_version("pdftoppm version 26.09.0\nCopyright 2005-2026 The Poppler Developers"),
        Some("26.09.0".into())
    );
    assert_eq!(
        parse_version("pdftoppm version 0.86.1"),
        Some("0.86.1".into())
    );
    assert_eq!(parse_version("Usage: pdftoppm [options]"), None);
}

#[test]
fn doc_10_pdfinfo_parsing_sizes_and_rotation() {
    let i = parse_pdfinfo(PDFINFO_SAMPLE).unwrap();
    assert_eq!(i.pages, 3);
    assert_eq!(i.geoms[0].rotated(), (960.0, 540.0));
    assert_eq!(i.geoms[1].rot, 90);
    let (w, h) = i.geoms[1].rotated();
    assert!((w - 841.89).abs() < 0.01 && (h - 595.276).abs() < 0.01);
    assert_eq!(i.geoms[2].rot, 270, "negative /Rotate is normalised");
    assert_eq!(i.geoms[2].rotated(), (792.0, 612.0));
}

#[test]
fn doc_10_pdfinfo_parsing_tolerates_decimal_comma_and_reports_gaps() {
    let i = parse_pdfinfo("Pages: 1\nPage    1 size:  595,5 x 842 pts\n").unwrap();
    assert_eq!(i.geoms[0].rotated(), (595.5, 842.0));
    assert!(matches!(
        parse_pdfinfo("Pages: 2\nPage    1 size:  10 x 10 pts\n"),
        Err(DocsError::Corrupt(_))
    ));
    assert!(matches!(
        parse_pdfinfo("Title: x\n"),
        Err(DocsError::Corrupt(_))
    ));
    // `Page size:` (pdfinfo without -f/-l) is not a per-page line.
    assert!(
        parse_pdfinfo("Pages: 0\nPage size: 1 x 1 pts\n")
            .unwrap()
            .geoms
            .is_empty()
    );
}

#[test]
fn doc_10_render_args_target_exact_size_and_swap_for_rotated_pages() {
    let pdf = Path::new("/abs/deck.pdf");
    let g = PageGeom {
        w: 960.0,
        h: 540.0,
        rot: 0,
    };
    let a: Vec<String> = render_args(pdf, 4, g, 1920, 1080)
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        a,
        [
            "-f",
            "5",
            "-l",
            "5",
            "-cropbox",
            "-scale-to-x",
            "1920",
            "-scale-to-y",
            "1080",
            "/abs/deck.pdf"
        ]
    );
    let r = PageGeom { rot: 90, ..g };
    let a: Vec<String> = render_args(pdf, 0, r, 1080, 1920)
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(&a[5..9], ["-scale-to-x", "1920", "-scale-to-y", "1080"]);
    let i: Vec<String> = info_args(pdf)
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(i[..3], ["-f", "1", "-l"]);
    assert_eq!(i[4], "/abs/deck.pdf");
}

fn ppm(header: &str, w: usize, h: usize) -> Vec<u8> {
    let mut v = header.as_bytes().to_vec();
    for i in 0..w * h {
        v.extend_from_slice(&[i as u8, 2, 3]);
    }
    v
}

#[test]
fn doc_41_ppm_parsing_accepts_valid_and_rejects_malformed() {
    let d = ppm("P6\n2 3\n255\n", 2, 3);
    let (w, h, rgb) = parse_ppm(&d).unwrap();
    assert_eq!((w, h, rgb.len()), (2, 3, 18));
    assert_eq!(&rgb[3..6], &[1, 2, 3]);

    let d = ppm("P6 # comment\n2 # w\n 1 255 ", 2, 1);
    assert_eq!(parse_ppm(&d).unwrap().0, 2);

    for bad in [
        b"P3\n1 1\n255\n0 0 0".to_vec(),
        b"P6\n1 1\n65535\n\0\0\0\0\0\0".to_vec(),
        b"P6\n2 2\n255\n\0\0\0".to_vec(), // truncated raster
        b"P6\n0 2\n255\n".to_vec(),
        b"P6\n99999999 99999999\n255\n".to_vec(),
        b"P6\n1".to_vec(),
        b"".to_vec(),
    ] {
        assert!(
            matches!(parse_ppm(&bad), Err(DocsError::Corrupt(_))),
            "{:?}",
            String::from_utf8_lossy(&bad)
        );
    }
}

#[test]
fn doc_10_rgb_to_rgba_exact_and_resized() {
    let rgb = [10, 20, 30, 40, 50, 60];
    let img = to_rgba(2, 1, &rgb, 2, 1);
    assert_eq!(&*img.pixels, &[10, 20, 30, 255, 40, 50, 60, 255]);
    // poppler rounded to 2×1, we asked for 3×2 → exact output size, nearest neighbour
    let img = to_rgba(2, 1, &rgb, 3, 2);
    assert_eq!((img.width, img.height, img.pixels.len()), (3, 2, 24));
    assert_eq!(&img.pixels[..4], &[10, 20, 30, 255]);
    assert_eq!(&img.pixels[20..], &[40, 50, 60, 255]);
}

#[test]
fn doc_01_poppler_override_is_the_only_candidate_and_missing_is_typed() {
    let c = candidate_dirs(Some(Path::new("/opt/poppler/bin")));
    assert_eq!(c, vec![PathBuf::from("/opt/poppler/bin")]);
    let e = locate_in(&[PathBuf::from("/definitely/not/here")]);
    assert!(matches!(e, Err(DocsError::PopplerNotFound { .. })));
    let all = candidate_dirs(None);
    for d in platform::tool_dirs() {
        assert!(all.contains(&d), "{} not searched", d.display());
    }
}

#[cfg(unix)]
#[test]
fn doc_01_poppler_located_in_folder_with_both_tools() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = |name: &str, body: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script("pdftoppm", "echo 'pdftoppm version 24.02.0' >&2");
    assert!(
        locate_in(&[dir.path().to_path_buf()]).is_err(),
        "needs pdfinfo too"
    );
    script("pdfinfo", "exit 0");
    let t = locate_in(&[dir.path().to_path_buf()]).unwrap();
    assert_eq!(t.version, "24.02.0");
    assert_eq!(t.dir(), dir.path());
    // the override may name a tool instead of its folder
    let c = candidate_dirs(Some(&dir.path().join("pdftoppm")));
    assert_eq!(c, vec![dir.path().to_path_buf()]);
}

#[cfg(unix)]
#[test]
fn doc_41_hung_tool_is_killed_at_the_deadline() {
    let mut cmd = Command::new("sleep");
    cmd.arg("30");
    let t0 = Instant::now();
    let r = run_capture(cmd, Duration::from_millis(200), 1024);
    assert!(matches!(r, Err(DocsError::RenderTimeout(_))), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(5));
    // output larger than the cap is refused
    let mut cmd = Command::new("sh");
    cmd.args(["-c", "yes | head -c 100000"]);
    assert!(matches!(
        run_capture(cmd, Duration::from_secs(10), 1000),
        Err(DocsError::Limit(_))
    ));
}

// ─────────────── real poppler (skipped when not installed) ───────────────

pub(crate) fn real_backend() -> Option<PopplerBackend> {
    let b = PopplerBackend::new(None, Duration::from_secs(30));
    match b.tools() {
        Ok(t) => {
            eprintln!("poppler {} in {}", t.version, t.dir().display());
            Some(b)
        }
        Err(e) => {
            eprintln!("NOTE: poppler not available, skipping real rendering test ({e})");
            None
        }
    }
}

#[test]
fn doc_10_real_poppler_renders_mixed_page_sizes_and_rotation() {
    let Some(b) = real_backend() else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.pdf");
    std::fs::write(
        &p,
        build_pdf_rotated(&[(960.0, 540.0, 0), (595.0, 842.0, 0), (595.0, 842.0, 90)]),
    )
    .unwrap();
    let d = b.open(&p).unwrap();
    assert_eq!(d.page_count(), 3);
    assert_eq!(d.page_size(0).unwrap(), (960.0, 540.0));
    assert_eq!(d.page_size(1).unwrap(), (595.0, 842.0));
    assert_eq!(d.page_size(2).unwrap(), (842.0, 595.0), "after /Rotate 90");
    for (i, (w, h)) in [(192, 108), (119, 168), (168, 119)].into_iter().enumerate() {
        let img = d.render(i as u32, w, h).unwrap();
        assert_eq!((img.width, img.height), (w, h), "page {i}");
        assert_eq!(img.pixels.len(), (w * h * 4) as usize);
    }
    // Page 1: white background, blue square at the bottom-left (PDF y grows upwards).
    let img = d.render(0, 192, 108).unwrap();
    let px = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        [
            img.pixels[i],
            img.pixels[i + 1],
            img.pixels[i + 2],
            img.pixels[i + 3],
        ]
    };
    assert_eq!(px(150, 10), [255, 255, 255, 255], "background");
    assert_eq!(px(7, 100), [0, 0, 255, 255], "blue square");
    assert!(matches!(d.render(3, 10, 10), Err(DocsError::Limit(_))));
}

#[test]
fn doc_41_real_poppler_rejects_corrupt_and_missing_files() {
    let Some(b) = real_backend() else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("bad.pdf");
    std::fs::write(&p, b"%PDF-1.4\n garbage garbage").unwrap();
    assert!(matches!(b.open(&p), Err(DocsError::Corrupt(_))));
    assert!(matches!(
        b.open(&dir.path().join("nope.pdf")),
        Err(DocsError::NotFound(_))
    ));
    // a file name that looks like an option is still a file
    let dash = dir.path().join("-v.pdf");
    std::fs::write(&dash, build_pdf(&[(100.0, 100.0)])).unwrap();
    assert_eq!(b.open(&dash).unwrap().page_count(), 1);
}

/// S-4 / DOC-10: one 1080p page per `pdftoppm` run. Budget 100 ms (ADR 0005 S-4); the
/// assertion is generous (machines under test load) — the measured number is printed.
#[test]
fn doc_10_real_poppler_1080p_render_time() {
    let Some(b) = real_backend() else { return };
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("t.pdf");
    std::fs::write(&p, build_pdf(&[(960.0, 540.0); 4])).unwrap();
    let t0 = Instant::now();
    let d = b.open(&p).unwrap();
    let open = t0.elapsed();
    let mut times = Vec::new();
    for i in 0..4 {
        let t = Instant::now();
        let img = d.render(i, 1920, 1080).unwrap();
        times.push(t.elapsed());
        assert_eq!((img.width, img.height), (1920, 1080));
    }
    times.sort();
    eprintln!(
        "poppler: open {:?}, 1080p render min {:?} median {:?} max {:?}",
        open, times[0], times[2], times[3]
    );
    assert!(times[0] < Duration::from_secs(2), "{times:?}");
}

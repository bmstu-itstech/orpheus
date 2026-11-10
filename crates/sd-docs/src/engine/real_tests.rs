//! End-to-end engine tests with the **real** fallback renderer (poppler CLI) and, when present,
//! real LibreOffice. Each test is skipped with a note when its tool is not installed. The
//! measured times are printed (`--nocapture`) and recorded in ADR 0010.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use super::*;
use crate::backend::auto::{RendererKind, detect_pdf_renderer};
use crate::backend::poppler::PopplerBackend;
use crate::testutil::{TestSlide, build_pdf, build_pptx};

/// Poll until `pick` matches an event (or fail after `secs`).
fn wait_event<T>(e: &mut DocsEngine, secs: u64, mut pick: impl FnMut(&DocEvent) -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        for ev in e.poll() {
            if let DocEvent::Failed { error, hint, .. } = &ev {
                panic!("document failed: {error} ({hint})");
            }
            if let Some(v) = pick(&ev) {
                return v;
            }
        }
        assert!(Instant::now() < deadline, "event not received in {secs} s");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn lit_share(img: &RgbaImage) -> f64 {
    let n = img
        .pixels
        .chunks_exact(4)
        .filter(|p| p[..3] != [255, 255, 255])
        .count();
    n as f64 / (img.width as f64 * img.height as f64)
}

/// DOC-10 with the production engine (`DocsEngine::new` → PDFium or poppler): the first page
/// is rendered on the render worker (not the caller's thread), the neighbours are prefetched
/// in the background, and switching to the next slide is then a cache hit.
#[test]
fn doc_10_real_renderer_prefetch_makes_next_slide_instant() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = DocsConfig::new(dir.path().join("cache"));
    let renderer = match detect_pdf_renderer(&cfg) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("NOTE: no PDF renderer, skipping ({e})");
            return;
        }
    };
    let pdf = dir.path().join("deck.pdf");
    std::fs::write(&pdf, build_pdf(&[(960.0, 540.0); 8])).unwrap();
    let mut e = DocsEngine::new(cfg).unwrap();
    let a = AssetId::new();
    let t = Instant::now();
    assert_eq!(e.open(&a, &pdf).unwrap(), None, "PDF opens asynchronously");
    let pages = wait_event(&mut e, 30, |ev| match ev {
        DocEvent::Opened { info, .. } => Some(info.pages),
        _ => None,
    });
    let open = t.elapsed();
    assert_eq!(pages, 8);

    let t = Instant::now();
    let p1 = e.render_page(&a, 1, 1920, 1080).unwrap();
    let cold = t.elapsed();
    assert_eq!((p1.width, p1.height), (1920, 1080));
    let t = Instant::now();
    wait_event(&mut e, 30, |ev| {
        matches!(ev, DocEvent::PageReady { page: 2, .. }).then_some(())
    });
    let prefetch_next = t.elapsed();
    let t = Instant::now();
    let p2 = e.render_page(&a, 2, 1920, 1080).unwrap();
    let switch = t.elapsed();
    assert_eq!((p2.width, p2.height), (1920, 1080));
    eprintln!(
        "{}: open {open:?}, cold 1080p page {cold:?}, next page prefetched after {prefetch_next:?}, \
         slide switch (cache hit) {switch:?}",
        renderer.detail
    );
    // NFR-05 budget for reacting to a click is 100 ms; a prefetched page is a cache hit.
    assert!(switch < Duration::from_millis(50), "{switch:?}");
}

/// DOC-01/04/10: PPTX → LibreOffice → PDF → **poppler** → RGBA, the full fallback pipeline.
#[test]
fn doc_04_real_pptx_to_pdf_to_poppler_pipeline() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let conv = Arc::new(LibreOfficeConverter::new(
        None,
        ConversionCache::new(cache.clone()).profile_dir(),
    ));
    if let Err(e) = conv.soffice() {
        eprintln!("NOTE: skipping PPTX → poppler pipeline test: {e}");
        return;
    }
    let poppler = PopplerBackend::new(None, Duration::from_secs(30));
    if let Err(e) = poppler.tools() {
        eprintln!("NOTE: skipping PPTX → poppler pipeline test: {e}");
        return;
    }
    let mut e = DocsEngine::with_parts(DocsConfig::new(&cache), Arc::new(poppler), conv).unwrap();
    let pptx = dir.path().join("deck.pptx");
    let slides = [
        TestSlide::new("Welcome to Orpheus").notes("say hello"),
        TestSlide::new("Second slide"),
        TestSlide::new("Thanks").notes("bow"),
    ];
    std::fs::write(&pptx, build_pptx(&slides, false)).unwrap();
    let a = AssetId::new();
    let t = Instant::now();
    assert_eq!(e.open(&a, &pptx).unwrap(), None);
    let info = wait_event(&mut e, 150, |ev| match ev {
        DocEvent::Opened { info, .. } => Some(info.clone()),
        _ => None,
    });
    let convert = t.elapsed();
    assert_eq!(info.pages, 3);
    assert_eq!(info.notes[0], "say hello");
    assert_eq!(info.notes[2], "bow");
    let t = Instant::now();
    let img = e.render_page(&a, 1, 1920, 1080).unwrap();
    let render = t.elapsed();
    assert_eq!(img.width, 1920, "16:9 slide fills the width");
    let lit = lit_share(&img);
    eprintln!(
        "PPTX → PDF {convert:?}; poppler 1080p slide {render:?} ({}×{}, {:.1}% non-white)",
        img.width,
        img.height,
        lit * 100.0
    );
    assert!(lit > 0.001, "the slide title must be drawn");
}

/// The active renderer is reported (pre-show / About) and is poppler when PDFium is absent.
#[test]
fn doc_01_active_renderer_is_reported() {
    let cfg = DocsConfig::new(std::env::temp_dir());
    match detect_pdf_renderer(&cfg) {
        Ok(r) => {
            eprintln!("active PDF renderer: {}", r.detail);
            assert!(matches!(
                r.kind,
                RendererKind::Pdfium | RendererKind::Poppler
            ));
        }
        Err(e) => {
            assert!(matches!(e, DocsError::NoPdfRenderer { .. }));
            assert!(e.hint().contains("poppler"));
        }
    }
}

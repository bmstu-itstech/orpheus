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

#[test]
#[ignore = "requires ffmpeg, ffprobe, LibreOffice and Poppler"]
fn embedded_movie_gif_and_audio_are_prepared_for_audience_only() {
    check_embedded_movies(true)
}

#[test]
#[ignore = "requires ffmpeg, ffprobe and Poppler"]
fn mixed_media_preparation_from_exported_pdf() {
    check_embedded_movies(false)
}

fn check_embedded_movies(real_office: bool) {
    use std::{
        io::{Cursor, Read, Write},
        process::Command,
    };
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for (name, src) in [
        ("clip.mp4", "testsrc2=size=64x48:rate=10"),
        ("anim.gif", "testsrc=size=32x32:rate=5"),
        ("tone.wav", "sine=frequency=440"),
    ] {
        assert!(
            Command::new("ffmpeg")
                .current_dir(root)
                .args([
                    "-nostdin",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    src,
                    "-t",
                    "1",
                    name
                ])
                .status()
                .unwrap()
                .success()
        );
    }
    let src = build_pptx(
        &[
            TestSlide::new("Opening"),
            TestSlide::new("Movie and sound"),
            TestSlide::new("GIF"),
            TestSlide::new("Still"),
        ],
        false,
    );
    let mut orig = zip::ZipArchive::new(Cursor::new(src)).unwrap();
    let path = root.join("embedded.pptx");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..orig.len() {
        let mut f = orig.by_index(i).unwrap();
        let mut xml = String::new();
        f.read_to_string(&mut xml).unwrap();
        let name = f.name();
        for (page, id, media, tag, kind) in [
            (2, 81, "clip.mp4", "a:videoFile r:link", "video"),
            (2, 82, "tone.wav", "a:audioFile r:link", "audio"),
            (3, 83, "anim.gif", "a:blip r:embed", "image"),
        ] {
            if name == format!("ppt/slides/slide{page}.xml") {
                let tag = format!("<{tag}=\"rId{id}\"/>");
                let (nv, fill) = if kind == "image" {
                    ("".into(), tag)
                } else {
                    (tag, "".into())
                };
                let pic = format!(
                    r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="media"/><p:cNvPicPr/><p:nvPr>{nv}</p:nvPr></p:nvPicPr><p:blipFill>{fill}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="3000000" cy="2000000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
                );
                xml = xml.replace("</p:spTree>", &format!("{pic}</p:spTree>"));
            } else if name == format!("ppt/slides/_rels/slide{page}.xml.rels") {
                xml=xml.replace("</Relationships>",&format!(r#"<Relationship Id="rId{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="../media/{media}"/></Relationships>"#));
            }
        }
        if name == "[Content_Types].xml" {
            xml=xml.replace("</Types>",r#"<Default Extension="mp4" ContentType="video/mp4"/><Default Extension="gif" ContentType="image/gif"/><Default Extension="wav" ContentType="audio/wav"/></Types>"#);
        }
        z.start_file(name, options).unwrap();
        z.write_all(xml.as_bytes()).unwrap();
    }
    for name in ["clip.mp4", "anim.gif", "tone.wav"] {
        z.start_file(format!("ppt/media/{name}"), options).unwrap();
        z.write_all(&std::fs::read(root.join(name)).unwrap())
            .unwrap();
    }
    z.finish().unwrap();
    #[derive(Debug)]
    struct PdfFixture;
    impl PresentationConverter for PdfFixture {
        fn detect(&self) -> Result<String, DocsError> {
            Ok("pdf-fixture".into())
        }
        fn convert(
            &self,
            _: &Path,
            dir: &Path,
            _: Duration,
            _: &AtomicBool,
            _: &mut dyn FnMut(f32),
        ) -> Result<PathBuf, DocsError> {
            let path = dir.join("fixture.pdf");
            std::fs::write(&path, build_pdf(&[(960., 540.); 4]))?;
            Ok(path)
        }
    }
    let cfg = DocsConfig::new(root.join("cache"));
    let mut e = if real_office {
        DocsEngine::new(cfg)
    } else {
        DocsEngine::with_parts(
            cfg,
            Arc::new(PopplerBackend::new(None, Duration::from_secs(30))),
            Arc::new(PdfFixture),
        )
    }
    .unwrap();
    let a = AssetId::new();
    e.open(&a, &path).unwrap();
    let start = Instant::now();
    wait_event(&mut e, 180, |ev| {
        matches!(ev, DocEvent::StillsReady { .. }).then_some(())
    });
    assert!(e.render_page(&a, 1, 320, 180).is_ok());
    let still_time = start.elapsed();
    let info = wait_event(&mut e, 180, |ev| match ev {
        DocEvent::Opened { info, .. } => Some(info.clone()),
        _ => None,
    });
    assert_eq!(info.pages, 4);
    eprintln!(
        "static page {still_time:?}; complete with video/GIF/audio {:?}",
        start.elapsed()
    );
    let (movie, false) = e
        .page_movie(&a, 2)
        .unwrap_or_else(|| panic!("{:?}", info.warnings))
    else {
        panic!("video should play once")
    };
    let (gif, true) = e
        .page_movie(&a, 3)
        .unwrap_or_else(|| panic!("{:?}", info.warnings))
    else {
        panic!("GIF should loop")
    };
    assert!(e.page_movie(&a, 4).is_none());
    for path in [movie.as_path(), gif.as_path()] {
        let frames = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-map", "0:v", "-vf", "scale=64:36", "-f", "framemd5", "-"])
            .output()
            .unwrap();
        assert!(frames.status.success());
        let text = String::from_utf8(frames.stdout).unwrap();
        assert!(
            text.lines()
                .filter(|l| !l.starts_with('#'))
                .filter_map(|l| l.rsplit(',').next())
                .collect::<std::collections::HashSet<_>>()
                .len()
                > 1,
            "frames must change"
        );
    }
    let pcm = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&movie)
        .args(["-map", "0:a", "-f", "s16le", "-"])
        .output()
        .unwrap();
    assert!(pcm.status.success() && pcm.stdout.iter().any(|b| *b != 0));
    assert_eq!(e.render_page(&a, 2, 320, 180).unwrap().width, 320);

    // Resizing the embedded video must invalidate that encode; the
    // independent GIF must be linked from the previous encode after refresh.
    let updated = root.join("edit.pptx");
    let mut orig = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(&updated).unwrap());
    for i in 0..orig.len() {
        let mut f = orig.by_index(i).unwrap();
        if f.name() == "ppt/slides/slide2.xml" {
            let mut xml = String::new();
            f.read_to_string(&mut xml).unwrap();
            z.start_file(f.name(), options).unwrap();
            z.write_all(xml.replace("cx=\"3000000\"", "cx=\"1500000\"").as_bytes())
                .unwrap();
        } else {
            z.raw_copy_file(f).unwrap();
        }
    }
    z.finish().unwrap();
    drop(orig);
    std::fs::rename(updated, &path).unwrap();
    e.reload(&a, &path).unwrap();
    wait_event(&mut e, 180, |ev| {
        matches!(ev, DocEvent::Reloaded { .. }).then_some(())
    });
    let edited = e.page_movie(&a, 2).unwrap().0;
    assert!(
        std::fs::read(movie).unwrap() != std::fs::read(edited).unwrap(),
        "resized video must be regenerated"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            std::fs::metadata(gif).unwrap().ino(),
            std::fs::metadata(e.page_movie(&a, 3).unwrap().0)
                .unwrap()
                .ino()
        );
    }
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

    // PowerPoint saves to the same filename. Existing output stays readable
    // while the new deck is converted, including on an unsuccessful second save.
    let updated = [
        TestSlide::new("Updated title").notes("updated notes"),
        TestSlide::new("New second slide"),
    ];
    std::fs::write(&pptx, build_pptx(&updated, false)).unwrap();
    e.reload(&a, &pptx).unwrap();
    assert_eq!(e.render_page(&a, 1, 1920, 1080).unwrap(), img);
    let info = wait_event(&mut e, 150, |ev| match ev {
        DocEvent::Reloaded { info, .. } => Some(info.clone()),
        _ => None,
    });
    assert_eq!(info.pages, 2);
    assert_eq!(info.notes[0], "updated notes");
    let new_img = e.render_page(&a, 1, 1920, 1080).unwrap();
    assert!(
        img.pixels.as_ref() != new_img.pixels.as_ref(),
        "updated slide pixels"
    );
    std::fs::write(&pptx, b"interrupted save").unwrap();
    e.reload(&a, &pptx).unwrap();
    let deadline = Instant::now() + Duration::from_secs(150);
    while !e
        .poll()
        .iter()
        .any(|ev| matches!(ev, DocEvent::Failed { .. }))
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(e.render_page(&a, 1, 1920, 1080).unwrap(), new_img);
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

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use super::*;
use crate::backend::fake::{FakeBackend, fake_pdf};
use crate::testutil::{TestSlide, build_pptx};

#[derive(Debug, Default)]
struct FakeConverter {
    pages: usize,
    delay: Duration,
    missing: bool,
    calls: AtomicUsize,
    running: AtomicUsize,
    max_running: AtomicUsize,
    cancelled: AtomicUsize,
}

impl PresentationConverter for FakeConverter {
    fn detect(&self) -> Result<String, DocsError> {
        if self.missing {
            Err(DocsError::LibreOfficeNotFound { searched: vec![] })
        } else {
            Ok("9.9.9.9".into())
        }
    }
    fn convert(
        &self,
        _input: &Path,
        work_dir: &Path,
        _timeout: std::time::Duration,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<PathBuf, DocsError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_running.fetch_max(now, Ordering::SeqCst);
        let start = Instant::now();
        let mut res = Ok(());
        while start.elapsed() < self.delay {
            if cancel.load(Ordering::Relaxed) {
                self.cancelled.fetch_add(1, Ordering::SeqCst);
                res = Err(DocsError::Cancelled);
                break;
            }
            progress(start.elapsed().as_secs_f32() / self.delay.as_secs_f32());
            std::thread::sleep(Duration::from_millis(5));
        }
        self.running.fetch_sub(1, Ordering::SeqCst);
        res?;
        let out = work_dir.join("out.pdf");
        std::fs::write(&out, fake_pdf(&vec![(720.0, 405.0); self.pages])).unwrap();
        Ok(out)
    }
}

struct Rig {
    dir: tempfile::TempDir,
    backend: FakeBackend,
    conv: Arc<FakeConverter>,
}

impl Rig {
    fn new() -> Self {
        Self::with(
            FakeBackend::default(),
            FakeConverter {
                pages: 3,
                ..Default::default()
            },
        )
    }
    fn with(backend: FakeBackend, conv: FakeConverter) -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            backend,
            conv: Arc::new(conv),
        }
    }
    fn config(&self) -> DocsConfig {
        let mut c = DocsConfig::new(self.dir.path().join("cache"));
        c.render_timeout = Duration::from_secs(5);
        c
    }
    fn engine_with(&self, c: DocsConfig) -> DocsEngine {
        DocsEngine::with_parts(c, Arc::new(self.backend.clone()), self.conv.clone()).unwrap()
    }
    fn engine(&self) -> DocsEngine {
        self.engine_with(self.config())
    }
    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::write(&p, data).unwrap();
        p
    }
    fn renders(&self) -> usize {
        self.backend.stats.renders.load(Ordering::SeqCst)
    }
}

/// Poll until `pred` matches an event (returns all events seen).
fn wait_for(e: &mut DocsEngine, mut pred: impl FnMut(&DocEvent) -> bool) -> Vec<DocEvent> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        for ev in e.poll() {
            let hit = pred(&ev);
            seen.push(ev);
            if hit {
                return seen;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timed out; events so far: {seen:?}");
}

fn opened(asset: &AssetId) -> impl FnMut(&DocEvent) -> bool + '_ {
    move |ev| matches!(ev, DocEvent::Opened { asset: a, .. } | DocEvent::Failed { asset: a, .. } if a == asset)
}

fn info_of(events: &[DocEvent]) -> DocInfo {
    events
        .iter()
        .find_map(|e| match e {
            DocEvent::Opened { info, .. } => Some(info.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no Opened in {events:?}"))
}

fn wait_until(mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "condition not reached");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn doc_11_pdf_opens_via_poll_and_renders_mixed_sizes_fitted() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    let pdf = rig.file("deck.pdf", &fake_pdf(&[(960.0, 540.0), (595.0, 842.0)]));
    assert_eq!(e.open(&a, &pdf).unwrap(), None);
    let info = info_of(&wait_for(&mut e, opened(&a)));
    assert_eq!(info.pages, 2);
    assert_eq!(info.page_sizes, vec![(960.0, 540.0), (595.0, 842.0)]);
    assert_eq!(info.notes, vec![String::new(), String::new()]);
    assert!(info.warnings.is_empty());
    assert_eq!(e.info(&a), Some(info));

    let p1 = e.render_page(&a, 1, 1920, 1080).unwrap();
    assert_eq!((p1.width, p1.height), (1920, 1080));
    let p2 = e.render_page(&a, 2, 1920, 1080).unwrap();
    assert_eq!((p2.width, p2.height), (763, 1080));
    assert_eq!(p2.pixels.len(), 763 * 1080 * 4);
}

#[test]
fn doc_10_cache_hit_does_not_render_again() {
    let rig = Rig::new();
    let mut c = rig.config();
    c.prefetch_radius = 0;
    let mut e = rig.engine_with(c);
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(100.0, 100.0); 3])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    e.render_page(&a, 1, 50, 50).unwrap();
    e.render_page(&a, 1, 50, 50).unwrap();
    assert_eq!(rig.renders(), 1);
    assert!(e.cache_bytes() >= 50 * 50 * 4);
    // different size → different raster
    e.render_page(&a, 1, 20, 20).unwrap();
    assert_eq!(rig.renders(), 2);
}

#[test]
fn doc_10_render_prefetches_three_pages_each_side_in_background() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(100.0, 100.0); 20])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    e.render_page(&a, 10, 64, 64).unwrap();
    wait_until(|| rig.renders() >= 7);
    let mut pages: Vec<u32> = rig
        .backend
        .stats
        .rendered
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.0 + 1)
        .collect();
    pages.sort_unstable();
    assert_eq!(pages, vec![7, 8, 9, 10, 11, 12, 13]);
    let mut ready = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while ready.len() < 6 && Instant::now() < deadline {
        for ev in e.poll() {
            if let DocEvent::PageReady { page, .. } = ev {
                ready.push(page);
            }
        }
    }
    ready.sort_unstable();
    assert_eq!(ready, vec![7, 8, 9, 11, 12, 13]);
    // prefetched pages are now cache hits
    let before = rig.renders();
    e.render_page(&a, 13, 64, 64).unwrap();
    let after_first = rig.renders();
    assert!(after_first >= before); // neighbours of 13 may be prefetched now
    assert!(
        !rig.backend.stats.rendered.lock().unwrap()[before..]
            .iter()
            .any(|r| r.0 + 1 == 13)
    );
    // edges: prefetch stays inside the document
    e.render_page(&a, 1, 32, 32).unwrap();
    wait_until(|| {
        rig.backend
            .stats
            .rendered
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.1 == 32)
            .count()
            >= 4
    });
    assert!(
        rig.backend
            .stats
            .rendered
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.0 < 20)
    );
}

#[test]
fn doc_10_explicit_prefetch_hint() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(100.0, 100.0); 5])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    e.prefetch(&a, &[2, 4, 99, 0], 10, 10);
    wait_until(|| rig.renders() == 2);
    e.prefetch(&AssetId::new(), &[1], 10, 10); // unknown asset: ignored
}

#[test]
fn doc_10_large_document_opens_without_rendering_pages() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    e.open(&a, &rig.file("big.pdf", &fake_pdf(&[(612.0, 792.0); 1000])))
        .unwrap();
    let t0 = Instant::now();
    let info = info_of(&wait_for(&mut e, opened(&a)));
    assert_eq!(info.pages, 1000);
    assert!(t0.elapsed() < Duration::from_secs(2));
    assert_eq!(rig.renders(), 0);
}

#[test]
fn doc_41_corrupt_missing_oversized_and_unsupported_files_are_typed_errors() {
    let rig = Rig::new();
    let mut c = rig.config();
    c.max_file_bytes = 1000;
    let mut e = rig.engine_with(c);
    let a = AssetId::new();
    assert!(matches!(
        e.open(&a, &rig.file("x.pdf", b"PK\x03\x04 not pdf")),
        Err(EngineError::Decode(_))
    ));
    assert!(matches!(
        e.open(&a, &rig.dir.path().join("none.pdf")),
        Err(EngineError::NotFound(_))
    ));
    assert!(matches!(
        e.open(&a, &rig.file("big.pdf", &[b'%'; 2000])),
        Err(EngineError::Limit(_))
    ));
    assert!(matches!(
        e.open(&a, &rig.file("x.docx", b"x")),
        Err(EngineError::Unsupported(_))
    ));
    // passes the magic check but the renderer rejects it → Failed event with hint
    e.open(&a, &rig.file("c.pdf", b"%PDF-1.4 corrupt")).unwrap();
    let evs = wait_for(&mut e, opened(&a));
    match evs.last().unwrap() {
        DocEvent::Failed { error, hint, .. } => {
            assert!(error.contains("damaged"));
            assert!(hint.contains("Re-export"));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        e.render_page(&a, 1, 10, 10),
        Err(EngineError::Decode(_))
    ));
}

#[test]
fn doc_41_page_count_limit() {
    let rig = Rig::new();
    let mut c = rig.config();
    c.max_pages = 10;
    let mut e = rig.engine_with(c);
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(1.0, 1.0); 11])))
        .unwrap();
    assert!(matches!(
        wait_for(&mut e, opened(&a)).last(),
        Some(DocEvent::Failed { .. })
    ));
}

#[test]
fn render_errors_unknown_asset_and_page_range() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    assert_eq!(
        e.render_page(&a, 1, 10, 10),
        Err(EngineError::UnknownHandle)
    );
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(1.0, 1.0); 2])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    assert!(e.render_page(&a, 0, 10, 10).is_err());
    assert!(e.render_page(&a, 3, 10, 10).is_err());
    assert!(matches!(
        e.render_page(&a, 1, 0, 10),
        Err(EngineError::Limit(_))
    ));
}

#[test]
fn doc_41_render_box_is_clamped() {
    let rig = Rig::new();
    let mut c = rig.config();
    c.max_render_dim = 100;
    c.prefetch_radius = 0;
    let mut e = rig.engine_with(c);
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(200.0, 100.0)])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    let img = e.render_page(&a, 1, 100_000, 100_000).unwrap();
    assert_eq!((img.width, img.height), (100, 50));
}

#[test]
fn doc_41_render_timeout_returns_instead_of_hanging() {
    let rig = Rig::with(
        FakeBackend {
            render_delay: Duration::from_millis(600),
            ..Default::default()
        },
        FakeConverter::default(),
    );
    let mut c = rig.config();
    c.render_timeout = Duration::from_millis(100);
    c.prefetch_radius = 0;
    let mut e = rig.engine_with(c);
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(1.0, 1.0)])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    let t0 = Instant::now();
    assert!(
        matches!(e.render_page(&a, 1, 10, 10), Err(EngineError::Limit(m)) if m.contains("timed out"))
    );
    assert!(t0.elapsed() < Duration::from_millis(500));
    // the late result lands in the cache
    wait_until(|| rig.renders() == 1);
    std::thread::sleep(Duration::from_millis(20));
    assert!(e.render_page(&a, 1, 10, 10).is_ok());
}

#[test]
fn doc_41_renderer_panic_is_contained() {
    let rig = Rig::with(
        FakeBackend {
            panic_on: Some(0),
            ..Default::default()
        },
        FakeConverter::default(),
    );
    let mut c = rig.config();
    c.prefetch_radius = 0;
    let mut e = rig.engine_with(c);
    let a = AssetId::new();
    e.open(&a, &rig.file("d.pdf", &fake_pdf(&[(1.0, 1.0); 2])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    assert!(
        matches!(e.render_page(&a, 1, 10, 10), Err(EngineError::Other(m)) if m.contains("crashed"))
    );
    // engine still alive
    assert!(e.render_page(&a, 2, 10, 10).is_ok());
}

#[test]
fn doc_17_documents_are_independent() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let (a, b) = (AssetId::new(), AssetId::new());
    e.open(&a, &rig.file("a.pdf", &fake_pdf(&[(100.0, 50.0); 2])))
        .unwrap();
    e.open(&b, &rig.file("b.pdf", &fake_pdf(&[(50.0, 100.0); 5])))
        .unwrap();
    wait_for(&mut e, opened(&a));
    if e.info(&b).is_none() {
        wait_for(&mut e, opened(&b));
    }
    assert_eq!(e.info(&a).unwrap().pages, 2);
    assert_eq!(e.info(&b).unwrap().pages, 5);
    let ia = e.render_page(&a, 1, 100, 100).unwrap();
    let ib = e.render_page(&b, 1, 100, 100).unwrap();
    assert_eq!((ia.width, ia.height), (100, 50));
    assert_eq!((ib.width, ib.height), (50, 100));
    e.close(&a);
    assert_eq!(e.info(&a), None);
    assert_eq!(
        e.render_page(&a, 1, 100, 100),
        Err(EngineError::UnknownHandle)
    );
    assert!(e.render_page(&b, 5, 100, 100).is_ok());
}

#[test]
fn reopen_same_file_is_instant_and_close_drops_stale_events() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    let p = rig.file("d.pdf", &fake_pdf(&[(1.0, 1.0); 2]));
    e.open(&a, &p).unwrap();
    let info = info_of(&wait_for(&mut e, opened(&a)));
    assert_eq!(e.open(&a, &p).unwrap(), Some(info));
    // open then immediately close: no events for the closed doc
    let b = AssetId::new();
    e.open(&b, &p).unwrap();
    e.close(&b);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        e.poll()
            .iter()
            .all(|ev| !matches!(ev, DocEvent::Opened { asset, .. } if *asset == b))
    );
}

#[test]
fn doc_22_pdf_notes_from_sidecar_markdown() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let a = AssetId::new();
    let p = rig.file("talk.pdf", &fake_pdf(&[(1.0, 1.0); 2]));
    rig.file("talk.notes.md", b"## 2\nRemember the joke");
    e.open(&a, &p).unwrap();
    let info = info_of(&wait_for(&mut e, opened(&a)));
    assert_eq!(info.notes, vec![String::new(), "Remember the joke".into()]);
}

fn deck() -> Vec<u8> {
    build_pptx(
        &[
            TestSlide::new("A").notes("say hello"),
            TestSlide::new("B"),
            TestSlide::new("C").notes("thanks"),
        ],
        true,
    )
}

#[test]
fn reload_preserves_live_pages_then_switches_to_a_pinned_revision() {
    let rig = Rig::new();
    let mut e = rig.engine();
    let asset = AssetId::new();
    let path = rig.file("show.pptx", &deck());
    e.open(&asset, &path).unwrap();
    let old = info_of(&wait_for(&mut e, opened(&asset)));
    let rev = e.revision(&asset).unwrap();
    let new = build_pptx(
        &[
            TestSlide::new("Updated").notes("revised notes"),
            TestSlide::new("B"),
            TestSlide::new("C"),
        ],
        true,
    );
    std::fs::write(&path, new).unwrap();
    e.reload(&asset, &path).unwrap();
    assert!(e.reload(&asset, &path).is_err());
    assert_eq!(e.info(&asset).unwrap(), old);
    assert!(e.render_page(&asset, 2, 160, 90).is_ok());
    let events = wait_for(&mut e, |ev| matches!(ev, DocEvent::Reloaded { .. }));
    assert!(
        events
            .iter()
            .any(|ev| matches!(ev,DocEvent::Progress{progress,..} if *progress>0. && *progress<1.))
    );
    assert!(events.iter().any(
        |ev| matches!(ev,DocEvent::Reloaded{previous_ids,..} if previous_ids==&old.slide_ids)
    ));
    assert_ne!(e.revision(&asset).unwrap(), rev);
    assert_eq!(e.info(&asset).unwrap().notes[0], "revised notes");
    let mut presenter = rig.engine();
    let mut config = rig.config();
    config.prefetch_radius = 0;
    let mut reopened = rig.engine_with(config);
    let conversions = rig.conv.calls.load(Ordering::SeqCst);
    let renders = rig.renders();
    assert_eq!(
        reopened.open(&asset, &path).unwrap().unwrap().notes[0],
        "revised notes"
    );
    reopened.render_page(&asset, 1, 1920, 1080).unwrap();
    assert_eq!(conversions, rig.conv.calls.load(Ordering::SeqCst));
    assert_eq!(
        renders,
        rig.renders(),
        "opening frame should survive a restart"
    );
    assert_eq!(
        presenter
            .open_cached_revision(&AssetId::new(), &rev)
            .unwrap()
            .notes[0],
        "say hello"
    );
}

#[test]
fn doc_04_05_07_21_pptx_converts_with_progress_notes_warning_and_cache() {
    let rig = Rig::new();
    let pptx = rig.file("show.pptx", &deck());
    let a = AssetId::new();
    {
        let mut e = rig.engine();
        assert_eq!(e.open(&a, &pptx).unwrap(), None);
        assert!(e.is_converting(&a));
        let evs = wait_for(&mut e, opened(&a));
        assert!(evs.iter().any(|ev| matches!(ev, DocEvent::Progress { .. })));
        let progress: Vec<f32> = evs
            .iter()
            .filter_map(|ev| match ev {
                DocEvent::Progress { progress, .. } => Some(*progress),
                _ => None,
            })
            .collect();
        assert!(
            progress.windows(2).all(|w| w[0] <= w[1] + 1e-6),
            "{progress:?}"
        );
        let info = info_of(&evs);
        assert_eq!(info.pages, 3);
        assert_eq!(
            info.notes,
            vec!["say hello".to_owned(), String::new(), "thanks".into()]
        );
        assert_eq!(
            info.warnings,
            vec![crate::PPTX_LIMITATIONS_WARNING.to_owned()]
        );
        assert!(!e.is_converting(&a));
        assert_eq!(e.render_page(&a, 2, 72, 40).unwrap().width, 71);
    }
    assert_eq!(rig.conv.calls.load(Ordering::SeqCst), 1);

    // DOC-05: a new engine (app restart) with the same cache dir opens instantly.
    let mut e2 = rig.engine();
    wait_until(|| e2.converter_status().is_some());
    let t0 = Instant::now();
    let info = e2
        .open(&a, &pptx)
        .unwrap()
        .expect("cached open must be instant");
    assert!(t0.elapsed() < Duration::from_millis(200));
    assert_eq!(info.notes[0], "say hello");
    assert_eq!(rig.conv.calls.load(Ordering::SeqCst), 1);
    assert!(e2.render_page(&a, 3, 100, 100).is_ok());

    // changed content → reconverted
    std::fs::write(&pptx, build_pptx(&[TestSlide::new("only")], false)).unwrap();
    let b = AssetId::new();
    assert_eq!(e2.open(&b, &pptx).unwrap(), None);
    wait_for(&mut e2, opened(&b));
    assert_eq!(rig.conv.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn doc_03_missing_libreoffice_fails_with_hint() {
    let rig = Rig::with(
        FakeBackend::default(),
        FakeConverter {
            missing: true,
            ..Default::default()
        },
    );
    let mut e = rig.engine();
    let a = AssetId::new();
    e.open(&a, &rig.file("s.pptx", &deck())).unwrap();
    match wait_for(&mut e, opened(&a)).last().unwrap() {
        DocEvent::Failed { error, hint, .. } => {
            assert!(error.contains("LibreOffice not found"));
            assert!(hint.contains("import the PDF"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        e.converter_status(),
        Some(Err(DocsError::LibreOfficeNotFound { searched: vec![] }))
    );
}

#[test]
fn doc_04_close_cancels_running_conversion() {
    let rig = Rig::with(
        FakeBackend::default(),
        FakeConverter {
            pages: 1,
            delay: Duration::from_secs(5),
            ..Default::default()
        },
    );
    let mut e = rig.engine();
    let a = AssetId::new();
    e.open(&a, &rig.file("s.pptx", &deck())).unwrap();
    wait_until(|| rig.conv.running.load(Ordering::SeqCst) == 1);
    e.close(&a);
    wait_until(|| rig.conv.cancelled.load(Ordering::SeqCst) == 1);
    std::thread::sleep(Duration::from_millis(50));
    assert!(e.poll().is_empty());
}

#[test]
fn doc_04_conversions_run_one_at_a_time() {
    let rig = Rig::with(
        FakeBackend::default(),
        FakeConverter {
            pages: 1,
            delay: Duration::from_millis(100),
            ..Default::default()
        },
    );
    let mut e = rig.engine();
    let assets: Vec<AssetId> = (0..3).map(|_| AssetId::new()).collect();
    for (i, a) in assets.iter().enumerate() {
        let p = rig.file(
            &format!("s{i}.pptx"),
            &build_pptx(&[TestSlide::new(&format!("deck {i}"))], false),
        );
        e.open(a, &p).unwrap();
    }
    let mut done = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while done < 3 && Instant::now() < deadline {
        done += e
            .poll()
            .iter()
            .filter(|ev| matches!(ev, DocEvent::Opened { .. }))
            .count();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(done, 3);
    assert_eq!(rig.conv.calls.load(Ordering::SeqCst), 3);
    assert_eq!(rig.conv.max_running.load(Ordering::SeqCst), 1);
}

#[test]
fn doc_05_cached_conversion_used_when_libreoffice_disappears() {
    let rig = Rig::new();
    let pptx = rig.file("s.pptx", &deck());
    {
        let mut e = rig.engine();
        let a = AssetId::new();
        e.open(&a, &pptx).unwrap();
        wait_for(&mut e, opened(&a));
    }
    // same cache dir, converter now missing
    let rig2 = Rig {
        dir: rig.dir,
        backend: FakeBackend::default(),
        conv: Arc::new(FakeConverter {
            missing: true,
            ..Default::default()
        }),
    };
    let mut e = rig2.engine();
    wait_until(|| e.converter_status().is_some());
    let info = e.open(&AssetId::new(), &pptx).unwrap().unwrap();
    assert_eq!(info.pages, 3);
    assert!(
        info.warnings
            .iter()
            .any(|w| w.contains("previously converted"))
    );
}

/// End-to-end with the real LibreOffice (skipped when absent) and the fake rasterizer.
#[test]
fn doc_04_real_libreoffice_pipeline_with_fake_rasterizer() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("cache");
    let conv = Arc::new(LibreOfficeConverter::new(
        None,
        ConversionCache::new(cache.clone()).profile_dir(),
    ));
    if let Err(e) = conv.soffice() {
        eprintln!("NOTE: skipping real LibreOffice pipeline test: {e}");
        return;
    }
    let backend = FakeBackend::default();
    let mut e = DocsEngine::with_parts(DocsConfig::new(&cache), Arc::new(backend), conv).unwrap();
    let pptx = dir.path().join("deck.pptx");
    std::fs::write(&pptx, deck()).unwrap();
    let a = AssetId::new();
    assert_eq!(e.open(&a, &pptx).unwrap(), None);
    let deadline = Instant::now() + Duration::from_secs(150);
    let info = loop {
        assert!(Instant::now() < deadline, "conversion did not finish");
        let evs = e.poll();
        if let Some(ev) = evs
            .into_iter()
            .find(|ev| matches!(ev, DocEvent::Opened { .. } | DocEvent::Failed { .. }))
        {
            match ev {
                DocEvent::Opened { info, .. } => break info,
                other => panic!("{other:?}"),
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(info.pages >= 1);
    assert_eq!(info.notes.len(), info.pages as usize);
    assert!(
        info.warnings
            .iter()
            .any(|w| w == crate::PPTX_LIMITATIONS_WARNING)
    );
    eprintln!(
        "converted: {} pages, notes {:?}, warnings {:?}",
        info.pages, info.notes, info.warnings
    );
    // second open after restart is instant
    drop(e);
    let conv = Arc::new(LibreOfficeConverter::new(
        None,
        ConversionCache::new(cache.clone()).profile_dir(),
    ));
    let mut e = DocsEngine::with_parts(
        DocsConfig::new(&cache),
        Arc::new(FakeBackend::default()),
        conv,
    )
    .unwrap();
    wait_until(|| e.converter_status().is_some());
    assert!(e.open(&a, &pptx).unwrap().is_some());
}

//! In-memory fake rasterizer for tests. A "PDF" is any file starting with `%PDF`; its page
//! sizes come from lines `page <w> <h>` (fake fixtures) or, failing that, from counting
//! `/Type /Page` objects (real PDFs, e.g. LibreOffice output), defaulting to 720×405.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sd_core::engines::RgbaImage;

use super::{BackendDocument, PdfBackend};
use crate::error::DocsError;

#[derive(Debug, Default)]
pub(crate) struct FakeStats {
    pub opens: AtomicUsize,
    pub renders: AtomicUsize,
    pub rendered: Mutex<Vec<(u32, u32, u32)>>, // (page index, w, h)
}

#[derive(Debug, Default, Clone)]
pub(crate) struct FakeBackend {
    pub stats: Arc<FakeStats>,
    pub render_delay: Duration,
    /// Page index (0-based) whose render panics.
    pub panic_on: Option<u32>,
}

/// Fake PDF content with the given page sizes.
pub(crate) fn fake_pdf(pages: &[(f32, f32)]) -> Vec<u8> {
    let mut s = String::from("%PDF-1.4 fake\n");
    for (w, h) in pages {
        s.push_str(&format!("page {w} {h}\n"));
    }
    s.into_bytes()
}

impl PdfBackend for FakeBackend {
    fn open(&self, path: &Path) -> Result<Box<dyn BackendDocument>, DocsError> {
        self.stats.opens.fetch_add(1, Ordering::SeqCst);
        let data = std::fs::read(path).map_err(|_| DocsError::NotFound(path.to_owned()))?;
        if !data.starts_with(b"%PDF") {
            return Err(DocsError::Corrupt("not a PDF".into()));
        }
        let text = String::from_utf8_lossy(&data);
        if text.contains("corrupt") {
            return Err(DocsError::Corrupt("fake corruption".into()));
        }
        let mut sizes: Vec<(f32, f32)> = text
            .lines()
            .filter_map(|l| {
                let mut it = l.strip_prefix("page ")?.split_whitespace();
                Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
            })
            .collect();
        if sizes.is_empty() {
            let n = text.matches("/Type /Page").count() + text.matches("/Type/Page").count()
                - text.matches("/Type /Pages").count()
                - text.matches("/Type/Pages").count();
            sizes = vec![(720.0, 405.0); n.max(1)];
        }
        Ok(Box::new(FakeDoc {
            sizes,
            backend: self.clone(),
        }))
    }
}

#[derive(Debug)]
struct FakeDoc {
    sizes: Vec<(f32, f32)>,
    backend: FakeBackend,
}

impl BackendDocument for FakeDoc {
    fn page_count(&self) -> u32 {
        self.sizes.len() as u32
    }
    fn page_size(&self, index: u32) -> Result<(f32, f32), DocsError> {
        self.sizes
            .get(index as usize)
            .copied()
            .ok_or(DocsError::PageOutOfRange {
                page: index + 1,
                pages: self.page_count(),
            })
    }
    fn render(&self, index: u32, width: u32, height: u32) -> Result<RgbaImage, DocsError> {
        if self.backend.panic_on == Some(index) {
            panic!("fake renderer panic");
        }
        if !self.backend.render_delay.is_zero() {
            std::thread::sleep(self.backend.render_delay);
        }
        self.backend.stats.renders.fetch_add(1, Ordering::SeqCst);
        self.backend
            .stats
            .rendered
            .lock()
            .unwrap()
            .push((index, width, height));
        let px = vec![(index % 256) as u8; (width * height * 4) as usize];
        Ok(RgbaImage {
            width,
            height,
            pixels: Arc::from(px),
        })
    }
}

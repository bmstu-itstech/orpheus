//! Engine configuration (from application settings).

use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct DocsConfig {
    /// Cache directory (converted PPTX, hash memo, LibreOffice profile). Supplied by the app.
    pub cache_dir: PathBuf,
    /// Explicit PDFium library (file or directory). `None` = search (see README).
    pub pdfium_library: Option<PathBuf>,
    /// Fallback PDF renderer: folder with poppler's `pdfinfo` / `pdftoppm` (or the path of one
    /// of them). `None` = search (`ORPHEUS_POPPLER`, bundled, `PATH`, well-known folders).
    pub poppler_path: Option<PathBuf>,
    /// DOC-02: explicit `soffice` executable. `None` = search standard paths and `PATH`.
    pub soffice_path: Option<PathBuf>,
    /// DOC-41: refuse files larger than this.
    pub max_file_bytes: u64,
    /// DOC-41: refuse documents with more pages.
    pub max_pages: u32,
    /// DOC-41: render box is clamped to this many pixels per side.
    pub max_render_dim: u32,
    /// DOC-41: `render_page` gives up waiting after this long.
    pub render_timeout: Duration,
    /// DOC-04: LibreOffice conversion timeout.
    pub conversion_timeout: Duration,
    /// DOC-10: LRU budget for rendered pages.
    pub page_cache_bytes: usize,
    /// DOC-10: pages on each side prefetched after a `render_page` (0 = off).
    pub prefetch_radius: u32,
}

impl DocsConfig {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            pdfium_library: None,
            poppler_path: None,
            soffice_path: None,
            max_file_bytes: 1024 * 1024 * 1024,
            max_pages: 10_000,
            max_render_dim: 8192,
            render_timeout: Duration::from_secs(10),
            conversion_timeout: Duration::from_secs(120),
            page_cache_bytes: 256 * 1024 * 1024,
            prefetch_radius: 3,
        }
    }
}

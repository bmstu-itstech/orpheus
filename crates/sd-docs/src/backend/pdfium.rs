//! PDFium rasterizer via `pdfium-render`, **dynamically loaded at runtime**.
//!
//! Library search order (first that loads wins):
//! 1. the explicitly configured path (file, or directory containing the platform library);
//! 2. `ORPHEUS_PDFIUM_LIB` environment variable (same rules; for CI and developers);
//! 3. next to the executable (and platform bundle dirs, e.g. `../Frameworks` on macOS);
//! 4. `third_party/pdfium/<platform>/{lib,bin}` in the source tree (developer builds; filled
//!    by `crates/sd-docs/scripts/fetch-pdfium.sh`);
//! 5. the system library search path.
//!
//! Security (DOC-40): PDFium is used render-only. `pdfium-render` initialises the form-fill
//! environment with **no JavaScript platform** (`m_pJsPlatform = NULL`) and with every
//! callback (URI/GoTo actions, launch, mail, submit, …) unset, and the prebuilt
//! `pdfium-binaries` we use are built without V8/XFA. So document JavaScript never runs and
//! links/actions are never followed — we only ever rasterise page appearance.
//!
//! PDFium is not thread-safe; the `thread_safe` feature of `pdfium-render` serialises every
//! call behind a global mutex, so documents may be used from any thread.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use pdfium_render::prelude::{
    PdfDocument, PdfRenderConfig, Pdfium, PdfiumError, PdfiumInternalError,
};
use sd_core::engines::RgbaImage;

use super::{BackendDocument, PdfBackend};
use crate::error::DocsError;
use crate::platform;

/// The process-wide PDFium instance (PDFium bindings can be initialised only once).
static PDFIUM: OnceLock<Pdfium> = OnceLock::new();
static BIND_LOCK: Mutex<()> = Mutex::new(());

pub const PDFIUM_ENV: &str = "ORPHEUS_PDFIUM_LIB";

#[derive(Debug, Clone, Default)]
pub struct PdfiumBackend {
    explicit: Option<PathBuf>,
}

fn lib_name() -> std::ffi::OsString {
    Pdfium::pdfium_platform_library_name()
}

fn as_lib_file(p: &Path) -> PathBuf {
    if p.is_dir() {
        p.join(lib_name())
    } else {
        p.to_owned()
    }
}

impl PdfiumBackend {
    pub fn new(explicit: Option<PathBuf>) -> Self {
        Self { explicit }
    }

    /// Candidate library files in search order (system search path not included).
    pub fn candidate_paths(&self) -> Vec<PathBuf> {
        let mut v = Vec::new();
        if let Some(p) = &self.explicit {
            v.push(as_lib_file(p));
        }
        if let Some(p) = std::env::var_os(PDFIUM_ENV) {
            v.push(as_lib_file(Path::new(&p)));
        }
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_owned))
        {
            v.push(exe_dir.join(lib_name()));
            for d in platform::bundled_lib_dirs(&exe_dir) {
                v.push(d.join(lib_name()));
            }
        }
        if let Some(plat) = platform::pdfium_platform_dir() {
            let base = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../third_party/pdfium")
                .join(plat);
            v.push(base.join("lib").join(lib_name()));
            v.push(base.join("bin").join(lib_name()));
        }
        v
    }

    /// Bind PDFium (once per process) or report why it is unavailable.
    pub fn pdfium(&self) -> Result<&'static Pdfium, DocsError> {
        if let Some(p) = PDFIUM.get() {
            return Ok(p);
        }
        let _guard = BIND_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = PDFIUM.get() {
            return Ok(p);
        }
        let candidates = self.candidate_paths();
        let mut details = Vec::new();
        for path in &candidates {
            if !path.is_file() {
                continue;
            }
            match Pdfium::bind_to_library(path) {
                Ok(b) => {
                    tracing::info!(path = %path.display(), "PDFium loaded");
                    return Ok(PDFIUM.get_or_init(|| Pdfium::new(b)));
                }
                Err(e) => details.push(format!("{}: {e}", path.display())),
            }
        }
        match Pdfium::bind_to_system_library() {
            Ok(b) => {
                tracing::info!("PDFium loaded from the system library path");
                Ok(PDFIUM.get_or_init(|| Pdfium::new(b)))
            }
            Err(e) => {
                details.push(format!("system library: {e}"));
                Err(DocsError::PdfiumUnavailable {
                    searched: candidates,
                    detail: details.join("; "),
                })
            }
        }
    }

    /// Is PDFium loadable? (Binds it as a side effect.)
    pub fn probe(&self) -> Result<(), DocsError> {
        self.pdfium().map(|_| ())
    }
}

fn map_err(e: PdfiumError) -> DocsError {
    match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)
        | PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => {
            DocsError::Unsupported("password-protected PDF".into())
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
            DocsError::Corrupt("PDF format error".into())
        }
        PdfiumError::IoError(io) => DocsError::Io(io.to_string()),
        PdfiumError::PageIndexOutOfBounds => DocsError::Limit("page index out of bounds".into()),
        other => DocsError::Corrupt(format!("PDFium: {other}")),
    }
}

impl PdfBackend for PdfiumBackend {
    fn open(&self, path: &Path) -> Result<Box<dyn BackendDocument>, DocsError> {
        let pdfium = self.pdfium()?;
        if !path.is_file() {
            return Err(DocsError::NotFound(path.to_owned()));
        }
        // Reader-based loading: PDFium reads only what it needs (large documents, DOC-10).
        let doc = pdfium.load_pdf_from_file(path, None).map_err(map_err)?;
        Ok(Box::new(PdfiumDocument { doc: Arc::new(doc) }))
    }
}

struct PdfiumDocument {
    doc: Arc<PdfDocument<'static>>,
}

impl std::fmt::Debug for PdfiumDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PdfiumDocument({} pages)", self.page_count())
    }
}

impl BackendDocument for PdfiumDocument {
    fn page_count(&self) -> u32 {
        u32::try_from(self.doc.pages().len()).unwrap_or(0)
    }

    fn page_size(&self, index: u32) -> Result<(f32, f32), DocsError> {
        let i = i32::try_from(index).map_err(|_| DocsError::Limit("page index".into()))?;
        let r = self.doc.pages().page_size(i).map_err(map_err)?;
        Ok((r.width().value, r.height().value))
    }

    fn render(&self, index: u32, width: u32, height: u32) -> Result<RgbaImage, DocsError> {
        let i = i32::try_from(index).map_err(|_| DocsError::Limit("page index".into()))?;
        let (w, h) = (
            i32::try_from(width).map_err(|_| DocsError::Limit("width".into()))?,
            i32::try_from(height).map_err(|_| DocsError::Limit("height".into()))?,
        );
        let page = self.doc.pages().get(i).map_err(map_err)?;
        let cfg = PdfRenderConfig::new()
            .set_fixed_size(w, h)
            .render_annotations(true)
            .render_form_data(true);
        let bitmap = page.render_with_config(&cfg).map_err(map_err)?;
        let (bw, bh) = (
            bitmap.width().max(0) as usize,
            bitmap.height().max(0) as usize,
        );
        let raw = bitmap.as_rgba_bytes();
        if bw == 0 || bh == 0 {
            return Err(DocsError::Corrupt("empty bitmap".into()));
        }
        // Repack rows in case PDFium used a padded stride.
        let row = bw * 4;
        let stride = raw.len() / bh;
        let pixels = if stride == row {
            raw
        } else if stride > row {
            let mut v = Vec::with_capacity(row * bh);
            for r in 0..bh {
                v.extend_from_slice(&raw[r * stride..r * stride + row]);
            }
            v
        } else {
            return Err(DocsError::Internal("bitmap smaller than expected".into()));
        };
        Ok(RgbaImage {
            width: bw as u32,
            height: bh as u32,
            pixels: Arc::from(pixels),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::build_pdf;

    fn required_backend() -> PdfiumBackend {
        let b = PdfiumBackend::new(None);
        b.probe()
            .expect("real PDFium tests require a loadable PDFium library");
        b
    }

    #[test]
    fn candidate_paths_follow_documented_order() {
        let b = PdfiumBackend::new(Some(PathBuf::from("/explicit/libpdfium.so")));
        let c = b.candidate_paths();
        assert_eq!(c[0], PathBuf::from("/explicit/libpdfium.so"));
        if platform::pdfium_platform_dir().is_some() {
            assert!(
                c.iter()
                    .any(|p| p.to_string_lossy().contains("third_party/pdfium"))
            );
        }
    }

    #[test]
    #[ignore = "requires PDFium; run real_pdfium -- --ignored on the PDFium release rig"]
    fn doc_10_real_pdfium_renders_mixed_page_sizes() {
        let b = required_backend();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.pdf");
        std::fs::write(&p, build_pdf(&[(960.0, 540.0), (595.0, 842.0)])).unwrap();
        let d = b.open(&p).unwrap();
        assert_eq!(d.page_count(), 2);
        let (w, h) = d.page_size(1).unwrap();
        assert!((w - 595.0).abs() < 1.0 && (h - 842.0).abs() < 1.0);
        let img = d.render(0, 192, 108).unwrap();
        assert_eq!((img.width, img.height), (192, 108));
        assert_eq!(img.pixels.len(), 192 * 108 * 4);
    }

    #[test]
    #[ignore = "requires PDFium; run real_pdfium -- --ignored on the PDFium release rig"]
    fn doc_41_real_pdfium_rejects_corrupt_file() {
        let b = required_backend();
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bad.pdf");
        std::fs::write(&p, b"%PDF-1.4\n garbage garbage").unwrap();
        assert!(b.open(&p).is_err());
    }
}

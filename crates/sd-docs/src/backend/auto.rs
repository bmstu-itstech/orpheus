//! Renderer selection (ADR 0010): **PDFium** if it can be loaded, else **poppler** CLI tools,
//! else [`DocsError::NoPdfRenderer`] with install hints for both.
//!
//! The choice is made on first use and kept once it succeeds; while nothing is available
//! every `open` probes again, so installing poppler (or PDFium) needs no restart.

use std::path::Path;
use std::sync::OnceLock;

use super::pdfium::PdfiumBackend;
use super::poppler::PopplerBackend;
use super::{BackendDocument, PdfBackend};
use crate::config::DocsConfig;
use crate::error::DocsError;

/// Which rasterizer draws PDF pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererKind {
    Pdfium,
    Poppler,
}

/// The active PDF renderer, for diagnostics (pre-show check, About, logs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererInfo {
    pub kind: RendererKind,
    /// Human-readable, e.g. `PDFium` or `poppler 26.09.0 (/opt/homebrew/bin)`.
    pub detail: String,
}

/// [`PdfBackend`] that delegates to PDFium or, failing that, to poppler.
#[derive(Debug)]
pub struct AutoBackend {
    pdfium: PdfiumBackend,
    poppler: PopplerBackend,
    chosen: OnceLock<RendererInfo>,
}

impl AutoBackend {
    pub fn new(config: &DocsConfig) -> Self {
        Self::with_backends(
            PdfiumBackend::new(config.pdfium_library.clone()),
            PopplerBackend::new(config.poppler_path.clone(), config.render_timeout),
        )
    }

    pub fn with_backends(pdfium: PdfiumBackend, poppler: PopplerBackend) -> Self {
        Self {
            pdfium,
            poppler,
            chosen: OnceLock::new(),
        }
    }

    /// The renderer that will be used (probing on the first call).
    pub fn select(&self) -> Result<RendererInfo, DocsError> {
        if let Some(c) = self.chosen.get() {
            return Ok(c.clone());
        }
        let info = match self.pdfium.probe() {
            Ok(()) => RendererInfo {
                kind: RendererKind::Pdfium,
                detail: "PDFium".into(),
            },
            Err(pdfium_err) => match self.poppler.tools() {
                Ok(t) => {
                    tracing::warn!(
                        error = %pdfium_err,
                        "PDFium unavailable; using the poppler CLI fallback"
                    );
                    RendererInfo {
                        kind: RendererKind::Poppler,
                        detail: format!("poppler {} ({})", t.version, t.dir().display()),
                    }
                }
                Err(poppler_err) => {
                    return Err(DocsError::NoPdfRenderer {
                        detail: format!("PDFium: {pdfium_err}; poppler: {poppler_err}"),
                    });
                }
            },
        };
        tracing::info!(renderer = %info.detail, "PDF renderer selected");
        Ok(self.chosen.get_or_init(|| info).clone())
    }
}

impl PdfBackend for AutoBackend {
    fn open(&self, path: &Path) -> Result<Box<dyn BackendDocument>, DocsError> {
        match self.select()?.kind {
            RendererKind::Pdfium => self.pdfium.open(path),
            RendererKind::Poppler => self.poppler.open(path),
        }
    }
}

/// Which PDF renderer the app would use with `config` (diagnostics; may bind PDFium and run
/// `pdftoppm -v`, so call it off the UI thread).
pub fn detect_pdf_renderer(config: &DocsConfig) -> Result<RendererInfo, DocsError> {
    AutoBackend::new(config).select()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use super::*;

    #[test]
    fn doc_01_no_renderer_is_a_typed_error_naming_both() {
        let b = AutoBackend::with_backends(
            PdfiumBackend::new(Some(PathBuf::from("/definitely/not/libpdfium.so"))),
            PopplerBackend::new(
                Some(PathBuf::from("/definitely/not/poppler")),
                Duration::from_secs(1),
            ),
        );
        match b.select() {
            // PDFium may still be found elsewhere (system path / third_party) on dev machines.
            Ok(i) => assert_eq!(i.kind, RendererKind::Pdfium),
            Err(DocsError::NoPdfRenderer { detail }) => {
                assert!(
                    detail.contains("PDFium") && detail.contains("poppler"),
                    "{detail}"
                );
                let dir = tempfile::tempdir().unwrap();
                let p = dir.path().join("a.pdf");
                std::fs::write(&p, crate::testutil::build_pdf(&[(10.0, 10.0)])).unwrap();
                assert!(matches!(b.open(&p), Err(DocsError::NoPdfRenderer { .. })));
            }
            Err(e) => unreachable!("unexpected {e:?}"),
        }
    }

    #[test]
    fn doc_01_falls_back_to_poppler_when_pdfium_is_missing() {
        let Some(_) = super::super::poppler::tests::real_backend() else {
            return;
        };
        let cfg = DocsConfig::new(std::env::temp_dir());
        let b = AutoBackend::new(&cfg);
        let info = b.select().unwrap();
        eprintln!("active PDF renderer: {}", info.detail);
        if info.kind == RendererKind::Poppler {
            assert!(info.detail.starts_with("poppler "));
        }
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.pdf");
        std::fs::write(&p, crate::testutil::build_pdf(&[(960.0, 540.0)])).unwrap();
        let d = b.open(&p).unwrap();
        assert_eq!(d.render(0, 96, 54).unwrap().width, 96);
    }
}

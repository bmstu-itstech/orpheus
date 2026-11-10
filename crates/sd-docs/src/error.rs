//! Typed errors of the document engine. Every error carries an operator-facing hint
//! ("what happened → what to do", Appendix E). Strings are English; the UI translates them.

use std::path::PathBuf;
use std::time::Duration;

use sd_core::engines::EngineError;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocsError {
    #[error("file not found: {0}")]
    NotFound(PathBuf),
    #[error("file is too large: {size} bytes (limit {limit} bytes)")]
    TooLarge { size: u64, limit: u64 },
    #[error("unsupported document: {0}")]
    Unsupported(String),
    #[error("damaged or invalid document: {0}")]
    Corrupt(String),
    #[error("PDF renderer (PDFium) is not available: {detail}")]
    PdfiumUnavailable {
        searched: Vec<PathBuf>,
        detail: String,
    },
    #[error("poppler tools (pdfinfo, pdftoppm) not found")]
    PopplerNotFound { searched: Vec<PathBuf> },
    #[error("no PDF renderer is available (PDFium or poppler): {detail}")]
    NoPdfRenderer { detail: String },
    #[error("LibreOffice not found")]
    LibreOfficeNotFound { searched: Vec<PathBuf> },
    #[error("LibreOffice {found} is too old (need {min} or newer)")]
    LibreOfficeTooOld { found: String, min: u32 },
    #[error("LibreOffice conversion failed: {0}")]
    ConversionFailed(String),
    #[error("LibreOffice conversion timed out after {} s", .0.as_secs())]
    ConversionTimeout(Duration),
    #[error("cancelled")]
    Cancelled,
    #[error("page render timed out after {} ms", .0.as_millis())]
    RenderTimeout(Duration),
    #[error("page {page} out of range (document has {pages} pages)")]
    PageOutOfRange { page: u32, pages: u32 },
    #[error("document is not ready yet")]
    NotReady,
    #[error("limit reached: {0}")]
    Limit(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl DocsError {
    /// What the operator should do about it (DOC-03 for LibreOffice).
    pub fn hint(&self) -> String {
        match self {
            Self::NotFound(_) => {
                "Check that the file still exists, or use \"Replace file\".".into()
            }
            Self::TooLarge { .. } => {
                "The file exceeds the safety size limit. Reduce the file (e.g. compress images) \
                 or raise the limit in the settings if you trust the file."
                    .into()
            }
            Self::Unsupported(_) => {
                "Supported formats are PDF and PPTX (PPT/ODP via LibreOffice). Export the document \
                 to PDF and import the PDF."
                    .into()
            }
            Self::Corrupt(_) => {
                "The file is damaged or not a valid document. Re-export it from the original \
                 application and import it again."
                    .into()
            }
            Self::PdfiumUnavailable { .. } => {
                "The PDFium library was not found. Reinstall Orpheus, or (developers) run \
                 crates/sd-docs/scripts/fetch-pdfium.sh, or set the PDFium library path in the \
                 settings."
                    .into()
            }
            Self::PopplerNotFound { .. } | Self::NoPdfRenderer { .. } => {
                "PDF pages are drawn with PDFium (shipped with Orpheus) or, as a fallback, with the \
                 free poppler tools, and neither was found. Install poppler (macOS: brew install \
                 poppler; Debian/Ubuntu: sudo apt install poppler-utils; Fedora: sudo dnf install \
                 poppler-utils; Windows: conda/choco/scoop install poppler) or set its folder in \
                 the settings, then open the document again."
                    .into()
            }
            Self::LibreOfficeNotFound { .. } => {
                "PPTX slides are converted with LibreOffice, which was not found. Install \
                 LibreOffice from https://www.libreoffice.org/download/ (free), or set its path in \
                 the settings. Alternatively, export the presentation to PDF in PowerPoint/Keynote \
                 and import the PDF instead."
                    .into()
            }
            Self::LibreOfficeTooOld { .. } => {
                "Update LibreOffice from https://www.libreoffice.org/download/, or import a \
                 pre-exported PDF instead."
                    .into()
            }
            Self::ConversionFailed(_) | Self::ConversionTimeout(_) => {
                "Open the presentation in PowerPoint/Keynote/LibreOffice, export it to PDF and \
                 import the PDF instead."
                    .into()
            }
            Self::Cancelled => "The operation was cancelled.".into(),
            Self::RenderTimeout(_) => {
                "The page is very complex and takes too long to render. Try again, or re-export \
                 the document with flattened/compressed images."
                    .into()
            }
            Self::PageOutOfRange { .. } => "Choose a page inside the document.".into(),
            Self::NotReady => "Wait until the document has finished loading.".into(),
            Self::Limit(_) => "The document exceeds a safety limit of the renderer.".into(),
            Self::Io(_) => "Check disk space and permissions of the cache folder.".into(),
            Self::Internal(_) => "Please report this problem with the log file.".into(),
        }
    }
}

impl From<std::io::Error> for DocsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<DocsError> for EngineError {
    fn from(e: DocsError) -> Self {
        match e {
            DocsError::NotFound(p) => EngineError::NotFound(p),
            DocsError::Unsupported(s) => EngineError::Unsupported(s),
            DocsError::Corrupt(s) => EngineError::Decode(s),
            e @ (DocsError::TooLarge { .. }
            | DocsError::Limit(_)
            | DocsError::RenderTimeout(_)
            | DocsError::ConversionTimeout(_)) => EngineError::Limit(e.to_string()),
            other => EngineError::Other(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_03_libreoffice_not_found_hint_mentions_install_and_pdf_alternative() {
        let h = DocsError::LibreOfficeNotFound { searched: vec![] }.hint();
        assert!(h.contains("Install LibreOffice"));
        assert!(h.contains("import the PDF"));
    }

    #[test]
    fn doc_01_no_pdf_renderer_hint_lists_poppler_install_per_os() {
        let h = DocsError::NoPdfRenderer {
            detail: String::new(),
        }
        .hint();
        for needle in [
            "brew install poppler",
            "apt install poppler-utils",
            "dnf install poppler-utils",
            "scoop",
        ] {
            assert!(h.contains(needle), "{needle} missing from {h}");
        }
    }

    #[test]
    fn errors_map_to_engine_errors() {
        assert!(matches!(
            EngineError::from(DocsError::Corrupt("x".into())),
            EngineError::Decode(_)
        ));
        assert!(matches!(
            EngineError::from(DocsError::TooLarge { size: 2, limit: 1 }),
            EngineError::Limit(_)
        ));
        assert!(matches!(
            EngineError::from(DocsError::RenderTimeout(Duration::from_secs(1))),
            EngineError::Limit(_)
        ));
        assert!(matches!(
            EngineError::from(DocsError::NotReady),
            EngineError::Other(_)
        ));
    }
}

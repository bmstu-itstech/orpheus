//! The PDF rasterizer behind a small trait, so that all engine logic (cache, prefetch,
//! PPTX pipeline, notes) is testable without PDFium.
//!
//! Implementations: [`pdfium::PdfiumBackend`] (primary, dynamically loaded),
//! [`poppler::PopplerBackend`] (fallback: poppler CLI tools as external processes) and
//! [`auto::AutoBackend`], which picks the first available of the two (ADR 0010).

use std::path::Path;

use sd_core::engines::RgbaImage;

use crate::error::DocsError;

pub mod auto;
#[cfg(test)]
pub(crate) mod fake;
pub mod pdfium;
pub mod poppler;

/// Opens PDF files. Implementations must be safe to call from several threads.
pub trait PdfBackend: Send + Sync + std::fmt::Debug {
    /// Open a PDF for rendering. Must not render anything (DOC-10 lazy loading) and must
    /// report damaged files as [`DocsError::Corrupt`] (DOC-41).
    fn open(&self, path: &Path) -> Result<Box<dyn BackendDocument>, DocsError>;
}

/// An opened PDF. Pages are **0-based** here (the engine API is 1-based).
pub trait BackendDocument: Send + std::fmt::Debug {
    fn page_count(&self) -> u32;
    /// Page size in points (after page rotation).
    fn page_size(&self, index: u32) -> Result<(f32, f32), DocsError>;
    /// Render the page into exactly `width × height` RGBA8 pixels.
    fn render(&self, index: u32, width: u32, height: u32) -> Result<RgbaImage, DocsError>;
}

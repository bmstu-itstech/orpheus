//! # sd-docs
//!
//! Document engine (§13): PDF via PDFium (dynamically loaded; poppler CLI tools as the fallback,
//! ADR 0010), PPTX via LibreOffice headless → PDF → the same renderer, speaker notes, rendered-page LRU cache with background prefetch, and the
//! engine-independent [`DocumentNavigator`]. See `README.md`.
//!
//! The application constructs [`DocsEngine::new`] and hands it to the Show Runner as a
//! `Box<dyn sd_core::engines::DocumentEngine>`.

pub mod backend;
mod cache;
pub mod config;
mod convcache;
mod engine;
pub mod error;
pub mod fit;
pub mod libreoffice;
pub mod navigator;
pub mod notes;
mod platform;
#[cfg(test)]
mod testutil;
mod util;

pub use backend::auto::{AutoBackend, RendererInfo, RendererKind, detect_pdf_renderer};
pub use backend::pdfium::PdfiumBackend;
pub use backend::poppler::{PopplerBackend, PopplerTools};
pub use backend::{BackendDocument, PdfBackend};
pub use config::DocsConfig;
pub use engine::DocsEngine;
pub use error::DocsError;
pub use libreoffice::{LibreOfficeConverter, PresentationConverter, SofficeInfo};
pub use navigator::{
    Blank, ClickDebouncer, DocumentNavigator, EndBehavior, NavError, NavOutcome, NavigatorState,
};

/// Version of the conversion handler; part of the DOC-05 cache key. Bump when the produced
/// PDF / cached info would differ (conversion flags, notes extraction, info format).
pub const HANDLER_VERSION: u32 = 1;

/// DOC-07: shown to the operator for every imported presentation.
pub const PPTX_LIMITATIONS_WARNING: &str = "Animations, transitions and embedded video/audio are \
not supported: each slide is shown as a static image of its final state.";

//! # sd-core
//!
//! The heart of Orpheus (§8.3):
//! * [`Core`] — single-writer document store: executes [`Command`]s, keeps undo/redo,
//!   publishes [`Event`]s and immutable snapshots;
//! * [`CoreHandle`] — runs a `Core` on its own thread and exposes a thread-safe façade;
//! * [`engines`] — traits the Show Runner uses to drive audio, video and documents;
//! * [`registry`] — extension registries shared by built-ins and plugins (§8.6);
//! * [`jobs`] — background tasks with progress and cancellation (NFR-14);
//! * [`telemetry`] — "latest value wins" channel for meters and positions (ARC-14).

pub mod apply;
pub mod clock;
pub mod core;
pub mod engines;
pub mod events;
pub mod handle;
pub mod jobs;
pub mod scheduling;
pub mod registry;
pub mod telemetry;
pub mod timeline_edit;
pub mod undo;

pub use crate::core::{Core, RuntimeHandler};
pub use events::{EventBus, EventReceiver};
pub use handle::CoreHandle;
pub use sd_model::{Command, CommandError, CommandPayload, Document, Event};

/// Immutable view of the document (ARC-13).
pub type Snapshot = std::sync::Arc<Document>;

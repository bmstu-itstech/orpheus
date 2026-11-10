//! # sd-model
//!
//! Pure data for Orpheus: identifiers, time types, project entities, the command / event
//! vocabulary of the bus (ARC-10..ARC-15) and document validation.
//!
//! This crate depends on **no other Orpheus crate** (§8.8 rule 1) and performs no I/O.

pub mod command;
pub mod cue;
pub mod document;
pub mod entities;
pub mod error;
pub mod event;
pub mod geom;
pub mod ids;
pub mod time;
pub mod timeline;
pub mod validate;

pub use command::{Command, CommandClass, CommandPayload, CommandSource, CueRef};
pub use cue::{ContinueMode, Cue, CueState, Sequence, SequenceKind, Timing, Trigger};
pub use document::Document;
pub use error::{CommandError, ErrorCode};
pub use event::{Alert, AlertLevel, DocChange, Event, RuntimeEvent};
pub use ids::Id;
pub use time::TimeUs;
pub use timeline::Timeline;

/// Current project schema version (DAT-03). Bump only together with a migration in
/// `sd-storage` and new golden files in `tests/golden/v{N}/`.
pub const SCHEMA_VERSION: u32 = 1;

/// Extra, unknown fields preserved for forward compatibility (DAT-04).
pub type Extra = serde_json::Map<String, serde_json::Value>;

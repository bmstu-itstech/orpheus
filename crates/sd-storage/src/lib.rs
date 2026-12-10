//! # sd-storage
//!
//! Persistence for Orpheus (§10): the git-friendly `<Name>.sdshow/` project folder, schema
//! migrations, autosave + command journal with crash recovery, media path handling and
//! relink, Collect/Package, the content-addressed cache and the app settings file.
//!
//! Requirement map: DAT-01 [`json`], DAT-02 [`fsutil::write_atomic`] + `.bak` rotation in
//! [`project`], DAT-03 [`migrate`], DAT-04 [`project::LoadedProject::read_only`], DAT-05
//! [`media`], DAT-06 [`relink`], DAT-07/NFR-06 [`autosave`], DAT-08 [`package`], DAT-09
//! [`cache`], DAT-10 [`settings`], DAT-11 [`lock`].
//!
//! See `README.md` for the responsibility boundary.

pub mod autosave;
pub mod cache;
pub mod error;
pub mod fsutil;
pub mod json;
pub mod lock;
pub mod media;
pub mod migrate;
pub mod package;
pub mod project;
pub mod relink;
pub mod settings;

pub use autosave::{
    Autosaver, JournalWriter, Recovered, RecoveryInfo, RecoverySource, detect_recovery, recover,
};
pub use error::{Result, StorageError};
pub use media::MediaRoots;
pub use migrate::{Migrations, migrate};
pub use project::{
    FileMap, LoadOptions, LoadedProject, SaveOptions, SaveReport, copy_project, create_project,
    load_project, save_project,
};
pub use relink::{RelinkContext, RelinkReport, relink};
pub use settings::{AppSettings, MidiSettings};

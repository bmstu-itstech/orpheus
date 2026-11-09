//! # sd-plugin-api — the public plugin contract of Orpheus (§15)
//!
//! This crate is the single source of truth for everything a plugin author sees:
//!
//! * [`manifest`] — `plugin.toml` types, parsing and validation (§15.3, Appendix B.1);
//! * [`capability`] — the deny-by-default permission model (§15.4, PLG-01);
//! * [`rpc`] — JSON-RPC 2.0 message types and the method catalogue (§15.6, Appendix B.2);
//! * [`framing`] — `Content-Length` framing over any `Read` / `Write` (PLG-21 size limits);
//! * [`ui`] — declarative UI panels (PLG-22);
//! * [`executor`] — the [`executor::PluginCueExecutor`] trait the Show Runner uses to drive
//!   cue kinds contributed by plugins (PLG-23).
//!
//! It depends only on `sd-model` and serialization crates, performs no process / thread / file
//! management and never talks to the core (that is `sd-plugin-host`).

pub mod capability;
pub mod executor;
pub mod framing;
pub mod manifest;
pub mod rpc;
pub mod ui;

pub use capability::{Capability, CapabilitySet, Scope};
pub use executor::{CueExecError, CueNotification, CueRequest, PluginCueExecutor};
pub use manifest::{ApiCompat, Manifest, ManifestError, PluginKind};

/// Major part of the plugin API version implemented by this host (PLG-20).
pub const API_VERSION_MAJOR: u32 = 1;
/// Minor part of the plugin API version implemented by this host (PLG-20).
pub const API_VERSION_MINOR: u32 = 0;
/// `api_version` string sent in `initialize` (`"major.minor"`).
pub const API_VERSION: &str = "1.0";

/// PLG-03: honest warning the UI must show next to every process plugin (and when installing
/// one). Process plugins run with the user's rights; there is no OS-level sandbox in v1.
pub const PROCESS_PLUGIN_WARNING: &str = "Process plugins are not OS-sandboxed in v1: they run \
with your user account's permissions and can access your files and network regardless of the \
capabilities they declare. Install only plugins from authors you trust.";

/// Same warning in Russian (the UI picks by locale).
pub const PROCESS_PLUGIN_WARNING_RU: &str = "Process-плагины в v1 не изолированы средствами ОС: \
они работают с правами вашей учётной записи и могут обращаться к файлам и сети независимо от \
заявленных разрешений. Устанавливайте только плагины от доверенных авторов.";

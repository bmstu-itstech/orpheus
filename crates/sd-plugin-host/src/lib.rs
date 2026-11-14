//! # sd-plugin-host — runs Orpheus plugins (§15, milestone M7)
//!
//! * [`discovery`] — finds plugins in the user directories and `<project>/plugins/`
//!   (folders or `.sdplugin` archives, PLG-10);
//! * [`PluginHost`] — per-project activation (`PluginRef`: enabled, `version_req`, granted
//!   capabilities — PLG-01), lifecycle states (§15.5), safe mode (PLG-12), event forwarding,
//!   and the [`sd_plugin_api::PluginCueExecutor`] used by the Show Runner (PLG-23);
//! * script plugins — Luau via `mlua`, sandboxed, time / memory limits, own thread (PLG-02);
//! * process plugins — JSON-RPC over stdio, supervised with heartbeat and restart backoff
//!   (PLG-11), all input validated and rate-limited (PLG-21);
//! * [`bridge`] — commands from plugins become `Command { source: Plugin(id) }` after a
//!   capability check, contributions go to `sd_core::registry::Registries` with
//!   `Origin::Plugin(id)` and are removed on unload / failure.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # fn demo(core: sd_core::CoreHandle, doc: &sd_model::Document) -> std::io::Result<()> {
//! use sd_plugin_host::{HostConfig, PluginHost};
//! let registries = Arc::new(sd_core::registry::Registries::with_builtins());
//! let mut cfg = HostConfig::new("/tmp/orpheus/plugin-cache");
//! cfg.user_dirs.push("/home/me/.local/share/orpheus/plugins".into());
//! let host = PluginHost::new(cfg, Arc::new(core), registries)?;
//! let statuses = host.load_project(doc, Some(std::path::Path::new("/shows/gala")));
//! # let _ = statuses; Ok(()) }
//! ```

pub mod archive;
pub mod bridge;
pub mod config;
mod context;
pub mod discovery;
pub mod error;
mod host;
mod instance;
mod process;
pub mod ratelimit;
pub mod registry;
mod script;
pub mod state;
mod timer;

pub use bridge::{CoreBridge, authorize};
pub use config::{HostConfig, RateLimits, ScriptLimits, SupervisorConfig};
pub use context::{LogLine, PanelState};
pub use error::HostError;
pub use host::PluginHost;
pub use sd_plugin_api::{PROCESS_PLUGIN_WARNING, PROCESS_PLUGIN_WARNING_RU};
pub use state::{PluginSource, PluginState, PluginStatus};

//! Host configuration and limits.

use std::path::PathBuf;
use std::time::Duration;

/// Limits of the Luau sandbox (PLG-02, §8.7 "script looped").
#[derive(Debug, Clone)]
pub struct ScriptLimits {
    /// Wall-clock budget of one entry into Lua (cue handler, event handler, timer callback).
    pub call_budget: Duration,
    /// Budget for running `main.luau` at load time.
    pub load_budget: Duration,
    /// Heap limit of the Lua state in bytes.
    pub memory_bytes: usize,
    /// Maximum size of the script source.
    pub max_source_bytes: usize,
    /// Maximum number of pending `sd.timer.after` timers.
    pub max_timers: usize,
}

impl Default for ScriptLimits {
    fn default() -> Self {
        Self {
            call_budget: Duration::from_millis(250),
            load_budget: Duration::from_secs(2),
            memory_bytes: 32 * 1024 * 1024,
            max_source_bytes: 1024 * 1024,
            max_timers: 256,
        }
    }
}

/// Process plugin supervisor settings (PLG-11).
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// How often `$/ping` is sent.
    pub heartbeat_interval: Duration,
    /// A ping unanswered for this long means the plugin hangs → kill.
    pub heartbeat_timeout: Duration,
    /// Deadline for the `initialize` response.
    pub init_timeout: Duration,
    /// Grace period for `shutdown` before the process is killed.
    pub shutdown_timeout: Duration,
    /// Restarts after a crash before the plugin is marked `Failed` (spec: 3).
    pub max_restarts: u32,
    /// First backoff delay; doubled for every further attempt.
    pub backoff_base: Duration,
    /// A plugin that ran this long without crashing gets its restart counter reset.
    pub stable_after: Duration,
    /// Unrecoverable framing errors / invalid messages tolerated before the plugin is
    /// considered broken and restarted.
    pub max_protocol_errors: u32,
    /// Maximum frame body size accepted from a plugin (PLG-21).
    pub max_frame: usize,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(2),
            heartbeat_timeout: Duration::from_secs(5),
            init_timeout: Duration::from_secs(10),
            shutdown_timeout: Duration::from_secs(1),
            max_restarts: 3,
            backoff_base: Duration::from_millis(500),
            stable_after: Duration::from_secs(60),
            max_protocol_errors: 20,
            max_frame: sd_plugin_api::framing::DEFAULT_MAX_FRAME,
        }
    }
}

/// Message rate limits per plugin (PLG-21).
#[derive(Debug, Clone, Copy)]
pub struct RateLimits {
    pub burst: u32,
    pub per_sec: u32,
}

impl Default for RateLimits {
    fn default() -> Self {
        Self {
            burst: 500,
            per_sec: 200,
        }
    }
}

/// Configuration of a [`crate::PluginHost`].
#[derive(Debug, Clone)]
pub struct HostConfig {
    /// User-wide plugin directories (searched in order).
    pub user_dirs: Vec<PathBuf>,
    /// Where `.sdplugin` archives are extracted.
    pub cache_dir: PathBuf,
    /// PLG-12: disable all plugins (`--safe-mode` / Shift at start).
    pub safe_mode: bool,
    /// Application version sent in `initialize`.
    pub host_version: String,
    pub script: ScriptLimits,
    pub supervisor: SupervisorConfig,
    pub rate: RateLimits,
    /// Number of log lines kept per plugin for the Plugins window.
    pub log_lines: usize,
}

impl HostConfig {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            user_dirs: Vec::new(),
            cache_dir: cache_dir.into(),
            safe_mode: false,
            host_version: env!("CARGO_PKG_VERSION").to_owned(),
            script: ScriptLimits::default(),
            supervisor: SupervisorConfig::default(),
            rate: RateLimits::default(),
            log_lines: 200,
        }
    }
}

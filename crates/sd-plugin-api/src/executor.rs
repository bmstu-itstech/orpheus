//! The interface between the Show Runner and plugin-provided cue kinds (PLG-23).
//!
//! `sd-engine` must not depend on `sd-plugin-host` (§8.8), so it drives plugin cues through
//! [`PluginCueExecutor`], which `sd-plugin-host::PluginHost` implements and `sd-app` injects.
//!
//! All methods are called from the core thread and **must not block** (ARC-12, ≤ 1 ms): they
//! only enqueue work for the plugin's own thread / process. Results arrive asynchronously and
//! are collected with [`PluginCueExecutor::drain_notifications`] (e.g. from
//! `RuntimeHandler::tick`).

use sd_model::TimeUs;
use sd_model::ids::CueId;
use serde::{Deserialize, Serialize};

/// A cue to arm or start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueRequest {
    pub cue_id: CueId,
    /// Cue kind contributed by a plugin, e.g. `"demo.say"`.
    pub kind: String,
    /// The cue's raw `params` (validated by the plugin, never trusted by the host).
    pub params: serde_json::Value,
    /// Planned start time on the core clock (CLK-03), if scheduled ahead.
    pub at_us: Option<TimeUs>,
}

/// Asynchronous progress of a plugin cue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CueNotification {
    /// The plugin accepted the start and the cue is running.
    Running { cue_id: CueId },
    /// The cue completed normally.
    Finished { cue_id: CueId },
    /// The cue failed (plugin error, crash, timeout, missing capability…). The show continues.
    Failed { cue_id: CueId, reason: String },
    /// Progress 0.0..=1.0 (negative = indeterminate) with an optional message.
    Progress {
        cue_id: CueId,
        progress: f32,
        message: Option<String>,
    },
}

impl CueNotification {
    pub fn cue_id(&self) -> &CueId {
        match self {
            Self::Running { cue_id }
            | Self::Finished { cue_id }
            | Self::Failed { cue_id, .. }
            | Self::Progress { cue_id, .. } => cue_id,
        }
    }
}

/// Why a request could not even be enqueued.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CueExecError {
    /// No active plugin provides this kind (plugin missing / disabled / failed).
    #[error("no active plugin provides cue kind `{0}`")]
    UnknownKind(String),
    /// The providing plugin exists but is not running.
    #[error("plugin `{plugin}` is unavailable: {reason}")]
    PluginUnavailable { plugin: String, reason: String },
}

impl CueExecError {
    /// Maps to the core error vocabulary (ARC-15), suitable for alerts.
    pub fn to_command_error(&self) -> sd_model::CommandError {
        sd_model::CommandError::new(
            sd_model::ErrorCode::Unsupported,
            self.to_string(),
            "Install / enable / approve the plugin in the Plugins window; the cue was skipped.",
        )
    }
}

/// Executes cues of kinds contributed by plugins. Implemented by `sd-plugin-host`.
pub trait PluginCueExecutor: Send + Sync {
    /// Whether an **active** plugin currently provides `kind`.
    fn handles(&self, kind: &str) -> bool;
    /// Prepare a cue for instant start (P-5). Optional for plugins; errors only if the kind
    /// is not available.
    fn arm(&self, req: &CueRequest) -> Result<(), CueExecError>;
    /// Start a cue. Completion is reported via [`Self::drain_notifications`].
    fn start(&self, req: &CueRequest) -> Result<(), CueExecError>;
    /// Stop a running cue (no-op if unknown).
    fn stop(&self, cue_id: &CueId);
    /// Pause a running cue (no-op if unknown).
    fn pause(&self, cue_id: &CueId);
    /// Resume a paused cue (no-op if unknown).
    fn resume(&self, cue_id: &CueId);
    /// Collect notifications produced since the last call. Never blocks.
    fn drain_notifications(&self) -> Vec<CueNotification>;
}

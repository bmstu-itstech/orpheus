//! Plugin states shown in the Plugins window (§15.5, PLG-30).

use std::path::PathBuf;

use sd_plugin_api::PluginKind;
use serde::Serialize;

/// Lifecycle state of a plugin in the current project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "snake_case")]
pub enum PluginState {
    /// Installed but not enabled for this project, or safe mode (PLG-12).
    Disabled,
    /// Starting (or restarting after a crash).
    Loading,
    /// Running; its contributions are registered.
    Active,
    /// Stopped after an error (crash loop, runaway script, bad handshake…).
    Failed(String),
    /// Wrong API version / platform / missing executable / unsatisfied `version_req`.
    Incompatible(String),
    /// Referenced by the project but not installed (PLG-13).
    Missing,
    /// PLG-01: the plugin requests capabilities the user has not approved for this project.
    /// The UI shows the list and, on approval, stores them in `PluginRef.granted`.
    NeedsApproval(Vec<String>),
}

impl PluginState {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Active)
    }
}

/// Where a plugin was found (PLG-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSource {
    /// `<project>/plugins/` — wins over user-installed plugins.
    Project,
    /// The user's global plugin directory.
    User,
}

/// Row of the Plugins window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PluginStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: Option<PluginKind>,
    pub source: Option<PluginSource>,
    pub path: Option<PathBuf>,
    pub state: PluginState,
    /// Requested capability names (manifest).
    pub requested: Vec<String>,
    /// Effective (requested ∩ granted) capability names.
    pub granted: Vec<String>,
    /// Warnings for the UI: PLG-03 for process plugins, API deprecation (PLG-20)…
    pub warnings: Vec<String>,
}

//! Adapter: `sd-plugin-host` → `sd_core::engines::PluginCueEngine` (PLG-23), so the Show Runner
//! can run plugin cue kinds without depending on plugin crates (§8.8).

use std::sync::{Arc, OnceLock};

use sd_core::engines::{EngineError, PluginCueEngine, PluginCueEvent};
use sd_model::TimeUs;
use sd_model::ids::CueId;
use sd_plugin_api::{CueNotification, CueRequest, PluginCueExecutor};
use sd_plugin_host::PluginHost;

/// The host is created after the core thread starts (it needs a `CoreHandle`), while the runner
/// is built before — hence the late-bound cell.
#[derive(Default)]
pub struct PluginCues {
    host: OnceLock<Arc<PluginHost>>,
}

impl std::fmt::Debug for PluginCues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginCues")
            .field("attached", &self.host.get().is_some())
            .finish()
    }
}

impl PluginCues {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub fn attach(&self, host: Arc<PluginHost>) {
        let _ = self.host.set(host);
    }
    pub fn host(&self) -> Option<&Arc<PluginHost>> {
        self.host.get()
    }
}

fn req(cue: &CueId, kind: &str, params: &serde_json::Value, at: Option<TimeUs>) -> CueRequest {
    CueRequest {
        cue_id: cue.clone(),
        kind: kind.to_owned(),
        params: params.clone(),
        at_us: at,
    }
}

impl PluginCueEngine for PluginCues {
    fn handles(&self, kind: &str) -> bool {
        self.host.get().is_some_and(|h| h.handles(kind))
    }
    fn arm(&self, cue: &CueId, kind: &str, params: &serde_json::Value) -> Result<(), EngineError> {
        let h = self
            .host
            .get()
            .ok_or_else(|| EngineError::Unsupported(kind.to_owned()))?;
        h.arm(&req(cue, kind, params, None))
            .map_err(|e| EngineError::Unsupported(e.to_string()))
    }
    fn start(
        &self,
        cue: &CueId,
        kind: &str,
        params: &serde_json::Value,
        at: Option<TimeUs>,
    ) -> Result<(), EngineError> {
        let h = self
            .host
            .get()
            .ok_or_else(|| EngineError::Unsupported(kind.to_owned()))?;
        h.start(&req(cue, kind, params, at))
            .map_err(|e| EngineError::Unsupported(e.to_string()))
    }
    fn stop(&self, cue: &CueId) {
        if let Some(h) = self.host.get() {
            h.stop(cue);
        }
    }
    fn pause(&self, cue: &CueId) {
        if let Some(h) = self.host.get() {
            h.pause(cue);
        }
    }
    fn resume(&self, cue: &CueId) {
        if let Some(h) = self.host.get() {
            h.resume(cue);
        }
    }
    fn poll(&self) -> Vec<PluginCueEvent> {
        let Some(h) = self.host.get() else {
            return Vec::new();
        };
        h.drain_notifications()
            .into_iter()
            .map(|n| match n {
                CueNotification::Running { cue_id } => PluginCueEvent::Running(cue_id),
                CueNotification::Finished { cue_id } => PluginCueEvent::Finished(cue_id),
                CueNotification::Failed { cue_id, reason } => {
                    PluginCueEvent::Failed(cue_id, reason)
                }
                CueNotification::Progress {
                    cue_id, progress, ..
                } => PluginCueEvent::Progress(cue_id, progress),
            })
            .collect()
    }
}

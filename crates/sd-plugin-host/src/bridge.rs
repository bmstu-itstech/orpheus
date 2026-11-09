//! Bridge between plugins and the core (§8.3): commands, queries, events, alerts.
//!
//! Every command from a plugin becomes an `sd_model::Command` with
//! `CommandSource::Plugin(id)` and is **authorised before submission** ([`authorize`]).

use std::sync::Arc;

use sd_core::{CoreHandle, EventReceiver};
use sd_model::{
    Alert, Command, CommandClass, CommandError, CommandPayload, Document, ErrorCode, Event,
};
use sd_plugin_api::rpc::RpcError;
use sd_plugin_api::{Capability, CapabilitySet};
use serde_json::{Value, json};

/// What the plugin host needs from the core. Implemented for [`CoreHandle`]; tests use fakes.
pub trait CoreBridge: Send + Sync {
    /// Execute a command and wait for its result (called from plugin threads, never from the
    /// core thread).
    fn submit(&self, cmd: Command) -> Result<Vec<Event>, CommandError>;
    /// Lock-free immutable snapshot (ARC-13).
    fn snapshot(&self) -> Arc<Document>;
    /// A new event subscription (ARC-14), or `None` if events are not available.
    fn subscribe(&self) -> Option<EventReceiver>;
    /// Publish an alert to the operator (§8.7).
    fn alert(&self, alert: Alert);
}

impl CoreBridge for CoreHandle {
    fn submit(&self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        self.request(cmd)
    }
    fn snapshot(&self) -> Arc<Document> {
        CoreHandle::snapshot(self)
    }
    fn subscribe(&self) -> Option<EventReceiver> {
        Some(CoreHandle::subscribe(self))
    }
    fn alert(&self, alert: Alert) {
        self.bus().publish(Event::Alert(alert));
    }
}

fn denied(msg: String) -> CommandError {
    CommandError::new(
        ErrorCode::PermissionDenied,
        msg,
        "Grant the capability to the plugin in the Plugins window (it is stored in the project).",
    )
}

/// Capability check for a command issued by a plugin (§15.4, ARC-11):
///
/// * `Edit` and `Meta` (undo/redo) commands need `project.write`;
/// * `Runtime` commands need `runtime.control`;
/// * `plugin.*` commands (which could grant capabilities or rewrite other plugins' settings)
///   and `app.mode` (which would bypass Show-mode protection, SAFE-01) are never allowed from
///   plugins, also not inside `edit.batch`. A plugin changes its own settings via
///   `settings.set`.
pub fn authorize(payload: &CommandPayload, caps: &CapabilitySet) -> Result<(), CommandError> {
    match payload {
        CommandPayload::PluginSet { .. }
        | CommandPayload::PluginRemove { .. }
        | CommandPayload::PluginSettingsSet { .. }
        | CommandPayload::SetAppMode { .. } => {
            return Err(denied(format!(
                "`{}` cannot be sent by plugins",
                payload.kind()
            )));
        }
        CommandPayload::Batch { commands, .. } => {
            for c in commands {
                authorize(c, caps)?;
            }
        }
        _ => {}
    }
    let needed = match payload.class() {
        CommandClass::Edit | CommandClass::Meta => Capability::ProjectWrite,
        CommandClass::Runtime => Capability::RuntimeControl,
    };
    if caps.allows(needed) {
        Ok(())
    } else {
        Err(denied(format!(
            "`{}` needs the `{needed}` capability",
            payload.kind()
        )))
    }
}

fn to_json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Answers a `query` against a snapshot (caller checked `project.read`).
pub fn run_query(doc: &Document, what: &str, args: &Value) -> Result<Value, RpcError> {
    let arg_id = || {
        args.get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| RpcError::invalid_params("`args.id` is required"))
    };
    match what {
        "project" => Ok(json!({
            "id": doc.project.id,
            "name": doc.project.name,
            "settings": doc.project.settings,
        })),
        "sequences" => Ok(Value::Array(
            doc.sequences
                .iter()
                .map(|s| json!({"id": s.id, "name": s.name, "kind": s.kind}))
                .collect(),
        )),
        "sequence" => {
            let id = arg_id()?;
            doc.sequences
                .iter()
                .find(|s| s.id.as_str() == id)
                .map(|s| to_json(&**s))
                .ok_or_else(|| RpcError::invalid_params(format!("sequence `{id}` not found")))
        }
        "cue" => {
            let id = arg_id()?;
            doc.sequences
                .iter()
                .flat_map(|s| s.all_cues())
                .find(|c| c.id.as_str() == id)
                .map(to_json)
                .ok_or_else(|| RpcError::invalid_params(format!("cue `{id}` not found")))
        }
        "assets" => Ok(to_json(&doc.library.assets)),
        "document" => Ok(json!({
            "project": to_json(&*doc.project),
            "library": to_json(&*doc.library),
            "buses": to_json(&*doc.buses),
            "players": doc.players.iter().map(|p| to_json(&**p)).collect::<Vec<_>>(),
            "outputs": to_json(&*doc.outputs),
            "screens": doc.screens.iter().map(|s| to_json(&**s)).collect::<Vec<_>>(),
            "sequences": doc.sequences.iter().map(|s| to_json(&**s)).collect::<Vec<_>>(),
            "mappings": to_json(&*doc.mappings),
        })),
        other => Err(RpcError::invalid_params(format!(
            "unknown query `{other}`; expected one of {:?}",
            sd_plugin_api::rpc::QUERY_TARGETS
        ))),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use sd_plugin_api::Scope;

    fn caps(list: &[Capability]) -> CapabilitySet {
        CapabilitySet::from_entries(list.iter().map(|c| (*c, Scope::All(true))))
    }

    #[test]
    fn edit_needs_project_write_runtime_needs_runtime_control() {
        let rename = CommandPayload::ProjectRename { name: "x".into() };
        assert_eq!(
            authorize(&rename, &caps(&[Capability::RuntimeControl]))
                .unwrap_err()
                .code,
            ErrorCode::PermissionDenied
        );
        authorize(&rename, &caps(&[Capability::ProjectWrite])).unwrap();
        assert!(authorize(&CommandPayload::Go, &caps(&[Capability::ProjectWrite])).is_err());
        authorize(&CommandPayload::Go, &caps(&[Capability::RuntimeControl])).unwrap();
        assert!(authorize(&CommandPayload::Undo, &CapabilitySet::none()).is_err());
    }

    #[test]
    fn privilege_escalation_blocked() {
        let all = caps(&Capability::ALL);
        let grant = CommandPayload::PluginRemove { id: "x.y".into() };
        assert!(authorize(&grant, &all).is_err());
        let batch = CommandPayload::Batch {
            label: "b".into(),
            commands: vec![grant],
        };
        assert!(authorize(&batch, &all).is_err());
        let mode = CommandPayload::SetAppMode {
            mode: sd_model::command::AppMode::Edit,
        };
        assert!(authorize(&mode, &all).is_err());
    }

    #[test]
    fn queries() {
        let doc = Document::new_default("Q", "2026-01-01T00:00:00Z", "0");
        assert_eq!(
            run_query(&doc, "project", &Value::Null).unwrap()["name"],
            "Q"
        );
        let seqs = run_query(&doc, "sequences", &Value::Null).unwrap();
        let id = seqs[0]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            run_query(&doc, "sequence", &json!({"id": id})).unwrap()["name"],
            "Main"
        );
        assert!(run_query(&doc, "cue", &json!({"id": "nope"})).is_err());
        assert!(run_query(&doc, "secrets", &Value::Null).is_err());
        assert!(run_query(&doc, "document", &Value::Null).unwrap()["players"].is_array());
    }
}

//! Extension registries (§8.6). Built-in functionality registers through the very same API
//! as plugins, so the API is exercised from day one (P-3).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use serde::Serialize;

/// Who contributed an entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Origin {
    Builtin,
    Plugin(String),
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("`{0}` is already registered by {1:?}")]
    Duplicate(String, Origin),
}

/// A thread-safe map `id → T`. Writes are rare (startup, plugin load), reads are frequent.
#[derive(Debug)]
pub struct Registry<T> {
    entries: RwLock<BTreeMap<String, (Origin, Arc<T>)>>,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self {
            entries: RwLock::new(BTreeMap::new()),
        }
    }
}

impl<T> Registry<T> {
    pub fn register(&self, id: &str, origin: Origin, value: T) -> Result<(), RegistryError> {
        let mut map = self.entries.write().unwrap_or_else(|e| e.into_inner());
        if let Some((o, _)) = map.get(id) {
            return Err(RegistryError::Duplicate(id.to_owned(), o.clone()));
        }
        map.insert(id.to_owned(), (origin, Arc::new(value)));
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<Arc<T>> {
        let map = self.entries.read().unwrap_or_else(|e| e.into_inner());
        map.get(id).map(|(_, v)| Arc::clone(v))
    }

    pub fn contains(&self, id: &str) -> bool {
        self.entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }

    pub fn entries(&self) -> Vec<(String, Origin, Arc<T>)> {
        self.entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, (o, v))| (k.clone(), o.clone(), Arc::clone(v)))
            .collect()
    }

    /// Removes every entry contributed by a plugin (on unload / failure).
    pub fn remove_origin(&self, origin: &Origin) -> usize {
        let mut map = self.entries.write().unwrap_or_else(|e| e.into_inner());
        let before = map.len();
        map.retain(|_, (o, _)| o != origin);
        before - map.len()
    }
}

/// Description of a cue kind: parameter schema for the auto-generated inspector (PLG-23).
#[derive(Debug, Clone, Serialize)]
pub struct CueKindInfo {
    pub title: String,
    /// JSON Schema of `params`.
    pub params_schema: serde_json::Value,
    /// Asset kinds this cue kind is created from by drag & drop (CUE-12).
    pub accepts_assets: Vec<sd_model::entities::AssetKind>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TriggerKindInfo {
    pub title: String,
    pub schema: serde_json::Value,
}

/// A named action invocable from mappings, triggers, scripts and the command palette.
#[derive(Debug, Clone, Serialize)]
pub struct ActionInfo {
    pub title: String,
    pub args_schema: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImporterInfo {
    pub title: String,
    pub extensions: Vec<String>,
}

/// Declarative UI panel (PLG-22): the JSON layout is rendered by `sd-ui`.
#[derive(Debug, Clone, Serialize)]
pub struct PanelInfo {
    pub title: String,
    pub layout: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct InspectorInfo {
    pub title: String,
    pub applies_to: String,
    pub layout: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct ControlSurfaceInfo {
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExporterInfo {
    pub title: String,
    pub extension: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ThemeInfo {
    pub title: String,
    pub tokens: serde_json::Value,
}

/// All registries of the application.
#[derive(Debug, Default)]
pub struct Registries {
    pub cue_kinds: Registry<CueKindInfo>,
    pub trigger_kinds: Registry<TriggerKindInfo>,
    pub actions: Registry<ActionInfo>,
    pub importers: Registry<ImporterInfo>,
    pub panels: Registry<PanelInfo>,
    pub inspectors: Registry<InspectorInfo>,
    pub control_surfaces: Registry<ControlSurfaceInfo>,
    pub exporters: Registry<ExporterInfo>,
    pub themes: Registry<ThemeInfo>,
}

impl Registries {
    /// Registries pre-filled with the built-in cue kinds (§14.1 P0) and trigger kinds.
    pub fn with_builtins() -> Self {
        use sd_model::cue::kinds::*;
        use sd_model::entities::AssetKind as A;
        let r = Self::default();
        let obj = || serde_json::json!({"type": "object"});
        let builtin_cues = [
            (AUDIO, "Audio", vec![A::Audio]),
            (PLAYER, "Player control", vec![]),
            (MEDIA, "Video / image", vec![A::Video, A::Image]),
            (DOCUMENT, "Document (PDF/PPTX)", vec![A::Pdf, A::Pptx]),
            (FADE, "Fade", vec![]),
            (SCREEN, "Screen control", vec![]),
            (CONTROL, "Send OSC / MIDI / HTTP", vec![]),
            (TRANSPORT, "Transport", vec![]),
            (GROUP, "Group", vec![]),
            (WAIT, "Wait", vec![]),
            (MEMO, "Memo", vec![]),
            (TIMELINE, "Timeline", vec![]),
            (BOARD_COLUMN, "Board column", vec![]),
            (QUIZ_TIMER, "Quiz Timer", vec![]),
        ];
        for (id, title, accepts) in builtin_cues {
            let _ = r.cue_kinds.register(
                id,
                Origin::Builtin,
                CueKindInfo {
                    title: title.to_owned(),
                    params_schema: obj(),
                    accepts_assets: accepts,
                },
            );
        }
        for (id, title) in [
            ("manual", "Manual GO"),
            ("hotkey", "Hotkey"),
            ("midi", "MIDI"),
            ("osc", "OSC"),
            ("http", "HTTP"),
            ("time_of_day", "Time of day"),
            ("cue_finished", "When cue finishes"),
            ("show_start", "When show starts"),
            ("timeline_marker", "Timeline marker"),
        ] {
            let _ = r.trigger_kinds.register(
                id,
                Origin::Builtin,
                TriggerKindInfo {
                    title: title.to_owned(),
                    schema: obj(),
                },
            );
        }
        for id in ["osc", "midi", "http", "keyboard"] {
            let _ = r.control_surfaces.register(
                id,
                Origin::Builtin,
                ControlSurfaceInfo {
                    title: id.to_uppercase(),
                },
            );
        }
        r
    }

    /// Cue kind for an asset kind (CUE-12).
    pub fn cue_kind_for_asset(&self, kind: sd_model::entities::AssetKind) -> Option<String> {
        self.cue_kinds
            .entries()
            .into_iter()
            .find(|(_, _, info)| info.accepts_assets.contains(&kind))
            .map(|(id, _, _)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::entities::AssetKind;

    #[test]
    fn duplicate_rejected_and_plugin_removal() {
        let r: Registry<u32> = Registry::default();
        r.register("a", Origin::Builtin, 1).unwrap();
        assert!(r.register("a", Origin::Plugin("p".into()), 2).is_err());
        r.register("p.x", Origin::Plugin("p".into()), 3).unwrap();
        assert_eq!(r.remove_origin(&Origin::Plugin("p".into())), 1);
        assert_eq!(r.ids(), vec!["a".to_owned()]);
    }

    #[test]
    fn cue_12_kind_from_asset() {
        let r = Registries::with_builtins();
        assert_eq!(
            r.cue_kind_for_asset(AssetKind::Audio).as_deref(),
            Some("audio")
        );
        assert_eq!(
            r.cue_kind_for_asset(AssetKind::Image).as_deref(),
            Some("media")
        );
        assert_eq!(
            r.cue_kind_for_asset(AssetKind::Pptx).as_deref(),
            Some("document")
        );
    }
}

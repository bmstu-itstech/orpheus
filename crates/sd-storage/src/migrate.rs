//! DAT-03: schema migrations.
//!
//! A migration works on the **whole project as one JSON value** (so a step may move data
//! between files):
//!
//! ```json
//! { "show": {…}, "library": {…}, "buses": {…}, "outputs": {…}, "mappings": {…},
//!   "players": [ {…}, … ], "screens": [ … ], "sequences": [ … ], "timelines": [ … ],
//!   "plugins": { "<plugin id>": <settings>, … } }
//! ```
//!
//! Each step is a plain function `v → v+1`. The driver ([`Migrations::migrate`]) runs the
//! steps in order and stamps `show.schema_version` after each one, so a step never has to.
//! Every new step needs golden files in `tests/golden/v{N}/` for the version it upgrades from.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::{Result, StorageError};

/// One `v → v+1` step. Returns a human-readable error message on failure.
pub type MigrationFn = fn(Value) -> std::result::Result<Value, String>;

/// Registry of migration steps keyed by the version they upgrade **from**.
#[derive(Debug, Clone, Default)]
pub struct Migrations {
    steps: BTreeMap<u32, MigrationFn>,
}

impl Migrations {
    /// The steps shipped with this build. Schema v1 is the first public version, so the
    /// registry is empty for now; add `.with(1, v1_to_v2)` when v2 appears.
    pub fn builtin() -> Self {
        Self::default()
    }

    /// Adds (or replaces) the step upgrading `from` → `from + 1`.
    pub fn with(mut self, from: u32, step: MigrationFn) -> Self {
        self.steps.insert(from, step);
        self
    }

    /// Upgrades `value` from schema `from` to `to` (`from <= to`).
    pub fn migrate(&self, mut value: Value, from: u32, to: u32) -> Result<Value> {
        let mut v = from;
        while v < to {
            let step = self.steps.get(&v).ok_or_else(|| StorageError::Migration {
                from: v,
                message: format!("no migration from schema v{v} to v{}", v + 1),
            })?;
            value = step(value).map_err(|message| StorageError::Migration { from: v, message })?;
            v += 1;
            match value.get_mut("show").and_then(Value::as_object_mut) {
                Some(show) => {
                    show.insert("schema_version".into(), Value::from(v));
                }
                None => {
                    return Err(StorageError::Migration {
                        from: v - 1,
                        message: "migration removed `show`".into(),
                    });
                }
            }
        }
        Ok(value)
    }
}

/// Upgrades a project value from `from` to the current [`sd_model::SCHEMA_VERSION`] using the
/// built-in steps.
pub fn migrate(value: Value, from: u32) -> Result<Value> {
    Migrations::builtin().migrate(value, from, sd_model::SCHEMA_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn v0_to_v1(mut v: Value) -> std::result::Result<Value, String> {
        let show = v
            .get_mut("show")
            .and_then(Value::as_object_mut)
            .ok_or("no show")?;
        let title = show.remove("title").ok_or("v0 project without title")?;
        show.insert("name".into(), title);
        Ok(v)
    }

    #[test]
    fn dat_03_runs_steps_and_stamps_version() {
        let m = Migrations::builtin().with(0, v0_to_v1);
        let out = m
            .migrate(json!({"show": {"schema_version": 0, "title": "Old"}}), 0, 1)
            .unwrap();
        assert_eq!(out["show"]["name"], "Old");
        assert_eq!(out["show"]["schema_version"], 1);
        assert!(out["show"].get("title").is_none());
    }

    #[test]
    fn dat_03_missing_step_is_an_error_with_hint() {
        let err = Migrations::builtin()
            .migrate(json!({"show": {}}), 0, 1)
            .unwrap_err();
        assert!(matches!(err, StorageError::Migration { from: 0, .. }));
        assert!(!err.hint().is_empty());
    }

    #[test]
    fn dat_03_step_error_propagates() {
        let m = Migrations::builtin().with(0, v0_to_v1);
        let err = m.migrate(json!({"show": {}}), 0, 1).unwrap_err();
        assert!(err.to_string().contains("without title"), "{err}");
    }

    #[test]
    fn dat_03_current_version_is_identity() {
        let v = json!({"show": {"schema_version": 1}});
        assert_eq!(migrate(v.clone(), sd_model::SCHEMA_VERSION).unwrap(), v);
    }
}

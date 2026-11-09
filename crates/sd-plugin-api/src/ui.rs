//! Declarative plugin UI (PLG-22).
//!
//! A panel is a JSON tree of a fixed set of components — button, toggle, slider, text input,
//! list, table, dropdown, color, group and label. `sd-ui` renders it; user interaction is sent
//! to the plugin as `ui.event { panel, element, value }` and the plugin updates the panel with
//! `ui.update`. Arbitrary QML is not allowed in v1.
//!
//! ```json
//! {"title": "OBS", "root": {"type": "group", "direction": "column", "children": [
//!   {"type": "label", "text": "Scene"},
//!   {"type": "dropdown", "id": "scene", "options": [{"value": "main", "label": "Main"}]},
//!   {"type": "button", "id": "go", "label": "Switch"}
//! ]}}
//! ```

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A panel layout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiPanel {
    #[serde(default)]
    pub title: String,
    pub root: UiNode,
}

/// Layout direction of a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    #[default]
    Column,
    Row,
}

/// Dropdown option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UiOption {
    pub value: String,
    pub label: String,
}

fn yes() -> bool {
    true
}

/// One UI component. Interactive components have an `id` (unique inside a panel) used in
/// `ui.event` / `ui.update`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNode {
    Button {
        id: String,
        label: String,
        #[serde(default = "yes")]
        enabled: bool,
    },
    Toggle {
        id: String,
        label: String,
        #[serde(default)]
        value: bool,
    },
    Slider {
        id: String,
        #[serde(default)]
        label: String,
        min: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(default)]
        value: f64,
    },
    TextInput {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        placeholder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_len: Option<usize>,
    },
    List {
        id: String,
        #[serde(default)]
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<usize>,
    },
    Table {
        id: String,
        columns: Vec<String>,
        #[serde(default)]
        rows: Vec<Vec<String>>,
    },
    Dropdown {
        id: String,
        #[serde(default)]
        label: String,
        options: Vec<UiOption>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    Color {
        id: String,
        #[serde(default)]
        label: String,
        /// `#rrggbb` or `#rrggbbaa`.
        value: String,
    },
    Group {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default)]
        direction: Direction,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Label {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        text: String,
    },
}

/// Limits applied to untrusted layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiLimits {
    pub max_depth: usize,
    pub max_nodes: usize,
    pub max_text: usize,
    pub max_items: usize,
}

impl Default for UiLimits {
    fn default() -> Self {
        Self {
            max_depth: 8,
            max_nodes: 500,
            max_text: 1024,
            max_items: 1000,
        }
    }
}

/// Layout rejected.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid UI layout: {0}")]
pub struct UiError(pub String);

fn is_valid_element_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

fn is_color(s: &str) -> bool {
    s.strip_prefix('#')
        .is_some_and(|h| (h.len() == 6 || h.len() == 8) && h.bytes().all(|c| c.is_ascii_hexdigit()))
}

impl UiNode {
    /// Element id, if any.
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Button { id, .. }
            | Self::Toggle { id, .. }
            | Self::Slider { id, .. }
            | Self::TextInput { id, .. }
            | Self::List { id, .. }
            | Self::Table { id, .. }
            | Self::Dropdown { id, .. }
            | Self::Color { id, .. } => Some(id),
            Self::Group { id, .. } | Self::Label { id, .. } => id.as_deref(),
        }
    }

    /// Validates the tree against `limits` (depth, node count, text sizes, unique ids, value
    /// ranges).
    pub fn validate(&self, limits: &UiLimits) -> Result<(), UiError> {
        let mut ids = BTreeSet::new();
        let mut count = 0usize;
        self.check(limits, 1, &mut count, &mut ids)
    }

    fn check<'a>(
        &'a self,
        l: &UiLimits,
        depth: usize,
        count: &mut usize,
        ids: &mut BTreeSet<&'a str>,
    ) -> Result<(), UiError> {
        if depth > l.max_depth {
            return Err(UiError(format!("nesting deeper than {}", l.max_depth)));
        }
        *count += 1;
        if *count > l.max_nodes {
            return Err(UiError(format!("more than {} components", l.max_nodes)));
        }
        if let Some(id) = self.id() {
            if !is_valid_element_id(id) {
                return Err(UiError(format!("bad element id `{id}`")));
            }
            if !ids.insert(id) {
                return Err(UiError(format!("duplicate element id `{id}`")));
            }
        }
        let text = |s: &str| -> Result<(), UiError> {
            if s.len() > l.max_text {
                Err(UiError(format!("text longer than {} bytes", l.max_text)))
            } else {
                Ok(())
            }
        };
        let items = |n: usize| -> Result<(), UiError> {
            if n > l.max_items {
                Err(UiError(format!("more than {} items", l.max_items)))
            } else {
                Ok(())
            }
        };
        match self {
            Self::Button { label, .. } | Self::Toggle { label, .. } => text(label),
            Self::Slider {
                label,
                min,
                max,
                step,
                value,
                ..
            } => {
                text(label)?;
                if !(min.is_finite() && max.is_finite() && min < max) {
                    return Err(UiError("slider needs finite min < max".into()));
                }
                if !value.is_finite() || *value < *min || *value > *max {
                    return Err(UiError("slider value out of range".into()));
                }
                if step.is_some_and(|s| !(s.is_finite() && s > 0.0)) {
                    return Err(UiError("slider step must be > 0".into()));
                }
                Ok(())
            }
            Self::TextInput {
                label,
                value,
                placeholder,
                ..
            } => {
                text(label)?;
                text(value)?;
                text(placeholder)
            }
            Self::List {
                items: it,
                selected,
                ..
            } => {
                items(it.len())?;
                it.iter().try_for_each(|s| text(s))?;
                if selected.is_some_and(|s| s >= it.len()) {
                    return Err(UiError("list selection out of range".into()));
                }
                Ok(())
            }
            Self::Table { columns, rows, .. } => {
                items(columns.len())?;
                items(rows.len())?;
                columns.iter().try_for_each(|s| text(s))?;
                for r in rows {
                    if r.len() != columns.len() {
                        return Err(UiError("table row width differs from columns".into()));
                    }
                    r.iter().try_for_each(|s| text(s))?;
                }
                Ok(())
            }
            Self::Dropdown {
                label,
                options,
                value,
                ..
            } => {
                text(label)?;
                items(options.len())?;
                for o in options {
                    text(&o.value)?;
                    text(&o.label)?;
                }
                if let Some(v) = value {
                    if !options.iter().any(|o| &o.value == v) {
                        return Err(UiError(format!("dropdown value `{v}` is not an option")));
                    }
                }
                Ok(())
            }
            Self::Color { label, value, .. } => {
                text(label)?;
                if !is_color(value) {
                    return Err(UiError(format!("`{value}` is not #rrggbb[aa]")));
                }
                Ok(())
            }
            Self::Group {
                label, children, ..
            } => {
                if let Some(lb) = label {
                    text(lb)?;
                }
                for c in children {
                    c.check(l, depth + 1, count, ids)?;
                }
                Ok(())
            }
            Self::Label { text: t, .. } => text(t),
        }
    }
}

impl UiPanel {
    pub fn validate(&self, limits: &UiLimits) -> Result<(), UiError> {
        if self.title.len() > limits.max_text {
            return Err(UiError("title too long".into()));
        }
        self.root.validate(limits)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn plg_22_all_components_parse_and_validate() {
        let j = serde_json::json!({"title": "T", "root": {"type": "group", "children": [
            {"type": "label", "text": "hello"},
            {"type": "button", "id": "b", "label": "Go"},
            {"type": "toggle", "id": "t", "label": "On", "value": true},
            {"type": "slider", "id": "s", "min": 0, "max": 1, "value": 0.5, "step": 0.1},
            {"type": "text_input", "id": "ti", "value": "x"},
            {"type": "list", "id": "l", "items": ["a", "b"], "selected": 1},
            {"type": "table", "id": "tb", "columns": ["a", "b"], "rows": [["1", "2"]]},
            {"type": "dropdown", "id": "d", "options": [{"value": "m", "label": "Main"}], "value": "m"},
            {"type": "color", "id": "c", "value": "#ff00aa"},
            {"type": "group", "direction": "row", "children": []}
        ]}});
        let p: UiPanel = serde_json::from_value(j).unwrap();
        p.validate(&UiLimits::default()).unwrap();
        let back: UiPanel = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn limits_and_errors() {
        let l = UiLimits::default();
        // depth
        let mut n = UiNode::Label {
            id: None,
            text: "x".into(),
        };
        for _ in 0..10 {
            n = UiNode::Group {
                id: None,
                label: None,
                direction: Direction::Column,
                children: vec![n],
            };
        }
        assert!(n.validate(&l).is_err());
        // count
        let many = UiNode::Group {
            id: None,
            label: None,
            direction: Direction::Row,
            children: (0..600)
                .map(|_| UiNode::Label {
                    id: None,
                    text: String::new(),
                })
                .collect(),
        };
        assert!(many.validate(&l).is_err());
        // duplicates
        let dup = UiNode::Group {
            id: None,
            label: None,
            direction: Direction::Row,
            children: vec![
                UiNode::Button {
                    id: "a".into(),
                    label: String::new(),
                    enabled: true,
                },
                UiNode::Toggle {
                    id: "a".into(),
                    label: String::new(),
                    value: false,
                },
            ],
        };
        assert!(dup.validate(&l).is_err());
        let bad_color = UiNode::Color {
            id: "c".into(),
            label: String::new(),
            value: "red".into(),
        };
        assert!(bad_color.validate(&l).is_err());
        let bad_slider: UiNode =
            serde_json::from_value(serde_json::json!({"type":"slider","id":"s","min":1,"max":0}))
                .unwrap();
        assert!(bad_slider.validate(&l).is_err());
        assert!(
            serde_json::from_value::<UiNode>(serde_json::json!({"type":"qml","src":"x"})).is_err()
        );
    }
}

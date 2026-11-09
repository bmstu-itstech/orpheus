//! Design tokens (UI-01): `qml/theme/tokens.json` is compiled in; a JSON file named by
//! `$ORPHEUS_THEME` is merged on top at start-up, so colours/spacing/fonts change without a
//! rebuild (a `ThemeRegistry` for theme plugins is P1).

use serde_json::Value;

const BUILTIN: &str = include_str!("../../../qml/theme/tokens.json");

fn merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(slot) => merge(slot, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (slot, v) => *slot = v,
    }
}

/// Built-in tokens merged with an optional override document.
pub fn tokens_with(override_json: Option<&str>) -> Value {
    let mut base: Value = serde_json::from_str(BUILTIN).unwrap_or(Value::Null);
    if let Some(o) = override_json.and_then(|s| serde_json::from_str::<Value>(s).ok()) {
        merge(&mut base, o);
    }
    base
}

/// Tokens as JSON for the QML `Theme` singleton.
pub fn tokens_json() -> String {
    let over = std::env::var_os("ORPHEUS_THEME").and_then(|p| std::fs::read_to_string(p).ok());
    tokens_with(over.as_deref()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_01_tokens_parse_and_override() {
        let t = tokens_with(None);
        assert!(t["color"]["bg"].is_string(), "built-in tokens have colours");
        assert!(t["space"]["md"].is_number());
        assert!(
            t["anim"]["fast"].as_u64().is_some_and(|ms| ms <= 150),
            "UI-05"
        );
        assert!(
            t["size"]["showTarget"].as_u64().is_some_and(|px| px >= 44),
            "UI-04"
        );
        let t = tokens_with(Some(r##"{"color":{"bg":"#000000"}}"##));
        assert_eq!(t["color"]["bg"], "#000000");
        assert!(t["color"]["text"].is_string(), "other tokens kept");
    }
}

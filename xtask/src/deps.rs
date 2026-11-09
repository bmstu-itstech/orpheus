//! `cargo xtask check-deps` — enforces the module dependency rules of §8.8 (NFR-13).
//!
//! The rules are an allow-list of *internal* (workspace) dependencies per crate. External
//! crates are governed by ADRs and `deny.toml`, not here. All dependency kinds (normal, build
//! and dev) are checked: a dev-dependency on a forbidden crate still couples the modules.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use anyhow::{Result, bail};
use serde_json::Value;

/// What a crate may depend on inside the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allowed {
    /// Only the listed internal crates.
    Only(&'static [&'static str]),
    /// Any internal crate (composition roots: `sd-app`, `sd-cli`).
    Any,
}

/// Interfaces every backend module may use (§8.8 rule 2).
const BACKEND: &[&str] = &["sd-model", "sd-core", "sd-plugin-api"];

/// The §8.8 rule table. Every workspace crate must appear here.
pub const RULES: &[(&str, Allowed, &str)] = &[
    (
        "sd-model",
        Allowed::Only(&[]),
        "§8.8 rule 1: sd-model depends on no other Orpheus crate",
    ),
    (
        "sd-core",
        Allowed::Only(&["sd-model"]),
        "sd-core is the façade over sd-model only",
    ),
    (
        "sd-storage",
        Allowed::Only(&["sd-model", "sd-core"]),
        "storage sees only model + core",
    ),
    (
        "sd-engine",
        Allowed::Only(&["sd-model", "sd-core"]),
        "§8.8 rule 3: engines via sd-core traits",
    ),
    (
        "sd-audio",
        Allowed::Only(BACKEND),
        "§8.8 rule 2: backends do not depend on each other",
    ),
    (
        "sd-video",
        Allowed::Only(BACKEND),
        "§8.8 rule 2: backends do not depend on each other",
    ),
    (
        "sd-docs",
        Allowed::Only(BACKEND),
        "§8.8 rule 2: backends do not depend on each other",
    ),
    (
        "sd-io-control",
        Allowed::Only(BACKEND),
        "§8.8 rule 2: backends do not depend on each other",
    ),
    (
        "sd-plugin-host",
        Allowed::Only(BACKEND),
        "§8.8 rule 2: backends do not depend on each other",
    ),
    (
        "sd-plugin-api",
        Allowed::Only(&["sd-model"]),
        "public plugin contract: model types only",
    ),
    (
        "sd-ui",
        Allowed::Only(&["sd-core", "sd-model"]),
        "§8.8 rule 4: UI talks to the core façade",
    ),
    ("sd-app", Allowed::Any, "§8.8 rule 5: composition root"),
    (
        "sd-cli",
        Allowed::Any,
        "§8.8 rule 5: headless composition root",
    ),
    (
        "xtask",
        Allowed::Only(&[]),
        "build tooling stays independent of product crates",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Violation {
    /// `from` depends on `to`, which its rule forbids.
    Forbidden {
        from: String,
        to: String,
        kind: String,
        reason: &'static str,
        allowed: String,
    },
    /// A workspace crate without an entry in [`RULES`].
    NoRule { krate: String },
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Forbidden {
                from,
                to,
                kind,
                reason,
                allowed,
            } => write!(
                f,
                "{from} -> {to} ({kind} dependency) is not allowed. {from} may depend on: \
                 {allowed}. Reason: {reason}."
            ),
            Self::NoRule { krate } => write!(
                f,
                "workspace crate `{krate}` has no dependency rule; add it to RULES in \
                 xtask/src/deps.rs (and to docs, §8.8) before using it"
            ),
        }
    }
}

fn rule_for(name: &str) -> Option<(Allowed, &'static str)> {
    RULES
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, a, r)| (*a, *r))
}

/// Check `cargo metadata --no-deps` JSON against [`RULES`].
pub fn check(meta: &Value) -> Result<Vec<Violation>> {
    let Some(packages) = meta["packages"].as_array() else {
        bail!("cargo metadata has no `packages` array");
    };
    let internal: BTreeSet<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();

    let mut violations = Vec::new();
    for pkg in packages {
        let Some(name) = pkg["name"].as_str() else {
            continue;
        };
        let Some((allowed, reason)) = rule_for(name) else {
            violations.push(Violation::NoRule {
                krate: name.to_owned(),
            });
            continue;
        };
        let deps = pkg["dependencies"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        // Deduplicate (a crate may appear as normal and dev dependency).
        let mut seen: BTreeMap<(&str, String), ()> = BTreeMap::new();
        for dep in deps {
            let Some(dep_name) = dep["name"].as_str() else {
                continue;
            };
            if !internal.contains(dep_name) || dep_name == name {
                continue;
            }
            let kind = dep["kind"].as_str().unwrap_or("normal").to_owned();
            if seen.insert((dep_name, kind.clone()), ()).is_some() {
                continue;
            }
            let ok = match allowed {
                Allowed::Any => true,
                Allowed::Only(list) => list.contains(&dep_name),
            };
            if !ok {
                let allowed = match allowed {
                    Allowed::Only([]) => "no internal crates".to_owned(),
                    Allowed::Only(list) => list.join(", "),
                    Allowed::Any => "anything".to_owned(),
                };
                violations.push(Violation::Forbidden {
                    from: name.to_owned(),
                    to: dep_name.to_owned(),
                    kind,
                    reason,
                    allowed,
                });
            }
        }
    }
    Ok(violations)
}

/// Entry point for `cargo xtask check-deps`.
pub fn run() -> Result<()> {
    let meta = crate::util::metadata()?;
    let count = meta["packages"].as_array().map_or(0, Vec::len);
    let violations = check(&meta)?;
    if violations.is_empty() {
        println!("check-deps: OK — {count} workspace crates follow the §8.8 dependency rules.");
        return Ok(());
    }
    eprintln!(
        "check-deps: {} violation(s) of the §8.8 dependency rules:",
        violations.len()
    );
    for v in &violations {
        eprintln!("  - {v}");
    }
    eprintln!(
        "Fix: move the shared type/trait into sd-model or sd-core (interfaces), or record an ADR \
         and update xtask/src/deps.rs if the rule itself must change."
    );
    bail!("check-deps failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pkg(name: &str, deps: &[(&str, Option<&str>)]) -> Value {
        let deps: Vec<Value> = deps
            .iter()
            .map(|(d, kind)| json!({ "name": d, "kind": kind, "path": format!("/ws/crates/{d}") }))
            .collect();
        json!({ "name": name, "dependencies": deps })
    }

    fn meta(pkgs: Vec<Value>) -> Value {
        json!({ "packages": pkgs })
    }

    #[test]
    fn nfr_13_clean_workspace_passes() {
        let m = meta(vec![
            pkg("sd-model", &[("serde", None)]),
            pkg("sd-core", &[("sd-model", None)]),
            pkg("sd-engine", &[("sd-model", None), ("sd-core", None)]),
            pkg(
                "sd-audio",
                &[
                    ("sd-model", None),
                    ("sd-core", None),
                    ("sd-plugin-api", None),
                ],
            ),
            pkg("sd-plugin-api", &[("sd-model", None)]),
            pkg("sd-ui", &[("sd-core", None), ("sd-model", None)]),
            pkg(
                "sd-app",
                &[("sd-audio", None), ("sd-engine", None), ("sd-ui", None)],
            ),
        ]);
        assert_eq!(check(&m).unwrap(), vec![]);
    }

    #[test]
    fn nfr_13_model_must_not_depend_on_internal_crates() {
        let m = meta(vec![
            pkg("sd-model", &[("sd-core", None)]),
            pkg("sd-core", &[]),
        ]);
        let v = check(&m).unwrap();
        assert_eq!(v.len(), 1);
        assert!(
            matches!(&v[0], Violation::Forbidden { from, to, .. } if from == "sd-model" && to == "sd-core")
        );
        assert!(v[0].to_string().contains("no internal crates"));
    }

    #[test]
    fn nfr_13_backends_must_not_depend_on_each_other() {
        let m = meta(vec![
            pkg("sd-audio", &[("sd-video", None)]),
            pkg("sd-video", &[("sd-docs", Some("dev"))]),
            pkg("sd-docs", &[]),
        ]);
        let v = check(&m).unwrap();
        assert_eq!(v.len(), 2);
        assert!(
            v.iter()
                .any(|x| x.to_string().starts_with("sd-audio -> sd-video (normal"))
        );
        assert!(
            v.iter()
                .any(|x| x.to_string().starts_with("sd-video -> sd-docs (dev"))
        );
    }

    #[test]
    fn nfr_13_engine_and_ui_and_storage_are_restricted() {
        let m = meta(vec![
            pkg("sd-engine", &[("sd-audio", None)]),
            pkg("sd-ui", &[("sd-storage", None)]),
            pkg("sd-storage", &[("sd-engine", Some("build"))]),
            pkg("sd-audio", &[]),
        ]);
        let v = check(&m).unwrap();
        let s: Vec<String> = v.iter().map(ToString::to_string).collect();
        assert_eq!(v.len(), 3, "{s:#?}");
        assert!(s.iter().any(|x| x.starts_with("sd-engine -> sd-audio")));
        assert!(s.iter().any(|x| x.starts_with("sd-ui -> sd-storage")));
        assert!(
            s.iter()
                .any(|x| x.starts_with("sd-storage -> sd-engine (build"))
        );
    }

    #[test]
    fn nfr_13_composition_roots_may_depend_on_everything() {
        let m = meta(vec![
            pkg(
                "sd-cli",
                &[
                    ("sd-storage", None),
                    ("sd-engine", None),
                    ("sd-audio", None),
                ],
            ),
            pkg("sd-storage", &[]),
            pkg("sd-engine", &[]),
            pkg("sd-audio", &[]),
        ]);
        assert!(check(&m).unwrap().is_empty());
    }

    #[test]
    fn nfr_13_external_deps_are_ignored_and_unknown_crates_flagged() {
        let m = meta(vec![
            pkg("sd-core", &[("tokio", None)]),
            pkg("sd-new-thing", &[]),
        ]);
        let v = check(&m).unwrap();
        assert_eq!(
            v,
            vec![Violation::NoRule {
                krate: "sd-new-thing".into()
            }]
        );
    }

    #[test]
    fn nfr_13_duplicate_kinds_reported_once() {
        let m = meta(vec![
            pkg("sd-model", &[("sd-core", None), ("sd-core", None)]),
            pkg("sd-core", &[]),
        ]);
        assert_eq!(check(&m).unwrap().len(), 1);
    }

    #[test]
    fn malformed_metadata_is_an_error() {
        assert!(check(&json!({})).is_err());
    }
}

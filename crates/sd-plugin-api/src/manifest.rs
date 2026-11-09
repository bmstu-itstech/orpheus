//! `plugin.toml` — the plugin manifest (§15.3, Appendix B.1).
//!
//! ```toml
//! [plugin]
//! id          = "org.example.obs-control"   # reverse DNS, required
//! name        = "OBS Control"               # required
//! version     = "0.3.1"                     # SemVer, required
//! api_version = "1.0"                       # "major.minor", required (PLG-20)
//! kind        = "process"                   # script | process | data, required
//! license     = "MIT"                       # SPDX expression, required
//! authors     = ["Name <mail@example.org>"] # optional
//! description = "…"                         # optional
//! homepage    = "https://…"                 # optional
//! platforms   = ["macos-aarch64"]           # optional: restrict to these platforms
//!
//! # script plugins: entry = "main.luau" (inside [plugin])
//! # process plugins: one entry per platform; a value is a path relative to the plugin folder
//! # or an array `[program, args…]` (e.g. `["python3", "plugin.py"]`); key `any` is a fallback.
//! [plugin.entry]
//! macos-aarch64 = "bin/macos-aarch64/obs-control"
//!
//! [capabilities]                            # required (may be empty)
//! "net.tcp"         = ["127.0.0.1:4455"]
//! "runtime.control" = true
//!
//! [contributes]                             # optional
//! cue_kinds = [{ id = "obs.scene", title = "OBS: scene", schema = "schemas/obs-scene.json" }]
//! panels    = [{ id = "obs.panel", title = "OBS", ui = "ui/panel.json" }]
//!
//! [settings]                                # optional
//! schema = "schemas/settings.json"
//!
//! [dependencies]                            # optional: plugin id → SemVer requirement
//! "org.example.base" = "^1.2"
//! ```

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::capability::{Capability, CapabilitySet, Scope};
use crate::{API_VERSION_MAJOR, API_VERSION_MINOR};

/// Maximum accepted size of a `plugin.toml` file in bytes.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;

/// Platform keys accepted in `[plugin.entry]` and `platforms`.
pub const PLATFORMS: [&str; 7] = [
    "windows-x86_64",
    "windows-aarch64",
    "macos-aarch64",
    "macos-x86_64",
    "linux-x86_64",
    "linux-aarch64",
    "any",
];

/// The platform key of the running host, e.g. `"macos-aarch64"`.
pub fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// §15.2 plugin types (`native` is not supported in v1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    /// Luau script inside the app process, sandboxed (PLG-02).
    Script,
    /// External executable speaking JSON-RPC over stdio.
    Process,
    /// Data only: theme, translation, presets (P1).
    Data,
}

/// A command line for a process plugin: a path relative to the plugin folder, or
/// `[program, args…]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum CommandLine {
    Path(String),
    Argv(Vec<String>),
}

impl CommandLine {
    /// `(program, args)`; `None` for an empty argv.
    pub fn split(&self) -> Option<(&str, &[String])> {
        match self {
            Self::Path(p) => Some((p.as_str(), &[])),
            Self::Argv(v) => v.split_first().map(|(p, a)| (p.as_str(), a)),
        }
    }
}

/// `entry`: a single script path or a per-platform table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Entry {
    /// `entry = "main.luau"`.
    Path(String),
    /// `[plugin.entry]` table: platform key → command line.
    PerPlatform(BTreeMap<String, CommandLine>),
}

impl Entry {
    /// Command line for `platform`, falling back to the `any` key.
    pub fn for_platform(&self, platform: &str) -> Option<CommandLine> {
        match self {
            Self::Path(p) => Some(CommandLine::Path(p.clone())),
            Self::PerPlatform(m) => m.get(platform).or_else(|| m.get("any")).cloned(),
        }
    }
}

/// `[plugin]` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: String,
    pub kind: PluginKind,
    /// Required for `script` and `process`; ignored for `data`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Entry>,
    pub license: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<String>>,
}

/// A contributed cue kind (PLG-23).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CueKindContribution {
    pub id: String,
    pub title: String,
    /// Path (relative to the plugin folder) of the JSON Schema of the cue's `params`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
}

/// A contributed declarative panel (PLG-22).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PanelContribution {
    pub id: String,
    pub title: String,
    /// Path of the panel layout JSON ([`crate::ui::UiPanel`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<String>,
}

/// A contributed trigger kind or action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaContribution {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
}

/// A contributed importer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImporterContribution {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub extensions: Vec<String>,
}

/// `[contributes]`. If a list is non-empty, runtime registrations of that type must use one of
/// the declared ids (the host never trusts undeclared registrations, PLG-21).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Contributes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cue_kinds: Vec<CueKindContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<PanelContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<SchemaContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SchemaContribution>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub importers: Vec<ImporterContribution>,
}

impl Contributes {
    fn ids(&self) -> impl Iterator<Item = &str> {
        self.cue_kinds
            .iter()
            .map(|c| c.id.as_str())
            .chain(self.panels.iter().map(|c| c.id.as_str()))
            .chain(self.triggers.iter().map(|c| c.id.as_str()))
            .chain(self.actions.iter().map(|c| c.id.as_str()))
            .chain(self.importers.iter().map(|c| c.id.as_str()))
    }
}

/// `[settings]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SettingsDecl {
    /// Path of the JSON Schema used to generate the settings form (PLG-15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
}

/// A parsed and validated `plugin.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Manifest {
    pub plugin: PluginInfo,
    /// Requested capabilities (`false` values are dropped).
    pub capabilities: BTreeMap<String, Scope>,
    #[serde(default)]
    pub contributes: Contributes,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<SettingsDecl>,
    /// Plugin id → SemVer requirement.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
}

/// One validation problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Dotted field path, e.g. `plugin.id`.
    pub field: String,
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// Manifest could not be accepted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("plugin.toml is too large ({0} bytes)")]
    TooLarge(usize),
    #[error("plugin.toml is not valid TOML: {0}")]
    Syntax(String),
    #[error("plugin.toml is invalid: {}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Invalid(Vec<Issue>),
}

/// PLG-20 compatibility verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiCompat {
    Compatible,
    /// Previous major, still supported for one cycle; the UI shows a deprecation warning.
    Deprecated(String),
    /// Cannot be loaded; the reason is shown to the user (state `Incompatible`).
    Incompatible(String),
}

/// Previous API major still accepted (PLG-20, P1). `None` while there is no previous major.
pub const SUPPORTED_PREVIOUS_MAJOR: Option<u32> = None;

/// Parses `"major.minor"`.
pub fn parse_api_version(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once('.')?;
    let ok = |p: &str| !p.is_empty() && p.len() <= 5 && p.bytes().all(|c| c.is_ascii_digit());
    if !ok(a) || !ok(b) {
        return None;
    }
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Compatibility of a plugin's `api_version` with this host (PLG-20).
pub fn api_compat(api_version: &str) -> ApiCompat {
    let Some((major, minor)) = parse_api_version(api_version) else {
        return ApiCompat::Incompatible(format!("malformed api_version `{api_version}`"));
    };
    if major == API_VERSION_MAJOR {
        // A plugin built against an older (or equal) minor works with this host.
        #[allow(clippy::absurd_extreme_comparisons)]
        let supported = minor <= API_VERSION_MINOR;
        if supported {
            ApiCompat::Compatible
        } else {
            ApiCompat::Incompatible(format!(
                "plugin needs API {api_version}, this Orpheus provides {API_VERSION_MAJOR}.{API_VERSION_MINOR}; update Orpheus"
            ))
        }
    } else if Some(major) == SUPPORTED_PREVIOUS_MAJOR {
        ApiCompat::Deprecated(format!(
            "plugin uses deprecated API {api_version}; ask the author for an update"
        ))
    } else if major > API_VERSION_MAJOR {
        ApiCompat::Incompatible(format!(
            "plugin needs API {api_version}, this Orpheus provides {API_VERSION_MAJOR}.{API_VERSION_MINOR}; update Orpheus"
        ))
    } else {
        ApiCompat::Incompatible(format!(
            "plugin uses obsolete API {api_version}; this Orpheus supports {API_VERSION_MAJOR}.x"
        ))
    }
}

/// Reverse-DNS id check: at least two dot-separated labels of `[a-z0-9-_]`, each starting with
/// a letter or digit, total length ≤ 128.
pub fn is_valid_plugin_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 128 {
        return false;
    }
    let labels: Vec<&str> = id.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.bytes().next().is_some_and(|c| c.is_ascii_alphanumeric())
                && l.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
        })
}

/// Contribution id check (`demo.say`, `obs.scene`): like a plugin id but ≥ 1 dot is not required
/// for panels; we still require a namespace dot for every contribution to avoid clashing with
/// built-in ids (`audio`, `wait`…).
pub fn is_valid_contribution_id(id: &str) -> bool {
    is_valid_plugin_id(id)
}

/// A relative path inside the plugin folder: no absolute paths, no `..`, no drive letters.
pub fn is_safe_relative_path(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 512
        && !p.starts_with('/')
        && !p.starts_with('\\')
        && !p.contains(':')
        && !p.contains('\0')
        && p.split(['/', '\\']).all(|c| c != "..")
}

impl Manifest {
    /// Parse and validate a `plugin.toml`.
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err(ManifestError::TooLarge(text.len()));
        }
        let mut m: Manifest =
            toml::from_str(text).map_err(|e| ManifestError::Syntax(e.to_string()))?;
        m.capabilities.retain(|_, s| *s != Scope::All(false));
        let issues = m.validate();
        if issues.is_empty() {
            Ok(m)
        } else {
            Err(ManifestError::Invalid(issues))
        }
    }

    /// Plugin id.
    pub fn id(&self) -> &str {
        &self.plugin.id
    }

    /// Parsed version (validated by [`Manifest::parse`]).
    pub fn version(&self) -> semver::Version {
        semver::Version::parse(&self.plugin.version).unwrap_or(semver::Version::new(0, 0, 0))
    }

    /// Requested capabilities as a typed set (unknown names were rejected by validation).
    pub fn requested_capabilities(&self) -> CapabilitySet {
        CapabilitySet::from_entries(
            self.capabilities
                .iter()
                .filter_map(|(k, v)| k.parse::<Capability>().ok().map(|c| (c, v.clone()))),
        )
    }

    /// PLG-20 and `platforms` check.
    pub fn compatibility(&self) -> ApiCompat {
        let api = api_compat(&self.plugin.api_version);
        if matches!(api, ApiCompat::Incompatible(_)) {
            return api;
        }
        if let Some(ps) = &self.plugin.platforms {
            let cur = current_platform();
            if !ps.iter().any(|p| p == &cur || p == "any") {
                return ApiCompat::Incompatible(format!(
                    "plugin supports {} only; this computer is {cur}",
                    ps.join(", ")
                ));
            }
        }
        if self.plugin.kind == PluginKind::Process
            && self
                .plugin
                .entry
                .as_ref()
                .and_then(|e| e.for_platform(&current_platform()))
                .is_none()
        {
            return ApiCompat::Incompatible(format!(
                "plugin has no executable for {}",
                current_platform()
            ));
        }
        api
    }

    /// All validation issues (empty = valid).
    pub fn validate(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        let mut bad = |field: &str, message: String| {
            out.push(Issue {
                field: field.to_owned(),
                message,
            })
        };
        let p = &self.plugin;
        if !is_valid_plugin_id(&p.id) {
            bad(
                "plugin.id",
                format!(
                    "`{}` is not a reverse-DNS id (e.g. `org.example.my-plugin`)",
                    p.id
                ),
            );
        }
        if p.name.trim().is_empty() || p.name.len() > 128 {
            bad("plugin.name", "must be 1..128 characters".into());
        }
        if let Err(e) = semver::Version::parse(&p.version) {
            bad(
                "plugin.version",
                format!("`{}` is not SemVer: {e}", p.version),
            );
        }
        if parse_api_version(&p.api_version).is_none() {
            bad(
                "plugin.api_version",
                format!("`{}` must look like `1.0`", p.api_version),
            );
        }
        if p.license.trim().is_empty() {
            bad("plugin.license", "is required (SPDX expression)".into());
        }
        if let Some(ps) = &p.platforms {
            for x in ps {
                if !PLATFORMS.contains(&x.as_str()) {
                    bad("plugin.platforms", format!("unknown platform `{x}`"));
                }
            }
        }
        match (p.kind, &p.entry) {
            (PluginKind::Script, Some(Entry::Path(path))) => {
                if !is_safe_relative_path(path) {
                    bad("plugin.entry", format!("unsafe path `{path}`"));
                }
            }
            (PluginKind::Script, _) => bad(
                "plugin.entry",
                "script plugins need `entry = \"main.luau\"`".into(),
            ),
            (PluginKind::Process, Some(Entry::PerPlatform(map))) => {
                if map.is_empty() {
                    bad("plugin.entry", "needs at least one platform".into());
                }
                for (k, cl) in map {
                    if !PLATFORMS.contains(&k.as_str()) {
                        bad("plugin.entry", format!("unknown platform `{k}`"));
                    }
                    match cl.split() {
                        None => bad("plugin.entry", format!("empty command for `{k}`")),
                        Some((prog, args)) => {
                            let prog_is_path = prog.contains('/') || prog.contains('\\');
                            if matches!(cl, CommandLine::Path(_)) || prog_is_path {
                                if !is_safe_relative_path(prog) {
                                    bad("plugin.entry", format!("unsafe path `{prog}`"));
                                }
                            } else if prog.is_empty() {
                                bad("plugin.entry", format!("empty program for `{k}`"));
                            }
                            if args.iter().any(|a| a.contains('\0')) {
                                bad("plugin.entry", "NUL in arguments".into());
                            }
                        }
                    }
                }
            }
            (PluginKind::Process, _) => bad(
                "plugin.entry",
                "process plugins need a `[plugin.entry]` table with one executable per platform"
                    .into(),
            ),
            (PluginKind::Data, _) => {}
        }
        for (k, v) in &self.capabilities {
            match k.parse::<Capability>() {
                Err(_) => bad("capabilities", format!("unknown capability `{k}`")),
                Ok(c) => {
                    if let Scope::List(items) = v {
                        if !c.is_scopable() {
                            bad("capabilities", format!("`{k}` takes `true`, not a list"));
                        }
                        if items.is_empty() || items.iter().any(|i| i.is_empty()) {
                            bad("capabilities", format!("`{k}` has an empty scope entry"));
                        }
                    }
                }
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in self.contributes.ids() {
            if !is_valid_contribution_id(id) {
                bad(
                    "contributes",
                    format!("`{id}` must be namespaced, e.g. `demo.say`"),
                );
            }
            if !seen.insert(id) {
                bad("contributes", format!("duplicate id `{id}`"));
            }
        }
        let paths = self
            .contributes
            .cue_kinds
            .iter()
            .filter_map(|c| c.schema.as_deref())
            .chain(
                self.contributes
                    .panels
                    .iter()
                    .filter_map(|c| c.ui.as_deref()),
            )
            .chain(
                self.contributes
                    .triggers
                    .iter()
                    .chain(&self.contributes.actions)
                    .filter_map(|c| c.schema.as_deref()),
            )
            .chain(self.settings.iter().filter_map(|s| s.schema.as_deref()));
        for path in paths {
            if !is_safe_relative_path(path) {
                bad("contributes", format!("unsafe path `{path}`"));
            }
        }
        if !self.contributes.panels.is_empty()
            && !self.capabilities.contains_key(Capability::UiPanel.as_str())
        {
            bad(
                "contributes.panels",
                "panels require the `ui.panel` capability".into(),
            );
        }
        for (dep, req) in &self.dependencies {
            if !is_valid_plugin_id(dep) {
                bad("dependencies", format!("`{dep}` is not a plugin id"));
            }
            if semver::VersionReq::parse(req).is_err() {
                bad(
                    "dependencies",
                    format!("`{req}` is not a SemVer requirement"),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// Appendix B.1 verbatim.
    pub(crate) const B1: &str = r#"
[plugin]
id          = "org.example.obs-control"
name        = "OBS Control"
version     = "0.3.1"
api_version = "1.0"
kind        = "process"                 # script | process | data
license     = "MIT"
authors     = ["Имя <mail@example.org>"]
description = "Переключение сцен OBS из cue"

[plugin.entry]
windows-x86_64 = "bin/windows-x86_64/obs-control.exe"
macos-aarch64  = "bin/macos-aarch64/obs-control"
macos-x86_64   = "bin/macos-x86_64/obs-control"
linux-x86_64   = "bin/linux-x86_64/obs-control"

[capabilities]
"net.tcp"         = ["127.0.0.1:4455"]
"runtime.control" = true
"ui.panel"        = true

[contributes]
cue_kinds = [{ id = "obs.scene", title = "OBS: сменить сцену", schema = "schemas/obs-scene.json" }]
panels    = [{ id = "obs.panel", title = "OBS", ui = "ui/panel.json" }]

[settings]
schema = "schemas/settings.json"
"#;

    #[test]
    fn appendix_b1_parses() {
        let m = Manifest::parse(B1).unwrap();
        assert_eq!(m.id(), "org.example.obs-control");
        assert_eq!(m.plugin.kind, PluginKind::Process);
        assert_eq!(m.version(), semver::Version::new(0, 3, 1));
        let caps = m.requested_capabilities();
        assert!(caps.allows_target(Capability::NetTcp, "127.0.0.1:4455"));
        assert!(caps.allows(Capability::RuntimeControl));
        assert!(!caps.allows(Capability::ProjectWrite));
        assert_eq!(m.contributes.cue_kinds[0].id, "obs.scene");
        assert_eq!(
            m.plugin
                .entry
                .as_ref()
                .unwrap()
                .for_platform("linux-x86_64"),
            Some(CommandLine::Path("bin/linux-x86_64/obs-control".into()))
        );
    }

    fn with(replace: &str, by: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(&B1.replace(replace, by))
    }

    fn issues(r: Result<Manifest, ManifestError>) -> String {
        match r {
            Err(e) => e.to_string(),
            Ok(_) => String::new(),
        }
    }

    #[test]
    fn rejects_bad_fields() {
        assert!(issues(with("org.example.obs-control", "obs")).contains("plugin.id"));
        assert!(issues(with("org.example.obs-control", "Org.Example.X")).contains("plugin.id"));
        assert!(issues(with("\"0.3.1\"", "\"0.3\"")).contains("plugin.version"));
        assert!(
            issues(with("api_version = \"1.0\"", "api_version = \"1\"")).contains("api_version")
        );
        assert!(
            issues(with("\"runtime.control\" = true", "\"os.exec\" = true"))
                .contains("unknown capability")
        );
        assert!(issues(with("\"ui.panel\"        = true", "\"midi\" = true")).contains("ui.panel"));
        assert!(issues(with("schemas/obs-scene.json", "../../etc/passwd")).contains("unsafe path"));
        assert!(
            issues(with(
                "\"runtime.control\" = true",
                "\"runtime.control\" = [\"x\"]"
            ))
            .contains("takes `true`")
        );
        assert!(matches!(
            with("license     = \"MIT\"", ""),
            Err(ManifestError::Syntax(_))
        ));
        assert!(matches!(
            Manifest::parse("not toml ["),
            Err(ManifestError::Syntax(_))
        ));
    }

    #[test]
    fn script_entry_rules() {
        let s = r#"
[plugin]
id = "org.example.hello"
name = "Hello"
version = "1.0.0"
api_version = "1.0"
kind = "script"
license = "MIT"
entry = "main.luau"
[capabilities]
"#;
        let m = Manifest::parse(s).unwrap();
        assert_eq!(m.compatibility(), ApiCompat::Compatible);
        assert!(Manifest::parse(&s.replace("main.luau", "/abs.luau")).is_err());
        assert!(Manifest::parse(&s.replace("entry = \"main.luau\"", "")).is_err());
        // `capabilities` is required
        assert!(Manifest::parse(&s.replace("[capabilities]", "")).is_err());
    }

    #[test]
    fn plg_20_api_compat() {
        assert_eq!(api_compat("1.0"), ApiCompat::Compatible);
        assert!(matches!(api_compat("1.1"), ApiCompat::Incompatible(_)));
        assert!(matches!(api_compat("2.0"), ApiCompat::Incompatible(_)));
        assert!(matches!(api_compat("0.9"), ApiCompat::Incompatible(_)));
        assert!(matches!(api_compat("x.y"), ApiCompat::Incompatible(_)));
        let m = with("api_version = \"1.0\"", "api_version = \"3.0\"").unwrap();
        assert!(matches!(m.compatibility(), ApiCompat::Incompatible(_)));
    }

    #[test]
    fn platforms_restrict() {
        let m = with(
            "description",
            "platforms = [\"windows-aarch64\"]\ndescription",
        )
        .unwrap();
        if current_platform() != "windows-aarch64" {
            assert!(matches!(m.compatibility(), ApiCompat::Incompatible(_)));
        }
    }

    #[test]
    fn ids() {
        assert!(is_valid_plugin_id("org.example.obs-control"));
        assert!(is_valid_plugin_id("demo.say"));
        assert!(!is_valid_plugin_id("demo"));
        assert!(!is_valid_plugin_id("demo..x"));
        assert!(!is_valid_plugin_id(".demo.x"));
        assert!(!is_valid_plugin_id("demo.-x"));
        assert!(!is_valid_plugin_id("demo.X"));
    }

    #[test]
    fn dependencies_checked() {
        let m = with(
            "[settings]",
            "[dependencies]\n\"org.example.base\" = \"^1.2\"\n[settings]",
        );
        assert!(m.is_ok());
        let m = with(
            "[settings]",
            "[dependencies]\n\"org.example.base\" = \"one\"\n[settings]",
        );
        assert!(issues(m).contains("dependencies"));
    }
}

//! Capabilities (§15.4): **everything that is not explicitly allowed is denied**.
//!
//! A manifest *requests* capabilities, optionally with a scope:
//!
//! ```toml
//! [capabilities]
//! "net.tcp"         = ["127.0.0.1:4455"]   # scoped: only this host:port
//! "fs.read"         = ["media/"]           # scoped: only below these directories
//! "runtime.control" = true                 # unscoped
//! ```
//!
//! The project stores which capability **names** the user approved (`PluginRef.granted`,
//! PLG-01). The effective set of a running plugin is *requested ∩ granted*; granting a name
//! grants exactly the scope the manifest requested, never more.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One permission from the §15.4 table.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum Capability {
    /// UDP sockets to the listed `host:port` entries.
    #[serde(rename = "net.udp")]
    NetUdp,
    /// TCP sockets to the listed `host:port` entries.
    #[serde(rename = "net.tcp")]
    NetTcp,
    /// HTTP requests to the listed hosts.
    #[serde(rename = "net.http")]
    NetHttp,
    /// Read access to the listed directories.
    #[serde(rename = "fs.read")]
    FsRead,
    /// Write access to the listed directories.
    #[serde(rename = "fs.write")]
    FsWrite,
    /// Starting the listed programs.
    #[serde(rename = "process.spawn")]
    ProcessSpawn,
    /// MIDI ports.
    #[serde(rename = "midi")]
    Midi,
    /// Reading the project document and runtime state (`query`, most `subscribe` topics).
    #[serde(rename = "project.read")]
    ProjectRead,
    /// Sending **Edit** commands (ARC-11).
    #[serde(rename = "project.write")]
    ProjectWrite,
    /// Sending **Runtime** commands: GO, Stop, Next slide… (ARC-11).
    #[serde(rename = "runtime.control")]
    RuntimeControl,
    /// Audio levels / spectrum telemetry.
    #[serde(rename = "audio.tap")]
    AudioTap,
    /// Showing declarative panels in the UI (PLG-22).
    #[serde(rename = "ui.panel")]
    UiPanel,
    /// Timers (`sd.timer.after`, `timer`).
    #[serde(rename = "timer")]
    Timer,
}

impl Capability {
    /// Every capability, in table order.
    pub const ALL: [Capability; 13] = [
        Self::NetUdp,
        Self::NetTcp,
        Self::NetHttp,
        Self::FsRead,
        Self::FsWrite,
        Self::ProcessSpawn,
        Self::Midi,
        Self::ProjectRead,
        Self::ProjectWrite,
        Self::RuntimeControl,
        Self::AudioTap,
        Self::UiPanel,
        Self::Timer,
    ];

    /// The manifest / wire name, e.g. `"net.tcp"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NetUdp => "net.udp",
            Self::NetTcp => "net.tcp",
            Self::NetHttp => "net.http",
            Self::FsRead => "fs.read",
            Self::FsWrite => "fs.write",
            Self::ProcessSpawn => "process.spawn",
            Self::Midi => "midi",
            Self::ProjectRead => "project.read",
            Self::ProjectWrite => "project.write",
            Self::RuntimeControl => "runtime.control",
            Self::AudioTap => "audio.tap",
            Self::UiPanel => "ui.panel",
            Self::Timer => "timer",
        }
    }

    /// Whether the capability is meaningful with a list of targets (`host:port`, paths,
    /// program names). Scoped capabilities given as `true` mean "no restriction" and the UI
    /// should present them as broad.
    pub fn is_scopable(self) -> bool {
        matches!(
            self,
            Self::NetUdp
                | Self::NetTcp
                | Self::NetHttp
                | Self::FsRead
                | Self::FsWrite
                | Self::ProcessSpawn
                | Self::Midi
        )
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Unknown capability name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown capability `{0}`")]
pub struct UnknownCapability(pub String);

impl FromStr for Capability {
    type Err = UnknownCapability;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| UnknownCapability(s.to_owned()))
    }
}

/// Scope of a capability: unrestricted, or a whitelist of targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Scope {
    /// `true` in the manifest. (`false` entries are dropped while parsing.)
    All(bool),
    /// A whitelist: `host:port`, directory prefixes or program names.
    List(Vec<String>),
}

impl Scope {
    /// Does this scope allow `target`? Matching rules per capability:
    ///
    /// * network: `host:port`, either side may be `*` (`"127.0.0.1:*"`, `"*:4455"`);
    ///   for `net.http` a bare host also matches any port;
    /// * filesystem: the target path must be the entry or lie below it (component-wise, `..`
    ///   in the target is always rejected);
    /// * others: exact string match.
    pub fn allows(&self, cap: Capability, target: &str) -> bool {
        match self {
            Self::All(b) => *b,
            Self::List(items) => items.iter().any(|item| match cap {
                Capability::NetUdp | Capability::NetTcp | Capability::NetHttp => {
                    net_matches(item, target, cap == Capability::NetHttp)
                }
                Capability::FsRead | Capability::FsWrite => path_matches(item, target),
                _ => item == target,
            }),
        }
    }
}

fn split_host_port(s: &str) -> (&str, Option<&str>) {
    // `[::1]:80` style IPv6
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((h, p)) = rest.split_once(']') {
            return (h, p.strip_prefix(':'));
        }
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, Some(p)),
        _ => (s, None),
    }
}

fn net_matches(pattern: &str, target: &str, bare_host_any_port: bool) -> bool {
    let (ph, pp) = split_host_port(pattern);
    let (th, tp) = split_host_port(target);
    let host_ok = ph == "*" || ph.eq_ignore_ascii_case(th);
    let port_ok = match (pp, tp) {
        (Some("*"), _) => true,
        (Some(p), Some(t)) => p == t,
        (Some(_), None) => false,
        (None, _) => bare_host_any_port,
    };
    host_ok && port_ok
}

fn components(p: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    for c in p.split(['/', '\\']) {
        match c {
            "" | "." => {}
            ".." => return None,
            other => out.push(other),
        }
    }
    Some(out)
}

fn path_matches(pattern: &str, target: &str) -> bool {
    let (Some(p), Some(t)) = (components(pattern), components(target)) else {
        return false;
    };
    let absolute_mismatch = pattern.starts_with('/') != target.starts_with('/');
    !absolute_mismatch && t.len() >= p.len() && t.iter().zip(&p).all(|(a, b)| a == b)
}

/// A set of capabilities with scopes. The default (empty) set denies everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct CapabilitySet {
    entries: BTreeMap<Capability, Scope>,
}

impl CapabilitySet {
    /// The empty, deny-everything set.
    pub fn none() -> Self {
        Self::default()
    }

    /// Builds a set from `(capability, scope)` pairs. `Scope::All(false)` entries are ignored.
    pub fn from_entries(entries: impl IntoIterator<Item = (Capability, Scope)>) -> Self {
        let mut s = Self::default();
        for (c, scope) in entries {
            s.insert(c, scope);
        }
        s
    }

    /// Adds / replaces a capability. `Scope::All(false)` removes it.
    pub fn insert(&mut self, cap: Capability, scope: Scope) {
        if scope == Scope::All(false) {
            self.entries.remove(&cap);
        } else {
            self.entries.insert(cap, scope);
        }
    }

    /// Whether the capability is present at all (any scope).
    pub fn allows(&self, cap: Capability) -> bool {
        self.entries.contains_key(&cap)
    }

    /// Whether the capability is present and its scope covers `target`.
    pub fn allows_target(&self, cap: Capability, target: &str) -> bool {
        self.entries
            .get(&cap)
            .is_some_and(|scope| scope.allows(cap, target))
    }

    /// Scope of a capability, if present.
    pub fn scope(&self, cap: Capability) -> Option<&Scope> {
        self.entries.get(&cap)
    }

    /// Capabilities in the set.
    pub fn capabilities(&self) -> impl Iterator<Item = Capability> + '_ {
        self.entries.keys().copied()
    }

    /// Names, e.g. for the `granted` list of `initialize`.
    pub fn names(&self) -> Vec<String> {
        self.entries.keys().map(|c| c.as_str().to_owned()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// PLG-01: effective set = `self` (requested) restricted to the `granted` names.
    /// Returns the effective set and the requested capabilities that are **not** granted
    /// (non-empty ⇒ the plugin needs the user's approval before it may be activated).
    pub fn restrict_to_granted(&self, granted: &[String]) -> (CapabilitySet, Vec<Capability>) {
        let mut eff = CapabilitySet::none();
        let mut missing = Vec::new();
        for (cap, scope) in &self.entries {
            if granted.iter().any(|g| g == cap.as_str()) {
                eff.entries.insert(*cap, scope.clone());
            } else {
                missing.push(*cap);
            }
        }
        (eff, missing)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn deny_by_default() {
        let s = CapabilitySet::none();
        for c in Capability::ALL {
            assert!(!s.allows(c));
            assert!(!s.allows_target(c, "x"));
        }
    }

    #[test]
    fn names_roundtrip() {
        for c in Capability::ALL {
            assert_eq!(c.as_str().parse::<Capability>().unwrap(), c);
            let j = serde_json::to_string(&c).unwrap();
            assert_eq!(j, format!("\"{}\"", c.as_str()));
        }
        assert!("os.execute".parse::<Capability>().is_err());
    }

    #[test]
    fn net_scopes() {
        let s = CapabilitySet::from_entries([
            (
                Capability::NetTcp,
                Scope::List(vec!["127.0.0.1:4455".into()]),
            ),
            (Capability::NetUdp, Scope::List(vec!["*:9000".into()])),
            (
                Capability::NetHttp,
                Scope::List(vec!["api.example.org".into()]),
            ),
        ]);
        assert!(s.allows_target(Capability::NetTcp, "127.0.0.1:4455"));
        assert!(!s.allows_target(Capability::NetTcp, "127.0.0.1:4456"));
        assert!(!s.allows_target(Capability::NetTcp, "10.0.0.1:4455"));
        assert!(s.allows_target(Capability::NetUdp, "10.1.2.3:9000"));
        assert!(s.allows_target(Capability::NetHttp, "API.example.org:443"));
        assert!(!s.allows_target(Capability::NetHttp, "evil.org"));
    }

    #[test]
    fn fs_scopes_reject_traversal() {
        let s = CapabilitySet::from_entries([(
            Capability::FsRead,
            Scope::List(vec!["/shows/media".into()]),
        )]);
        assert!(s.allows_target(Capability::FsRead, "/shows/media/a.wav"));
        assert!(s.allows_target(Capability::FsRead, "/shows/media"));
        assert!(!s.allows_target(Capability::FsRead, "/shows/media/../secret"));
        assert!(!s.allows_target(Capability::FsRead, "/shows/mediax/a"));
        assert!(!s.allows_target(Capability::FsRead, "shows/media/a"));
        assert!(!s.allows_target(Capability::FsWrite, "/shows/media/a"));
    }

    #[test]
    fn plg_01_restrict_to_granted() {
        let req = CapabilitySet::from_entries([
            (Capability::RuntimeControl, Scope::All(true)),
            (
                Capability::NetTcp,
                Scope::List(vec!["127.0.0.1:4455".into()]),
            ),
            (Capability::Timer, Scope::All(false)),
        ]);
        assert_eq!(req.len(), 2);
        let (eff, missing) = req.restrict_to_granted(&["net.tcp".into(), "midi".into()]);
        assert_eq!(missing, vec![Capability::RuntimeControl]);
        assert!(eff.allows_target(Capability::NetTcp, "127.0.0.1:4455"));
        assert!(
            !eff.allows(Capability::Midi),
            "granting never adds unrequested caps"
        );
    }
}

//! Mapping resolution (CTL-40/41, TRG-04, DOC-30): `ControlSource` + context → command.
//!
//! Everything here is pure and synchronous; surfaces share one [`SharedMappings`] which the
//! application updates whenever the project's `mappings.json` or the focused panel changes.
//!
//! ## Key names (CTL-41)
//!
//! Keys are identified by **physical key names in Qt style**: the `Qt::Key` enumerator without
//! its `Key_` prefix, as produced by the UI from `QKeyEvent::key()` for the *unshifted*
//! physical key (layout independent where Qt allows it). Examples:
//!
//! | Name | Key |
//! |---|---|
//! | `A` … `Z`, `0` … `9` | letters / digits (latin, whatever the active layout) |
//! | `F1` … `F24` | function keys |
//! | `Space`, `Return`, `Enter` | space, main Enter (`Return`), keypad Enter (`Enter`) |
//! | `Escape`, `Tab`, `Backspace`, `Delete`, `Insert` | |
//! | `Left`, `Right`, `Up`, `Down`, `PageUp`, `PageDown`, `Home`, `End` | navigation |
//! | `Period`, `Comma`, `Minus`, `Equal`, `Slash`, `Semicolon` | punctuation |
//!
//! Modifiers: `Shift`, `Ctrl`, `Alt`, `Meta` (order does not matter). Matching is ASCII
//! case-insensitive and a few aliases are accepted by [`normalize_key`] (`Esc`, `.`, `,`, `→`…).

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use arc_swap::ArcSwap;
use serde::{Deserialize, Serialize};

use sd_model::entities::{ControlSource, Mapping, MappingContext, MidiMessageKind};
use sd_model::ids::MappingId;
use sd_model::{CommandPayload, Extra};

/// Canonical form of a key name (see the module docs).
pub fn normalize_key(name: &str) -> String {
    let t = name.trim();
    let alias = match t.to_ascii_lowercase().as_str() {
        "esc" => "Escape",
        "." => "Period",
        "," => "Comma",
        "-" => "Minus",
        "=" => "Equal",
        "/" => "Slash",
        ";" => "Semicolon",
        " " | "spacebar" => "Space",
        "pgdown" | "pagedn" | "next" => "PageDown",
        "pgup" | "prior" => "PageUp",
        "→" | "arrowright" => "Right",
        "←" | "arrowleft" => "Left",
        "↑" | "arrowup" => "Up",
        "↓" | "arrowdown" => "Down",
        "del" => "Delete",
        "ins" => "Insert",
        "back" => "Backspace",
        "control" | "ctl" => "Ctrl",
        "option" | "opt" => "Alt",
        "cmd" | "command" | "super" | "win" => "Meta",
        _ => "",
    };
    if !alias.is_empty() {
        return alias.to_owned();
    }
    let t = t.strip_prefix("Key_").unwrap_or(t);
    // Single letters upper-case, everything else as written by Qt (compared case-insensitively).
    if t.chars().count() == 1 {
        t.to_uppercase()
    } else {
        t.to_owned()
    }
}

fn norm_mods(mods: &[String]) -> Vec<String> {
    let mut v: Vec<String> = mods
        .iter()
        .map(|m| normalize_key(m).to_ascii_lowercase())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Does the mapping `pattern` match the concrete input `event`?
///
/// * keys: same physical key (case-insensitive, aliases normalised) and same modifier set;
/// * MIDI: same message type; `None` fields in the pattern are wildcards; `device` matches as a
///   case-insensitive substring of the event's device name;
/// * OSC / HTTP: exact address / path.
pub fn source_matches(pattern: &ControlSource, event: &ControlSource) -> bool {
    use ControlSource as S;
    match (pattern, event) {
        (
            S::Key {
                key: a,
                modifiers: ma,
            },
            S::Key {
                key: b,
                modifiers: mb,
            },
        ) => {
            normalize_key(a).eq_ignore_ascii_case(&normalize_key(b))
                && norm_mods(ma) == norm_mods(mb)
        }
        (
            S::Midi {
                msg: m1,
                channel: c1,
                note: n1,
                controller: k1,
                program: p1,
                device: d1,
            },
            S::Midi {
                msg: m2,
                channel: c2,
                note: n2,
                controller: k2,
                program: p2,
                device: d2,
            },
        ) => {
            fn opt<T: PartialEq>(p: &Option<T>, e: &Option<T>) -> bool {
                p.as_ref().is_none_or(|p| e.as_ref() == Some(p))
            }
            let dev = match (d1, d2) {
                (None, _) => true,
                (Some(p), Some(e)) => e.to_lowercase().contains(&p.to_lowercase()),
                (Some(_), None) => false,
            };
            m1 == m2 && opt(c1, c2) && opt(n1, n2) && opt(k1, k2) && opt(p1, p2) && dev
        }
        (S::Osc { address: a }, S::Osc { address: b }) => a == b,
        (S::Http { path: a }, S::Http { path: b }) => {
            a.trim_end_matches('/') == b.trim_end_matches('/')
        }
        _ => false,
    }
}

/// Could a single input match both patterns? Used for conflict detection (CTL-40).
pub fn sources_overlap(a: &ControlSource, b: &ControlSource) -> bool {
    use ControlSource as S;
    match (a, b) {
        (
            S::Midi {
                msg: m1,
                channel: c1,
                note: n1,
                controller: k1,
                program: p1,
                device: d1,
            },
            S::Midi {
                msg: m2,
                channel: c2,
                note: n2,
                controller: k2,
                program: p2,
                device: d2,
            },
        ) => {
            fn ov<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
                match (a, b) {
                    (Some(x), Some(y)) => x == y,
                    _ => true,
                }
            }
            let dev = match (d1, d2) {
                (Some(x), Some(y)) => {
                    let (x, y) = (x.to_lowercase(), y.to_lowercase());
                    x.contains(&y) || y.contains(&x)
                }
                _ => true,
            };
            m1 == m2 && ov(c1, c2) && ov(n1, n2) && ov(k1, k2) && ov(p1, p2) && dev
        }
        _ => source_matches(a, b),
    }
}

/// Two mappings that fire on the same input in the same context.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Conflict {
    pub context: MappingContext,
    pub first: MappingId,
    pub second: MappingId,
}

/// Lists conflicting pairs (same — or overlapping — source in the same context).
pub fn find_conflicts(mappings: &[Mapping]) -> Vec<Conflict> {
    let mut out = Vec::new();
    for (i, a) in mappings.iter().enumerate() {
        for b in &mappings[i + 1..] {
            if a.context == b.context && sources_overlap(&a.source, &b.source) {
                out.push(Conflict {
                    context: a.context,
                    first: a.id.clone(),
                    second: b.id.clone(),
                });
            }
        }
    }
    out
}

/// Pure resolver over an ordered list of mappings (earlier = higher priority).
///
/// Resolution for input `src` in context `ctx`: the first mapping with `context == ctx` that
/// matches wins; otherwise the first matching `global` mapping. A context-specific binding
/// therefore always beats a global one (CTL-40).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MappingResolver {
    mappings: Vec<Mapping>,
}

impl MappingResolver {
    pub fn new(mappings: Vec<Mapping>) -> Self {
        Self { mappings }
    }

    /// Everything a project binds, in priority order: `mappings.json`, then the cue triggers
    /// (TRG-01 hotkey / MIDI / OSC / HTTP → start that cue), then the built-in profiles.
    pub fn for_document(doc: &sd_model::Document) -> Self {
        let mut v: Vec<Mapping> = doc
            .mappings
            .mappings
            .iter()
            .filter(|m| !m.source.is_unassigned())
            .map(|m| resolve_player_bus(doc, m))
            .collect();
        v.extend(cue_trigger_mappings(doc));
        v.extend(cue_list_profile().mappings);
        v.extend(presentation_profile().mappings);
        Self::new(v)
    }

    /// Project mappings first, then the built-in cue-list and presentation profiles.
    pub fn with_defaults(project: &[Mapping]) -> Self {
        let mut v = project.to_vec();
        v.extend(cue_list_profile().mappings);
        v.extend(presentation_profile().mappings);
        Self::new(v)
    }

    pub fn mappings(&self) -> &[Mapping] {
        &self.mappings
    }

    pub fn resolve_mapping(&self, src: &ControlSource, ctx: MappingContext) -> Option<&Mapping> {
        let find = |c: MappingContext| {
            self.mappings
                .iter()
                .find(|m| m.context == c && source_matches(&m.source, src))
        };
        if ctx != MappingContext::Global
            && let Some(m) = find(ctx)
        {
            return Some(m);
        }
        find(MappingContext::Global)
    }

    pub fn resolve(&self, src: &ControlSource, ctx: MappingContext) -> Option<&CommandPayload> {
        self.resolve_mapping(src, ctx).map(|m| m.command.as_ref())
    }

    pub fn conflicts(&self) -> Vec<Conflict> {
        find_conflicts(&self.mappings)
    }
}

/// Bus targets written as `player:<player id or name>` mean "the bus this player plays
/// into" (player volume / mute, CTL-43). Resolved whenever the document changes, so moving the
/// player to another bus moves the mapping with it.
pub const PLAYER_BUS_PREFIX: &str = "player:";

fn resolve_player_bus(doc: &sd_model::Document, m: &Mapping) -> Mapping {
    let mut m = m.clone();
    let target = match m.command.as_mut() {
        CommandPayload::BusGain { target, .. }
        | CommandPayload::BusMute { target, .. }
        | CommandPayload::BusSolo { target, .. } => target,
        _ => return m,
    };
    if let Some(p) = target.strip_prefix(PLAYER_BUS_PREFIX) {
        if let Some(player) = doc
            .players
            .iter()
            .find(|x| x.id.as_str() == p || x.name == p)
        {
            *target = player.bus.clone();
        }
    }
    m
}

/// A named set of bindings, exportable / importable as JSON (CTL-40).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub mappings: Vec<Mapping>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Maximum accepted size of an imported profile.
pub const MAX_PROFILE_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("profile is too large ({0} bytes, max {MAX_PROFILE_BYTES})")]
    TooLarge(usize),
    #[error("invalid profile JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl Profile {
    pub fn new(name: &str, mappings: Vec<Mapping>) -> Self {
        Self {
            name: name.to_owned(),
            mappings,
            extra: Extra::new(),
        }
    }
    pub fn to_json(&self) -> Result<String, ProfileError> {
        Ok(serde_json::to_string_pretty(self)?)
    }
    pub fn from_json(s: &str) -> Result<Self, ProfileError> {
        if s.len() > MAX_PROFILE_BYTES {
            return Err(ProfileError::TooLarge(s.len()));
        }
        Ok(serde_json::from_str(s)?)
    }
    pub fn conflicts(&self) -> Vec<Conflict> {
        find_conflicts(&self.mappings)
    }
}

/// Builds a key mapping.
pub fn key_mapping(id: &str, key: &str, ctx: MappingContext, cmd: CommandPayload) -> Mapping {
    Mapping::new(
        MappingId::from_raw(id),
        ControlSource::Key {
            key: key.to_owned(),
            modifiers: Vec::new(),
        },
        ctx,
        cmd,
    )
}

/// The document target controlled by the clicker (DOC-31).
pub const PRESENTER_TARGET: &str = "presenter";

/// DOC-30: built-in "Presentation" profile, context `presenter`, target `"presenter"`.
///
/// Forward: `PageDown`, `Right`, `Down`, `Space`, `Return` (+ keypad `Enter`); back: `PageUp`,
/// `Left`, `Up`, `Backspace`; black: `B`, `Period`; white: `W`, `Comma` (toggle).
pub fn presentation_profile() -> Profile {
    let t = || PRESENTER_TARGET.to_owned();
    let ctx = MappingContext::Presenter;
    let mut v = Vec::new();
    for k in ["PageDown", "Right", "Down", "Space", "Return", "Enter"] {
        v.push(key_mapping(
            &format!("builtin.presentation.next.{k}"),
            k,
            ctx,
            CommandPayload::DocNext { target: t() },
        ));
    }
    for k in ["PageUp", "Left", "Up", "Backspace"] {
        v.push(key_mapping(
            &format!("builtin.presentation.prev.{k}"),
            k,
            ctx,
            CommandPayload::DocPrev { target: t() },
        ));
    }
    for k in ["B", "Period"] {
        v.push(key_mapping(
            &format!("builtin.presentation.black.{k}"),
            k,
            ctx,
            CommandPayload::DocBlack {
                target: t(),
                on: None,
            },
        ));
    }
    for k in ["W", "Comma"] {
        v.push(key_mapping(
            &format!("builtin.presentation.white.{k}"),
            k,
            ctx,
            CommandPayload::DocWhite {
                target: t(),
                on: None,
            },
        ));
    }
    Profile::new("Presentation", v)
}

/// Built-in cue-list bindings: `Space` = GO, `Escape` = stop all with the default fade.
/// `Escape` is deliberately **not** Panic (CUE-15 / SAFE-02: panic needs a hold).
pub fn cue_list_profile() -> Profile {
    let ctx = MappingContext::CueList;
    Profile::new(
        "Cue List",
        vec![
            key_mapping(
                "builtin.cue_list.go.Space",
                "Space",
                ctx,
                CommandPayload::Go,
            ),
            key_mapping(
                "builtin.cue_list.stop.Escape",
                "Escape",
                ctx,
                CommandPayload::StopAll { fade_us: None },
            ),
        ],
    )
}

fn ctx_to_u8(c: MappingContext) -> u8 {
    match c {
        MappingContext::Global => 0,
        MappingContext::CueList => 1,
        MappingContext::Presenter => 2,
        MappingContext::Player => 3,
    }
}
fn u8_to_ctx(v: u8) -> MappingContext {
    match v {
        1 => MappingContext::CueList,
        2 => MappingContext::Presenter,
        3 => MappingContext::Player,
        _ => MappingContext::Global,
    }
}

/// Mappings + the currently focused context, shared (lock-free reads) by all surfaces.
#[derive(Debug)]
pub struct SharedMappings {
    resolver: ArcSwap<MappingResolver>,
    context: AtomicU8,
}

impl Default for SharedMappings {
    fn default() -> Self {
        Self {
            resolver: ArcSwap::from_pointee(MappingResolver::default()),
            context: AtomicU8::new(0),
        }
    }
}

impl SharedMappings {
    pub fn new(resolver: MappingResolver) -> Arc<Self> {
        Arc::new(Self {
            resolver: ArcSwap::from_pointee(resolver),
            context: AtomicU8::new(0),
        })
    }
    pub fn set_resolver(&self, r: MappingResolver) {
        self.resolver.store(Arc::new(r));
    }
    pub fn resolver(&self) -> Arc<MappingResolver> {
        self.resolver.load_full()
    }
    /// Called by the UI when focus moves between Cue List / Presenter / Player panels.
    pub fn set_context(&self, ctx: MappingContext) {
        self.context.store(ctx_to_u8(ctx), Ordering::Relaxed);
    }
    pub fn context(&self) -> MappingContext {
        u8_to_ctx(self.context.load(Ordering::Relaxed))
    }
    /// Resolve in the current context.
    pub fn resolve(&self, src: &ControlSource) -> Option<CommandPayload> {
        self.resolver.load().resolve(src, self.context()).cloned()
    }
}

/// One-shot "learn" slot (CTL-20, TRG-04): the next input offered while armed is handed to the
/// learner instead of being executed. Cheap to check on hot paths (one atomic load).
#[derive(Debug, Default)]
pub struct LearnSlot {
    armed: AtomicBool,
    tx: Mutex<Option<crossbeam_channel::Sender<ControlSource>>>,
}

impl LearnSlot {
    /// Arms the slot; the returned receiver yields exactly one source. Re-arming cancels the
    /// previous learner.
    pub fn arm(&self) -> crossbeam_channel::Receiver<ControlSource> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        self.armed.store(true, Ordering::SeqCst);
        rx
    }
    pub fn cancel(&self) {
        self.armed.store(false, Ordering::SeqCst);
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    pub fn is_armed(&self) -> bool {
        self.armed.load(Ordering::SeqCst)
    }
    /// Returns `true` if the source was consumed by a learner.
    pub fn offer(&self, src: &ControlSource) -> bool {
        if !self.armed.load(Ordering::Relaxed) {
            return false;
        }
        let tx = self.tx.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.armed.store(false, Ordering::SeqCst);
        match tx {
            Some(tx) => tx.try_send(src.clone()).is_ok(),
            None => false,
        }
    }
}

/// Helper for the UI: a key source from a key name and modifiers.
pub fn key_source(key: &str, modifiers: &[&str]) -> ControlSource {
    ControlSource::Key {
        key: normalize_key(key),
        modifiers: modifiers.iter().map(|m| normalize_key(m)).collect(),
    }
}

/// TRG-01: cue triggers of kind hotkey / MIDI / OSC / HTTP as global mappings that start the
/// cue (`cue.start`). One input path for everything (CTL-01): the same Edit/Show rules,
/// learn mode and conflict detection apply. A MIDI trigger needs a note or a controller;
/// hotkeys are written like `Ctrl+Shift+F1`.
pub fn cue_trigger_mappings(doc: &sd_model::Document) -> Vec<Mapping> {
    use sd_model::cue::Trigger;
    let mut out = Vec::new();
    for seq in &doc.sequences {
        for cue in seq.all_cues() {
            for (i, t) in cue.triggers.iter().enumerate() {
                let source = match t {
                    Trigger::Hotkey { key } => {
                        let parts: Vec<&str> = key
                            .split('+')
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .collect();
                        let Some((k, mods)) = parts.split_last() else {
                            continue;
                        };
                        key_source(k, mods)
                    }
                    Trigger::Midi {
                        channel,
                        note,
                        controller,
                    } => match (note, controller) {
                        (Some(n), _) => midi_source(MidiMessageKind::NoteOn, *channel, Some(*n)),
                        (None, Some(c)) => {
                            midi_source(MidiMessageKind::ControlChange, *channel, Some(*c))
                        }
                        (None, None) => continue,
                    },
                    Trigger::Osc { address } if !address.trim().is_empty() => ControlSource::Osc {
                        address: address.trim().to_owned(),
                    },
                    // `POST /api/v1/trigger/<path>` reports `/<path>`.
                    Trigger::Http { path } if !path.trim().is_empty() => ControlSource::Http {
                        path: format!("/{}", path.trim().trim_start_matches('/')),
                    },
                    _ => continue,
                };
                out.push(Mapping::new(
                    sd_model::ids::MappingId::from_raw(format!("trigger:{}:{i}", cue.id.as_str())),
                    source,
                    MappingContext::Global,
                    CommandPayload::CueStart {
                        cue: sd_model::CueRef::id(cue.id.clone()),
                    },
                ));
            }
        }
    }
    out
}

/// Helper: a MIDI pattern.
pub fn midi_source(msg: MidiMessageKind, channel: Option<u8>, number: Option<u8>) -> ControlSource {
    let (note, controller, program) = match msg {
        MidiMessageKind::NoteOn | MidiMessageKind::NoteOff => (number, None, None),
        MidiMessageKind::ControlChange => (None, number, None),
        MidiMessageKind::ProgramChange => (None, None, number),
        MidiMessageKind::PitchBend => (None, None, None),
    };
    ControlSource::Midi {
        msg,
        channel,
        note,
        controller,
        program,
        device: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> ControlSource {
        key_source(k, &[])
    }

    #[test]
    fn doc_30_presentation_profile() {
        let r = MappingResolver::new(presentation_profile().mappings);
        let p = MappingContext::Presenter;
        let next = CommandPayload::DocNext {
            target: "presenter".into(),
        };
        let prev = CommandPayload::DocPrev {
            target: "presenter".into(),
        };
        for k in ["PageDown", "Right", "Down", "Space", "Return", "Enter"] {
            assert_eq!(r.resolve(&key(k), p), Some(&next), "{k}");
        }
        for k in ["PageUp", "Left", "Up", "Backspace"] {
            assert_eq!(r.resolve(&key(k), p), Some(&prev), "{k}");
        }
        for k in ["B", "b", "Period", "."] {
            assert!(
                matches!(
                    r.resolve(&key(k), p),
                    Some(CommandPayload::DocBlack { on: None, .. })
                ),
                "{k}"
            );
        }
        for k in ["W", "Comma", ","] {
            assert!(
                matches!(
                    r.resolve(&key(k), p),
                    Some(CommandPayload::DocWhite { on: None, .. })
                ),
                "{k}"
            );
        }
        // Only in presenter context.
        assert_eq!(r.resolve(&key("PageDown"), MappingContext::Global), None);
        assert!(presentation_profile().conflicts().is_empty());
    }

    #[test]
    fn cue_15_escape_is_stop_not_panic() {
        let r = MappingResolver::with_defaults(&[]);
        let c = MappingContext::CueList;
        assert_eq!(r.resolve(&key("Space"), c), Some(&CommandPayload::Go));
        let esc = r.resolve(&key("Esc"), c);
        assert_eq!(esc, Some(&CommandPayload::StopAll { fade_us: None }));
        assert!(
            !r.mappings()
                .iter()
                .any(|m| matches!(*m.command, CommandPayload::Panic { .. }))
        );
        // Space means "next slide" in presenter, GO in the cue list.
        assert!(matches!(
            r.resolve(&key("Space"), MappingContext::Presenter),
            Some(CommandPayload::DocNext { .. })
        ));
        assert!(r.conflicts().is_empty());
    }

    #[test]
    fn ctl_40_context_beats_global_and_project_beats_defaults() {
        let project = vec![
            key_mapping("g", "F1", MappingContext::Global, CommandPayload::PauseAll),
            key_mapping(
                "p",
                "F1",
                MappingContext::Presenter,
                CommandPayload::DocFirst {
                    target: "presenter".into(),
                },
            ),
            key_mapping(
                "s",
                "Space",
                MappingContext::CueList,
                CommandPayload::StandbyNext,
            ),
        ];
        let r = MappingResolver::with_defaults(&project);
        assert_eq!(
            r.resolve(&key("F1"), MappingContext::Player),
            Some(&CommandPayload::PauseAll)
        );
        assert!(matches!(
            r.resolve(&key("F1"), MappingContext::Presenter),
            Some(CommandPayload::DocFirst { .. })
        ));
        assert_eq!(
            r.resolve(&key("Space"), MappingContext::CueList),
            Some(&CommandPayload::StandbyNext)
        );
        // project Space overrides built-in Space → reported as conflict in the merged table
        assert_eq!(r.conflicts().len(), 1);
    }

    #[test]
    fn ctl_40_conflicts_same_context_only() {
        let m = vec![
            key_mapping("a", "F2", MappingContext::Global, CommandPayload::Go),
            key_mapping("b", "f2", MappingContext::Global, CommandPayload::PauseAll),
            key_mapping("c", "F2", MappingContext::Player, CommandPayload::PauseAll),
        ];
        let c = find_conflicts(&m);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].first.as_str(), "a");
        assert_eq!(c[0].second.as_str(), "b");
    }

    #[test]
    fn modifiers_matter_and_are_order_free() {
        let pat = key_source("S", &["Ctrl", "Shift"]);
        assert!(source_matches(
            &pat,
            &key_source("s", &["shift", "control"])
        ));
        assert!(!source_matches(&pat, &key_source("S", &["Ctrl"])));
        assert!(!source_matches(&pat, &key("S")));
    }

    #[test]
    fn midi_wildcards_and_overlap() {
        let any_ch = midi_source(MidiMessageKind::NoteOn, None, Some(60));
        let ch1 = midi_source(MidiMessageKind::NoteOn, Some(1), Some(60));
        let ev = ControlSource::Midi {
            msg: MidiMessageKind::NoteOn,
            channel: Some(1),
            note: Some(60),
            controller: None,
            program: None,
            device: Some("nanoKONTROL2 SLIDER".into()),
        };
        assert!(source_matches(&any_ch, &ev));
        assert!(source_matches(&ch1, &ev));
        assert!(!source_matches(
            &midi_source(MidiMessageKind::NoteOff, Some(1), Some(60)),
            &ev
        ));
        assert!(sources_overlap(&any_ch, &ch1));
        assert!(!sources_overlap(
            &ch1,
            &midi_source(MidiMessageKind::NoteOn, Some(2), Some(60))
        ));
        let dev = ControlSource::Midi {
            msg: MidiMessageKind::NoteOn,
            channel: None,
            note: Some(60),
            controller: None,
            program: None,
            device: Some("nanokontrol".into()),
        };
        assert!(source_matches(&dev, &ev));
    }

    #[test]
    fn appendix_a4_mappings_json_resolves() {
        let json = r#"{ "mappings": [
            { "id": "m1", "source": { "kind": "key", "key": "PageDown" }, "context": "presenter", "command": { "kind": "doc.next", "target": "presenter" } },
            { "id": "m2", "source": { "kind": "midi", "type": "note_on", "channel": 1, "note": 60 }, "command": { "kind": "transport.go" } },
            { "id": "m3", "source": { "kind": "osc", "address": "/sd/v1/transport/go" }, "command": { "kind": "transport.go" } }
        ]}"#;
        let m: sd_model::entities::Mappings = serde_json::from_str(json).unwrap();
        let r = MappingResolver::new(m.mappings);
        let osc = ControlSource::Osc {
            address: "/sd/v1/transport/go".into(),
        };
        assert_eq!(
            r.resolve(&osc, MappingContext::Presenter),
            Some(&CommandPayload::Go)
        );
        let midi = ControlSource::Midi {
            msg: MidiMessageKind::NoteOn,
            channel: Some(1),
            note: Some(60),
            controller: None,
            program: None,
            device: Some("X".into()),
        };
        assert_eq!(
            r.resolve(&midi, MappingContext::Global),
            Some(&CommandPayload::Go)
        );
    }

    #[test]
    fn ctl_40_profile_export_import_roundtrip() {
        let p = presentation_profile();
        let json = p.to_json().unwrap();
        let back = Profile::from_json(&json).unwrap();
        assert_eq!(back, p);
        assert!(Profile::from_json("{").is_err());
        assert!(matches!(
            Profile::from_json(&" ".repeat(MAX_PROFILE_BYTES + 1)),
            Err(ProfileError::TooLarge(_))
        ));
    }

    #[test]
    fn shared_mappings_follow_context() {
        let s = SharedMappings::new(MappingResolver::with_defaults(&[]));
        assert_eq!(s.resolve(&key("Space")), None);
        s.set_context(MappingContext::CueList);
        assert_eq!(s.resolve(&key("Space")), Some(CommandPayload::Go));
        s.set_context(MappingContext::Presenter);
        assert!(matches!(
            s.resolve(&key("Space")),
            Some(CommandPayload::DocNext { .. })
        ));
        assert_eq!(s.context(), MappingContext::Presenter);
    }

    #[test]
    fn trg_04_learn_slot_one_shot() {
        let l = LearnSlot::default();
        assert!(!l.offer(&key("A")));
        let rx = l.arm();
        assert!(l.offer(&key("B")));
        assert!(!l.offer(&key("C")));
        assert_eq!(rx.try_recv().unwrap(), key("B"));
        let _rx2 = l.arm();
        l.cancel();
        assert!(!l.offer(&key("D")));
    }

    #[test]
    fn key_aliases() {
        assert_eq!(normalize_key("Esc"), "Escape");
        assert_eq!(normalize_key("."), "Period");
        assert_eq!(normalize_key("Key_PageDown"), "PageDown");
        assert_eq!(normalize_key("b"), "B");
        assert_eq!(normalize_key("→"), "Right");
    }

    #[test]
    fn trg_01_cue_triggers_become_mappings_that_start_the_cue() {
        use sd_model::cue::{Cue, Trigger, kinds};
        let mut d = sd_model::Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let mut c = Cue::new(kinds::MEMO, "x").with_number("7");
        c.triggers = vec![
            Trigger::Hotkey {
                key: "Ctrl+Shift+F1".into(),
            },
            Trigger::Midi {
                channel: Some(1),
                note: Some(60),
                controller: None,
            },
            Trigger::Midi {
                channel: None,
                note: None,
                controller: None,
            },
            Trigger::Osc {
                address: "/show/intro".into(),
            },
            Trigger::Http {
                path: "intro".into(),
            },
            Trigger::ShowStart,
        ];
        let id = c.id.clone();
        std::sync::Arc::make_mut(&mut d.sequences[0])
            .children
            .push(c);
        let maps = cue_trigger_mappings(&d);
        assert_eq!(
            maps.len(),
            4,
            "incomplete MIDI and non-input triggers are skipped"
        );
        let r = MappingResolver::for_document(&d);
        let start = CommandPayload::CueStart {
            cue: sd_model::CueRef::id(id),
        };
        let g = MappingContext::Global;
        assert_eq!(
            r.resolve(&key_source("F1", &["Shift", "Ctrl"]), g),
            Some(&start)
        );
        assert_eq!(
            r.resolve(&midi_source(MidiMessageKind::NoteOn, Some(1), Some(60)), g),
            Some(&start)
        );
        let osc = ControlSource::Osc {
            address: "/show/intro".into(),
        };
        assert_eq!(r.resolve(&osc, g), Some(&start));
        let http = ControlSource::Http {
            path: "/intro".into(),
        };
        assert_eq!(r.resolve(&http, g), Some(&start));
        // Built-in profiles are still there (Space = GO in the cue list).
        assert!(
            r.resolve(&key_source("Space", &[]), MappingContext::CueList)
                .is_some()
        );
    }

    #[test]
    fn ctl_43_player_bus_targets_and_unassigned_sources() {
        use sd_model::entities::Player;
        let mut d = sd_model::Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let music = d.buses.by_name_or_id("music").unwrap().id.clone();
        let p = Player::new("Walk-in", music.as_str());
        let pid = p.id.clone();
        d.players.push(std::sync::Arc::new(p));
        let src = midi_source(MidiMessageKind::ControlChange, Some(1), Some(7));
        let m = std::sync::Arc::make_mut(&mut d.mappings);
        m.mappings.push(Mapping::new(
            MappingId::from_raw("vol"),
            src.clone(),
            MappingContext::Global,
            CommandPayload::BusGain {
                target: format!("{PLAYER_BUS_PREFIX}{}", pid.as_str()),
                db: 0.0,
                ramp_us: None,
            },
        ));
        m.mappings.push(Mapping::new(
            MappingId::from_raw("none"),
            ControlSource::Unassigned,
            MappingContext::Global,
            CommandPayload::Go,
        ));
        let r = MappingResolver::for_document(&d);
        assert!(matches!(
            r.resolve(&src, MappingContext::Global),
            Some(CommandPayload::BusGain { target, .. }) if *target == music.as_str()
        ));
        assert!(r.mappings().iter().all(|m| m.id.as_str() != "none"));
        assert!(!source_matches(
            &ControlSource::Unassigned,
            &ControlSource::Unassigned
        ));
    }
}

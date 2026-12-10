//! MIDI controllers dialog (CTL-42…44) without Qt: the action catalogue ↔ commands, table
//! rows, quick-setup templates, import / export of controller profiles. The QML dialog talks
//! to this module through `bridge::midi`.
//!
//! A mapping is edited as an *action* (`go`, `volume.bus`, `layer.opacity`…) plus parameters
//! (`bus`, `player`, `screen`, `layer`, `cue`, `column`); [`command_for`] builds the command
//! and [`describe`] reads it back. Value actions produce the target command whose value the
//! MIDI control drives (CTL-43).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use sd_model::cue::SequenceKind;
use sd_model::entities::{
    ControlSource, Mapping, MappingContext, MidiMessageKind, TriggerMode, ValueParams,
};
use sd_model::ids::{CueId, MappingId, SequenceId};
use sd_model::{CommandPayload, CueRef, Document, Extra};

/// Bus target meaning "the bus of this player" (resolved by the mapping layer, see
/// `sd_io_control::mapping::PLAYER_BUS_PREFIX`).
pub const PLAYER_BUS_PREFIX: &str = "player:";
/// The document under presenter control (DOC-31).
const PRESENTER: &str = "presenter";

/// Actions that drive a value (fader / knob), not a press.
pub const VALUE_ACTIONS: [&str; 4] = [
    "volume.master",
    "volume.bus",
    "volume.player",
    "layer.opacity",
];

/// Actions whose command is an on/off switch (toggle / momentary make sense).
pub const SWITCH_ACTIONS: [&str; 4] =
    ["pause.toggle", "bus.mute", "screen.blackout", "slide.black"];

fn p_str(params: &Value, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("choose a {key}"))
}

fn master_id(doc: &Document) -> Option<String> {
    doc.buses.master().map(|b| b.id.as_str().to_owned())
}

/// Command for an action of the catalogue.
pub fn command_for(doc: &Document, action: &str, params: &Value) -> Result<CommandPayload, String> {
    use CommandPayload as C;
    let player = || p_str(params, "player");
    Ok(match action {
        "go" => C::Go,
        "standby.prev" => C::StandbyPrev,
        "standby.next" => C::StandbyNext,
        "stop" => C::StopAll { fade_us: None },
        "pause" => C::PauseAll,
        "resume" => C::ResumeAll,
        "pause.toggle" => C::PauseAll,
        "panic" => C::Panic { hard: false },
        "slide.next" => C::DocNext {
            target: PRESENTER.into(),
        },
        "slide.prev" => C::DocPrev {
            target: PRESENTER.into(),
        },
        "slide.first" => C::DocFirst {
            target: PRESENTER.into(),
        },
        "slide.black" => C::DocBlack {
            target: PRESENTER.into(),
            on: None,
        },
        "cue" => C::CueStart {
            cue: CueRef::id(CueId::from_raw(p_str(params, "cue")?)),
        },
        "board.column" => {
            let n = params
                .get("column")
                .and_then(Value::as_u64)
                .filter(|n| *n >= 1)
                .ok_or("choose a column")?;
            C::BoardColumnLaunch {
                board: params
                    .get("board")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(SequenceId::from_raw),
                column: (n - 1) as usize,
            }
        }
        "player.play" => C::PlayerPlay {
            target: player()?,
            playlist: None,
            item: None,
        },
        "player.pause" => C::PlayerPause {
            target: player()?,
            fade_us: None,
        },
        "player.resume" => C::PlayerResume { target: player()? },
        "player.stop" => C::PlayerStop {
            target: player()?,
            fade_us: None,
            hard: false,
        },
        "player.next" => C::PlayerNext {
            target: player()?,
            mode: None,
        },
        "player.prev" => C::PlayerPrev {
            target: player()?,
            mode: None,
        },
        "bus.mute" => C::BusMute {
            target: p_str(params, "bus")?,
            on: true,
        },
        "screen.blackout" => C::ScreenBlackout {
            target: p_str(params, "screen")?,
            on: true,
            fade_us: None,
        },
        "layer.clear" => C::LayerClear {
            screen: p_str(params, "screen")?,
            layer: p_str(params, "layer")?,
            fade_us: None,
        },
        "volume.master" => C::BusGain {
            target: master_id(doc).ok_or("the project has no master bus")?,
            db: 0.0,
            ramp_us: None,
        },
        "volume.bus" => C::BusGain {
            target: p_str(params, "bus")?,
            db: 0.0,
            ramp_us: None,
        },
        "volume.player" => C::BusGain {
            target: format!("{PLAYER_BUS_PREFIX}{}", player()?),
            db: 0.0,
            ramp_us: None,
        },
        "layer.opacity" => C::LayerOpacity {
            screen: p_str(params, "screen")?,
            layer: p_str(params, "layer")?,
            value: 1.0,
            fade_us: None,
        },
        other => return Err(format!("unknown action `{other}`")),
    })
}

/// Action id + parameters of a command (`("", {})` for commands outside the catalogue).
pub fn describe(doc: &Document, cmd: &CommandPayload, value: bool) -> (String, Value) {
    use CommandPayload as C;
    let a = |s: &str| s.to_owned();
    let (action, params) = match cmd {
        C::Go => (a("go"), json!({})),
        C::StandbyPrev => (a("standby.prev"), json!({})),
        C::StandbyNext => (a("standby.next"), json!({})),
        C::StopAll { .. } => (a("stop"), json!({})),
        C::PauseAll => (a("pause"), json!({})),
        C::ResumeAll => (a("resume"), json!({})),
        C::Panic { .. } => (a("panic"), json!({})),
        C::DocNext { .. } => (a("slide.next"), json!({})),
        C::DocPrev { .. } => (a("slide.prev"), json!({})),
        C::DocFirst { .. } => (a("slide.first"), json!({})),
        C::DocBlack { .. } => (a("slide.black"), json!({})),
        C::CueStart {
            cue: CueRef::Id { id },
        } => (a("cue"), json!({ "cue": id.as_str() })),
        C::BoardColumnLaunch { board, column } => (
            a("board.column"),
            json!({ "column": column + 1, "board": board.as_ref().map(|b| b.as_str()).unwrap_or("") }),
        ),
        C::PlayerPlay { target, .. } => (a("player.play"), json!({ "player": target })),
        C::PlayerPause { target, .. } => (a("player.pause"), json!({ "player": target })),
        C::PlayerResume { target } => (a("player.resume"), json!({ "player": target })),
        C::PlayerStop { target, .. } => (a("player.stop"), json!({ "player": target })),
        C::PlayerNext { target, .. } => (a("player.next"), json!({ "player": target })),
        C::PlayerPrev { target, .. } => (a("player.prev"), json!({ "player": target })),
        C::BusMute { target, .. } => (a("bus.mute"), json!({ "bus": target })),
        C::ScreenBlackout { target, .. } => (a("screen.blackout"), json!({ "screen": target })),
        C::LayerClear { screen, layer, .. } => (
            a("layer.clear"),
            json!({ "screen": screen, "layer": layer }),
        ),
        C::BusGain { target, .. } if value => {
            if let Some(p) = target.strip_prefix(PLAYER_BUS_PREFIX) {
                (a("volume.player"), json!({ "player": p }))
            } else if master_id(doc).as_deref() == Some(target.as_str())
                || doc.buses.master().is_some_and(|m| m.name == *target)
            {
                (a("volume.master"), json!({}))
            } else {
                (a("volume.bus"), json!({ "bus": target }))
            }
        }
        C::LayerOpacity { screen, layer, .. } if value => (
            a("layer.opacity"),
            json!({ "screen": screen, "layer": layer }),
        ),
        _ => (String::new(), json!({})),
    };
    (action, params)
}

/// Note name for a MIDI note number (`60` → `C4`).
pub fn note_name(n: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[usize::from(n % 12)], i32::from(n / 12) - 1)
}

/// Short label of a source: `CC 7 · ch 1`, `Note C4 (60) · ch *`, `Pitch bend · ch 2`.
/// Empty for an unassigned source.
pub fn source_label(src: &ControlSource) -> String {
    match src {
        ControlSource::Midi {
            msg,
            channel,
            note,
            controller,
            program,
            device,
        } => {
            let num = |n: &Option<u8>| n.map(|n| n.to_string()).unwrap_or_else(|| "*".into());
            let what = match msg {
                MidiMessageKind::NoteOn => match note {
                    Some(n) => format!("Note {} ({n})", note_name(*n)),
                    None => "Note *".into(),
                },
                MidiMessageKind::NoteOff => match note {
                    Some(n) => format!("Note off {} ({n})", note_name(*n)),
                    None => "Note off *".into(),
                },
                MidiMessageKind::ControlChange => format!("CC {}", num(controller)),
                MidiMessageKind::ProgramChange => format!("PC {}", num(program)),
                MidiMessageKind::PitchBend => "Pitch bend".into(),
            };
            let mut s = format!("{what} · ch {}", num(channel));
            if let Some(d) = device.as_ref().filter(|d| !d.is_empty()) {
                s.push_str(" · ");
                s.push_str(d);
            }
            s
        }
        ControlSource::Key { key, modifiers } => {
            let mut v = modifiers.clone();
            v.push(key.clone());
            v.join("+")
        }
        ControlSource::Osc { address } => format!("OSC {address}"),
        ControlSource::Http { path } => format!("HTTP {path}"),
        ControlSource::Unassigned => String::new(),
    }
}

/// Mappings shown in the MIDI dialog: MIDI sources and not-yet-assigned ones.
pub fn is_midi_mapping(m: &Mapping) -> bool {
    matches!(
        m.source,
        ControlSource::Midi { .. } | ControlSource::Unassigned
    )
}

fn context_name(c: MappingContext) -> &'static str {
    match c {
        MappingContext::Global => "global",
        MappingContext::CueList => "cue_list",
        MappingContext::Presenter => "presenter",
        MappingContext::Player => "player",
    }
}

fn mode_name(m: TriggerMode) -> &'static str {
    match m {
        TriggerMode::Press => "press",
        TriggerMode::Toggle => "toggle",
        TriggerMode::Momentary => "momentary",
    }
}

/// Human name of the target of a command (`Music`, `Main / Layer 2`, `12 Intro`).
fn target_label(doc: &Document, action: &str, params: &Value) -> String {
    let get = |k: &str| params.get(k).and_then(Value::as_str).unwrap_or("");
    let bus = |key: &str| {
        doc.buses
            .by_name_or_id(key)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| key.to_owned())
    };
    let player = |key: &str| {
        doc.players
            .iter()
            .find(|p| p.id.as_str() == key || p.name == key)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| key.to_owned())
    };
    let screen_layer = || {
        let (s, l) = (get("screen"), get("layer"));
        match doc.screen(s) {
            Some(sc) => {
                let layer = sc
                    .layers
                    .iter()
                    .find(|x| x.id.as_str() == l || x.name == l)
                    .map(|x| x.name.clone())
                    .unwrap_or_else(|| l.to_owned());
                format!("{} / {layer}", sc.name)
            }
            None => format!("{s} / {l}"),
        }
    };
    match action {
        "volume.bus" | "bus.mute" => bus(get("bus")),
        "volume.player" | "player.play" | "player.pause" | "player.resume" | "player.stop"
        | "player.next" | "player.prev" => player(get("player")),
        "layer.opacity" | "layer.clear" => screen_layer(),
        "screen.blackout" => doc
            .screen(get("screen"))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| get("screen").to_owned()),
        "cue" => {
            let id = CueId::from_raw(get("cue"));
            doc.sequences
                .iter()
                .flat_map(|s| s.all_cues())
                .find(|c| c.id == id)
                .map(|c| format!("{} {}", c.number, c.name).trim().to_owned())
                .unwrap_or_else(|| "?".into())
        }
        "board.column" => params
            .get("column")
            .and_then(Value::as_u64)
            .map(|n| n.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Rows of the mappings table (MIDI / unassigned mappings, project order).
pub fn mapping_rows(doc: &Document) -> Vec<Value> {
    doc.mappings
        .mappings
        .iter()
        .filter(|m| is_midi_mapping(m))
        .map(|m| {
            let (mut action, params) = describe(doc, &m.command, m.value.is_some());
            if action == "pause" && m.mode == TriggerMode::Toggle {
                action = "pause.toggle".into();
            }
            let v = m.value.unwrap_or_default();
            json!({
                "id": m.id.as_str(),
                "name": m.name,
                "source": m.source,
                "sourceLabel": source_label(&m.source),
                "assigned": !m.source.is_unassigned(),
                "context": context_name(m.context),
                "mode": mode_name(m.mode),
                "action": action,
                "params": params,
                "target": target_label(doc, &action, &params),
                "command": m.command.kind(),
                "isValue": m.value.is_some(),
                "min": v.min,
                "max": v.max,
                "invert": v.invert,
                "pickup": v.pickup,
                "encoding": v.encoding,
            })
        })
        .collect()
}

/// What the action / parameter pickers offer: buses, players, screens with layers, cues of
/// cue lists, boards.
pub fn targets(doc: &Document) -> Value {
    let buses: Vec<Value> = doc
        .buses
        .buses
        .iter()
        .map(|b| json!({ "id": b.id.as_str(), "name": b.name, "master": b.parent.is_none() }))
        .collect();
    let players: Vec<Value> = doc
        .players
        .iter()
        .map(|p| json!({ "id": p.id.as_str(), "name": p.name }))
        .collect();
    let screens: Vec<Value> = doc
        .screens
        .iter()
        .map(|s| {
            let layers: Vec<Value> = s
                .layers
                .iter()
                .map(|l| json!({ "id": l.id.as_str(), "name": l.name }))
                .collect();
            json!({ "id": s.id.as_str(), "name": s.name, "layers": layers })
        })
        .collect();
    let mut cues = Vec::new();
    let mut boards = Vec::new();
    for s in &doc.sequences {
        match s.kind {
            SequenceKind::CueList => {
                for c in s.all_cues() {
                    cues.push(json!({
                        "id": c.id.as_str(),
                        "label": format!("{} {}", c.number, c.name).trim(),
                        "list": s.name,
                    }));
                }
            }
            SequenceKind::Board => boards.push(json!({ "id": s.id.as_str(), "name": s.name })),
            SequenceKind::Timeline => {}
        }
    }
    json!({ "buses": buses, "players": players, "screens": screens, "cues": cues, "boards": boards })
}

/// A mapping as edited in the dialog.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MappingSpec {
    /// Empty = new mapping.
    pub id: String,
    pub name: String,
    /// `ControlSource` JSON; `null` = unassigned.
    pub source: Value,
    pub context: String,
    pub mode: String,
    pub action: String,
    pub params: Value,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub invert: bool,
    pub pickup: bool,
    pub encoding: String,
}

fn parse_enum<T: serde::de::DeserializeOwned + Default>(s: &str) -> T {
    serde_json::from_value(Value::String(s.to_owned())).unwrap_or_default()
}

/// Builds the mapping of a spec (a fresh id for new ones).
pub fn mapping_from_spec(doc: &Document, spec: &MappingSpec) -> Result<Mapping, String> {
    let command = command_for(doc, &spec.action, &spec.params)?;
    let source: ControlSource = if spec.source.is_null() {
        ControlSource::Unassigned
    } else {
        serde_json::from_value(spec.source.clone()).map_err(|e| format!("bad source: {e}"))?
    };
    let is_value = VALUE_ACTIONS.contains(&spec.action.as_str());
    let id = if spec.id.is_empty() {
        MappingId::new()
    } else {
        MappingId::from_raw(&spec.id)
    };
    let mut m = Mapping::new(id, source, parse_enum(&spec.context), command);
    // Keep fields written by newer versions.
    if let Some(old) = doc.mappings.mappings.iter().find(|x| x.id == m.id) {
        m.extra = old.extra.clone();
    }
    m.name = spec.name.trim().to_owned();
    if is_value {
        let d = ValueParams::default();
        m.value = Some(ValueParams {
            min: spec.min.unwrap_or(d.min).clamp(0.0, 1.0),
            max: spec.max.unwrap_or(d.max).clamp(0.0, 1.0),
            invert: spec.invert,
            pickup: spec.pickup,
            encoding: parse_enum(&spec.encoding),
        });
    } else {
        m.mode = parse_enum(&spec.mode);
        if !SWITCH_ACTIONS.contains(&spec.action.as_str()) && m.mode != TriggerMode::Press {
            m.mode = TriggerMode::Press;
        }
        if spec.action == "pause.toggle" {
            m.mode = TriggerMode::Toggle;
        }
    }
    Ok(m)
}

/// `mapping.add` for a new id, `mapping.update` for an existing one.
pub fn save_command(doc: &Document, spec: &MappingSpec) -> Result<CommandPayload, String> {
    let m = mapping_from_spec(doc, spec)?;
    Ok(if doc.mappings.mappings.iter().any(|x| x.id == m.id) {
        CommandPayload::MappingUpdate { mapping: m }
    } else {
        CommandPayload::MappingAdd { mapping: m }
    })
}

/// The source as learned, without the device when "any device" is wanted.
pub fn learned_source(mut src: ControlSource, any_device: bool) -> ControlSource {
    if let ControlSource::Midi { device, .. } = &mut src {
        if any_device {
            *device = None;
        }
    }
    src
}

/// Replace only the source of an existing mapping (learn result).
pub fn set_source_command(
    doc: &Document,
    id: &str,
    source: ControlSource,
) -> Result<CommandPayload, String> {
    let mut m = doc
        .mappings
        .mappings
        .iter()
        .find(|m| m.id.as_str() == id)
        .cloned()
        .ok_or("the mapping no longer exists")?;
    // A value mapping learned from a button press still works as a value (velocity).
    m.source = source;
    Ok(CommandPayload::MappingUpdate { mapping: m })
}

fn cc(channel: u8, controller: u8) -> ControlSource {
    ControlSource::Midi {
        msg: MidiMessageKind::ControlChange,
        channel: Some(channel),
        note: None,
        controller: Some(controller),
        program: None,
        device: None,
    }
}

/// Quick-setup templates (CTL-44):
/// * `transport` — GO, Stop, Pause/Resume, Back (standby ↑), Next slide, Previous slide;
///   sources unassigned, to be learned;
/// * `faders` — CC 0…7 on channel 1 → the first 8 non-master buses, CC 7 → master if fewer
///   buses (the master always gets the next free CC), all with soft takeover.
pub fn template(doc: &Document, name: &str) -> Result<Vec<Mapping>, String> {
    let blank = |action: &str, label: &str, mode: TriggerMode| -> Result<Mapping, String> {
        let mut m = Mapping::new(
            MappingId::new(),
            ControlSource::Unassigned,
            MappingContext::Global,
            command_for(doc, action, &json!({}))?,
        );
        m.name = label.to_owned();
        m.mode = mode;
        Ok(m)
    };
    match name {
        "transport" => Ok(vec![
            blank("go", "GO", TriggerMode::Press)?,
            blank("stop", "Stop", TriggerMode::Press)?,
            blank("pause.toggle", "Pause", TriggerMode::Toggle)?,
            blank("standby.prev", "Back", TriggerMode::Press)?,
            blank("slide.next", "Next slide", TriggerMode::Press)?,
            blank("slide.prev", "Previous slide", TriggerMode::Press)?,
        ]),
        "faders" => {
            let mut out = Vec::new();
            let buses: Vec<_> = doc
                .buses
                .buses
                .iter()
                .filter(|b| b.parent.is_some())
                .take(8)
                .collect();
            let mut next = 0u8;
            for b in &buses {
                let mut m = Mapping::new(
                    MappingId::new(),
                    cc(1, next),
                    MappingContext::Global,
                    CommandPayload::BusGain {
                        target: b.id.as_str().to_owned(),
                        db: 0.0,
                        ramp_us: None,
                    },
                );
                m.name = b.name.clone();
                m.value = Some(ValueParams {
                    pickup: true,
                    ..ValueParams::default()
                });
                out.push(m);
                next += 1;
            }
            if let Some(master) = doc.buses.master() {
                let mut m = Mapping::new(
                    MappingId::new(),
                    cc(1, next),
                    MappingContext::Global,
                    CommandPayload::BusGain {
                        target: master.id.as_str().to_owned(),
                        db: 0.0,
                        ramp_us: None,
                    },
                );
                m.name = master.name.clone();
                m.value = Some(ValueParams {
                    pickup: true,
                    ..ValueParams::default()
                });
                out.push(m);
            }
            if out.is_empty() {
                return Err("the project has no buses".into());
            }
            Ok(out)
        }
        other => Err(format!("unknown template `{other}`")),
    }
}

/// One undo step adding `mappings`.
pub fn add_all(label: &str, mappings: Vec<Mapping>) -> CommandPayload {
    CommandPayload::Batch {
        label: label.to_owned(),
        commands: mappings
            .into_iter()
            .map(|mapping| CommandPayload::MappingAdd { mapping })
            .collect(),
    }
}

/// A controller profile file (same shape as `sd_io_control::Profile`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileFile {
    pub name: String,
    #[serde(default)]
    pub mappings: Vec<Mapping>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Largest profile accepted on import.
pub const MAX_PROFILE_BYTES: usize = 1024 * 1024;

/// The project's MIDI mappings as a profile JSON.
pub fn export_profile(doc: &Document, name: &str) -> Result<String, String> {
    let p = ProfileFile {
        name: name.to_owned(),
        mappings: doc
            .mappings
            .mappings
            .iter()
            .filter(|m| is_midi_mapping(m))
            .cloned()
            .collect(),
        extra: Extra::new(),
    };
    serde_json::to_string_pretty(&p).map_err(|e| e.to_string())
}

/// Mappings of a profile file, with fresh ids where they collide with the project's.
pub fn import_profile(doc: &Document, text: &str) -> Result<Vec<Mapping>, String> {
    if text.len() > MAX_PROFILE_BYTES {
        return Err(format!(
            "the file is too large ({} bytes, max {MAX_PROFILE_BYTES})",
            text.len()
        ));
    }
    let p: ProfileFile =
        serde_json::from_str(text).map_err(|e| format!("not a controller profile: {e}"))?;
    let mut used: HashSet<String> = doc
        .mappings
        .mappings
        .iter()
        .map(|m| m.id.as_str().to_owned())
        .collect();
    let mut out = Vec::new();
    for mut m in p.mappings {
        if m.id.as_str().is_empty() || used.contains(m.id.as_str()) {
            m.id = MappingId::new();
        }
        used.insert(m.id.as_str().to_owned());
        out.push(m);
    }
    if out.is_empty() {
        return Err("the profile has no mappings".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::entities::{Layer, Player, Screen, ValueEncoding};
    use std::sync::Arc;

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let mut s = Screen::new("Stage", 1920, 1080, 30);
        s.layers = vec![Layer::new("Back"), Layer::new("Front")];
        d.screens.push(Arc::new(s));
        let music = d.buses.by_name_or_id("music").unwrap().id.clone();
        d.players
            .push(Arc::new(Player::new("Walk-in", music.as_str())));
        d
    }

    #[test]
    fn ctl_42_every_action_round_trips_through_describe() {
        let d = doc();
        let bus = d
            .buses
            .by_name_or_id("music")
            .unwrap()
            .id
            .as_str()
            .to_owned();
        let player = d.players[0].id.as_str().to_owned();
        let screen = d.screens.last().unwrap().id.as_str().to_owned();
        let layer = d.screens.last().unwrap().layers[1].id.as_str().to_owned();
        let cases = [
            ("go", json!({})),
            ("standby.prev", json!({})),
            ("standby.next", json!({})),
            ("stop", json!({})),
            ("pause", json!({})),
            ("resume", json!({})),
            ("panic", json!({})),
            ("slide.next", json!({})),
            ("slide.prev", json!({})),
            ("slide.first", json!({})),
            ("slide.black", json!({})),
            ("cue", json!({"cue": "c1"})),
            ("board.column", json!({"column": 3, "board": ""})),
            ("player.play", json!({"player": player})),
            ("player.pause", json!({"player": player})),
            ("player.resume", json!({"player": player})),
            ("player.stop", json!({"player": player})),
            ("player.next", json!({"player": player})),
            ("player.prev", json!({"player": player})),
            ("bus.mute", json!({"bus": bus})),
            ("screen.blackout", json!({"screen": screen})),
            ("layer.clear", json!({"screen": screen, "layer": layer})),
            ("volume.master", json!({})),
            ("volume.bus", json!({"bus": bus})),
            ("volume.player", json!({"player": player})),
            ("layer.opacity", json!({"screen": screen, "layer": layer})),
        ];
        for (action, params) in cases {
            let cmd = command_for(&d, action, &params).unwrap();
            let value = VALUE_ACTIONS.contains(&action);
            assert_eq!(
                describe(&d, &cmd, value),
                (action.to_owned(), params),
                "{action}"
            );
        }
        assert!(matches!(
            command_for(&d, "board.column", &json!({"column": 1})).unwrap(),
            CommandPayload::BoardColumnLaunch {
                column: 0,
                board: None
            }
        ));
        assert!(command_for(&d, "volume.bus", &json!({})).is_err());
        assert!(command_for(&d, "nope", &json!({})).is_err());
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(0), "C-1");
    }

    #[test]
    fn ctl_43_spec_to_mapping_and_rows() {
        let d = doc();
        let bus = d
            .buses
            .by_name_or_id("music")
            .unwrap()
            .id
            .as_str()
            .to_owned();
        let spec = MappingSpec {
            name: " Music fader ".into(),
            source: serde_json::to_value(cc(1, 7)).unwrap(),
            context: "global".into(),
            mode: "toggle".into(), // ignored for values
            action: "volume.bus".into(),
            params: json!({"bus": bus}),
            min: Some(0.1),
            max: Some(2.0),
            invert: true,
            pickup: true,
            encoding: "relative_twos".into(),
            ..MappingSpec::default()
        };
        let cmd = save_command(&d, &spec).unwrap();
        let CommandPayload::MappingAdd { mapping } = cmd else {
            panic!("{cmd:?}")
        };
        assert_eq!(mapping.name, "Music fader");
        assert_eq!(mapping.mode, TriggerMode::Press);
        let v = mapping.value.unwrap();
        assert_eq!((v.min, v.max, v.invert, v.pickup), (0.1, 1.0, true, true));
        assert_eq!(v.encoding, ValueEncoding::RelativeTwos);

        let mut d2 = d.clone();
        Arc::make_mut(&mut d2.mappings)
            .mappings
            .push(mapping.clone());
        let rows = mapping_rows(&d2);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["action"], "volume.bus");
        assert_eq!(rows[0]["target"], "Music");
        assert_eq!(rows[0]["sourceLabel"], "CC 7 · ch 1");
        assert_eq!(rows[0]["isValue"], true);
        // Editing an existing id → update.
        let spec2 = MappingSpec {
            id: mapping.id.as_str().to_owned(),
            source: Value::Null,
            action: "bus.mute".into(),
            mode: "toggle".into(),
            params: json!({"bus": "Music"}),
            ..MappingSpec::default()
        };
        match save_command(&d2, &spec2).unwrap() {
            CommandPayload::MappingUpdate { mapping: m } => {
                assert_eq!(m.mode, TriggerMode::Toggle);
                assert!(m.value.is_none());
                assert!(m.source.is_unassigned());
            }
            other => panic!("{other:?}"),
        }
        // Toggle on a non-switch action falls back to press.
        let spec3 = MappingSpec {
            action: "go".into(),
            mode: "toggle".into(),
            ..MappingSpec::default()
        };
        assert_eq!(
            mapping_from_spec(&d, &spec3).unwrap().mode,
            TriggerMode::Press
        );
        // Learn with "any device".
        let learned = ControlSource::Midi {
            msg: MidiMessageKind::NoteOn,
            channel: Some(1),
            note: Some(60),
            controller: None,
            program: None,
            device: Some("Pad".into()),
        };
        assert!(matches!(
            learned_source(learned.clone(), true),
            ControlSource::Midi { device: None, .. }
        ));
        assert_eq!(learned_source(learned.clone(), false), learned);
        assert!(set_source_command(&d2, mapping.id.as_str(), learned).is_ok());
        assert!(set_source_command(&d2, "ghost", ControlSource::Unassigned).is_err());
    }

    #[test]
    fn ctl_44_templates() {
        let d = doc();
        let t = template(&d, "transport").unwrap();
        assert_eq!(t.len(), 6);
        assert!(t.iter().all(|m| m.source.is_unassigned()));
        assert_eq!(*t[0].command, CommandPayload::Go);
        assert_eq!(t[2].mode, TriggerMode::Toggle);
        let f = template(&d, "faders").unwrap();
        let n_buses = d.buses.buses.len();
        assert_eq!(f.len(), n_buses.min(9));
        // Master last, every one a value mapping with pickup on CC 0, 1, 2… ch 1.
        let master = d.buses.master().unwrap().id.as_str().to_owned();
        assert!(
            matches!(&*f.last().unwrap().command, CommandPayload::BusGain { target, .. } if *target == master)
        );
        for (i, m) in f.iter().enumerate() {
            assert!(m.value.unwrap().pickup);
            assert_eq!(m.source, cc(1, i as u8));
        }
        assert!(template(&d, "x").is_err());
        match add_all("t", t) {
            CommandPayload::Batch { commands, .. } => assert_eq!(commands.len(), 6),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ctl_44_export_import_profile() {
        let mut d = doc();
        let f = template(&d, "faders").unwrap();
        let key = Mapping::new(
            MappingId::from_raw("k"),
            ControlSource::Key {
                key: "F5".into(),
                modifiers: vec![],
            },
            MappingContext::Global,
            CommandPayload::Go,
        );
        let m = Arc::make_mut(&mut d.mappings);
        m.mappings.extend(f.clone());
        m.mappings.push(key);
        let json = export_profile(&d, "nanoKONTROL").unwrap();
        let p: ProfileFile = serde_json::from_str(&json).unwrap();
        assert_eq!(
            p.mappings.len(),
            f.len(),
            "keyboard mappings are not exported"
        );
        // Import into the same project: ids collide → fresh ids; contents kept.
        let back = import_profile(&d, &json).unwrap();
        assert_eq!(back.len(), f.len());
        for (a, b) in back.iter().zip(&f) {
            assert_ne!(a.id, b.id);
            assert_eq!(
                (&a.source, &a.command, a.value),
                (&b.source, &b.command, b.value)
            );
        }
        // Import into another project keeps them.
        let other = doc();
        let back = import_profile(&other, &json).unwrap();
        assert_eq!(back[0].id, f[0].id);
        assert!(import_profile(&d, "{").is_err());
        assert!(import_profile(&d, r#"{"name":"x","mappings":[]}"#).is_err());
        assert!(import_profile(&d, &" ".repeat(MAX_PROFILE_BYTES + 1)).is_err());
    }
}

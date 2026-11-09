//! Pure MIDI parsing, filtering, routing and output encoding (CTL-20/21).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use sd_model::CommandPayload;
use sd_model::entities::{ControlSource, MappingContext, MidiMessageKind};

use crate::mapping::MappingResolver;

/// A channel voice message we care about. `channel` is 1-based (1..=16) like in mappings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    pub kind: MidiMessageKind,
    pub channel: u8,
    /// Note / controller / program number.
    pub number: u8,
    /// Velocity / CC value (0 for program change).
    pub value: u8,
}

/// Parses one complete MIDI message (as delivered by midir). Note On with velocity 0 is
/// reported as Note Off. Everything else (SysEx, clock, aftertouch, pitch bend…) → `None`.
pub fn parse(bytes: &[u8]) -> Option<MidiEvent> {
    let status = *bytes.first()?;
    if !(0x80..0xF0).contains(&status) {
        return None;
    }
    let channel = (status & 0x0F) + 1;
    let d1 = bytes.get(1).copied().filter(|b| *b < 0x80);
    let d2 = bytes.get(2).copied().filter(|b| *b < 0x80);
    let (kind, number, value) = match status & 0xF0 {
        0x80 => (MidiMessageKind::NoteOff, d1?, d2?),
        0x90 => {
            let (n, v) = (d1?, d2?);
            if v == 0 {
                (MidiMessageKind::NoteOff, n, 0)
            } else {
                (MidiMessageKind::NoteOn, n, v)
            }
        }
        0xB0 => (MidiMessageKind::ControlChange, d1?, d2?),
        0xC0 => (MidiMessageKind::ProgramChange, d1?, 0),
        _ => return None,
    };
    Some(MidiEvent {
        kind,
        channel,
        number,
        value,
    })
}

impl MidiEvent {
    /// Concrete source for matching / learning.
    pub fn to_source(&self, device: Option<&str>) -> ControlSource {
        let n = Some(self.number);
        let (note, controller, program) = match self.kind {
            MidiMessageKind::NoteOn | MidiMessageKind::NoteOff => (n, None, None),
            MidiMessageKind::ControlChange => (None, n, None),
            MidiMessageKind::ProgramChange => (None, None, n),
        };
        ControlSource::Midi {
            msg: self.kind,
            channel: Some(self.channel),
            note,
            controller,
            program,
            device: device.map(str::to_owned),
        }
    }
}

/// Device / channel filter (CTL-20). Empty lists accept everything. Device entries match as
/// case-insensitive substrings of the port name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiFilter {
    #[serde(default)]
    pub devices: Vec<String>,
    #[serde(default)]
    pub channels: Vec<u8>,
}

impl MidiFilter {
    pub fn device_allowed(&self, name: &str) -> bool {
        let lname = name.to_lowercase();
        self.devices.is_empty()
            || self
                .devices
                .iter()
                .any(|d| lname.contains(&d.to_lowercase()))
    }
    pub fn channel_allowed(&self, ch: u8) -> bool {
        self.channels.is_empty() || self.channels.contains(&ch)
    }
}

/// CC value from which a controller counts as "pressed".
pub const CC_ON_THRESHOLD: u8 = 64;

/// What to do with an incoming event.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Command(Box<CommandPayload>),
    /// No mapping, or not a trigger edge.
    Ignore,
}

/// Stateful but pure router: CC mappings fire on the rising edge through
/// [`CC_ON_THRESHOLD`] (so a fader sweeping up fires once, a button fires on press only);
/// Note On / Note Off / Program Change mappings fire on every message.
#[derive(Debug, Default)]
pub struct MidiRouter {
    cc_on: HashMap<(String, u8, u8), bool>,
}

impl MidiRouter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn route(
        &mut self,
        ev: &MidiEvent,
        device: &str,
        resolver: &MappingResolver,
        ctx: MappingContext,
    ) -> Route {
        if ev.kind == MidiMessageKind::ControlChange {
            let on = ev.value >= CC_ON_THRESHOLD;
            if self.cc_on.len() > 4096 {
                self.cc_on.clear();
            }
            let was = self
                .cc_on
                .insert((device.to_owned(), ev.channel, ev.number), on)
                .unwrap_or(false);
            if !on || was {
                return Route::Ignore;
            }
        }
        match resolver.resolve(&ev.to_source(Some(device)), ctx) {
            Some(c) => Route::Command(Box::new(c.clone())),
            None => Route::Ignore,
        }
    }
}

/// Outgoing message for `control` cues (CTL-21). Channels are 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MidiOut {
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
        #[serde(default)]
        velocity: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    ProgramChange {
        channel: u8,
        program: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MidiOutError {
    #[error("MIDI channel must be 1..=16, got {0}")]
    Channel(u8),
    #[error("MIDI data byte must be 0..=127, got {0}")]
    Data(u8),
}

impl MidiOut {
    pub fn to_bytes(&self) -> Result<Vec<u8>, MidiOutError> {
        let (status, ch, data): (u8, u8, Vec<u8>) = match *self {
            MidiOut::NoteOn {
                channel,
                note,
                velocity,
            } => (0x90, channel, vec![note, velocity]),
            MidiOut::NoteOff {
                channel,
                note,
                velocity,
            } => (0x80, channel, vec![note, velocity]),
            MidiOut::ControlChange {
                channel,
                controller,
                value,
            } => (0xB0, channel, vec![controller, value]),
            MidiOut::ProgramChange { channel, program } => (0xC0, channel, vec![program]),
        };
        if !(1..=16).contains(&ch) {
            return Err(MidiOutError::Channel(ch));
        }
        if let Some(b) = data.iter().find(|b| **b > 127) {
            return Err(MidiOutError::Data(*b));
        }
        let mut out = Vec::with_capacity(3);
        out.push(status | (ch - 1));
        out.extend(data);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::midi_source;
    use sd_model::entities::Mapping;
    use sd_model::ids::MappingId;

    #[test]
    fn ctl_20_parse_voice_messages() {
        let ev = |kind, channel, number, value| {
            Some(MidiEvent {
                kind,
                channel,
                number,
                value,
            })
        };
        use MidiMessageKind::*;
        assert_eq!(parse(&[0x90, 60, 100]), ev(NoteOn, 1, 60, 100));
        assert_eq!(parse(&[0x9F, 60, 0]), ev(NoteOff, 16, 60, 0));
        assert_eq!(parse(&[0x81, 61, 64]), ev(NoteOff, 2, 61, 64));
        assert_eq!(parse(&[0xB0, 7, 127]), ev(ControlChange, 1, 7, 127));
        assert_eq!(parse(&[0xC3, 5]), ev(ProgramChange, 4, 5, 0));
        for junk in [
            &[][..],
            &[0x40],
            &[0xF8],
            &[0xF0, 1, 2, 0xF7],
            &[0x90, 60],
            &[0x90, 0x80, 1],
            &[0xE0, 0, 64],
            &[0xA0, 1, 1],
        ] {
            assert_eq!(parse(junk), None, "{junk:?}");
        }
    }

    #[test]
    fn ctl_20_filter() {
        let f = MidiFilter {
            devices: vec!["nanoKONTROL".into()],
            channels: vec![1, 10],
        };
        assert!(f.device_allowed("nanoKONTROL2 SLIDER/KNOB"));
        assert!(!f.device_allowed("IAC Driver Bus 1"));
        assert!(f.channel_allowed(10));
        assert!(!f.channel_allowed(2));
        assert!(MidiFilter::default().device_allowed("x"));
    }

    fn resolver() -> MappingResolver {
        let m = |id: &str, src, cmd| Mapping {
            id: MappingId::from_raw(id),
            source: src,
            context: MappingContext::Global,
            command: Box::new(cmd),
            extra: Default::default(),
        };
        MappingResolver::new(vec![
            m(
                "go",
                midi_source(MidiMessageKind::NoteOn, Some(1), Some(60)),
                CommandPayload::Go,
            ),
            m(
                "stop",
                midi_source(MidiMessageKind::ControlChange, None, Some(20)),
                CommandPayload::StopAll { fade_us: None },
            ),
            m(
                "pc",
                midi_source(MidiMessageKind::ProgramChange, None, Some(3)),
                CommandPayload::StandbyNext,
            ),
        ])
    }

    #[test]
    fn ctl_20_route_notes_cc_edges_pc() {
        let r = resolver();
        let mut router = MidiRouter::new();
        let g = MappingContext::Global;
        let go = parse(&[0x90, 60, 100]).unwrap();
        assert_eq!(
            router.route(&go, "dev", &r, g),
            Route::Command(Box::new(CommandPayload::Go))
        );
        let other_ch = parse(&[0x91, 60, 100]).unwrap();
        assert_eq!(router.route(&other_ch, "dev", &r, g), Route::Ignore);
        let off = parse(&[0x80, 60, 0]).unwrap();
        assert_eq!(router.route(&off, "dev", &r, g), Route::Ignore);
        // CC: fires once on the rising edge.
        let cc = |v| parse(&[0xB5, 20, v]).unwrap();
        assert_eq!(router.route(&cc(10), "dev", &r, g), Route::Ignore);
        assert!(matches!(
            router.route(&cc(100), "dev", &r, g),
            Route::Command(_)
        ));
        assert_eq!(router.route(&cc(127), "dev", &r, g), Route::Ignore);
        assert_eq!(router.route(&cc(0), "dev", &r, g), Route::Ignore);
        assert!(matches!(
            router.route(&cc(127), "dev", &r, g),
            Route::Command(_)
        ));
        // other device keeps its own edge state
        assert!(matches!(
            router.route(&cc(127), "dev2", &r, g),
            Route::Command(_)
        ));
        let pc = parse(&[0xC0, 3]).unwrap();
        assert_eq!(
            router.route(&pc, "dev", &r, g),
            Route::Command(Box::new(CommandPayload::StandbyNext))
        );
    }

    #[test]
    fn ctl_21_output_bytes() {
        assert_eq!(
            MidiOut::NoteOn {
                channel: 1,
                note: 60,
                velocity: 127
            }
            .to_bytes(),
            Ok(vec![0x90, 60, 127])
        );
        assert_eq!(
            MidiOut::NoteOff {
                channel: 16,
                note: 60,
                velocity: 0
            }
            .to_bytes(),
            Ok(vec![0x8F, 60, 0])
        );
        assert_eq!(
            MidiOut::ControlChange {
                channel: 2,
                controller: 7,
                value: 100
            }
            .to_bytes(),
            Ok(vec![0xB1, 7, 100])
        );
        assert_eq!(
            MidiOut::ProgramChange {
                channel: 10,
                program: 5
            }
            .to_bytes(),
            Ok(vec![0xC9, 5])
        );
        assert_eq!(
            MidiOut::ProgramChange {
                channel: 0,
                program: 5
            }
            .to_bytes(),
            Err(MidiOutError::Channel(0))
        );
        assert_eq!(
            MidiOut::NoteOn {
                channel: 1,
                note: 128,
                velocity: 1
            }
            .to_bytes(),
            Err(MidiOutError::Data(128))
        );
        let j: MidiOut = serde_json::from_str(
            r#"{"type":"control_change","channel":1,"controller":7,"value":1}"#,
        )
        .unwrap();
        assert_eq!(
            j,
            MidiOut::ControlChange {
                channel: 1,
                controller: 7,
                value: 1
            }
        );
    }

    #[test]
    fn parsed_event_roundtrips_through_output_encoding() {
        for bytes in [[0x90u8, 1, 2], [0xB3, 4, 5], [0x8A, 6, 7]] {
            let ev = parse(&bytes).unwrap();
            let out = match ev.kind {
                MidiMessageKind::NoteOn => MidiOut::NoteOn {
                    channel: ev.channel,
                    note: ev.number,
                    velocity: ev.value,
                },
                MidiMessageKind::NoteOff => MidiOut::NoteOff {
                    channel: ev.channel,
                    note: ev.number,
                    velocity: ev.value,
                },
                MidiMessageKind::ControlChange => MidiOut::ControlChange {
                    channel: ev.channel,
                    controller: ev.number,
                    value: ev.value,
                },
                MidiMessageKind::ProgramChange => MidiOut::ProgramChange {
                    channel: ev.channel,
                    program: ev.number,
                },
            };
            assert_eq!(out.to_bytes().unwrap(), bytes.to_vec());
        }
    }
}

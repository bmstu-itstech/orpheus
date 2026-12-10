//! Pure MIDI parsing, filtering and output encoding (CTL-20/21). Routing is in
//! [`super::route`].

use serde::{Deserialize, Serialize};

use sd_model::entities::{ControlSource, MidiMessageKind};

/// A channel voice message we care about. `channel` is 1-based (1..=16) like in mappings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiEvent {
    pub kind: MidiMessageKind,
    pub channel: u8,
    /// Note / controller / program number (0 for pitch bend).
    pub number: u8,
    /// Velocity / CC value 0…127 (0 for program change); pitch bend 0…16383 (8192 = centre).
    pub value: u16,
}

/// Largest value of a pitch-bend message.
pub const PITCH_BEND_MAX: u16 = 16383;

/// Parses one complete MIDI message (as delivered by midir). Note On with velocity 0 is
/// reported as Note Off. Everything else (SysEx, clock, aftertouch…) → `None`.
pub fn parse(bytes: &[u8]) -> Option<MidiEvent> {
    let status = *bytes.first()?;
    if !(0x80..0xF0).contains(&status) {
        return None;
    }
    let channel = (status & 0x0F) + 1;
    let d1 = bytes.get(1).copied().filter(|b| *b < 0x80);
    let d2 = bytes.get(2).copied().filter(|b| *b < 0x80);
    let (kind, number, value) = match status & 0xF0 {
        0x80 => (MidiMessageKind::NoteOff, d1?, u16::from(d2?)),
        0x90 => {
            let (n, v) = (d1?, d2?);
            if v == 0 {
                (MidiMessageKind::NoteOff, n, 0)
            } else {
                (MidiMessageKind::NoteOn, n, u16::from(v))
            }
        }
        0xB0 => (MidiMessageKind::ControlChange, d1?, u16::from(d2?)),
        0xC0 => (MidiMessageKind::ProgramChange, d1?, 0),
        // LSB first, then MSB (14 bits).
        0xE0 => (
            MidiMessageKind::PitchBend,
            0,
            u16::from(d1?) | (u16::from(d2?) << 7),
        ),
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
            MidiMessageKind::PitchBend => (None, None, None),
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

    /// Value scaled to `0.0…1.0` (7-bit or 14-bit).
    pub fn unit_value(&self) -> f64 {
        let max = if self.kind == MidiMessageKind::PitchBend {
            f64::from(PITCH_BEND_MAX)
        } else {
            127.0
        };
        (f64::from(self.value) / max).clamp(0.0, 1.0)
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
    /// 14-bit value 0…16383 (motorised fader feedback).
    PitchBend {
        channel: u8,
        value: u16,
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
            MidiOut::PitchBend { channel, value } => {
                if value > PITCH_BEND_MAX {
                    return Err(MidiOutError::Data(u8::MAX));
                }
                (
                    0xE0,
                    channel,
                    vec![(value & 0x7F) as u8, ((value >> 7) & 0x7F) as u8],
                )
            }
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
        // Pitch bend: LSB, MSB → 14 bits.
        assert_eq!(parse(&[0xE0, 0, 64]), ev(PitchBend, 1, 0, 8192));
        assert_eq!(parse(&[0xE5, 0x7F, 0x7F]), ev(PitchBend, 6, 0, 16383));
        assert_eq!(parse(&[0xE0, 0, 0]), ev(PitchBend, 1, 0, 0));
        assert!((parse(&[0xE0, 0x7F, 0x7F]).unwrap().unit_value() - 1.0).abs() < 1e-12);
        assert!((parse(&[0xB0, 7, 127]).unwrap().unit_value() - 1.0).abs() < 1e-12);
        assert_eq!(
            parse(&[0xE1, 1, 2]).unwrap().to_source(None),
            ControlSource::Midi {
                msg: PitchBend,
                channel: Some(2),
                note: None,
                controller: None,
                program: None,
                device: None
            }
        );
        for junk in [
            &[][..],
            &[0x40],
            &[0xF8],
            &[0xF0, 1, 2, 0xF7],
            &[0x90, 60],
            &[0x90, 0x80, 1],
            &[0xE0, 0],
            &[0xE0, 0, 0x80],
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
        assert_eq!(
            MidiOut::PitchBend {
                channel: 1,
                value: 8192
            }
            .to_bytes(),
            Ok(vec![0xE0, 0, 64])
        );
        assert!(
            MidiOut::PitchBend {
                channel: 1,
                value: 16384
            }
            .to_bytes()
            .is_err()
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
        for bytes in [
            [0x90u8, 1, 2],
            [0xB3, 4, 5],
            [0x8A, 6, 7],
            [0xE2, 0x11, 0x55],
        ] {
            let ev = parse(&bytes).unwrap();
            let out = match ev.kind {
                MidiMessageKind::NoteOn => MidiOut::NoteOn {
                    channel: ev.channel,
                    note: ev.number,
                    velocity: ev.value as u8,
                },
                MidiMessageKind::NoteOff => MidiOut::NoteOff {
                    channel: ev.channel,
                    note: ev.number,
                    velocity: ev.value as u8,
                },
                MidiMessageKind::ControlChange => MidiOut::ControlChange {
                    channel: ev.channel,
                    controller: ev.number,
                    value: ev.value as u8,
                },
                MidiMessageKind::ProgramChange => MidiOut::ProgramChange {
                    channel: ev.channel,
                    program: ev.number,
                },
                MidiMessageKind::PitchBend => MidiOut::PitchBend {
                    channel: ev.channel,
                    value: ev.value,
                },
            };
            assert_eq!(out.to_bytes().unwrap(), bytes.to_vec());
        }
    }
}

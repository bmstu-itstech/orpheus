//! CTL-12 / CTL-21: outgoing control messages of `control` cues.

use sd_engine::ControlOut;
use sd_engine::params::ControlMessage;
use sd_io_control::midi::{MidiOut, MidiOutputs};
use sd_io_control::osc::{osc_arg_from_json, send_osc};

#[derive(Debug)]
pub struct IoControlOut {
    midi: MidiOutputs,
}

impl IoControlOut {
    pub fn new() -> Self {
        Self {
            midi: MidiOutputs::new("Orpheus"),
        }
    }
}

impl Default for IoControlOut {
    fn default() -> Self {
        Self::new()
    }
}

fn midi_message(msg: &str, channel: u8, d1: u8, d2: u8) -> Result<MidiOut, String> {
    Ok(match msg {
        "note_on" => MidiOut::NoteOn {
            channel,
            note: d1,
            velocity: d2,
        },
        "note_off" => MidiOut::NoteOff {
            channel,
            note: d1,
            velocity: d2,
        },
        "control_change" | "cc" => MidiOut::ControlChange {
            channel,
            controller: d1,
            value: d2,
        },
        "program_change" | "pc" => MidiOut::ProgramChange {
            channel,
            program: d1,
        },
        other => return Err(format!("unknown MIDI message type `{other}`")),
    })
}

impl ControlOut for IoControlOut {
    fn send(&mut self, msg: &ControlMessage) -> Result<(), String> {
        match msg {
            ControlMessage::Osc {
                target,
                address,
                args,
            } => {
                let args = args
                    .iter()
                    .map(|a| {
                        osc_arg_from_json(a).ok_or_else(|| format!("unsupported OSC argument {a}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                send_osc(target, address, args).map_err(|e| e.to_string())
            }
            ControlMessage::Midi {
                port,
                msg,
                channel,
                data1,
                data2,
            } => {
                let m = midi_message(msg, *channel, *data1, *data2)?;
                self.midi.send(port, &m).map_err(|e| e.to_string())
            }
            ControlMessage::Http { url, .. } => Err(format!(
                "HTTP control messages are not supported yet ({url})"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctl_21_midi_message_mapping() {
        assert_eq!(
            midi_message("cc", 1, 7, 100).unwrap(),
            MidiOut::ControlChange {
                channel: 1,
                controller: 7,
                value: 100
            }
        );
        assert!(midi_message("sysex", 1, 0, 0).is_err());
    }

    #[test]
    fn ctl_12_osc_send_to_local_socket() {
        let sock = match std::net::UdpSocket::bind("127.0.0.1:0") {
            Ok(s) => s,
            Err(e)
                if e.raw_os_error() == Some(1)
                    || e.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                eprintln!("skipping ctl_12: UDP socket bind not permitted in sandbox: {e}");
                return;
            }
            Err(e) => panic!("failed to bind: {e}"),
        };
        let target = sock.local_addr().unwrap().to_string();
        let mut out = IoControlOut::new();
        if let Err(e) = out.send(&ControlMessage::Osc {
            target,
            address: "/x".into(),
            args: vec![serde_json::json!(1)],
        }) {
            if e.to_string().contains("Operation not permitted") {
                eprintln!("skipping ctl_12: UDP send not permitted in sandbox: {e}");
                return;
            }
            panic!("send failed: {e}");
        }
        let mut buf = [0u8; 256];
        sock.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let n = sock.recv(&mut buf).unwrap();
        assert!(n > 0);
    }
}

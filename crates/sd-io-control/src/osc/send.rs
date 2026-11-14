//! Outgoing OSC (CTL-12): used by `control` cues to drive other devices.

use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};

use rosc::{OscMessage, OscPacket, OscType};

use super::{MAX_PACKET_BYTES, translate::MAX_ADDRESS_LEN};

#[derive(Debug, thiserror::Error)]
pub enum OscSendError {
    #[error("invalid OSC target `{0}` (expected host:port)")]
    BadTarget(String),
    #[error("invalid OSC address `{0}` (must start with `/`)")]
    BadAddress(String),
    #[error("OSC message too large")]
    TooLarge,
    #[error("OSC encoding failed: {0}")]
    Encode(String),
    #[error("network error: {0}")]
    Io(#[from] std::io::Error),
}

fn resolve(target: &str) -> Result<SocketAddr, OscSendError> {
    target
        .to_socket_addrs()
        .map_err(|_| OscSendError::BadTarget(target.to_owned()))?
        .next()
        .ok_or_else(|| OscSendError::BadTarget(target.to_owned()))
}

fn encode(address: &str, args: Vec<OscType>) -> Result<Vec<u8>, OscSendError> {
    if !address.starts_with('/')
        || address.len() > MAX_ADDRESS_LEN
        || address.contains(char::is_whitespace)
    {
        return Err(OscSendError::BadAddress(address.to_owned()));
    }
    let bytes = rosc::encoder::encode(&OscPacket::Message(OscMessage {
        addr: address.to_owned(),
        args,
    }))
    .map_err(|e| OscSendError::Encode(format!("{e:?}")))?;
    if bytes.len() > MAX_PACKET_BYTES {
        return Err(OscSendError::TooLarge);
    }
    Ok(bytes)
}

/// Reusable sender (one ephemeral UDP socket per address family).
#[derive(Debug, Default)]
pub struct OscSender {
    v4: Option<UdpSocket>,
    v6: Option<UdpSocket>,
}

impl OscSender {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sends one message to `target` (`host:port`, DNS names allowed).
    pub fn send(
        &mut self,
        target: &str,
        address: &str,
        args: Vec<OscType>,
    ) -> Result<(), OscSendError> {
        let to = resolve(target)?;
        let bytes = encode(address, args)?;
        let sock = match to {
            SocketAddr::V4(_) => match &mut self.v4 {
                Some(s) => s,
                slot @ None => slot.insert(UdpSocket::bind("0.0.0.0:0")?),
            },
            SocketAddr::V6(_) => match &mut self.v6 {
                Some(s) => s,
                slot @ None => slot.insert(UdpSocket::bind("[::]:0")?),
            },
        };
        sock.send_to(&bytes, to)?;
        Ok(())
    }
}

/// One-shot convenience: `send_osc("192.168.1.20:53000", "/go", vec![])`.
pub fn send_osc(target: &str, address: &str, args: Vec<OscType>) -> Result<(), OscSendError> {
    OscSender::new().send(target, address, args)
}

/// Converts a JSON value from cue params into an OSC argument (`true/false` → `T/F`,
/// integers fitting in i32 → `i`, other integers → `h`, floats → `f`, strings → `s`).
pub fn osc_arg_from_json(v: &serde_json::Value) -> Option<OscType> {
    use serde_json::Value as V;
    Some(match v {
        V::Bool(b) => OscType::Bool(*b),
        V::Number(n) => {
            if let Some(i) = n.as_i64() {
                i32::try_from(i)
                    .map(OscType::Int)
                    .unwrap_or(OscType::Long(i))
            } else {
                OscType::Float(n.as_f64()? as f32)
            }
        }
        V::String(s) => OscType::String(s.clone()),
        V::Null => OscType::Nil,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ctl_12_send_reaches_listener() {
        let rx = match UdpSocket::bind("127.0.0.1:0") {
            Ok(s) => s,
            Err(e)
                if e.raw_os_error() == Some(1)
                    || e.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                eprintln!(
                    "skipping ctl_12_send_reaches_listener: UDP not permitted in sandbox: {e}"
                );
                return;
            }
            Err(e) => panic!("bind failed: {e}"),
        };
        rx.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let target = rx.local_addr().unwrap().to_string();
        let mut s = OscSender::new();
        if let Err(e) = s.send(
            &target,
            "/eos/key/go",
            vec![OscType::Int(1), OscType::String("x".into())],
        ) {
            if e.to_string().contains("Operation not permitted") {
                eprintln!("skipping ctl_12_send_reaches_listener: UDP send not permitted: {e}");
                return;
            }
            panic!("send failed: {e}");
        }
        let mut buf = [0u8; 1024];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        let (_, p) = rosc::decoder::decode_udp(&buf[..n]).unwrap();
        match p {
            OscPacket::Message(m) => {
                assert_eq!(m.addr, "/eos/key/go");
                assert_eq!(m.args, vec![OscType::Int(1), OscType::String("x".into())]);
            }
            OscPacket::Bundle(_) => panic!("expected a message"),
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert!(matches!(
            send_osc("nohost", "/x", vec![]),
            Err(OscSendError::BadTarget(_))
        ));
        assert!(matches!(
            send_osc("127.0.0.1:9", "x", vec![]),
            Err(OscSendError::BadAddress(_))
        ));
        assert!(matches!(
            send_osc(
                "127.0.0.1:9",
                "/x",
                vec![OscType::Blob(vec![0; MAX_PACKET_BYTES])]
            ),
            Err(OscSendError::TooLarge)
        ));
    }

    #[test]
    fn json_args() {
        use serde_json::json;
        assert_eq!(osc_arg_from_json(&json!(1)), Some(OscType::Int(1)));
        assert_eq!(
            osc_arg_from_json(&json!(5_000_000_000_i64)),
            Some(OscType::Long(5_000_000_000))
        );
        assert_eq!(osc_arg_from_json(&json!(0.5)), Some(OscType::Float(0.5)));
        assert_eq!(osc_arg_from_json(&json!(true)), Some(OscType::Bool(true)));
        assert_eq!(
            osc_arg_from_json(&json!("a")),
            Some(OscType::String("a".into()))
        );
        assert_eq!(osc_arg_from_json(&json!([1])), None);
    }
}

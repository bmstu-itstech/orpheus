//! `Content-Length` framing (LSP style, Appendix B.2):
//!
//! ```text
//! Content-Length: 52\r\n
//! \r\n
//! {"jsonrpc":"2.0","method":"log","params":{…}}
//! ```
//!
//! [`FrameReader`] is a pure decoder over any [`BufRead`]; it never allocates more than
//! `max_frame` bytes for a body (PLG-21) and recovers from garbage where possible, so a
//! misbehaving plugin produces errors, not a crashed host.

use std::io::{self, BufRead, Read, Write};

/// Default maximum body size: 4 MiB.
pub const DEFAULT_MAX_FRAME: usize = 4 * 1024 * 1024;
/// Maximum length of one header line.
pub const MAX_HEADER_LINE: usize = 1024;
/// Maximum number of header lines per frame.
pub const MAX_HEADERS: usize = 16;
/// Bodies larger than `max_frame` but below this are skipped (recoverable); larger ones are
/// fatal because skipping them would mean reading unbounded data.
pub const MAX_SKIPPABLE: usize = 64 * 1024 * 1024;

/// Framing failure.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// Stream closed cleanly between frames.
    #[error("end of stream")]
    Eof,
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    /// Bad header block; the decoder resynchronised at the next blank line (recoverable).
    #[error("bad frame header: {0}")]
    BadHeader(String),
    /// Body longer than allowed; it was skipped (recoverable).
    #[error("frame of {0} bytes exceeds the limit of {1} bytes")]
    TooLarge(usize, usize),
    /// Unrecoverable protocol violation (giant frame, truncated body, endless header).
    #[error("fatal framing error: {0}")]
    Fatal(String),
}

impl FrameError {
    /// Whether the reader can continue with the next frame.
    pub fn is_recoverable(&self) -> bool {
        matches!(self, Self::BadHeader(_) | Self::TooLarge(..))
    }
}

/// Writes one frame and flushes.
pub fn write_frame<W: Write>(w: &mut W, body: &[u8]) -> io::Result<()> {
    write!(w, "Content-Length: {}\r\n\r\n", body.len())?;
    w.write_all(body)?;
    w.flush()
}

/// Encodes one frame into a buffer.
pub fn encode_frame(body: &[u8]) -> Vec<u8> {
    let mut v = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    v.extend_from_slice(body);
    v
}

/// Frame decoder.
#[derive(Debug)]
pub struct FrameReader<R> {
    inner: R,
    max_frame: usize,
}

impl<R: BufRead> FrameReader<R> {
    pub fn new(inner: R) -> Self {
        Self::with_limit(inner, DEFAULT_MAX_FRAME)
    }

    pub fn with_limit(inner: R, max_frame: usize) -> Self {
        Self { inner, max_frame }
    }

    pub fn get_ref(&self) -> &R {
        &self.inner
    }

    /// Reads one header line (without CRLF) with a length bound. `Ok(None)` = EOF before any
    /// byte.
    fn read_line(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        let mut line = Vec::new();
        loop {
            let buf = self.inner.fill_buf()?;
            if buf.is_empty() {
                return if line.is_empty() {
                    Ok(None)
                } else {
                    Err(FrameError::Fatal("stream ended inside a header".into()))
                };
            }
            let (take, done) = match buf.iter().position(|&b| b == b'\n') {
                Some(i) => (i + 1, true),
                None => (buf.len(), false),
            };
            if line.len() + take > MAX_HEADER_LINE {
                return Err(FrameError::Fatal(format!(
                    "header line longer than {MAX_HEADER_LINE} bytes"
                )));
            }
            line.extend_from_slice(&buf[..take]);
            self.inner.consume(take);
            if done {
                while matches!(line.last(), Some(b'\n' | b'\r')) {
                    line.pop();
                }
                return Ok(Some(line));
            }
        }
    }

    /// Reads the next frame body.
    pub fn read_frame(&mut self) -> Result<Vec<u8>, FrameError> {
        let mut length: Option<usize> = None;
        let mut bad: Option<String> = None;
        let mut count = 0usize;
        loop {
            let Some(line) = self.read_line()? else {
                return if count == 0 {
                    Err(FrameError::Eof)
                } else {
                    Err(FrameError::Fatal("stream ended inside a header".into()))
                };
            };
            if line.is_empty() {
                if count == 0 {
                    continue; // tolerate stray blank lines between frames
                }
                break;
            }
            count += 1;
            if count > MAX_HEADERS {
                return Err(FrameError::Fatal("too many header lines".into()));
            }
            let text = String::from_utf8_lossy(&line);
            match text.split_once(':') {
                Some((k, v)) if k.trim().eq_ignore_ascii_case("content-length") => {
                    match v.trim().parse::<usize>() {
                        Ok(n) if length.is_none() => length = Some(n),
                        Ok(_) => bad = Some("duplicate Content-Length".into()),
                        Err(_) => bad = Some(format!("invalid Content-Length `{}`", v.trim())),
                    }
                }
                Some((k, _)) if k.trim().eq_ignore_ascii_case("content-type") => {}
                Some((k, _)) if !k.trim().is_empty() && k.is_ascii() => {} // ignore unknown
                _ => bad = Some(format!("garbage header `{}`", truncate(&text, 60))),
            }
        }
        if let Some(b) = bad {
            return Err(FrameError::BadHeader(b));
        }
        let len = length.ok_or_else(|| FrameError::BadHeader("missing Content-Length".into()))?;
        if len > self.max_frame {
            if len > MAX_SKIPPABLE {
                return Err(FrameError::Fatal(format!("frame of {len} bytes")));
            }
            let skipped = io::copy(&mut (&mut self.inner).take(len as u64), &mut io::sink())?;
            if skipped < len as u64 {
                return Err(FrameError::Fatal("stream ended inside a body".into()));
            }
            return Err(FrameError::TooLarge(len, self.max_frame));
        }
        let mut body = vec![0u8; len];
        self.inner.read_exact(&mut body).map_err(|e| {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                FrameError::Fatal("stream ended inside a body".into())
            } else {
                FrameError::Io(e)
            }
        })?;
        Ok(body)
    }
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;

    fn reader(bytes: &[u8]) -> FrameReader<&[u8]> {
        FrameReader::with_limit(bytes, 1024)
    }

    #[test]
    fn roundtrip_two_frames() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"{\"a\":1}").unwrap();
        write_frame(&mut buf, b"[]").unwrap();
        let mut r = reader(&buf);
        assert_eq!(r.read_frame().unwrap(), b"{\"a\":1}");
        assert_eq!(r.read_frame().unwrap(), b"[]");
        assert!(matches!(r.read_frame(), Err(FrameError::Eof)));
    }

    #[test]
    fn content_type_and_case() {
        let data = b"content-length: 2\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{}";
        assert_eq!(reader(data).read_frame().unwrap(), b"{}");
        let data = b"Content-Length: 2\n\n{}"; // bare LF tolerated
        assert_eq!(reader(data).read_frame().unwrap(), b"{}");
    }

    #[test]
    fn plg_21_too_large_is_skipped_and_reader_recovers() {
        let mut buf = format!("Content-Length: 2000\r\n\r\n{}", "x".repeat(2000)).into_bytes();
        buf.extend(encode_frame(b"{}"));
        let mut r = reader(&buf);
        let e = r.read_frame().unwrap_err();
        assert!(matches!(e, FrameError::TooLarge(2000, 1024)) && e.is_recoverable());
        assert_eq!(r.read_frame().unwrap(), b"{}");
    }

    #[test]
    fn garbage_recovers_at_next_frame() {
        let mut buf = b"hello world\r\n\r\n".to_vec();
        buf.extend(encode_frame(b"{}"));
        let mut r = reader(&buf);
        assert!(r.read_frame().unwrap_err().is_recoverable());
        assert_eq!(r.read_frame().unwrap(), b"{}");
    }

    #[test]
    fn fatal_cases() {
        let long = vec![b'x'; 5000];
        assert!(matches!(
            reader(&long).read_frame(),
            Err(FrameError::Fatal(_))
        ));
        assert!(matches!(
            reader(b"Content-Length: 10\r\n\r\n{}").read_frame(),
            Err(FrameError::Fatal(_))
        ));
        assert!(matches!(
            reader(b"Content-Length: 999999999999\r\n\r\n").read_frame(),
            Err(FrameError::Fatal(_))
        ));
    }

    proptest! {
        #[test]
        fn never_panics_on_random_input(data in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let mut r = reader(&data);
            for _ in 0..16 {
                match r.read_frame() {
                    Ok(_) => {}
                    Err(e) if e.is_recoverable() => {}
                    Err(_) => break,
                }
            }
        }

        #[test]
        fn roundtrip_any_body(body in proptest::collection::vec(any::<u8>(), 0..1024)) {
            let enc = encode_frame(&body);
            prop_assert_eq!(reader(&enc).read_frame().unwrap(), body);
        }
    }
}

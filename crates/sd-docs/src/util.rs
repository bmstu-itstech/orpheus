//! Small helpers: hashing, unique directories, atomic writes, child processes with a deadline.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::error::DocsError;
use crate::platform;

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

pub(crate) fn sha256_bytes(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// SHA-256 of a file, streaming; aborts with [`DocsError::Cancelled`] when `cancel` is set.
pub(crate) fn sha256_file(path: &Path, cancel: &AtomicBool) -> Result<String, DocsError> {
    let mut f = File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DocsError::NotFound(path.to_owned()),
        _ => DocsError::from(e),
    })?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DocsError::Cancelled);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

/// Stage and fingerprint the same byte stream, enforcing the size budget.
pub(crate) fn copy_hashed(
    src: &mut impl Read,
    dst: &Path,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<(u64, String), DocsError> {
    let mut out = File::create(dst)?;
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buf = vec![0; 65536];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DocsError::Cancelled);
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err(DocsError::TooLarge { size: total, limit });
        }
        out.write_all(&buf[..n])?;
        hash.update(&buf[..n]);
    }
    Ok((total, hex(&hash.finalize())))
}

/// A fresh, empty directory `parent/<prefix>-<pid>-<n>-<nanos>`.
pub(crate) fn unique_dir(parent: &Path, prefix: &str) -> Result<PathBuf, DocsError> {
    static N: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(parent)?;
    for _ in 0..16 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let p = parent.join(format!(
            "{prefix}-{}-{}-{nanos}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(DocsError::Io(
        "cannot create a unique temporary directory".into(),
    ))
}

/// Write via a temporary file + rename, so readers never see a half-written file.
pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<(), DocsError> {
    let dir = path
        .parent()
        .ok_or_else(|| DocsError::Io("path without parent".into()))?;
    std::fs::create_dir_all(dir)?;
    static WRITE_ID: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id(),
        WRITE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// First bytes of a file (for magic checks).
pub(crate) fn read_head(path: &Path, n: usize) -> Result<Vec<u8>, DocsError> {
    let f = File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => DocsError::NotFound(path.to_owned()),
        _ => DocsError::from(e),
    })?;
    let mut buf = Vec::with_capacity(n);
    f.take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Does the file look like a PDF? (`%PDF-` within the first 1024 bytes, as readers accept.)
pub(crate) fn looks_like_pdf(head: &[u8]) -> bool {
    head.windows(5).take(1024).any(|w| w == b"%PDF-")
}

#[derive(Debug)]
pub(crate) enum WaitOutcome {
    Exited(ExitStatus),
    TimedOut,
    Cancelled,
}

/// Spawn `cmd` (stdin closed, stdout/stderr into the given files) and wait until it exits,
/// the deadline passes or `cancel` is set — in the latter two cases the whole process tree is
/// killed. `tick` is called about every 100 ms with the elapsed time.
pub(crate) fn run_with_deadline(
    mut cmd: Command,
    stdout: &Path,
    stderr: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
    tick: &mut dyn FnMut(Duration),
) -> Result<WaitOutcome, std::io::Error> {
    cmd.stdin(Stdio::null())
        .stdout(File::create(stdout)?)
        .stderr(File::create(stderr)?);
    platform::configure_child(&mut cmd);
    let mut child: Child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait()? {
            return Ok(WaitOutcome::Exited(st));
        }
        if cancel.load(Ordering::Relaxed) {
            platform::kill_tree(&mut child);
            return Ok(WaitOutcome::Cancelled);
        }
        let el = start.elapsed();
        if el >= timeout {
            platform::kill_tree(&mut child);
            return Ok(WaitOutcome::TimedOut);
        }
        tick(el);
        std::thread::sleep(Duration::from_millis(50).min(timeout.saturating_sub(el)));
    }
}

/// Last `max` bytes of a text file (diagnostics).
pub(crate) fn tail(path: &Path, max: usize) -> String {
    let data = std::fs::read(path).unwrap_or_default();
    let start = data.len().saturating_sub(max);
    String::from_utf8_lossy(&data[start..]).trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector_and_file() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f");
        std::fs::write(&p, b"abc").unwrap();
        let no = AtomicBool::new(false);
        assert_eq!(sha256_file(&p, &no).unwrap(), sha256_bytes(b"abc"));
        let yes = AtomicBool::new(true);
        assert_eq!(sha256_file(&p, &yes), Err(DocsError::Cancelled));
        assert!(matches!(
            sha256_file(&dir.path().join("x"), &no),
            Err(DocsError::NotFound(_))
        ));
    }

    #[test]
    fn pdf_magic() {
        assert!(looks_like_pdf(b"%PDF-1.7\n"));
        assert!(looks_like_pdf(b"\xEF\xBB\xBFjunk%PDF-1.4"));
        assert!(!looks_like_pdf(b"PK\x03\x04"));
    }

    #[cfg(unix)]
    #[test]
    fn sec_01_child_is_killed_on_timeout_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let (o, e) = (dir.path().join("o"), dir.path().join("e"));
        let no = AtomicBool::new(false);
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let t0 = Instant::now();
        let r =
            run_with_deadline(cmd, &o, &e, Duration::from_millis(200), &no, &mut |_| {}).unwrap();
        assert!(matches!(r, WaitOutcome::TimedOut));
        assert!(t0.elapsed() < Duration::from_secs(5));

        let yes = AtomicBool::new(true);
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let r = run_with_deadline(cmd, &o, &e, Duration::from_secs(30), &yes, &mut |_| {}).unwrap();
        assert!(matches!(r, WaitOutcome::Cancelled));

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo hi; echo err >&2"]);
        let r = run_with_deadline(cmd, &o, &e, Duration::from_secs(10), &no, &mut |_| {}).unwrap();
        assert!(matches!(r, WaitOutcome::Exited(s) if s.success()));
        assert_eq!(tail(&o, 100), "hi");
        assert_eq!(tail(&e, 100), "err");
    }
}

//! DAT-11 (P1): project lock file `.lock` against opening the same project in two instances.
//!
//! The lock is advisory: a JSON file `{pid, host, app_version, since}` created with
//! `create_new` (atomic "exists?" check). It is removed when the [`ProjectLock`] is dropped. A
//! stale lock (crashed instance) is reported as [`StorageError::Locked`] with the owner, and
//! the UI offers "open as copy" ([`crate::project::copy_project`]) or "break lock"
//! ([`ProjectLock::acquire_force`]). A lock left by a process that no longer exists on this
//! machine (crash, kill) is detected and taken over automatically ([`LockInfo::is_stale`]).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, StorageError};
use crate::fsutil;

pub const LOCK_FILE: &str = ".lock";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockInfo {
    pub pid: u32,
    pub host: String,
    pub app_version: String,
    pub since: String,
}

impl LockInfo {
    fn current() -> Self {
        Self {
            pid: std::process::id(),
            host: hostname(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            since: fsutil::now_rfc3339(),
        }
    }
    pub fn describe(&self) -> String {
        format!(
            "process {} on `{}` since {}",
            self.pid, self.host, self.since
        )
    }
}

impl LockInfo {
    /// The lock was written on this machine by a process that is no longer running.
    /// Locks from other hosts (shared/network folders) are never considered stale.
    pub fn is_stale(&self) -> bool {
        // "unknown-host": written by early dev builds that could not read the host name.
        (self.host == hostname() || self.host == "unknown-host")
            && self.pid != std::process::id()
            && !pid_alive(self.pid)
    }
}

fn hostname() -> String {
    static HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        ["HOSTNAME", "COMPUTERNAME"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .or_else(|| {
                let out = std::process::Command::new("hostname").output().ok()?;
                let h = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                (out.status.success() && !h.is_empty()).then_some(h)
            })
            .unwrap_or_else(|| "unknown-host".to_owned())
    })
    .clone()
}

/// Whether process `pid` exists. Errs on the side of "alive" when it cannot be determined.
fn pid_alive(pid: u32) -> bool {
    #[cfg(unix)]
    let out = std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::piped())
        .output();
    #[cfg(windows)]
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output();
    match out {
        #[cfg(unix)]
        // `kill -0` fails with "No such process" for a dead pid; any other failure (e.g. a
        // process of another user) means it exists.
        Ok(o) => {
            o.status.success()
                || !String::from_utf8_lossy(&o.stderr)
                    .to_lowercase()
                    .contains("no such process")
        }
        #[cfg(windows)]
        Ok(o) => String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()),
        Err(_) => true,
    }
}

/// Held lock; removes `.lock` on drop.
#[derive(Debug)]
pub struct ProjectLock {
    path: PathBuf,
    info: LockInfo,
}

impl ProjectLock {
    /// Acquires the lock or fails with [`StorageError::Locked`] describing the owner.
    pub fn acquire(root: &Path) -> Result<Self> {
        let path = root.join(LOCK_FILE);
        let info = LockInfo::current();
        let bytes = serde_json::to_vec_pretty(&info).map_err(|e| StorageError::json(&path, e))?;
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(&bytes)
                    .map_err(|e| StorageError::io(&path, e))?;
                f.sync_all().map_err(|e| StorageError::io(&path, e))?;
                Ok(Self { path, info })
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if let Some(old) = Self::read(root).filter(LockInfo::is_stale) {
                    tracing::warn!(
                        "taking over a stale project lock ({}): the process is gone",
                        old.describe()
                    );
                    fs::remove_file(&path).map_err(|e| StorageError::io(&path, e))?;
                    return Self::acquire(root);
                }
                let owner = Self::read(root)
                    .map(|i| i.describe())
                    .unwrap_or_else(|| "another Orpheus instance".to_owned());
                Err(StorageError::Locked { path, owner })
            }
            Err(e) => Err(StorageError::io(&path, e)),
        }
    }

    /// Breaks an existing (stale) lock and acquires it.
    pub fn acquire_force(root: &Path) -> Result<Self> {
        let path = root.join(LOCK_FILE);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(StorageError::io(&path, e)),
        }
        Self::acquire(root)
    }

    /// Current owner of the lock, if any.
    pub fn read(root: &Path) -> Option<LockInfo> {
        let bytes = fs::read(root.join(LOCK_FILE)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn info(&self) -> &LockInfo {
        &self.info
    }
}

impl Drop for ProjectLock {
    fn drop(&mut self) {
        // Only remove our own lock (it may have been broken and re-taken by someone else).
        if fs::read(&self.path)
            .ok()
            .and_then(|b| serde_json::from_slice::<LockInfo>(&b).ok())
            .as_ref()
            == Some(&self.info)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dat_11_stale_lock_of_dead_process_is_taken_over() {
        let d = tempfile::tempdir().unwrap();
        // A pid that cannot exist (beyond pid_max on Linux/macOS).
        let dead = LockInfo {
            pid: 99_999_999,
            host: hostname(),
            app_version: "0".into(),
            since: "2020-01-01T00:00:00Z".into(),
        };
        fs::write(d.path().join(LOCK_FILE), serde_json::to_vec(&dead).unwrap()).unwrap();
        assert!(dead.is_stale());
        let l = ProjectLock::acquire(d.path()).unwrap();
        assert_eq!(l.info().pid, std::process::id());
        // A lock from another machine is never broken automatically.
        drop(l);
        let foreign = LockInfo {
            host: "some-other-host".into(),
            ..dead
        };
        assert!(!foreign.is_stale());
        fs::write(
            d.path().join(LOCK_FILE),
            serde_json::to_vec(&foreign).unwrap(),
        )
        .unwrap();
        assert!(ProjectLock::acquire(d.path()).is_err());
    }

    #[test]
    fn dat_11_second_lock_fails_with_owner_and_drop_releases() {
        let d = tempfile::tempdir().unwrap();
        let l = ProjectLock::acquire(d.path()).unwrap();
        assert_eq!(l.info().pid, std::process::id());
        let err = ProjectLock::acquire(d.path()).unwrap_err();
        match &err {
            StorageError::Locked { owner, .. } => {
                assert!(owner.contains(&std::process::id().to_string()))
            }
            other => panic!("{other:?}"),
        }
        assert!(err.hint().contains("copy"));
        drop(l);
        assert!(!d.path().join(LOCK_FILE).exists());
        let _again = ProjectLock::acquire(d.path()).unwrap();
    }

    #[test]
    fn dat_11_force_breaks_stale_lock() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join(LOCK_FILE),
            b"{\"pid\":1,\"host\":\"x\",\"app_version\":\"0\",\"since\":\"t\"}",
        )
        .unwrap();
        assert!(ProjectLock::acquire(d.path()).is_err());
        assert_eq!(ProjectLock::read(d.path()).unwrap().pid, 1);
        let l = ProjectLock::acquire_force(d.path()).unwrap();
        assert_eq!(ProjectLock::read(d.path()).unwrap(), *l.info());
    }
}

//! DAT-11 (P1): project lock file `.lock` against opening the same project in two instances.
//!
//! The lock is advisory: a JSON file `{pid, host, app_version, since}` created with
//! `create_new` (atomic "exists?" check). It is removed when the [`ProjectLock`] is dropped. A
//! stale lock (crashed instance) is reported as [`StorageError::Locked`] with the owner, and
//! the UI offers "open as copy" ([`crate::project::copy_project`]) or "break lock"
//! ([`ProjectLock::acquire_force`]). Liveness of the owner pid is not checked (needs
//! platform code; TODO under `platform/*`).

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

fn hostname() -> String {
    ["HOSTNAME", "COMPUTERNAME", "HOST"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "unknown-host".to_owned())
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

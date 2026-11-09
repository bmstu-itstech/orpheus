//! DAT-09: content-addressed cache (`.cache/` in the project, or a global cache dir).
//!
//! * **Key** = SHA-256 of `(source file hash, handler id, handler version, variant)`, so a new
//!   handler version (e.g. a better waveform algorithm, a new LibreOffice) never reuses stale
//!   entries, and moving/renaming the source file keeps the cache valid.
//! * **Layout**: `<dir>/<handler>/<key[0..2]>/<key><.ext>`; every entry is a single file
//!   written atomically, so the whole folder can be deleted at any time.
//! * **Size limit** with LRU eviction: [`ContentCache::get`] bumps the entry's mtime (atime is
//!   unreliable with `noatime`/`relatime` mounts); [`ContentCache::evict`] deletes the least
//!   recently used entries until the total is under the limit.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::{Result, StorageError};
use crate::fsutil::{sha256_bytes, write_atomic};

/// Default limit (DAT-09): 5 GB.
pub const DEFAULT_CACHE_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheKey {
    handler: String,
    key: String,
    ext: String,
}

impl CacheKey {
    /// `content_sha256` — hash of the source file ([`crate::fsutil::sha256_file`]);
    /// `handler` — e.g. `"waveform"`, `"pdf-raster"`; `version` — bump on algorithm change;
    /// `variant` — parameters such as `"page=3;w=1920"`; `ext` — file extension of the entry.
    pub fn new(
        content_sha256: &str,
        handler: &str,
        version: &str,
        variant: &str,
        ext: &str,
    ) -> Self {
        let material = format!("{content_sha256}\0{handler}\0{version}\0{variant}");
        let handler: String = handler
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let ext: String = ext.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        Self {
            handler,
            key: sha256_bytes(material.as_bytes()),
            ext,
        }
    }
    pub fn as_str(&self) -> &str {
        &self.key
    }
}

#[derive(Debug, Clone)]
pub struct ContentCache {
    dir: PathBuf,
    limit: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvictReport {
    pub removed: usize,
    pub freed: u64,
    pub remaining: u64,
}

impl ContentCache {
    pub fn new(dir: impl Into<PathBuf>, limit_bytes: u64) -> Self {
        Self {
            dir: dir.into(),
            limit: limit_bytes,
        }
    }
    /// Cache inside a project folder (`<root>/.cache`).
    pub fn for_project(root: &Path, limit_bytes: u64) -> Self {
        Self::new(root.join(".cache"), limit_bytes)
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the entry lives (whether or not it exists).
    pub fn path_for(&self, key: &CacheKey) -> PathBuf {
        let name = if key.ext.is_empty() {
            key.key.clone()
        } else {
            format!("{}.{}", key.key, key.ext)
        };
        self.dir.join(&key.handler).join(&key.key[..2]).join(name)
    }

    /// Returns the entry path if present and marks it as recently used.
    pub fn get(&self, key: &CacheKey) -> Option<PathBuf> {
        let p = self.path_for(key);
        if !p.is_file() {
            return None;
        }
        if let Ok(f) = fs::File::options().write(true).open(&p) {
            let _ = f.set_modified(SystemTime::now());
        }
        Some(p)
    }

    /// Stores bytes atomically and returns the entry path.
    pub fn put(&self, key: &CacheKey, bytes: &[u8]) -> Result<PathBuf> {
        let p = self.path_for(key);
        write_atomic(&p, bytes)?;
        Ok(p)
    }

    /// Total size of all entries.
    pub fn total_size(&self) -> u64 {
        self.entries().iter().map(|e| e.1).sum()
    }

    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
            let Ok(rd) = fs::read_dir(dir) else { return };
            for e in rd.flatten() {
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    walk(&e.path(), out);
                } else if meta.is_file() && !e.file_name().to_string_lossy().starts_with('.') {
                    let used = meta
                        .modified()
                        .or_else(|_| meta.accessed())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    out.push((e.path(), meta.len(), used));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, &mut out);
        out
    }

    /// LRU eviction down to the configured limit.
    pub fn evict(&self) -> Result<EvictReport> {
        let mut entries = self.entries();
        let mut total: u64 = entries.iter().map(|e| e.1).sum();
        entries.sort_by_key(|e| e.2);
        let mut report = EvictReport::default();
        for (path, size, _) in entries {
            if total <= self.limit {
                break;
            }
            fs::remove_file(&path).map_err(|e| StorageError::io(&path, e))?;
            total -= size;
            report.removed += 1;
            report.freed += size;
        }
        report.remaining = total;
        Ok(report)
    }

    /// Deletes the whole cache (always safe).
    pub fn clear(&self) -> Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StorageError::io(&self.dir, e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dat_09_key_depends_on_content_and_handler_version() {
        let a = CacheKey::new("abc", "waveform", "1", "", "bin");
        assert_eq!(a, CacheKey::new("abc", "waveform", "1", "", "bin"));
        assert_ne!(a, CacheKey::new("abc", "waveform", "2", "", "bin"));
        assert_ne!(a, CacheKey::new("abd", "waveform", "1", "", "bin"));
        assert_ne!(a, CacheKey::new("abc", "waveform", "1", "page=2", "bin"));
    }

    #[test]
    fn dat_09_put_get_clear() {
        let d = tempfile::tempdir().unwrap();
        let c = ContentCache::for_project(d.path(), DEFAULT_CACHE_LIMIT);
        let k = CacheKey::new("h", "pdf-raster", "1", "page=1", "png");
        assert!(c.get(&k).is_none());
        let p = c.put(&k, b"png").unwrap();
        assert!(p.starts_with(d.path().join(".cache/pdf-raster")));
        assert_eq!(c.get(&k).unwrap(), p);
        assert_eq!(c.total_size(), 3);
        c.clear().unwrap();
        assert!(c.get(&k).is_none());
        c.clear().unwrap();
    }

    #[test]
    fn dat_09_lru_eviction_keeps_recently_used() {
        let d = tempfile::tempdir().unwrap();
        let c = ContentCache::new(d.path().join("c"), 25);
        let keys: Vec<_> = (0..4)
            .map(|i| CacheKey::new(&format!("h{i}"), "t", "1", "", ""))
            .collect();
        let base = SystemTime::now() - Duration::from_secs(1000);
        for (i, k) in keys.iter().enumerate() {
            let p = c.put(k, &[0u8; 10]).unwrap();
            let f = fs::File::options().write(true).open(&p).unwrap();
            f.set_modified(base + Duration::from_secs(i as u64 * 10))
                .unwrap();
        }
        // Touch the oldest one → it becomes most recently used.
        assert!(c.get(&keys[0]).is_some());
        let r = c.evict().unwrap();
        assert_eq!(r.removed, 2);
        assert_eq!(r.remaining, 20);
        assert!(c.get(&keys[0]).is_some());
        assert!(c.get(&keys[1]).is_none());
        assert!(c.get(&keys[2]).is_none());
        assert!(c.get(&keys[3]).is_some());
    }
}

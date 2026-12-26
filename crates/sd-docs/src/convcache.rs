//! DOC-05: on-disk cache of converted presentations, keyed by
//! (SHA-256 of the source file, converter version, handler version).
//!
//! Layout under the caller-supplied cache directory:
//! ```text
//! <cache>/pptx/<sha256>/<converter-version>-h<HANDLER_VERSION>/document.pdf
//!                                                           .../info.json
//! <cache>/hash-memo/<sha256(path|size|mtime)>   → sha256 of the content (fast re-open)
//! <cache>/lo-profile/                           → dedicated LibreOffice profile
//! <cache>/tmp/                                  → per-conversion work directories
//! ```

use std::path::{Path, PathBuf};

use sd_core::engines::DocInfo;
use serde::{Deserialize, Serialize};

use crate::HANDLER_VERSION;
use crate::error::DocsError;
use crate::util;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CachedInfo {
    #[serde(default)]
    slide_ids: Vec<u32>,
    handler_version: u32,
    converter_version: String,
    source_sha256: String,
    pages: u32,
    page_sizes: Vec<(f32, f32)>,
    notes: Vec<String>,
    warnings: Vec<String>,
}

/// A cache hit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CachedDoc {
    pub pdf: PathBuf,
    pub info: DocInfo,
}

#[derive(Debug, Clone)]
pub(crate) struct ConversionCache {
    root: PathBuf,
}

fn sanitize(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if t.is_empty() { "unknown".into() } else { t }
}

impl ConversionCache {
    /// Still pages are usable during media preparation, but are never a complete-deck hit.
    pub fn stills(&self) -> Self {
        Self::new(self.root.join("stills"))
    }
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn profile_dir(&self) -> PathBuf {
        self.root.join("lo-profile")
    }

    pub fn tmp_dir(&self) -> PathBuf {
        self.root.join("tmp")
    }

    fn sha_dir(&self, sha: &str) -> PathBuf {
        self.root.join("pptx").join(sanitize(sha))
    }

    fn entry_dir(&self, sha: &str, converter_version: &str) -> PathBuf {
        self.sha_dir(sha).join(format!(
            "{}-h{HANDLER_VERSION}",
            sanitize(converter_version)
        ))
    }

    fn read_entry(dir: &Path, sha: &str) -> Option<CachedDoc> {
        let pdf = dir.join("document.pdf");
        if !pdf.is_file() {
            return None;
        }
        let text = std::fs::read_to_string(dir.join("info.json")).ok()?;
        let ci: CachedInfo = serde_json::from_str(&text).ok()?;
        if ci.handler_version != HANDLER_VERSION
            || ci.source_sha256 != sha
            || ci.page_sizes.len() != ci.pages as usize
        {
            return None;
        }
        Some(CachedDoc {
            pdf,
            info: DocInfo {
                slide_ids: ci.slide_ids,
                pages: ci.pages,
                page_sizes: ci.page_sizes,
                notes: ci.notes,
                warnings: ci.warnings,
            },
        })
    }

    /// Exact lookup; with `converter_version = None` (converter unavailable) any entry for the
    /// same content and handler version is accepted (newest first).
    pub fn lookup(&self, sha: &str, converter_version: Option<&str>) -> Option<CachedDoc> {
        if let Some(v) = converter_version {
            return Self::read_entry(&self.entry_dir(sha, v), sha);
        }
        let suffix = format!("-h{HANDLER_VERSION}");
        let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(self.sha_dir(sha))
            .ok()?
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(&suffix))
            .map(|e| {
                let t = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                (t, e.path())
            })
            .collect();
        dirs.sort();
        dirs.into_iter()
            .rev()
            .find_map(|(_, d)| Self::read_entry(&d, sha))
    }

    /// Move the converted PDF into the cache and record its info.
    pub fn store(
        &self,
        sha: &str,
        converter_version: &str,
        pdf: &Path,
        info: &DocInfo,
    ) -> Result<CachedDoc, DocsError> {
        let dir = self.entry_dir(sha, converter_version);
        std::fs::create_dir_all(&dir)?;
        let dst = dir.join("document.pdf");
        if let Some(movies) = pdf
            .parent()
            .map(|p| p.join("movies"))
            .filter(|p| p.is_dir())
        {
            for entry in std::fs::read_dir(movies)? {
                let entry = entry?;
                std::fs::rename(entry.path(), dir.join(entry.file_name()))?;
            }
        }
        if std::fs::rename(pdf, &dst).is_err() {
            // different file system
            let tmp = dir.join(".document.pdf.tmp");
            std::fs::copy(pdf, &tmp)?;
            std::fs::rename(&tmp, &dst)?;
        }
        let ci = CachedInfo {
            slide_ids: info.slide_ids.clone(),
            handler_version: HANDLER_VERSION,
            converter_version: converter_version.to_owned(),
            source_sha256: sha.to_owned(),
            pages: info.pages,
            page_sizes: info.page_sizes.clone(),
            notes: info.notes.clone(),
            warnings: info.warnings.clone(),
        };
        let json =
            serde_json::to_vec_pretty(&ci).map_err(|e| DocsError::Internal(e.to_string()))?;
        util::write_atomic(&dir.join("info.json"), &json)?;
        Ok(CachedDoc {
            pdf: dst,
            info: info.clone(),
        })
    }

    pub(crate) fn memo_key(path: &Path) -> Option<PathBuf> {
        let canon = std::fs::canonicalize(path).ok()?;
        let meta = std::fs::metadata(&canon).ok()?;
        let mtime = meta
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let id = format!("{}|{}|{mtime}", canon.to_string_lossy(), meta.len());
        Some(PathBuf::from(util::sha256_bytes(id.as_bytes())))
    }

    /// Content hash remembered for (path, size, mtime) — avoids re-hashing on re-open.
    pub fn memo_get(&self, path: &Path) -> Option<String> {
        let k = Self::memo_key(path)?;
        let s = std::fs::read_to_string(self.root.join("hash-memo").join(k)).ok()?;
        let s = s.trim();
        (s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())).then(|| s.to_owned())
    }

    pub fn memo_put(&self, path: &Path, sha: &str) {
        self.memo_put_key(Self::memo_key(path), sha)
    }

    pub fn memo_put_key(&self, key: Option<PathBuf>, sha: &str) {
        if let Some(k) = key {
            if let Err(e) = util::write_atomic(&self.root.join("hash-memo").join(k), sha.as_bytes())
            {
                tracing::warn!(error = %e, "cannot write hash memo");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(pages: u32) -> DocInfo {
        DocInfo {
            slide_ids: vec![],
            pages,
            page_sizes: vec![(720.0, 405.0); pages as usize],
            notes: vec![String::new(); pages as usize],
            warnings: vec!["w".into()],
        }
    }

    #[test]
    fn doc_05_store_and_lookup_by_sha_and_versions() {
        let dir = tempfile::tempdir().unwrap();
        let c = ConversionCache::new(dir.path().to_owned());
        let sha = util::sha256_bytes(b"deck");
        assert!(c.lookup(&sha, Some("7.6.1.2")).is_none());
        let src = dir.path().join("x.pdf");
        std::fs::write(&src, b"%PDF-1.4 fake").unwrap();
        let stored = c.store(&sha, "7.6.1.2", &src, &info(2)).unwrap();
        assert!(stored.pdf.is_file());
        let hit = c.lookup(&sha, Some("7.6.1.2")).unwrap();
        assert_eq!(hit.info, info(2));
        // different LibreOffice version → miss
        assert!(c.lookup(&sha, Some("24.2.0.1")).is_none());
        // converter unavailable → any version
        assert_eq!(c.lookup(&sha, None).unwrap().info.pages, 2);
        // different content → miss
        assert!(c.lookup(&util::sha256_bytes(b"other"), None).is_none());
    }

    #[test]
    fn doc_05_corrupt_cache_entry_is_a_miss() {
        let dir = tempfile::tempdir().unwrap();
        let c = ConversionCache::new(dir.path().to_owned());
        let sha = util::sha256_bytes(b"deck");
        let src = dir.path().join("x.pdf");
        std::fs::write(&src, b"%PDF").unwrap();
        let stored = c.store(&sha, "1.0", &src, &info(1)).unwrap();
        std::fs::write(stored.pdf.with_file_name("info.json"), b"{not json").unwrap();
        assert!(c.lookup(&sha, Some("1.0")).is_none());
    }

    #[test]
    fn hash_memo_tracks_path_size_and_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let c = ConversionCache::new(dir.path().join("cache"));
        let f = dir.path().join("a.pptx");
        std::fs::write(&f, b"one").unwrap();
        assert_eq!(c.memo_get(&f), None);
        let sha = util::sha256_bytes(b"one");
        c.memo_put(&f, &sha);
        assert_eq!(c.memo_get(&f), Some(sha));
        std::fs::write(&f, b"three").unwrap(); // size changes
        assert_eq!(c.memo_get(&f), None);
    }
}

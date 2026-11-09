//! Safe extraction of `.sdplugin` (ZIP) archives (§15.3) into a cache directory.
//!
//! Guards: zip-slip (every entry must have an enclosed relative name), symlinks rejected,
//! entry count, per-entry and total uncompressed size limits enforced on the **actual** bytes
//! written (headers can lie — zip bombs). Extraction goes to a temporary folder that is renamed
//! into place only on success.

use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::error::HostError;

/// Limits for archive extraction.
#[derive(Debug, Clone, Copy)]
pub struct ArchiveLimits {
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_entry_bytes: 128 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

const COMPLETE_MARKER: &str = ".orpheus-extracted";

fn bad(path: &Path, reason: impl Into<String>) -> HostError {
    HostError::Archive {
        path: path.to_owned(),
        reason: reason.into(),
    }
}

fn cache_key(archive: &Path) -> Result<String, HostError> {
    let meta = fs::metadata(archive).map_err(|e| HostError::io(archive, e))?;
    let mut h = DefaultHasher::new();
    archive.hash(&mut h);
    meta.len().hash(&mut h);
    if let Ok(m) = meta.modified() {
        m.hash(&mut h);
    }
    let stem = archive
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "plugin".into());
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    Ok(format!("{stem}-{:016x}", h.finish()))
}

/// Extracts `archive` below `cache_dir` (re-using a previous extraction of the same file) and
/// returns the plugin root (the folder containing `plugin.toml`).
pub fn extract_archive(
    archive: &Path,
    cache_dir: &Path,
    limits: &ArchiveLimits,
) -> Result<PathBuf, HostError> {
    let dest = cache_dir.join(cache_key(archive)?);
    if !dest.join(COMPLETE_MARKER).is_file() {
        fs::create_dir_all(cache_dir).map_err(|e| HostError::io(cache_dir, e))?;
        let tmp = cache_dir.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            dest.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let res = extract_into(archive, &tmp, limits);
        if let Err(e) = res {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        File::create(tmp.join(COMPLETE_MARKER)).map_err(|e| HostError::io(&tmp, e))?;
        let _ = fs::remove_dir_all(&dest);
        fs::rename(&tmp, &dest).map_err(|e| HostError::io(&dest, e))?;
    }
    plugin_root(&dest).ok_or_else(|| bad(archive, "no plugin.toml in the archive"))
}

fn plugin_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("plugin.toml").is_file() {
        return Some(dir.to_owned());
    }
    let subdirs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    match subdirs.as_slice() {
        [only] if only.join("plugin.toml").is_file() => Some(only.clone()),
        _ => None,
    }
}

fn extract_into(archive: &Path, dest: &Path, limits: &ArchiveLimits) -> Result<(), HostError> {
    let file = File::open(archive).map_err(|e| HostError::io(archive, e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(archive, e.to_string()))?;
    if zip.len() > limits.max_entries {
        return Err(bad(
            archive,
            format!("more than {} entries", limits.max_entries),
        ));
    }
    fs::create_dir_all(dest).map_err(|e| HostError::io(dest, e))?;
    let mut total: u64 = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| bad(archive, e.to_string()))?;
        let name = entry.name().to_owned();
        let Some(rel) = entry.enclosed_name() else {
            return Err(bad(
                archive,
                format!("unsafe entry path `{name}` (zip-slip)"),
            ));
        };
        if entry.is_symlink() {
            return Err(bad(
                archive,
                format!("symbolic link `{name}` is not allowed"),
            ));
        }
        let out = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| HostError::io(&out, e))?;
            continue;
        }
        if entry.size() > limits.max_entry_bytes
            || total.saturating_add(entry.size()) > limits.max_total_bytes
        {
            return Err(bad(archive, format!("`{name}` is too large")));
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| HostError::io(parent, e))?;
        }
        let mut f = File::create(&out).map_err(|e| HostError::io(&out, e))?;
        let budget = limits
            .max_entry_bytes
            .min(limits.max_total_bytes - total)
            .saturating_add(1);
        let written = io::copy(&mut (&mut entry).take(budget), &mut f)
            .map_err(|e| bad(archive, format!("`{name}`: {e}")))?;
        if written >= budget {
            return Err(bad(
                archive,
                format!("`{name}` expands beyond the size limit (zip bomb?)"),
            ));
        }
        total += written;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            // Keep only rwx bits for the owner/group/others, never setuid/setgid/sticky.
            let mode = (mode & 0o755) | 0o600;
            fs::set_permissions(&out, fs::Permissions::from_mode(mode))
                .map_err(|e| HostError::io(&out, e))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let f = File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            z.start_file(*name, opt).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn plg_10_extracts_and_reuses() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("hello.sdplugin");
        make_zip(
            &a,
            &[("hello/plugin.toml", b"x"), ("hello/main.luau", b"y")],
        );
        let root = extract_archive(&a, &d.path().join("cache"), &ArchiveLimits::default()).unwrap();
        assert!(root.join("main.luau").is_file());
        let again =
            extract_archive(&a, &d.path().join("cache"), &ArchiveLimits::default()).unwrap();
        assert_eq!(root, again);
    }

    #[test]
    fn zip_slip_rejected() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("evil.sdplugin");
        make_zip(&a, &[("plugin.toml", b"x"), ("../../escape.txt", b"pwned")]);
        let e = extract_archive(&a, &d.path().join("cache"), &ArchiveLimits::default());
        assert!(e.unwrap_err().to_string().contains("zip-slip"));
        assert!(!d.path().join("escape.txt").exists());
    }

    #[test]
    fn size_bomb_rejected() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("bomb.sdplugin");
        let big = vec![0u8; 2 * 1024 * 1024];
        make_zip(&a, &[("plugin.toml", b"x"), ("big.bin", &big)]);
        let limits = ArchiveLimits {
            max_entries: 10,
            max_entry_bytes: 1024 * 1024,
            max_total_bytes: 4 * 1024 * 1024,
        };
        let e = extract_archive(&a, &d.path().join("cache"), &limits);
        assert!(e.unwrap_err().to_string().contains("too large"));
        let limits = ArchiveLimits {
            max_entries: 1,
            ..limits
        };
        assert!(extract_archive(&a, &d.path().join("cache2"), &limits).is_err());
    }
}

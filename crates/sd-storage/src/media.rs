//! DAT-05: media paths.
//!
//! A stored path (`MediaRef::path_rel`) has one of three forms, always with forward slashes:
//!
//! | form | example | meaning |
//! |---|---|---|
//! | project-relative | `media/audio/intro.flac` | inside the `.sdshow` folder (or `../x` next to it) |
//! | media-root | `{MEDIA}/talks/greeting.pptx` | relative to one of this computer's media roots |
//! | external | `D:/Shows/x.mp4`, `/Volumes/USB/x.mp4` | fallback; not portable, relink will help |
//!
//! Media roots are configured per computer (`settings.toml`, [`crate::settings`]) so the same
//! project works on Windows/macOS/Linux with different drive letters.

use std::path::{Component, Path, PathBuf};

use sd_model::entities::{MEDIA_ROOT_PREFIX, MediaRef};

use crate::error::{Result, StorageError};
use crate::fsutil;

/// Ordered list of media roots: `{MEDIA}/x` resolves to the first root that has `x`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaRoots {
    pub roots: Vec<PathBuf>,
}

impl MediaRoots {
    pub fn new(roots: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            roots: roots.into_iter().collect(),
        }
    }
}

/// Which form a stored path has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredKind {
    ProjectRelative,
    MediaRoot,
    External,
}

pub fn stored_kind(stored: &str) -> StoredKind {
    if stored.starts_with(MEDIA_ROOT_PREFIX) {
        StoredKind::MediaRoot
    } else if is_absolute_stored(stored) {
        StoredKind::External
    } else {
        StoredKind::ProjectRelative
    }
}

fn is_absolute_stored(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('/') || (b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic())
}

/// Lexically normalises a path (`.` removed, `..` folded) without touching the disk.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Joins path components with `/` (DAT-05: never backslashes).
fn to_forward(p: &Path) -> String {
    let mut s = String::new();
    for c in p.components() {
        match c {
            Component::Prefix(pre) => s.push_str(&pre.as_os_str().to_string_lossy()),
            Component::RootDir => s.push('/'),
            other => {
                if !s.is_empty() && !s.ends_with('/') {
                    s.push('/');
                }
                s.push_str(&other.as_os_str().to_string_lossy());
            }
        }
    }
    s
}

/// Converts an absolute OS path into the stored form: project-relative if inside the project
/// folder, else `{MEDIA}/…` if inside a media root, else external (absolute, forward slashes).
pub fn to_stored(abs: &Path, project_root: &Path, roots: &MediaRoots) -> String {
    let abs = normalize(abs);
    if let Ok(r) = abs.strip_prefix(normalize(project_root)) {
        return to_forward(r);
    }
    for root in &roots.roots {
        if let Ok(r) = abs.strip_prefix(normalize(root)) {
            return format!("{MEDIA_ROOT_PREFIX}{}", to_forward(r));
        }
    }
    to_forward(&abs)
}

/// Resolves a stored path to an absolute path on this computer. `{MEDIA}/x` resolves to the
/// first root containing `x`, or the first root if none does; `None` if no roots are set.
pub fn resolve(stored: &str, project_root: &Path, roots: &MediaRoots) -> Option<PathBuf> {
    let stored = stored.replace('\\', "/");
    let join = |base: &Path, rel: &str| {
        normalize(
            &rel.split('/')
                .filter(|s| !s.is_empty())
                .fold(base.to_path_buf(), |p, seg| p.join(seg)),
        )
    };
    match stored_kind(&stored) {
        StoredKind::MediaRoot => {
            let rel = &stored[MEDIA_ROOT_PREFIX.len()..];
            let candidates: Vec<PathBuf> = roots.roots.iter().map(|r| join(r, rel)).collect();
            candidates
                .iter()
                .find(|p| p.exists())
                .cloned()
                .or_else(|| candidates.into_iter().next())
        }
        StoredKind::External => Some(PathBuf::from(&stored)),
        StoredKind::ProjectRelative => Some(join(project_root, &stored)),
    }
}

/// Builds a fresh `MediaRef` for a file on disk (size, mtime, absolute hint; no hash).
pub fn media_ref_for(abs: &Path, project_root: &Path, roots: &MediaRoots) -> Result<MediaRef> {
    let meta = std::fs::metadata(abs).map_err(|e| StorageError::io(abs, e))?;
    Ok(MediaRef {
        path_rel: to_stored(abs, project_root, roots),
        path_abs_hint: Some(to_forward(&normalize(abs))),
        size: meta.len(),
        mtime: meta.modified().ok().map(fsutil::rfc3339),
        sha256: None,
        extra: Default::default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dat_05_project_relative_with_forward_slashes() {
        let root = Path::new("/shows/My.sdshow");
        let s = to_stored(
            &root.join("media").join("audio").join("a.flac"),
            root,
            &MediaRoots::default(),
        );
        assert_eq!(s, "media/audio/a.flac");
        assert_eq!(stored_kind(&s), StoredKind::ProjectRelative);
        assert_eq!(
            resolve(&s, root, &MediaRoots::default()).unwrap(),
            root.join("media/audio/a.flac")
        );
    }

    #[test]
    fn dat_05_media_root_form() {
        let roots = MediaRoots::new([PathBuf::from("/data/media")]);
        let s = to_stored(
            Path::new("/data/media/talks/./g.pptx"),
            Path::new("/shows/x.sdshow"),
            &roots,
        );
        assert_eq!(s, "{MEDIA}/talks/g.pptx");
        assert_eq!(
            resolve(&s, Path::new("/x"), &roots).unwrap(),
            PathBuf::from("/data/media/talks/g.pptx")
        );
        assert_eq!(resolve(&s, Path::new("/x"), &MediaRoots::default()), None);
    }

    #[test]
    fn dat_05_media_root_resolves_to_first_existing_root() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(b.path().join("x.wav"), b"x").unwrap();
        let roots = MediaRoots::new([a.path().to_path_buf(), b.path().to_path_buf()]);
        assert_eq!(
            resolve("{MEDIA}/x.wav", Path::new("/p"), &roots).unwrap(),
            b.path().join("x.wav")
        );
    }

    #[test]
    fn dat_05_external_and_backslashes() {
        let s = to_stored(
            Path::new("/elsewhere/v.mp4"),
            Path::new("/shows/x.sdshow"),
            &MediaRoots::default(),
        );
        assert_eq!(s, "/elsewhere/v.mp4");
        assert_eq!(stored_kind("C:/Shows/v.mp4"), StoredKind::External);
        // Hand-edited Windows-style relative path still resolves.
        let p = resolve("media\\v.mp4", Path::new("/p"), &MediaRoots::default()).unwrap();
        assert_eq!(p, Path::new("/p/media/v.mp4"));
    }

    #[test]
    fn dat_05_media_ref_for_fills_size_and_mtime() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("media").join("a.wav");
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, b"12345").unwrap();
        let r = media_ref_for(&f, d.path(), &MediaRoots::default()).unwrap();
        assert_eq!(r.path_rel, "media/a.wav");
        assert_eq!(r.size, 5);
        assert!(r.mtime.is_some());
        assert!(!r.path_abs_hint.unwrap().contains('\\'));
    }
}

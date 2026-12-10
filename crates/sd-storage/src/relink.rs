//! DAT-06: relinking missing media.
//!
//! Search order for every asset:
//! 1. the stored path (`path_rel`, resolved per DAT-05);
//! 2. the absolute hint (`path_abs_hint`);
//! 3. a file with the same **name and size** anywhere under the project folder or the media
//!    roots (if several match and the asset has a SHA-256, the hash decides);
//! 4. any file of the same size whose **SHA-256** matches (only if the asset has a hash).
//!
//! [`relink`] works in bulk: the directory index is built once for all assets. It does not
//! modify the document; apply the result with [`RelinkReport::apply`] or, preferably, send
//! [`RelinkReport::commands`] through the core so the change is undoable (P-4).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sd_model::Document;
use sd_model::command::CommandPayload;
use sd_model::entities::Asset;
use sd_model::ids::AssetId;

use crate::error::Result;
use crate::fsutil::sha256_file;
use crate::media::{MediaRoots, media_ref_for, resolve};

/// How an asset was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelinkMethod {
    /// Stored path is valid — nothing to do.
    StoredPath,
    AbsoluteHint,
    NameAndSize,
    Sha256,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RelinkStatus {
    /// File found; `changed` = the stored reference must be updated.
    Found {
        path: PathBuf,
        method: RelinkMethod,
        changed: bool,
    },
    Missing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RelinkEntry {
    pub asset: AssetId,
    pub status: RelinkStatus,
    /// Updated asset (new `media_ref`) when the reference changed.
    pub updated: Option<Asset>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RelinkReport {
    pub entries: Vec<RelinkEntry>,
}

impl RelinkReport {
    pub fn missing(&self) -> impl Iterator<Item = &AssetId> {
        self.entries
            .iter()
            .filter(|e| e.status == RelinkStatus::Missing)
            .map(|e| &e.asset)
    }
    pub fn relinked(&self) -> impl Iterator<Item = &Asset> {
        self.entries.iter().filter_map(|e| e.updated.as_ref())
    }
    /// One undoable `edit.batch` of `asset.update` commands (or `None` if nothing changed).
    pub fn commands(&self) -> Option<CommandPayload> {
        let commands: Vec<CommandPayload> = self
            .relinked()
            .map(|a| CommandPayload::AssetUpdate { asset: a.clone() })
            .collect();
        (!commands.is_empty()).then(|| CommandPayload::Batch {
            label: "Relink media".into(),
            commands,
        })
    }
    /// Applies the updates directly to a document (CLI / tests).
    pub fn apply(&self, doc: &mut Document) {
        let lib = Arc::make_mut(&mut doc.library);
        for upd in self.relinked() {
            if let Some(a) = lib.assets.iter_mut().find(|a| a.id == upd.id) {
                *a = upd.clone();
            }
        }
    }
}

/// Where to search.
#[derive(Debug, Clone)]
pub struct RelinkContext<'a> {
    pub project_root: &'a Path,
    pub roots: &'a MediaRoots,
    /// Extra folders to scan in steps 3–4 (e.g. a folder the user picked in the dialog).
    pub extra_dirs: Vec<PathBuf>,
    /// Allow step 4 (hashing candidate files). Can be slow on large libraries.
    pub use_hash: bool,
}

impl<'a> RelinkContext<'a> {
    pub fn new(project_root: &'a Path, roots: &'a MediaRoots) -> Self {
        Self {
            project_root,
            roots,
            extra_dirs: Vec::new(),
            use_hash: true,
        }
    }
}

/// Folders never scanned (machine-local data).
const SKIP_DIRS: &[&str] = &[".cache", ".autosave", ".bak", ".git"];

#[derive(Default)]
struct Index {
    /// lowercase file name → [(path, size)]
    by_name: BTreeMap<String, Vec<(PathBuf, u64)>>,
    by_size: BTreeMap<u64, Vec<PathBuf>>,
}

impl Index {
    fn scan(&mut self, dir: &Path, depth: usize) {
        if depth > 32 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    self.scan(&entry.path(), depth + 1);
                }
            } else if ft.is_file() {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                let p = entry.path();
                self.by_name
                    .entry(name.to_lowercase())
                    .or_default()
                    .push((p.clone(), size));
                self.by_size.entry(size).or_default().push(p);
            }
        }
    }
}

fn file_name_of(stored: &str) -> String {
    stored
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(stored)
        .to_lowercase()
}

/// Bulk relink (DAT-06). Never fails on missing files — they are reported as `Missing`.
pub fn relink(doc: &Document, ctx: &RelinkContext<'_>) -> Result<RelinkReport> {
    let mut report = RelinkReport::default();
    let mut index: Option<Index> = None;
    let mut hash_cache: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
    let mut hash_of = |p: &Path| -> Option<String> {
        hash_cache
            .entry(p.to_path_buf())
            .or_insert_with(|| sha256_file(p).ok())
            .clone()
    };

    for asset in &doc.library.assets {
        let mr = &asset.media_ref;
        let mut found: Option<(PathBuf, RelinkMethod)> = None;
        let wanted_hash = mr.sha256.as_deref().filter(|_| ctx.use_hash);

        if let Some(p) = resolve(&mr.path_rel, ctx.project_root, ctx.roots) {
            if p.is_file() && wanted_hash.is_none_or(|h| hash_of(&p).as_deref() == Some(h)) {
                found = Some((p, RelinkMethod::StoredPath));
            }
        }
        if found.is_none() {
            if let Some(h) = mr.path_abs_hint.as_deref() {
                let p = PathBuf::from(h);
                if p.is_file() && wanted_hash.is_none_or(|h| hash_of(&p).as_deref() == Some(h)) {
                    found = Some((p, RelinkMethod::AbsoluteHint));
                }
            }
        }
        if found.is_none() {
            let idx = index.get_or_insert_with(|| {
                let mut i = Index::default();
                i.scan(ctx.project_root, 0);
                for d in ctx.roots.roots.iter().chain(ctx.extra_dirs.iter()) {
                    i.scan(d, 0);
                }
                i
            });
            let name = file_name_of(&mr.path_rel);
            let mut candidates: Vec<&PathBuf> = idx
                .by_name
                .get(&name)
                .map(|v| {
                    v.iter()
                        .filter(|(_, s)| mr.size == 0 || *s == mr.size)
                        .map(|(p, _)| p)
                        .collect()
                })
                .unwrap_or_default();
            candidates.sort();
            candidates.dedup();
            found = match (candidates.len(), wanted_hash) {
                (0, _) => None,
                (1, None) => candidates
                    .first()
                    .map(|p| ((*p).clone(), RelinkMethod::NameAndSize)),
                (_, Some(h)) => candidates
                    .iter()
                    .find(|p| hash_of(p).as_deref() == Some(h))
                    .map(|p| ((*p).clone(), RelinkMethod::NameAndSize)),
                (_, None) => None,
            };
            if found.is_none() {
                if let (Some(h), true) = (wanted_hash, mr.size > 0) {
                    if let Some(same_size) = idx.by_size.get(&mr.size) {
                        found = same_size
                            .iter()
                            .find(|p| hash_of(p).as_deref() == Some(h))
                            .map(|p| (p.clone(), RelinkMethod::Sha256));
                    }
                }
            }
        }

        let entry = match found {
            None => RelinkEntry {
                asset: asset.id.clone(),
                status: RelinkStatus::Missing,
                updated: None,
            },
            Some((path, method)) => {
                let changed = method != RelinkMethod::StoredPath;
                let updated = if changed {
                    let mut new_ref = media_ref_for(&path, ctx.project_root, ctx.roots)?;
                    new_ref.sha256 = mr.sha256.clone();
                    new_ref.extra = mr.extra.clone();
                    let mut a = asset.clone();
                    a.media_ref = new_ref;
                    Some(a)
                } else {
                    None
                };
                RelinkEntry {
                    asset: asset.id.clone(),
                    status: RelinkStatus::Found {
                        path,
                        method,
                        changed,
                    },
                    updated,
                }
            }
        };
        report.entries.push(entry);
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::entities::{AssetKind, MediaRef, Probe};

    fn asset(path_rel: &str, size: u64, hint: Option<&str>, sha: Option<String>) -> Asset {
        Asset {
            id: AssetId::new(),
            kind: AssetKind::Audio,
            name: None,
            media_ref: MediaRef {
                path_rel: path_rel.into(),
                path_abs_hint: hint.map(str::to_owned),
                size,
                mtime: None,
                sha256: sha,
                extra: Default::default(),
            },
            probe: Probe::default(),
            tags: vec![],
            extra: Default::default(),
        }
    }

    fn doc_with(assets: Vec<Asset>) -> Document {
        let mut d = Document::new_default("t", "2026-01-01T00:00:00Z", "0");
        Arc::make_mut(&mut d.library).assets = assets;
        d
    }

    fn status(r: &RelinkReport, i: usize) -> Option<RelinkMethod> {
        match &r.entries[i].status {
            RelinkStatus::Found { method, .. } => Some(*method),
            RelinkStatus::Missing => None,
        }
    }

    #[test]
    fn dat_06_search_order() {
        let proj = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let root = proj.path();
        fs::create_dir_all(root.join("media")).unwrap();
        fs::write(root.join("media/ok.wav"), b"ok").unwrap();
        let hint_file = elsewhere.path().join("hinted.wav");
        fs::write(&hint_file, b"hint").unwrap();
        fs::create_dir_all(root.join("moved/deep")).unwrap();
        fs::write(root.join("moved/deep/song.wav"), b"12345").unwrap();
        fs::write(root.join("moved/renamed.bin"), b"hashme").unwrap();
        let sha = sha256_file(&root.join("moved/renamed.bin")).unwrap();

        let d = doc_with(vec![
            asset("media/ok.wav", 2, None, None),
            asset(
                "media/hinted.wav",
                4,
                Some(hint_file.to_str().unwrap()),
                None,
            ),
            asset("media/song.wav", 5, None, None),
            asset("media/original.wav", 6, None, Some(sha)),
            asset("media/gone.wav", 9, None, None),
            asset("media/song.wav", 999, None, None), // same name, wrong size
            asset("media/song.wav", 5, None, Some("wrong".into())),
            asset("media/ok.wav", 2, None, Some("wrong".into())),
        ]);
        let roots = MediaRoots::default();
        let r = relink(&d, &RelinkContext::new(root, &roots)).unwrap();
        assert_eq!(status(&r, 0), Some(RelinkMethod::StoredPath));
        assert_eq!(status(&r, 1), Some(RelinkMethod::AbsoluteHint));
        assert_eq!(status(&r, 2), Some(RelinkMethod::NameAndSize));
        assert_eq!(status(&r, 3), Some(RelinkMethod::Sha256));
        assert_eq!(status(&r, 4), None);
        assert_eq!(status(&r, 5), None);
        assert_eq!(status(&r, 6), None);
        assert_eq!(status(&r, 7), None);
        assert_eq!(r.missing().count(), 4);

        let mut d2 = d.clone();
        r.apply(&mut d2);
        assert_eq!(
            d2.library.assets[2].media_ref.path_rel,
            "moved/deep/song.wav"
        );
        assert_eq!(d2.library.assets[3].media_ref.path_rel, "moved/renamed.bin");
        assert!(d2.library.assets[3].media_ref.sha256.is_some(), "hash kept");
        match r.commands().unwrap() {
            CommandPayload::Batch { commands, .. } => assert_eq!(commands.len(), 3),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn dat_06_hash_disambiguates_same_name_and_size() {
        let proj = tempfile::tempdir().unwrap();
        let root = proj.path();
        fs::create_dir_all(root.join("a")).unwrap();
        fs::create_dir_all(root.join("b")).unwrap();
        fs::write(root.join("a/x.wav"), b"AAAA").unwrap();
        fs::write(root.join("b/x.wav"), b"BBBB").unwrap();
        let sha = sha256_file(&root.join("b/x.wav")).unwrap();
        let d = doc_with(vec![asset("media/x.wav", 4, None, Some(sha))]);
        let roots = MediaRoots::default();
        let r = relink(&d, &RelinkContext::new(root, &roots)).unwrap();
        assert_eq!(
            r.entries[0].updated.as_ref().unwrap().media_ref.path_rel,
            "b/x.wav"
        );
    }

    #[test]
    fn dat_06_media_roots_are_searched_and_stored_as_media_form() {
        let proj = tempfile::tempdir().unwrap();
        let media = tempfile::tempdir().unwrap();
        fs::create_dir_all(media.path().join("talks")).unwrap();
        fs::write(media.path().join("talks/g.pptx"), b"pptx").unwrap();
        let d = doc_with(vec![asset("/old/machine/g.pptx", 4, None, None)]);
        let roots = MediaRoots::new([media.path().to_path_buf()]);
        let r = relink(&d, &RelinkContext::new(proj.path(), &roots)).unwrap();
        assert_eq!(
            r.entries[0].updated.as_ref().unwrap().media_ref.path_rel,
            "{MEDIA}/talks/g.pptx"
        );
    }
}

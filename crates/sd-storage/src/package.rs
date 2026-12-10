//! DAT-08: Collect / Package (scenario S6 — "take the show to another computer").
//!
//! Copies the project, every referenced media file and the local plugins (`plugins/*/`) into a
//! new folder, rewriting media references so the result is self-contained:
//!
//! * media already inside the project folder keep their relative path;
//! * everything else (`{MEDIA}/…`, external, `../…`) goes to `media/<kind>/<file name>`
//!   (name clashes get a `-2`, `-3` … suffix; the same source file is copied once).
//!
//! Missing media are reported, not fatal: the package is still written so the operator can
//! relink on the target machine.
//!
//! ZIP output is a TODO (needs an archive dependency + ADR); zip the folder with OS tools.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sd_model::Document;
use sd_model::entities::AssetKind;
use sd_model::ids::AssetId;

use crate::error::{Result, StorageError};
use crate::media::{MediaRoots, StoredKind, resolve, stored_kind};
use crate::project::{self, FileMap, MEDIA_DIR, PLUGINS_DIR, SaveOptions};

#[derive(Debug, Clone, Default)]
pub struct PackageReport {
    /// Media files copied (destination relative paths).
    pub copied: Vec<String>,
    /// Assets whose media could not be found.
    pub missing: Vec<AssetId>,
    pub bytes_copied: u64,
    /// The rewritten document as saved in the package.
    pub document: Option<Document>,
}

fn kind_dir(k: AssetKind) -> &'static str {
    match k {
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
        AssetKind::Image => "images",
        AssetKind::Pdf | AssetKind::Pptx => "documents",
        AssetKind::Other => "other",
    }
}

fn is_inside_project(stored: &str) -> bool {
    stored_kind(stored) == StoredKind::ProjectRelative
        && !stored.split(['/', '\\']).any(|seg| seg == "..")
}

/// Packages the project at `src_root` (document `doc`, which may contain unsaved edits) into
/// `dest`, which must not exist or be empty.
pub fn collect(
    doc: &Document,
    src_root: &Path,
    roots: &MediaRoots,
    dest: &Path,
) -> Result<PackageReport> {
    if dest.exists()
        && fs::read_dir(dest)
            .map_err(|e| StorageError::io(dest, e))?
            .next()
            .is_some()
    {
        return Err(StorageError::AlreadyExists {
            path: dest.to_path_buf(),
        });
    }
    fs::create_dir_all(dest).map_err(|e| StorageError::io(dest, e))?;

    let mut report = PackageReport::default();
    let mut out = doc.clone();
    let lib = Arc::make_mut(&mut out.library);
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut copied_from: BTreeMap<PathBuf, String> = BTreeMap::new();

    for asset in lib.assets.iter_mut() {
        let stored = asset.media_ref.path_rel.clone();
        let src = resolve(&stored, src_root, roots)
            .filter(|p| p.is_file())
            .or_else(|| {
                asset
                    .media_ref
                    .path_abs_hint
                    .as_deref()
                    .map(PathBuf::from)
                    .filter(|p| p.is_file())
            });
        let Some(src) = src else {
            report.missing.push(asset.id.clone());
            continue;
        };
        let target_rel = if let Some(t) = copied_from.get(&src) {
            t.clone()
        } else {
            let target = if is_inside_project(&stored) && used.insert(stored.replace('\\', "/")) {
                stored.replace('\\', "/")
            } else {
                let name = src
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".into());
                unique_name(
                    &mut used,
                    &format!("{MEDIA_DIR}/{}", kind_dir(asset.kind)),
                    &name,
                )
            };
            let to = target.split('/').fold(dest.to_path_buf(), |p, s| p.join(s));
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|e| StorageError::io(parent, e))?;
            }
            report.bytes_copied += fs::copy(&src, &to).map_err(|e| StorageError::io(&src, e))?;
            report.copied.push(target.clone());
            copied_from.insert(src.clone(), target.clone());
            target
        };
        if asset.media_ref.sha256.is_none() {
            asset.media_ref.sha256 = Some(crate::fsutil::sha256_file(&dest.join(&target_rel))?);
        }
        asset.media_ref.path_rel = target_rel;
        asset.media_ref.path_abs_hint = None;
    }

    let local_plugins = src_root.join(PLUGINS_DIR);
    if local_plugins.is_dir() {
        report.bytes_copied +=
            project::copy_local_plugins(&local_plugins, &dest.join(PLUGINS_DIR))?;
    }
    let mut files = FileMap::default();
    project::save_project(dest, &out, &mut files, &SaveOptions::default())?;
    report.document = Some(out);
    Ok(report)
}

fn unique_name(used: &mut BTreeSet<String>, dir: &str, name: &str) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut candidate = format!("{dir}/{name}");
    let mut n = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{dir}/{stem}-{n}{ext}");
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::media_ref_for;
    use crate::project::{LoadOptions, load_project};
    use sd_model::entities::{Asset, Probe};

    fn add_asset(
        doc: &mut Document,
        kind: AssetKind,
        abs: &Path,
        root: &Path,
        roots: &MediaRoots,
    ) -> AssetId {
        let a = Asset {
            id: AssetId::new(),
            kind,
            name: None,
            media_ref: media_ref_for(abs, root, roots).unwrap(),
            probe: Probe::default(),
            tags: vec![],
            extra: Default::default(),
        };
        let id = a.id.clone();
        Arc::make_mut(&mut doc.library).assets.push(a);
        id
    }

    #[test]
    fn dat_08_collect_copies_media_and_plugins_with_relative_paths() {
        let src = tempfile::tempdir().unwrap();
        let ext = tempfile::tempdir().unwrap();
        let media_root = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let root = src.path().join("Show.sdshow");
        let roots = MediaRoots::new([media_root.path().to_path_buf()]);
        let mut loaded = project::create_project(&root, "Show").unwrap();

        fs::create_dir_all(root.join("media/audio")).unwrap();
        fs::write(root.join("media/audio/in.flac"), b"inside").unwrap();
        fs::write(ext.path().join("clip.mp4"), b"external").unwrap();
        fs::create_dir_all(media_root.path().join("talks")).unwrap();
        fs::write(media_root.path().join("talks/clip.mp4"), b"from media root").unwrap();
        fs::create_dir_all(root.join("plugins/org.x.local")).unwrap();
        fs::write(
            root.join("plugins/org.x.local/plugin.toml"),
            b"id='org.x.local'",
        )
        .unwrap();

        let doc = &mut loaded.document;
        add_asset(
            doc,
            AssetKind::Audio,
            &root.join("media/audio/in.flac"),
            &root,
            &roots,
        );
        add_asset(
            doc,
            AssetKind::Video,
            &ext.path().join("clip.mp4"),
            &root,
            &roots,
        );
        add_asset(
            doc,
            AssetKind::Video,
            &media_root.path().join("talks/clip.mp4"),
            &root,
            &roots,
        );
        let gone = add_asset(
            doc,
            AssetKind::Audio,
            &root.join("media/audio/in.flac"),
            &root,
            &roots,
        );
        Arc::make_mut(&mut doc.library).assets[3].media_ref.path_rel = "media/nope.wav".into();
        Arc::make_mut(&mut doc.library).assets[3]
            .media_ref
            .path_abs_hint = None;

        let dest = out.path().join("Show-package.sdshow");
        let r = collect(doc, &root, &roots, &dest).unwrap();
        assert_eq!(r.missing, vec![gone]);
        assert_eq!(r.copied.len(), 3);

        let pkg = load_project(&dest, &LoadOptions::new()).unwrap();
        let paths: Vec<_> = pkg
            .document
            .library
            .assets
            .iter()
            .map(|a| a.media_ref.path_rel.clone())
            .collect();
        assert_eq!(paths[0], "media/audio/in.flac");
        assert_eq!(paths[1], "media/video/clip.mp4");
        assert_eq!(paths[2], "media/video/clip-2.mp4");
        for p in &paths[..3] {
            assert!(dest.join(p).is_file(), "{p}");
            assert!(!p.contains('\\'));
        }
        assert_eq!(
            fs::read(dest.join("media/video/clip-2.mp4")).unwrap(),
            b"from media root"
        );
        assert!(dest.join("plugins/org.x.local/plugin.toml").is_file());
        assert!(
            pkg.document
                .library
                .assets
                .iter()
                .take(3)
                .all(|a| a.media_ref.path_abs_hint.is_none())
        );
        // Non-empty destination is refused.
        assert!(matches!(
            collect(doc, &root, &roots, &dest),
            Err(StorageError::AlreadyExists { .. })
        ));
    }
}

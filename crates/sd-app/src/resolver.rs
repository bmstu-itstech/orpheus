//! DAT-05: resolve stored media paths (`media/…`, `{MEDIA}/…`, absolute) for the engines.

use std::path::{Path, PathBuf};

use sd_engine::MediaResolver;
use sd_model::entities::Asset;
use sd_storage::MediaRoots;

#[derive(Debug, Clone)]
pub struct ProjectResolver {
    pub root: PathBuf,
    pub roots: MediaRoots,
}

impl ProjectResolver {
    pub fn new(root: &Path, roots: MediaRoots) -> Self {
        Self {
            root: root.to_path_buf(),
            roots,
        }
    }
}

impl MediaResolver for ProjectResolver {
    fn resolve(&self, asset: &Asset) -> Option<PathBuf> {
        sd_storage::media::resolve(&asset.media_ref.path_rel, &self.root, &self.roots)
            .filter(|p| p.is_file())
            .or_else(|| {
                asset
                    .media_ref
                    .path_abs_hint
                    .as_ref()
                    .map(PathBuf::from)
                    .filter(|p| p.is_file())
            })
    }
}

/// File-level checks shared by the GUI preflight and unattended CLI.
pub fn media_issues(
    doc: &sd_model::Document,
    resolver: &ProjectResolver,
) -> Vec<sd_model::validate::Issue> {
    use sd_model::{
        entities::AssetKind,
        validate::{Issue, Severity},
    };
    doc.library
        .assets
        .iter()
        .filter_map(|asset| {
            let result = resolver
                .resolve(asset)
                .ok_or_else(|| "Media file missing".to_owned())
                .and_then(|path| match asset.kind {
                    AssetKind::Audio => sd_audio::probe(&path)
                        .map(|_| ())
                        .map_err(|e| e.to_string()),
                    AssetKind::Video => sd_video::probe(&path)
                        .map(|_| ())
                        .map_err(|e| e.to_string()),
                    _ => std::fs::File::open(path)
                        .map(|_| ())
                        .map_err(|e| e.to_string()),
                });
            result.err().map(|message| Issue {
                severity: Severity::Error,
                location: asset.display_name().to_owned(),
                message,
            })
        })
        .collect()
}

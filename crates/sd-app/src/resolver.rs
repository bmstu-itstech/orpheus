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

//! Plugin discovery (PLG-10): user plugin directories and the project-local
//! `<project>/plugins/` folder. Each plugin is a folder with `plugin.toml` or a `.sdplugin`
//! ZIP archive. Project-local plugins win over user-installed ones.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sd_plugin_api::manifest::{MAX_MANIFEST_BYTES, Manifest};

use crate::archive::{ArchiveLimits, extract_archive};
use crate::error::HostError;
use crate::state::PluginSource;

/// Extension of plugin archives.
pub const ARCHIVE_EXTENSION: &str = "sdplugin";
/// Name of the project-local plugin folder.
pub const PROJECT_PLUGIN_DIR: &str = "plugins";

/// A plugin found on disk.
#[derive(Debug, Clone)]
pub struct DiscoveredPlugin {
    pub manifest: Arc<Manifest>,
    /// Folder containing `plugin.toml` (for archives: the extraction folder).
    pub root: PathBuf,
    pub source: PluginSource,
    /// The `.sdplugin` file it came from, if any.
    pub archive: Option<PathBuf>,
}

/// Result of a scan: candidates per plugin id (best first) and problems found.
#[derive(Debug, Default)]
pub struct DiscoveryReport {
    /// Candidates per id, ordered: project-local before user, then highest version first.
    pub plugins: BTreeMap<String, Vec<DiscoveredPlugin>>,
    /// Folders / archives that could not be loaded (shown in the Plugins window).
    pub errors: Vec<HostError>,
}

impl DiscoveryReport {
    /// Best candidate for `id` satisfying `version_req` (SemVer, `*` = any).
    pub fn select(&self, id: &str, version_req: &str) -> Result<Option<&DiscoveredPlugin>, String> {
        let req = semver::VersionReq::parse(version_req)
            .map_err(|e| format!("invalid version requirement `{version_req}`: {e}"))?;
        Ok(self
            .plugins
            .get(id)
            .and_then(|c| c.iter().find(|p| req.matches(&p.manifest.version()))))
    }
}

/// Loads `plugin.toml` from a folder.
pub fn load_folder(dir: &Path) -> Result<Manifest, HostError> {
    let path = dir.join("plugin.toml");
    let meta = fs::metadata(&path).map_err(|e| HostError::io(&path, e))?;
    if meta.len() > MAX_MANIFEST_BYTES as u64 {
        return Err(HostError::Manifest {
            path,
            reason: "plugin.toml is too large".into(),
        });
    }
    let text = fs::read_to_string(&path).map_err(|e| HostError::io(&path, e))?;
    Manifest::parse(&text).map_err(|e| HostError::Manifest {
        path,
        reason: e.to_string(),
    })
}

fn scan_dir(dir: &Path, source: PluginSource, cache_dir: &Path, report: &mut DiscoveryReport) {
    let Ok(entries) = fs::read_dir(dir) else {
        return; // a missing directory is not an error
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let (root, archive) = if path.is_dir() {
            if !path.join("plugin.toml").is_file() {
                continue;
            }
            (path.clone(), None)
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ARCHIVE_EXTENSION))
        {
            match extract_archive(&path, cache_dir, &ArchiveLimits::default()) {
                Ok(root) => (root, Some(path.clone())),
                Err(e) => {
                    report.errors.push(e);
                    continue;
                }
            }
        } else {
            continue;
        };
        match load_folder(&root) {
            Ok(m) => {
                let id = m.id().to_owned();
                report
                    .plugins
                    .entry(id)
                    .or_default()
                    .push(DiscoveredPlugin {
                        manifest: Arc::new(m),
                        root,
                        source,
                        archive,
                    });
            }
            Err(e) => report.errors.push(e),
        }
    }
}

/// Scans `<project>/plugins/` (if given) and the user directories.
pub fn discover(
    project_dir: Option<&Path>,
    user_dirs: &[PathBuf],
    cache_dir: &Path,
) -> DiscoveryReport {
    let mut report = DiscoveryReport::default();
    if let Some(p) = project_dir {
        scan_dir(
            &p.join(PROJECT_PLUGIN_DIR),
            PluginSource::Project,
            &cache_dir.join("project"),
            &mut report,
        );
    }
    for d in user_dirs {
        scan_dir(d, PluginSource::User, &cache_dir.join("user"), &mut report);
    }
    for list in report.plugins.values_mut() {
        list.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then_with(|| b.manifest.version().cmp(&a.manifest.version()))
        });
    }
    report
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn write_plugin(dir: &Path, id: &str, version: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("plugin.toml"),
            format!(
                "[plugin]\nid=\"{id}\"\nname=\"X\"\nversion=\"{version}\"\napi_version=\"1.0\"\nkind=\"script\"\nlicense=\"MIT\"\nentry=\"main.luau\"\n[capabilities]\n"
            ),
        )
        .unwrap();
        fs::write(dir.join("main.luau"), "").unwrap();
    }

    #[test]
    fn plg_10_project_local_wins_and_version_req() {
        let d = tempfile::tempdir().unwrap();
        let user = d.path().join("user");
        let project = d.path().join("show");
        write_plugin(&user.join("a"), "org.ex.a", "2.0.0");
        write_plugin(&project.join("plugins").join("a"), "org.ex.a", "1.0.0");
        write_plugin(&user.join("b"), "org.ex.b", "1.0.0");
        fs::create_dir_all(user.join("broken")).unwrap();
        fs::write(user.join("broken").join("plugin.toml"), "nope").unwrap();
        let r = discover(
            Some(&project),
            std::slice::from_ref(&user),
            &d.path().join("cache"),
        );
        let a = r.select("org.ex.a", "*").unwrap().unwrap();
        assert_eq!(a.source, PluginSource::Project);
        assert_eq!(a.manifest.plugin.version, "1.0.0");
        let a2 = r.select("org.ex.a", ">=2").unwrap().unwrap();
        assert_eq!(a2.source, PluginSource::User);
        assert!(r.select("org.ex.a", ">=3").unwrap().is_none());
        assert!(r.select("org.ex.a", "bad req").is_err());
        assert!(r.select("org.ex.b", "*").unwrap().is_some());
        assert_eq!(r.errors.len(), 1);
    }
}

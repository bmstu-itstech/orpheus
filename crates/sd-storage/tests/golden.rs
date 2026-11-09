//! DAT-03 golden files: every project under `tests/golden/v{N}/*.sdshow` (repository root)
//! must load; for the current schema, load → save must be **byte-identical** (round-trip
//! stability, DAT-01). Older versions must load through migrations and validate.
//!
//! After an intentional format change run with `ORPHEUS_UPDATE_GOLDEN=1` to rewrite the
//! current-version files, review the diff, and add a migration (never edit old `v{N}` dirs).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use sd_core::registry::Registries;
use sd_model::validate::{Severity, validate};
use sd_storage::project::FileMap;
use sd_storage::{LoadOptions, SaveOptions, load_project, save_project};

fn golden_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
}

fn files(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.push(
                    p.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn projects() -> Vec<(u32, PathBuf)> {
    let mut out = Vec::new();
    for e in fs::read_dir(golden_root()).unwrap() {
        let p = e.unwrap().path();
        let Some(v) = p
            .file_name()
            .unwrap()
            .to_str()
            .and_then(|n| n.strip_prefix('v'))
            .and_then(|n| n.parse().ok())
        else {
            continue;
        };
        for pe in fs::read_dir(&p).unwrap() {
            let pp = pe.unwrap().path();
            if pp.extension().is_some_and(|x| x == "sdshow") {
                out.push((v, pp));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn dat_03_golden_projects_round_trip_byte_identical() {
    let all = projects();
    assert!(
        all.iter().any(|(v, _)| *v == sd_model::SCHEMA_VERSION),
        "no golden project for the current schema v{}",
        sd_model::SCHEMA_VERSION
    );
    let update = std::env::var_os("ORPHEUS_UPDATE_GOLDEN").is_some();
    let reg = Registries::with_builtins();
    for (version, dir) in all {
        let mut loaded = load_project(&dir, &LoadOptions::new())
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        assert!(!loaded.read_only, "{}", dir.display());
        let errors: Vec<_> = validate(&loaded.document, &|k| reg.cue_kinds.contains(k))
            .into_iter()
            .filter(|i| i.severity == Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{}: {errors:?}", dir.display());

        if version != sd_model::SCHEMA_VERSION {
            assert_eq!(loaded.migrated_from, Some(version));
            continue;
        }
        let out = tempfile::tempdir().unwrap();
        let mut files_map: FileMap = loaded.files.clone();
        let opts = SaveOptions {
            backups: 0,
            write_gitignore: false,
        };
        save_project(out.path(), &loaded.document, &mut files_map, &opts).unwrap();
        if update {
            save_project(&dir, &loaded.document, &mut loaded.files, &opts).unwrap();
            continue;
        }
        assert_eq!(
            files(&dir),
            files(out.path()),
            "{}: file set differs",
            dir.display()
        );
        for f in files(&dir) {
            let want = fs::read_to_string(dir.join(&f)).unwrap();
            let got = fs::read_to_string(out.path().join(&f)).unwrap();
            assert!(
                want == got,
                "{}/{f} is not round-trip stable.\n--- golden\n{want}\n--- saved\n{got}",
                dir.display()
            );
        }
    }
}

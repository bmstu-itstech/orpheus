//! Folder tree of the library panel (UI-11): one-level, lazy directory listing for the QML
//! tree ("add a folder, take what you need"). Pure `std::fs` — no Qt, testable.
//!
//! * folders first, then files; both in natural order (`clip2` < `clip10`), case-insensitive;
//! * hidden entries (dot-files, Windows "hidden" attribute) are skipped;
//! * only files the app can play are listed unless `show_all` (audio/video/image/PDF/PPTX);
//! * symbolic links: followed one level at a time, a link that points to one of its own
//!   ancestors is marked `loop` (the tree does not expand it); broken links are skipped;
//! * an unreadable directory is an error *value* (`code` + `detail`), never a panic.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;

use sd_model::entities::AssetKind;

/// One row of the tree.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    /// `audio` | `video` | `image` | `pdf` | `pptx` | `other` (folders: `folder`).
    pub kind: String,
    /// Symlink to a directory that contains this very directory (would recurse forever).
    #[serde(rename = "loop")]
    pub is_loop: bool,
}

/// Why a directory could not be listed. `code` is stable (QML translates it).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListError {
    /// `not_found` | `denied` | `not_dir` | `io`
    pub code: &'static str,
    pub detail: String,
}

fn kind_of(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    match AssetKind::from_extension(&ext) {
        AssetKind::Audio => "audio",
        AssetKind::Video => "video",
        AssetKind::Image => "image",
        AssetKind::Pdf => "pdf",
        AssetKind::Pptx => "pptx",
        AssetKind::Other => "other",
    }
}

#[cfg(windows)]
fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    name.starts_with('.') || meta.file_attributes() & 0x2 != 0
}

#[cfg(not(windows))]
fn is_hidden(name: &str, _meta: &std::fs::Metadata) -> bool {
    name.starts_with('.')
}

/// Natural, case-insensitive order: digit runs compare as numbers.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let da: String = a[si..i].iter().collect();
            let db: String = b[sj..j].iter().collect();
            let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
            let ord = ta
                .len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(tb))
                .then_with(|| da.len().cmp(&db.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let (ca, cb) = (
                a[i].to_lowercase().next().unwrap_or(a[i]),
                b[j].to_lowercase().next().unwrap_or(b[j]),
            );
            if ca != cb {
                return ca.cmp(&cb);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn error_of(e: &std::io::Error) -> ListError {
    use std::io::ErrorKind::*;
    let code = match e.kind() {
        NotFound => "not_found",
        PermissionDenied => "denied",
        NotADirectory => "not_dir",
        _ => "io",
    };
    ListError {
        code,
        detail: e.to_string(),
    }
}

/// List `dir` (one level). Unreadable single entries are skipped; an unreadable `dir` is an error.
pub fn list_dir(dir: &Path, show_all: bool) -> Result<Vec<Entry>, ListError> {
    let rd = std::fs::read_dir(dir).map_err(|e| error_of(&e))?;
    let here = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut out = Vec::new();
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        let path = item.path();
        // `metadata` follows symlinks: a broken link errors out and is skipped.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let lmeta = item.metadata().unwrap_or_else(|_| meta.clone());
        if is_hidden(&name, &lmeta) {
            continue;
        }
        if meta.is_dir() {
            let is_loop = lmeta.file_type().is_symlink()
                && std::fs::canonicalize(&path).is_ok_and(|real| here.starts_with(&real));
            out.push(Entry {
                name,
                path: path.to_string_lossy().into_owned(),
                is_dir: true,
                kind: "folder".into(),
                is_loop,
            });
        } else if meta.is_file() {
            let kind = kind_of(&path);
            if kind == "other" && !show_all {
                continue;
            }
            out.push(Entry {
                name,
                path: path.to_string_lossy().into_owned(),
                is_dir: false,
                kind: kind.into(),
                is_loop: false,
            });
        }
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natural_cmp(&a.name, &b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(out)
}

/// JSON for QML: `{"entries":[…],"error":"","detail":""}`.
pub fn list_json(dir: &str, show_all: bool) -> String {
    match list_dir(Path::new(dir), show_all) {
        Ok(entries) => json!({ "entries": entries, "error": "", "detail": "" }),
        Err(e) => json!({ "entries": [], "error": e.code, "detail": e.detail }),
    }
    .to_string()
}

/// `file:///…` URL (FolderDialog, drag & drop) → local path (`%20` decoded; Windows drive paths).
pub fn url_to_path(url: &str) -> String {
    let rest = url.strip_prefix("file://").unwrap_or(url);
    let b = rest.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    let s = String::from_utf8_lossy(&out).into_owned();
    // `/C:/media` → `C:/media`
    let bytes = s.as_bytes();
    if bytes.len() > 2 && bytes[0] == b'/' && bytes[2] == b':' && bytes[1].is_ascii_alphabetic() {
        return s[1..].to_owned();
    }
    s
}

/// Is `path` an existing directory (a stored folder may have disappeared).
pub fn is_dir(path: &str) -> bool {
    PathBuf::from(path).is_dir()
}

/// Recursively copy directory tree from `src` to `dst`.
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&from, &to)?;
        } else if ty.is_file() {
            copy_new(&from, &to)?;
        }
    }
    Ok(())
}

fn copy_new(src: &Path, dst: &Path) -> std::io::Result<()> {
    let mut input = std::fs::File::open(src)?;
    let mut output = std::fs::File::create_new(dst)?;
    if let Err(e) = std::io::copy(&mut input, &mut output) {
        drop(output);
        let _ = std::fs::remove_file(dst);
        return Err(e);
    }
    Ok(())
}

/// Import without overwriting an existing file in `dest_dir`.
pub fn copy_file_to(src: &Path, dest_dir: &Path) -> Result<PathBuf, ListError> {
    if !src.is_file() {
        return Err(ListError {
            code: "not_found",
            detail: format!("source is not a file: {}", src.display()),
        });
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| error_of(&e))?;
    let file_name = src.file_name().ok_or_else(|| ListError {
        code: "io",
        detail: "missing file name".into(),
    })?;
    let target = dest_dir.join(file_name);
    if target
        .canonicalize()
        .is_ok_and(|t| src.canonicalize().is_ok_and(|s| s == t))
    {
        return Ok(target);
    }
    let mut candidate = target.clone();
    for n in 2.. {
        match copy_new(src, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let mut name = target.file_stem().unwrap_or(file_name).to_os_string();
                name.push(format!(" ({n})"));
                if let Some(ext) = target.extension() {
                    name.push(".");
                    name.push(ext);
                }
                candidate = dest_dir.join(name);
            }
            Err(e) => return Err(error_of(&e)),
        }
    }
    unreachable!()
}

/// Copies a directory recursively from `src` into `dest_dir/<dirname>`.
pub fn copy_dir_to(src: &Path, dest_dir: &Path) -> Result<PathBuf, ListError> {
    if !src.is_dir() {
        return Err(ListError {
            code: "not_dir",
            detail: format!("source is not a directory: {}", src.display()),
        });
    }
    std::fs::create_dir_all(dest_dir).map_err(|e| error_of(&e))?;
    let dir_name = src.file_name().ok_or_else(|| ListError {
        code: "io",
        detail: "missing directory name".into(),
    })?;
    let target = dest_dir.join(dir_name);
    let source = src.canonicalize().map_err(|e| error_of(&e))?;
    if target.canonicalize().ok().as_ref() == Some(&source) {
        return Ok(target);
    }
    if dest_dir
        .canonicalize()
        .map_err(|e| error_of(&e))?
        .starts_with(&source)
    {
        return Err(ListError {
            code: "io",
            detail: "destination is inside the source folder".into(),
        });
    }
    std::fs::create_dir(&target).map_err(|e| error_of(&e))?;
    copy_dir_all(src, &target).map_err(|e| error_of(&e))?;
    Ok(target)
}

/// Given project path (e.g. `/path/to/MyShow.sdshow`), returns its internal media folder
/// (`/path/to/MyShow.sdshow/media`), ensuring it exists on disk.
pub fn project_media_dir(project_path: &str) -> String {
    let trimmed = project_path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let p = Path::new(trimmed);
    let media = p.join("media");
    let _ = std::fs::create_dir_all(&media);
    media.to_string_lossy().into_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("orpheus-fsbrowse-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ui_11_folder_listing_puts_folders_first_in_natural_order() {
        let d = tmp("order");
        for f in ["clip10.mp4", "clip2.mp4", "Clip1.mp4", "b.wav", "A.wav"] {
            fs::write(d.join(f), b"x").unwrap();
        }
        for f in ["zeta", "Alpha", "dir10", "dir9"] {
            fs::create_dir(d.join(f)).unwrap();
        }
        let names: Vec<_> = list_dir(&d, false)
            .unwrap()
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(
            names,
            [
                "Alpha",
                "dir9",
                "dir10",
                "zeta",
                "A.wav",
                "b.wav",
                "Clip1.mp4",
                "clip2.mp4",
                "clip10.mp4"
            ]
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ui_11_folder_listing_skips_hidden_and_unplayable_unless_asked() {
        let d = tmp("hidden");
        for f in [
            ".DS_Store",
            ".secret.mp3",
            "notes.txt",
            "a.mp3",
            "b.pdf",
            "c.pptx",
            "d.png",
        ] {
            fs::write(d.join(f), b"x").unwrap();
        }
        fs::create_dir(d.join(".git")).unwrap();
        let e = list_dir(&d, false).unwrap();
        let names: Vec<_> = e.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["a.mp3", "b.pdf", "c.pptx", "d.png"]);
        let kinds: Vec<_> = e.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["audio", "pdf", "pptx", "image"]);
        let all = list_dir(&d, true).unwrap();
        assert!(
            all.iter()
                .any(|e| e.name == "notes.txt" && e.kind == "other")
        );
        assert!(!all.iter().any(|e| e.name.starts_with('.')));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ui_11_natural_sort_handles_leading_zeros_and_ties() {
        assert_eq!(natural_cmp("a2", "a10"), Ordering::Less);
        assert_eq!(natural_cmp("a02", "a2"), Ordering::Greater);
        assert_eq!(natural_cmp("ABC", "abd"), Ordering::Less);
        assert_eq!(natural_cmp("a", "a1"), Ordering::Less);
        assert_eq!(natural_cmp("x", "x"), Ordering::Equal);
    }

    #[cfg(unix)]
    #[test]
    fn ui_11_symlink_loop_is_marked_and_broken_links_are_skipped() {
        let d = tmp("loop");
        fs::create_dir(d.join("sub")).unwrap();
        std::os::unix::fs::symlink(&d, d.join("sub").join("up")).unwrap();
        std::os::unix::fs::symlink(d.join("nowhere"), d.join("broken")).unwrap();
        std::os::unix::fs::symlink(d.join("sub"), d.join("ok")).unwrap();
        let top = list_dir(&d, false).unwrap();
        assert!(top.iter().all(|e| e.name != "broken"));
        assert!(top.iter().any(|e| e.name == "ok" && !e.is_loop));
        let sub = list_dir(&d.join("sub"), false).unwrap();
        assert!(sub.iter().any(|e| e.name == "up" && e.is_dir && e.is_loop));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ui_11_unreadable_or_missing_folder_is_an_error_value() {
        let d = tmp("err");
        let missing = list_dir(&d.join("gone"), false).unwrap_err();
        assert_eq!(missing.code, "not_found");
        fs::write(d.join("f.txt"), b"x").unwrap();
        assert!(list_dir(&d.join("f.txt"), false).is_err());
        let j: serde_json::Value =
            serde_json::from_str(&list_json(d.join("gone").to_str().unwrap(), false)).unwrap();
        assert_eq!(j["error"], "not_found");
        assert_eq!(j["entries"].as_array().unwrap().len(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = d.join("locked");
            fs::create_dir(&locked).unwrap();
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
            let r = list_dir(&locked, false);
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            // running as root can read anything
            if let Err(e) = r {
                assert_eq!(e.code, "denied");
            }
        }
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ui_11_file_urls_become_paths() {
        assert_eq!(
            url_to_path("file:///Users/me/My%20Media"),
            "/Users/me/My Media"
        );
        assert_eq!(url_to_path("file:///C:/Show/media"), "C:/Show/media");
        assert_eq!(url_to_path("/plain/path"), "/plain/path");
        assert_eq!(url_to_path("file:///a/100%"), "/a/100%");
    }

    #[test]
    fn ui_11_copy_file_and_dir_to_destination() {
        let d = tmp("copy_test");
        let src_file = d.join("sample.wav");
        fs::write(&src_file, b"wavdata").unwrap();
        let target_dir = d.join("dest_media");
        let copied = copy_file_to(&src_file, &target_dir).unwrap();
        assert_eq!(copied, target_dir.join("sample.wav"));
        assert_eq!(fs::read(&copied).unwrap(), b"wavdata");
        fs::write(&src_file, b"other").unwrap();
        let second = copy_file_to(&src_file, &target_dir).unwrap();
        assert_ne!(second, copied);
        assert_eq!(fs::read(&copied).unwrap(), b"wavdata");
        assert_eq!(fs::read(&second).unwrap(), b"other");

        // Copy directory
        let src_dir = d.join("album");
        fs::create_dir_all(src_dir.join("sub")).unwrap();
        fs::write(src_dir.join("song1.mp3"), b"song1").unwrap();
        fs::write(src_dir.join("sub").join("song2.mp3"), b"song2").unwrap();
        assert!(copy_dir_to(&src_dir, &src_dir.join("sub")).is_err());

        let copied_dir = copy_dir_to(&src_dir, &target_dir).unwrap();
        assert_eq!(copied_dir, target_dir.join("album"));
        assert_eq!(fs::read(copied_dir.join("song1.mp3")).unwrap(), b"song1");
        assert_eq!(
            fs::read(copied_dir.join("sub").join("song2.mp3")).unwrap(),
            b"song2"
        );

        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn ui_11_project_media_dir_creates_and_returns_path() {
        let d = tmp("proj");
        let proj = d.join("MyShow.sdshow");
        let m = project_media_dir(proj.to_str().unwrap());
        assert_eq!(m, proj.join("media").to_string_lossy());
        assert!(proj.join("media").is_dir());
        let _ = fs::remove_dir_all(&d);
    }
}

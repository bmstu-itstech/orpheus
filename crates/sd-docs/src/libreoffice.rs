//! PPTX → PDF through LibreOffice headless (§13.1–13.2, DOC-02/03/04).
//!
//! LibreOffice is an optional **external process** (MPL-2.0), never linked or bundled.
//! Conversion always runs with a dedicated user profile (`-env:UserInstallation=<file URL>`),
//! so it never conflicts with the operator's running LibreOffice, and that profile is seeded
//! with macro execution disabled.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::error::DocsError;
use crate::platform;
use crate::util::{self, WaitOutcome};

/// Oldest supported major version (`--convert-to` + `-env:UserInstallation` are much older;
/// this just rejects ancient installs with known PPTX import problems).
pub const MIN_MAJOR_VERSION: u32 = 6;
/// `soffice --version` deadline.
const VERSION_TIMEOUT: Duration = Duration::from_secs(30);

/// A located, version-checked `soffice` executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SofficeInfo {
    pub path: PathBuf,
    /// Numeric version, e.g. `24.8.4.2` — part of the DOC-05 cache key.
    pub version: String,
    /// Full first line of `soffice --version`.
    pub version_line: String,
}

/// DOC-02: candidate executables in search order. An explicit override, if given, is the only
/// candidate (a wrong override is reported instead of silently using another install).
pub fn candidate_paths(override_path: Option<&Path>) -> Vec<PathBuf> {
    if let Some(p) = override_path {
        return vec![p.to_owned()];
    }
    if let Some(p) = std::env::var_os("ORPHEUS_SOFFICE") {
        return vec![PathBuf::from(p)];
    }
    let mut v = platform::soffice_standard_paths();
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in platform::soffice_path_names() {
                let p = dir.join(name);
                if !v.contains(&p) {
                    v.push(p);
                }
            }
        }
    }
    v
}

/// DOC-02: locate LibreOffice and check its version. `profile_dir` is the dedicated profile
/// (also used for `--version`, so a running user instance is never contacted).
pub fn locate(override_path: Option<&Path>, profile_dir: &Path) -> Result<SofficeInfo, DocsError> {
    let candidates = candidate_paths(override_path);
    let Some(path) = candidates.iter().find(|p| p.is_file()).cloned() else {
        return Err(DocsError::LibreOfficeNotFound {
            searched: candidates,
        });
    };
    let line = query_version(&path, profile_dir)?;
    let version = parse_version(&line).ok_or_else(|| {
        DocsError::ConversionFailed(format!("unrecognised version output: {line:?}"))
    })?;
    let major: u32 = version
        .split('.')
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    if major < MIN_MAJOR_VERSION {
        return Err(DocsError::LibreOfficeTooOld {
            found: version,
            min: MIN_MAJOR_VERSION,
        });
    }
    Ok(SofficeInfo {
        path,
        version,
        version_line: line,
    })
}

fn query_version(soffice: &Path, profile_dir: &Path) -> Result<String, DocsError> {
    std::fs::create_dir_all(profile_dir)?;
    let work = util::unique_dir(&profile_dir.with_extension("tmp"), "ver")?;
    let (out, err) = (work.join("stdout.txt"), work.join("stderr.txt"));
    let mut cmd = Command::new(soffice);
    cmd.arg(profile_arg(profile_dir)).arg("--version");
    let never = AtomicBool::new(false);
    let res = util::run_with_deadline(cmd, &out, &err, VERSION_TIMEOUT, &never, &mut |_| {});
    let text = util::tail(&out, 4096);
    let _ = std::fs::remove_dir_all(&work);
    match res {
        Ok(WaitOutcome::Exited(_)) => {}
        Ok(WaitOutcome::TimedOut) => {
            return Err(DocsError::ConversionFailed(
                "`soffice --version` timed out".into(),
            ));
        }
        Ok(WaitOutcome::Cancelled) => return Err(DocsError::Cancelled),
        Err(e) => {
            return Err(DocsError::ConversionFailed(format!(
                "cannot run {}: {e}",
                soffice.display()
            )));
        }
    }
    Ok(text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned())
}

/// `"LibreOffice 24.8.4.2 bc3a5...(X86_64)"` → `"24.8.4.2"`. Any product name is accepted
/// (Collabora Office, distro builds); the first dotted number wins.
pub fn parse_version(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|tok| {
            let mut parts = tok.split('.');
            let all_digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
            parts.next().is_some_and(all_digits)
                && parts.clone().count() >= 1
                && parts.all(all_digits)
        })
        .map(str::to_owned)
}

/// File URL for `-env:UserInstallation` on the current OS.
pub fn path_to_file_url(path: &Path) -> String {
    file_url(&path.to_string_lossy(), cfg!(windows))
}

/// `"/tmp/my prof"` → `file:///tmp/my%20prof`; Windows `"C:\a b\p"` → `file:///C:/a%20b/p`,
/// UNC `"\\srv\share\p"` → `file://srv/share/p`.
pub(crate) fn file_url(path: &str, windows: bool) -> String {
    let enc = |s: &str, keep_colon: bool| {
        let mut o = String::with_capacity(s.len());
        for b in s.bytes() {
            let c = b as char;
            if c.is_ascii_alphanumeric() || "-._~/".contains(c) || (keep_colon && c == ':') {
                o.push(c);
            } else {
                o.push_str(&format!("%{b:02X}"));
            }
        }
        o
    };
    if windows {
        let p = path.replace('\\', "/");
        let p = p.strip_prefix("//?/").map(str::to_owned).unwrap_or(p);
        if let Some(unc) = p.strip_prefix("//") {
            return format!("file://{}", enc(unc, false));
        }
        // drive letter: keep "C:" unescaped
        format!("file:///{}", enc(p.trim_start_matches('/'), true))
    } else {
        format!("file://{}", enc(path, false))
    }
}

fn profile_arg(profile_dir: &Path) -> OsString {
    OsString::from(format!(
        "-env:UserInstallation={}",
        path_to_file_url(profile_dir)
    ))
}

/// DOC-04: the full argument list (testable without running anything).
pub fn conversion_args(input: &Path, out_dir: &Path, profile_dir: &Path) -> Vec<OsString> {
    let mut v: Vec<OsString> = vec![profile_arg(profile_dir)];
    for a in [
        "--headless",
        "--invisible",
        "--nologo",
        "--nodefault",
        "--nolockcheck",
        "--norestore",
        "--nofirststartwizard",
        "--convert-to",
        "pdf",
        "--outdir",
    ] {
        v.push(a.into());
    }
    v.push(out_dir.as_os_str().to_owned());
    v.push(input.as_os_str().to_owned());
    v
}

/// Seed the dedicated profile: macros disabled ("very high" security + execution disabled).
pub(crate) fn seed_profile(profile_dir: &Path) -> Result<(), DocsError> {
    const XCU: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<oor:items xmlns:oor="http://openoffice.org/2001/registry" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="MacroSecurityLevel" oor:op="fuse"><value>3</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Security/Scripting"><prop oor:name="DisableMacrosExecution" oor:op="fuse"><value>true</value></prop></item>
<item oor:path="/org.openoffice.Office.Common/Misc"><prop oor:name="FirstRun" oor:op="fuse"><value>false</value></prop></item>
</oor:items>
"#;
    let user = profile_dir.join("user");
    std::fs::create_dir_all(&user)?;
    let xcu = user.join("registrymodifications.xcu");
    // Only seed a fresh profile; LibreOffice rewrites the file itself, keeping our values.
    // If an existing file lost our settings, rewrite it.
    let ok = std::fs::read_to_string(&xcu)
        .map(|s| s.contains("DisableMacrosExecution") && s.contains("MacroSecurityLevel"))
        .unwrap_or(false);
    if !ok {
        util::write_atomic(&xcu, XCU.as_bytes())?;
    }
    Ok(())
}

/// Converts presentations to PDF. Implemented by [`LibreOfficeConverter`]; tests use fakes.
pub trait PresentationConverter: Send + Sync + std::fmt::Debug {
    /// Locate the converter and return a version id for the DOC-05 cache key. May block
    /// (runs a process); called on a worker thread, once per engine.
    fn detect(&self) -> Result<String, DocsError>;
    /// Convert `input` to a PDF inside `work_dir` (fresh, empty) and return its path.
    /// Must honour `timeout` and `cancel` (kill the child) and report progress 0..1.
    fn convert(
        &self,
        input: &Path,
        work_dir: &Path,
        timeout: Duration,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<PathBuf, DocsError>;
}

/// LibreOffice headless converter (DOC-02/04).
#[derive(Debug)]
pub struct LibreOfficeConverter {
    override_path: Option<PathBuf>,
    profile_dir: PathBuf,
    located: OnceLock<Result<SofficeInfo, DocsError>>,
}

impl LibreOfficeConverter {
    pub fn new(override_path: Option<PathBuf>, profile_dir: PathBuf) -> Self {
        Self {
            override_path,
            profile_dir,
            located: OnceLock::new(),
        }
    }

    /// Locate once (blocking) and remember the result.
    pub fn soffice(&self) -> Result<SofficeInfo, DocsError> {
        self.located
            .get_or_init(|| locate(self.override_path.as_deref(), &self.profile_dir))
            .clone()
    }
}

/// Monotone progress estimate while LibreOffice runs (it reports nothing itself).
fn estimate(elapsed: Duration) -> f32 {
    let t = elapsed.as_secs_f32();
    0.1 + 0.8 * (1.0 - (-t / 15.0).exp())
}

impl PresentationConverter for LibreOfficeConverter {
    fn detect(&self) -> Result<String, DocsError> {
        self.soffice().map(|s| s.version)
    }

    fn convert(
        &self,
        input: &Path,
        work_dir: &Path,
        timeout: Duration,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(f32),
    ) -> Result<PathBuf, DocsError> {
        let soffice = self.soffice()?;
        seed_profile(&self.profile_dir)?;
        // Copy under a neutral name: predictable output name, no odd characters on the
        // command line. Keep the extension (LibreOffice picks the import filter by it).
        let ext = input
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let staged = work_dir.join(format!("input.{ext}"));
        std::fs::copy(input, &staged)?;
        let out_dir = work_dir.join("out");
        std::fs::create_dir_all(&out_dir)?;

        let mut cmd = Command::new(&soffice.path);
        cmd.args(conversion_args(&staged, &out_dir, &self.profile_dir));
        cmd.current_dir(work_dir);
        let (so, se) = (work_dir.join("stdout.txt"), work_dir.join("stderr.txt"));
        progress(0.1);
        let mut last = std::time::Instant::now();
        let outcome = util::run_with_deadline(cmd, &so, &se, timeout, cancel, &mut |el| {
            if last.elapsed() >= Duration::from_millis(500) {
                last = std::time::Instant::now();
                progress(estimate(el));
            }
        })
        .map_err(|e| {
            DocsError::ConversionFailed(format!("cannot start {}: {e}", soffice.path.display()))
        })?;
        let exit = match outcome {
            WaitOutcome::Cancelled => return Err(DocsError::Cancelled),
            WaitOutcome::TimedOut => return Err(DocsError::ConversionTimeout(timeout)),
            WaitOutcome::Exited(st) => st,
        };
        let pdf = out_dir.join("input.pdf");
        let head = util::read_head(&pdf, 1024).ok();
        if !head.as_deref().is_some_and(util::looks_like_pdf) {
            let mut msg = util::tail(&se, 2000);
            if msg.is_empty() {
                msg = util::tail(&so, 2000);
            }
            if msg.is_empty() {
                msg = "no PDF was produced".into();
            }
            if !exit.success() {
                msg = format!("{msg} ({exit})");
            }
            return Err(DocsError::ConversionFailed(msg));
        }
        progress(0.9);
        Ok(pdf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TestSlide, build_pptx};

    #[test]
    fn doc_02_version_parsing() {
        assert_eq!(
            parse_version("LibreOffice 24.8.4.2 bb3cfa12c7b1bf994ecc5649a80400d06cd71002"),
            Some("24.8.4.2".into())
        );
        assert_eq!(
            parse_version("Collabora Office 23.05.9.1 abc"),
            Some("23.05.9.1".into())
        );
        assert_eq!(
            parse_version("LibreOffice 7.3.7.2 30(Build:2)"),
            Some("7.3.7.2".into())
        );
        assert_eq!(parse_version("garbage"), None);
        assert_eq!(parse_version("LibreOffice 7"), None);
    }

    #[test]
    fn doc_04_profile_file_urls_per_os() {
        assert_eq!(
            file_url("/tmp/orpheus/lo profile", false),
            "file:///tmp/orpheus/lo%20profile"
        );
        assert_eq!(file_url("/a/ü", false), "file:///a/%C3%BC");
        assert_eq!(
            file_url(r"C:\Users\Op\Cache\lo-profile", true),
            "file:///C:/Users/Op/Cache/lo-profile"
        );
        assert_eq!(
            file_url(r"C:\Program Files\x", true),
            "file:///C:/Program%20Files/x"
        );
        assert_eq!(
            file_url(r"\\server\share\prof", true),
            "file://server/share/prof"
        );
        assert_eq!(file_url(r"\\?\C:\p", true), "file:///C:/p");
    }

    #[test]
    fn doc_04_conversion_args() {
        let args = conversion_args(
            Path::new("/w/input.pptx"),
            Path::new("/w/out"),
            Path::new("/c/prof"),
        );
        let s: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(s[0], "-env:UserInstallation=file:///c/prof");
        for flag in [
            "--headless",
            "--norestore",
            "--convert-to",
            "pdf",
            "--outdir",
        ] {
            assert!(s.iter().any(|a| a == flag), "missing {flag}");
        }
        assert_eq!(&s[s.len() - 2..], ["/w/out", "/w/input.pptx"]);
    }

    #[test]
    fn doc_02_override_is_the_only_candidate_and_missing_is_typed() {
        let bogus = Path::new("/definitely/not/here/soffice");
        assert_eq!(candidate_paths(Some(bogus)), vec![bogus.to_owned()]);
        let dir = tempfile::tempdir().unwrap();
        match locate(Some(bogus), dir.path()) {
            Err(DocsError::LibreOfficeNotFound { searched }) => {
                assert_eq!(searched, vec![bogus.to_owned()])
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!candidate_paths(None).is_empty());
    }

    #[test]
    fn doc_04_profile_is_seeded_with_macros_disabled() {
        let dir = tempfile::tempdir().unwrap();
        seed_profile(dir.path()).unwrap();
        let s = std::fs::read_to_string(dir.path().join("user/registrymodifications.xcu")).unwrap();
        assert!(s.contains("DisableMacrosExecution") && s.contains("<value>true</value>"));
        assert!(s.contains("MacroSecurityLevel"));
    }

    /// Real LibreOffice run (skips when not installed). Generates its own PPTX.
    #[test]
    fn doc_04_real_libreoffice_converts_generated_pptx() {
        let dir = tempfile::tempdir().unwrap();
        let conv = LibreOfficeConverter::new(None, dir.path().join("lo-profile"));
        let info = match conv.soffice() {
            Ok(i) => i,
            Err(e) => {
                eprintln!("NOTE: skipping real LibreOffice test: {e}");
                return;
            }
        };
        eprintln!("using {} ({})", info.path.display(), info.version_line);
        let pptx = dir.path().join("Deck with spaces.pptx");
        let slides = [
            TestSlide::new("Hello Orpheus").notes("note one"),
            TestSlide::new("Second slide"),
        ];
        std::fs::write(&pptx, build_pptx(&slides, true)).unwrap();
        let work = util::unique_dir(&dir.path().join("work"), "job").unwrap();
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        let pdf = conv
            .convert(&pptx, &work, Duration::from_secs(120), &cancel, &mut |p| {
                seen.push(p)
            })
            .unwrap();
        let head = util::read_head(&pdf, 8).unwrap();
        assert!(head.starts_with(b"%PDF"), "output is not a PDF: {head:?}");
        assert!(!seen.is_empty() && seen.windows(2).all(|w| w[0] <= w[1]));
        // our dedicated profile was used
        assert!(dir.path().join("lo-profile/user").is_dir());
    }

    #[test]
    fn doc_04_real_libreoffice_conversion_can_be_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let conv = LibreOfficeConverter::new(None, dir.path().join("lo-profile"));
        if let Err(e) = conv.soffice() {
            eprintln!("NOTE: skipping real LibreOffice cancel test: {e}");
            return;
        }
        let pptx = dir.path().join("d.pptx");
        std::fs::write(&pptx, build_pptx(&[TestSlide::new("x")], false)).unwrap();
        let work = util::unique_dir(&dir.path().join("work"), "job").unwrap();
        let cancel = AtomicBool::new(true);
        let t0 = std::time::Instant::now();
        let r = conv.convert(&pptx, &work, Duration::from_secs(120), &cancel, &mut |_| {});
        assert_eq!(r, Err(DocsError::Cancelled));
        assert!(t0.elapsed() < Duration::from_secs(10));
    }
}

//! `cargo xtask bootstrap [--yes] [--strict]` — checks build prerequisites (BLD-01).
//!
//! Without `--yes` nothing is installed: we only report what is missing and print per-OS
//! instructions. With `--yes` we run, *visibly*, the few safe fixes we know: `brew install` on
//! macOS (no sudo) and the PDFium fetch script from `sd-docs`. Linux and Windows package
//! managers need admin rights, so for them we only print the exact command to run.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

use crate::qt::{self, QtInstall};
use crate::util::{
    capture, first_line, host_arch, host_platform, parse_version, run, which, workspace_root,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Required,
    Optional,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ok,
    Warn,
    Missing,
}

#[derive(Debug, Clone)]
enum Fix {
    /// Homebrew formula (macOS only).
    Brew(&'static str),
    /// A fetch script shipped in the repository.
    Script(PathBuf),
}

#[derive(Debug)]
struct Item {
    name: &'static str,
    level: Level,
    state: State,
    detail: String,
    hints: Vec<String>,
    fix: Option<Fix>,
}

impl Item {
    fn ok(name: &'static str, level: Level, detail: impl Into<String>) -> Self {
        Self {
            name,
            level,
            state: State::Ok,
            detail: detail.into(),
            hints: Vec::new(),
            fix: None,
        }
    }
    fn warn(
        name: &'static str,
        level: Level,
        detail: impl Into<String>,
        hints: Vec<String>,
    ) -> Self {
        Self {
            name,
            level,
            state: State::Warn,
            detail: detail.into(),
            hints,
            fix: None,
        }
    }
    fn missing(
        name: &'static str,
        level: Level,
        detail: impl Into<String>,
        hints: Vec<String>,
    ) -> Self {
        Self {
            name,
            level,
            state: State::Missing,
            detail: detail.into(),
            hints,
            fix: None,
        }
    }
    fn with_fix(mut self, fix: Option<Fix>) -> Self {
        self.fix = fix;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Os {
    Windows,
    Macos,
    Linux(Distro),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Distro {
    Debian,
    Fedora,
    Arch,
    Unknown,
}

fn detect_os() -> Os {
    match std::env::consts::OS {
        "windows" => Os::Windows,
        "macos" => Os::Macos,
        "linux" => Os::Linux(detect_distro()),
        _ => Os::Other,
    }
}

fn os_label(os: Os) -> &'static str {
    match os {
        Os::Windows => "Windows",
        Os::Macos => "macOS",
        Os::Linux(Distro::Debian) => "Linux, Debian/Ubuntu family",
        Os::Linux(Distro::Fedora) => "Linux, Fedora/RHEL family",
        Os::Linux(Distro::Arch) => "Linux, Arch family",
        Os::Linux(Distro::Unknown) => "Linux, unknown distribution",
        Os::Other => "unsupported OS",
    }
}

fn detect_distro() -> Distro {
    let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    distro_from_os_release(&text)
}

fn distro_from_os_release(text: &str) -> Distro {
    let mut ids = String::new();
    for line in text.lines() {
        if let Some(v) = line
            .strip_prefix("ID=")
            .or_else(|| line.strip_prefix("ID_LIKE="))
        {
            ids.push(' ');
            ids.push_str(&v.replace('"', ""));
        }
    }
    let has = |w: &str| ids.split_whitespace().any(|x| x == w);
    if has("debian") || has("ubuntu") {
        Distro::Debian
    } else if has("fedora") || has("rhel") {
        Distro::Fedora
    } else if has("arch") {
        Distro::Arch
    } else {
        Distro::Unknown
    }
}

/// Per-OS install hint for a component.
fn hint(component: &str, os: Os) -> String {
    let s = match (component, os) {
        ("rust", Os::Windows) => "winget install Rustlang.Rustup   (or https://rustup.rs)",
        ("rust", _) => {
            "Install rustup: https://rustup.rs  (curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh)"
        }
        ("cxx", Os::Windows) => {
            "Install Visual Studio 2022 Build Tools with the \"Desktop development with C++\" workload: winget install Microsoft.VisualStudio.2022.BuildTools"
        }
        ("cxx", Os::Macos) => "xcode-select --install",
        ("cxx", Os::Linux(Distro::Debian)) => "sudo apt install build-essential",
        ("cxx", Os::Linux(Distro::Fedora)) => "sudo dnf install gcc-c++",
        ("cxx", Os::Linux(Distro::Arch)) => "sudo pacman -S base-devel",
        ("cmake", Os::Windows) => "winget install Kitware.CMake",
        ("cmake", Os::Macos) => "brew install cmake",
        ("cmake", Os::Linux(Distro::Debian)) => "sudo apt install cmake",
        ("cmake", Os::Linux(Distro::Fedora)) => "sudo dnf install cmake",
        ("cmake", Os::Linux(Distro::Arch)) => "sudo pacman -S cmake",
        ("ninja", Os::Windows) => "winget install Ninja-build.Ninja",
        ("ninja", Os::Macos) => "brew install ninja",
        ("ninja", Os::Linux(Distro::Debian)) => "sudo apt install ninja-build",
        ("ninja", Os::Linux(Distro::Fedora)) => "sudo dnf install ninja-build",
        ("ninja", Os::Linux(Distro::Arch)) => "sudo pacman -S ninja",
        ("qt", Os::Windows) => {
            "Qt online installer (MSVC 2022 64-bit kit) or: pip install aqtinstall && aqt install-qt windows desktop 6.8.3 win64_msvc2022_64 -O C:\\Qt; then set QMAKE=C:\\Qt\\6.8.3\\msvc2022_64\\bin\\qmake.exe"
        }
        ("qt", Os::Macos) => {
            "brew install qt   (on Apple Silicon make sure it is the /opt/homebrew one)"
        }
        ("qt", Os::Linux(Distro::Debian)) => {
            "sudo apt install qt6-base-dev qt6-base-dev-tools qt6-declarative-dev qt6-declarative-dev-tools   (Ubuntu 22.04 ships Qt 6.2; for a newer LTS use aqtinstall)"
        }
        ("qt", Os::Linux(Distro::Fedora)) => {
            "sudo dnf install qt6-qtbase-devel qt6-qtdeclarative-devel"
        }
        ("qt", Os::Linux(Distro::Arch)) => "sudo pacman -S qt6-base qt6-declarative",
        ("pkg-config", Os::Macos) => "brew install pkgconf",
        ("pkg-config", Os::Linux(Distro::Debian)) => "sudo apt install pkg-config",
        ("pkg-config", Os::Linux(Distro::Fedora)) => "sudo dnf install pkgconf-pkg-config",
        ("pkg-config", Os::Linux(Distro::Arch)) => "sudo pacman -S pkgconf",
        ("mpv", Os::Windows) => {
            "Download an mpv-dev-x86_64 archive (e.g. from the shinchiro/mpv-winbuild-cmake releases) and unpack libmpv-2.dll + include/ into third_party\\mpv\\windows-x64\\"
        }
        ("mpv", Os::Macos) => "brew install mpv",
        ("mpv", Os::Linux(Distro::Debian)) => "sudo apt install libmpv-dev",
        ("mpv", Os::Linux(Distro::Fedora)) => {
            "sudo dnf install mpv-devel   (package name/repo depends on the Fedora release; RPM Fusion may be needed)"
        }
        ("mpv", Os::Linux(Distro::Arch)) => "sudo pacman -S mpv",
        ("libreoffice", Os::Windows) => {
            "winget install TheDocumentFoundation.LibreOffice   (optional: only for PPTX import)"
        }
        ("libreoffice", Os::Macos) => {
            "brew install --cask libreoffice   (optional: only for PPTX import)"
        }
        ("libreoffice", Os::Linux(Distro::Debian)) => {
            "sudo apt install libreoffice-impress   (optional: only for PPTX import)"
        }
        ("libreoffice", Os::Linux(Distro::Fedora)) => {
            "sudo dnf install libreoffice-impress   (optional: only for PPTX import)"
        }
        ("libreoffice", Os::Linux(Distro::Arch)) => {
            "sudo pacman -S libreoffice-fresh   (optional: only for PPTX import)"
        }
        ("poppler", Os::Windows) => {
            "conda install -c conda-forge poppler   |   choco install poppler   |   scoop install poppler   (optional: PDF fallback renderer; or unpack poppler into third_party\\poppler\\)"
        }
        ("poppler", Os::Macos) => "brew install poppler   (optional: PDF fallback renderer)",
        ("poppler", Os::Linux(Distro::Debian)) => {
            "sudo apt install poppler-utils   (optional: PDF fallback renderer)"
        }
        ("poppler", Os::Linux(Distro::Fedora)) => {
            "sudo dnf install poppler-utils   (optional: PDF fallback renderer)"
        }
        ("poppler", Os::Linux(Distro::Arch)) => {
            "sudo pacman -S poppler   (optional: PDF fallback renderer)"
        }
        ("cargo-tools", _) => "cargo install --locked cargo-deny cargo-audit",
        ("mdbook", _) => "cargo install --locked mdbook   (optional: to build docs/book)",
        (_, Os::Linux(Distro::Unknown)) => "install it with your distribution's package manager",
        _ => "see README.md → «Предварительные требования»",
    };
    s.to_owned()
}

fn brew() -> Option<PathBuf> {
    // On Apple Silicon prefer the native Homebrew prefix.
    let order: &[&str] = if host_arch() == "arm64" {
        &["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
    } else {
        &["/usr/local/bin/brew", "/opt/homebrew/bin/brew"]
    };
    order
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .or_else(|| which("brew"))
}

fn brew_fix(os: Os, formula: &'static str) -> Option<Fix> {
    (os == Os::Macos).then_some(Fix::Brew(formula))
}

// ───────────────────────────── individual checks ─────────────────────────────

fn pinned_toolchain() -> Option<String> {
    let text = std::fs::read_to_string(workspace_root().join("rust-toolchain.toml")).ok()?;
    text.lines().find_map(|l| {
        let l = l.trim();
        let v = l.strip_prefix("channel")?.trim_start().strip_prefix('=')?;
        Some(v.trim().trim_matches('"').to_owned())
    })
}

fn check_rust(os: Os) -> Item {
    const N: &str = "Rust toolchain";
    let Some(rustc) = capture("rustc", ["--version"]) else {
        return Item::missing(
            N,
            Level::Required,
            "rustc not found",
            vec![hint("rust", os)],
        );
    };
    let pinned = pinned_toolchain().unwrap_or_default();
    let installed = rustc.split_whitespace().nth(1).unwrap_or("").to_owned();
    let rustup = which("rustup").is_some();
    let matches =
        parse_version(&installed).is_some() && parse_version(&installed) == parse_version(&pinned);
    match (matches, rustup) {
        (true, true) => Item::ok(N, Level::Required, format!("{rustc} (pinned {pinned}, rustup)")),
        (true, false) => Item::ok(N, Level::Required, format!("{rustc} (matches pin {pinned}; no rustup — the pin is not enforced automatically)")),
        (false, true) => Item::warn(N, Level::Required, format!("{rustc}, but rust-toolchain.toml pins {pinned}"), vec![format!("rustup toolchain install {pinned}")]),
        (false, false) => Item::warn(
            N,
            Level::Required,
            format!("{rustc}, rust-toolchain.toml pins {pinned}, and rustup is not installed so the pin is ignored"),
            vec![hint("rust", os), "CI uses the pinned version; mismatches may produce different clippy/rustfmt results.".to_owned()],
        ),
    }
}

fn check_cxx(os: Os) -> Item {
    const N: &str = "C++ compiler";
    match os {
        Os::Windows => {
            if let Some(cl) = which("cl") {
                return Item::ok(
                    N,
                    Level::Required,
                    format!("MSVC cl.exe at {}", cl.display()),
                );
            }
            let pf = std::env::var_os("ProgramFiles(x86)")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("C:\\Program Files (x86)"));
            let vswhere = pf
                .join("Microsoft Visual Studio")
                .join("Installer")
                .join("vswhere.exe");
            let found = capture(
                &vswhere,
                [
                    "-latest",
                    "-products",
                    "*",
                    "-requires",
                    "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                    "-property",
                    "installationPath",
                ],
            )
            .filter(|s| !s.is_empty());
            match found {
                Some(path) => Item::ok(
                    N,
                    Level::Required,
                    format!("Visual Studio C++ tools at {path}"),
                ),
                None => Item::missing(
                    N,
                    Level::Required,
                    "MSVC (Visual Studio Build Tools) not found",
                    vec![hint("cxx", os)],
                ),
            }
        }
        _ => {
            if os == Os::Macos && capture("xcode-select", ["-p"]).is_none() {
                return Item::missing(
                    N,
                    Level::Required,
                    "Xcode Command Line Tools not installed",
                    vec![hint("cxx", os)],
                );
            }
            for cc in ["c++", "clang++", "g++"] {
                if let Some(v) = capture(cc, ["--version"]) {
                    return Item::ok(N, Level::Required, format!("{cc}: {}", first_line(&v)));
                }
            }
            Item::missing(
                N,
                Level::Required,
                "no c++/clang++/g++ found",
                vec![hint("cxx", os)],
            )
        }
    }
}

fn check_tool(os: Os, name: &'static str, bin: &str, key: &str, formula: &'static str) -> Item {
    match capture(bin, ["--version"]) {
        Some(v) => Item::ok(name, Level::Required, first_line(&v).to_owned()),
        None => Item::missing(
            name,
            Level::Required,
            format!("`{bin}` not found on PATH"),
            vec![hint(key, os)],
        )
        .with_fix(brew_fix(os, formula)),
    }
}

fn describe(q: &QtInstall) -> String {
    format!(
        "Qt {} ({}, {}, via {})",
        q.version_string(),
        q.qmake.display(),
        q.archs_string(),
        q.origin
    )
}

fn check_qt(os: Os) -> Item {
    const N: &str = "Qt 6";
    let all = qt::discover();
    let qt6: Vec<&QtInstall> = all.iter().filter(|q| q.version.0 == 6).collect();
    let good: Vec<&QtInstall> = qt6
        .iter()
        .copied()
        .filter(|q| q.arch_matches_host())
        .collect();
    let mut hints: Vec<String> = all
        .iter()
        .map(|q| format!("found: {}", describe(q)))
        .collect();

    if qt6.is_empty() {
        hints.insert(0, hint("qt", os));
        let detail = if all.is_empty() {
            "qmake6/qmake not found".to_owned()
        } else {
            "only non-Qt-6 installations found".to_owned()
        };
        return Item::missing(N, Level::Required, detail, hints).with_fix(brew_fix(os, "qt"));
    }
    let Some(sel) = qt::selected(&all) else {
        let best = good.first().copied().unwrap_or(qt6[0]);
        hints.insert(
            0,
            format!(
                "Qt is installed but not on PATH. Set QMAKE={} (or add its bin/ to PATH)",
                best.qmake.display()
            ),
        );
        return Item::warn(
            N,
            Level::Required,
            format!("{} — not on PATH and QMAKE is unset", describe(best)),
            hints,
        );
    };
    if sel.version.0 != 6 {
        hints.insert(
            0,
            format!(
                "QMAKE points to Qt {}; point it at a Qt 6 qmake",
                sel.version_string()
            ),
        );
        return Item::warn(N, Level::Required, describe(sel), hints);
    }
    if !sel.arch_matches_host() {
        let msg = format!(
            "{} — architecture does not match host ({})",
            describe(sel),
            host_arch()
        );
        match good.first() {
            Some(alt) => hints.insert(
                0,
                format!(
                    "Use the native Qt: export QMAKE={}   (PowerShell: $env:QMAKE=\"...\")",
                    alt.qmake.display()
                ),
            ),
            None => hints.insert(
                0,
                format!("Install a native {} Qt 6. {}", host_arch(), hint("qt", os)),
            ),
        }
        return Item::warn(N, Level::Required, msg, hints);
    }
    if (sel.version.0, sel.version.1) < (6, 5) {
        hints.insert(0, "Qt older than 6.5 LTS: building may work, but the supported baseline is a current Qt 6 LTS".to_owned());
        return Item::warn(N, Level::Required, describe(sel), hints);
    }
    let others = qt6.len() - 1;
    let extra = if others > 0 {
        format!(" (+{others} other Qt 6 install(s))")
    } else {
        String::new()
    };
    let mut item = Item::ok(N, Level::Required, format!("{}{extra}", describe(sel)));
    // Surface foreign-arch installs even when the selected one is fine: they bite later.
    if qt6.iter().any(|q| !q.arch_matches_host()) {
        item.hints = qt6
            .iter()
            .filter(|q| !q.arch_matches_host())
            .map(|q| format!("note: foreign-arch Qt also present: {}", describe(q)))
            .collect();
        if sel.origin != "QMAKE" {
            item.hints.push(format!(
                "tip: export QMAKE={} to pin the build to the native one",
                sel.qmake.display()
            ));
        }
    }
    item
}

fn check_mpv(os: Os) -> Item {
    const N: &str = "libmpv";
    let local = third_party_lib(
        "mpv",
        &[
            "libmpv-2.dll",
            "mpv-2.dll",
            "libmpv.dylib",
            "libmpv.so",
            "libmpv.2.dylib",
            "libmpv.so.2",
        ],
    );
    if let Some(p) = &local {
        return Item::ok(N, Level::Optional, format!("third_party: {}", p.display()));
    }
    if os == Os::Windows {
        return Item::missing(
            N,
            Level::Optional,
            "libmpv-2.dll not found in third_party\\mpv\\",
            vec![hint("mpv", os)],
        );
    }
    if which("pkg-config").is_none() && which("pkgconf").is_none() {
        return Item::missing(
            N,
            Level::Optional,
            "pkg-config not found (needed to locate libmpv)",
            vec![hint("pkg-config", os), hint("mpv", os)],
        )
        .with_fix(brew_fix(os, "pkgconf"));
    }
    let pc = if which("pkg-config").is_some() {
        "pkg-config"
    } else {
        "pkgconf"
    };
    match capture(pc, ["--modversion", "mpv"]) {
        Some(v) => Item::ok(N, Level::Optional, format!("mpv {v} (pkg-config)")),
        None => Item::missing(
            N,
            Level::Optional,
            "pkg-config cannot find `mpv`",
            vec![
                hint("mpv", os),
                "optional: hardware video decoding (sd-video `mpv` feature); without it ffmpeg is used".to_owned(),
            ],
        )
        .with_fix(brew_fix(os, "mpv")),
    }
}

/// Platform directory names accepted under `third_party/<lib>/`: ours and pdfium-binaries'.
fn platform_dirs() -> Vec<String> {
    let ours = host_platform();
    let theirs = match (std::env::consts::OS, host_arch()) {
        ("macos", a) => format!("mac-{a}"),
        ("windows", a) => format!("win-{a}"),
        (os, a) => format!("{os}-{a}"),
    };
    vec![ours, theirs]
}

/// Look for one of `names` under `third_party/<lib>/<platform>/` (up to 4 levels deep).
fn third_party_lib(lib: &str, names: &[&str]) -> Option<PathBuf> {
    let base = workspace_root().join("third_party").join(lib);
    platform_dirs()
        .into_iter()
        .find_map(|d| find_file(&base.join(d), names, 4))
}

fn find_file(dir: &Path, names: &[&str], depth: u32) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            subdirs.push(p);
        } else if names.iter().any(|n| e.file_name() == *n) {
            return Some(p);
        }
    }
    if depth == 0 {
        return None;
    }
    subdirs
        .into_iter()
        .find_map(|d| find_file(&d, names, depth - 1))
}

fn pdfium_script() -> Option<PathBuf> {
    let dir = workspace_root()
        .join("crates")
        .join("sd-docs")
        .join("scripts");
    let name = if cfg!(windows) {
        "fetch-pdfium.ps1"
    } else {
        "fetch-pdfium.sh"
    };
    let p = dir.join(name);
    p.is_file().then_some(p)
}

fn check_pdfium(os: Os) -> Item {
    const N: &str = "PDFium";
    if let Some(p) = third_party_lib("pdfium", &["libpdfium.dylib", "libpdfium.so", "pdfium.dll"]) {
        return Item::ok(N, Level::Optional, p.display().to_string());
    }
    let dir = format!("third_party/pdfium/{}/", host_platform());
    let script = pdfium_script();
    let mut hints = vec![match &script {
        Some(s) => format!("run {} (or `cargo xtask bootstrap --yes`)", s.display()),
        None => format!(
            "download the pdfium-binaries build for {} (github.com/bblanchon/pdfium-binaries, verify its SHA-256) and unpack it into {dir}",
            host_platform()
        ),
    }];
    if os == Os::Linux(Distro::Unknown) {
        hints.push("(Linux) the pdfium-binaries linux-x64 build targets glibc".to_owned());
    }
    hints.push("optional at build time: PDFium is loaded at run time; without it PDF/PPTX pages are drawn by the poppler CLI fallback (see «poppler» below), and without both they are unavailable".to_owned());
    Item::missing(
        N,
        Level::Optional,
        format!("no PDFium library in {dir}"),
        hints,
    )
    .with_fix(script.map(Fix::Script))
}

/// Fallback PDF renderer (ADR 0010): poppler's `pdfinfo` + `pdftoppm`, run as processes.
/// Never installed automatically — only reported, with the per-OS command.
fn check_poppler(os: Os) -> Item {
    const N: &str = "poppler";
    let (info, ppm) = if os == Os::Windows {
        ("pdfinfo.exe", "pdftoppm.exe")
    } else {
        ("pdfinfo", "pdftoppm")
    };
    if let Some(p) = third_party_lib("poppler", &[ppm]) {
        return Item::ok(N, Level::Optional, format!("third_party: {}", p.display()));
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if os != Os::Windows {
        dirs.extend(
            [
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/opt/local/bin",
                "/usr/bin",
            ]
            .iter()
            .map(PathBuf::from),
        );
    }
    let found = dirs
        .iter()
        .find(|d| crate::util::executable_in(d, info).is_some())
        .and_then(|d| crate::util::executable_in(d, ppm));
    match found {
        Some(p) => Item::ok(
            N,
            Level::Optional,
            format!(
                "{} (PDF fallback renderer when PDFium is absent)",
                p.display()
            ),
        ),
        None => Item::missing(
            N,
            Level::Optional,
            "pdfinfo/pdftoppm not found (alternative to PDFium for PDF/PPTX pages)",
            vec![hint("poppler", os)],
        ),
    }
}

fn check_libreoffice(os: Os) -> Item {
    const N: &str = "LibreOffice";
    let mut candidates: Vec<PathBuf> = ["soffice", "libreoffice"]
        .iter()
        .filter_map(|b| which(b))
        .collect();
    match os {
        Os::Macos => candidates.push(PathBuf::from(
            "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        )),
        Os::Windows => {
            for var in ["ProgramFiles", "ProgramFiles(x86)"] {
                if let Some(pf) = std::env::var_os(var) {
                    candidates.push(
                        PathBuf::from(pf)
                            .join("LibreOffice")
                            .join("program")
                            .join("soffice.exe"),
                    );
                }
            }
        }
        _ => {}
    }
    match candidates.into_iter().find(|p| p.is_file()) {
        // We deliberately do not run `soffice --version`: it can be slow or open a window.
        Some(p) => Item::ok(N, Level::Optional, p.display().to_string()),
        None => Item::missing(
            N,
            Level::Optional,
            "not found (PPTX import will be unavailable)",
            vec![hint("libreoffice", os)],
        ),
    }
}

fn check_cargo_tool(os: Os, name: &'static str, sub: &str) -> Item {
    if crate::util::cargo_subcommand_available(sub) {
        Item::ok(name, Level::Optional, format!("cargo {sub} available"))
    } else {
        Item::missing(
            name,
            Level::Optional,
            format!("cargo-{sub} not installed (`cargo xtask check` will skip it)"),
            vec![hint("cargo-tools", os)],
        )
    }
}

fn check_qmllint() -> Item {
    match qt::find_qmllint() {
        Some(p) => Item::ok("qmllint", Level::Optional, p.display().to_string()),
        None => Item::missing(
            "qmllint",
            Level::Optional,
            "not found (ships with Qt 6 Declarative tools)",
            vec!["install the Qt 6 declarative dev tools (see Qt 6 hint)".to_owned()],
        ),
    }
}

fn check_mdbook(os: Os) -> Item {
    match capture("mdbook", ["--version"]) {
        Some(v) => Item::ok("mdBook", Level::Optional, v),
        None => Item::missing(
            "mdBook",
            Level::Optional,
            "not installed (only needed to build docs/book)",
            vec![hint("mdbook", os)],
        ),
    }
}

fn collect(os: Os) -> Vec<Item> {
    vec![
        check_rust(os),
        check_cxx(os),
        check_tool(os, "CMake", "cmake", "cmake", "cmake"),
        check_tool(os, "Ninja", "ninja", "ninja", "ninja"),
        check_qt(os),
        check_mpv(os),
        check_pdfium(os),
        check_poppler(os),
        check_libreoffice(os),
        check_cargo_tool(os, "cargo-deny", "deny"),
        check_cargo_tool(os, "cargo-audit", "audit"),
        check_qmllint(),
        check_mdbook(os),
    ]
}

fn report(items: &[Item]) {
    for it in items {
        let tag = match (it.state, it.level) {
            (State::Ok, _) => "[ok]     ",
            (State::Warn, _) => "[warn]   ",
            (State::Missing, Level::Required) => "[MISSING]",
            (State::Missing, Level::Optional) => "[absent] ",
        };
        let opt = if it.level == Level::Optional {
            " (optional)"
        } else {
            ""
        };
        println!("  {tag} {:<15} {}{opt}", it.name, it.detail);
    }
    let todo: Vec<&Item> = items.iter().filter(|i| !i.hints.is_empty()).collect();
    if !todo.is_empty() {
        println!("\nWhat to do:");
        for it in todo {
            println!("  {}:", it.name);
            for h in &it.hints {
                println!("      {h}");
            }
        }
    }
}

fn apply_fixes(items: &[Item], os: Os) -> Result<()> {
    let formulas: Vec<&str> = items
        .iter()
        .filter(|i| i.state != State::Ok && i.level == Level::Required)
        .filter_map(|i| match &i.fix {
            Some(Fix::Brew(f)) => Some(*f),
            _ => None,
        })
        .collect();
    if !formulas.is_empty() {
        match brew() {
            Some(b) => {
                println!("\n--yes: installing with Homebrew: {}", formulas.join(" "));
                run(Command::new(b).arg("install").args(&formulas))?;
            }
            None => println!(
                "\n--yes: Homebrew not found; install it from https://brew.sh first, then: brew install {}",
                formulas.join(" ")
            ),
        }
    }
    for it in items.iter().filter(|i| i.state == State::Missing) {
        if let Some(Fix::Script(script)) = &it.fix {
            println!("\n--yes: fetching {} via {}", it.name, script.display());
            let mut cmd = if cfg!(windows) {
                let mut c = Command::new("powershell");
                c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                    .arg(script);
                c
            } else {
                let mut c = Command::new("bash");
                c.arg(script);
                c
            };
            run(cmd.current_dir(workspace_root()))?;
        }
    }
    if matches!(os, Os::Linux(_) | Os::Windows) {
        let manual: Vec<&str> = items
            .iter()
            .filter(|i| i.state == State::Missing && i.level == Level::Required && i.fix.is_none())
            .map(|i| i.name)
            .collect();
        if !manual.is_empty() {
            println!(
                "\n--yes: {} need(s) admin rights to install; run the commands above yourself.",
                manual.join(", ")
            );
        }
    }
    Ok(())
}

pub fn run_bootstrap(args: &[String]) -> Result<()> {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    let strict = args.iter().any(|a| a == "--strict");
    if let Some(bad) = args
        .iter()
        .find(|a| !matches!(a.as_str(), "--yes" | "-y" | "--strict"))
    {
        bail!("unknown bootstrap option `{bad}` (expected --yes, --strict)");
    }
    let os = detect_os();
    println!(
        "Orpheus bootstrap — host {} ({})\n",
        host_platform(),
        os_label(os)
    );
    let mut items = collect(os);
    report(&items);

    let fixable = items
        .iter()
        .any(|i| i.state != State::Ok && i.level == Level::Required && i.fix.is_some());
    if yes && fixable {
        apply_fixes(&items, os)?;
        println!("\nRe-checking…\n");
        items = collect(os);
        report(&items);
    } else if fixable {
        println!(
            "\nSome items can be installed automatically: re-run with `cargo xtask bootstrap --yes` (commands are shown before they run)."
        );
    }

    let missing: Vec<&str> = items
        .iter()
        .filter(|i| i.level == Level::Required && i.state == State::Missing)
        .map(|i| i.name)
        .collect();
    let warned: Vec<&str> = items
        .iter()
        .filter(|i| i.level == Level::Required && i.state == State::Warn)
        .map(|i| i.name)
        .collect();
    println!();
    if !missing.is_empty() {
        bail!("missing required prerequisites: {}", missing.join(", "));
    }
    if strict && !warned.is_empty() {
        bail!("--strict: warnings for: {}", warned.join(", "));
    }
    if warned.is_empty() {
        println!("bootstrap: all required prerequisites found.");
    } else {
        println!(
            "bootstrap: required prerequisites found, with warnings for: {}.",
            warned.join(", ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_distros() {
        assert_eq!(
            distro_from_os_release("ID=ubuntu\nID_LIKE=debian\n"),
            Distro::Debian
        );
        assert_eq!(distro_from_os_release("ID=\"fedora\"\n"), Distro::Fedora);
        assert_eq!(
            distro_from_os_release("ID=rocky\nID_LIKE=\"rhel centos fedora\"\n"),
            Distro::Fedora
        );
        assert_eq!(
            distro_from_os_release("ID=manjaro\nID_LIKE=arch\n"),
            Distro::Arch
        );
        assert_eq!(distro_from_os_release("ID=nixos\n"), Distro::Unknown);
    }

    #[test]
    fn every_component_has_a_hint_on_every_os() {
        let oses = [
            Os::Windows,
            Os::Macos,
            Os::Linux(Distro::Debian),
            Os::Linux(Distro::Fedora),
            Os::Linux(Distro::Arch),
        ];
        for os in oses {
            for c in [
                "rust",
                "cxx",
                "cmake",
                "ninja",
                "qt",
                "mpv",
                "libreoffice",
                "poppler",
            ] {
                assert!(!hint(c, os).is_empty());
                assert!(!hint(c, os).starts_with("see README"), "{c} on {os:?}");
            }
        }
    }
}

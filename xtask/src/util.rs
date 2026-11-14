//! Small, portable helpers: process execution, PATH lookup, workspace metadata.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// Root of the Cargo workspace (the parent of `xtask/`).
pub fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .map_or_else(|| manifest.to_path_buf(), Path::to_path_buf)
}

/// The `cargo` executable that launched us (falls back to `cargo` on PATH).
pub fn cargo() -> Command {
    let exe = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(exe);
    cmd.current_dir(workspace_root());
    // Avoid sandbox issues when cargo tries to read ~/.gitignore_global
    if std::env::var_os("GIT_CONFIG_GLOBAL").is_none() {
        cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
    }
    // cxx-qt finds Qt through QMAKE. On Apple Silicon prefer the native Homebrew Qt when the
    // user has not chosen one (an x86_64 Qt under /usr/local would fail to link).
    if std::env::var_os("QMAKE").is_none() {
        if let Some(q) = default_qmake() {
            cmd.env("QMAKE", q);
        }
    }
    cmd
}

/// Native Homebrew Qt 6 `qmake6` on macOS arm64, if installed.
pub fn default_qmake() -> Option<PathBuf> {
    if !(cfg!(target_os = "macos") && cfg!(target_arch = "aarch64")) {
        return None;
    }
    let p = PathBuf::from("/opt/homebrew/opt/qt/bin/qmake6");
    p.exists().then_some(p)
}

/// Human-readable rendering of a command line, for logs.
pub fn render(cmd: &Command) -> String {
    let mut s = cmd.get_program().to_string_lossy().into_owned();
    for a in cmd.get_args() {
        let a = a.to_string_lossy();
        if a.contains(' ') {
            s.push_str(&format!(" \"{a}\""));
        } else {
            s.push(' ');
            s.push_str(&a);
        }
    }
    s
}

/// Run a command, inheriting stdio. Fails if it cannot start or exits non-zero.
pub fn run(cmd: &mut Command) -> Result<()> {
    println!("$ {}", render(cmd));
    let status = cmd
        .status()
        .with_context(|| format!("failed to start `{}`", render(cmd)))?;
    if !status.success() {
        bail!("`{}` failed with {status}", render(cmd));
    }
    Ok(())
}

/// Run a command and capture trimmed stdout if it succeeds. `None` if it can't run or fails.
pub fn capture<I, S>(program: impl AsRef<OsStr>, args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// First line of a string (used for `--version` outputs).
pub fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("").trim()
}

/// Find an executable on PATH (handles `PATHEXT` on Windows).
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| executable_in(&dir, name))
}

/// `dir/name` if it is an executable file (tries Windows extensions too).
pub fn executable_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let candidate = dir.join(name);
    if candidate.is_file() {
        return Some(candidate);
    }
    if cfg!(windows) {
        let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_owned());
        for ext in exts.split(';').filter(|e| !e.is_empty()) {
            let c = dir.join(format!("{name}{}", ext.to_ascii_lowercase()));
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

/// Is `cargo <sub>` available (e.g. `cargo deny`)? Checks for the `cargo-<sub>` binary.
pub fn cargo_subcommand_available(sub: &str) -> bool {
    let bin = format!("cargo-{sub}");
    if which(&bin).is_some() {
        return true;
    }
    // rustup-less setups may keep cargo binaries in ~/.cargo/bin without it being on PATH.
    home_dir().is_some_and(|h| executable_in(&h.join(".cargo").join("bin"), &bin).is_some())
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// `cargo metadata --format-version 1 --no-deps` as JSON.
pub fn metadata() -> Result<Value> {
    let out = cargo()
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .stderr(Stdio::inherit())
        .output()
        .context("failed to run `cargo metadata`")?;
    if !out.status.success() {
        bail!("`cargo metadata` failed with {}", out.status);
    }
    serde_json::from_slice(&out.stdout).context("`cargo metadata` returned invalid JSON")
}

/// Look up a workspace package by name in metadata.
pub fn package<'a>(meta: &'a Value, name: &str) -> Option<&'a Value> {
    meta["packages"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
}

/// Names of targets of a given kind (`bin`, `example`, …) of a package.
pub fn target_names(pkg: &Value, kind: &str) -> Vec<String> {
    pkg["targets"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .filter(|t| {
                    t["kind"]
                        .as_array()
                        .is_some_and(|k| k.iter().any(|x| x == kind))
                })
                .filter_map(|t| t["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Normalised host OS name used in paths and artifact names.
pub fn host_os() -> &'static str {
    // Rust already uses the names we want: `macos`, `windows`, `linux`.
    std::env::consts::OS
}

/// Normalised host architecture (`x64`, `arm64`, …).
pub fn host_arch() -> &'static str {
    arch_label(std::env::consts::ARCH)
}

pub fn arch_label(rust_arch: &str) -> &'static str {
    match rust_arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        "arm" => "arm",
        _ => "unknown",
    }
}

/// `<os>-<arch>`, e.g. `macos-arm64`, `windows-x64`.
pub fn host_platform() -> String {
    format!("{}-{}", host_os(), host_arch())
}

/// CPU architectures of an executable, read from its Mach-O or ELF header (std only).
/// Returns labels like `x64` / `arm64`; empty if the format is not recognised (e.g. PE).
pub fn binary_archs(path: &Path) -> Vec<&'static str> {
    use std::io::Read;
    let mut buf = [0u8; 4096];
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(n) = f.read(&mut buf) else {
        return Vec::new();
    };
    parse_binary_archs(&buf[..n])
}

fn macho_cpu(cputype: u32) -> &'static str {
    match cputype {
        0x0100_0007 => "x64",
        0x0100_000c => "arm64",
        7 => "x86",
        _ => "unknown",
    }
}

pub fn parse_binary_archs(b: &[u8]) -> Vec<&'static str> {
    let u32_le = |o: usize| {
        b.get(o..o + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let u32_be = |o: usize| {
        b.get(o..o + 4)
            .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    };
    match (u32_le(0), u32_be(0)) {
        // Thin 64/32-bit Mach-O, little-endian.
        (Some(0xfeed_facf | 0xfeed_face), _) => u32_le(4).map(macho_cpu).into_iter().collect(),
        // Universal ("fat") Mach-O, big-endian header.
        (_, Some(0xcafe_babe)) => {
            let n = u32_be(4).unwrap_or(0).min(16) as usize;
            (0..n)
                .filter_map(|i| u32_be(8 + i * 20).map(macho_cpu))
                .collect()
        }
        // ELF: e_machine at offset 18 (assume little-endian, which covers x86_64/aarch64).
        _ if b.starts_with(b"\x7fELF") => {
            match b.get(18..20).map(|s| u16::from_le_bytes([s[0], s[1]])) {
                Some(0x3e) => vec!["x64"],
                Some(0xb7) => vec!["arm64"],
                Some(0x03) => vec!["x86"],
                _ => vec!["unknown"],
            }
        }
        _ => Vec::new(),
    }
}

/// Parse `major.minor[.patch]` from the start of a version string.
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let core: String = s
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    let major = it.next()??;
    let minor = it.next().flatten().unwrap_or(0);
    let patch = it.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("6.11.2"), Some((6, 11, 2)));
        assert_eq!(parse_version("1.98"), Some((1, 98, 0)));
        assert_eq!(parse_version("3.28.1-rc1"), Some((3, 28, 1)));
        assert_eq!(parse_version("abc"), None);
    }

    #[test]
    fn detects_macho_and_elf_archs() {
        let mut arm = vec![0xcf, 0xfa, 0xed, 0xfe];
        arm.extend_from_slice(&0x0100_000cu32.to_le_bytes());
        assert_eq!(parse_binary_archs(&arm), vec!["arm64"]);

        let mut x64 = vec![0xcf, 0xfa, 0xed, 0xfe];
        x64.extend_from_slice(&0x0100_0007u32.to_le_bytes());
        assert_eq!(parse_binary_archs(&x64), vec!["x64"]);

        let mut fat = 0xcafe_babeu32.to_be_bytes().to_vec();
        fat.extend_from_slice(&2u32.to_be_bytes());
        for cpu in [0x0100_0007u32, 0x0100_000c] {
            fat.extend_from_slice(&cpu.to_be_bytes());
            fat.extend_from_slice(&[0u8; 16]);
        }
        assert_eq!(parse_binary_archs(&fat), vec!["x64", "arm64"]);

        let mut elf = b"\x7fELF".to_vec();
        elf.resize(18, 0);
        elf.extend_from_slice(&0x3eu16.to_le_bytes());
        assert_eq!(parse_binary_archs(&elf), vec!["x64"]);

        assert!(parse_binary_archs(b"MZ\x90\x00").is_empty());
    }
}

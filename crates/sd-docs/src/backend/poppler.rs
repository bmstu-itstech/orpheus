//! Fallback PDF rasterizer: poppler's command-line tools as **external processes** — the same
//! pattern as `sd-video`'s ffmpeg CLI decoder (ADR 0010). Used when PDFium cannot be loaded.
//!
//! * `pdfinfo -f 1 -l <max>` → page count, page sizes (crop box, points) and `/Rotate`;
//! * `pdftoppm -f N -l N -cropbox -scale-to-x W -scale-to-y H` → one binary PPM (P6) on
//!   **stdout**, parsed in memory (no temporary files).
//!
//! Tool search order (first folder that has both `pdfinfo` and `pdftoppm` and answers `-v`):
//! 1. the configured folder/file (settings `poppler_path`) — then the *only* candidate;
//! 2. `ORPHEUS_POPPLER` (folder, or the path of one of the tools);
//! 3. next to the executable (`<exe dir>`, `<exe dir>/poppler/bin`, `…/poppler/Library/bin`);
//! 4. `third_party/poppler/<platform>/{bin,Library/bin}` and `third_party/poppler/…` in the
//!    source tree (developer builds, e.g. an unpacked conda-forge package on Windows);
//! 5. `PATH`;
//! 6. well-known folders (`/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`, scoop/conda…).
//!
//! Security (DOC-40/41): poppler's tools never run document JavaScript and never follow links
//! or launch actions — they only rasterise. Every run has a deadline (the process is killed
//! when it passes), stdout/stderr are size-capped, and failures are typed errors.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sd_core::engines::RgbaImage;

use super::{BackendDocument, PdfBackend};
use crate::error::DocsError;
use crate::platform;

/// Environment variable overriding the poppler location (folder or tool path).
pub const POPPLER_ENV: &str = "ORPHEUS_POPPLER";
/// `pdfinfo` deadline (it walks every page of large documents).
const INFO_TIMEOUT: Duration = Duration::from_secs(30);
/// `pdftoppm -v` deadline.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);
/// Diagnostics kept from stderr.
const STDERR_MAX: u64 = 16 * 1024;
/// `pdfinfo` output cap (≈ 60 bytes per page; 10 000 pages ≈ 0.6 MB).
const INFO_MAX: u64 = 16 * 1024 * 1024;
/// `-l` for `pdfinfo`: poppler clamps it to the page count.
const ALL_PAGES: &str = "2147483647";

/// A located, runnable pair of poppler tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopplerTools {
    pub pdfinfo: PathBuf,
    pub pdftoppm: PathBuf,
    /// e.g. `26.09.0` (from `pdftoppm -v`).
    pub version: String,
}

impl PopplerTools {
    /// Folder the tools were found in.
    pub fn dir(&self) -> &Path {
        self.pdftoppm.parent().unwrap_or(Path::new(""))
    }
}

fn pair_in(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let info = dir.join(platform::exe_name("pdfinfo"));
    let ppm = dir.join(platform::exe_name("pdftoppm"));
    (info.is_file() && ppm.is_file()).then_some((info, ppm))
}

fn as_dir(p: &Path) -> PathBuf {
    if p.is_file() {
        p.parent().map(Path::to_owned).unwrap_or_default()
    } else {
        p.to_owned()
    }
}

fn push_unique(v: &mut Vec<PathBuf>, p: PathBuf) {
    if !v.contains(&p) {
        v.push(p);
    }
}

/// Candidate folders in search order (see the module docs). An explicit override is the only
/// candidate (a wrong override is reported instead of silently using another install).
pub fn candidate_dirs(override_path: Option<&Path>) -> Vec<PathBuf> {
    if let Some(p) = override_path {
        return vec![as_dir(p)];
    }
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os(POPPLER_ENV) {
        push_unique(&mut v, as_dir(Path::new(&p)));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_owned))
    {
        push_unique(&mut v, exe_dir.clone());
        push_unique(&mut v, exe_dir.join("poppler").join("bin"));
        push_unique(&mut v, exe_dir.join("poppler").join("Library").join("bin"));
    }
    let tp = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/poppler");
    let mut roots = Vec::new();
    if let Some(plat) = platform::pdfium_platform_dir() {
        roots.push(tp.join(plat));
    }
    roots.push(tp);
    for r in roots {
        push_unique(&mut v, r.join("bin"));
        push_unique(&mut v, r.join("Library").join("bin"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path) {
            push_unique(&mut v, d);
        }
    }
    for d in platform::tool_dirs() {
        push_unique(&mut v, d);
    }
    v
}

/// The first folder in `dirs` with a working `pdfinfo` + `pdftoppm` pair.
pub fn locate_in(dirs: &[PathBuf]) -> Result<PopplerTools, DocsError> {
    for d in dirs {
        let Some((pdfinfo, pdftoppm)) = pair_in(d) else {
            continue;
        };
        match query_version(&pdftoppm) {
            Ok(version) => {
                return Ok(PopplerTools {
                    pdfinfo,
                    pdftoppm,
                    version,
                });
            }
            Err(e) => tracing::warn!(dir = %d.display(), error = %e, "poppler tools do not run"),
        }
    }
    Err(DocsError::PopplerNotFound {
        searched: dirs.to_vec(),
    })
}

/// Locate poppler (`override_path` = settings value).
pub fn locate(override_path: Option<&Path>) -> Result<PopplerTools, DocsError> {
    locate_in(&candidate_dirs(override_path))
}

fn query_version(pdftoppm: &Path) -> Result<String, DocsError> {
    let mut cmd = Command::new(pdftoppm);
    cmd.arg("-v");
    let out = run_capture(cmd, VERSION_TIMEOUT, 64 * 1024)?;
    // Printed on stderr; older builds exit non-zero for `-v`, so only the text counts.
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), out.stderr);
    parse_version(&text).ok_or_else(|| {
        DocsError::Internal(format!(
            "unrecognised `pdftoppm -v` output: {:?}",
            text.trim()
        ))
    })
}

/// `"pdftoppm version 26.09.0\nCopyright …"` → `"26.09.0"`.
pub fn parse_version(text: &str) -> Option<String> {
    let mut it = text.split_whitespace();
    while let Some(tok) = it.next() {
        if tok.eq_ignore_ascii_case("version") {
            let v = it.next()?;
            if v.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return Some(v.to_owned());
            }
        }
    }
    None
}

// ───────────────────────────── processes ─────────────────────────────

#[derive(Debug)]
struct Captured {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: String,
}

impl Captured {
    /// Last non-empty stderr line (poppler prints one message per line).
    fn error_line(&self) -> String {
        self.stderr
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .to_owned()
    }
}

/// Run `cmd`, collecting stdout in memory (at most `max_stdout` bytes) until it exits or the
/// deadline passes (then the process is killed). Never blocks longer than `timeout`.
fn run_capture(
    mut cmd: Command,
    timeout: Duration,
    max_stdout: u64,
) -> Result<Captured, DocsError> {
    // Numbers in `pdfinfo` output must not depend on the operator's locale (`595,28`).
    cmd.env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    platform::configure_child(&mut cmd);
    let program = PathBuf::from(cmd.get_program());
    let mut child = cmd
        .spawn()
        .map_err(|e| DocsError::Io(format!("cannot run {}: {e}", program.display())))?;
    let deadline = Instant::now() + timeout;
    let (Some(mut out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else {
        platform::kill_tree(&mut child);
        return Err(DocsError::Internal("child pipes missing".into()));
    };
    let (tx, rx) = crossbeam_channel::bounded(1);
    let out_reader = std::thread::Builder::new()
        .name("poppler-out".into())
        .spawn(move || {
            let mut buf = Vec::new();
            let r = (&mut out).take(max_stdout + 1).read_to_end(&mut buf);
            let _ = tx.send(r.map(|_| buf));
        });
    let err_reader = std::thread::Builder::new()
        .name("poppler-err".into())
        .spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut err).take(STDERR_MAX).read_to_end(&mut buf);
            let _ = std::io::copy(&mut err, &mut std::io::sink());
            String::from_utf8_lossy(&buf).into_owned()
        });
    let (Ok(out_reader), Ok(err_reader)) = (out_reader, err_reader) else {
        platform::kill_tree(&mut child);
        return Err(DocsError::Internal("cannot start a reader thread".into()));
    };
    let stdout = match rx.recv_deadline(deadline) {
        Ok(Ok(b)) if b.len() as u64 <= max_stdout => b,
        Ok(Ok(_)) => {
            platform::kill_tree(&mut child);
            return Err(DocsError::Limit(format!(
                "{} produced more than {max_stdout} bytes",
                program.display()
            )));
        }
        Ok(Err(e)) => {
            platform::kill_tree(&mut child);
            return Err(DocsError::Io(e.to_string()));
        }
        Err(_) => {
            platform::kill_tree(&mut child);
            let _ = out_reader.join();
            let _ = err_reader.join();
            return Err(DocsError::RenderTimeout(timeout));
        }
    };
    let _ = out_reader.join();
    // stdout is closed: the process is exiting.
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if Instant::now() >= deadline {
            platform::kill_tree(&mut child);
            return Err(DocsError::RenderTimeout(timeout));
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let stderr = err_reader.join().unwrap_or_default();
    Ok(Captured {
        status,
        stdout,
        stderr,
    })
}

/// Map a failed `pdfinfo` / `pdftoppm` run to a typed error.
fn failure(tool: &str, c: &Captured) -> DocsError {
    let line = c.error_line();
    if line.to_ascii_lowercase().contains("password") {
        return DocsError::Unsupported("password-protected PDF".into());
    }
    let msg = if line.is_empty() {
        format!("{tool} failed ({})", c.status)
    } else {
        format!("{tool}: {line}")
    };
    DocsError::Corrupt(msg)
}

// ───────────────────────────── pdfinfo ─────────────────────────────

/// One page as `pdfinfo` reports it: crop box in points (unrotated) and `/Rotate`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PageGeom {
    pub w: f32,
    pub h: f32,
    /// 0, 90, 180 or 270.
    pub rot: u32,
}

impl PageGeom {
    fn quarter_turn(self) -> bool {
        self.rot % 180 == 90
    }

    /// Size after page rotation (what the engine fits into the screen).
    pub fn rotated(self) -> (f32, f32) {
        if self.quarter_turn() {
            (self.h, self.w)
        } else {
            (self.w, self.h)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PdfInfo {
    pub pages: u32,
    pub geoms: Vec<PageGeom>,
}

pub(crate) fn info_args(pdf: &Path) -> Vec<OsString> {
    vec![
        "-f".into(),
        "1".into(),
        "-l".into(),
        ALL_PAGES.into(),
        pdf.as_os_str().to_owned(),
    ]
}

fn num(s: &str) -> Option<f32> {
    s.replace(',', ".")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

/// Parse `pdfinfo -f 1 -l N` output (`Pages:`, `Page    1 size: 960 x 540 pts`, `Page    1 rot:  90`).
pub(crate) fn parse_pdfinfo(text: &str) -> Result<PdfInfo, DocsError> {
    let mut pages = None;
    let mut sizes: Vec<Option<(f32, f32)>> = Vec::new();
    let mut rots: Vec<u32> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Pages:") {
            pages = rest.trim().parse::<u32>().ok();
            continue;
        }
        let Some(rest) = line.strip_prefix("Page ") else {
            continue;
        };
        let t: Vec<&str> = rest.split_whitespace().collect();
        let Some(idx) = t.first().and_then(|n| n.parse::<usize>().ok()) else {
            continue; // "Page size:" (no -f/-l) and similar
        };
        if idx == 0 || idx > 1_000_000 {
            continue;
        }
        let i = idx - 1;
        match t.get(1).copied() {
            Some("size:") => {
                if let (Some(w), Some("x"), Some(h)) = (
                    t.get(2).and_then(|s| num(s)),
                    t.get(3).copied(),
                    t.get(4).and_then(|s| num(s)),
                ) {
                    if sizes.len() <= i {
                        sizes.resize(i + 1, None);
                    }
                    sizes[i] = Some((w, h));
                }
            }
            Some("rot:") => {
                if let Some(r) = t.get(2).and_then(|s| s.parse::<i64>().ok()) {
                    if rots.len() <= i {
                        rots.resize(i + 1, 0);
                    }
                    rots[i] = r.rem_euclid(360) as u32 / 90 * 90;
                }
            }
            _ => {}
        }
    }
    let pages = pages.ok_or_else(|| DocsError::Corrupt("pdfinfo reported no page count".into()))?;
    let mut geoms = Vec::with_capacity(pages as usize);
    for i in 0..pages as usize {
        let (w, h) = sizes.get(i).copied().flatten().ok_or_else(|| {
            DocsError::Corrupt(format!("pdfinfo reported no size for page {}", i + 1))
        })?;
        geoms.push(PageGeom {
            w,
            h,
            rot: rots.get(i).copied().unwrap_or(0),
        });
    }
    Ok(PdfInfo { pages, geoms })
}

// ───────────────────────────── pdftoppm ─────────────────────────────

/// Arguments to render 0-based page `index` into `width × height` pixels (after rotation).
/// `-scale-to-*` apply to the unrotated page, so they are swapped for 90°/270° pages.
pub(crate) fn render_args(
    pdf: &Path,
    index: u32,
    geom: PageGeom,
    width: u32,
    height: u32,
) -> Vec<OsString> {
    let (sx, sy) = if geom.quarter_turn() {
        (height, width)
    } else {
        (width, height)
    };
    let n = (index + 1).to_string();
    vec![
        "-f".into(),
        n.clone().into(),
        "-l".into(),
        n.into(),
        "-cropbox".into(),
        "-scale-to-x".into(),
        sx.to_string().into(),
        "-scale-to-y".into(),
        sy.to_string().into(),
        pdf.as_os_str().to_owned(),
    ]
}

/// Parse a binary PPM (`P6`, maxval 255): `(width, height, rgb bytes)`.
pub(crate) fn parse_ppm(data: &[u8]) -> Result<(u32, u32, &[u8]), DocsError> {
    let bad = |m: &str| DocsError::Corrupt(format!("renderer output: {m}"));
    if data.len() < 2 || &data[..2] != b"P6" {
        return Err(bad("not a binary PPM"));
    }
    let mut pos = 2;
    let mut fields = [0u32; 3];
    for f in &mut fields {
        // whitespace and comments
        loop {
            match data.get(pos) {
                Some(c) if c.is_ascii_whitespace() => pos += 1,
                Some(b'#') => {
                    while data.get(pos).is_some_and(|&c| c != b'\n') {
                        pos += 1;
                    }
                }
                Some(_) => break,
                None => return Err(bad("truncated header")),
            }
        }
        let start = pos;
        while data.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        *f = std::str::from_utf8(&data[start..pos])
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| bad("bad header number"))?;
    }
    // exactly one whitespace byte separates the header from the raster
    if !data.get(pos).is_some_and(u8::is_ascii_whitespace) {
        return Err(bad("bad header terminator"));
    }
    pos += 1;
    let [w, h, maxval] = fields;
    if maxval != 255 {
        return Err(bad("unsupported maxval"));
    }
    if w == 0 || h == 0 {
        return Err(bad("empty image"));
    }
    let len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| bad("image too large"))?;
    let end = pos.checked_add(len).ok_or_else(|| bad("image too large"))?;
    if data.len() < end {
        return Err(bad("truncated raster"));
    }
    Ok((w, h, &data[pos..end]))
}

/// RGB → RGBA8 at exactly `out_w × out_h` (nearest neighbour when poppler rounded the size).
pub(crate) fn to_rgba(w: u32, h: u32, rgb: &[u8], out_w: u32, out_h: u32) -> RgbaImage {
    let (w, h, ow, oh) = (w as usize, h as usize, out_w as usize, out_h as usize);
    if (w, h) == (ow, oh) {
        let mut px = vec![255u8; ow * oh * 4];
        for (d, s) in px.chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
            d[..3].copy_from_slice(s);
        }
        return RgbaImage {
            width: out_w,
            height: out_h,
            pixels: Arc::from(px),
        };
    }
    let mut px = Vec::with_capacity(ow * oh * 4);
    {
        for y in 0..oh {
            let sy = (y * h / oh.max(1)).min(h - 1);
            for x in 0..ow {
                let sx = (x * w / ow.max(1)).min(w - 1);
                let i = (sy * w + sx) * 3;
                px.extend_from_slice(&[rgb[i], rgb[i + 1], rgb[i + 2], 255]);
            }
        }
    }
    RgbaImage {
        width: out_w,
        height: out_h,
        pixels: Arc::from(px),
    }
}

// ───────────────────────────── backend ─────────────────────────────

/// [`PdfBackend`] over poppler's CLI tools. Cheap to construct; the tools are located on first
/// use (and again later if they were missing, so installing poppler needs no restart).
#[derive(Debug)]
pub struct PopplerBackend {
    override_path: Option<PathBuf>,
    render_timeout: Duration,
    tools: Mutex<Option<PopplerTools>>,
}

impl PopplerBackend {
    /// `override_path` = settings value; `render_timeout` bounds every `pdftoppm` run.
    pub fn new(override_path: Option<PathBuf>, render_timeout: Duration) -> Self {
        Self {
            override_path,
            render_timeout,
            tools: Mutex::new(None),
        }
    }

    /// The located tools (cached after the first success).
    pub fn tools(&self) -> Result<PopplerTools, DocsError> {
        let mut g = self.tools.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(t) = g.as_ref() {
            return Ok(t.clone());
        }
        let t = locate(self.override_path.as_deref())?;
        tracing::info!(dir = %t.dir().display(), version = %t.version, "poppler tools found");
        *g = Some(t.clone());
        Ok(t)
    }
}

impl PdfBackend for PopplerBackend {
    fn open(&self, path: &Path) -> Result<Box<dyn BackendDocument>, DocsError> {
        let tools = self.tools()?;
        if !path.is_file() {
            return Err(DocsError::NotFound(path.to_owned()));
        }
        // Absolute, so a file name starting with '-' is never taken for an option.
        let pdf = std::path::absolute(path)?;
        let mut cmd = Command::new(&tools.pdfinfo);
        cmd.args(info_args(&pdf));
        let out = run_capture(cmd, INFO_TIMEOUT, INFO_MAX)?;
        if !out.status.success() {
            return Err(failure("pdfinfo", &out));
        }
        let info = parse_pdfinfo(&String::from_utf8_lossy(&out.stdout))?;
        Ok(Box::new(PopplerDocument {
            pdftoppm: tools.pdftoppm,
            pdf,
            info,
            timeout: self.render_timeout,
        }))
    }
}

#[derive(Debug)]
struct PopplerDocument {
    pdftoppm: PathBuf,
    pdf: PathBuf,
    info: PdfInfo,
    timeout: Duration,
}

impl PopplerDocument {
    fn geom(&self, index: u32) -> Result<PageGeom, DocsError> {
        self.info
            .geoms
            .get(index as usize)
            .copied()
            .ok_or_else(|| DocsError::Limit("page index out of bounds".into()))
    }
}

impl BackendDocument for PopplerDocument {
    fn page_count(&self) -> u32 {
        self.info.pages
    }

    fn page_size(&self, index: u32) -> Result<(f32, f32), DocsError> {
        Ok(self.geom(index)?.rotated())
    }

    fn render(&self, index: u32, width: u32, height: u32) -> Result<RgbaImage, DocsError> {
        if width == 0 || height == 0 {
            return Err(DocsError::Limit("empty render size".into()));
        }
        let geom = self.geom(index)?;
        let mut cmd = Command::new(&self.pdftoppm);
        cmd.args(render_args(&self.pdf, index, geom, width, height));
        // poppler may round the size by a pixel; allow a margin, never unbounded output.
        let max = (u64::from(width) + 8) * (u64::from(height) + 8) * 3 + 256;
        let out = run_capture(cmd, self.timeout, max)?;
        if !out.status.success() {
            return Err(failure("pdftoppm", &out));
        }
        let (w, h, rgb) = parse_ppm(&out.stdout)?;
        Ok(to_rgba(w, h, rgb, width, height))
    }
}

#[cfg(test)]
#[path = "poppler_tests.rs"]
pub(crate) mod tests;

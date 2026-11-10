# sd-docs — document engine (§13)

## Responsibility

Implements `sd_core::engines::DocumentEngine` for PDF and presentations:

```
PDF  ──────────────────────────────────────┐
PPTX ─► LibreOffice headless ─► PDF (cache, DOC-05) ─► PDFium | poppler CLI ─► RGBA pages (LRU, DOC-10)
  └──► speaker notes (ZIP + XML, DOC-21) ──────────────────────► DocInfo.notes
```

It also provides the engine-independent `DocumentNavigator` (DOC-12/14/16) and
`ClickDebouncer` (DOC-32), which the Show Runner / presenter use.

| ID | Where |
|---|---|
| DOC-01 | `engine.rs::kind_of` — PDF, PPTX/PPSX/PPTM; PPT/PPS/ODP go through the same pipeline (no notes) |
| DOC-02 | `libreoffice::locate` / `candidate_paths`, `platform/*` standard paths, `soffice --version` check |
| DOC-03 | `DocsError::LibreOfficeNotFound` + `hint()` (install link + "import a pre-exported PDF") |
| DOC-04 | `LibreOfficeConverter` (dedicated profile, macros off, timeout, cancel = kill tree, progress); conversion worker = queue of one |
| DOC-05 | `convcache.rs` — key = SHA-256(file) + converter version + `HANDLER_VERSION`; hash memo makes re-open instant |
| DOC-07 | `PPTX_LIMITATIONS_WARNING` in `DocInfo.warnings` |
| DOC-10/11 | `fit.rs`, `cache.rs`, render worker (±3 prefetch, low-priority queue), lazy page loading |
| DOC-12/14/16 | `navigator.rs` |
| DOC-17 | each `AssetId` has its own state / cache keys |
| DOC-21/22 | `notes.rs` (PPTX notes; `<name>.notes.md` next to a PDF) |
| DOC-32 | `navigator::ClickDebouncer` |
| DOC-01 (renderer) | `backend/auto.rs` — PDFium, else poppler CLI (`backend/poppler.rs`), else `NoPdfRenderer` (ADR 0010) |
| DOC-40/41, SEC-01 | render-only PDFium / poppler CLI (separate process, deadline, capped output); size / page / pixel limits, render timeout, typed errors, panics contained |

## Public API

```rust
let mut engine = sd_docs::DocsEngine::new(sd_docs::DocsConfig::new(cache_dir))?;
// as Box<dyn sd_core::engines::DocumentEngine> for the runner
engine.open(&asset, path)?;        // PDF → Ok(None) then DocEvent::Opened via poll()
                                    // PPTX → Ok(Some(info)) on cache hit, else Progress…/Opened|Failed
engine.render_page(&asset, page, w, h)?; // blocks only on a cache miss (≤ render_timeout)
engine.prefetch(&asset, &[..], w, h);
engine.poll();
engine.close(&asset);               // also cancels a running conversion
engine.converter_status();          // None while detecting; Some(Err(LibreOfficeNotFound)) → DOC-03 wizard
```

* `DocsConfig` — cache dir, optional PDFium / poppler / `soffice` paths, limits, timeouts, cache budget,
  prefetch radius.
* `DocsEngine::with_parts(config, Arc<dyn PdfBackend>, Arc<dyn PresentationConverter>)` —
  injection point for tests and a future sandboxed backend (DOC-42).
* `DocumentNavigator` — `next/prev/first/last/goto/black/white`, returns `NavOutcome`
  (`Changed`, `NoChange`, `Stopped`, `Held`, `Looped`, `ContinueToNextCue`); state is
  `NavigatorState` (serde) for Chase / crash recovery. While blanked, `next/prev` only unblank.
* `notes::{pptx_notes, parse_notes_md, load_notes_md}`, `fit::fit_inside`,
  `libreoffice::{locate, parse_version, path_to_file_url, conversion_args}`.

Errors: `DocsError` (typed, with `hint()`); converted to `EngineError` at the trait boundary,
asynchronous failures arrive as `DocEvent::Failed { error, hint }`. Strings are English; the UI
translates them.

## What must NOT be here

* UI (presenter window, thumbnails grid, QML) — `sd-ui`.
* Deciding *which* document/page is shown or reacting to cues — `sd-engine` (it owns a
  `DocumentNavigator` per document and calls this engine).
* Compositing onto screens / transitions (DOC-13) — `sd-video` receives `RgbaImage` rasters.
* Project-format changes, file watching (DOC-08, P1), dependencies on other engine crates.

## PDFium

Loaded **dynamically at runtime** via `pdfium-render` (features `pdfium_latest`, `thread_safe`;
no `static`, no `image`). Nothing is linked at build time; if the library is missing, PDF
documents fall back to the poppler CLI (below); with neither, they fail with
`DocsError::NoPdfRenderer` and the rest of the app works.

Search order (`backend/pdfium.rs`):

1. `DocsConfig::pdfium_library` (file, or directory containing it);
2. `ORPHEUS_PDFIUM_LIB` environment variable;
3. next to the executable (+ `../Frameworks`, `../lib` on macOS, `../lib`, `lib` on Linux, `bin` on Windows);
4. `third_party/pdfium/<platform>/{lib,bin}` in the source tree (developer builds);
5. the system library path.

Developers: `PDFIUM_SHA256=<hex> crates/sd-docs/scripts/fetch-pdfium.sh` downloads the
matching `bblanchon/pdfium-binaries` release (`chromium/8125` for pdfium-render 0.9.5) into
`third_party/pdfium/<platform>/` and verifies the archive's SHA-256. The hash in the script is a
placeholder the maintainer must fill in. Tests that need PDFium print a `NOTE:` and skip when it
is absent.

Security (DOC-40): render-only use. `pdfium-render` initialises the form environment with no
JavaScript platform and no action callbacks, and the prebuilt binaries are built without V8/XFA,
so document JavaScript never runs and links/launch/submit actions are never followed. PDFium
runs in-process; a native crash inside PDFium cannot be caught (DOC-42, P2: separate process).

## poppler CLI fallback (ADR 0010)

`DocsEngine::new` uses `backend::auto::AutoBackend`: **PDFium if it loads, else poppler's
command-line tools, else `DocsError::NoPdfRenderer`** (hint with per-OS install commands). The
choice is made on first open and kept once it succeeds; while nothing is available every open
probes again (installing poppler needs no restart). `sd_docs::detect_pdf_renderer(&config)`
reports the active renderer (`RendererInfo { kind, detail }`) — used by the pre-show check
(PRE-04 row, sd-app), About and logs.

`backend::poppler::PopplerBackend` (no new crates, external processes like ffmpeg/LibreOffice):

* open: `pdfinfo -f 1 -l 2147483647 <abs.pdf>` → page count, crop-box sizes, `/Rotate`
  (`LC_ALL=C`, 30 s deadline, output ≤ 16 MB; password → `Unsupported`, other failures →
  `Corrupt`);
* render: `pdftoppm -f N -l N -cropbox -scale-to-x W -scale-to-y H <abs.pdf>` → binary PPM on
  stdout, parsed in memory (no temp files); `-scale-to-*` swapped for 90°/270° pages; output
  forced to exactly W×H; deadline = `render_timeout`, process killed after it; stdout capped.
* search order: `DocsConfig::poppler_path` (settings `poppler_path`; exclusive), `ORPHEUS_POPPLER`,
  next to the executable (`.`, `poppler/bin`, `poppler/Library/bin`),
  `third_party/poppler/[<platform>/]{bin,Library/bin}`, `PATH`, then `/opt/homebrew/bin`,
  `/usr/local/bin`, `/opt/local/bin`, `/usr/bin` (Linux: + Linuxbrew; Windows: scoop/conda/choco
  folders). Both `pdfinfo` and `pdftoppm` must be in the same folder and `pdftoppm -v` must run.

Install: macOS `brew install poppler`; Debian/Ubuntu `sudo apt install poppler-utils`; Fedora
`sudo dnf install poppler-utils`; Windows `conda install -c conda-forge poppler` /
`choco install poppler` / `scoop install poppler`. Never installed automatically or bundled
(GPL, separate process).

Measured (Apple Silicon, poppler 26.09.0, release): 1080p page 28 ms (simple) / 65 ms (LibreOffice
slide with text), `pdfinfo` open 20–40 ms; with ±3 prefetch the next slide is a cache hit (µs).
Tests: `cargo test --release -p sd-docs real -- --nocapture` (skip with a `NOTE:` without poppler).

## LibreOffice

Optional external dependency (MPL-2.0), never bundled. Needs LibreOffice ≥ 6 (checked with
`soffice --version`). Looked up at: the configured path (exclusive if set); macOS
`/Applications/LibreOffice.app/Contents/MacOS/soffice` (and `~/Applications`); Windows
`%ProgramFiles%\LibreOffice\program\soffice.exe` (+ x86); Linux `/usr/bin/soffice`,
`/usr/lib*/libreoffice/program/soffice`, `/opt/libreoffice*/program/soffice`, snap; then
`soffice`/`libreoffice` on `PATH`.

Conversion: `soffice -env:UserInstallation=<file URL of <cache>/lo-profile> --headless
--invisible --nologo --nodefault --nolockcheck --norestore --nofirststartwizard --convert-to pdf
--outdir <tmp> <copy of the file>`. The dedicated profile is seeded with macro execution disabled
(`MacroSecurityLevel=3`, `DisableMacrosExecution=true`). Default timeout 120 s; on timeout or
cancel the whole process tree is killed (process group on Unix, `taskkill /T` on Windows).
Hidden slides are not exported by LibreOffice, so their notes are skipped. One conversion at a
time per engine; two app instances sharing one cache directory are not supported.

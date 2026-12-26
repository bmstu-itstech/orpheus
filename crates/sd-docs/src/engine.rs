//! [`DocsEngine`]: the `DocumentEngine` implementation.
//!
//! Threads:
//! * **render worker** — owns every opened backend document; serves synchronous renders
//!   (high-priority queue) before prefetches (low-priority, bounded queue); opens PDFs and
//!   computes their [`DocInfo`];
//! * **conversion worker** — one presentation conversion at a time (DOC-04 queue): hash,
//!   DOC-05 cache lookup, LibreOffice, notes, cache store;
//! * **detector** — runs `soffice --version` once at start-up, so `open()` can answer cached
//!   presentations instantly without blocking.
//!
//! All public methods are non-blocking except [`DocumentEngine::render_page`], which may wait
//! (bounded by `render_timeout`) on a cache miss. Results arrive through `poll()`.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::SystemTime;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, TrySendError};
use sd_core::engines::{DocEvent, DocInfo, DocumentEngine, EngineError, RgbaImage};
use sd_model::ids::AssetId;

use crate::PPTX_LIMITATIONS_WARNING;
use crate::backend::auto::AutoBackend;
use crate::backend::{BackendDocument, PdfBackend};
use crate::cache::{PageCache, RenderKey};
use crate::config::DocsConfig;
use crate::convcache::{CachedDoc, ConversionCache};
use crate::error::DocsError;
use crate::fit::fit_inside;
use crate::libreoffice::{LibreOfficeConverter, PresentationConverter};
use crate::notes;
use crate::util;

const PREFETCH_QUEUE: usize = 64;
const NO_CONVERTER_WARNING: &str = "LibreOffice is not available: showing a previously converted \
version of this presentation.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pdf,
    /// Converted by LibreOffice; `ooxml` = notes can be read from the zip.
    Presentation {
        ooxml: bool,
    },
}

fn kind_of(path: &Path) -> Result<Kind, DocsError> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => Ok(Kind::Pdf),
        "pptx" | "ppsx" | "pptm" | "ppsm" => Ok(Kind::Presentation { ooxml: true }),
        "ppt" | "pps" | "odp" => Ok(Kind::Presentation { ooxml: false }),
        other => Err(DocsError::Unsupported(format!("\".{other}\" files"))),
    }
}

type Stamp = (u64, Option<SystemTime>);

#[derive(Debug)]
struct OpenDoc {
    key: u64,
    source: PathBuf,
    stamp: Stamp,
    /// PDF to render (the source PDF, or the converted/cached one). `None` while converting.
    pdf: Option<PathBuf>,
    info: Option<DocInfo>,
    failed: Option<DocsError>,
    cancel: Arc<AtomicBool>,
}

/// Messages from workers to the engine.
#[derive(Debug)]
enum Internal {
    Stills {
        key: u64,
        asset: AssetId,
        cached: CachedDoc,
    },
    Opened {
        key: u64,
        asset: AssetId,
        pdf: PathBuf,
        info: DocInfo,
    },
    Failed {
        key: u64,
        asset: AssetId,
        error: DocsError,
    },
    Progress {
        key: u64,
        asset: AssetId,
        progress: f32,
    },
    PageReady {
        key: u64,
        asset: AssetId,
        page: u32,
    },
}

type Reply = Sender<Result<RgbaImage, DocsError>>;

#[derive(Debug)]
enum RenderMsg {
    Load {
        key: u64,
        asset: AssetId,
        pdf: PathBuf,
        cancel: Arc<AtomicBool>,
    },
    Render {
        key: u64,
        asset: AssetId,
        pdf: PathBuf,
        cancel: Arc<AtomicBool>,
        page: u32,
        max_w: u32,
        max_h: u32,
        reply: Option<Reply>,
    },
    Close {
        key: u64,
    },
    Shutdown,
}

#[derive(Debug)]
struct ConvertJob {
    snapshot: bool,
    key: u64,
    asset: AssetId,
    source: PathBuf,
    ooxml: bool,
    cancel: Arc<AtomicBool>,
}

type VersionCell = Arc<OnceLock<Result<String, DocsError>>>;

/// The document engine. Several documents may be open at once, each independent (DOC-17).
#[derive(Debug)]
pub struct DocsEngine {
    pending_reload: HashMap<AssetId, (u64, Arc<AtomicBool>)>,
    config: Arc<DocsConfig>,
    docs: HashMap<AssetId, OpenDoc>,
    cache: Arc<Mutex<PageCache>>,
    render_hi: Sender<RenderMsg>,
    render_lo: Sender<RenderMsg>,
    convert_tx: Option<Sender<ConvertJob>>,
    internal_rx: Receiver<Internal>,
    converter_version: VersionCell,
    conv_cache: ConversionCache,
    next_key: u64,
    threads: Vec<JoinHandle<()>>,
}

fn lock_cache(c: &Mutex<PageCache>) -> std::sync::MutexGuard<'_, PageCache> {
    c.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run backend code, turning a panic into a typed error (DOC-41: never crash the app).
fn guarded<T>(what: &str, f: impl FnOnce() -> Result<T, DocsError>) -> Result<T, DocsError> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => {
            tracing::error!(what, "document backend panicked");
            Err(DocsError::Internal(format!(
                "renderer crashed while {what}"
            )))
        }
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, DocsError> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(f)
        .map_err(|e| DocsError::Internal(format!("cannot start thread {name}: {e}")))
}

impl DocsEngine {
    /// Production engine: PDFium (loaded lazily on first use) or, if it cannot be loaded, the
    /// poppler CLI tools (ADR 0010) + LibreOffice converter.
    pub fn new(config: DocsConfig) -> Result<Self, DocsError> {
        let backend = Arc::new(AutoBackend::new(&config));
        let converter = Arc::new(LibreOfficeConverter::new(
            config.soffice_path.clone(),
            ConversionCache::new(config.cache_dir.clone()).profile_dir(),
        ));
        Self::with_parts(config, backend, converter)
    }

    /// Engine with custom rasterizer / converter (tests, future sandboxed backend DOC-42).
    pub fn with_parts(
        config: DocsConfig,
        backend: Arc<dyn PdfBackend>,
        converter: Arc<dyn PresentationConverter>,
    ) -> Result<Self, DocsError> {
        std::fs::create_dir_all(&config.cache_dir)?;
        let config = Arc::new(config);
        let cache = Arc::new(Mutex::new(PageCache::new(config.page_cache_bytes)));
        let conv_cache = ConversionCache::new(config.cache_dir.clone());
        // The presenter and audience engines share this cache. Each conversion
        // removes its own workspace; another engine may still be using its files.
        let (internal_tx, internal_rx) = crossbeam_channel::unbounded();
        let (render_hi, hi_rx) = crossbeam_channel::unbounded();
        let (render_lo, lo_rx) = crossbeam_channel::bounded(PREFETCH_QUEUE);
        let (convert_tx, convert_rx) = crossbeam_channel::unbounded::<ConvertJob>();
        let converter_version: VersionCell = Arc::new(OnceLock::new());
        let mut threads = Vec::new();

        let worker = RenderWorker {
            backend: Arc::clone(&backend),
            cache: Arc::clone(&cache),
            events: internal_tx.clone(),
            config: Arc::clone(&config),
            docs: HashMap::new(),
        };
        threads.push(spawn("docs-render", move || worker.run(&hi_rx, &lo_rx))?);

        let conv = ConvertWorker {
            converter: Arc::clone(&converter),
            version: Arc::clone(&converter_version),
            backend,
            cache: conv_cache.clone(),
            events: internal_tx,
            config: Arc::clone(&config),
        };
        threads.push(spawn("docs-convert", move || {
            for job in convert_rx {
                conv.handle(job);
            }
        })?);

        // Detector: not joined (it may be waiting on a slow `soffice --version`).
        let cell = Arc::clone(&converter_version);
        let conv2 = Arc::clone(&converter);
        spawn("docs-detect", move || {
            cell.get_or_init(|| conv2.detect());
        })?;

        Ok(Self {
            config,
            docs: HashMap::new(),
            cache,
            render_hi,
            render_lo,
            convert_tx: Some(convert_tx),
            internal_rx,
            converter_version,
            conv_cache,
            next_key: 1,
            pending_reload: HashMap::new(),
            threads,
        })
    }

    /// DOC-02/03: converter detection result (`None` while still detecting). `Ok(version)`.
    pub fn converter_status(&self) -> Option<Result<String, DocsError>> {
        self.converter_version.get().cloned()
    }

    /// Is a presentation conversion still pending for this asset?
    pub fn is_converting(&self, asset: &AssetId) -> bool {
        self.docs
            .get(asset)
            .is_some_and(|d| d.pdf.is_none() && d.failed.is_none())
    }

    /// Bytes currently held by the rendered-page cache.
    pub fn cache_bytes(&self) -> usize {
        lock_cache(&self.cache).used_bytes()
    }

    fn check_file(&self, path: &Path) -> Result<Stamp, DocsError> {
        let meta = std::fs::metadata(path).map_err(|_| DocsError::NotFound(path.to_owned()))?;
        if !meta.is_file() {
            return Err(DocsError::NotFound(path.to_owned()));
        }
        if meta.len() > self.config.max_file_bytes {
            return Err(DocsError::TooLarge {
                size: meta.len(),
                limit: self.config.max_file_bytes,
            });
        }
        Ok((meta.len(), meta.modified().ok()))
    }

    /// DOC-05 instant path: known content hash + known converter version + cache entry.
    fn fast_lookup(&self, path: &Path) -> Option<CachedDoc> {
        let sha = self.conv_cache.memo_get(path)?;
        match self.converter_version.get() {
            None => self.conv_cache.lookup(&sha, None),
            Some(Ok(v)) => self.conv_cache.lookup(&sha, Some(v)),
            Some(Err(_)) => self.conv_cache.lookup(&sha, None).map(|mut c| {
                c.info.warnings.push(NO_CONVERTER_WARNING.into());
                c
            }),
        }
    }

    /// Operator panes reference the immutable conversion selected by the show runner,
    /// not the live PowerPoint file (which may already have been saved again).
    pub fn open_cached_revision(&mut self, handle: &AssetId, sha: &str) -> Option<DocInfo> {
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if let Some(info) = self.info(handle) {
            return Some(info);
        }
        let c = self
            .conv_cache
            .lookup(sha, None)
            .or_else(|| self.conv_cache.stills().lookup(sha, None))?;
        // A presenter can edit a deck repeatedly during a long session. Each handle
        // owns an open PDF backend; the immutable on-disk editions remain available.
        if self.docs.len() >= 12
            && let Some(old) = self
                .docs
                .iter()
                .filter(|(id, _)| id.as_str().contains("@revision:"))
                .min_by_key(|(_, d)| d.key)
                .map(|(id, _)| id.clone())
        {
            self.close(&old);
        }
        let key = self.next_key;
        self.next_key += 1;
        self.docs.insert(
            handle.clone(),
            OpenDoc {
                key,
                source: c.pdf.clone(),
                pdf: Some(c.pdf),
                stamp: (0, None),
                info: Some(c.info.clone()),
                failed: None,
                cancel: Arc::new(AtomicBool::new(false)),
            },
        );
        Some(c.info)
    }

    fn open_inner(&mut self, asset: &AssetId, path: &Path) -> Result<Option<DocInfo>, DocsError> {
        let kind = kind_of(path)?;
        let stamp = self.check_file(path)?;
        if let Some(d) = self.docs.get(asset) {
            if d.source == path && d.stamp == stamp && d.failed.is_none() {
                return Ok(d.info.clone()); // already open (or still converting)
            }
        }
        self.close(asset);
        let key = self.next_key;
        self.next_key += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        let mut doc = OpenDoc {
            key,
            source: path.to_owned(),
            stamp,
            pdf: None,
            info: None,
            failed: None,
            cancel: Arc::clone(&cancel),
        };
        match kind {
            Kind::Pdf => {
                if !util::looks_like_pdf(&util::read_head(path, 1024)?) {
                    return Err(DocsError::Corrupt("the file is not a PDF".into()));
                }
                doc.pdf = Some(path.to_owned());
                self.send_hi(RenderMsg::Load {
                    key,
                    asset: asset.clone(),
                    pdf: path.to_owned(),
                    cancel,
                })?;
                self.docs.insert(asset.clone(), doc);
                Ok(None)
            }
            Kind::Presentation { ooxml } => {
                if let Some(hit) = self.fast_lookup(path) {
                    doc.pdf = Some(hit.pdf);
                    doc.info = Some(hit.info.clone());
                    self.docs.insert(asset.clone(), doc);
                    return Ok(Some(hit.info));
                }
                let tx = self
                    .convert_tx
                    .as_ref()
                    .ok_or(DocsError::Internal("engine stopped".into()))?;
                tx.send(ConvertJob {
                    snapshot: false,
                    key,
                    asset: asset.clone(),
                    source: path.to_owned(),
                    ooxml,
                    cancel,
                })
                .map_err(|_| DocsError::Internal("conversion worker stopped".into()))?;
                self.docs.insert(asset.clone(), doc);
                Ok(None)
            }
        }
    }

    fn send_hi(&self, m: RenderMsg) -> Result<(), DocsError> {
        self.render_hi
            .send(m)
            .map_err(|_| DocsError::Internal("render worker stopped".into()))
    }

    fn queue_prefetch(
        &self,
        asset: &AssetId,
        pages: impl IntoIterator<Item = u32>,
        max_w: u32,
        max_h: u32,
    ) {
        let Some(d) = self.docs.get(asset) else {
            return;
        };
        let (Some(pdf), None) = (&d.pdf, &d.failed) else {
            return;
        };
        let limit = d.info.as_ref().map(|i| i.pages);
        for page in pages {
            if page == 0 || limit.is_some_and(|n| page > n) {
                continue;
            }
            let key = RenderKey {
                doc: d.key,
                page,
                max_w,
                max_h,
            };
            if lock_cache(&self.cache).contains(&key) {
                continue;
            }
            let msg = RenderMsg::Render {
                key: d.key,
                asset: asset.clone(),
                pdf: pdf.clone(),
                cancel: Arc::clone(&d.cancel),
                page,
                max_w,
                max_h,
                reply: None,
            };
            match self.render_lo.try_send(msg) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    tracing::debug!("prefetch queue full; dropping hint");
                    break;
                }
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
    }

    /// DOC-10: ±radius around `page`, nearest first, forward bias.
    fn neighbours(page: u32, radius: u32) -> Vec<u32> {
        let mut v = Vec::new();
        for d in 1..=radius {
            v.push(page.saturating_add(d));
            if page > d {
                v.push(page - d);
            }
        }
        v
    }

    fn render_inner(
        &mut self,
        asset: &AssetId,
        page: u32,
        max_w: u32,
        max_h: u32,
    ) -> Result<RgbaImage, EngineError> {
        let d = self.docs.get(asset).ok_or(EngineError::UnknownHandle)?;
        if let Some(e) = &d.failed {
            return Err(e.clone().into());
        }
        let pdf = d.pdf.clone().ok_or(DocsError::NotReady)?;
        let pages = d.info.as_ref().map(|i| i.pages);
        if page == 0 || pages.is_some_and(|n| page > n) {
            return Err(DocsError::PageOutOfRange {
                page,
                pages: pages.unwrap_or(0),
            }
            .into());
        }
        if max_w == 0 || max_h == 0 {
            return Err(DocsError::Limit("empty render size".into()).into());
        }
        let rkey = RenderKey {
            doc: d.key,
            page,
            max_w,
            max_h,
        };
        let cached = lock_cache(&self.cache).get(&rkey);
        let result = match cached {
            Some(img) => Ok(img),
            None => {
                let (tx, rx) = crossbeam_channel::bounded(1);
                self.send_hi(RenderMsg::Render {
                    key: d.key,
                    asset: asset.clone(),
                    pdf,
                    cancel: Arc::clone(&d.cancel),
                    page,
                    max_w,
                    max_h,
                    reply: Some(tx),
                })?;
                match rx.recv_timeout(self.config.render_timeout) {
                    Ok(r) => r,
                    Err(RecvTimeoutError::Timeout) => {
                        Err(DocsError::RenderTimeout(self.config.render_timeout))
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        Err(DocsError::Internal("render worker stopped".into()))
                    }
                }
            }
        };
        if result.is_ok() && self.config.prefetch_radius > 0 {
            let near = Self::neighbours(page, self.config.prefetch_radius);
            self.queue_prefetch(asset, near, max_w, max_h);
        }
        result.map_err(EngineError::from)
    }
}

impl DocumentEngine for DocsEngine {
    fn revision(&self, asset: &AssetId) -> Option<String> {
        let d = self.docs.get(asset)?;
        if !matches!(kind_of(&d.source), Ok(Kind::Presentation { .. })) {
            return None;
        }
        Some(
            d.pdf
                .as_ref()?
                .parent()?
                .parent()?
                .file_name()?
                .to_str()?
                .to_owned(),
        )
    }

    fn reload(&mut self, asset: &AssetId, path: &Path) -> Result<(), EngineError> {
        if self.info(asset).is_none() {
            return Err(EngineError::UnknownHandle);
        }
        let Kind::Presentation { ooxml } = kind_of(path)? else {
            return Err(EngineError::Unsupported(
                "reload requires a presentation".into(),
            ));
        };
        if self.pending_reload.contains_key(asset) {
            return Err(EngineError::Other(
                "Presentation is already being refreshed".into(),
            ));
        }
        self.check_file(path)?;
        let key = self.next_key;
        self.next_key += 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.convert_tx
            .as_ref()
            .ok_or(EngineError::UnknownHandle)?
            .send(ConvertJob {
                snapshot: true,
                key,
                asset: asset.clone(),
                source: path.to_owned(),
                ooxml,
                cancel: cancel.clone(),
            })
            .map_err(|_| EngineError::Other("conversion worker stopped".into()))?;
        self.pending_reload.insert(asset.clone(), (key, cancel));
        Ok(())
    }
    /// PDF: validated synchronously (exists, size limit, `%PDF` magic), then opened on the
    /// render worker → `DocEvent::Opened`. Presentations: `Some(info)` immediately on a DOC-05
    /// cache hit, otherwise queued for conversion → `Progress…`, then `Opened`/`Failed`.
    fn open(&mut self, asset: &AssetId, path: &Path) -> Result<Option<DocInfo>, EngineError> {
        self.open_inner(asset, path).map_err(EngineError::from)
    }

    /// Also cancels a pending/running conversion (kills LibreOffice).
    fn close(&mut self, asset: &AssetId) {
        if let Some((_, cancel)) = self.pending_reload.remove(asset) {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(d) = self.docs.remove(asset) {
            d.cancel.store(true, Ordering::Relaxed);
            let _ = self.render_hi.send(RenderMsg::Close { key: d.key });
            lock_cache(&self.cache).remove_doc(d.key);
        }
    }

    fn info(&self, asset: &AssetId) -> Option<DocInfo> {
        self.docs.get(asset).and_then(|d| d.info.clone())
    }

    fn page_movie(&self, asset: &AssetId, page: u32) -> Option<(PathBuf, bool)> {
        let d = self.docs.get(asset)?;
        if !matches!(kind_of(&d.source), Ok(Kind::Presentation { ooxml: true })) {
            return None;
        }
        let dir = d.pdf.as_ref()?.parent()?;
        [false, true].into_iter().find_map(|repeat| {
            let p = dir.join(notes::movie_name(page, repeat));
            p.is_file().then_some((p, repeat))
        })
    }

    fn render_page(
        &mut self,
        asset: &AssetId,
        page: u32,
        max_w: u32,
        max_h: u32,
    ) -> Result<RgbaImage, EngineError> {
        self.render_inner(asset, page, max_w, max_h)
    }

    fn prefetch(&mut self, asset: &AssetId, pages: &[u32], max_w: u32, max_h: u32) {
        if max_w == 0 || max_h == 0 {
            return;
        }
        self.queue_prefetch(asset, pages.iter().copied(), max_w, max_h);
    }

    fn poll(&mut self) -> Vec<DocEvent> {
        let mut out = Vec::new();
        while let Ok(msg) = self.internal_rx.try_recv() {
            match msg {
                Internal::Stills { key, asset, cached } => {
                    if let Some(d) = self.docs.get_mut(&asset).filter(|d| d.key == key) {
                        d.pdf = Some(cached.pdf);
                        d.info = Some(cached.info.clone());
                        out.push(DocEvent::StillsReady {
                            asset,
                            info: cached.info,
                        });
                    }
                }
                Internal::Opened {
                    key,
                    asset,
                    pdf,
                    info,
                } => {
                    if self.pending_reload.get(&asset).is_some_and(|p| p.0 == key) {
                        self.pending_reload.remove(&asset);
                        if let Some(d) = self.docs.get_mut(&asset) {
                            let previous_ids =
                                d.info.take().map(|i| i.slide_ids).unwrap_or_default();
                            let _ = self.render_hi.send(RenderMsg::Close { key: d.key });
                            d.cancel.store(true, Ordering::Relaxed);
                            lock_cache(&self.cache).remove_doc(d.key);
                            d.key = key;
                            d.cancel = Arc::new(AtomicBool::new(false));
                            d.pdf = Some(pdf);
                            d.info = Some(info.clone());
                            d.failed = None;
                            out.push(DocEvent::Reloaded {
                                asset,
                                previous_ids,
                                info,
                            });
                        }
                        continue;
                    }
                    if let Some(d) = self.docs.get_mut(&asset).filter(|d| d.key == key) {
                        d.pdf = Some(pdf);
                        d.info = Some(info.clone());
                        out.push(DocEvent::Opened { asset, info });
                    }
                }
                Internal::Failed { key, asset, error } => {
                    if self.pending_reload.get(&asset).is_some_and(|p| p.0 == key) {
                        self.pending_reload.remove(&asset);
                        out.push(DocEvent::Failed {
                            asset,
                            error: error.to_string(),
                            hint: error.hint(),
                        });
                        continue;
                    }
                    if let Some(d) = self.docs.get_mut(&asset).filter(|d| d.key == key) {
                        d.failed = Some(error.clone());
                        out.push(DocEvent::Failed {
                            asset,
                            error: error.to_string(),
                            hint: error.hint(),
                        });
                    }
                }
                Internal::Progress {
                    key,
                    asset,
                    progress,
                } => {
                    if self.docs.get(&asset).is_some_and(|d| d.key == key)
                        || self.pending_reload.get(&asset).is_some_and(|p| p.0 == key)
                    {
                        out.push(DocEvent::Progress { asset, progress });
                    }
                }
                Internal::PageReady { key, asset, page } => {
                    if self.docs.get(&asset).is_some_and(|d| d.key == key) {
                        out.push(DocEvent::PageReady { asset, page });
                    }
                }
            }
        }
        out
    }
}

impl Drop for DocsEngine {
    fn drop(&mut self) {
        for (_, cancel) in self.pending_reload.values() {
            cancel.store(true, Ordering::Relaxed);
        }
        for d in self.docs.values() {
            d.cancel.store(true, Ordering::Relaxed);
        }
        let _ = self.render_hi.send(RenderMsg::Shutdown);
        self.convert_tx = None;
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

// ───────────────────────────── render worker ─────────────────────────────

struct RenderWorker {
    backend: Arc<dyn PdfBackend>,
    cache: Arc<Mutex<PageCache>>,
    events: Sender<Internal>,
    config: Arc<DocsConfig>,
    docs: HashMap<u64, Result<Box<dyn BackendDocument>, DocsError>>,
}

impl RenderWorker {
    fn run(mut self, hi: &Receiver<RenderMsg>, lo: &Receiver<RenderMsg>) {
        loop {
            let msg = match hi.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => crossbeam_channel::select! {
                    recv(hi) -> m => match m { Ok(m) => m, Err(_) => return },
                    recv(lo) -> m => match m { Ok(m) => m, Err(_) => return },
                },
            };
            match msg {
                RenderMsg::Shutdown => return,
                RenderMsg::Close { key } => {
                    self.docs.remove(&key);
                }
                RenderMsg::Load {
                    key,
                    asset,
                    pdf,
                    cancel,
                } => {
                    if cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let ev = match self.load_info(key, &pdf) {
                        Ok(info) => Internal::Opened {
                            key,
                            asset,
                            pdf,
                            info,
                        },
                        Err(error) => Internal::Failed { key, asset, error },
                    };
                    let _ = self.events.send(ev);
                }
                RenderMsg::Render {
                    key,
                    asset,
                    pdf,
                    cancel,
                    page,
                    max_w,
                    max_h,
                    reply,
                } => {
                    if cancel.load(Ordering::Relaxed) {
                        if let Some(r) = reply {
                            let _ = r.send(Err(DocsError::Cancelled));
                        }
                        continue;
                    }
                    let res = self.render(key, &pdf, page, max_w, max_h);
                    match reply {
                        Some(r) => {
                            let _ = r.send(res);
                        }
                        None => match res {
                            Ok(_) => {
                                let _ = self.events.send(Internal::PageReady { key, asset, page });
                            }
                            Err(e) => tracing::debug!(page, error = %e, "prefetch failed"),
                        },
                    }
                }
            }
        }
    }

    fn doc(&mut self, key: u64, pdf: &Path) -> Result<&dyn BackendDocument, DocsError> {
        if !self.docs.contains_key(&key) {
            let backend = Arc::clone(&self.backend);
            let max_pages = self.config.max_pages;
            let opened = guarded("opening the document", || {
                let d = backend.open(pdf)?;
                let n = d.page_count();
                if n == 0 {
                    return Err(DocsError::Corrupt("the document has no pages".into()));
                }
                if n > max_pages {
                    return Err(DocsError::Limit(format!("{n} pages (limit {max_pages})")));
                }
                Ok(d)
            });
            self.docs.insert(key, opened);
        }
        match self.docs.get(&key) {
            Some(Ok(d)) => Ok(d.as_ref()),
            Some(Err(e)) => Err(e.clone()),
            None => Err(DocsError::Internal("document vanished".into())),
        }
    }

    /// Open + page sizes + PDF notes (DOC-22). Renders nothing (DOC-10 lazy loading).
    fn load_info(&mut self, key: u64, pdf: &Path) -> Result<DocInfo, DocsError> {
        let doc = self.doc(key, pdf)?;
        let pages = doc.page_count();
        let page_sizes = guarded("reading page sizes", || {
            (0..pages)
                .map(|i| doc.page_size(i))
                .collect::<Result<Vec<_>, _>>()
        })?;
        let notes =
            notes::load_notes_md(pdf, pages).unwrap_or_else(|| vec![String::new(); pages as usize]);
        Ok(DocInfo {
            slide_ids: vec![],
            pages,
            page_sizes,
            notes,
            warnings: Vec::new(),
        })
    }

    fn render(
        &mut self,
        key: u64,
        pdf: &Path,
        page: u32,
        max_w: u32,
        max_h: u32,
    ) -> Result<RgbaImage, DocsError> {
        let rkey = RenderKey {
            doc: key,
            page,
            max_w,
            max_h,
        };
        if let Some(img) = lock_cache(&self.cache).get(&rkey) {
            return Ok(img);
        }
        let dim = self.config.max_render_dim.max(1);
        let (bw, bh) = (max_w.min(dim), max_h.min(dim));
        let disk = pdf
            .starts_with(self.config.cache_dir.join("pptx"))
            .then(|| crate::pagefile::file(pdf, page, bw, bh));
        if let Some(img) = disk
            .as_ref()
            .and_then(|path| crate::pagefile::load(path, bw, bh))
        {
            lock_cache(&self.cache).insert(rkey, img.clone());
            return Ok(img);
        }
        let doc = self.doc(key, pdf)?;
        let pages = doc.page_count();
        if page == 0 || page > pages {
            return Err(DocsError::PageOutOfRange { page, pages });
        }
        let img = guarded("rendering a page", || {
            let (pw, ph) = doc.page_size(page - 1)?;
            let (w, h) = fit_inside(pw, ph, max_w.min(dim), max_h.min(dim))
                .ok_or_else(|| DocsError::Corrupt(format!("page {page} has an invalid size")))?;
            let img = doc.render(page - 1, w, h)?;
            if img.pixels.len() != img.width as usize * img.height as usize * 4 {
                return Err(DocsError::Internal(
                    "renderer returned a malformed bitmap".into(),
                ));
            }
            Ok(img)
        })?;
        lock_cache(&self.cache).insert(rkey, img.clone());
        if let Some(path) = disk {
            crate::pagefile::save(&path, &img);
        }
        Ok(img)
    }
}

// ───────────────────────────── conversion worker ─────────────────────────────

struct ConvertWorker {
    converter: Arc<dyn PresentationConverter>,
    version: VersionCell,
    backend: Arc<dyn PdfBackend>,
    cache: ConversionCache,
    events: Sender<Internal>,
    config: Arc<DocsConfig>,
}

impl ConvertWorker {
    fn handle(&self, mut job: ConvertJob) {
        if job.cancel.load(Ordering::Relaxed) {
            return;
        }
        let res = guarded("converting a presentation", || {
            if !job.snapshot {
                return self.convert(&job, None);
            }
            // A repeated Refresh on an unchanged file needs no staging or conversion.
            // Confirm the bytes, not just mtime (network drives may round timestamps).
            if let Some(expected) = self.cache.memo_get(&job.source)
                && let Some(hit) = self.cache.lookup(
                    &expected,
                    self.version
                        .get()
                        .and_then(|v| v.as_ref().ok())
                        .map(String::as_str),
                )
                && util::sha256_file(&job.source, &job.cancel)? == expected
            {
                return Ok(hit);
            }
            // PowerPoint replaces the file on save. Hash, convert and extract media
            // from one private copy, even if the user saves again during conversion.
            let work = util::unique_dir(&self.cache.tmp_dir(), "refresh")?;
            let memo_key = ConversionCache::memo_key(&job.source);
            let result = (|| {
                let path = work
                    .join("snapshot")
                    .with_extension(job.source.extension().unwrap_or_default());
                let sha = util::copy_hashed(
                    &mut std::fs::File::open(&job.source)?,
                    &path,
                    self.config.max_file_bytes,
                    &job.cancel,
                )?
                .1;
                if job.ooxml {
                    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path)?)
                        .map_err(|e| DocsError::Corrupt(e.to_string()))?;
                    zip.by_name("ppt/presentation.xml")
                        .map_err(|e| DocsError::Corrupt(e.to_string()))?;
                }
                let unchanged =
                    memo_key.is_some() && memo_key == ConversionCache::memo_key(&job.source);
                job.source = path;
                let cached = self.convert(&job, Some(sha))?;
                if unchanged
                    && let Some(sha) = cached
                        .pdf
                        .parent()
                        .and_then(Path::parent)
                        .and_then(Path::file_name)
                        .and_then(|s| s.to_str())
                {
                    self.cache.memo_put_key(memo_key, sha);
                }
                Ok(cached)
            })();
            let _ = std::fs::remove_dir_all(work);
            result
        });
        let ev = match res {
            Ok(c) => Internal::Opened {
                key: job.key,
                asset: job.asset,
                pdf: c.pdf,
                info: c.info,
            },
            Err(error) => Internal::Failed {
                key: job.key,
                asset: job.asset,
                error,
            },
        };
        let _ = self.events.send(ev);
    }

    fn progress(&self, job: &ConvertJob, p: f32) {
        let _ = self.events.send(Internal::Progress {
            key: job.key,
            asset: job.asset.clone(),
            progress: p,
        });
    }

    fn convert(
        &self,
        job: &ConvertJob,
        snapshot_sha: Option<String>,
    ) -> Result<CachedDoc, DocsError> {
        self.progress(job, 0.0);
        let sha = match snapshot_sha.or_else(|| self.cache.memo_get(&job.source)) {
            Some(s) => s,
            None => {
                let s = util::sha256_file(&job.source, &job.cancel)?;
                if !job.snapshot {
                    self.cache.memo_put(&job.source, &s);
                }
                s
            }
        };
        self.progress(job, 0.05);
        let version = self.version.get_or_init(|| self.converter.detect()).clone();
        let version = match version {
            Ok(v) => v,
            Err(e) => {
                return match self.cache.lookup(&sha, None) {
                    Some(mut c) => {
                        c.info.warnings.push(NO_CONVERTER_WARNING.into());
                        Ok(c)
                    }
                    None => Err(e),
                };
            }
        };
        if let Some(c) = self.cache.lookup(&sha, Some(&version)) {
            self.progress(job, 1.0);
            return Ok(c);
        }
        if job.cancel.load(Ordering::Relaxed) {
            return Err(DocsError::Cancelled);
        }
        let work = util::unique_dir(&self.cache.tmp_dir(), "conv")?;
        let result = self.convert_in(job, &sha, &version, &work);
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    fn convert_in(
        &self,
        job: &ConvertJob,
        sha: &str,
        version: &str,
        work: &Path,
    ) -> Result<CachedDoc, DocsError> {
        let mut report = |p: f32| self.progress(job, 0.05 + 0.65 * p.clamp(0.0, 1.0));
        let pdf = self.converter.convert(
            &job.source,
            work,
            self.config.conversion_timeout,
            &job.cancel,
            &mut report,
        )?;
        if job.cancel.load(Ordering::Relaxed) {
            return Err(DocsError::Cancelled);
        }
        self.progress(job, 0.71);
        let doc = self.backend.open(&pdf)?;
        let pages = doc.page_count();
        if pages == 0 {
            return Err(DocsError::ConversionFailed(
                "the converted PDF has no pages".into(),
            ));
        }
        if pages > self.config.max_pages {
            return Err(DocsError::Limit(format!(
                "{pages} pages (limit {})",
                self.config.max_pages
            )));
        }
        let page_sizes = (0..pages)
            .map(|i| doc.page_size(i))
            .collect::<Result<Vec<_>, _>>()?;

        let mut warnings = vec![PPTX_LIMITATIONS_WARNING.to_owned()];
        let mut slide_ids = vec![];
        let notes = if job.ooxml {
            match notes::pptx_notes(&job.source) {
                Ok(n) => {
                    let (aligned, exact) = notes::align_notes(n.visible(), pages);
                    if exact {
                        slide_ids = n
                            .slides
                            .iter()
                            .filter(|s| !s.hidden)
                            .map(|s| s.slide_id)
                            .collect();
                        if !job.snapshot
                            && n.slides
                                .iter()
                                .filter(|s| !s.hidden)
                                .next()
                                .is_some_and(|s| !s.may_have_media)
                            && n.slides.iter().any(|s| !s.hidden && s.may_have_media)
                        {
                            let info = DocInfo {
                                slide_ids: slide_ids.clone(),
                                pages,
                                page_sizes: page_sizes.clone(),
                                notes: aligned.clone(),
                                warnings: warnings.clone(),
                            };
                            let stage = util::unique_dir(work, "stills")?.join("document.pdf");
                            if std::fs::hard_link(&pdf, &stage).is_err() {
                                std::fs::copy(&pdf, &stage)?;
                            }
                            let cached = self.cache.stills().store(sha, version, &stage, &info)?;
                            let _ = self.events.send(Internal::Stills {
                                key: job.key,
                                asset: job.asset.clone(),
                                cached,
                            });
                        }
                        notes::prepare_movies(
                            &job.source,
                            &n,
                            doc.as_ref(),
                            pdf.parent().unwrap_or(work),
                            &self.config.cache_dir.join("media-slides-v1"),
                            &job.cancel,
                            self.config.conversion_timeout,
                            &mut warnings,
                            &mut |percent| {
                                self.progress(job, 0.72 + 0.25 * f32::from(percent) / 100.)
                            },
                        )?;
                    }
                    if !exact {
                        warnings.push(format!(
                            "Speaker notes may not line up with the slides ({} slides with notes data, {pages} pages).",
                            n.visible().len()
                        ));
                    }
                    aligned
                }
                Err(e) => {
                    warnings.push(format!("Speaker notes could not be read: {e}"));
                    vec![String::new(); pages as usize]
                }
            }
        } else {
            vec![String::new(); pages as usize]
        };
        let info = DocInfo {
            slide_ids,
            pages,
            page_sizes,
            notes,
            warnings,
        };
        // Prepare the opening frame once; other pages/resolutions are retained as
        // the audience and presenter request or prefetch them.
        self.progress(job, 0.98);
        let dim = self.config.max_render_dim.max(1);
        let (bw, bh) = (1920.min(dim), 1080.min(dim));
        let opening = fit_inside(info.page_sizes[0].0, info.page_sizes[0].1, bw, bh)
            .and_then(|(w, h)| doc.render(0, w, h).ok());
        drop(doc);
        let stored = self.cache.store(sha, version, &pdf, &info)?;
        if let Some(img) = opening {
            crate::pagefile::save(&crate::pagefile::file(&stored.pdf, 1, bw, bh), &img);
        }
        self.progress(job, 1.0);
        Ok(stored)
    }
}

#[cfg(test)]
mod real_tests;
#[cfg(test)]
mod tests;

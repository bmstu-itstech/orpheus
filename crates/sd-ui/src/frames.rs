//! Frame transport Rust → QML (ADR 0006, VID-02/06, DOC-20/23).
//!
//! * [`FrameStore`] implements [`OutputSink`]: render threads drop finished output frames into
//!   a per-output "latest wins" slot (never blocks: one `ArcSwap` store + an atomic counter).
//! * The C++ `FrameItem` (cpp/frameitem.*) polls [`seq`] on the GUI thread (cheap) and calls
//!   [`take`] in `updatePaintNode` to upload the newest frame to a texture. Pixels are never
//!   copied on the Rust side: the `Arc<[u8]>` buffer travels to Qt inside a [`FrameRef`] that
//!   Qt releases once uploaded.
//! * Keys: `output:<id>`, `preview:<screen id>` (pulled from `VideoOutputs::preview`),
//!   `page:<asset>:<page>:<max px>` (rendered on demand on a background thread through
//!   `UiServices::page_image`, cached).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use crossbeam_channel::{Sender, unbounded};
use sd_core::engines::{OutputFrame, OutputSink, RgbaImage};
use sd_core::telemetry::Slot;
use sd_model::ids::{AssetId, OutputId, ScreenId};

/// A frame handed to Qt. `None` = nothing to show yet.
#[derive(Debug, Default)]
pub struct FrameRef {
    frame: Option<(RgbaImage, u64)>,
}

impl FrameRef {
    pub fn valid(&self) -> bool {
        self.frame.is_some()
    }
    pub fn width(&self) -> u32 {
        self.frame.as_ref().map(|f| f.0.width).unwrap_or(0)
    }
    pub fn height(&self) -> u32 {
        self.frame.as_ref().map(|f| f.0.height).unwrap_or(0)
    }
    pub fn seq(&self) -> u64 {
        self.frame.as_ref().map(|f| f.1).unwrap_or(0)
    }
    pub fn pixels(&self) -> &[u8] {
        self.frame.as_ref().map(|f| &f.0.pixels[..]).unwrap_or(&[])
    }
}

#[derive(Debug)]
struct Entry {
    image: RgbaImage,
    seq: u64,
}

/// Maximum cached page renders (thumbnails + large slides).
const PAGE_CACHE: usize = 256;

type PageFn = Arc<dyn Fn(&AssetId, u32, u32) -> Option<RgbaImage> + Send + Sync>;
/// Cached page renders + insertion order (LRU-ish eviction).
type PageCache = (HashMap<String, Arc<Entry>>, VecDeque<String>);
type PreviewFn = Arc<dyn Fn(&ScreenId) -> Option<RgbaImage> + Send + Sync>;

/// Process-wide frame store.
pub struct FrameStore {
    outputs: RwLock<HashMap<String, Arc<Slot<Entry>>>>,
    counter: AtomicU64,
    presented: AtomicU64,
    pages: Mutex<PageCache>,
    pending: Mutex<HashSet<String>>,
    page_tx: OnceLock<Sender<String>>,
    page_fn: RwLock<Option<PageFn>>,
    preview: RwLock<Option<PreviewFn>>,
}

impl std::fmt::Debug for FrameStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameStore")
            .field("presented", &self.presented.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl FrameStore {
    fn new() -> Self {
        Self {
            outputs: RwLock::new(HashMap::new()),
            counter: AtomicU64::new(1),
            presented: AtomicU64::new(0),
            pages: Mutex::new((HashMap::new(), VecDeque::new())),
            pending: Mutex::new(HashSet::new()),
            page_tx: OnceLock::new(),
            page_fn: RwLock::new(None),
            preview: RwLock::new(None),
        }
    }

    fn slot(&self, key: &str) -> Arc<Slot<Entry>> {
        if let Some(s) = self
            .outputs
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
        {
            return Arc::clone(s);
        }
        let mut w = self.outputs.write().unwrap_or_else(|e| e.into_inner());
        Arc::clone(w.entry(key.to_owned()).or_default())
    }

    fn next_seq(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::Relaxed)
    }

    /// Total output frames received (diagnostics).
    pub fn presented(&self) -> u64 {
        self.presented.load(Ordering::Relaxed)
    }

    /// Wire the preview source (video engine of the open project; replaced on project switch).
    pub fn set_preview_source(&self, f: PreviewFn) {
        *self.preview.write().unwrap_or_else(|e| e.into_inner()) = Some(f);
    }

    /// Wire the page renderer of the open project; the background render thread is spawned
    /// on the first call.
    pub fn set_page_source(self: &Arc<Self>, f: PageFn) {
        *self.page_fn.write().unwrap_or_else(|e| e.into_inner()) = Some(f);
        let (tx, rx) = unbounded::<String>();
        if self.page_tx.set(tx).is_err() {
            return;
        }
        let store = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-pages".into())
            .spawn(move || {
                for key in rx {
                    let f = store
                        .page_fn
                        .read()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let img = f.and_then(|f| parse_page(&key).and_then(|(a, p, px)| f(&a, p, px)));
                    if let Some(image) = img {
                        let seq = store.next_seq();
                        let mut pages = store.pages.lock().unwrap_or_else(|e| e.into_inner());
                        pages.0.insert(key.clone(), Arc::new(Entry { image, seq }));
                        pages.1.push_back(key.clone());
                        while pages.1.len() > PAGE_CACHE {
                            if let Some(old) = pages.1.pop_front() {
                                pages.0.remove(&old);
                            }
                        }
                    }
                    store
                        .pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&key);
                }
            });
    }

    /// Forget everything of the previous project (another project is being opened).
    pub fn reset(&self) {
        self.invalidate_pages();
        self.outputs
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Forget cached pages of a document (after re-conversion).
    pub fn invalidate_pages(&self) {
        let mut pages = self.pages.lock().unwrap_or_else(|e| e.into_inner());
        pages.0.clear();
        pages.1.clear();
    }

    fn page(&self, key: &str) -> Option<Arc<Entry>> {
        if let Some(e) = self
            .pages
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0
            .get(key)
        {
            return Some(Arc::clone(e));
        }
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if !pending.contains(key) {
            if let Some(tx) = self.page_tx.get() {
                if tx.send(key.to_owned()).is_ok() {
                    pending.insert(key.to_owned());
                }
            }
        }
        None
    }

    fn preview_image(&self, screen: &str) -> Option<RgbaImage> {
        let f = self
            .preview
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()?;
        f(&ScreenId::from_raw(screen))
    }

    /// Sequence number of the newest frame for `key` (0 = none). Called every few ms per item.
    pub fn seq(&self, key: &str) -> u64 {
        if key.starts_with("output:") {
            return self.slot(key).get().map(|e| e.seq).unwrap_or(0);
        }
        if let Some(screen) = key.strip_prefix("preview:") {
            // Each preview is a fresh Arc buffer: its address identifies the frame.
            return self
                .preview_image(screen)
                .map(|i| i.pixels.as_ptr() as u64)
                .unwrap_or(0);
        }
        if key.starts_with("page:") {
            return self.page(key).map(|e| e.seq).unwrap_or(0);
        }
        0
    }

    /// The newest frame for `key`.
    pub fn take(&self, key: &str) -> FrameRef {
        let frame = if key.starts_with("output:") {
            self.slot(key).get().map(|e| (e.image.clone(), e.seq))
        } else if let Some(screen) = key.strip_prefix("preview:") {
            self.preview_image(screen).map(|i| {
                let seq = i.pixels.as_ptr() as u64;
                (i, seq)
            })
        } else if key.starts_with("page:") {
            self.page(key).map(|e| (e.image.clone(), e.seq))
        } else {
            None
        };
        FrameRef { frame }
    }
}

impl OutputSink for FrameStore {
    fn present(&self, output: &OutputId, frame: OutputFrame) {
        let seq = self.next_seq();
        self.presented.fetch_add(1, Ordering::Relaxed);
        self.slot(&format!("output:{}", output.as_str()))
            .set(Entry {
                image: frame.image,
                seq,
            });
    }
}

fn parse_page(key: &str) -> Option<(AssetId, u32, u32)> {
    let mut it = key.strip_prefix("page:")?.rsplitn(3, ':');
    let px = it.next()?.parse().ok()?;
    let page = it.next()?.parse().ok()?;
    let asset = it.next()?;
    Some((AssetId::from_raw(asset), page, px))
}

static STORE: OnceLock<Arc<FrameStore>> = OnceLock::new();

/// The process-wide store (created on first use).
pub fn store() -> &'static Arc<FrameStore> {
    STORE.get_or_init(|| Arc::new(FrameStore::new()))
}

/// The `OutputSink` to give the video engine (`SdVideoEngine::new(cfg, sd_ui::output_sink())`).
pub fn output_sink() -> Arc<dyn OutputSink> {
    Arc::clone(store()) as Arc<dyn OutputSink>
}

/// FFI entry points for `FrameItem`.
pub fn seq(key: &str) -> u64 {
    store().seq(key)
}

pub fn take(key: &str) -> Box<FrameRef> {
    Box::new(store().take(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::TimeUs;

    fn frame(w: u32, h: u32) -> OutputFrame {
        OutputFrame {
            image: RgbaImage {
                width: w,
                height: h,
                pixels: vec![0u8; (w * h * 4) as usize].into(),
            },
            screen: ScreenId::from_raw("s"),
            seq: 1,
            time: TimeUs::ZERO,
        }
    }

    #[test]
    fn vid_02_latest_frame_wins_and_no_copy() {
        let s = FrameStore::new();
        let out = OutputId::from_raw("o1");
        assert_eq!(s.seq("output:o1"), 0);
        assert!(!s.take("output:o1").valid());
        s.present(&out, frame(4, 2));
        let a = s.seq("output:o1");
        let f2 = frame(8, 4);
        let ptr = f2.image.pixels.as_ptr();
        s.present(&out, f2);
        let b = s.seq("output:o1");
        assert!(b > a);
        let t = s.take("output:o1");
        assert_eq!((t.width(), t.height(), t.seq()), (8, 4, b));
        assert_eq!(t.pixels().as_ptr(), ptr, "the buffer is shared, not copied");
        assert_eq!(s.presented(), 2);
    }

    #[test]
    fn doc_23_page_keys_parse_and_render_async() {
        assert_eq!(
            parse_page("page:abc-1:12:256"),
            Some((AssetId::from_raw("abc-1"), 12, 256))
        );
        assert_eq!(parse_page("page:x"), None);
        let s = Arc::new(FrameStore::new());
        s.set_page_source(Arc::new(|_a: &AssetId, p: u32, px: u32| {
            Some(RgbaImage {
                width: px,
                height: p,
                pixels: vec![1u8; (px * p * 4) as usize].into(),
            })
        }));
        let key = "page:a:3:16";
        assert_eq!(s.seq(key), 0, "first request only schedules the render");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while s.seq(key) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let f = s.take(key);
        assert_eq!((f.width(), f.height()), (16, 3));
    }
}

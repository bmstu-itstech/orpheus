//! Still and animated images (VID-22: PNG/APNG, JPEG, WebP, BMP, GIF), decoded on background
//! threads into a shared texture cache with an LRU byte budget (VID-34 basic).

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use image::{AnimationDecoder, ImageFormat};
use sd_core::engines::LoopMode;
use sd_model::TimeUs;

use super::timeline::Timeline;
use super::{SourceInfo, SourceStatus, VideoSource};
use crate::error::VideoError;
use crate::texture::{Texture, rgba_image};

/// Default cache budget: 1 GiB of decoded RGBA.
pub const DEFAULT_IMAGE_BUDGET: usize = 1 << 30;
/// GIF/WebP frames with a shorter delay are shown for 100 ms, as browsers do.
const MIN_FRAME_DELAY: TimeUs = TimeUs::from_millis(20);
const DEFAULT_FRAME_DELAY: TimeUs = TimeUs::from_millis(100);

/// A decoded image: one frame for stills, several for animations.
#[derive(Debug)]
pub struct DecodedImage {
    /// Frames with their display duration.
    pub frames: Vec<(Texture, TimeUs)>,
    pub size: (u32, u32),
}

impl DecodedImage {
    pub fn bytes(&self) -> usize {
        self.frames.iter().map(|(t, _)| t.image.pixels.len()).sum()
    }
    pub fn total_duration(&self) -> TimeUs {
        self.frames.iter().fold(TimeUs::ZERO, |a, (_, d)| a + *d)
    }
    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }
}

type DecodeResult = Result<Arc<DecodedImage>, VideoError>;

#[derive(Debug)]
struct Entry {
    image: Arc<DecodedImage>,
    last_used: u64,
}

#[derive(Debug, Default)]
struct Inner {
    entries: HashMap<PathBuf, Entry>,
    pending: HashMap<PathBuf, Vec<Sender<DecodeResult>>>,
    tick: u64,
    bytes: usize,
    hits: u64,
    misses: u64,
}

/// Cache statistics (for the pre-show check, VID-34).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    pub bytes: usize,
    pub budget: usize,
    pub entries: usize,
    pub hits: u64,
    pub misses: u64,
}

/// Shared decoded-image cache. Evicted images stay alive while a source still uses them.
#[derive(Debug)]
pub struct ImageCache {
    budget: usize,
    inner: Mutex<Inner>,
}

impl ImageCache {
    pub fn new(budget_bytes: usize) -> Arc<Self> {
        Arc::new(Self {
            budget: budget_bytes,
            inner: Mutex::new(Inner::default()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Asynchronously get `path`; the result arrives on the returned channel (immediately if
    /// cached). Concurrent requests for the same file share one decode.
    pub fn request(self: &Arc<Self>, path: &Path) -> Receiver<DecodeResult> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut g = self.lock();
        g.tick += 1;
        let tick = g.tick;
        if let Some(e) = g.entries.get_mut(path) {
            e.last_used = tick;
            let img = Arc::clone(&e.image);
            g.hits += 1;
            let _ = tx.send(Ok(img));
            return rx;
        }
        g.misses += 1;
        if let Some(waiters) = g.pending.get_mut(path) {
            waiters.push(tx);
            return rx;
        }
        g.pending.insert(path.to_path_buf(), vec![tx]);
        drop(g);
        let me = Arc::clone(self);
        let p = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("sd-video-image".into())
            .spawn(move || {
                let res = decode_file(&p).map(Arc::new);
                me.finish(&p, res);
            });
        if let Err(e) = spawned {
            self.finish(path, Err(VideoError::io(path, &e)));
        }
        rx
    }

    fn finish(&self, path: &Path, res: DecodeResult) {
        let mut g = self.lock();
        if let Ok(img) = &res {
            g.tick += 1;
            let tick = g.tick;
            g.bytes += img.bytes();
            let entry = Entry {
                image: Arc::clone(img),
                last_used: tick,
            };
            if let Some(old) = g.entries.insert(path.to_path_buf(), entry) {
                g.bytes = g.bytes.saturating_sub(old.image.bytes());
            }
            Self::evict(&mut g, self.budget, path);
        }
        for tx in g.pending.remove(path).unwrap_or_default() {
            let _ = tx.send(res.clone());
        }
    }

    fn evict(g: &mut Inner, budget: usize, keep: &Path) {
        while g.bytes > budget {
            let victim = g
                .entries
                .iter()
                .filter(|(p, _)| p.as_path() != keep)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(p, _)| p.clone());
            let Some(v) = victim else { break };
            if let Some(e) = g.entries.remove(&v) {
                g.bytes = g.bytes.saturating_sub(e.image.bytes());
                tracing::debug!(path = %v.display(), "image cache evict");
            }
        }
    }

    /// Cached image without triggering a decode.
    pub fn get(&self, path: &Path) -> Option<Arc<DecodedImage>> {
        self.lock().entries.get(path).map(|e| Arc::clone(&e.image))
    }

    /// Forget a file (e.g. after relink / on-disk change).
    pub fn invalidate(&self, path: &Path) {
        let mut g = self.lock();
        if let Some(e) = g.entries.remove(path) {
            g.bytes = g.bytes.saturating_sub(e.image.bytes());
        }
    }

    pub fn stats(&self) -> CacheStats {
        let g = self.lock();
        CacheStats {
            bytes: g.bytes,
            budget: self.budget,
            entries: g.entries.len(),
            hits: g.hits,
            misses: g.misses,
        }
    }
}

fn map_err(path: &Path, e: image::ImageError) -> VideoError {
    match e {
        image::ImageError::Unsupported(u) => VideoError::Unsupported {
            path: path.to_path_buf(),
            message: u.to_string(),
        },
        image::ImageError::IoError(io) => VideoError::io(path, &io),
        other => VideoError::Decode {
            path: path.to_path_buf(),
            message: other.to_string(),
        },
    }
}

fn frames_of<'a>(path: &Path, frames: image::Frames<'a>) -> Result<DecodedImage, VideoError> {
    let mut out = Vec::new();
    for f in frames {
        let f = f.map_err(|e| map_err(path, e))?;
        let delay = std::time::Duration::from(f.delay());
        let delay = TimeUs(i64::try_from(delay.as_micros()).unwrap_or(i64::MAX));
        let delay = if delay < MIN_FRAME_DELAY {
            DEFAULT_FRAME_DELAY
        } else {
            delay
        };
        let buf = f.into_buffer();
        let (w, h) = buf.dimensions();
        let img = rgba_image(w, h, buf.into_raw()).ok_or_else(|| VideoError::Decode {
            path: path.to_path_buf(),
            message: "frame size mismatch".into(),
        })?;
        out.push((Texture::new(img), delay));
    }
    let size = out
        .first()
        .map(|(t, _)| t.size())
        .ok_or_else(|| VideoError::Decode {
            path: path.to_path_buf(),
            message: "animation has no frames".into(),
        })?;
    Ok(DecodedImage { frames: out, size })
}

/// Decodes a file (blocking; called on a background thread).
pub fn decode_file(path: &Path) -> Result<DecodedImage, VideoError> {
    let bytes = std::fs::read(path).map_err(|e| VideoError::io(path, &e))?;
    let format = image::guess_format(&bytes).map_err(|e| map_err(path, e))?;
    let err = |e| map_err(path, e);
    let anim = match format {
        ImageFormat::Gif => Some(
            image::codecs::gif::GifDecoder::new(Cursor::new(&bytes))
                .map_err(err)?
                .into_frames(),
        ),
        ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(Cursor::new(&bytes)).map_err(err)?;
            if d.is_apng().map_err(err)? {
                Some(d.apng().map_err(err)?.into_frames())
            } else {
                None
            }
        }
        ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(Cursor::new(&bytes)).map_err(err)?;
            d.has_animation().then(|| d.into_frames())
        }
        _ => None,
    };
    if let Some(frames) = anim {
        return frames_of(path, frames);
    }
    let img = image::load_from_memory_with_format(&bytes, format)
        .map_err(err)?
        .into_rgba8();
    let (w, h) = img.dimensions();
    let img = rgba_image(w, h, img.into_raw()).ok_or_else(|| VideoError::Decode {
        path: path.to_path_buf(),
        message: "image size mismatch".into(),
    })?;
    Ok(DecodedImage {
        frames: vec![(Texture::new(img), TimeUs::ZERO)],
        size: (w, h),
    })
}

/// An image layer source. Animations loop forever (GIF semantics).
#[derive(Debug)]
pub struct ImageSource {
    rx: Option<Receiver<DecodeResult>>,
    image: Option<Arc<DecodedImage>>,
    failed: Option<VideoError>,
    timeline: Timeline,
}

impl ImageSource {
    pub fn open(cache: &Arc<ImageCache>, path: &Path) -> Self {
        Self {
            rx: Some(cache.request(path)),
            image: None,
            failed: None,
            timeline: Timeline::new(TimeUs::ZERO, None, LoopMode::Forever),
        }
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(Ok(img)) => {
                self.timeline.set_duration(Some(img.total_duration()));
                self.image = Some(img);
                self.rx = None;
            }
            Ok(Err(e)) => {
                self.failed = Some(e);
                self.rx = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.failed = Some(VideoError::ShutDown);
                self.rx = None;
            }
        }
    }
}

impl VideoSource for ImageSource {
    fn status(&mut self) -> SourceStatus {
        self.poll();
        match (&self.image, &self.failed) {
            (Some(_), _) => SourceStatus::Ready,
            (None, Some(e)) => SourceStatus::Failed(e.clone()),
            (None, None) => SourceStatus::Loading,
        }
    }
    fn info(&self) -> Option<SourceInfo> {
        self.image.as_ref().map(|i| SourceInfo {
            size: i.size,
            duration: i.is_animated().then(|| i.total_duration()),
            fps: None,
            has_audio: false,
        })
    }
    fn play(&mut self, now: TimeUs) {
        self.timeline.play(now);
    }
    fn pause(&mut self, now: TimeUs) {
        self.timeline.pause(now);
    }
    fn seek(&mut self, position: TimeUs, now: TimeUs) {
        self.timeline.seek(position, now);
    }
    fn frame_at(&mut self, now: TimeUs) -> Option<Texture> {
        self.poll();
        let img = self.image.as_ref()?;
        if !img.is_animated() {
            return img.frames.first().map(|(t, _)| t.clone());
        }
        let pos = self.timeline.locate(now).position;
        let mut acc = TimeUs::ZERO;
        for (t, d) in &img.frames {
            acc = acc + *d;
            if pos < acc {
                return Some(t.clone());
            }
        }
        img.frames.last().map(|(t, _)| t.clone())
    }
    fn position(&self, now: TimeUs) -> Option<TimeUs> {
        self.image
            .as_ref()
            .filter(|i| i.is_animated())
            .map(|_| self.timeline.locate(now).position)
    }
    fn remaining(&self, _now: TimeUs) -> Option<TimeUs> {
        None
    }
    fn is_finished(&self, _now: TimeUs) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod tests;

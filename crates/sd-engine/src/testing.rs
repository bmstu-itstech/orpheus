//! Fake engines with virtual time (§19.1 "integration tests with stubs"). Public so that the
//! app and other crates can run whole-show scenarios without devices.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sd_core::clock::{ManualClock, TimeSource};
use sd_core::engines::*;
use sd_model::TimeUs;
use sd_model::command::TestSignal;
use sd_model::entities::{Asset, Buses, Outputs, Screen};
use sd_model::ids::{AssetId, BusId, ScreenId};

use crate::MediaResolver;

/// What happened, for assertions.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Start {
        voice: VoiceId,
        path: PathBuf,
        bus: BusId,
        at: Option<TimeUs>,
        fade_in: TimeUs,
        gain_db: f32,
        clock_locked: bool,
    },
    Stop {
        voice: VoiceId,
        fade: TimeUs,
    },
    Pause(VoiceId),
    Resume(VoiceId),
    Seek(VoiceId, TimeUs),
    VoiceGain(VoiceId, f32),
    Preload(PathBuf),
    BusGain {
        bus: BusId,
        db: f32,
        ramp: TimeUs,
    },
    BusMute(BusId, bool),
    Show {
        slot: LayerSlot,
        content: String,
    },
    Clear(LayerSlot),
    Prepare(LayerSlot),
    VideoPause(LayerSlot),
    VideoResume(LayerSlot),
    VideoSeek(LayerSlot, TimeUs),
    Opacity {
        slot: LayerSlot,
        value: f32,
    },
    Blackout(ScreenId, bool),
    Freeze(ScreenId, bool),
    TestPattern(ScreenId, bool),
    DocOpen(AssetId),
    RenderPage(AssetId, u32),
}

pub type CallLog = Arc<Mutex<Vec<Call>>>;

fn log(l: &CallLog, c: Call) {
    l.lock().unwrap_or_else(|e| e.into_inner()).push(c);
}

#[derive(Debug, Clone)]
struct FakeVoice {
    path: PathBuf,
    bus: BusId,
    starts_at: TimeUs,
    file_start: TimeUs,
    end: TimeUs,
    paused_at: Option<TimeUs>,
    paused_total: TimeUs,
    stop_at: Option<TimeUs>,
    looping: bool,
}

/// Fake audio engine: voices "play" in virtual time; durations configured per path.
#[derive(Debug)]
pub struct FakeAudio {
    pub clock: ManualClock,
    pub calls: CallLog,
    durations: Arc<Mutex<HashMap<PathBuf, TimeUs>>>,
    voices: BTreeMap<VoiceId, FakeVoice>,
    next_id: u64,
    pub default_duration: TimeUs,
}

impl FakeAudio {
    pub fn new(clock: ManualClock, calls: CallLog) -> Self {
        Self {
            clock,
            calls,
            durations: Arc::default(),
            voices: BTreeMap::new(),
            next_id: 1,
            default_duration: TimeUs::from_secs(10),
        }
    }
    pub fn durations(&self) -> Arc<Mutex<HashMap<PathBuf, TimeUs>>> {
        Arc::clone(&self.durations)
    }
    fn file_duration(&self, p: &Path) -> TimeUs {
        self.durations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(p)
            .copied()
            .unwrap_or(self.default_duration)
    }
    fn pos(&self, v: &FakeVoice) -> TimeUs {
        let now = v.paused_at.unwrap_or_else(|| self.clock.now());
        let played = (now - v.starts_at - v.paused_total).clamp_non_negative();
        v.file_start + played
    }
    /// Voices currently alive (for assertions).
    pub fn alive(&self) -> Vec<(VoiceId, PathBuf, BusId)> {
        self.voices
            .iter()
            .map(|(k, v)| (*k, v.path.clone(), v.bus.clone()))
            .collect()
    }
}

impl AudioEngine for FakeAudio {
    fn configure(&mut self, _b: &Buses, _o: &Outputs) -> Result<(), EngineError> {
        Ok(())
    }
    fn preload(&mut self, spec: &VoiceSpec) -> Result<(), EngineError> {
        log(&self.calls, Call::Preload(spec.path.clone()));
        Ok(())
    }
    fn unload(&mut self, _p: &Path) {}
    fn start(&mut self, spec: VoiceSpec) -> Result<VoiceId, EngineError> {
        let id = VoiceId(self.next_id);
        self.next_id += 1;
        let now = self.clock.now();
        let end = spec.end.unwrap_or_else(|| self.file_duration(&spec.path));
        log(
            &self.calls,
            Call::Start {
                voice: id,
                path: spec.path.clone(),
                bus: spec.bus.clone(),
                at: spec.at,
                fade_in: spec.fade_in.duration,
                gain_db: spec.gain_db,
                clock_locked: spec.clock_locked,
            },
        );
        self.voices.insert(
            id,
            FakeVoice {
                path: spec.path,
                bus: spec.bus,
                starts_at: spec.at.unwrap_or(now).max(now),
                file_start: spec.start,
                end,
                paused_at: None,
                paused_total: TimeUs::ZERO,
                stop_at: None,
                looping: spec.looping == LoopMode::Forever,
            },
        );
        Ok(id)
    }
    fn stop(&mut self, voice: VoiceId, fade: Ramp) {
        log(
            &self.calls,
            Call::Stop {
                voice,
                fade: fade.duration,
            },
        );
        let now = self.clock.now();
        if let Some(v) = self.voices.get_mut(&voice) {
            let t = now + fade.duration;
            v.stop_at = Some(v.stop_at.map_or(t, |s| s.min(t)));
        }
    }
    fn pause(&mut self, voice: VoiceId, _fade: Ramp) {
        log(&self.calls, Call::Pause(voice));
        let now = self.clock.now();
        if let Some(v) = self.voices.get_mut(&voice) {
            v.paused_at.get_or_insert(now);
        }
    }
    fn resume(&mut self, voice: VoiceId, _fade: Ramp) {
        log(&self.calls, Call::Resume(voice));
        let now = self.clock.now();
        if let Some(v) = self.voices.get_mut(&voice) {
            if let Some(p) = v.paused_at.take() {
                v.paused_total = v.paused_total + (now - p);
            }
        }
    }
    fn seek(&mut self, voice: VoiceId, position: TimeUs) {
        log(&self.calls, Call::Seek(voice, position));
        let now = self.clock.now();
        if let Some(v) = self.voices.get_mut(&voice) {
            v.file_start = position;
            // not started yet: keeps its planned start
            v.starts_at = v.starts_at.max(now);
            v.paused_total = TimeUs::ZERO;
        }
    }
    fn set_voice_gain(&mut self, v: VoiceId, db: f32, _r: Ramp) {
        log(&self.calls, Call::VoiceGain(v, db));
    }
    fn set_bus_gain(&mut self, bus: &BusId, db: f32, ramp: Ramp) {
        log(
            &self.calls,
            Call::BusGain {
                bus: bus.clone(),
                db,
                ramp: ramp.duration,
            },
        );
    }
    fn set_bus_mute(&mut self, bus: &BusId, mute: bool) {
        log(&self.calls, Call::BusMute(bus.clone(), mute));
    }
    fn set_bus_solo(&mut self, _b: &BusId, _s: bool) {}
    fn test_signal(&mut self, _b: &BusId, _s: Option<TestSignal>) {}
    fn position(&self, voice: VoiceId) -> Option<TimeUs> {
        self.voices.get(&voice).map(|v| self.pos(v))
    }
    fn duration(&self, voice: VoiceId) -> Option<TimeUs> {
        self.voices.get(&voice).map(|v| v.end)
    }
    fn is_alive(&self, voice: VoiceId) -> bool {
        self.voices.contains_key(&voice)
    }
    fn poll(&mut self) -> Vec<AudioEvent> {
        let now = self.clock.now();
        let mut done = Vec::new();
        for (id, v) in &self.voices {
            let ended = !v.looping && v.paused_at.is_none() && self.pos(v) >= v.end;
            let stopped = v.stop_at.is_some_and(|s| now >= s);
            if ended || stopped {
                done.push(*id);
            }
        }
        done.into_iter()
            .map(|id| {
                self.voices.remove(&id);
                AudioEvent::VoiceFinished(id)
            })
            .collect()
    }
    fn clock(&self) -> TimeUs {
        self.clock.now()
    }
}

/// A playing fake video: media position = `in_point + (now − origin)` while running.
#[derive(Debug, Clone, Copy)]
struct FakePlay {
    /// Clock time at which the media position is `in_point` (planned start, CLK-03).
    origin: TimeUs,
    in_point: TimeUs,
    paused_at: Option<TimeUs>,
    looping: bool,
}

/// Fake video engine: records calls; videos finish after a configured duration and report
/// a clock-based position (honouring `show_at`, pause, resume and seek).
#[derive(Debug)]
pub struct FakeVideo {
    pub clock: ManualClock,
    pub calls: CallLog,
    pub video_duration: TimeUs,
    playing: HashMap<LayerSlot, FakePlay>,
    pub shown: HashMap<LayerSlot, String>,
    /// Planned start (clock time of the first frame, CLK-03) of the last video per slot;
    /// shared so tests can read it after the engine was boxed.
    pub planned: Arc<Mutex<HashMap<LayerSlot, TimeUs>>>,
}

impl FakeVideo {
    pub fn new(clock: ManualClock, calls: CallLog) -> Self {
        Self {
            clock,
            calls,
            video_duration: TimeUs::from_secs(30),
            playing: HashMap::new(),
            shown: HashMap::new(),
            planned: Arc::default(),
        }
    }

    fn pos(&self, p: &FakePlay) -> TimeUs {
        let now = p.paused_at.unwrap_or_else(|| self.clock.now());
        p.in_point + (now - p.origin).clamp_non_negative()
    }
}

fn describe(c: &LayerContent) -> String {
    match c {
        LayerContent::Video { path, .. } | LayerContent::Image { path } => {
            path.display().to_string()
        }
        LayerContent::Raster { key, .. } => key.clone(),
        LayerContent::Color { rgba } => rgba.clone(),
    }
}

impl VideoEngine for FakeVideo {
    fn configure(&mut self, _s: &[Arc<Screen>], _o: &Outputs) -> Result<(), EngineError> {
        Ok(())
    }
    fn prepare(&mut self, slot: &LayerSlot, _c: &LayerContent) -> Result<(), EngineError> {
        log(&self.calls, Call::Prepare(slot.clone()));
        Ok(())
    }
    fn show(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        t: Transition,
    ) -> Result<(), EngineError> {
        self.show_at(slot, content, t, TimeUs::ZERO)
    }
    fn show_at(
        &mut self,
        slot: &LayerSlot,
        content: LayerContent,
        _t: Transition,
        start_in: TimeUs,
    ) -> Result<(), EngineError> {
        let d = describe(&content);
        log(
            &self.calls,
            Call::Show {
                slot: slot.clone(),
                content: d.clone(),
            },
        );
        if let LayerContent::Video {
            looping, in_point, ..
        } = &content
        {
            self.planned
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(slot.clone(), self.clock.now() + start_in);
            self.playing.insert(
                slot.clone(),
                FakePlay {
                    origin: self.clock.now() + start_in,
                    in_point: *in_point,
                    paused_at: None,
                    looping: *looping == LoopMode::Forever,
                },
            );
        } else {
            self.playing.remove(slot);
        }
        self.shown.insert(slot.clone(), d);
        Ok(())
    }
    fn clear(&mut self, slot: &LayerSlot, _t: Transition) {
        log(&self.calls, Call::Clear(slot.clone()));
        self.playing.remove(slot);
        self.shown.remove(slot);
    }
    fn pause(&mut self, s: &LayerSlot) {
        log(&self.calls, Call::VideoPause(s.clone()));
        let now = self.clock.now();
        if let Some(p) = self.playing.get_mut(s) {
            p.paused_at.get_or_insert(now);
        }
    }
    fn resume(&mut self, s: &LayerSlot) {
        log(&self.calls, Call::VideoResume(s.clone()));
        let now = self.clock.now();
        if let Some(p) = self.playing.get_mut(s) {
            if let Some(at) = p.paused_at.take() {
                // Not started yet when paused → starts now.
                p.origin = if at < p.origin {
                    now
                } else {
                    p.origin + (now - at)
                };
            }
        }
    }
    fn seek(&mut self, s: &LayerSlot, position: TimeUs) {
        log(&self.calls, Call::VideoSeek(s.clone(), position));
        let now = self.clock.now();
        if let Some(p) = self.playing.get_mut(s) {
            let rel = (position - p.in_point).clamp_non_negative();
            let base = p.paused_at.unwrap_or(now).max(p.origin);
            p.origin = base - rel;
            if let Some(at) = p.paused_at.as_mut() {
                *at = base;
            }
        }
    }
    fn set_props(&mut self, _s: &LayerSlot, _p: &LayerProps, _r: Ramp) {}
    fn set_opacity(&mut self, slot: &LayerSlot, opacity: f32, _r: Ramp) {
        log(
            &self.calls,
            Call::Opacity {
                slot: slot.clone(),
                value: opacity,
            },
        );
    }
    fn set_volume(&mut self, _s: &LayerSlot, _v: f32, _r: Ramp) {}
    fn blackout(&mut self, screen: &ScreenId, on: bool, _r: Ramp) {
        log(&self.calls, Call::Blackout(screen.clone(), on));
    }
    fn freeze(&mut self, screen: &ScreenId, on: bool) {
        log(&self.calls, Call::Freeze(screen.clone(), on));
    }
    fn test_pattern(&mut self, screen: &ScreenId, on: bool) {
        log(&self.calls, Call::TestPattern(screen.clone(), on));
    }
    fn position(&self, s: &LayerSlot) -> Option<TimeUs> {
        self.playing.get(s).map(|p| self.pos(p))
    }
    fn poll(&mut self) -> Vec<VideoEvent> {
        let done: Vec<_> = self
            .playing
            .iter()
            .filter(|(_, p)| {
                !p.looping
                    && p.paused_at.is_none()
                    && self.pos(p) >= p.in_point + self.video_duration
            })
            .map(|(s, _)| s.clone())
            .collect();
        done.into_iter()
            .map(|slot| {
                self.playing.remove(&slot);
                VideoEvent::ContentFinished { slot }
            })
            .collect()
    }
}

/// Fake document engine: every document has `pages` pages and notes "Note N".
#[derive(Debug)]
pub struct FakeDocs {
    pub movies: HashMap<(AssetId, u32), (PathBuf, bool)>,
    pending: Vec<DocEvent>,
    pub calls: CallLog,
    pub pages: u32,
    open: HashMap<AssetId, DocInfo>,
}

impl FakeDocs {
    pub fn new(calls: CallLog, pages: u32) -> Self {
        Self {
            movies: HashMap::new(),
            calls,
            pages,
            pending: vec![],
            open: HashMap::new(),
        }
    }
}

impl DocumentEngine for FakeDocs {
    fn page_movie(&self, asset: &AssetId, page: u32) -> Option<(PathBuf, bool)> {
        self.movies.get(&(asset.clone(), page)).cloned()
    }
    // Simulate a PowerPoint edit inserting a slide before the live one.
    fn reload(&mut self, asset: &AssetId, _path: &Path) -> Result<(), EngineError> {
        let info = self.open.get_mut(asset).ok_or(EngineError::UnknownHandle)?;
        let previous_ids = info.slide_ids.clone();
        info.pages += 1;
        info.slide_ids.insert(0, info.pages);
        info.page_sizes.insert(0, (960., 540.));
        info.notes.insert(0, "inserted".into());
        self.pending.push(DocEvent::Reloaded {
            asset: asset.clone(),
            info: info.clone(),
            previous_ids,
        });
        Ok(())
    }
    fn open(&mut self, asset: &AssetId, _p: &Path) -> Result<Option<DocInfo>, EngineError> {
        log(&self.calls, Call::DocOpen(asset.clone()));
        let info = DocInfo {
            slide_ids: (1..=self.pages).collect(),
            pages: self.pages,
            page_sizes: vec![(960.0, 540.0); self.pages as usize],
            notes: (1..=self.pages).map(|i| format!("Note {i}")).collect(),
            warnings: Vec::new(),
        };
        self.open.insert(asset.clone(), info.clone());
        Ok(Some(info))
    }
    fn close(&mut self, asset: &AssetId) {
        self.open.remove(asset);
    }
    fn info(&self, asset: &AssetId) -> Option<DocInfo> {
        self.open.get(asset).cloned()
    }
    fn render_page(
        &mut self,
        asset: &AssetId,
        page: u32,
        _w: u32,
        _h: u32,
    ) -> Result<RgbaImage, EngineError> {
        log(&self.calls, Call::RenderPage(asset.clone(), page));
        Ok(RgbaImage {
            width: 1,
            height: 1,
            pixels: Arc::from(vec![0u8; 4]),
        })
    }
    fn prefetch(&mut self, _a: &AssetId, _p: &[u32], _w: u32, _h: u32) {}
    fn poll(&mut self) -> Vec<DocEvent> {
        std::mem::take(&mut self.pending)
    }
}

/// Resolver that maps every asset to `/media/<path_rel>` and reports configured ones missing.
#[derive(Debug, Default)]
pub struct FakeResolver {
    pub missing: Vec<AssetId>,
}

impl MediaResolver for FakeResolver {
    fn resolve(&self, asset: &Asset) -> Option<PathBuf> {
        (!self.missing.contains(&asset.id))
            .then(|| PathBuf::from("/media").join(&asset.media_ref.path_rel))
    }
}

//! [`sd_ui::UiServices`] implementation: the UI's window onto storage, engines, io-control and
//! the plugin host (§8.8 — sd-ui never links them). All methods may block; the UI calls them
//! from background threads.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sd_core::engines::{DocEvent, DocumentEngine, RgbaImage};
use sd_engine::MediaResolver;
use sd_model::CommandPayload;
use sd_model::entities::{Asset, AssetKind, ControlSource, MappingContext, Probe};
use sd_model::ids::AssetId;
use sd_storage::{AppSettings, MediaRoots, MidiSettings};
use sd_ui::{
    ActionRow, CheckRow, DisplayFact, DocSummary, MidiActivityRow, MidiMonitorRow, MidiPortRow,
    MidiSettingsUi, MidiStatus, PluginRow, RecoveryInfo, UiServices, UiSettings,
};

use crate::AppRuntime;
use crate::midi::MidiControl;
use crate::resolver::ProjectResolver;

/// Owns the running [`AppRuntime`] for the lifetime of the UI.
pub struct AppServices {
    music_jobs: Mutex<MusicJobs>,
    music_wake: std::sync::Condvar,
    music_token: Mutex<String>,
    phone: Mutex<Option<sd_io_control::phone::PhoneRemote>>,
    rt: Mutex<Option<AppRuntime>>,
    core: sd_core::CoreHandle,
    root: PathBuf,
    plugins: Option<Arc<sd_plugin_host::PluginHost>>,
    registries: Arc<sd_core::registry::Registries>,
    warnings: Vec<String>,
    audio_ok: bool,
    wave_jobs: Mutex<std::collections::HashMap<String, Arc<std::sync::atomic::AtomicBool>>>,
    /// Second document engine for Presenter View pages (shares the project cache).
    docs: Mutex<Option<sd_docs::DocsEngine>>,
    debounce: Mutex<sd_io_control::keyboard::Debouncer>,
    midi: Arc<MidiControl>,
}
#[derive(Default)]
struct MusicJobs {
    downloading: std::collections::BTreeMap<String, (String, u64, Option<u64>)>,
    prepared: std::collections::HashMap<String, Asset>,
}

impl std::fmt::Debug for AppServices {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppServices")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl AppServices {
    pub fn new(rt: AppRuntime) -> Self {
        let mut docs_cfg = sd_docs::DocsConfig::new(rt.root.join(".cache").join("docs"));
        docs_cfg.soffice_path = rt.settings.libreoffice_path.clone();
        docs_cfg.poppler_path = rt.settings.poppler_path.clone();
        let docs = sd_docs::DocsEngine::new(docs_cfg).ok();
        let debounce_us = rt
            .core
            .snapshot()
            .project
            .settings
            .clicker_debounce_us
            .as_micros()
            .max(0) as u64;
        Self {
            music_jobs: Default::default(),
            music_wake: Default::default(),
            music_token: Mutex::new(
                std::env::var("ORPHEUS_YANDEX_MUSIC_TOKEN").unwrap_or_default(),
            ),
            phone: Mutex::default(),
            core: rt.core.clone(),
            root: rt.root.clone(),
            plugins: rt.plugins.clone(),
            registries: Arc::clone(&rt.registries),
            audio_ok: !rt
                .warnings
                .iter()
                .any(|w| w.starts_with("audio device unavailable")),
            warnings: rt.warnings.clone(),
            docs: Mutex::new(docs),
            wave_jobs: Mutex::default(),
            debounce: Mutex::new(sd_io_control::keyboard::Debouncer::new(
                Duration::from_micros(debounce_us),
            )),
            midi: Arc::clone(&rt.midi),
            rt: Mutex::new(Some(rt)),
        }
    }

    /// Take the runtime back after the UI has exited (to shut it down).
    pub fn take_runtime(&self) -> Option<AppRuntime> {
        self.phone.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.rt.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn load_settings() -> AppSettings {
        crate::shell::load_settings()
    }

    fn resolver(&self) -> ProjectResolver {
        let settings = Self::load_settings();
        ProjectResolver::new(&self.root, MediaRoots::new(settings.media_roots.clone()))
    }

    fn doc_path(&self, asset: &AssetId) -> Option<PathBuf> {
        let doc = self.core.snapshot();
        let a = doc.asset(asset)?;
        self.resolver().resolve(a)
    }

    /// Open a document in the presenter engine, waiting (bounded) for a PPTX conversion.
    fn ensure_open(
        &self,
        docs: &mut sd_docs::DocsEngine,
        asset: &AssetId,
    ) -> Option<sd_core::engines::DocInfo> {
        if let Some((_, sha)) = asset.as_str().rsplit_once("@revision:") {
            return docs.open_cached_revision(asset, sha);
        }
        if let Some(info) = docs.info(asset) {
            return Some(info);
        }
        let path = self.doc_path(asset)?;
        if let Ok(Some(info)) = docs.open(asset, &path) {
            return Some(info);
        }
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline {
            for ev in docs.poll() {
                match ev {
                    DocEvent::Opened { asset: a, info }
                    | DocEvent::StillsReady { asset: a, info }
                        if &a == asset =>
                    {
                        return Some(info);
                    }
                    DocEvent::Failed { asset: a, .. } if &a == asset => return None,
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

pub(crate) fn probe_file(path: &Path, kind: AssetKind) -> Result<Probe, String> {
    match kind {
        AssetKind::Audio => {
            let i = sd_audio::decode::probe_tags(path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(Probe {
                duration_us: i.duration,
                codec: Some(i.codec),
                channels: Some(i.channels),
                sample_rate: Some(i.sample_rate),
                title: i.title,
                artist: i.artist,
                replay_gain_db: i.replay_gain_track_db.map(f64::from),
                ..Default::default()
            })
        }
        AssetKind::Video | AssetKind::Image => match sd_video::probe(path) {
            Ok(p) => Ok(p.to_model()),
            // Images do not need ffprobe to be usable.
            Err(_) if kind == AssetKind::Image => Ok(Probe::default()),
            Err(e) => Err(format!("{}: {e} — {}", path.display(), e.hint())),
        },
        AssetKind::Pdf | AssetKind::Pptx => Ok(Probe::default()),
        AssetKind::Other => Err(format!(
            "{}: unsupported file type — use audio, video, images, PDF or PPTX",
            path.display()
        )),
    }
}

fn plugin_state(s: &sd_plugin_host::PluginState) -> (&'static str, String) {
    use sd_plugin_host::PluginState as P;
    match s {
        P::Disabled => ("disabled", String::new()),
        P::Loading => ("loading", String::new()),
        P::Active => ("active", String::new()),
        P::Failed(d) => ("failed", d.clone()),
        P::Incompatible(d) => ("incompatible", d.clone()),
        P::Missing => ("missing", String::new()),
        P::NeedsApproval(caps) => ("needs_approval", caps.join(", ")),
    }
}

fn collect_files_recursive(p: &std::path::Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        if let Ok(entries) = std::fs::read_dir(p) {
            let mut sub_entries: Vec<PathBuf> =
                entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
            sub_entries.sort();
            for sub in sub_entries {
                let name = sub.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if name.starts_with('.') || sub.is_symlink() {
                    continue;
                }
                if sub.is_dir() {
                    collect_files_recursive(&sub, out);
                } else {
                    let ext = sub.extension().and_then(|e| e.to_str()).unwrap_or_default();
                    if AssetKind::from_extension(ext) != AssetKind::Other {
                        out.push(sub);
                    }
                }
            }
        }
    } else {
        out.push(p.to_path_buf());
    }
}

impl UiServices for AppServices {
    fn phone_remote(&self, player: &str, stop: bool) -> serde_json::Value {
        use serde_json::json;
        let mut phone = self.phone.lock().unwrap_or_else(|e| e.into_inner());
        if stop {
            phone.take();
            return json!({"stopped":true});
        }
        if let Some(remote) = phone.as_ref() {
            return remote.pairing();
        }
        let rt = self.rt.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rt) = rt.as_ref() else {
            return json!({"error":"Проект закрыт"});
        };
        let doc = self.core.snapshot();
        let pid = doc
            .player(player)
            .or_else(|| doc.players.first())
            .map(|p| p.id.as_str())
            .unwrap_or("")
            .to_owned();
        let slot = rt.telemetry.slot(&format!("player.{pid}"));
        let page = rt.telemetry.slot("presenter.slide");
        let core = self.core.clone();
        match sd_io_control::phone::PhoneRemote::start(
            pid.clone(),
            Arc::new(core.clone()),
            {
                let core = core.clone();
                move |cmd| {
                    if let Some(edit) = crate::midi::persist_edit(&core.snapshot(), cmd) {
                        let _ = core
                            .request(sd_model::Command::new(sd_model::CommandSource::Http, edit));
                    }
                }
            },
            {
                let hub = rt.telemetry.clone();
                move || {
                    let doc = core.snapshot();
                    let p = doc.player(&pid);
                    let status = slot.get();
                    let status = status.as_deref();
                    let track = status
                        .and_then(|s| s["item"].as_str())
                        .and_then(|id| p?.find_item(&sd_model::ids::PlaylistItemId::from_raw(id)))
                        .and_then(|(_, it)| doc.asset(&it.asset))
                        .map(|a| a.display_name());
                    let live = hub.bus_gains.read().unwrap_or_else(|e| e.into_inner());
                    let mut buses: Vec<_> = doc.buses.buses.iter().collect();
                    buses.sort_by_key(|b| b.parent.is_none());
                    let buses=buses.into_iter().map(|b| {
                    let db=live.get(b.id.as_str()).copied().unwrap_or(b.gain_db);
                    json!({"id":b.id,"name":b.name,"pos":sd_ui::fader::db_to_pos(db.into()),"db":sd_ui::fader::db_label(db.into())})
                }).collect::<Vec<_>>();
                    json!({"buses":buses,"track":track,"player":p.is_some(),"state":status.map(|s|&s["state"]),"doc":page.get().as_deref()})
                }
            },
        ) {
            Ok(remote) => {
                let info = remote.pairing();
                *phone = Some(remote);
                info
            }
            Err(error) => json!({"error":error}),
        }
    }
    fn entry_enabled(&self) -> bool {
        self.plugins
            .as_ref()
            .and_then(|h| h.state("org.orpheus.best-entry"))
            .is_some_and(|s| s.is_active())
    }
    fn reserve_audio_job(&self, key: &str) -> Arc<std::sync::atomic::AtomicBool> {
        let token = Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(old) = self
            .wave_jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.into(), token.clone())
        {
            old.store(true, std::sync::atomic::Ordering::Release);
        }
        token
    }
    fn highlights_enabled(&self) -> bool {
        self.plugins
            .as_ref()
            .and_then(|h| h.state("org.orpheus.track-highlights"))
            .is_some_and(|s| s.is_active())
    }

    fn highlights(&self, player: &str, item: &str) -> Vec<[u8; 3]> {
        self.analysis_job(
            player,
            item,
            &self.reserve_audio_job(&format!("analysis:{player}")),
        )
    }
    fn analysis_job(
        &self,
        player: &str,
        item: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Vec<[u8; 3]> {
        use sd_storage::cache::{CacheKey, ContentCache, DEFAULT_CACHE_LIMIT};
        use std::sync::atomic::Ordering;
        let active = || self.highlights_enabled() || self.entry_enabled();
        (|| {
            if item.is_empty() || cancel.load(Ordering::Acquire) || !active() {
                return None;
            }
            let doc = self.core.snapshot();
            let (_, it) = doc
                .player(player)?
                .find_item(&sd_model::ids::PlaylistItemId::from_raw(item))?;
            let asset = doc.asset(&it.asset)?;
            let path = self.resolver().resolve(asset)?;
            let meta = std::fs::metadata(&path).ok()?;
            let stamp = format!(
                "{}:{}:{:?}",
                path.display(),
                meta.len(),
                meta.modified().ok()
            );
            let key = CacheKey::new(
                asset.media_ref.sha256.as_deref().unwrap_or(""),
                "track-features",
                "1",
                &stamp,
                "json",
            );
            let cache = ContentCache::for_project(&self.root, DEFAULT_CACHE_LIMIT);
            let frames = cache
                .get(&key)
                .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= 65536))
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| serde_json::from_slice::<Vec<[f32; 6]>>(&b).ok())
                .filter(|v| !v.is_empty() && v.len() <= 512);
            let frames = match frames {
                Some(v) => v,
                None => {
                    // Also cancel when disabled from another client, even while the
                    // player UI is hidden and no further analysis request arrives.
                    let mut checked = Instant::now();
                    let v = sd_audio::track_features::extract_while(&path, || {
                        if cancel.load(Ordering::Relaxed) {
                            return false;
                        }
                        if checked.elapsed() >= Duration::from_millis(50) {
                            checked = Instant::now();
                            return active();
                        }
                        true
                    })
                    .ok()?;
                    if cancel.load(Ordering::Relaxed) || !active() {
                        return None;
                    }
                    let _ = cache.put(&key, &serde_json::to_vec(&v).ok()?);
                    v
                }
            };
            if cancel.load(Ordering::Relaxed) || !active() {
                return None;
            }
            let host = self.plugins.as_ref()?;
            let mut rows = vec![[0, 0, 0]; frames.len()];
            let mut received = false;
            if self.highlights_enabled()
                && let Some(v) = host.analyze_track("org.orpheus.track-highlights", frames.clone())
            {
                received |= !v.is_empty();
                for (row, r) in rows.iter_mut().zip(v) {
                    row[0] = r[0];
                    row[1] = r[1];
                }
            }
            if !cancel.load(Ordering::Acquire)
                && self.entry_enabled()
                && let Some(v) = host.analyze_track("org.orpheus.best-entry", frames)
            {
                received |= !v.is_empty();
                for (row, r) in rows.iter_mut().zip(v) {
                    row[2] = r[2];
                }
            }
            received.then_some(rows)
        })()
        .unwrap_or_default()
    }
    fn waveform(&self, player: &str, item: &str) -> Vec<u8> {
        self.waveform_progress(player, item, &mut |_| {})
    }
    fn waveform_progress(
        &self,
        player: &str,
        item: &str,
        preview: &mut dyn FnMut(Vec<u8>),
    ) -> Vec<u8> {
        self.waveform_job(player, item, &self.reserve_audio_job(player), preview)
    }
    fn waveform_job(
        &self,
        player: &str,
        item: &str,
        cancel: &std::sync::atomic::AtomicBool,
        preview: &mut dyn FnMut(Vec<u8>),
    ) -> Vec<u8> {
        use sd_storage::cache::{CacheKey, ContentCache, DEFAULT_CACHE_LIMIT};
        if cancel.load(std::sync::atomic::Ordering::Acquire) || item.is_empty() {
            return vec![];
        }
        (|| {
            let doc = self.core.snapshot();
            let (_, it) = doc
                .player(player)?
                .find_item(&sd_model::ids::PlaylistItemId::from_raw(item))?;
            let asset = doc.asset(&it.asset)?;
            let path = self.resolver().resolve(asset)?;
            let meta = std::fs::metadata(&path).ok()?;
            let stamp = format!(
                "{}:{}:{:?}",
                path.display(),
                meta.len(),
                meta.modified().ok()
            );
            let key = CacheKey::new(
                asset.media_ref.sha256.as_deref().unwrap_or(""),
                "waveform-bars",
                "2",
                &stamp,
                "bin",
            );
            let cache = ContentCache::for_project(&self.root, DEFAULT_CACHE_LIMIT);
            if let Some(bytes) = cache
                .get(&key)
                .and_then(|p| std::fs::read(p).ok())
                .filter(|b| !b.is_empty() && b.len() <= 512)
            {
                return Some(bytes);
            }
            let bars = sd_audio::peaks::loudness_bars_progress(&path, cancel, preview).ok()?;
            let _ = cache.put(&key, &bars);
            Some(bars)
        })()
        .unwrap_or_default()
    }
    fn import_files(&self, paths: &[PathBuf]) -> Vec<Result<Asset, String>> {
        use rayon::prelude::*;
        // Shared by concurrent drops; leave cores for audio/video and the Qt thread.
        static READERS: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
        let roots = MediaRoots::new(Self::load_settings().media_roots);
        let mut expanded = Vec::new();
        for p in paths {
            collect_files_recursive(p, &mut expanded);
        }
        let probe_one = |p: &PathBuf| {
            let kind = AssetKind::from_extension(
                &p.extension()
                    .map(|e| e.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            let probe = probe_file(p, kind)?;
            let media_ref = sd_storage::media::media_ref_for(p, &self.root, &roots)
                .map_err(|e| format!("{}: {e}", p.display()))?;
            Ok(Asset {
                id: AssetId::new(),
                kind,
                name: None,
                media_ref,
                probe,
                tags: Vec::new(),
                extra: Default::default(),
            })
        };
        if expanded.len() >= 4
            && let Some(pool) = READERS.get_or_init(|| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(
                        std::thread::available_parallelism()
                            .map_or(2, |n| n.get().saturating_sub(1).clamp(1, 4)),
                    )
                    .thread_name(|i| format!("orpheus-tags-{i}"))
                    .build()
                    .ok()
            })
        {
            pool.install(|| expanded.par_iter().map(probe_one).collect())
        } else {
            expanded.iter().map(probe_one).collect()
        }
    }
    fn yandex_token(&self, value: String) {
        *self.music_token.lock().unwrap_or_else(|e| e.into_inner()) = value.trim().to_owned();
    }
    fn music_downloads(&self) -> Vec<serde_json::Value> {
        self.music_jobs.lock().unwrap_or_else(|e|e.into_inner()).downloading.values().map(|(name,n,total)|
            serde_json::json!({"name":name,"bytes":n,"percent":total.filter(|v|*v>0).map(|t|(100*n/t).min(100))})).collect()
    }
    fn import_yandex_many(&self, links: &[String]) -> Vec<Result<Asset, String>> {
        use rayon::prelude::*;
        links.par_iter().map(|u| self.import_yandex(u)).collect()
    }
    fn music_catalog(
        &self,
        kind: &str,
        q: &str,
        page: usize,
    ) -> Result<Vec<serde_json::Value>, String> {
        if !self
            .plugins
            .as_ref()
            .and_then(|h| h.state(sd_model::entities::Buses::YM_PLUGIN))
            .is_some_and(|s| s.is_active())
        {
            return Err("Плагин выключен".into());
        }
        if kind == "saved" {
            return Ok(self.core.snapshot().library.assets.iter().filter_map(|a|{
                Some(serde_json::json!({"id":a.extra.get("yandexTrackId")?.as_str()?,"title":a.display_name(),"artist":a.probe.artist}))
            }).skip(page.saturating_mul(50)).take(50).collect());
        }
        let token = self
            .music_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        crate::yandex_music::catalog(kind, q, page, &token)
    }
    fn music_prepare(
        &self,
        pid: &str,
        link: &str,
        after: &str,
    ) -> Result<serde_json::Value, String> {
        use sd_model::{
            Command, CommandPayload as C,
            entities::{Playlist, PlaylistItem},
        };
        let a = self.import_yandex(link)?;
        let doc = self.core.snapshot();
        let p = doc.player(pid).ok_or("Плеер закрыт")?;
        let mut edits = vec![];
        let asset = if let Some(existing) = doc
            .library
            .assets
            .iter()
            .find(|x| x.media_ref.path_rel == a.media_ref.path_rel)
        {
            existing.id.clone()
        } else {
            let id = a.id.clone();
            edits.push(C::AssetAdd { asset: a });
            id
        };
        let item = PlaylistItem::new(asset.clone());
        let (pl, id) = if let Some(pl) = p
            .playlists
            .iter()
            .find(|pl| pl.extra.get("musicCatalog") == Some(&serde_json::Value::Bool(true)))
        {
            let at = if after.is_empty() {
                None
            } else {
                Some(
                    pl.items
                        .iter()
                        .position(|i| i.id.as_str() == after)
                        .ok_or("Очередь каталога изменилась")?
                        + 1,
                )
            };
            let existing = match at {
                None => pl.items.iter().find(|i| i.asset == asset),
                Some(i) => pl.items.get(i).filter(|i| i.asset == asset),
            };
            let id = if let Some(i) = existing {
                i.id.clone()
            } else {
                let id = item.id.clone();
                edits.push(C::PlaylistItemsInsert {
                    player: p.id.clone(),
                    playlist: pl.id.clone(),
                    index: at,
                    items: vec![item],
                });
                id
            };
            (pl.id.clone(), id)
        } else {
            if !after.is_empty() {
                return Err("Очередь каталога удалена".into());
            }
            let mut pl = Playlist::new("Яндекс Музыка");
            pl.extra.insert("musicCatalog".into(), true.into());
            let ids = (pl.id.clone(), item.id.clone());
            pl.items.push(item);
            edits.push(C::PlaylistAdd {
                player: p.id.clone(),
                playlist: pl,
                index: None,
            });
            ids
        };
        if !edits.is_empty() {
            self.core
                .request(Command::ui(C::Batch {
                    label: "Яндекс Музыка".into(),
                    commands: edits,
                }))
                .map_err(|e| e.to_string())?;
        }
        Ok(serde_json::json!({"playlist":pl,"item":id}))
    }
    fn import_yandex(&self, link: &str) -> Result<Asset, String> {
        if !self
            .plugins
            .as_ref()
            .and_then(|h| h.state(sd_model::entities::Buses::YM_PLUGIN))
            .is_some_and(|s| s.is_active())
        {
            return Err("Включите плагин Яндекс Музыки".into());
        }
        let token = self
            .music_token
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let id = crate::yandex_music::track_id(link)
            .ok_or("Нужна ссылка на отдельный трек Яндекс Музыки")?;
        if let Some(asset) =
            self.core.snapshot().library.assets.iter().find(|a| {
                a.extra.get("yandexTrackId").and_then(|v| v.as_str()) == Some(id.as_str())
            })
            && self.resolver().resolve(asset).is_some_and(|p| p.is_file())
        {
            return Ok(asset.clone());
        }
        let mut jobs = self.music_jobs.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(asset) = jobs.prepared.get(&id)
                && self.root.join(&asset.media_ref.path_rel).is_file()
            {
                return Ok(asset.clone());
            }
            if jobs.downloading.len() < 4 && !jobs.downloading.contains_key(&id) {
                break;
            }
            jobs = self
                .music_wake
                .wait(jobs)
                .unwrap_or_else(|e| e.into_inner());
        }
        jobs.downloading.insert(id.clone(), (id.clone(), 0, None));
        drop(jobs);
        let result = (|| {
            let t = crate::yandex_music::fetch(&self.root, link, &token, |name, n, total| {
                if let Some(job) = self
                    .music_jobs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .downloading
                    .get_mut(&id)
                {
                    if job.0 != name {
                        job.0 = name.to_owned()
                    }
                    job.1 = n;
                    job.2 = total;
                }
            })?;
            let mut a = self
                .import_files(&[t.path])
                .into_iter()
                .next()
                .ok_or("Не удалось импортировать трек")??;
            a.name = Some(t.title.clone());
            a.probe.title = Some(t.title);
            a.probe.artist = Some(t.artist);
            a.extra.insert("yandexTrackId".into(), t.id.into());
            Ok(a)
        })();
        let mut jobs = self.music_jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.downloading.remove(&id);
        if let Ok(a) = &result {
            jobs.prepared.insert(id, a.clone());
        }
        self.music_wake.notify_all();
        result
    }

    fn page_image(&self, asset: &AssetId, page: u32, max_px: u32) -> Option<RgbaImage> {
        let mut guard = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        let docs = guard.as_mut()?;
        self.ensure_open(docs, asset)?;
        docs.render_page(asset, page.max(1), max_px, max_px).ok()
    }

    fn doc_summary(&self, asset: &AssetId) -> Option<DocSummary> {
        let mut guard = self.docs.lock().unwrap_or_else(|e| e.into_inner());
        let docs = guard.as_mut()?;
        let info = self.ensure_open(docs, asset)?;
        Some(DocSummary {
            handle: asset.to_string(),
            source: self
                .doc_path(&AssetId::from_raw(
                    asset.as_str().split("@revision:").next()?,
                ))
                .and_then(|p| p.canonicalize().ok())
                .filter(|p| {
                    p.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                        matches!(s.to_ascii_lowercase().as_str(), "pptx" | "ppt" | "odp")
                    })
                })
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            pages: info.pages,
            notes: info.notes,
            warnings: info.warnings,
        })
    }

    fn save(&self) -> Result<String, String> {
        let mut guard = self.rt.lock().unwrap_or_else(|e| e.into_inner());
        let rt = guard.as_mut().ok_or("the project is closed")?;
        rt.save()
            .map(|r| format!("{}", r.written.len()))
            .map_err(|e| format!("{e:#}"))
    }

    fn preshow(&self, displays: &[DisplayFact], windowed_outputs: bool) -> Vec<CheckRow> {
        let doc = self.core.snapshot();
        let settings = Self::load_settings();
        let profile = self.root.join(".cache").join("lo-profile");
        let office_info =
            sd_docs::libreoffice::locate(settings.libreoffice_path.as_deref(), &profile).ok();
        let cached = doc
            .library
            .assets
            .iter()
            .filter(|a| a.kind == AssetKind::Pptx)
            .filter(|a| {
                self.resolver().resolve(a).is_some_and(|p| {
                    sd_docs::pptx_cached(
                        &self.root.join(".cache/docs"),
                        &p,
                        office_info.as_ref().map(|i| i.version.as_str()),
                    )
                })
            })
            .map(|a| a.id.clone())
            .collect();
        let env = sd_engine::preshow::Environment {
            audio_device_ok: self.audio_ok,
            audio_device_name: settings
                .audio
                .device
                .clone()
                .unwrap_or_else(|| "default".into()),
            sample_rate: settings.audio.sample_rate,
            buffer_frames: settings.audio.buffer_size,
            displays: displays
                .iter()
                .map(|d| sd_engine::preshow::DisplayInfo {
                    name: d.name.clone(),
                    present: true,
                    resolution: Some((d.width, d.height)),
                })
                .collect(),
            windowed_outputs,
            libreoffice: office_info.map(|i| i.version_line),
            converted_pptx: cached,
            plugins: self
                .plugins
                .as_ref()
                .map(|h| {
                    h.statuses()
                        .into_iter()
                        .map(|s| {
                            let (st, detail) = plugin_state(&s.state);
                            (s.id, st == "active", detail)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            known_cue_kinds: self
                .registries
                .cue_kinds
                .entries()
                .into_iter()
                .map(|(id, _, _)| id)
                .collect(),
        };
        let mut rows: Vec<CheckRow> = sd_engine::preshow::run(&doc, &self.resolver(), &env)
            .into_iter()
            .map(|i| CheckRow {
                id: i.id.to_owned(),
                status: match i.status {
                    sd_engine::preshow::Status::Ok => "ok",
                    sd_engine::preshow::Status::Warning => "warning",
                    sd_engine::preshow::Status::Error => "error",
                }
                .to_owned(),
                title: i.title,
                detail: i.detail,
                fix: i.fix,
            })
            .collect();
        rows.extend(pdf_renderer_row(&doc, &settings, &self.root));
        for issue in crate::resolver::media_issues(&doc, &self.resolver()) {
            rows.retain(|r| !(r.id == "PRE-01" && r.status == "ok"));
            rows.push(CheckRow {
                id: "PRE-01".into(),
                status: "error".into(),
                title: issue.location,
                detail: issue.message,
                fix: None,
            });
        }
        rows
    }

    fn plugins(&self) -> Vec<PluginRow> {
        let doc = self.core.snapshot();
        let Some(host) = &self.plugins else {
            return Vec::new();
        };
        host.statuses()
            .into_iter()
            .map(|s| {
                let (state, detail) = plugin_state(&s.state);
                let enabled = doc
                    .project
                    .plugins
                    .iter()
                    .find(|p| p.id == s.id)
                    .is_some_and(|p| p.enabled);
                PluginRow {
                    id: s.id,
                    name: s.name,
                    version: s.version,
                    kind: s
                        .kind
                        .map(|k| format!("{k:?}").to_lowercase())
                        .unwrap_or_default(),
                    state: state.to_owned(),
                    detail,
                    enabled,
                    requested: s.requested,
                    granted: s.granted,
                    warnings: s.warnings,
                }
            })
            .collect()
    }

    fn audio_devices(&self) -> Vec<String> {
        use sd_audio::AudioBackend;
        sd_audio::CpalBackend::new()
            .devices()
            .map(|v| v.into_iter().map(|d| d.name).collect())
            .unwrap_or_default()
    }

    fn settings(&self) -> UiSettings {
        crate::shell::ui_settings(&Self::load_settings())
    }

    fn set_settings(&self, ui: UiSettings) -> Result<(), String> {
        crate::shell::store_ui_settings(ui)
    }

    fn resolve_key(
        &self,
        key: &str,
        modifiers: &[String],
        context: MappingContext,
    ) -> Option<CommandPayload> {
        let doc = self.core.snapshot();
        let resolver = sd_io_control::MappingResolver::for_document(&doc);
        let mods: Vec<&str> = modifiers.iter().map(String::as_str).collect();
        let src = sd_io_control::mapping::key_source(key, &mods);
        let cmd = resolver.resolve(&src, context)?.clone();
        // DOC-32: debounce clicker navigation (key repeat / bouncing remotes).
        if cmd.kind().starts_with("doc.") {
            let mut d = self.debounce.lock().unwrap_or_else(|e| e.into_inner());
            if !d.accept_at(&format!("{key}+{}", modifiers.join("+")), Instant::now()) {
                return None;
            }
        }
        Some(cmd)
    }

    fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    fn recovery(&self) -> Option<RecoveryInfo> {
        let guard = self.rt.lock().unwrap_or_else(|e| e.into_inner());
        let rt = guard.as_ref()?;
        rt.recovery_pending.then(|| RecoveryInfo {
            message: "unsaved changes from a previous session were found".to_owned(),
        })
    }

    fn recover(&self) -> Result<(), String> {
        let mut guard = self.rt.lock().unwrap_or_else(|e| e.into_inner());
        let rt = guard.as_mut().ok_or("the project is closed")?;
        rt.recover_now().map(|_| ()).map_err(|e| format!("{e:#}"))
    }

    fn cover_art(&self, player: &str, item: &str) -> Option<(String, Vec<u8>)> {
        let doc = self.core.snapshot();
        let (_, it) = doc
            .player(player)?
            .find_item(&sd_model::ids::PlaylistItemId::from_raw(item))?;
        let path = self.resolver().resolve(doc.asset(&it.asset)?)?;
        let cover = sd_audio::probe(&path).ok()?.cover?;
        let mime = cover
            .media_type
            .clone()
            .unwrap_or_else(|| "image/jpeg".to_owned());
        Some((mime, cover.data))
    }
    fn actions(&self) -> Vec<ActionRow> {
        self.registries
            .actions
            .entries()
            .into_iter()
            .map(|(id, _, info)| ActionRow {
                id,
                title: info.title.clone(),
            })
            .collect()
    }

    fn midi_status(&self, ports: bool) -> MidiStatus {
        midi_status(&self.midi, ports)
    }

    fn set_midi_settings(&self, ui: MidiSettingsUi) -> Result<(), String> {
        let s = midi_settings_from_ui(ui);
        let mut all = crate::shell::load_settings();
        all.midi = s.clone();
        let saved = crate::shell::save_settings(&all);
        // Applied even if saving failed (read-only config folder): the show goes on.
        let applied = self.midi.set_settings(s);
        saved.and(applied)
    }

    fn midi_learn(&self, timeout_ms: u64) -> Option<ControlSource> {
        self.midi
            .learn(Duration::from_millis(timeout_ms.min(120_000)))
    }

    fn midi_cancel_learn(&self) {
        self.midi.cancel_learn();
    }

    fn set_control_context(&self, context: MappingContext) {
        self.midi.mappings().set_context(context);
    }

    fn open_midi_setup(&self) -> Result<String, String> {
        open_midi_setup()
    }
}

/// Settings dialog values → stored settings.
pub fn midi_settings_from_ui(ui: MidiSettingsUi) -> MidiSettings {
    let mut channels: Vec<u8> = ui
        .channels
        .into_iter()
        .filter(|c| (1..=16).contains(c))
        .collect();
    channels.sort_unstable();
    channels.dedup();
    MidiSettings {
        enabled: ui.enabled,
        devices: ui
            .devices
            .into_iter()
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty())
            .collect(),
        channels,
        feedback_output: Some(ui.feedback_output.trim().to_owned()).filter(|p| !p.is_empty()),
    }
}

fn midi_settings_to_ui(s: &MidiSettings) -> MidiSettingsUi {
    MidiSettingsUi {
        enabled: s.enabled,
        devices: s.devices.clone(),
        channels: s.channels.clone(),
        feedback_output: s.feedback_output.clone().unwrap_or_default(),
    }
}

fn kind_name(k: sd_model::entities::MidiMessageKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// What the MIDI dialog shows (CTL-44).
pub fn midi_status(midi: &MidiControl, ports: bool) -> MidiStatus {
    let settings = midi.settings();
    let filter = crate::midi::config_for(&settings).filter;
    let mut st = MidiStatus {
        settings: midi_settings_to_ui(&settings),
        error: midi.last_error().unwrap_or_default(),
        ..MidiStatus::default()
    };
    let surface = midi.with_surface(|s| {
        use sd_io_control::ControlSurface;
        let status = s.status();
        let monitor: Vec<MidiMonitorRow> = s
            .monitor()
            .entries()
            .into_iter()
            .map(|e| MidiMonitorRow {
                seq: e.seq,
                device: e.device,
                channel: e.channel,
                kind: kind_name(e.kind),
                number: e.number,
                value: e.value,
                mapping: e.mapping,
                age_ms: e.age_ms,
            })
            .collect();
        let activity: Vec<MidiActivityRow> = s
            .monitor()
            .activity()
            .into_iter()
            .map(|a| MidiActivityRow {
                id: a.id,
                value: a.value,
                age_ms: a.age_ms,
                waiting: a.waiting,
            })
            .collect();
        (status, s.devices(), s.available_inputs(), monitor, activity)
    });
    let (connected, available) = match surface {
        Some((status, connected, available, monitor, activity)) => {
            st.running = status.running;
            st.received = status.received;
            st.errors = status.errors;
            if st.error.is_empty() {
                st.error = status.last_error.unwrap_or_default();
            }
            st.monitor = monitor;
            st.activity = activity;
            (connected, available)
        }
        None => (Vec::new(), Vec::new()),
    };
    st.connected = connected.clone();
    st.ports = ports;
    if ports {
        let mut names = if st.running {
            available
        } else {
            sd_io_control::midi::input_port_names("Orpheus").unwrap_or_default()
        };
        // Configured devices that are not plugged in are listed too (they reconnect).
        for d in &settings.devices {
            if !names.iter().any(|n| n == d) {
                names.push(d.clone());
            }
        }
        st.inputs = names
            .into_iter()
            .map(|name| MidiPortRow {
                connected: connected.contains(&name),
                enabled: filter.device_allowed(&name),
                name,
            })
            .collect();
        st.outputs = sd_io_control::midi::output_port_names("Orpheus")
            .unwrap_or_default()
            .into_iter()
            .filter(|n| !n.starts_with("Orpheus"))
            .collect();
    }
    st
}

/// "Bluetooth / Network MIDI…": macOS opens Audio MIDI Setup; elsewhere a hint.
pub fn open_midi_setup() -> Result<String, String> {
    if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .args(["-a", "Audio MIDI Setup"])
            .spawn()
            .map(|_| "macos".to_owned())
            .map_err(|e| format!("cannot open Audio MIDI Setup: {e}"))
    } else if cfg!(target_os = "windows") {
        Ok("windows".to_owned())
    } else {
        Ok("linux".to_owned())
    }
}

/// PRE-04 (documents): which PDF renderer draws PDF/PPTX pages — PDFium, or the poppler CLI
/// fallback (ADR 0010) — or that none is available. Only for projects with documents.
fn pdf_renderer_row(
    doc: &sd_model::Document,
    settings: &AppSettings,
    root: &Path,
) -> Option<CheckRow> {
    let has_docs = doc
        .library
        .assets
        .iter()
        .any(|a| matches!(a.kind, AssetKind::Pdf | AssetKind::Pptx));
    if !has_docs {
        return None;
    }
    let mut cfg = sd_docs::DocsConfig::new(root.join(".cache").join("docs"));
    cfg.poppler_path = settings.poppler_path.clone();
    Some(match sd_docs::detect_pdf_renderer(&cfg) {
        Ok(r) => CheckRow {
            id: "PRE-04".into(),
            status: "ok".into(),
            title: "PDF renderer ready".into(),
            detail: r.detail,
            fix: None,
        },
        Err(e) => CheckRow {
            id: "PRE-04".into(),
            status: "error".into(),
            title: "PDF renderer not available".into(),
            detail: e.to_string(),
            fix: Some("settings.pdf_renderer".into()),
        },
    })
}

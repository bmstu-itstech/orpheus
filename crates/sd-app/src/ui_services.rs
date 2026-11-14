//! [`sd_ui::UiServices`] implementation: the UI's window onto storage, engines, io-control and
//! the plugin host (§8.8 — sd-ui never links them). All methods may block; the UI calls them
//! from background threads.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sd_core::engines::{DocEvent, DocumentEngine, RgbaImage};
use sd_engine::MediaResolver;
use sd_model::CommandPayload;
use sd_model::entities::{Asset, AssetKind, MappingContext, Probe};
use sd_model::ids::AssetId;
use sd_storage::{AppSettings, MediaRoots};
use sd_ui::{
    ActionRow, CheckRow, DisplayFact, DocSummary, PluginRow, RecoveryInfo, UiServices, UiSettings,
};

use crate::AppRuntime;
use crate::resolver::ProjectResolver;

/// Owns the running [`AppRuntime`] for the lifetime of the UI.
pub struct AppServices {
    rt: Mutex<Option<AppRuntime>>,
    core: sd_core::CoreHandle,
    root: PathBuf,
    plugins: Option<Arc<sd_plugin_host::PluginHost>>,
    registries: Arc<sd_core::registry::Registries>,
    warnings: Vec<String>,
    audio_ok: bool,
    /// Second document engine for Presenter View pages (shares the project cache).
    docs: Mutex<Option<sd_docs::DocsEngine>>,
    debounce: Mutex<sd_io_control::keyboard::Debouncer>,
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
            debounce: Mutex::new(sd_io_control::keyboard::Debouncer::new(
                Duration::from_micros(debounce_us),
            )),
            rt: Mutex::new(Some(rt)),
        }
    }

    /// Take the runtime back after the UI has exited (to shut it down).
    pub fn take_runtime(&self) -> Option<AppRuntime> {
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
                    DocEvent::Opened { asset: a, info } if &a == asset => return Some(info),
                    DocEvent::Failed { asset: a, .. } if &a == asset => return None,
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }
}

fn probe_file(path: &Path, kind: AssetKind) -> Result<Probe, String> {
    match kind {
        AssetKind::Audio => {
            let i = sd_audio::probe(path).map_err(|e| format!("{}: {e}", path.display()))?;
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
                if name.starts_with('.') {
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
    fn import_files(&self, paths: &[PathBuf]) -> Vec<Result<Asset, String>> {
        let roots = MediaRoots::new(Self::load_settings().media_roots);
        let mut expanded = Vec::new();
        for p in paths {
            collect_files_recursive(p, &mut expanded);
        }
        expanded
            .iter()
            .map(|p| {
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
            })
            .collect()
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
        let libreoffice =
            sd_docs::libreoffice::locate(settings.libreoffice_path.as_deref(), &profile)
                .ok()
                .map(|i| i.version_line);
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
            libreoffice,
            converted_pptx: Vec::new(),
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
            known_cue_kind: None,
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

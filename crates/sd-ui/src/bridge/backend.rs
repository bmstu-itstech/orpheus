//! `Backend` — the QML singleton every view talks to (P-4: the UI only draws and forwards).
//!
//! * Reads: `stateJson` (global state, see `model::Worker::state_json`) and per-model rows
//!   (`rowsChanged(source, json)` / `rowsOf(source)`), produced by the model worker thread and
//!   marshalled onto the Qt thread with `CxxQtThread::queue`.
//! * High-rate data (meters, player position) is polled by QML timers from the
//!   `TelemetryHub` (`meters()`, `playerStatus()`), never pushed.
//! * Writes: every action becomes a `sd_model::Command` sent from a dedicated command thread
//!   (ordering preserved, the Qt thread never waits for the core); failures come back as
//!   `toast("error", message, hint)` (UI-12). Slow service calls (import, save, pre-show…)
//!   run on short-lived threads and answer with `reply(kind, json)`.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state_json)]
        #[qproperty(QString, language)]
        type Backend = super::BackendRust;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qsignal]
        fn rows_changed(self: Pin<&mut Backend>, source: QString, json: QString);
        #[qsignal]
        fn toast(self: Pin<&mut Backend>, level: QString, message: QString, hint: QString);
        #[qsignal]
        fn reply(self: Pin<&mut Backend>, kind: QString, json: QString);
        #[qsignal]
        fn panic_fired(self: Pin<&mut Backend>);

        #[qinvokable]
        fn rows_of(self: &Backend, source: &QString) -> QString;
        #[qinvokable]
        fn send(self: &Backend, json: &QString);
        #[qinvokable]
        fn set_view(self: &Backend, key: &QString, value: &QString);
        #[qinvokable]
        fn update_cue(self: &Backend, id: &QString, patch: &QString);
        #[qinvokable]
        fn drop_asset_on_cues(self: &Backend, asset: &QString, before: &QString);
        #[qinvokable]
        fn move_cue(self: &Backend, id: &QString, before: &QString);
        #[qinvokable]
        fn remove_cue(self: &Backend, id: &QString);
        #[qinvokable]
        fn add_cue(self: &Backend, kind: &QString, name: &QString, before: &QString);
        #[qinvokable]
        fn add_assets_to_playlist(
            self: &Backend,
            assets: &QString,
            player: &QString,
            playlist: &QString,
        );
        #[qinvokable]
        fn queue_asset(
            self: &Backend,
            asset: &QString,
            player: &QString,
            playlist: &QString,
            index: i32,
        );
        #[qinvokable]
        fn import_urls(self: &Backend, urls: &QString, target: &QString);
        #[qinvokable]
        fn yandex_token(self: &Backend, value: &QString);
        #[qinvokable]
        fn music_downloads(self: &Backend) -> QString;
        #[qinvokable]
        fn import_file_now(self: &Backend, path: &QString) -> QString;
        #[qinvokable]
        fn duplicate_cue(self: &Backend, cue_id: &QString);
        #[qinvokable]
        fn copy_cue(self: &Backend, cue_id: &QString);
        #[qinvokable]
        fn paste_cue(self: &Backend, before_id: &QString);
        #[qinvokable]
        fn has_cue_clipboard(self: &Backend) -> bool;
        #[qinvokable]
        fn duplicate_playlist(self: &Backend, player_id: &QString, playlist_id: &QString);
        #[qinvokable]
        fn duplicate_track(self: &Backend, player: &QString, playlist: &QString, item: &QString);
        #[qinvokable]
        fn create_playlist(self: &Backend, player_id: &QString, name: &QString);
        #[qinvokable]
        fn rename_playlist(
            self: &Backend,
            player_id: &QString,
            playlist_id: &QString,
            name: &QString,
        );
        #[qinvokable]
        fn remove_playlist(self: &Backend, player_id: &QString, playlist_id: &QString);
        #[qinvokable]
        fn sort_playlist(self: &Backend, player: &QString, playlist: &QString, mode: &QString);
        #[qinvokable]
        fn move_playlist_item(
            self: &Backend,
            player_id: &QString,
            playlist_id: &QString,
            item_id: &QString,
            new_index: i32,
        );
        #[qinvokable]
        fn set_player_bus(self: &Backend, player_id: &QString, bus_name: &QString);
        #[qinvokable]
        fn launch_board_column(self: &Backend, col_index: i32);
        #[qinvokable]
        fn create_board(self: &Backend, name: &QString);
        #[qinvokable]
        fn add_board_column(self: &Backend, name: &QString);
        #[qinvokable]
        fn rename_board_column(self: &Backend, col_index: i32, name: &QString);
        #[qinvokable]
        fn remove_board_column(self: &Backend, col_index: i32);
        #[qinvokable]
        fn set_board_cell(
            self: &Backend,
            col_index: i32,
            screen: &QString,
            layer_num: &QString,
            asset_id: &QString,
        );
        #[qinvokable]
        fn add_timer_to_board(
            self: &Backend,
            col_index: i32,
            screen: &QString,
            layer_num: &QString,
            duration_sec: i32,
        );
        #[qinvokable]
        fn clear_board_cell(self: &Backend, col_index: i32, screen: &QString, layer_num: &QString);
        #[qinvokable]
        fn start_quick_timer(self: &Backend, screen: &QString, layer: &QString, duration_sec: i32);
        #[qinvokable]
        fn clear_layer(self: &Backend, screen: &QString, layer: &QString);
        #[qinvokable]
        fn set_bus_gain(self: &Backend, bus: &QString, pos: f64);
        #[qinvokable]
        fn commit_bus_gain(self: &Backend, bus: &QString, pos: f64);
        #[qinvokable]
        fn set_bus_flag(self: &Backend, bus: &QString, flag: &QString, on: bool);
        #[qinvokable]
        fn set_bus_eq(self: &Backend, bus: &QString, eq_json: &QString);
        #[qinvokable]
        fn create_bus(self: &Backend, name: &QString);
        #[qinvokable]
        fn remove_bus(self: &Backend, bus_id: &QString);
        #[qinvokable]
        fn fader_label(self: &Backend, pos: f64) -> QString;
        #[qinvokable]
        fn meters(self: &Backend) -> QString;
        #[qinvokable]
        fn set_spectrum_visible(self: &Backend, visible: bool);
        #[qinvokable]
        fn master_spectrum(self: &Backend) -> QString;
        #[qinvokable]
        fn player_status(self: &Backend, player: &QString) -> QString;
        #[qinvokable]
        fn media_metadata(self: &Backend, player: &QString, item: &QString) -> QString;
        #[qinvokable]
        fn panic_press(self: Pin<&mut Backend>);
        #[qinvokable]
        fn panic_release(self: Pin<&mut Backend>);
        #[qinvokable]
        fn panic_poll(self: Pin<&mut Backend>) -> f64;
        #[qinvokable]
        fn key_pressed(self: &Backend, key: i32, modifiers: i32, area: &QString) -> QString;
        #[qinvokable]
        fn output_present(self: &Backend, output: &QString, present: bool, message: &QString);
        #[qinvokable]
        fn output_size(self: &Backend, output: &QString, width: i32, height: i32);
        #[qinvokable]
        fn save(self: &Backend);
        #[qinvokable]
        fn request(self: &Backend, kind: &QString, arg: &QString);
        #[qinvokable]
        fn set_settings(self: &Backend, json: &QString);
        #[qinvokable]
        fn set_plugin_enabled(self: &Backend, id: &QString, enabled: bool);
        #[qinvokable]
        fn recover(self: &Backend);
        #[qinvokable]
        fn theme_json(self: &Backend) -> QString;
        #[qinvokable]
        fn option(self: &Backend, name: &QString) -> QString;
        #[qinvokable]
        fn frames_presented(self: &Backend) -> f64;
        #[qinvokable]
        fn log(self: &Backend, message: &QString);
        #[qinvokable]
        fn shell_request(self: &Backend, kind: &QString, arg: &QString);
        #[qinvokable]
        fn open_project(self: &Backend, url: &QString, save_first: bool);
        #[qinvokable]
        fn create_project(self: &Backend, url: &QString, save_first: bool);
        #[qinvokable]
        fn open_demo(self: &Backend, save_first: bool);
        #[qinvokable]
        fn set_ui_language(self: Pin<&mut Backend>, code: &QString, persist: bool);
        #[qinvokable]
        fn finish_first_run(self: &Backend);
        #[qinvokable]
        fn cpu_percent(self: Pin<&mut Backend>) -> f64;
        #[qinvokable]
        fn palette(self: &Backend, query: &QString, commands: &QString) -> QString;
        #[qinvokable]
        fn screen_edit(self: &Backend, op: &QString, args: &QString);
        #[qinvokable]
        fn screen_edit_persist(self: &Backend, op: &QString, args: &QString);
        #[qinvokable]
        fn layer_status(self: &Backend, layer: &QString) -> QString;
        #[qinvokable]
        fn preview_info(self: &Backend, screen: &QString) -> QString;
        /// Cue List tabs: new / rename / remove / duplicate / move (`cue_lists::op`).
        #[qinvokable]
        fn cue_list_edit(self: &Backend, op: &QString, args: &QString);
    }

    impl cxx_qt::Threading for Backend {}
    impl cxx_qt::Initialize for Backend {}
}

use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::{Sender, unbounded};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};

use sd_model::ids::{AssetId, OutputId};
use sd_model::{Command, CommandPayload, Document, ErrorCode};

use crate::context::{self, UiContext};
use crate::keys::{KeyArea, UiAction, action_for};
use crate::model::{ModelWorker, UiUpdate, ViewChange};
use crate::panic_gesture::PanicGesture;
use crate::services::{DisplayFact, ShellServices, UiSettings};
use crate::{actions, fader, messages};

type Build = Box<dyn FnOnce(&Document) -> Result<Vec<CommandPayload>, String> + Send>;

enum CmdJob {
    Send(Box<CommandPayload>),
    Build(Build),
    /// Persist a change already applied live by a runtime command (mixer): refusals in Show
    /// mode (SAFE-01) are expected and not reported.
    Persist(Build),
}

pub struct BackendRust {
    state_json: QString,
    language: QString,
    rows: HashMap<String, String>,
    worker: Option<ModelWorker>,
    cmd_tx: Option<Sender<CmdJob>>,
    panic: PanicGesture,
    epoch: Instant,
    /// Last CPU sample `(wall clock, process CPU seconds)` for `cpu_percent`.
    cpu_sample: Option<(Instant, f64)>,
    // Boxed: CxxQtThread is !Unpin, the Rust struct must stay Unpin for rust_mut().
    qt: Option<Box<cxx_qt::CxxQtThread<qobject::Backend>>>,
}

impl Default for BackendRust {
    fn default() -> Self {
        Self {
            state_json: QString::from("{}"),
            language: QString::from(""),
            rows: HashMap::new(),
            worker: None,
            cmd_tx: None,
            panic: PanicGesture::new(500, 400),
            epoch: Instant::now(),
            cpu_sample: None,
            qt: None,
        }
    }
}

fn s(q: &QString) -> String {
    String::from(q)
}

fn ctx() -> Option<Arc<UiContext>> {
    context::get()
}

/// Run `f` on a short-lived thread and deliver `(kind, json)` through `reply`.
fn spawn_reply(
    qt: Option<cxx_qt::CxxQtThread<qobject::Backend>>,
    kind: String,
    f: impl FnOnce() -> Value + Send + 'static,
) {
    let _ = std::thread::Builder::new()
        .name("orpheus-ui-job".into())
        .spawn(move || {
            if matches!(kind.as_str(), "waveform" | "highlights" | "cover") {
                sd_core::scheduling::set_worker_class(sd_core::scheduling::WorkClass::Analysis);
            }
            let v = f().to_string();
            if let Some(qt) = qt {
                let _ = qt.queue(move |b| b.reply(QString::from(&kind), QString::from(&v)));
            }
        });
}

/// Toast from any thread. Text from the core/engines/services is translated here (ADR 0007).
fn toast_from(
    qt: &Option<cxx_qt::CxxQtThread<qobject::Backend>>,
    level: &str,
    msg: String,
    hint: String,
) {
    let (msg, hint) = (messages::tr_ui(&msg), messages::tr_ui(&hint));
    if let Some(qt) = qt {
        let level = level.to_owned();
        let _ = qt.queue(move |b| {
            b.toast(
                QString::from(&level),
                QString::from(&msg),
                QString::from(&hint),
            )
        });
    }
}

impl cxx_qt::Initialize for qobject::Backend {
    fn initialize(mut self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        let lang = crate::current_language();
        self.as_mut().set_language(QString::from(lang));
        // Start phase (no project): only the shell services are available.
        self.as_mut().rust_mut().qt = Some(Box::new(qt.clone()));
        let Some(ctx) = ctx() else {
            return;
        };
        let deliver_qt = qt.clone();
        let worker = ModelWorker::spawn(
            ctx.core.clone(),
            Box::new(move |upd: UiUpdate| {
                let _ = deliver_qt.queue(move |b| b.apply_update(upd));
            }),
        );
        // Command thread: keeps UI actions in order and off the Qt thread.
        let (tx, rx) = unbounded::<CmdJob>();
        let core = ctx.core.clone();
        let cmd_qt = Some(qt.clone());
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-commands".into())
            .spawn(move || {
                for job in rx {
                    let (cmds, quiet) = match job {
                        CmdJob::Send(c) => (Ok(vec![*c]), false),
                        CmdJob::Build(f) => (f(&core.snapshot()), false),
                        CmdJob::Persist(f) => (f(&core.snapshot()), true),
                    };
                    match cmds {
                        Ok(cmds) => {
                            for c in cmds {
                                match core.request(Command::ui(c)) {
                                    Err(e) if quiet && e.code == ErrorCode::ForbiddenInShow => {}
                                    Err(e) => toast_from(&cmd_qt, "error", e.message, e.hint),
                                    Ok(_) => {}
                                }
                            }
                        }
                        Err(msg) => toast_from(&cmd_qt, "error", msg, String::new()),
                    }
                }
            });
        let hold = ctx
            .core
            .snapshot()
            .project
            .settings
            .panic_hold_us
            .as_micros()
            / 1000;
        let mut r = self.as_mut().rust_mut();
        r.panic.set_hold_ms(hold.max(1) as u64);
        r.worker = Some(worker);
        r.cmd_tx = Some(tx);
    }
}

impl qobject::Backend {
    fn apply_update(mut self: Pin<&mut Self>, upd: UiUpdate) {
        for (source, json) in upd.rows {
            self.as_mut()
                .rust_mut()
                .rows
                .insert(source.clone(), json.clone());
            self.as_mut()
                .rows_changed(QString::from(&source), QString::from(&json));
        }
        if let Some(st) = upd.state {
            self.as_mut().set_state_json(QString::from(&st));
        }
        for a in upd.new_alerts {
            let v: Value = serde_json::from_str(&a).unwrap_or(Value::Null);
            let level = v["level"].as_str().unwrap_or("info").to_owned();
            let msg = v["message"].as_str().unwrap_or_default().to_owned();
            let hint = v["hint"].as_str().unwrap_or_default().to_owned();
            self.as_mut().toast(
                QString::from(&level),
                QString::from(&msg),
                QString::from(&hint),
            );
        }
    }

    fn qt(&self) -> Option<cxx_qt::CxxQtThread<qobject::Backend>> {
        self.rust().qt.as_deref().cloned()
    }

    fn job(&self, job: CmdJob) {
        if let Some(tx) = &self.rust().cmd_tx {
            let _ = tx.send(job);
        }
    }

    fn build(
        &self,
        f: impl FnOnce(&Document) -> Result<Vec<CommandPayload>, String> + Send + 'static,
    ) {
        self.job(CmdJob::Build(Box::new(f)));
    }

    fn toast_local(&self, level: &str, msg: String, hint: String) {
        toast_from(&self.qt(), level, msg, hint);
    }

    pub fn rows_of(&self, source: &QString) -> QString {
        self.rust()
            .rows
            .get(&s(source))
            .map(QString::from)
            .unwrap_or_else(|| QString::from("[]"))
    }

    pub fn send(&self, json: &QString) {
        match serde_json::from_str::<CommandPayload>(&s(json)) {
            Ok(c) => self.job(CmdJob::Send(Box::new(c))),
            Err(e) => self.toast_local("error", format!("invalid command: {e}"), String::new()),
        }
    }

    pub fn set_view(&self, key: &QString, value: &QString) {
        if let (Some(w), Some(v)) = (&self.rust().worker, ViewChange::parse(&s(key), &s(value))) {
            w.set_view(v);
        }
    }

    pub fn update_cue(&self, id: &QString, patch: &QString) {
        let (id, patch) = (s(id), s(patch));
        self.build(move |doc| {
            let p: Value = serde_json::from_str(&patch).map_err(|e| e.to_string())?;
            actions::cue_update(doc, &id, &p).map(|c| vec![c])
        });
    }

    pub fn drop_asset_on_cues(&self, asset: &QString, before: &QString) {
        let (asset, before) = (s(asset), s(before));
        self.build(move |doc| {
            let a = doc
                .asset(&AssetId::from_raw(&asset))
                .ok_or_else(|| format!("asset {asset} not found"))?;
            let list = crate::cue_lists::current_id();
            actions::cue_for_asset(doc, list.as_ref(), a, Some(&before)).map(|c| vec![c])
        });
    }

    pub fn move_cue(&self, id: &QString, before: &QString) {
        let (id, before) = (s(id), s(before));
        self.build(move |doc| {
            let b = (!before.is_empty()).then_some(before.as_str());
            actions::cue_move(doc, &id, b).map(|c| vec![c])
        });
    }

    pub fn remove_cue(&self, id: &QString) {
        let id = s(id);
        self.build(move |doc| actions::cue_remove(doc, &id).map(|c| vec![c]));
    }

    pub fn add_cue(&self, kind: &QString, name: &QString, before: &QString) {
        let (kind, name, before) = (s(kind), s(name), s(before));
        self.build(move |doc| {
            let b = (!before.is_empty()).then_some(before.as_str());
            let list = crate::cue_lists::current_id();
            actions::new_cue(doc, list.as_ref(), &kind, &name, b).map(|c| vec![c])
        });
    }

    pub fn add_assets_to_playlist(&self, assets: &QString, player: &QString, playlist: &QString) {
        let (assets, player, playlist) = (s(assets), s(player), s(playlist));
        self.build(move |doc| {
            let ids: Vec<String> = serde_json::from_str(&assets).map_err(|e| e.to_string())?;
            let ids: Vec<AssetId> = ids.into_iter().map(AssetId::from_raw).collect();
            actions::playlist_add(doc, &player, &playlist, &ids).map(|c| vec![c])
        });
    }
    pub fn queue_asset(&self, asset: &QString, player: &QString, playlist: &QString, index: i32) {
        let (asset, player, playlist) = (AssetId::from_raw(s(asset)), s(player), s(playlist));
        self.build(move |doc| {
            actions::queue_assets(
                doc,
                &player,
                &playlist,
                &[asset],
                index.try_into().ok(),
                vec![],
            )
        });
    }

    /// UI-11: files dropped from the OS file manager → probe/import in the background →
    /// `asset.add` (+ cue or playlist items depending on the drop target).
    pub fn yandex_token(&self, value: &QString) {
        if let Some(ctx) = ctx() {
            ctx.services.yandex_token(s(value))
        }
    }
    pub fn music_downloads(&self) -> QString {
        QString::from(
            json!(
                ctx()
                    .map(|c| c.services.music_downloads())
                    .unwrap_or_default()
            )
            .to_string(),
        )
    }
    pub fn import_urls(&self, urls: &QString, target: &QString) {
        let Some(ctx) = ctx() else { return };
        let urls: Vec<String> = serde_json::from_str(&s(urls)).unwrap_or_default();
        let target = s(target);
        let services = Arc::clone(&ctx.services);
        let tx = self.rust().cmd_tx.clone();
        let qt = self.qt();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-import".into())
            .spawn(move || {
                let mut results = Vec::new();
                let mut paths = Vec::new();
                let online = |u: &String| u.starts_with("https://") || u.starts_with("http://");
                for group in urls.chunk_by(|a, b| online(a) == online(b)) {
                    if online(&group[0]) {
                        if !paths.is_empty() {
                            results.extend(services.import_files(&paths));
                            paths.clear()
                        }
                        if target.starts_with("playlist:") || target.starts_with("queue:") {
                            toast_from(
                                &qt,
                                "info",
                                "Загрузка трека Яндекс Музыки…".into(),
                                String::new(),
                            );
                            results.extend(services.import_yandex_many(group));
                        }
                    } else {
                        paths.extend(group.iter().map(|u| path_from_url(u)))
                    }
                }
                if let Some(dir) = target.strip_prefix("library-copy:") {
                    let dest = std::path::Path::new(dir);
                    paths = paths
                        .into_iter()
                        .filter_map(|p| {
                            let directory = p.is_dir();
                            let result = if directory {
                                crate::fsbrowse::copy_dir_to(&p, dest)
                            } else {
                                crate::fsbrowse::copy_file_to(&p, dest)
                            };
                            match result {
                                Ok(p) if !directory => Some(p),
                                Ok(_) => None,
                                Err(e) => {
                                    toast_from(&qt, "warning", e.detail, String::new());
                                    None
                                }
                            }
                        })
                        .collect();
                    if let Some(q) = &qt {
                        let dir = json!(dir).to_string();
                        let _ = q.queue(move |b| {
                            b.reply(QString::from("libraryCopied"), QString::from(&dir))
                        });
                    }
                }
                results.extend(services.import_files(&paths));
                let mut assets = Vec::new();
                for r in results {
                    match r {
                        Ok(a) => assets.push(a),
                        Err(e) => toast_from(&qt, "warning", e, String::new()),
                    }
                }
                if assets.is_empty() {
                    return;
                }
                let n = assets.len();
                let Some(tx) = tx else { return };
                let build: Build = Box::new(move |doc: &Document| {
                    let mut cmds = Vec::new();
                    let mut known: HashMap<_, _> = doc
                        .library
                        .assets
                        .iter()
                        .map(|a| (a.media_ref.path_rel.clone(), a.id.clone()))
                        .collect();
                    let mut additions = Vec::new();
                    let mut assets = assets;
                    for a in &mut assets {
                        if let Some(id) = known.get(&a.media_ref.path_rel) {
                            a.id = id.clone();
                        } else {
                            known.insert(a.media_ref.path_rel.clone(), a.id.clone());
                            additions.push(CommandPayload::AssetAdd { asset: a.clone() });
                        }
                    }
                    if !additions.is_empty() {
                        cmds.push(CommandPayload::Batch {
                            label: format!("import {n} file(s)"),
                            commands: additions,
                        });
                    }
                    if let Some(before) = target.strip_prefix("cues:") {
                        let list = crate::cue_lists::current_id();
                        let at = cmds.len();
                        for a in &assets {
                            if let Ok(c) =
                                actions::cue_for_asset(doc, list.as_ref(), a, Some(before))
                            {
                                cmds.push(c);
                            }
                        }
                        if !before.is_empty() {
                            cmds[at..].reverse();
                        }
                    } else if let Some(rest) = target.strip_prefix("queue:") {
                        let (p, rest) = rest.split_once(':').ok_or("invalid queue target")?;
                        let (pl, pos) = rest.split_once(':').ok_or("invalid queue index")?;
                        let ids: Vec<_> = assets.into_iter().map(|a| a.id).collect();
                        return actions::queue_assets(doc, p, pl, &ids, pos.parse().ok(), cmds);
                    } else if let Some(rest) = target.strip_prefix("playlist:") {
                        let (player, playlist) = rest.split_once(':').unwrap_or((rest, ""));
                        let ids: Vec<AssetId> = assets.iter().map(|a| a.id.clone()).collect();
                        cmds.push(actions::playlist_add(doc, player, playlist, &ids)?);
                    }
                    if cmds.len() > 1 && target.starts_with("playlist:") {
                        Ok(vec![CommandPayload::Batch {
                            label: format!("import {n} track(s)"),
                            commands: cmds,
                        }])
                    } else {
                        Ok(cmds)
                    }
                });
                let _ = tx.send(CmdJob::Build(build));
                toast_from(&qt, "info", format!("imported:{n}"), String::new());
            });
    }

    /// Library folder tree (UI-11): a file dragged out of the tree must carry an asset id like
    /// any library item. Probe it right now (one file; the Qt thread waits for the probe) and
    /// queue `asset.add` — the command thread is FIFO, so the cue/layer/playlist command built
    /// on drop sees the asset. An already imported file returns its existing id. Empty string
    /// on failure (the reason arrives as a toast).
    pub fn import_file_now(&self, path: &QString) -> QString {
        let Some(ctx) = ctx() else {
            return QString::default();
        };
        let p = PathBuf::from(s(path));
        if let Some(a) = ctx.core.snapshot().library.assets.iter().find(|a| {
            a.media_ref
                .path_abs_hint
                .as_deref()
                .is_some_and(|s| std::path::Path::new(s) == p)
        }) {
            return QString::from(a.id.as_str());
        }
        let asset = match ctx.services.import_files(std::slice::from_ref(&p)).pop() {
            Some(Ok(a)) => a,
            Some(Err(e)) => {
                toast_from(&self.qt(), "warning", e, String::new());
                return QString::default();
            }
            None => return QString::default(),
        };
        if let Some(have) = ctx
            .core
            .snapshot()
            .library
            .assets
            .iter()
            .find(|a| a.media_ref.path_rel == asset.media_ref.path_rel)
        {
            return QString::from(have.id.as_str());
        }
        let id = QString::from(asset.id.as_str());
        if let Some(tx) = self.rust().cmd_tx.clone() {
            let build: Build =
                Box::new(move |_doc: &Document| Ok(vec![CommandPayload::AssetAdd { asset }]));
            let _ = tx.send(CmdJob::Build(build));
        }
        id
    }

    pub fn duplicate_cue(&self, cue_id: &QString) {
        let Some(ctx) = ctx() else { return };
        let id = s(cue_id);
        let doc = ctx.core.snapshot();
        match crate::clipboard::cue_duplicate(&doc, &id) {
            Ok(cmd) => self.job(CmdJob::Send(Box::new(cmd))),
            Err(e) => toast_from(&self.qt(), "warning", e, String::new()),
        }
    }

    pub fn copy_cue(&self, cue_id: &QString) {
        let Some(ctx) = ctx() else { return };
        let id = s(cue_id);
        let doc = ctx.core.snapshot();
        match crate::clipboard::cues_copy(&doc, &[id]) {
            Ok(json) => {
                crate::clipboard::set_clipboard_text(&json);
                toast_from(&self.qt(), "ok", "Cue copied".into(), String::new());
            }
            Err(e) => toast_from(&self.qt(), "warning", e, String::new()),
        }
    }

    pub fn paste_cue(&self, before_id: &QString) {
        let Some(ctx) = ctx() else { return };
        let Some(json) = crate::clipboard::get_clipboard_text() else {
            toast_from(
                &self.qt(),
                "warning",
                "Clipboard is empty".into(),
                String::new(),
            );
            return;
        };
        let before = s(before_id);
        let before_opt = if before.is_empty() {
            None
        } else {
            Some(before.as_str())
        };
        let doc = ctx.core.snapshot();
        match crate::clipboard::cues_paste(&doc, &json, before_opt) {
            Ok(cmd) => self.job(CmdJob::Send(Box::new(cmd))),
            Err(e) => toast_from(&self.qt(), "warning", e, String::new()),
        }
    }

    pub fn has_cue_clipboard(&self) -> bool {
        crate::clipboard::has_clipboard_text()
    }

    pub fn duplicate_playlist(&self, player_id: &QString, playlist_id: &QString) {
        let Some(ctx) = ctx() else { return };
        let (player, playlist) = (s(player_id), s(playlist_id));
        let doc = ctx.core.snapshot();
        match crate::clipboard::playlist_duplicate(&doc, &player, &playlist) {
            Ok(cmd) => self.job(CmdJob::Send(Box::new(cmd))),
            Err(e) => toast_from(&self.qt(), "warning", e, String::new()),
        }
    }

    pub fn duplicate_track(&self, player: &QString, playlist: &QString, item: &QString) {
        let (player, playlist, item) = (s(player), s(playlist), s(item));
        self.build(move |doc| {
            let p = doc.player(&player).ok_or("player not found")?;
            let pl = p
                .playlists
                .iter()
                .find(|pl| pl.id.as_str() == playlist)
                .ok_or("playlist not found")?;
            let index = pl
                .items
                .iter()
                .position(|it| it.id.as_str() == item)
                .ok_or("track not found")?;
            let mut copy = pl.items[index].clone();
            copy.id = sd_model::ids::PlaylistItemId::new();
            Ok(vec![CommandPayload::PlaylistItemsInsert {
                player: p.id.clone(),
                playlist: pl.id.clone(),
                index: Some(index + 1),
                items: vec![copy],
            }])
        });
    }

    pub fn create_playlist(&self, player_id: &QString, name: &QString) {
        let (player, name) = (s(player_id), s(name));
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            Ok(vec![actions::playlist_create(doc, &player, &name)?])
        })));
    }

    pub fn rename_playlist(&self, player_id: &QString, playlist_id: &QString, name: &QString) {
        let (player, playlist, name) = (s(player_id), s(playlist_id), s(name));
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            Ok(vec![actions::playlist_rename(
                doc, &player, &playlist, &name,
            )?])
        })));
    }

    pub fn remove_playlist(&self, player_id: &QString, playlist_id: &QString) {
        let (player, playlist) = (s(player_id), s(playlist_id));
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            Ok(vec![actions::playlist_remove(doc, &player, &playlist)?])
        })));
    }

    pub fn sort_playlist(&self, player: &QString, playlist: &QString, mode: &QString) {
        let (p, pl, mode) = (s(player), s(playlist), s(mode));
        self.build(move |doc| actions::playlist_sort(doc, &p, &pl, &mode));
    }

    pub fn move_playlist_item(
        &self,
        player_id: &QString,
        playlist_id: &QString,
        item_id: &QString,
        new_index: i32,
    ) {
        let (player, playlist, item) = (s(player_id), s(playlist_id), s(item_id));
        let idx = if new_index < 0 { 0 } else { new_index as usize };
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            Ok(vec![actions::playlist_item_move(
                doc, &player, &playlist, &item, idx,
            )?])
        })));
    }

    pub fn set_player_bus(&self, player_id: &QString, bus_name: &QString) {
        let (player_id, bus_name) = (s(player_id), s(bus_name));
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            let p = doc
                .player(&player_id)
                .ok_or_else(|| format!("player `{player_id}` not found"))?;
            let bus = doc
                .buses
                .by_name_or_id(&bus_name)
                .ok_or_else(|| format!("bus `{bus_name}` not found"))?;
            let mut updated = (**p).clone();
            updated.bus = bus.name.clone();
            Ok(vec![CommandPayload::PlayerUpdate { player: updated }])
        })));
    }

    pub fn launch_board_column(&self, col_index: i32) {
        if col_index >= 0 {
            self.job(CmdJob::Send(Box::new(CommandPayload::BoardColumnLaunch {
                board: None,
                column: col_index as usize,
            })));
        }
    }

    pub fn create_board(&self, name: &QString) {
        let name = s(name);
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            use sd_model::cue::{Cue, Sequence, SequenceKind, kinds};
            use sd_model::entities::AssetKind;
            let name = if name.trim().is_empty() {
                "Board".to_owned()
            } else {
                name.clone()
            };
            let mut board = Sequence::new(&name, SequenceKind::Board);
            let mut cols: Vec<Cue> = ["Intro", "Scene 1", "Scene 2"]
                .iter()
                .enumerate()
                .map(|(i, n)| Cue::new(kinds::BOARD_COLUMN, n).with_number(&(i + 1).to_string()))
                .collect();
            let first = |k: &dyn Fn(AssetKind) -> bool| {
                doc.library
                    .assets
                    .iter()
                    .find(|a| k(a.kind))
                    .map(|a| a.id.as_str().to_owned())
            };
            let mut put = |col: usize, layer: usize, cue: Result<Cue, String>| {
                if let Ok(mut c) = cue {
                    c.number = format!("{}.{layer}", col + 1);
                    cols[col].children.push(c);
                }
            };
            // Starter content from the library (screen: the project's first one).
            let audio = first(&|k| k == AssetKind::Audio);
            if let Some(a) = &audio {
                put(0, 1, actions::board_cell_for_asset(doc, a, "", 1));
            }
            if let Some(d) = first(&|k| matches!(k, AssetKind::Pdf | AssetKind::Pptx)) {
                put(0, 2, actions::board_cell_for_asset(doc, &d, "", 2));
            }
            if let Some(v) = first(&|k| k == AssetKind::Video) {
                put(1, 1, actions::board_cell_for_asset(doc, &v, "", 1));
            }
            put(1, 2, actions::board_timer_cell(doc, "", 2, 30));
            if let Some(a) = &audio {
                if let Ok(mut c) = actions::board_cell_for_asset(doc, a, "", 1) {
                    c.params["bus"] = serde_json::json!("Music");
                    put(2, 1, Ok(c));
                }
            }
            board.children = cols;
            Ok(vec![CommandPayload::SequenceAdd { sequence: board }])
        })));
    }

    pub fn add_board_column(&self, name: &QString) {
        let name = s(name);
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            let board = doc
                .sequences
                .iter()
                .find(|s| s.kind == sd_model::cue::SequenceKind::Board)
                .ok_or_else(|| "no board sequence found".to_owned())?;
            let next_num = (board.children.len() + 1).to_string();
            let col_name = if name.is_empty() {
                format!("Column {next_num}")
            } else {
                name.clone()
            };
            let cue = sd_model::cue::Cue::new(sd_model::cue::kinds::BOARD_COLUMN, &col_name)
                .with_number(&next_num);
            Ok(vec![CommandPayload::CueInsert {
                sequence: board.id.clone(),
                parent: None,
                index: Some(board.children.len()),
                cue,
            }])
        })));
    }

    /// Rename Board column `col_index` (one undoable `cue.update`).
    pub fn rename_board_column(&self, col_index: i32, name: &QString) {
        let name = s(name);
        let col_idx = col_index.max(0) as usize;
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            Ok(vec![actions::board_column_rename(doc, col_idx, &name)?])
        })));
    }

    /// Delete Board column `col_index` with its cells (one undoable `cue.remove`).
    pub fn remove_board_column(&self, col_index: i32) {
        let col_idx = col_index.max(0) as usize;
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            Ok(vec![actions::board_column_remove(doc, col_idx)?])
        })));
    }

    /// `screen`: the row's screen id (or name; empty = the first screen).
    pub fn set_board_cell(
        &self,
        col_index: i32,
        screen: &QString,
        layer_num: &QString,
        asset_id: &QString,
    ) {
        let (screen, layer_num_str, asset_id) = (s(screen), s(layer_num), s(asset_id));
        let col_idx = col_index.max(0) as usize;
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            let layer = parse_row(&layer_num_str)?;
            let cue = actions::board_cell_for_asset(doc, &asset_id, &screen, layer)?;
            Ok(vec![actions::board_put_cell(
                doc, col_idx, &screen, layer, cue,
            )?])
        })));
    }

    pub fn add_timer_to_board(
        &self,
        col_index: i32,
        screen: &QString,
        layer_num: &QString,
        duration_sec: i32,
    ) {
        let (screen, layer_num_str) = (s(screen), s(layer_num));
        let col_idx = col_index.max(0) as usize;
        let dur = if duration_sec <= 0 {
            30
        } else {
            duration_sec as u32
        };
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            let layer = parse_row(&layer_num_str)?;
            let cue = actions::board_timer_cell(doc, &screen, layer, dur)?;
            Ok(vec![actions::board_put_cell(
                doc, col_idx, &screen, layer, cue,
            )?])
        })));
    }

    pub fn clear_board_cell(&self, col_index: i32, screen: &QString, layer_num: &QString) {
        let (screen, layer_num_str) = (s(screen), s(layer_num));
        let col_idx = col_index.max(0) as usize;
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            let layer = parse_row(&layer_num_str)?;
            Ok(vec![actions::board_clear_cell(
                doc, col_idx, &screen, layer,
            )?])
        })));
    }

    pub fn start_quick_timer(&self, screen: &QString, layer: &QString, duration_sec: i32) {
        let (screen, layer) = (s(screen), s(layer));
        let dur = if duration_sec <= 0 {
            30
        } else {
            duration_sec as u32
        };
        self.job(CmdJob::Send(Box::new(CommandPayload::LayerTimer {
            screen,
            layer,
            duration_sec: dur,
        })));
    }

    pub fn clear_layer(&self, screen: &QString, layer: &QString) {
        let (screen, layer) = (s(screen), s(layer));
        self.job(CmdJob::Send(Box::new(CommandPayload::LayerClear {
            screen,
            layer,
            fade_us: None,
        })));
    }

    pub fn create_bus(&self, name: &QString) {
        let name = s(name).trim().to_string();
        if name.is_empty() {
            return;
        }
        self.job(CmdJob::Build(Box::new(move |doc: &Document| {
            // Players and cues address buses by name: a duplicate would be ambiguous.
            if doc.buses.by_name_or_id(&name).is_some() {
                return Err(format!("a bus named «{name}» already exists"));
            }
            let master_id = doc.buses.master().map(|m| m.id.clone());
            let bus = sd_model::entities::Bus::new(&name, master_id);
            Ok(vec![CommandPayload::BusAdd { bus }])
        })));
    }

    pub fn remove_bus(&self, bus_id: &QString) {
        let id = sd_model::ids::BusId::from_raw(s(bus_id));
        self.job(CmdJob::Build(Box::new(move |_doc: &Document| {
            Ok(vec![CommandPayload::BusRemove { id: id.clone() }])
        })));
    }

    pub fn set_bus_gain(&self, bus: &QString, pos: f64) {
        let db = fader::db_for_command(fader::pos_to_db(pos));
        self.job(CmdJob::Send(Box::new(CommandPayload::BusGain {
            target: s(bus),
            db,
            ramp_us: None,
        })));
    }

    /// Fader released: persist the gain in the project (`bus.update`, one undo step).
    pub fn commit_bus_gain(&self, bus: &QString, pos: f64) {
        let bus = s(bus);
        self.job(CmdJob::Persist(Box::new(move |doc: &Document| {
            Ok(
                actions::bus_update(doc, &bus, actions::BusChange::Fader(pos))?
                    .into_iter()
                    .collect(),
            )
        })));
    }

    /// Mute/solo: applied live (`bus.mute` / `bus.solo`) and persisted (`bus.update`).
    pub fn set_bus_flag(&self, bus: &QString, flag: &QString, on: bool) {
        let target = s(bus);
        let (live, change) = match s(flag).as_str() {
            "mute" => (
                CommandPayload::BusMute {
                    target: target.clone(),
                    on,
                },
                actions::BusChange::Mute(on),
            ),
            "solo" => (
                CommandPayload::BusSolo {
                    target: target.clone(),
                    on,
                },
                actions::BusChange::Solo(on),
            ),
            _ => return,
        };
        self.job(CmdJob::Send(Box::new(live)));
        self.job(CmdJob::Persist(Box::new(move |doc: &Document| {
            Ok(actions::bus_update(doc, &target, change)?
                .into_iter()
                .collect())
        })));
    }

    pub fn set_bus_eq(&self, bus: &QString, eq_json: &QString) {
        let bus = s(bus);
        let raw = s(eq_json);
        let gains: Vec<f32> = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(_) => return,
        };
        let clamped: Vec<f32> = gains.into_iter().map(|g| g.clamp(-12.0, 12.0)).collect();
        self.job(CmdJob::Persist(Box::new(move |doc: &Document| {
            Ok(
                actions::bus_update(doc, &bus, actions::BusChange::Eq(clamped))?
                    .into_iter()
                    .collect(),
            )
        })));
    }

    pub fn fader_label(&self, pos: f64) -> QString {
        QString::from(&fader::db_label(fader::pos_to_db(pos)))
    }

    pub fn set_spectrum_visible(&self, visible: bool) {
        if let Some(ctx) = ctx() {
            ctx.telemetry
                .spectrum_visible
                .store(visible, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn master_spectrum(&self) -> QString {
        let bands = ctx().and_then(|ctx| ctx.telemetry.master_spectrum.get());
        QString::from(
            serde_json::to_string(bands.as_deref().map(Vec::as_slice).unwrap_or_default())
                .unwrap_or_else(|_| "[]".into()),
        )
    }

    /// AUD-52 meters of every bus: `{name: {peakL, peakR, rmsL, rmsR, holdL, holdR, clip}}`
    /// with positions on the meter scale.
    pub fn meters(&self) -> QString {
        let Some(ctx) = ctx() else {
            return QString::from("{}");
        };
        let mut m = serde_json::Map::new();
        for (name, r) in ctx.telemetry.snapshot_meters() {
            m.insert(
                name,
                json!({
                    "peakL": fader::meter_pos(r.peak[0]), "peakR": fader::meter_pos(r.peak[1]),
                    "rmsL": fader::meter_pos(r.rms[0]), "rmsR": fader::meter_pos(r.rms[1]),
                    "holdL": fader::meter_pos(r.peak_hold[0]), "holdR": fader::meter_pos(r.peak_hold[1]),
                    "clip": r.clipped,
                }),
            );
        }
        let gains = ctx
            .telemetry
            .bus_gains
            .read()
            .unwrap_or_else(|e| e.into_inner());
        let positions: serde_json::Map<_, _> = gains
            .iter()
            .map(|(id, db)| (id.clone(), json!(fader::db_to_pos(f64::from(*db)))))
            .collect();
        m.insert("_positions".into(), Value::Object(positions));
        QString::from(&Value::Object(m).to_string())
    }

    /// Player position from telemetry (`player.<id>` slot published by the Show Runner).
    pub fn media_metadata(&self, player: &QString, item: &QString) -> QString {
        let Some(ctx) = ctx() else {
            return QString::from("{}");
        };
        let doc = ctx.core.snapshot();
        let asset = doc
            .player(&s(player))
            .and_then(|p| p.find_item(&sd_model::ids::PlaylistItemId::from_raw(s(item))))
            .and_then(|(_, i)| doc.asset(&i.asset));
        QString::from(asset.map(|a|json!({
            "title": a.probe.title.as_deref().filter(|s|!s.trim().is_empty()).unwrap_or_else(||a.display_name()),
            "artist": a.probe.artist
        })).unwrap_or_default().to_string())
    }

    pub fn player_status(&self, player: &QString) -> QString {
        let Some(ctx) = ctx() else {
            return QString::from("{}");
        };
        let mut v = ctx
            .telemetry
            .slot(&format!("player.{}", s(player)))
            .get()
            .map(|v| (*v).clone())
            .unwrap_or_else(|| json!({}));
        v["highlights"] = json!(ctx.services.highlights_enabled());
        v["entry"] = json!(ctx.services.entry_enabled());
        QString::from(&v.to_string())
    }

    fn now_ms(&self) -> u64 {
        self.rust().epoch.elapsed().as_millis() as u64
    }

    fn fire_panic(self: Pin<&mut Self>) {
        self.job(CmdJob::Send(Box::new(CommandPayload::Panic {
            hard: false,
        })));
        self.panic_fired();
    }

    pub fn panic_press(mut self: Pin<&mut Self>) {
        let now = self.now_ms();
        if self.as_mut().rust_mut().panic.press(now).fire {
            self.fire_panic();
        }
    }

    pub fn panic_release(mut self: Pin<&mut Self>) {
        let now = self.now_ms();
        if self.as_mut().rust_mut().panic.release(now).fire {
            self.fire_panic();
        }
    }

    pub fn panic_poll(mut self: Pin<&mut Self>) -> f64 {
        let now = self.now_ms();
        let st = self.as_mut().rust_mut().panic.poll(now);
        if st.fire {
            self.fire_panic();
        }
        st.progress
    }

    /// Returns the action name handled ("" = not handled, let QML continue).
    pub fn key_pressed(&self, key: i32, modifiers: i32, area: &QString) -> QString {
        let area = KeyArea::parse(&s(area));
        let action = match ctx() {
            Some(c) => action_for(key, modifiers, area, |k, m, cx| {
                c.services.resolve_key(k, m, cx)
            }),
            None => action_for(key, modifiers, area, |_, _, _| None),
        };
        match &action {
            UiAction::Command(c) => self.job(CmdJob::Send(Box::new(c.clone()))),
            UiAction::Undo => self.job(CmdJob::Send(Box::new(CommandPayload::Undo))),
            UiAction::Redo => self.job(CmdJob::Send(Box::new(CommandPayload::Redo))),
            UiAction::StandbyPrev => self.job(CmdJob::Send(Box::new(CommandPayload::StandbyPrev))),
            UiAction::StandbyNext => self.job(CmdJob::Send(Box::new(CommandPayload::StandbyNext))),
            UiAction::Save => self.save(),
            // palette / help / delete-selected need view state: QML handles them.
            _ => {}
        }
        QString::from(action.name())
    }

    pub fn output_present(&self, output: &QString, present: bool, message: &QString) {
        if let Some(w) = &self.rust().worker {
            w.set_view(ViewChange::OutputPresent(s(output), present));
        }
        if let Some(v) = ctx().and_then(|c| c.video_outputs.clone()) {
            v.set_output_present(&OutputId::from_raw(s(output)), present, &s(message));
        }
    }

    pub fn output_size(&self, output: &QString, width: i32, height: i32) {
        if let Some(v) = ctx().and_then(|c| c.video_outputs.clone()) {
            if width > 0 && height > 0 {
                v.set_output_size(&OutputId::from_raw(s(output)), width as u32, height as u32);
            }
        }
    }

    pub fn save(&self) {
        let Some(ctx) = ctx() else { return };
        let services = Arc::clone(&ctx.services);
        let qt = self.qt();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-save".into())
            .spawn(move || match services.save() {
                Ok(m) => toast_from(&qt, "saved", m, String::new()),
                Err(e) => toast_from(
                    &qt,
                    "error",
                    e,
                    "Check free disk space and write permissions of the project folder.".into(),
                ),
            });
    }

    /// Async data for dialogs: `preshow` (arg = displays JSON), `plugins`, `settings`,
    /// `audioDevices`, `docSummary` (arg = asset id), `recovery`, `warnings`.
    pub fn request(&self, kind: &QString, arg: &QString) {
        let Some(ctx) = ctx() else { return };
        let (kind, arg) = (s(kind), s(arg));
        let sv = Arc::clone(&ctx.services);
        let qt = self.qt();
        let k = kind.clone();
        let progress_qt = qt.clone();
        let windowed = ctx.options.windowed_outputs;
        // Reserve in Qt dispatch order, before jobs can start out of order.
        let audio = matches!(k.as_str(), "waveform" | "highlights").then(|| {
            let args: Vec<String> = serde_json::from_str(&arg).unwrap_or_default();
            let player = args.first().cloned().unwrap_or_default();
            let item = args.get(1).cloned().unwrap_or_default();
            let key = if k == "waveform" {
                player.clone()
            } else {
                format!("analysis:{player}")
            };
            (player, item, sv.reserve_audio_job(&key))
        });
        spawn_reply(qt, kind, move || {
            match k.as_str() {
            "preshow" => {
                let displays: Vec<DisplayFact> = serde_json::from_str(&arg).unwrap_or_default();
                let lang = crate::i18n::current();
                let rows: Vec<_> = sv
                    .preshow(&displays, windowed)
                    .into_iter()
                    .map(|mut r| {
                        r.title = messages::tr(lang, &r.title);
                        r.detail = messages::tr(lang, &r.detail);
                        r.fix = r.fix.map(|f| messages::fix_label(lang, &f));
                        r
                    })
                    .collect();
                serde_json::to_value(rows).unwrap_or(Value::Null)
            }
            "plugins" => serde_json::to_value(sv.plugins()).unwrap_or(Value::Null),
            "musicCatalog"|"musicRadioMore"|"musicPrepare"|"musicPrefetch"=>{
                let req:Value=serde_json::from_str(&arg).unwrap_or(Value::Null);
                let string=|key:&str|req[key].as_str().unwrap_or("");
                let page=req["page"].as_u64().unwrap_or(0) as usize;
                let result=match k.as_str(){
                    "musicPrepare"=>sv.music_prepare(string("player"),string("link"),string("after")),
                    "musicPrefetch"=>sv.import_yandex(string("link")).map(|_|Value::Null),
                    _=>sv.music_catalog(string("section"),string("query"),page).map(Value::Array)
                };
                match result{Ok(data)=>json!({"serial":req["serial"],"data":data}),Err(error)=>json!({"serial":req["serial"],"error":error})}
            }
            "phoneRemote" => sv.phone_remote(&arg,false),
            "phoneStop" => sv.phone_remote("",true),
            "settings" => serde_json::to_value(sv.settings()).unwrap_or(Value::Null),
            "audioDevices" => serde_json::to_value(sv.audio_devices()).unwrap_or(Value::Null),
            "libraryDir" => {
                let (dir,token):(String,u64)=serde_json::from_str(&arg).unwrap_or_default();
                match crate::fsbrowse::list_dir(std::path::Path::new(&dir),false){
                    Ok(entries)=>json!({"dir":dir,"token":token,"entries":entries,"error":""}),
                    Err(e)=>json!({"dir":dir,"token":token,"entries":[],"error":e.code,"detail":e.detail})
                }
            }
            "cover" => {
                let (player,item):(String,String)=serde_json::from_str(&arg).unwrap_or_default();
                let url=sv.cover_art(&player,&item).filter(|(_,data)|!data.is_empty() && data.len()<=MAX_COVER_BYTES)
                    .map(|(mime,data)|format!("data:{mime};base64,{}",to_base64(&data))).unwrap_or_default();
                json!({"key":arg,"url":url})
            }
            "waveform" => {
                let (player,item,cancel)=audio.as_ref().expect("reserved waveform job");
                let bars=sv.waveform_job(player,item,cancel,&mut |bars|{
                    let result=json!({"key":arg,"bars":bars}).to_string();
                    if let Some(q)=&progress_qt {let _=q.queue(move |b|b.reply(QString::from("wavePreview"),QString::from(&result)));}
                });
                json!({"key":arg,"bars":bars})
            }
            "highlights" => {
                let (player,item,cancel)=audio.as_ref().expect("reserved analysis job");
                json!({"key":arg,"scores":sv.analysis_job(player,item,cancel)})
            }
            "docSummary" => {
                sv.doc_summary(&AssetId::from_raw(arg)).map_or(Value::Null,|summary|{
                    let url=cxx_qt_lib::QUrl::from_local_file(&QString::from(&summary.source));
                    let source_url=String::from_utf8_lossy(url.to_encoded().as_slice()).into_owned();
                    serde_json::json!({"handle":summary.handle,"notes":summary.notes,"sourceUrl":source_url,"pages":summary.pages,"warnings":summary.warnings})
                })
            }
            "recovery" => serde_json::to_value(sv.recovery()).unwrap_or(Value::Null),
            "warnings" => serde_json::to_value(sv.warnings()).unwrap_or(Value::Null),
            "actions" => serde_json::to_value(sv.actions()).unwrap_or(Value::Null),

            _ => Value::Null,
        }
        });
    }

    /// Save the application settings (works with and without an open project).
    pub fn set_settings(&self, json: &QString) {
        let settings: UiSettings = match serde_json::from_str(&s(json)) {
            Ok(v) => v,
            Err(e) => return self.toast_local("error", e.to_string(), String::new()),
        };
        let save: Box<dyn FnOnce(UiSettings) -> Result<(), String> + Send> =
            match (context::shell(), ctx()) {
                (Some(sh), _) => Box::new(move |v| sh.set_settings(v)),
                (None, Some(c)) => {
                    let sv = Arc::clone(&c.services);
                    Box::new(move |v| sv.set_settings(v))
                }
                (None, None) => return,
            };
        let qt = self.qt();
        let _ = std::thread::Builder::new().spawn(move || match save(settings) {
            Ok(()) => toast_from(&qt, "saved", "settings".into(), String::new()),
            Err(e) => toast_from(&qt, "error", e, String::new()),
        });
    }

    pub fn set_plugin_enabled(&self, id: &QString, enabled: bool) {
        let id = s(id);
        self.build(move |doc| Ok(vec![actions::plugin_set(doc, &id, enabled)]));
    }

    pub fn recover(&self) {
        let Some(ctx) = ctx() else { return };
        let sv = Arc::clone(&ctx.services);
        let qt = self.qt();
        let _ = std::thread::Builder::new().spawn(move || match sv.recover() {
            Ok(()) => toast_from(&qt, "info", "recovered".into(), String::new()),
            Err(e) => toast_from(&qt, "error", e, String::new()),
        });
    }

    pub fn theme_json(&self) -> QString {
        QString::from(&crate::theme::tokens_json())
    }

    /// Start-up options for QML: `screenshot`, `screenshotView`, `windowedOutputs`, `project`.
    pub fn option(&self, name: &QString) -> QString {
        let name = s(name);
        let Some(ctx) = ctx() else {
            return QString::from(&start_option(&name));
        };
        let o = &ctx.options;
        let v = match name.as_str() {
            "screenshot" => o
                .screenshot
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            "screenshotView" => o.screenshot_view.clone(),
            "windowedOutputs" => if o.windowed_outputs { "1" } else { "" }.to_owned(),
            "project" => o.project_path.clone(),
            "version" => env!("CARGO_PKG_VERSION").to_owned(),
            "language" => crate::i18n::current().to_owned(),
            // Diagnostics: log output-window display rates (frame transport measurements).
            "fpsLog" => std::env::var("ORPHEUS_FPS_LOG").unwrap_or_default(),
            // Diagnostics: scripted File → New/Open without the native dialog
            // (`new:<path>` / `open:<path>`), used to test project switching end to end.
            "uiTest" => std::env::var("ORPHEUS_UI_TEST").unwrap_or_default(),
            _ => String::new(),
        };
        QString::from(&v)
    }

    pub fn frames_presented(&self) -> f64 {
        crate::frames::store().presented() as f64
    }

    pub fn log(&self, message: &QString) {
        tracing::info!(target: "orpheus::qml", "{}", s(message));
    }

    /// App-level data (works without a project): `settings`, `audioDevices`, `recent`,
    /// `libreoffice` (arg = path), `pdfRenderer`, `testTone` (arg = device), `projectsFolder`.
    pub fn shell_request(&self, kind: &QString, arg: &QString) {
        let Some(sh) = context::shell() else { return };
        let (kind, arg) = (s(kind), s(arg));
        let k = kind.clone();
        spawn_reply(self.qt(), kind, move || match k.as_str() {
            "settings" => serde_json::to_value(sh.settings()).unwrap_or(Value::Null),
            "audioDevices" => serde_json::to_value(sh.audio_devices()).unwrap_or(Value::Null),
            "recent" => serde_json::to_value(sh.recent_projects()).unwrap_or(Value::Null),
            "libreoffice" => serde_json::to_value(sh.libreoffice(&arg)).unwrap_or(Value::Null),
            "pdfRenderer" => serde_json::to_value(sh.pdf_renderer()).unwrap_or(Value::Null),
            "testTone" => match sh.test_tone(&arg) {
                Ok(()) => json!({"ok": true, "error": ""}),
                Err(e) => json!({"ok": false, "error": messages::tr_ui(&e)}),
            },
            "projectsFolder" => {
                let url = cxx_qt_lib::QUrl::from_local_file(&QString::from(
                    &*sh.projects_folder().to_string_lossy(),
                ));
                json!(String::from_utf8_lossy(url.to_encoded().as_slice()))
            }
            _ => Value::Null,
        });
    }

    /// Run `pick` (open / create a project) in the background; on success the current phase
    /// ends and `sd-app` opens the project (`reply("projectChosen", path)` → QML quits the
    /// event loop). `save_first`: save the open project before leaving it.
    fn choose_project(
        &self,
        save_first: bool,
        pick: impl FnOnce(&dyn ShellServices) -> Result<PathBuf, String> + Send + 'static,
    ) {
        let Some(sh) = context::shell() else { return };
        let services = ctx().map(|c| Arc::clone(&c.services));
        let qt = self.qt();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-project".into())
            .spawn(move || {
                if save_first {
                    if let Some(sv) = &services {
                        if let Err(e) = sv.save() {
                            return toast_from(
                                &qt,
                                "error",
                                e,
                                "Check free disk space and write permissions of the project folder."
                                    .into(),
                            );
                        }
                    }
                }
                match pick(sh.as_ref()) {
                    Ok(path) => {
                        context::request_project(path.clone());
                        if let Some(qt) = &qt {
                            // `reply` payloads are JSON (QML parses every one of them).
                            let p = Value::String(path.display().to_string()).to_string();
                            let _ = qt.queue(move |b| {
                                b.reply(QString::from("projectChosen"), QString::from(&p))
                            });
                        }
                    }
                    Err(e) => toast_from(&qt, "error", e, String::new()),
                }
            });
    }

    pub fn open_project(&self, url: &QString, save_first: bool) {
        let path = path_from_url(&s(url));
        self.choose_project(save_first, move |sh| sh.check_project(&path));
    }

    pub fn create_project(&self, url: &QString, save_first: bool) {
        let path = path_from_url(&s(url));
        self.choose_project(save_first, move |sh| sh.create_project(&path));
    }

    pub fn open_demo(&self, save_first: bool) {
        self.choose_project(save_first, |sh| sh.create_demo());
    }

    /// UI-07: switch the language now (no restart); `persist` also stores it in the settings
    /// (the Settings dialog saves all fields itself). `code` = `ru` | `en` | empty (OS).
    pub fn set_ui_language(mut self: Pin<&mut Self>, code: &QString, persist: bool) {
        let code = s(code);
        let lang =
            crate::i18n::choose_language(None, &code, &crate::bridge::native::system_languages());
        crate::set_language(lang);
        self.as_mut().set_language(QString::from(lang));
        if let Some(sh) = context::shell().filter(|_| persist) {
            let _ = std::thread::Builder::new().spawn(move || {
                let mut st = sh.settings();
                if st.language != code {
                    st.language = code;
                    if let Err(e) = sh.set_settings(st) {
                        tracing::warn!("cannot save the language setting: {e}");
                    }
                }
            });
        }
    }

    /// UI-13: the wizard was completed or skipped.
    pub fn finish_first_run(&self) {
        let Some(sh) = context::shell() else { return };
        let _ = std::thread::Builder::new().spawn(move || {
            if let Err(e) = sh.set_first_run_done() {
                tracing::warn!("cannot save the first-run flag: {e}");
            }
        });
    }

    /// SAFE-03: CPU load of the Orpheus process since the previous call, in percent of all
    /// cores (0…100); −1 if unknown or on the first call.
    pub fn cpu_percent(mut self: Pin<&mut Self>) -> f64 {
        let Some(cpu) = crate::bridge::native::process_cpu_seconds() else {
            return -1.0;
        };
        let now = Instant::now();
        let prev = self.as_mut().rust_mut().cpu_sample.replace((now, cpu));
        let Some((t0, c0)) = prev else {
            return -1.0;
        };
        let wall = now.duration_since(t0).as_secs_f64();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        crate::sysload::cpu_share(cpu - c0, wall, cores)
    }

    /// Command palette (§17.3): fuzzy search over `commands` (menu commands and registry
    /// actions from QML: `[{id, title, hint?, kind?}]`) and the cues of the open project.
    pub fn palette(&self, query: &QString, commands: &QString) -> QString {
        let mut items: Vec<crate::palette::Item> =
            serde_json::from_str(&s(commands)).unwrap_or_default();
        if let Some(c) = ctx() {
            items.extend(crate::palette::cue_items(&c.core.snapshot()));
        }
        let hits = crate::palette::search(&s(query), &items, 30);
        QString::from(&serde_json::to_string(&hits).unwrap_or_else(|_| "[]".into()))
    }
}

impl qobject::Backend {
    fn screen_job(&self, op: &QString, args: &QString, persist: bool) {
        let (op, args) = (s(op), s(args));
        let f: Build = Box::new(move |doc: &Document| {
            let a: Value = serde_json::from_str(&args).map_err(|e| e.to_string())?;
            crate::screen_actions::screen_op(doc, &op, &a)
        });
        self.job(if persist {
            CmdJob::Persist(f)
        } else {
            CmdJob::Build(f)
        });
    }

    pub fn cue_list_edit(&self, op: &QString, args: &QString) {
        let (op, args) = (s(op), s(args));
        self.build(move |doc| {
            let a: Value = serde_json::from_str(&args).map_err(|e| e.to_string())?;
            crate::cue_lists::op(doc, &op, &a)
        });
    }

    /// Screens workspace edit (screen / layer / output / mapping, cue from a layer) — see
    /// `screen_actions::screen_op`. Failures come back as toasts.
    pub fn screen_edit(&self, op: &QString, args: &QString) {
        self.screen_job(op, args, false);
    }

    /// Persist a change already applied live (opacity slider release): refusals in Show mode
    /// are expected and silent, like the mixer faders.
    pub fn screen_edit_persist(&self, op: &QString, args: &QString) {
        self.screen_job(op, args, true);
    }

    /// What plays on a layer (telemetry `layer.<id>` from the Show Runner, ≈ 20 Hz):
    /// `{asset, name, kind, position_us, duration_us, paused, loop, finished, cue}`; `{}` = empty.
    pub fn layer_status(&self, layer: &QString) -> QString {
        let Some(ctx) = ctx() else {
            return QString::from("{}");
        };
        let v = ctx
            .telemetry
            .slot(&format!("layer.{}", s(layer)))
            .get()
            .map(|v| (*v).clone())
            .unwrap_or_else(|| json!({}));
        QString::from(&v.to_string())
    }

    /// Diagnostics of the latest preview frame: `{width, height, mean, lit}` (mean luma 0…255,
    /// share of non-black pixels) — used by the scripted UI test to confirm frames appear.
    pub fn preview_info(&self, screen: &QString) -> QString {
        let img = ctx()
            .and_then(|c| c.video_outputs.clone())
            .and_then(|v| v.preview(&sd_model::ids::ScreenId::from_raw(s(screen))));
        let v = match img {
            Some(i) => {
                let (mean, lit) = crate::screen_actions::image_stats(&i.pixels);
                json!({"width": i.width, "height": i.height, "mean": mean, "lit": lit})
            }
            None => json!({}),
        };
        QString::from(&v.to_string())
    }
}

/// `Backend.option(...)` in the start phase.
fn start_option(name: &str) -> String {
    let Some(o) = context::start() else {
        return String::new();
    };
    match name {
        "screenshot" => o
            .screenshot
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        "startMode" => match o.mode {
            crate::context::StartMode::Wizard => "wizard",
            crate::context::StartMode::Welcome => "welcome",
        }
        .to_owned(),
        "projectHint" => o
            .project_hint
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        "startError" => messages::tr_ui(&o.error),
        "screenshotView" => o.view.clone(),
        "version" => env!("CARGO_PKG_VERSION").to_owned(),
        "language" => crate::i18n::current().to_owned(),
        _ => String::new(),
    }
}

/// A path from QML: `file://` URL (dialogs, drag & drop) or a plain path.
fn path_from_url(u: &str) -> PathBuf {
    let Some(p) = u.strip_prefix("file://") else {
        return PathBuf::from(u);
    };
    #[cfg(windows)]
    if let Some(local) = cxx_qt_lib::QUrl::from(u).to_local_file() {
        return PathBuf::from(local.to_string());
    }
    // Windows: file:///C:/x → C:/x
    let p = match p.as_bytes() {
        [b'/', _, b':', ..] => &p[1..],
        _ => p,
    };
    PathBuf::from(percent_decode(p))
}

/// `%20` etc. in file URLs from drag & drop.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Largest embedded cover art turned into a data URL for the player view.
const MAX_COVER_BYTES: usize = 4 * 1024 * 1024;

/// A Board row number ("1", "2", …) from QML.
fn parse_row(raw: &str) -> Result<usize, String> {
    raw.trim()
        .parse::<usize>()
        .ok()
        .filter(|n| *n >= 1)
        .ok_or_else(|| format!("invalid board row `{raw}`"))
}

fn to_base64(data: &[u8]) -> String {
    const CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(CHARS[(b0 >> 2) as usize] as char);
        out.push(CHARS[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(CHARS[(((b1 & 0xF) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(CHARS[(b2 & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{path_from_url, percent_decode};
    use std::path::PathBuf;

    #[test]
    fn ui_11_file_urls_are_decoded() {
        assert_eq!(percent_decode("/a%20b/%D0%BF.wav"), "/a b/п.wav");
        assert_eq!(percent_decode("/plain%"), "/plain%");
        assert_eq!(percent_decode("/100%дом"), "/100%дом"); // no panic on non-ASCII after %
        assert_eq!(
            path_from_url("file:///Users/a/My%20Show.sdshow"),
            PathBuf::from("/Users/a/My Show.sdshow")
        );
        assert_eq!(path_from_url("file:///C:/x/y"), PathBuf::from("C:/x/y"));
        assert_eq!(path_from_url("/plain/path"), PathBuf::from("/plain/path"));
    }
}

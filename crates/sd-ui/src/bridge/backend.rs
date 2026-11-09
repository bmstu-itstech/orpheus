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
        fn import_urls(self: &Backend, urls: &QString, target: &QString);
        #[qinvokable]
        fn set_bus_gain(self: &Backend, bus: &QString, pos: f64);
        #[qinvokable]
        fn fader_label(self: &Backend, pos: f64) -> QString;
        #[qinvokable]
        fn meters(self: &Backend) -> QString;
        #[qinvokable]
        fn player_status(self: &Backend, player: &QString) -> QString;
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
use sd_model::{Command, CommandPayload, Document};

use crate::context::{self, UiContext};
use crate::keys::{KeyArea, UiAction, action_for};
use crate::model::{ModelWorker, UiUpdate, ViewChange};
use crate::panic_gesture::PanicGesture;
use crate::services::{DisplayFact, UiSettings};
use crate::{actions, fader};

type Build = Box<dyn FnOnce(&Document) -> Result<Vec<CommandPayload>, String> + Send>;

enum CmdJob {
    Send(Box<CommandPayload>),
    Build(Build),
}

pub struct BackendRust {
    state_json: QString,
    language: QString,
    rows: HashMap<String, String>,
    worker: Option<ModelWorker>,
    cmd_tx: Option<Sender<CmdJob>>,
    panic: PanicGesture,
    epoch: Instant,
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
            qt: None,
        }
    }
}

fn s(q: &QString) -> String {
    String::from(q)
}

fn ctx() -> Option<&'static UiContext> {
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
            let v = f().to_string();
            if let Some(qt) = qt {
                let _ = qt.queue(move |b| b.reply(QString::from(&kind), QString::from(&v)));
            }
        });
}

fn toast_from(
    qt: &Option<cxx_qt::CxxQtThread<qobject::Backend>>,
    level: &str,
    msg: String,
    hint: String,
) {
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
        let Some(ctx) = ctx() else {
            return;
        };
        let lang = crate::current_language();
        self.as_mut().set_language(QString::from(lang));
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
                    let cmds = match job {
                        CmdJob::Send(c) => Ok(vec![*c]),
                        CmdJob::Build(f) => f(&core.snapshot()),
                    };
                    match cmds {
                        Ok(cmds) => {
                            for c in cmds {
                                if let Err(e) = core.request(Command::ui(c)) {
                                    toast_from(&cmd_qt, "error", e.message, e.hint);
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
        r.qt = Some(Box::new(qt));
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
            actions::cue_for_asset(doc, a, Some(&before)).map(|c| vec![c])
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
            actions::new_cue(doc, &kind, &name, b).map(|c| vec![c])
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

    /// UI-11: files dropped from the OS file manager → probe/import in the background →
    /// `asset.add` (+ cue or playlist items depending on the drop target).
    pub fn import_urls(&self, urls: &QString, target: &QString) {
        let Some(ctx) = ctx() else { return };
        let urls: Vec<String> = serde_json::from_str(&s(urls)).unwrap_or_default();
        let paths: Vec<PathBuf> = urls
            .iter()
            .filter_map(|u| u.strip_prefix("file://").or(Some(u.as_str())))
            .map(|p| PathBuf::from(percent_decode(p)))
            .collect();
        let target = s(target);
        let services = Arc::clone(&ctx.services);
        let tx = self.rust().cmd_tx.clone();
        let qt = self.qt();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-import".into())
            .spawn(move || {
                let results = services.import_files(&paths);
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
                    let mut cmds = vec![CommandPayload::Batch {
                        label: format!("import {n} file(s)"),
                        commands: assets
                            .iter()
                            .cloned()
                            .map(|asset| CommandPayload::AssetAdd { asset })
                            .collect(),
                    }];
                    // Cue/playlist commands need the assets in the document: build them on
                    // a document that already contains them.
                    let mut next = doc.clone();
                    Arc::make_mut(&mut next.library)
                        .assets
                        .extend(assets.iter().cloned());
                    if let Some(before) = target.strip_prefix("cues:") {
                        let mut before = before.to_owned();
                        for a in assets.iter().rev() {
                            if let Ok(c) = actions::cue_for_asset(&next, a, Some(&before)) {
                                if let CommandPayload::CueInsert { cue, .. } = &c {
                                    before = cue.id.as_str().to_owned();
                                }
                                cmds.push(c);
                            }
                        }
                    } else if let Some(rest) = target.strip_prefix("playlist:") {
                        let (player, playlist) = rest.split_once(':').unwrap_or((rest, ""));
                        let ids: Vec<AssetId> = assets.iter().map(|a| a.id.clone()).collect();
                        cmds.push(actions::playlist_add(&next, player, playlist, &ids)?);
                    }
                    Ok(cmds)
                });
                let _ = tx.send(CmdJob::Build(build));
                toast_from(&qt, "info", format!("imported:{n}"), String::new());
            });
    }

    pub fn set_bus_gain(&self, bus: &QString, pos: f64) {
        let db = fader::db_for_command(fader::pos_to_db(pos));
        self.job(CmdJob::Send(Box::new(CommandPayload::BusGain {
            target: s(bus),
            db,
            ramp_us: None,
        })));
    }

    pub fn fader_label(&self, pos: f64) -> QString {
        QString::from(&fader::db_label(fader::pos_to_db(pos)))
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
        QString::from(&Value::Object(m).to_string())
    }

    /// Player position from telemetry (`player.<id>` slot published by the Show Runner).
    pub fn player_status(&self, player: &QString) -> QString {
        let Some(ctx) = ctx() else {
            return QString::from("{}");
        };
        let v = ctx
            .telemetry
            .slot(&format!("player.{}", s(player)))
            .get()
            .map(|v| (*v).clone())
            .unwrap_or_else(|| json!({}));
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
        if let Some(v) = ctx().and_then(|c| c.video_outputs.as_ref()) {
            v.set_output_present(&OutputId::from_raw(s(output)), present, &s(message));
        }
    }

    pub fn output_size(&self, output: &QString, width: i32, height: i32) {
        if let Some(v) = ctx().and_then(|c| c.video_outputs.as_ref()) {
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
        spawn_reply(qt, kind, move || match k.as_str() {
            "preshow" => {
                let displays: Vec<DisplayFact> = serde_json::from_str(&arg).unwrap_or_default();
                serde_json::to_value(sv.preshow(&displays)).unwrap_or(Value::Null)
            }
            "plugins" => serde_json::to_value(sv.plugins()).unwrap_or(Value::Null),
            "settings" => serde_json::to_value(sv.settings()).unwrap_or(Value::Null),
            "audioDevices" => serde_json::to_value(sv.audio_devices()).unwrap_or(Value::Null),
            "docSummary" => {
                serde_json::to_value(sv.doc_summary(&AssetId::from_raw(arg))).unwrap_or(Value::Null)
            }
            "recovery" => serde_json::to_value(sv.recovery()).unwrap_or(Value::Null),
            "warnings" => serde_json::to_value(sv.warnings()).unwrap_or(Value::Null),
            _ => Value::Null,
        });
    }

    pub fn set_settings(&self, json: &QString) {
        let Some(ctx) = ctx() else { return };
        let settings: UiSettings = match serde_json::from_str(&s(json)) {
            Ok(v) => v,
            Err(e) => return self.toast_local("error", e.to_string(), String::new()),
        };
        let sv = Arc::clone(&ctx.services);
        let qt = self.qt();
        let _ = std::thread::Builder::new().spawn(move || match sv.set_settings(settings) {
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
        let Some(ctx) = ctx() else {
            return QString::from("");
        };
        let o = &ctx.options;
        let v = match s(name).as_str() {
            "screenshot" => o
                .screenshot
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            "screenshotView" => o.screenshot_view.clone(),
            "windowedOutputs" => if o.windowed_outputs { "1" } else { "" }.to_owned(),
            "project" => o.project_path.clone(),
            "version" => env!("CARGO_PKG_VERSION").to_owned(),
            // Diagnostics: log output-window display rates (frame transport measurements).
            "fpsLog" => std::env::var("ORPHEUS_FPS_LOG").unwrap_or_default(),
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
}

/// `%20` etc. in file URLs from drag & drop.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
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

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn ui_11_file_urls_are_decoded() {
        assert_eq!(percent_decode("/a%20b/%D0%BF.wav"), "/a b/п.wav");
        assert_eq!(percent_decode("/plain%"), "/plain%");
    }
}

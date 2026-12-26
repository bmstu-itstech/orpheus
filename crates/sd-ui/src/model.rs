//! The model worker: a background thread that folds core events into a [`RuntimeView`],
//! rebuilds view rows from snapshots (off the Qt thread, UI-01) and delivers only what changed
//! to the Qt side as JSON strings (`UiUpdate`). Bursts of events are coalesced (≤ 30 updates/s).

use std::collections::HashMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use serde_json::{Value, json};

use sd_core::CoreHandle;
use sd_model::event::DeviceStatus;
use sd_model::ids::{CueId, PlayerId, PlaylistId, ScreenId};
use sd_model::{Document, Event};

use crate::rows::{self, ViewParams};
use crate::runtime_view::RuntimeView;

/// A change of view parameters requested by QML.
#[derive(Debug, Clone, PartialEq)]
pub enum ViewChange {
    Player(String),
    Playlist(String),
    PlaylistFilter(String),
    LibraryFilter(String),
    Screen(String),
    SelectCue(String),
    /// Acknowledge the notification centre (critical alerts stay, UI-16).
    ClearAlerts,
    /// The UI opened/closed the window of a display output (VID-03). The engine only reports
    /// *changes*, so the UI records what it reported itself.
    OutputPresent(String, bool),
}

impl ViewChange {
    pub fn parse(key: &str, value: &str) -> Option<Self> {
        let v = value.to_owned();
        Some(match key {
            "player" => Self::Player(v),
            "playlist" => Self::Playlist(v),
            "playlistFilter" => Self::PlaylistFilter(v),
            "libraryFilter" => Self::LibraryFilter(v),
            "screen" => Self::Screen(v),
            "selectedCue" => Self::SelectCue(v),
            "clearAlerts" => Self::ClearAlerts,
            _ => return None,
        })
    }
}

#[derive(Debug)]
enum Request {
    View(ViewChange),
    Shutdown,
}

/// What changed since the last delivery.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UiUpdate {
    /// New global state JSON (see [`state_json`]).
    pub state: Option<String>,
    /// `(source, rows JSON array)` for every model whose rows changed.
    pub rows: Vec<(String, String)>,
    /// Alerts raised since the last update (for toasts), JSON objects.
    pub new_alerts: Vec<String>,
}

impl UiUpdate {
    pub fn is_empty(&self) -> bool {
        self.state.is_none() && self.rows.is_empty() && self.new_alerts.is_empty()
    }
}

/// Handle to the worker thread.
#[derive(Debug)]
pub struct ModelWorker {
    tx: Sender<Request>,
    thread: Option<JoinHandle<()>>,
}

impl ModelWorker {
    pub fn spawn(core: CoreHandle, deliver: Box<dyn Fn(UiUpdate) + Send>) -> Self {
        let (tx, rx) = unbounded();
        let events = core.subscribe();
        let thread = std::thread::Builder::new()
            .name("orpheus-ui-model".into())
            .spawn(move || Worker::new(core).run(events, rx, deliver))
            .ok();
        Self { tx, thread }
    }

    pub fn set_view(&self, change: ViewChange) {
        let _ = self.tx.send(Request::View(change));
    }
}

impl Drop for ModelWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Request::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Debug, Clone)]
struct Job {
    label: String,
    progress: f32,
    error: Option<String>,
}

/// Worker state; public pieces are exercised by unit tests without threads.
pub struct Worker {
    core: CoreHandle,
    pub doc: Arc<Document>,
    pub rt: RuntimeView,
    pub view: ViewParams,
    alerts: Vec<Value>,
    alert_seq: u64,
    new_alerts: Vec<String>,
    jobs: HashMap<String, Job>,
    rows_dirty: bool,
    library_dirty: bool,
    tracks_dirty: bool,
    sent: HashMap<String, String>,
    sent_state: String,
    started: Instant,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker").finish_non_exhaustive()
    }
}

/// Keep at most this many alerts in the notification centre.
const MAX_ALERTS: usize = 200;

fn clock_hms(since: Duration) -> String {
    let s = since.as_secs();
    format!("+{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

impl Worker {
    pub fn new(core: CoreHandle) -> Self {
        let doc = core.snapshot();
        let mut rt = RuntimeView::default();
        for ev in core.runtime_state() {
            rt.apply(&ev);
        }
        Self {
            core,
            doc,
            rt,
            view: ViewParams::default(),
            alerts: Vec::new(),
            alert_seq: 0,
            new_alerts: Vec::new(),
            jobs: HashMap::new(),
            rows_dirty: true,
            library_dirty: true,
            tracks_dirty: true,
            sent: HashMap::new(),
            sent_state: String::new(),
            started: Instant::now(),
        }
    }

    pub fn apply_event(&mut self, ev: &Event) {
        self.rows_dirty |= !matches!(ev, Event::JobProgress { .. });
        match ev {
            Event::DocumentChanged { changes } => {
                let next = self.core.snapshot();
                let library = !Arc::ptr_eq(&next.library, &self.doc.library);
                self.library_dirty |= library;
                self.tracks_dirty |= library
                    || changes.is_empty()
                    || changes.iter().any(|c| {
                        matches!(
                            c,
                            sd_model::event::DocChange::All
                                | sd_model::event::DocChange::Player(_)
                                | sd_model::event::DocChange::Players
                        )
                    });
                self.doc = next;
            }
            Event::RuntimeChanged(r) => {
                self.tracks_dirty |= matches!(
                    r,
                    sd_model::event::RuntimeEvent::PlayerQueue { .. }
                        | sd_model::event::RuntimeEvent::PlayerTrack { .. }
                );
                self.rt.apply(r);
            }
            Event::Alert(a) => {
                self.alert_seq += 1;
                let row = rows::alert_row(a, self.alert_seq, &clock_hms(self.started.elapsed()));
                self.new_alerts.push(row.to_string());
                self.alerts.insert(0, row);
                self.alerts.truncate(MAX_ALERTS);
            }
            Event::JobProgress {
                job,
                label,
                progress,
                done,
                error,
            } => {
                if *done && error.is_none() {
                    self.jobs.remove(job.as_str());
                } else {
                    self.jobs.insert(
                        job.as_str().to_owned(),
                        Job {
                            label: label.clone(),
                            progress: *progress,
                            error: error.clone(),
                        },
                    );
                }
            }
        }
    }

    pub fn apply_view(&mut self, change: ViewChange) {
        self.tracks_dirty |= matches!(
            &change,
            ViewChange::Player(_) | ViewChange::Playlist(_) | ViewChange::PlaylistFilter(_)
        );
        self.library_dirty |= matches!(&change, ViewChange::LibraryFilter(_));
        self.rows_dirty = true;
        let opt = |s: String| (!s.is_empty()).then_some(s);
        match change {
            ViewChange::Player(p) => {
                self.view.player = opt(p).map(PlayerId::from_raw);
                self.view.playlist = None;
            }
            ViewChange::Playlist(p) => self.view.playlist = opt(p).map(PlaylistId::from_raw),
            ViewChange::PlaylistFilter(f) => self.view.playlist_filter = f,
            ViewChange::LibraryFilter(f) => self.view.library_filter = f,
            ViewChange::Screen(s) => self.view.screen = opt(s).map(ScreenId::from_raw),
            ViewChange::SelectCue(c) => self.view.selected_cue = opt(c).map(CueId::from_raw),
            ViewChange::ClearAlerts => self.clear_alerts(),
            ViewChange::OutputPresent(id, present) => {
                let status = if present {
                    DeviceStatus::Ok
                } else {
                    DeviceStatus::Missing
                };
                self.rt
                    .outputs
                    .insert(sd_model::ids::OutputId::from_raw(id), status);
            }
        }
    }

    /// Clear acknowledged alerts (keeps critical ones, UI-16).
    pub fn clear_alerts(&mut self) {
        self.rows_dirty = true;
        self.alerts.retain(|a| a["critical"] == json!(true));
    }

    /// Build every model and return the parts that differ from what was last delivered.
    pub fn diff(&mut self) -> UiUpdate {
        let mut out = UiUpdate::default();
        if std::mem::take(&mut self.rows_dirty) {
            let d = &self.doc;
            let rt = &self.rt;
            let v = &self.view;
            let mut models = vec![
                ("cues", rows::cue_rows(d, rt, v)),
                ("cueLists", crate::cue_lists::list_rows(d, rt)),
                ("board", rows::board_rows(d, rt)),
                ("playlists", rows::playlist_rows(d, v)),
                ("buses", rows::bus_rows(d)),
                ("screens", rows::screen_rows(d, rt)),
                ("layers", rows::layer_rows(d, v)),
                ("outputs", rows::output_rows(d, rt)),
                ("alerts", self.alerts.clone()),
            ];
            if std::mem::take(&mut self.library_dirty) {
                models.push(("assets", rows::asset_rows(d, &v.library_filter)));
            }
            if std::mem::take(&mut self.tracks_dirty) {
                models.push(("queue", rows::queue_rows(d, rt, v)));
                models.push(("playlistItems", rows::playlist_item_rows(d, rt, v)));
            }
            for (name, rows) in models {
                let s = Value::Array(rows).to_string();
                if self.sent.get(name) != Some(&s) {
                    self.sent.insert(name.to_owned(), s.clone());
                    out.rows.push((name.to_owned(), s));
                }
            }
        }
        let st = self.state_json().to_string();
        if st != self.sent_state {
            self.sent_state = st.clone();
            out.state = Some(st);
        }
        out.new_alerts = std::mem::take(&mut self.new_alerts);
        out
    }

    /// Last delivered rows of a model (for late-created views).
    pub fn sent_rows(&self) -> &HashMap<String, String> {
        &self.sent
    }

    /// Global state: modes, standby/next, presenter document, undo, outputs, counters.
    pub fn state_json(&self) -> Value {
        let d = &self.doc;
        let rt = &self.rt;
        let doc_page = rt.presenter().map(|p| {
            let asset = p.asset.as_ref().and_then(|a| d.asset(a));
            json!({
                "target": p.target,
                "edition":p.edition,
                "presentation":asset.is_some_and(|a| a.kind==sd_model::entities::AssetKind::Pptx),
                "asset": p.asset.as_ref().map(|a| a.as_str().to_owned()).unwrap_or_default(),
                "assetName": asset.map(|a| a.display_name().to_owned()).unwrap_or_default(),
                "page": p.page,
                "total": p.total,
                "black": p.black,
                "white": p.white,
            })
        });
        let (mut warn, mut err, mut crit, mut audio) = (0, 0, 0, 0);
        for a in &self.alerts {
            if a["code"].as_str().is_some_and(|c| c.starts_with("audio"))
                && a["level"].as_str() != Some("info")
            {
                audio += 1;
            }
            match a["level"].as_str() {
                Some("warning") => warn += 1,
                Some("error") => err += 1,
                Some("critical") => crit += 1,
                _ => {}
            }
        }
        let display_outputs: Vec<_> = d
            .outputs
            .outputs
            .iter()
            .filter(|o| o.kind == sd_model::entities::OutputKind::Display && o.enabled)
            .collect();
        let video_bad = display_outputs
            .iter()
            .filter(|o| {
                rt.outputs
                    .get(&o.id)
                    .is_some_and(|s| *s != DeviceStatus::Ok)
            })
            .count();
        let player = rows::current_player(d, &self.view).map(|p| {
            let track = rt.players.get(&p.id);
            let item = track.and_then(|t| t.item.as_ref());
            let title = item
                .and_then(|i| p.find_item(i))
                .and_then(|(_, it)| d.asset(&it.asset))
                .map(|a| {
                    a.probe
                        .title
                        .clone()
                        .unwrap_or_else(|| a.display_name().to_owned())
                })
                .unwrap_or_default();
            let mode = rows::current_playlist(p, &self.view)
                .and_then(|pl| serde_json::to_value(pl.mode).ok())
                .unwrap_or(Value::Null);
            json!({
                "id": p.id.as_str(),
                "name": p.name,
                "bus": p.bus.clone(),
                "title": title,
                "playing": track.is_some_and(|t| t.playing),
                "hasTrack": item.is_some(),
                "mode": mode,
                // Same resolution as the item rows, so moves/removals address what is shown.
                "playlist": rows::current_playlist(p, &self.view)
                    .map(|x| x.id.as_str().to_owned())
                    .unwrap_or_default(),
            })
        });
        let jobs: Vec<Value> = self
            .jobs
            .iter()
            .map(|(id, j)| json!({"id": id, "label": j.label, "progress": j.progress, "error": j.error}))
            .collect();
        json!({
            "projectName": d.project.name,
            "appMode": serde_json::to_value(rt.app_mode).unwrap_or(Value::Null),
            "runMode": serde_json::to_value(rt.run_mode).unwrap_or(Value::Null),
            "paused": rt.paused,
            "dirty": rt.dirty,
            "canUndo": rt.can_undo,
            "canRedo": rt.can_redo,
            "undoLabel": rt.undo_label.clone().unwrap_or_default(),
            "redoLabel": rt.redo_label.clone().unwrap_or_default(),
            "next": rows::standby_info(d, rt),
            "active": rows::active_cues(d, rt),
            "doc": doc_page.unwrap_or(Value::Null),
            "selected": rows::inspector_cue(d, &self.view),
            "selectedId": self.view.selected_cue.as_ref().map(|c| c.as_str().to_owned()).unwrap_or_default(),
            "player": player.unwrap_or(Value::Null),
            "playerCount": d.players.len(),
            "screenId": self.view.screen.as_ref().map(|s| s.as_str().to_owned())
                .or_else(|| d.screens.first().map(|s| s.id.as_str().to_owned())).unwrap_or_default(),
            "alerts": {"warning": warn, "error": err, "critical": crit, "total": self.alerts.len()},
            "video": {"outputs": display_outputs.len(), "problems": video_bad},
            "audioProblems": audio,
            "panicHoldMs": d.project.settings.panic_hold_us.as_micros() / 1000,
            "panics": rt.panics,
            "jobs": jobs,
            "hasCueList": rows::has_cue_list(d),
            "cueList": crate::cue_lists::active(d, rt).map(|s| json!({
                "id": s.id.as_str(),
                "name": s.name,
                "count": d.cue_lists().count(),
            })).unwrap_or(Value::Null),
        })
    }

    fn run(
        mut self,
        events: Receiver<Arc<Event>>,
        rx: Receiver<Request>,
        deliver: Box<dyn Fn(UiUpdate) + Send>,
    ) {
        crate::cue_lists::set_current(
            crate::cue_lists::active(&self.doc, &self.rt).map(|s| s.id.clone()),
        );
        let first = self.diff();
        deliver(first);
        let min_gap = Duration::from_millis(33);
        let mut last = Instant::now();
        loop {
            let mut changed = false;
            select! {
                recv(events) -> ev => match ev {
                    Ok(ev) => { self.apply_event(&ev); changed = true; }
                    Err(_) => break,
                },
                recv(rx) -> req => match req {
                    Ok(Request::View(v)) => { self.apply_view(v); changed = true; }
                    Ok(Request::Shutdown) | Err(_) => break,
                },
                default(Duration::from_millis(250)) => {}
            }
            if !changed {
                continue;
            }
            // Coalesce bursts.
            let wait = min_gap.saturating_sub(last.elapsed());
            let deadline = Instant::now() + wait;
            loop {
                let now = Instant::now();
                let timeout = deadline.saturating_duration_since(now);
                select! {
                    recv(events) -> ev => if let Ok(ev) = ev { self.apply_event(&ev) },
                    recv(rx) -> req => match req {
                        Ok(Request::View(v)) => self.apply_view(v),
                        Ok(Request::Shutdown) | Err(_) => return,
                    },
                    default(timeout) => break,
                }
                if Instant::now() >= deadline {
                    // drain whatever is already queued without waiting further
                    while let Ok(ev) = events.try_recv() {
                        self.apply_event(&ev);
                    }
                    break;
                }
            }
            last = Instant::now();
            // Gesture builders (Backend) add cues to the list the operator sees.
            crate::cue_lists::set_current(
                crate::cue_lists::active(&self.doc, &self.rt).map(|s| s.id.clone()),
            );
            let upd = self.diff();
            if !upd.is_empty() {
                deliver(upd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_core::{Core, EventBus};
    use sd_model::cue::{Cue, kinds};
    use sd_model::{Command, CommandPayload};

    fn core() -> CoreHandle {
        let c = Core::new(
            Document::new_default("T", "2026-01-01T00:00:00Z", "0"),
            EventBus::new(),
        );
        CoreHandle::spawn(c, Duration::from_millis(5)).unwrap()
    }

    #[test]
    fn ui_01_only_changed_models_are_delivered() {
        let h = core();
        let mut w = Worker::new(h.clone());
        let first = w.diff();
        assert!(first.state.is_some());
        assert_eq!(first.rows.len(), 12);
        assert!(w.diff().is_empty(), "nothing changed");
        let seq = h.snapshot().sequences[0].id.clone();
        h.request(Command::ui(CommandPayload::CueInsert {
            sequence: seq,
            parent: None,
            index: None,
            cue: Cue::new(kinds::MEMO, "Hello").with_number("1"),
        }))
        .unwrap();
        w.apply_event(&Event::DocumentChanged { changes: vec![] });
        let upd = w.diff();
        let names: Vec<_> = upd.rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            names,
            vec!["cues", "cueLists"],
            "cue rows + the tab's count"
        );
        assert!(upd.rows[0].1.contains("Hello"));
        h.shutdown();
    }

    #[test]
    fn ui_16_alerts_counted_and_critical_kept() {
        let h = core();
        let mut w = Worker::new(h.clone());
        w.apply_event(&Event::Alert(sd_model::Alert::new(
            sd_model::AlertLevel::Warning,
            "x",
            "warn",
            "",
        )));
        w.apply_event(&Event::Alert(sd_model::Alert::new(
            sd_model::AlertLevel::Critical,
            "y",
            "crit",
            "do this",
        )));
        let st = w.state_json();
        assert_eq!(st["alerts"]["total"], 2);
        assert_eq!(st["alerts"]["critical"], 1);
        let upd = w.diff();
        assert_eq!(upd.new_alerts.len(), 2);
        w.clear_alerts();
        assert_eq!(w.state_json()["alerts"]["total"], 1);
        h.shutdown();
    }

    #[test]
    fn cue_10_rows_and_next_follow_the_active_cue_list() {
        let h = core();
        let mut w = Worker::new(h.clone());
        let first = h.snapshot().sequences[0].id.clone();
        h.request(Command::ui(CommandPayload::CueInsert {
            sequence: first,
            parent: None,
            index: None,
            cue: Cue::new(kinds::MEMO, "In main").with_number("1"),
        }))
        .unwrap();
        let cmds = crate::cue_lists::op(&h.snapshot(), "new", &json!({"name": "Encore"})).unwrap();
        let CommandPayload::SequenceAdd { sequence } = &cmds[0] else {
            panic!()
        };
        let enc = sequence.id.clone();
        h.request(Command::ui(cmds[0].clone())).unwrap();
        h.request(Command::ui(CommandPayload::CueInsert {
            sequence: enc.clone(),
            parent: None,
            index: None,
            cue: Cue::new(kinds::MEMO, "In encore").with_number("1"),
        }))
        .unwrap();
        w.apply_event(&Event::DocumentChanged { changes: vec![] });
        let upd = w.diff();
        let rows_of = |u: &UiUpdate, n: &str| {
            u.rows
                .iter()
                .find(|r| r.0 == n)
                .map(|r| r.1.clone())
                .unwrap_or_default()
        };
        assert!(rows_of(&upd, "cues").contains("In main"));
        assert!(rows_of(&upd, "cueLists").contains("Encore"));
        assert_eq!(w.state_json()["cueList"]["count"], 2);
        // No engine in this test: feed what the Show Runner reports on `transport.list`.
        w.apply_event(&Event::RuntimeChanged(
            sd_model::event::RuntimeEvent::ActiveCueList {
                sequence: Some(enc.clone()),
            },
        ));
        let upd = w.diff();
        let cues = rows_of(&upd, "cues");
        assert!(cues.contains("In encore") && !cues.contains("In main"));
        assert_eq!(w.state_json()["cueList"]["name"], "Encore");
        h.shutdown();
    }

    #[test]
    fn view_changes_parse() {
        assert_eq!(
            ViewChange::parse("selectedCue", "c"),
            Some(ViewChange::SelectCue("c".into()))
        );
        assert_eq!(ViewChange::parse("nope", "c"), None);
    }
}

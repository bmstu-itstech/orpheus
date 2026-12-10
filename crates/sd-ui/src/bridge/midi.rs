//! `MidiControl` — QML singleton behind the MIDI controllers dialog (CTL-42…44). The logic is
//! in [`crate::midi_map`] (tested without Qt) and in `sd-app` (through [`crate::UiServices`]).
//!
//! UI-01: anything that may block (OS port enumeration, core requests, file I/O, learn) runs
//! on a worker thread; results come back through the `reply(kind, json)` signal:
//! `status` (MidiStatus), `saved`, `learned` (`{id, source}`), `learnEnded` (`{id}`),
//! `message` (`{level, code, text}`), `exported` / `imported`.
//!
//! `unsafe` is allowed in this module only (see `bridge/mod.rs`) for the generated FFI glue.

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
        type MidiControl = super::MidiControlRust;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qsignal]
        fn reply(self: Pin<&mut MidiControl>, kind: QString, json: QString);

        /// Ask for the MIDI status (`ports` = also enumerate OS ports) → `reply("status")`.
        #[qinvokable]
        fn refresh(self: &MidiControl, ports: bool);
        /// Rows of the mappings table (JSON array; cheap, from the document snapshot).
        #[qinvokable]
        fn mappings(self: &MidiControl) -> QString;
        /// Buses, players, screens/layers, cues, boards for the pickers (JSON).
        #[qinvokable]
        fn targets(self: &MidiControl) -> QString;
        /// Add or update a mapping from a `MappingSpec` JSON.
        #[qinvokable]
        fn save_mapping(self: &MidiControl, spec: &QString);
        #[qinvokable]
        fn remove_mapping(self: &MidiControl, id: &QString);
        /// Learn the source of mapping `id` from the next control received.
        #[qinvokable]
        fn learn(self: &MidiControl, id: &QString, any_device: bool);
        #[qinvokable]
        fn cancel_learn(self: &MidiControl);
        /// Run a trigger mapping's command once.
        #[qinvokable]
        fn test_mapping(self: &MidiControl, id: &QString);
        /// Quick setup: `transport` | `faders`.
        #[qinvokable]
        fn apply_template(self: &MidiControl, name: &QString);
        /// Write the project's MIDI mappings to a `.json` profile (path or `file://` URL).
        #[qinvokable]
        fn export_to(self: &MidiControl, path: &QString);
        #[qinvokable]
        fn import_from(self: &MidiControl, path: &QString);
        /// Save + apply the MIDI settings (`MidiSettingsUi` JSON).
        #[qinvokable]
        fn set_settings(self: &MidiControl, json: &QString);
        /// "Bluetooth / Network MIDI…" → `reply("setup", {"os": "macos"|"windows"|"linux"})`.
        #[qinvokable]
        fn open_setup(self: &MidiControl);
        /// Panel with the user's attention: `global` | `cue_list` | `presenter` | `player`.
        #[qinvokable]
        fn set_context(self: &MidiControl, context: &QString);
    }

    impl cxx_qt::Threading for MidiControl {}
    impl cxx_qt::Initialize for MidiControl {}
}

use std::pin::Pin;

use crossbeam_channel::{Sender, unbounded};
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value, json};

use sd_model::entities::MappingContext;
use sd_model::ids::MappingId;
use sd_model::{Command, CommandError, CommandPayload, ErrorCode};

use crate::context::{self, UiContext};
use crate::midi_map;
use crate::services::MidiSettingsUi;

type Reply = (String, String);
type Job = Box<dyn FnOnce(&UiContext) -> Option<Reply> + Send>;
type Qt = cxx_qt::CxxQtThread<qobject::MidiControl>;

/// How long "learn" waits for a control.
const LEARN_TIMEOUT_MS: u64 = 30_000;

#[derive(Default)]
pub struct MidiControlRust {
    tx: Option<Sender<Job>>,
    qt: Option<Box<Qt>>,
}

fn s(q: &QString) -> String {
    String::from(q)
}

fn emit(qt: &Qt, kind: String, json: String) {
    let _ = qt.queue(move |o| o.reply(QString::from(&kind), QString::from(&json)));
}

fn message(level: &str, code: &str, text: &str) -> Reply {
    (
        "message".into(),
        json!({ "level": level, "code": code, "text": text }).to_string(),
    )
}

fn error_reply(e: &CommandError) -> Reply {
    if e.code == ErrorCode::ForbiddenInShow {
        message("warning", "show-mode", &e.message)
    } else {
        message("error", "", &e.message)
    }
}

fn request(ctx: &UiContext, payload: CommandPayload, ok: Reply) -> Option<Reply> {
    match ctx.core.request(Command::ui(payload)) {
        Ok(_) => Some(ok),
        Err(e) => Some(error_reply(&e)),
    }
}

/// `file:///x/y.json` or a plain path → path.
fn local_path(p: &str) -> std::path::PathBuf {
    crate::fsbrowse::url_to_path(p).into()
}

impl cxx_qt::Initialize for qobject::MidiControl {
    fn initialize(mut self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        let (tx, rx) = unbounded::<Job>();
        let worker_qt = qt.clone();
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-midi".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    let Some(ctx) = context::get() else {
                        continue;
                    };
                    if let Some((kind, json)) = job(&ctx) {
                        emit(&worker_qt, kind, json);
                    }
                }
            });
        let mut r = self.as_mut().rust_mut();
        r.tx = Some(tx);
        r.qt = Some(Box::new(qt));
    }
}

impl qobject::MidiControl {
    fn job(&self, f: impl FnOnce(&UiContext) -> Option<Reply> + Send + 'static) {
        if let Some(tx) = &self.rust().tx {
            let _ = tx.send(Box::new(f));
        }
    }

    pub fn refresh(&self, ports: bool) {
        self.job(move |ctx| {
            let st = ctx.services.midi_status(ports);
            Some((
                "status".into(),
                serde_json::to_string(&st).unwrap_or_else(|_| "{}".into()),
            ))
        });
    }

    pub fn mappings(&self) -> QString {
        let rows = context::get()
            .map(|c| midi_map::mapping_rows(&c.core.snapshot()))
            .unwrap_or_default();
        QString::from(&Value::Array(rows).to_string())
    }

    pub fn targets(&self) -> QString {
        let v = context::get()
            .map(|c| midi_map::targets(&c.core.snapshot()))
            .unwrap_or_else(|| json!({}));
        QString::from(&v.to_string())
    }

    pub fn save_mapping(&self, spec: &QString) {
        let spec = s(spec);
        self.job(move |ctx| {
            let spec: midi_map::MappingSpec = match serde_json::from_str(&spec) {
                Ok(v) => v,
                Err(e) => return Some(message("error", "", &e.to_string())),
            };
            let doc = ctx.core.snapshot();
            match midi_map::save_command(&doc, &spec) {
                Ok(cmd) => {
                    let id = match &cmd {
                        CommandPayload::MappingAdd { mapping }
                        | CommandPayload::MappingUpdate { mapping } => {
                            mapping.id.as_str().to_owned()
                        }
                        _ => String::new(),
                    };
                    request(ctx, cmd, ("saved".into(), json!({ "id": id }).to_string()))
                }
                Err(e) => Some(message("error", "", &e)),
            }
        });
    }

    pub fn remove_mapping(&self, id: &QString) {
        let id = s(id);
        self.job(move |ctx| {
            request(
                ctx,
                CommandPayload::MappingRemove {
                    id: MappingId::from_raw(&id),
                },
                ("saved".into(), "{}".into()),
            )
        });
    }

    pub fn learn(&self, id: &QString, any_device: bool) {
        let id = s(id);
        let Some(qt) = self.rust().qt.as_deref().cloned() else {
            return;
        };
        // Own thread: learn blocks until a control arrives (the job worker keeps polling).
        let _ = std::thread::Builder::new()
            .name("orpheus-ui-midi-learn".into())
            .spawn(move || {
                let Some(ctx) = context::get() else { return };
                match ctx.services.midi_learn(LEARN_TIMEOUT_MS) {
                    Some(src) => {
                        let src = midi_map::learned_source(src, any_device);
                        let doc = ctx.core.snapshot();
                        let label = midi_map::source_label(&src);
                        let r = match midi_map::set_source_command(&doc, &id, src.clone()) {
                            Ok(cmd) => request(
                                &ctx,
                                cmd,
                                (
                                    "learned".into(),
                                    json!({ "id": id, "source": src, "label": label }).to_string(),
                                ),
                            ),
                            Err(e) => Some(message("error", "", &e)),
                        };
                        if let Some((k, j)) = r {
                            if k != "learned" {
                                // Learned but not stored (Show mode…): tell the dialog both.
                                emit(&qt, "learnEnded".into(), json!({ "id": id }).to_string());
                            }
                            emit(&qt, k, j);
                        }
                    }
                    None => emit(&qt, "learnEnded".into(), json!({ "id": id }).to_string()),
                }
            });
    }

    pub fn cancel_learn(&self) {
        // Atomic store + channel drop in the surface: does not block.
        if let Some(c) = context::get() {
            c.services.midi_cancel_learn();
        }
    }

    pub fn test_mapping(&self, id: &QString) {
        let id = s(id);
        self.job(move |ctx| {
            let doc = ctx.core.snapshot();
            let m = doc
                .mappings
                .mappings
                .iter()
                .find(|m| m.id.as_str() == id)?
                .clone();
            if m.value.is_some() {
                return None;
            }
            match ctx.core.request(Command::new(
                sd_model::CommandSource::Midi,
                (*m.command).clone(),
            )) {
                Ok(_) => None,
                Err(e) => Some(error_reply(&e)),
            }
        });
    }

    pub fn apply_template(&self, name: &QString) {
        let name = s(name);
        self.job(move |ctx| {
            let doc = ctx.core.snapshot();
            match midi_map::template(&doc, &name) {
                Ok(maps) => {
                    let n = maps.len();
                    request(
                        ctx,
                        midi_map::add_all(&format!("MIDI template {name}"), maps),
                        ("saved".into(), json!({ "added": n }).to_string()),
                    )
                }
                Err(e) => Some(message("error", "", &e)),
            }
        });
    }

    pub fn export_to(&self, path: &QString) {
        let path = local_path(&s(path));
        self.job(move |ctx| {
            let doc = ctx.core.snapshot();
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "MIDI".into());
            let r = midi_map::export_profile(&doc, &name).and_then(|text| {
                std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
            });
            Some(match r {
                Ok(()) => (
                    "exported".into(),
                    json!({ "path": path.display().to_string() }).to_string(),
                ),
                Err(e) => message("error", "", &e),
            })
        });
    }

    pub fn import_from(&self, path: &QString) {
        let path = local_path(&s(path));
        self.job(move |ctx| {
            let text = match std::fs::read(&path) {
                Ok(b) if b.len() > midi_map::MAX_PROFILE_BYTES => {
                    return Some(message("error", "", "the file is too large"));
                }
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(e) => return Some(message("error", "", &format!("{}: {e}", path.display()))),
            };
            let doc = ctx.core.snapshot();
            match midi_map::import_profile(&doc, &text) {
                Ok(maps) => {
                    let n = maps.len();
                    request(
                        ctx,
                        midi_map::add_all("import MIDI profile", maps),
                        ("imported".into(), json!({ "added": n }).to_string()),
                    )
                }
                Err(e) => Some(message("error", "", &e)),
            }
        });
    }

    pub fn set_settings(&self, json: &QString) {
        let raw = s(json);
        self.job(move |ctx| {
            let st: MidiSettingsUi = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(e) => return Some(message("error", "", &e.to_string())),
            };
            let r = ctx.services.set_midi_settings(st);
            let status = ctx.services.midi_status(true);
            let json = serde_json::to_string(&status).unwrap_or_else(|_| "{}".into());
            match r {
                Ok(()) => Some(("status".into(), json)),
                Err(e) => Some(message("warning", "", &e)),
            }
        });
    }

    pub fn open_setup(&self) {
        self.job(|ctx| {
            Some(match ctx.services.open_midi_setup() {
                Ok(os) => ("setup".into(), json!({ "os": os }).to_string()),
                Err(e) => message("error", "", &e),
            })
        });
    }

    pub fn set_context(&self, context: &QString) {
        let ctx_value: MappingContext =
            serde_json::from_value(Value::String(s(context))).unwrap_or_default();
        if let Some(c) = context::get() {
            c.services.set_control_context(ctx_value);
        }
    }
}

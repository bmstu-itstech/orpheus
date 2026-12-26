//! Messages from the host to a running plugin and the handle used to send them. Sending never
//! blocks (unbounded channel) so the core thread can call into the host safely (ARC-12).

use std::sync::Mutex;
use std::thread::JoinHandle;

use crossbeam_channel::Sender;
use sd_plugin_api::rpc::{CueStartParams, EventParams, TriggerArmParams, UiEventParams};
use serde_json::Value;

/// Host → plugin message, independent of the transport.
#[derive(Debug, Clone)]
pub(crate) enum HostMsg {
    CueArm(CueStartParams),
    CueStart(CueStartParams),
    CueStop { cue_id: String, kind: String },
    CuePause { cue_id: String, kind: String },
    CueResume { cue_id: String, kind: String },
    TriggerArm(TriggerArmParams),
    TriggerDisarm(String),
    Event(EventParams),
    UiEvent(UiEventParams),
    SettingsChanged(Value),
    TrackAnalysis(Vec<[f32; 6]>, Sender<Vec<[u8; 3]>>),
    Shutdown,
}

/// A running plugin (script thread or process supervisor thread).
#[derive(Debug)]
pub(crate) struct Instance {
    tx: Sender<HostMsg>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Instance {
    pub(crate) fn new(tx: Sender<HostMsg>, thread: JoinHandle<()>) -> Self {
        Self {
            tx,
            thread: Mutex::new(Some(thread)),
        }
    }

    pub(crate) fn send(&self, msg: HostMsg) -> bool {
        self.tx.send(msg).is_ok()
    }

    /// Asks the plugin to shut down and waits for its thread.
    pub(crate) fn shutdown(&self) {
        let _ = self.tx.send(HostMsg::Shutdown);
        let handle = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

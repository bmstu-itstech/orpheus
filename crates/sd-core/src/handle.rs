//! Runs a [`Core`] on a dedicated thread (single writer, ARC-12) and exposes a cloneable,
//! thread-safe façade for UI, network services and plugins.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use arc_swap::ArcSwap;
use crossbeam_channel::{Receiver, Sender, bounded, select, tick, unbounded};
use sd_model::{Command, CommandError, Document, Event};

use crate::core::Core;
use crate::events::{EventBus, EventReceiver};

type Reply = Sender<Result<Vec<Event>, CommandError>>;

enum Msg {
    Command(Box<Command>, Option<Reply>),
    With(Box<dyn FnOnce(&mut Core) + Send>),
    Shutdown,
}

/// Cloneable handle to the core thread.
#[derive(Clone)]
pub struct CoreHandle {
    tx: Sender<Msg>,
    snapshot: Arc<ArcSwap<Document>>,
    bus: EventBus,
    thread: Arc<std::sync::Mutex<Option<JoinHandle<()>>>>,
}

impl std::fmt::Debug for CoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreHandle").finish_non_exhaustive()
    }
}

impl CoreHandle {
    /// Spawn the core thread. `tick_every` drives `RuntimeHandler::tick`.
    pub fn spawn(core: Core, tick_every: Duration) -> std::io::Result<Self> {
        let (tx, rx) = unbounded::<Msg>();
        let snapshot = core.snapshot_cell();
        let bus = core.bus().clone();
        let th = std::thread::Builder::new()
            .name("orpheus-core".into())
            .spawn(move || run(core, rx, tick_every))?;
        Ok(Self {
            tx,
            snapshot,
            bus,
            thread: Arc::new(std::sync::Mutex::new(Some(th))),
        })
    }

    /// Fire-and-forget.
    pub fn send(&self, cmd: Command) {
        let _ = self.tx.send(Msg::Command(Box::new(cmd), None));
    }

    /// Send and wait for the result.
    pub fn request(&self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        let (rtx, rrx) = bounded(1);
        if self
            .tx
            .send(Msg::Command(Box::new(cmd), Some(rtx)))
            .is_err()
        {
            return Err(CommandError::unavailable("core is shut down"));
        }
        rrx.recv()
            .unwrap_or_else(|_| Err(CommandError::unavailable("core is shut down")))
    }

    /// Run a closure on the core thread with exclusive access and wait for its result.
    pub fn with_core<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Core) -> T + Send + 'static,
    ) -> Option<T> {
        let (rtx, rrx) = bounded(1);
        let msg = Msg::With(Box::new(move |c: &mut Core| {
            let _ = rtx.send(f(c));
        }));
        self.tx.send(msg).ok()?;
        rrx.recv().ok()
    }

    /// Replayable runtime state for late subscribers (see `Core::runtime_state`).
    pub fn runtime_state(&self) -> Vec<sd_model::RuntimeEvent> {
        self.with_core(|c| c.runtime_state()).unwrap_or_default()
    }

    /// Lock-free immutable snapshot (ARC-13).
    pub fn snapshot(&self) -> Arc<Document> {
        self.snapshot.load_full()
    }

    pub fn subscribe(&self) -> EventReceiver {
        self.bus.subscribe()
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(h) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
    }
}

fn run(mut core: Core, rx: Receiver<Msg>, tick_every: Duration) {
    let ticker = tick(tick_every);
    loop {
        select! {
            recv(rx) -> msg => match msg {
                Ok(Msg::Command(cmd, reply)) => {
                    let r = core.execute(*cmd);
                    if let Some(reply) = reply {
                        let _ = reply.send(r);
                    }
                }
                Ok(Msg::With(f)) => f(&mut core),
                Ok(Msg::Shutdown) | Err(_) => break,
            },
            recv(ticker) -> _ => core.tick(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::CommandPayload;

    #[test]
    fn request_and_snapshot_from_other_threads() {
        let core = Core::new(
            Document::new_default("T", "2026-01-01T00:00:00Z", "0"),
            EventBus::new(),
        );
        let h = CoreHandle::spawn(core, Duration::from_millis(5)).unwrap();
        let h2 = h.clone();
        let t = std::thread::spawn(move || {
            h2.request(Command::ui(CommandPayload::ProjectRename {
                name: "From thread".into(),
            }))
        });
        t.join().unwrap().unwrap();
        assert_eq!(h.snapshot().project.name, "From thread");
        let dirty = h.with_core(|c| c.is_dirty()).unwrap();
        assert!(dirty);
        h.shutdown();
        assert!(h.request(Command::ui(CommandPayload::Undo)).is_err());
    }
}

//! Where surfaces deliver their commands (CTL-01).

use std::sync::{Arc, Mutex};

use sd_model::{Command, CommandError, Event};

/// Receives commands produced by a control surface.
///
/// Implemented for [`sd_core::CoreHandle`] (the production path) and for [`RecordingSink`]
/// (tests). `submit` may block until the core answered, so async code must call it from a
/// blocking context.
pub trait CommandSink: Send + Sync + 'static {
    fn submit(&self, cmd: Command) -> Result<Vec<Event>, CommandError>;
}

impl CommandSink for sd_core::CoreHandle {
    fn submit(&self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        self.request(cmd)
    }
}

impl<T: CommandSink + ?Sized> CommandSink for Arc<T> {
    fn submit(&self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        (**self).submit(cmd)
    }
}

type Responder = Box<dyn Fn(&Command) -> Result<Vec<Event>, CommandError> + Send + Sync>;

/// A sink that records every command; the answer is produced by a configurable responder
/// (default: `Ok(vec![])`). Public so that the application's own tests can use it too.
pub struct RecordingSink {
    commands: Mutex<Vec<Command>>,
    responder: Responder,
    notify: Mutex<Option<crossbeam_channel::Sender<Command>>>,
}

impl std::fmt::Debug for RecordingSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordingSink")
            .field("commands", &self.commands())
            .finish_non_exhaustive()
    }
}

impl Default for RecordingSink {
    fn default() -> Self {
        Self::with_responder(|_| Ok(Vec::new()))
    }
}

impl RecordingSink {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn with_responder(
        f: impl Fn(&Command) -> Result<Vec<Event>, CommandError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            commands: Mutex::new(Vec::new()),
            responder: Box::new(f),
            notify: Mutex::new(None),
        }
    }

    /// Every submitted command is also sent to the returned channel (handy to wait for a
    /// command produced on another thread).
    pub fn watch(&self) -> crossbeam_channel::Receiver<Command> {
        let (tx, rx) = crossbeam_channel::unbounded();
        *self.notify.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        rx
    }

    pub fn commands(&self) -> Vec<Command> {
        self.commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn clear(&self) {
        self.commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

impl CommandSink for RecordingSink {
    fn submit(&self, cmd: Command) -> Result<Vec<Event>, CommandError> {
        let r = (self.responder)(&cmd);
        if let Some(tx) = self
            .notify
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = tx.send(cmd.clone());
        }
        self.commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(cmd);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::{CommandPayload, CommandSource};

    #[test]
    fn records_and_responds() {
        let s = RecordingSink::with_responder(|c| match c.payload {
            CommandPayload::Go => Ok(vec![]),
            _ => Err(CommandError::invalid("nope")),
        });
        assert!(
            s.submit(Command::new(CommandSource::Osc, CommandPayload::Go))
                .is_ok()
        );
        assert!(
            s.submit(Command::new(CommandSource::Osc, CommandPayload::PauseAll))
                .is_err()
        );
        assert_eq!(s.commands().len(), 2);
    }

    #[test]
    fn ctl_01_core_handle_is_a_sink() {
        use sd_core::{Core, CoreHandle, EventBus};
        use sd_model::Document;
        let core = Core::new(
            Document::new_default("T", "2026-01-01T00:00:00Z", "0"),
            EventBus::new(),
        );
        let h = CoreHandle::spawn(core, std::time::Duration::from_millis(10)).unwrap();
        let sink: Arc<dyn CommandSink> = Arc::new(h.clone());
        // No runtime handler installed: the core answers `unavailable`, the sink passes it on.
        let err = sink
            .submit(Command::new(CommandSource::Http, CommandPayload::Go))
            .unwrap_err();
        assert_eq!(err.code, sd_model::ErrorCode::Unavailable);
        h.shutdown();
    }
}

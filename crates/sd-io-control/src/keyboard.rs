//! Keyboard / clicker input (CTL-40/41, DOC-30..32).
//!
//! The UI forwards physical key presses (Qt-style names, see [`crate::mapping`]); this surface
//! resolves them through [`SharedMappings`] in the current context, applies the clicker
//! debounce window (DOC-32) and submits the command with source `ui`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sd_model::entities::ControlSource;
use sd_model::{Command, CommandError, CommandSource, Event};

use crate::mapping::{LearnSlot, SharedMappings, key_source};
use crate::sink::CommandSink;
use crate::surface::{ControlError, ControlSurface, StatusCell, SurfaceStatus};

/// Ignores repeats of the same input within a window (DOC-32, default 150 ms).
#[derive(Debug, Clone)]
pub struct Debouncer {
    window: Duration,
    last: HashMap<String, Instant>,
}

impl Debouncer {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            last: HashMap::new(),
        }
    }
    pub fn set_window(&mut self, window: Duration) {
        self.window = window;
    }
    /// `true` if the input should be processed.
    pub fn accept_at(&mut self, key: &str, now: Instant) -> bool {
        if self.window.is_zero() {
            return true;
        }
        match self.last.get(key) {
            Some(t) if now.saturating_duration_since(*t) < self.window => false,
            _ => {
                if self.last.len() > 256 {
                    self.last.clear();
                }
                self.last.insert(key.to_owned(), now);
                true
            }
        }
    }
}

/// What happened to a key press.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyOutcome {
    /// No mapping in the current context — the UI may handle the key itself.
    Unmapped,
    /// Consumed by "learn" mode.
    Learned,
    /// Dropped by the debounce window.
    Debounced,
    /// Submitted; the core's answer.
    Submitted(Result<Vec<Event>, CommandError>),
}

pub struct KeyboardSurface {
    sink: Arc<dyn CommandSink>,
    mappings: Arc<SharedMappings>,
    debounce: Debouncer,
    learn: Arc<LearnSlot>,
    status: StatusCell,
}

impl std::fmt::Debug for KeyboardSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyboardSurface").finish_non_exhaustive()
    }
}

impl KeyboardSurface {
    pub const ID: &'static str = "keyboard";

    pub fn new(
        sink: Arc<dyn CommandSink>,
        mappings: Arc<SharedMappings>,
        debounce: Duration,
    ) -> Self {
        Self {
            sink,
            mappings,
            debounce: Debouncer::new(debounce),
            learn: Arc::new(LearnSlot::default()),
            status: StatusCell::default(),
        }
    }

    pub fn set_debounce(&mut self, window: Duration) {
        self.debounce.set_window(window);
    }

    /// "Learn" mode: the next key press is returned instead of executed.
    pub fn learn(&self) -> crossbeam_channel::Receiver<ControlSource> {
        self.learn.arm()
    }

    pub fn handle_key(&mut self, key: &str, modifiers: &[&str]) -> KeyOutcome {
        self.handle_key_at(key, modifiers, Instant::now())
    }

    pub fn handle_key_at(&mut self, key: &str, modifiers: &[&str], now: Instant) -> KeyOutcome {
        if !self.status.running() {
            return KeyOutcome::Unmapped;
        }
        let src = key_source(key, modifiers);
        if self.learn.offer(&src) {
            return KeyOutcome::Learned;
        }
        let Some(cmd) = self.mappings.resolve(&src) else {
            return KeyOutcome::Unmapped;
        };
        let dkey = format!("{src:?}");
        if !self.debounce.accept_at(&dkey, now) {
            return KeyOutcome::Debounced;
        }
        let r = self.sink.submit(Command::new(CommandSource::Ui, cmd));
        match &r {
            Ok(_) => self.status.inc_received(),
            Err(e) => self.status.error(e.message.clone()),
        }
        KeyOutcome::Submitted(r)
    }
}

impl ControlSurface for KeyboardSurface {
    fn id(&self) -> &str {
        Self::ID
    }
    fn start(&mut self) -> Result<(), ControlError> {
        self.status.set_running(true);
        Ok(())
    }
    fn stop(&mut self) {
        self.status.set_running(false);
    }
    fn status(&self) -> SurfaceStatus {
        self.status.snapshot(Self::ID)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::MappingResolver;
    use crate::sink::RecordingSink;
    use sd_model::CommandPayload;
    use sd_model::entities::MappingContext;

    fn surface() -> (KeyboardSurface, Arc<RecordingSink>, Arc<SharedMappings>) {
        let sink = RecordingSink::new();
        let maps = SharedMappings::new(MappingResolver::with_defaults(&[]));
        let mut k = KeyboardSurface::new(sink.clone(), maps.clone(), Duration::from_millis(150));
        k.start().unwrap();
        (k, sink, maps)
    }

    #[test]
    fn doc_30_clicker_pages_in_presenter_context() {
        let (mut k, sink, maps) = surface();
        maps.set_context(MappingContext::Presenter);
        let t0 = Instant::now();
        assert!(matches!(
            k.handle_key_at("PageDown", &[], t0),
            KeyOutcome::Submitted(Ok(_))
        ));
        let c = &sink.commands()[0];
        assert_eq!(c.source, CommandSource::Ui);
        assert_eq!(
            c.payload,
            CommandPayload::DocNext {
                target: "presenter".into()
            }
        );
        assert_eq!(k.handle_key_at("F12", &[], t0), KeyOutcome::Unmapped);
    }

    #[test]
    fn doc_32_debounce_window() {
        let (mut k, sink, maps) = surface();
        maps.set_context(MappingContext::Presenter);
        let t0 = Instant::now();
        assert!(matches!(
            k.handle_key_at("Right", &[], t0),
            KeyOutcome::Submitted(_)
        ));
        assert_eq!(
            k.handle_key_at("Right", &[], t0 + Duration::from_millis(100)),
            KeyOutcome::Debounced
        );
        // a different key is not debounced
        assert!(matches!(
            k.handle_key_at("Left", &[], t0 + Duration::from_millis(100)),
            KeyOutcome::Submitted(_)
        ));
        assert!(matches!(
            k.handle_key_at("Right", &[], t0 + Duration::from_millis(200)),
            KeyOutcome::Submitted(_)
        ));
        assert_eq!(sink.commands().len(), 3);
    }

    #[test]
    fn learn_and_stopped() {
        let (mut k, sink, _maps) = surface();
        let rx = k.learn();
        assert_eq!(k.handle_key("Q", &["Ctrl"]), KeyOutcome::Learned);
        assert_eq!(rx.try_recv().unwrap(), key_source("Q", &["Ctrl"]));
        k.stop();
        assert_eq!(k.handle_key("Space", &[]), KeyOutcome::Unmapped);
        assert!(sink.commands().is_empty());
    }
}

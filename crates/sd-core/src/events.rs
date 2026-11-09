//! Event fan-out (ARC-14). Each subscriber gets its own unbounded channel; slow subscribers
//! never block the core. Dead subscribers are dropped on the next publish.

use std::sync::{Arc, Mutex};

use crossbeam_channel::{Receiver, Sender, unbounded};
use sd_model::Event;

pub type EventReceiver = Receiver<Arc<Event>>;

#[derive(Debug, Clone, Default)]
pub struct EventBus {
    subscribers: Arc<Mutex<Vec<Sender<Arc<Event>>>>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> EventReceiver {
        let (tx, rx) = unbounded();
        self.subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(tx);
        rx
    }

    pub fn publish(&self, event: Event) {
        let ev = Arc::new(event);
        let mut subs = self.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        subs.retain(|s| s.send(Arc::clone(&ev)).is_ok());
    }

    pub fn publish_all(&self, events: impl IntoIterator<Item = Event>) {
        for e in events {
            self.publish(e);
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sd_model::event::DocChange;

    #[test]
    fn fan_out_and_drop_dead() {
        let bus = EventBus::new();
        let a = bus.subscribe();
        let b = bus.subscribe();
        drop(b);
        bus.publish(Event::DocumentChanged {
            changes: vec![DocChange::Project],
        });
        assert!(a.try_recv().is_ok());
        assert_eq!(bus.subscriber_count(), 1);
    }
}

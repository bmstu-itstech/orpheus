//! A single timer thread for process-plugin `timer` requests. Callbacks must be cheap (they
//! only enqueue a message).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Callback = Box<dyn FnOnce() + Send>;

struct Item {
    at: Instant,
    seq: u64,
    cb: Callback,
}

impl PartialEq for Item {
    fn eq(&self, o: &Self) -> bool {
        (self.at, self.seq) == (o.at, o.seq)
    }
}
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        (self.at, self.seq).cmp(&(o.at, o.seq))
    }
}

#[derive(Default)]
struct Inner {
    heap: BinaryHeap<Reverse<Item>>,
    seq: u64,
    stop: bool,
}

/// Cloneable handle; the thread exits when [`Timers::stop`] is called.
#[derive(Clone)]
pub(crate) struct Timers {
    inner: Arc<(Mutex<Inner>, Condvar)>,
}

impl std::fmt::Debug for Timers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Timers")
    }
}

impl Timers {
    pub(crate) fn spawn() -> std::io::Result<Self> {
        let t = Self {
            inner: Arc::new((Mutex::new(Inner::default()), Condvar::new())),
        };
        let t2 = t.clone();
        std::thread::Builder::new()
            .name("orpheus-plugin-timers".into())
            .spawn(move || t2.run())?;
        Ok(t)
    }

    pub(crate) fn after(&self, d: Duration, cb: impl FnOnce() + Send + 'static) {
        let (m, cv) = &*self.inner;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        g.seq += 1;
        let seq = g.seq;
        g.heap.push(Reverse(Item {
            at: Instant::now() + d,
            seq,
            cb: Box::new(cb),
        }));
        cv.notify_one();
    }

    pub(crate) fn stop(&self) {
        let (m, cv) = &*self.inner;
        m.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
        cv.notify_all();
    }

    fn run(&self) {
        let (m, cv) = &*self.inner;
        let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if g.stop {
                return;
            }
            let now = Instant::now();
            match g.heap.peek().map(|Reverse(i)| i.at) {
                Some(at) if at <= now => {
                    if let Some(Reverse(item)) = g.heap.pop() {
                        drop(g);
                        (item.cb)();
                        g = m.lock().unwrap_or_else(|e| e.into_inner());
                    }
                }
                Some(at) => {
                    g = cv
                        .wait_timeout(g, at - now)
                        .map(|(g, _)| g)
                        .unwrap_or_else(|e| e.into_inner().0);
                }
                None => {
                    g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn fires_in_order() {
        let t = Timers::spawn().unwrap();
        let (tx, rx) = crossbeam_channel::unbounded();
        let tx2 = tx.clone();
        t.after(Duration::from_millis(30), move || {
            let _ = tx.send(2);
        });
        t.after(Duration::from_millis(5), move || {
            let _ = tx2.send(1);
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        t.stop();
    }
}

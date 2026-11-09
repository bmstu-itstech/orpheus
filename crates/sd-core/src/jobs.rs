//! Background jobs with progress and cancellation (ARC-12, NFR-14, UI-15).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use sd_model::Event;
use sd_model::ids::JobId;

use crate::events::EventBus;

/// Handed to the job closure.
#[derive(Debug, Clone)]
pub struct JobContext {
    id: JobId,
    label: String,
    cancel: Arc<AtomicBool>,
    bus: EventBus,
}

impl JobContext {
    pub fn id(&self) -> &JobId {
        &self.id
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// Report progress 0..1 (negative = indeterminate).
    pub fn progress(&self, p: f32) {
        self.bus.publish(Event::JobProgress {
            job: self.id.clone(),
            label: self.label.clone(),
            progress: p,
            done: false,
            error: None,
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JobError {
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
}

#[derive(Debug)]
struct JobEntry {
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone)]
pub struct JobManager {
    bus: EventBus,
    jobs: Arc<Mutex<BTreeMap<JobId, JobEntry>>>,
}

impl JobManager {
    pub fn new(bus: EventBus) -> Self {
        Self {
            bus,
            jobs: Arc::default(),
        }
    }

    /// Run `f` on a new thread. Emits `JobProgress{done: true}` at the end (with error, if any).
    pub fn spawn<F>(&self, label: &str, f: F) -> JobId
    where
        F: FnOnce(&JobContext) -> Result<(), JobError> + Send + 'static,
    {
        let id = JobId::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let ctx = JobContext {
            id: id.clone(),
            label: label.to_owned(),
            cancel: Arc::clone(&cancel),
            bus: self.bus.clone(),
        };
        let jobs = Arc::clone(&self.jobs);
        let id2 = id.clone();
        // Register before spawning so a fast job can't finish before it is tracked.
        let mut map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let handle = std::thread::Builder::new()
            .name(format!("job:{label}"))
            .spawn(move || {
                ctx.progress(0.0);
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&ctx)));
                let error = match res {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(_) => Some("job panicked".to_owned()),
                };
                ctx.bus.publish(Event::JobProgress {
                    job: ctx.id.clone(),
                    label: ctx.label.clone(),
                    progress: 1.0,
                    done: true,
                    error,
                });
                jobs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id2);
            });
        match handle {
            Ok(h) => {
                map.insert(
                    id.clone(),
                    JobEntry {
                        cancel,
                        handle: Some(h),
                    },
                );
            }
            Err(e) => {
                drop(map);
                self.bus.publish(Event::JobProgress {
                    job: id.clone(),
                    label: label.to_owned(),
                    progress: 1.0,
                    done: true,
                    error: Some(format!("cannot start thread: {e}")),
                });
            }
        }
        id
    }

    pub fn cancel(&self, id: &JobId) -> bool {
        let map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        map.get(id)
            .map(|j| j.cancel.store(true, Ordering::Relaxed))
            .is_some()
    }

    pub fn running(&self) -> usize {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Cancel everything and wait (shutdown).
    pub fn shutdown(&self) {
        let handles: Vec<_> = {
            let mut map = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            map.values_mut()
                .filter_map(|j| {
                    j.cancel.store(true, Ordering::Relaxed);
                    j.handle.take()
                })
                .collect()
        };
        for h in handles {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn nfr_14_job_reports_progress_and_can_be_cancelled() {
        let bus = EventBus::new();
        let rx = bus.subscribe();
        let jm = JobManager::new(bus);
        let id = jm.spawn("long", |ctx| {
            for i in 0..1000 {
                if ctx.is_cancelled() {
                    return Err(JobError::Cancelled);
                }
                ctx.progress(i as f32 / 1000.0);
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        });
        std::thread::sleep(Duration::from_millis(20));
        assert!(jm.cancel(&id));
        let mut done_err = None;
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
            if let Event::JobProgress {
                done: true, error, ..
            } = &*ev
            {
                done_err = Some(error.clone());
                break;
            }
        }
        assert_eq!(done_err, Some(Some("cancelled".to_owned())));
    }

    #[test]
    fn panicking_job_is_contained() {
        let bus = EventBus::new();
        let rx = bus.subscribe();
        let jm = JobManager::new(bus);
        #[allow(clippy::panic)]
        jm.spawn("boom", |_| panic!("x"));
        loop {
            let ev = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            if let Event::JobProgress {
                done: true, error, ..
            } = &*ev
            {
                assert_eq!(error.as_deref(), Some("job panicked"));
                break;
            }
        }
    }
}

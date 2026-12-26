use crate::AudioError;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

// Only background file analysis waits here. Neither the device callback nor
// the threads refilling audible voices wait on a lock or on a graphics job.
static SEEKING: AtomicUsize = AtomicUsize::new(0);

pub(super) struct SeekWork;
impl SeekWork {
    pub(super) fn begin() -> Self {
        SEEKING.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for SeekWork {
    fn drop(&mut self) {
        SEEKING.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn analysis_turn(mut current: impl FnMut() -> bool) -> Result<(), AudioError> {
    loop {
        if !current() {
            return Err(AudioError::Cancelled);
        }
        if SEEKING.load(Ordering::Acquire) == 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

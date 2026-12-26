//! Scheduling hints for dedicated, non-realtime worker threads.
#[derive(Clone, Copy, Debug)]
pub enum WorkClass {
    Transport,
    Analysis,
}

pub fn set_worker_class(class: WorkClass) {
    #[cfg(target_os = "macos")]
    {
        use libc::qos_class_t::*;
        let qos = match class {
            WorkClass::Transport => QOS_CLASS_USER_INITIATED,
            WorkClass::Analysis => QOS_CLASS_UTILITY,
        };
        // SAFETY: this API affects only the caller; zero is a valid relative priority.
        #[allow(unsafe_code)]
        unsafe {
            libc::pthread_set_qos_class_self_np(qos, 0);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = class;
}

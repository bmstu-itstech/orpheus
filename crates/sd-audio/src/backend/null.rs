//! Device-less backend: a thread renders blocks paced by the monotonic clock, so voices
//! progress and the master clock keeps running with no hardware (CLK-02 fallback).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::{AudioBackend, DeviceInfo, OpenedStream, StreamHandle, StreamHealth, StreamRequest};
use crate::error::AudioError;
use crate::rt::{MAX_BLOCK, RtCallback};

pub const NULL_DEVICE_ID: &str = "null";

#[derive(Debug, Default)]
pub struct NullBackend;

impl NullBackend {
    pub fn new() -> Self {
        Self
    }
}

struct NullStream {
    info: OpenedStream,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StreamHandle for NullStream {
    fn info(&self) -> &OpenedStream {
        &self.info
    }
    fn health(&self) -> StreamHealth {
        StreamHealth::Ok
    }
}

impl Drop for NullStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn pace(cb: RtCallback, frames: usize, stop: Arc<AtomicBool>) {
    let rate = cb.sample_rate().max(1);
    let mut buf = vec![0.0f32; frames * 2];
    let start = Instant::now();
    let mut rendered: u64 = 0;
    while !stop.load(Ordering::Acquire) {
        cb.process(&mut buf);
        rendered += frames as u64;
        let due = Duration::from_nanos(rendered * 1_000_000_000 / u64::from(rate));
        let now = start.elapsed();
        if due > now {
            std::thread::sleep(due - now);
        }
    }
}

impl AudioBackend for NullBackend {
    fn name(&self) -> &'static str {
        "null"
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, AudioError> {
        Ok(vec![DeviceInfo {
            id: NULL_DEVICE_ID.into(),
            name: "No device (silent)".into(),
            is_default: true,
            max_channels: 2,
            sample_rates: vec![(8_000, 384_000)],
            buffer_range: Some((super::MIN_BUFFER_FRAMES, super::MAX_BUFFER_FRAMES)),
        }])
    }

    fn open(
        &mut self,
        req: &StreamRequest,
        callback: RtCallback,
    ) -> Result<Box<dyn StreamHandle>, AudioError> {
        let frames = (super::clamp_buffer(req.buffer_frames) as usize).min(MAX_BLOCK);
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("sd-audio-null".into())
            .spawn(move || pace(callback, frames, stop2))
            .map_err(|e| AudioError::Device(format!("cannot spawn null driver: {e}")))?;
        Ok(Box::new(NullStream {
            info: OpenedStream {
                device_id: NULL_DEVICE_ID.into(),
                device_name: "No device (silent)".into(),
                sample_rate: req.sample_rate,
                channels: 2,
                buffer_frames: Some(frames as u32),
            },
            stop,
            handle: Some(handle),
        }))
    }
}

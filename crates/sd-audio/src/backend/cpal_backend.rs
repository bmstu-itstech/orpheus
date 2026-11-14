//! `cpal` implementation of [`AudioBackend`] (AUD-60/61/62).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind, FromSample, SampleFormat, SizedSample, StreamConfig,
    SupportedBufferSize, SupportedStreamConfigRange,
};

use super::rate_adapter::RateAdapter;
use super::{AudioBackend, DeviceInfo, OpenedStream, StreamHandle, StreamHealth, StreamRequest};
use crate::error::AudioError;
use crate::rt::{MAX_BLOCK, RtCallback};

const HEALTH_OK: u8 = 0;
const HEALTH_GONE: u8 = 1;
const HEALTH_INVALID: u8 = 2;
const HEALTH_ERROR: u8 = 3;

#[derive(Debug, Default)]
pub struct CpalBackend;

impl CpalBackend {
    pub fn new() -> Self {
        Self
    }
}

use std::fmt::Write as _;

fn dev_err(e: impl std::fmt::Display) -> AudioError {
    AudioError::Device(e.to_string())
}

fn safe_display(d: &Device) -> String {
    let mut s = String::new();
    if write!(&mut s, "{d}").is_ok() && !s.is_empty() {
        return s;
    }
    s.clear();
    if write!(&mut s, "{d:?}").is_ok() && !s.is_empty() {
        return s;
    }
    "audio-device".to_string()
}

fn device_id(d: &Device) -> String {
    if let Ok(id) = d.id() {
        let mut s = String::new();
        if write!(&mut s, "{id}").is_ok() && !s.is_empty() {
            return s;
        }
    }
    safe_display(d)
}

fn device_name(d: &Device) -> String {
    d.description()
        .map(|x| x.name().to_owned())
        .unwrap_or_else(|_| safe_display(d))
}

fn describe(d: &Device, default_id: Option<&str>) -> Option<DeviceInfo> {
    let ranges: Vec<SupportedStreamConfigRange> = d.supported_output_configs().ok()?.collect();
    if ranges.is_empty() {
        return None;
    }
    let id = device_id(d);
    let buffer_range = ranges.iter().find_map(|r| match r.buffer_size() {
        SupportedBufferSize::Range { min, max } => Some((*min, *max)),
        SupportedBufferSize::Unknown => None,
    });
    Some(DeviceInfo {
        is_default: default_id == Some(id.as_str()),
        name: device_name(d),
        id,
        max_channels: ranges.iter().map(|r| r.channels()).max().unwrap_or(2),
        sample_rates: ranges
            .iter()
            .map(|r| (r.min_sample_rate(), r.max_sample_rate()))
            .collect(),
        buffer_range,
    })
}

fn find_device(host: &cpal::Host, wanted: Option<&str>) -> Result<Device, AudioError> {
    match wanted {
        None => host
            .default_output_device()
            .ok_or_else(|| dev_err("no default output device")),
        Some(w) => host
            .output_devices()
            .map_err(dev_err)?
            .find(|d| device_id(d) == w || device_name(d) == w || safe_display(d) == w)
            .ok_or_else(|| AudioError::Device(format!("device not found: {w}"))),
    }
}

fn format_rank(f: SampleFormat) -> u8 {
    match f {
        SampleFormat::F32 => 3,
        SampleFormat::I32 => 2,
        SampleFormat::I16 => 1,
        _ => 0,
    }
}

/// Pick a supported config, preferring the engine rate, f32 and enough channels. If the
/// device cannot run at the engine rate (e.g. a 44.1 kHz-only Bluetooth headset) the device's
/// own rate is used and the callback converts with a [`RateAdapter`].
fn choose_config(
    d: &Device,
    req: &StreamRequest,
) -> Result<(StreamConfig, SampleFormat), AudioError> {
    let need_ch = req.first_channel.saturating_add(2);
    let ranges: Vec<_> = d
        .supported_output_configs()
        .map_err(dev_err)?
        .filter(|r| r.channels() >= 2 && format_rank(r.sample_format()) > 0)
        .collect();
    let score = |r: &SupportedStreamConfigRange| {
        (
            r.channels() >= need_ch,
            format_rank(r.sample_format()),
            std::cmp::Reverse(r.channels()),
        )
    };
    let exact = ranges
        .iter()
        .filter(|r| r.contains_rate(req.sample_rate))
        .max_by_key(|r| score(r));
    let (best, rate) = match exact {
        Some(r) => (r, req.sample_rate),
        None => {
            let r = ranges.iter().max_by_key(|r| score(r)).ok_or_else(|| {
                AudioError::Device("device has no usable stereo output format".into())
            })?;
            let preferred = d.default_output_config().map(|c| c.sample_rate()).ok();
            let rate = preferred
                .filter(|p| r.contains_rate(*p))
                .unwrap_or_else(|| {
                    req.sample_rate
                        .clamp(r.min_sample_rate(), r.max_sample_rate())
                });
            (r, rate)
        }
    };
    let buffer_size = match best.buffer_size() {
        SupportedBufferSize::Range { min, max } => {
            BufferSize::Fixed(super::clamp_buffer(req.buffer_frames).clamp(*min, *max))
        }
        SupportedBufferSize::Unknown => BufferSize::Fixed(super::clamp_buffer(req.buffer_frames)),
    };
    let cfg = StreamConfig {
        channels: best.channels(),
        sample_rate: rate,
        buffer_size,
    };
    Ok((cfg, best.sample_format()))
}

struct CpalStream {
    _stream: cpal::Stream,
    info: OpenedStream,
    health: Arc<AtomicU8>,
}

impl StreamHandle for CpalStream {
    fn info(&self) -> &OpenedStream {
        &self.info
    }
    fn health(&self) -> StreamHealth {
        match self.health.load(Ordering::Acquire) {
            HEALTH_OK => StreamHealth::Ok,
            HEALTH_GONE => StreamHealth::Failed("device not available".into()),
            HEALTH_INVALID => StreamHealth::Failed("stream invalidated".into()),
            _ => StreamHealth::Failed("stream error".into()),
        }
    }
}

fn build<T>(
    d: &Device,
    cfg: StreamConfig,
    cb: RtCallback,
    first: usize,
    health: Arc<AtomicU8>,
) -> Result<cpal::Stream, AudioError>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = usize::from(cfg.channels).max(1);
    let mut scratch = vec![0.0f32; MAX_BLOCK * 2];
    let mut adapter = (cfg.sample_rate != cb.sample_rate())
        .then(|| RateAdapter::new(cb.sample_rate(), cfg.sample_rate));
    let cb_err = cb.clone();
    let data_fn = move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        let total = data.len() / channels;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(MAX_BLOCK);
            let s = &mut scratch[..n * 2];
            match adapter.as_mut() {
                Some(a) => a.fill(&cb, s),
                None => cb.process(s),
            }
            let out = &mut data[done * channels..(done + n) * channels];
            for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
                for (c, o) in frame.iter_mut().enumerate() {
                    let v = if c == first {
                        s[i * 2]
                    } else if c == first + 1 {
                        s[i * 2 + 1]
                    } else {
                        0.0
                    };
                    *o = T::from_sample(v);
                }
            }
            done += n;
        }
    };
    let err_fn = move |err: cpal::Error| match err.kind() {
        ErrorKind::Xrun => cb_err.note_xrun(),
        ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
        ErrorKind::DeviceNotAvailable => health.store(HEALTH_GONE, Ordering::Release),
        ErrorKind::StreamInvalidated => health.store(HEALTH_INVALID, Ordering::Release),
        _ => health.store(HEALTH_ERROR, Ordering::Release),
    };
    d.build_output_stream::<T, _, _>(cfg, data_fn, err_fn, None)
        .map_err(dev_err)
}

impl AudioBackend for CpalBackend {
    fn name(&self) -> &'static str {
        "cpal"
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, AudioError> {
        let host = cpal::default_host();
        let default_id = host.default_output_device().map(|d| device_id(&d));
        let devs = host.output_devices().map_err(dev_err)?;
        Ok(devs
            .filter_map(|d| describe(&d, default_id.as_deref()))
            .collect())
    }

    fn is_present(&self, device: &str) -> bool {
        let host = cpal::default_host();
        host.output_devices()
            .map(|mut it| it.any(|d| device_id(&d) == device || device_name(&d) == device))
            .unwrap_or(false)
    }

    fn open(
        &mut self,
        req: &StreamRequest,
        callback: RtCallback,
    ) -> Result<Box<dyn StreamHandle>, AudioError> {
        let host = cpal::default_host();
        let d = find_device(&host, req.device.as_deref())?;
        let (cfg, fmt) = choose_config(&d, req)?;
        let health = Arc::new(AtomicU8::new(HEALTH_OK));
        let first = usize::from(req.first_channel);
        let info = OpenedStream {
            device_id: device_id(&d),
            device_name: device_name(&d),
            sample_rate: cfg.sample_rate,
            channels: cfg.channels,
            buffer_frames: match cfg.buffer_size {
                BufferSize::Fixed(f) => Some(f),
                BufferSize::Default => None,
            },
        };
        let h = Arc::clone(&health);
        let stream = match fmt {
            SampleFormat::F32 => build::<f32>(&d, cfg, callback, first, h)?,
            SampleFormat::I32 => build::<i32>(&d, cfg, callback, first, h)?,
            _ => build::<i16>(&d, cfg, callback, first, h)?,
        };
        stream.play().map_err(dev_err)?;
        Ok(Box::new(CpalStream {
            _stream: stream,
            info,
            health,
        }))
    }
}

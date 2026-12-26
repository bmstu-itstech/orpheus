//! Meter publisher (AUD-52, AUD-55): a non-RT thread samples the lock-free bus taps ≈30×/s
//! and publishes peak / RMS / peak-hold / clip into [`TelemetryHub::meter`].

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use sd_core::telemetry::{MeterReading, Slot, TelemetryHub};

use crate::error::AudioError;
use crate::rt::{EngineShared, MeterTap, TapSnapshot};

/// RMS integration time and peak-hold time.
const RMS_WINDOW_S: f64 = 0.3;
const PEAK_HOLD_S: f64 = 1.5;
const CLIP_HOLD_S: f64 = 2.0;
/// Peak meter fall rate in dB/s once the hold expires.
const PEAK_FALL_DB_S: f32 = 20.0;

/// Meter ballistics for one bus (pure; unit tested).
#[derive(Debug, Clone, Default)]
pub struct MeterState {
    mean_sq: [f64; 2],
    hold: [f32; 2],
    hold_age: [f64; 2],
    clip_age: Option<f64>,
}

impl MeterState {
    #[allow(clippy::needless_range_loop)] // several per-channel arrays indexed in lockstep
    /// Fold a tap snapshot taken `dt` seconds after the previous one into a reading.
    pub fn update(&mut self, snap: &TapSnapshot, dt: f64) -> MeterReading {
        let alpha = 1.0 - (-dt / RMS_WINDOW_S).exp();
        let ms = snap.mean_sq.unwrap_or([0.0; 2]);
        let mut r = MeterReading::default();
        for c in 0..2 {
            self.mean_sq[c] += (ms[c] - self.mean_sq[c]) * alpha;
            r.rms[c] = self.mean_sq[c].max(0.0).sqrt() as f32;
            r.peak[c] = snap.peak[c];
            self.hold_age[c] += dt;
            if snap.peak[c] >= self.hold[c] {
                self.hold[c] = snap.peak[c];
                self.hold_age[c] = 0.0;
            } else if self.hold_age[c] > PEAK_HOLD_S {
                let fall = 10f32.powf(-PEAK_FALL_DB_S * dt as f32 / 20.0);
                self.hold[c] = (self.hold[c] * fall).max(snap.peak[c]);
            }
            r.peak_hold[c] = self.hold[c];
        }
        if snap.clipped {
            self.clip_age = Some(0.0);
        } else if let Some(a) = self.clip_age.as_mut() {
            *a += dt;
            if *a > CLIP_HOLD_S {
                self.clip_age = None;
            }
        }
        r.clipped = self.clip_age.is_some();
        r
    }
}

pub(crate) struct MeterBus {
    pub name: String,
    pub tap: Arc<MeterTap>,
}

enum Msg {
    Buses(Vec<MeterBus>),
    Shutdown,
}

#[derive(Debug)]
pub(crate) struct MeterService {
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Msg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MeterMsg")
    }
}

struct Entry {
    tap: Arc<MeterTap>,
    slot: Arc<Slot<MeterReading>>,
    state: MeterState,
}

fn run(
    rx: Receiver<Msg>,
    hub: Arc<TelemetryHub>,
    shared: Arc<EngineShared>,
    period: Duration,
    mut samples: rtrb::Consumer<f32>,
) {
    let mut entries: Vec<Entry> = Vec::new();
    let mut analyzer = None;
    let mut last_samples = Instant::now();
    let mut last = Instant::now();
    loop {
        match rx.recv_timeout(period) {
            Ok(Msg::Buses(b)) => {
                entries = b
                    .into_iter()
                    .map(|m| Entry {
                        slot: hub.meter(&m.name),
                        tap: m.tap,
                        state: MeterState::default(),
                    })
                    .collect();
            }
            Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = Instant::now();
        let dt = now.duration_since(last).as_secs_f64();
        if dt < period.as_secs_f64() * 0.5 {
            continue;
        }
        last = now;
        if hub.spectrum_visible.load(Ordering::Relaxed) {
            let fft = analyzer.get_or_insert_with(|| crate::spectrum::Analyzer::new(shared.rate));
            if let Some(bands) = fft.update(&mut samples) {
                last_samples = now;
                hub.master_spectrum.set(bands);
            } else if now.duration_since(last_samples) > Duration::from_millis(200) && fft.reset() {
                hub.master_spectrum.set(Vec::new());
            }
        } else if analyzer.take().is_some() {
            let n = samples.slots();
            if let Ok(chunk) = samples.read_chunk(n) {
                chunk.commit_all();
            }
            hub.master_spectrum.set(Vec::new());
        }
        if !shared.meters_enabled.load(Ordering::Relaxed) {
            continue;
        }
        for e in &mut entries {
            let snap = e.tap.take();
            e.slot.set(e.state.update(&snap, dt));
        }
    }
}

impl MeterService {
    pub fn new(
        hub: Arc<TelemetryHub>,
        shared: Arc<EngineShared>,
        rate_hz: f32,
        samples: rtrb::Consumer<f32>,
    ) -> Result<Self, AudioError> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let period = Duration::from_secs_f32(1.0 / rate_hz.clamp(1.0, 120.0));
        let handle = std::thread::Builder::new()
            .name("sd-audio-meters".into())
            .spawn(move || run(rx, hub, shared, period, samples))
            .map_err(|e| AudioError::Config(format!("cannot spawn meter thread: {e}")))?;
        Ok(Self {
            tx,
            handle: Some(handle),
        })
    }

    pub fn set_buses(&self, buses: Vec<MeterBus>) {
        let _ = self.tx.send(Msg::Buses(buses));
    }
}

impl Drop for MeterService {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Shutdown);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_52_meter_ballistics() {
        let mut st = MeterState::default();
        let loud = TapSnapshot {
            peak: [0.9, 0.5],
            mean_sq: Some([0.25, 0.04]),
            clipped: false,
        };
        let mut r = MeterReading::default();
        for _ in 0..60 {
            r = st.update(&loud, 1.0 / 30.0);
        }
        assert!((r.rms[0] - 0.5).abs() < 0.01, "{:?}", r.rms);
        assert!((r.rms[1] - 0.2).abs() < 0.01);
        assert_eq!(r.peak_hold[0], 0.9);
        assert!(!r.clipped);
        // silence: hold stays for 1.5 s then decays; clip latches
        let clip = TapSnapshot {
            peak: [1.2, 0.0],
            mean_sq: Some([0.0; 2]),
            clipped: true,
        };
        let r = st.update(&clip, 1.0 / 30.0);
        assert!(r.clipped && r.peak_hold[0] >= 1.2);
        let quiet = TapSnapshot::default();
        let r = st.update(&quiet, 1.0);
        assert!(r.clipped, "clip indicator latches");
        assert_eq!(r.peak_hold[0], 1.2);
        let r = st.update(&quiet, 2.0);
        assert!(!r.clipped);
        assert!(r.peak_hold[0] < 1.2);
    }

    #[test]
    fn aud_55_tap_take_resets() {
        let tap = MeterTap::new();
        tap.record(&[0.5, -0.25, -0.5, 0.25]);
        let s = tap.take();
        assert_eq!(s.peak, [0.5, 0.25]);
        let ms = s.mean_sq.unwrap();
        assert!((ms[0] - 0.25).abs() < 1e-6);
        assert!(tap.take().mean_sq.is_none());
    }
}

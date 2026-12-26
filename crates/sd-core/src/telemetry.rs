//! High-frequency telemetry (ARC-14, AUD-55): meters, playback positions, preview frames.
//! "Latest value wins": writers overwrite, readers sample at their own rate. Lock-free reads.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use arc_swap::ArcSwapOption;

/// One slot holding the latest value of type `T`.
#[derive(Debug)]
pub struct Slot<T> {
    value: ArcSwapOption<T>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            value: ArcSwapOption::empty(),
        }
    }
}

impl<T> Slot<T> {
    pub fn set(&self, v: T) {
        self.value.store(Some(Arc::new(v)));
    }
    pub fn get(&self) -> Option<Arc<T>> {
        self.value.load_full()
    }
}

/// Peak / RMS meter reading for one bus (AUD-52), linear amplitude per channel.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct MeterReading {
    pub peak: [f32; 2],
    pub rms: [f32; 2],
    pub peak_hold: [f32; 2],
    pub clipped: bool,
}

/// Generic named telemetry values (JSON) — for the web remote and plugins.
#[derive(Debug, Default)]
pub struct TelemetryHub {
    /// Live fader overrides between document configurations (including Show mode).
    pub bus_gains: RwLock<BTreeMap<String, f32>>,
    /// Local mixer display: log-spaced 40 Hz–20 kHz bands, -72..0 dBFS.
    pub master_spectrum: Slot<Vec<f32>>,
    pub spectrum_visible: Arc<std::sync::atomic::AtomicBool>,
    slots: RwLock<BTreeMap<String, Arc<Slot<serde_json::Value>>>>,
    meters: RwLock<BTreeMap<String, Arc<Slot<MeterReading>>>>,
}

impl TelemetryHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn slot_in<T>(map: &RwLock<BTreeMap<String, Arc<Slot<T>>>>, key: &str) -> Arc<Slot<T>> {
        if let Some(s) = map.read().unwrap_or_else(|e| e.into_inner()).get(key) {
            return Arc::clone(s);
        }
        let mut w = map.write().unwrap_or_else(|e| e.into_inner());
        Arc::clone(w.entry(key.to_owned()).or_default())
    }

    /// Get (or create) a value slot; writers should cache the returned `Arc`.
    pub fn slot(&self, key: &str) -> Arc<Slot<serde_json::Value>> {
        Self::slot_in(&self.slots, key)
    }
    pub fn meter(&self, bus: &str) -> Arc<Slot<MeterReading>> {
        Self::slot_in(&self.meters, bus)
    }
    pub fn snapshot_values(&self) -> BTreeMap<String, serde_json::Value> {
        self.slots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|(k, s)| s.get().map(|v| (k.clone(), (*v).clone())))
            .collect()
    }
    pub fn snapshot_meters(&self) -> BTreeMap<String, MeterReading> {
        self.meters
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|(k, s)| s.get().map(|v| (k.clone(), (*v).clone())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_value_wins() {
        let hub = TelemetryHub::new();
        let s = hub.slot("pos");
        s.set(serde_json::json!(1));
        s.set(serde_json::json!(2));
        assert_eq!(hub.snapshot_values()["pos"], 2);
        hub.meter("Master").set(MeterReading {
            clipped: true,
            ..Default::default()
        });
        assert!(hub.snapshot_meters()["Master"].clipped);
    }
}

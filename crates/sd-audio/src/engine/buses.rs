//! Control-side bus table: stable RT slots per bus id, solo logic (AUD-40), graph building.

use std::collections::HashMap;
use std::sync::Arc;

use sd_model::entities::{Bus, Buses};
use sd_model::ids::BusId;

use crate::dsp::curve::MAX_BUS_DB;
use crate::dsp::{Limiter, db_to_lin};
use crate::error::AudioError;
use crate::meter::MeterBus;
use crate::rt::{BusRt, Graph, MAX_BUS_SLOTS, MeterTap};

#[derive(Debug, Clone)]
struct Entry {
    id: String,
    name: String,
    slot: u16,
    parent: Option<usize>,
    mute: bool,
    solo: bool,
}

#[derive(Debug, Default)]
pub(crate) struct BusTable {
    entries: Vec<Entry>,
    master: usize,
    /// Persistent id → (slot, tap) so meters and slots survive reconfiguration.
    known: HashMap<String, (u16, Arc<MeterTap>)>,
}

fn limiter_for(bus: &Bus, rate: u32) -> Option<Limiter> {
    let l = bus.limiter.as_ref().filter(|l| l.enabled)?;
    let la = l
        .lookahead_us
        .to_samples(rate)
        .clamp(1, u64::from(rate) / 10) as usize;
    let rel = l.release_us.to_samples(rate).min(u64::from(rate) * 10) as usize;
    Some(Limiter::new(l.ceiling_db.min(0.0), la, rel))
}

pub(crate) fn bus_gain(db: f32) -> f32 {
    db_to_lin(db.min(MAX_BUS_DB))
}

impl BusTable {
    fn alloc_slot(&mut self, id: &str, used: &[u16]) -> Result<(u16, Arc<MeterTap>), AudioError> {
        if let Some(k) = self.known.get(id) {
            return Ok(k.clone());
        }
        let taken: Vec<u16> = self
            .known
            .values()
            .map(|(s, _)| *s)
            .chain(used.iter().copied())
            .collect();
        let slot = (0..MAX_BUS_SLOTS as u16)
            .find(|s| !taken.contains(s))
            .or_else(|| {
                // recycle a slot of a bus that no longer exists
                let live: Vec<&str> = self.entries.iter().map(|e| e.id.as_str()).collect();
                let stale = self
                    .known
                    .iter()
                    .find(|(k, _)| !live.contains(&k.as_str()))?;
                Some(stale.1.0)
            })
            .ok_or_else(|| AudioError::Limit(format!("more than {MAX_BUS_SLOTS} buses")))?;
        self.known.retain(|_, v| v.0 != slot);
        let v = (slot, MeterTap::new());
        self.known.insert(id.to_owned(), v.clone());
        Ok(v)
    }

    /// Rebuild entries from the document and produce the RT graph.
    pub fn build(
        &mut self,
        buses: &Buses,
        rate: u32,
        delay_frames: usize,
    ) -> Result<(Graph, Vec<MeterBus>), AudioError> {
        if buses.buses.len() > MAX_BUS_SLOTS {
            return Err(AudioError::Limit(format!(
                "more than {MAX_BUS_SLOTS} buses"
            )));
        }
        let master = buses
            .buses
            .iter()
            .position(|b| b.parent.is_none())
            .ok_or_else(|| AudioError::Config("no master bus (a bus without parent)".into()))?;
        let mut entries = Vec::with_capacity(buses.buses.len());
        let mut taps = Vec::with_capacity(buses.buses.len());
        let mut used = Vec::new();
        for b in &buses.buses {
            let (slot, tap) = self.alloc_slot(b.id.as_str(), &used)?;
            used.push(slot);
            taps.push(tap);
            entries.push(Entry {
                id: b.id.as_str().to_owned(),
                name: b.name.clone(),
                slot,
                parent: None,
                mute: b.mute,
                solo: b.solo,
            });
        }
        for (i, b) in buses.buses.iter().enumerate() {
            if i == master {
                continue;
            }
            let p = b
                .parent
                .as_ref()
                .and_then(|p| buses.buses.iter().position(|x| &x.id == p));
            entries[i].parent = Some(match p {
                Some(p) if p != i => p,
                _ => master,
            });
        }
        self.entries = entries;
        self.master = master;
        let solo = self.solo_mutes();
        let rt: Vec<BusRt> = buses
            .buses
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let e = &self.entries[i];
                let ducking_source = b.ducking.as_ref().and_then(|d| {
                    if d.enabled {
                        buses.buses.iter().position(|x| x.id == d.source)
                    } else {
                        None
                    }
                });
                let ducking_params = b
                    .ducking
                    .as_ref()
                    .map(|d| (d.threshold_db, d.reduction_db, d.attack_ms, d.release_ms));
                BusRt::new(
                    e.slot,
                    e.parent,
                    ducking_source,
                    bus_gain(b.gain_db),
                    b.pan.clamp(-1.0, 1.0),
                    b.mute,
                    solo[i].1,
                    &b.eq,
                    ducking_params,
                    limiter_for(b, rate),
                    rate,
                    Arc::clone(&taps[i]),
                )
            })
            .collect();
        let meters = self
            .entries
            .iter()
            .zip(&taps)
            .map(|(e, t)| MeterBus {
                name: e.name.clone(),
                tap: Arc::clone(t),
            })
            .collect();
        Ok((Graph::new(rt, master, delay_frames), meters))
    }

    fn index_of(&self, key: &BusId) -> Option<usize> {
        let k = key.as_str();
        self.entries.iter().position(|e| e.id == k).or_else(|| {
            self.entries
                .iter()
                .position(|e| e.name.eq_ignore_ascii_case(k))
        })
    }

    pub fn slot_of(&self, key: &BusId) -> Option<u16> {
        self.index_of(key).map(|i| self.entries[i].slot)
    }

    pub fn set_mute(&mut self, key: &BusId, mute: bool) -> Option<u16> {
        let i = self.index_of(key)?;
        self.entries[i].mute = mute;
        Some(self.entries[i].slot)
    }

    pub fn set_solo(&mut self, key: &BusId, solo: bool) -> bool {
        match self.index_of(key) {
            Some(i) => {
                self.entries[i].solo = solo;
                true
            }
            None => false,
        }
    }

    fn is_ancestor(&self, anc: usize, mut i: usize) -> bool {
        let mut guard = 0;
        while let Some(p) = self.entries[i].parent {
            if p == anc {
                return true;
            }
            i = p;
            guard += 1;
            if guard > self.entries.len() {
                break;
            }
        }
        false
    }

    /// `(slot, solo_muted)` for every bus: when any bus is soloed, buses that are neither
    /// soloed nor on a soloed bus's path are muted. Master is never solo-muted.
    pub fn solo_mutes(&self) -> Vec<(u16, bool)> {
        let soloed: Vec<usize> = (0..self.entries.len())
            .filter(|&i| self.entries[i].solo)
            .collect();
        (0..self.entries.len())
            .map(|i| {
                let e = &self.entries[i];
                let related = soloed
                    .iter()
                    .any(|&s| s == i || self.is_ancestor(s, i) || self.is_ancestor(i, s));
                let muted = !soloed.is_empty() && i != self.master && !related;
                (e.slot, muted)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aud_40_solo_mutes_siblings_but_not_path() {
        let buses = Buses::default_set();
        let mut t = BusTable::default();
        t.build(&buses, 48_000, 0).unwrap();
        let music = buses.by_name_or_id("Music").unwrap().id.clone();
        assert!(t.solo_mutes().iter().all(|(_, m)| !m));
        t.set_solo(&music, true);
        let m = t.solo_mutes();
        let muted: Vec<bool> = m.iter().map(|x| x.1).collect();
        // order: Master, Music, Presentation
        assert_eq!(muted, vec![false, false, true]);
    }

    #[test]
    fn slots_are_stable_across_rebuilds_and_names_resolve() {
        let buses = Buses::default_set();
        let mut t = BusTable::default();
        t.build(&buses, 48_000, 0).unwrap();
        let sfx = buses.by_name_or_id("Presentation").unwrap().id.clone();
        let s1 = t.slot_of(&sfx).unwrap();
        t.build(&buses, 48_000, 0).unwrap();
        assert_eq!(t.slot_of(&sfx), Some(s1));
        assert_eq!(t.slot_of(&BusId::from_raw("presentation")), Some(s1));
    }
}

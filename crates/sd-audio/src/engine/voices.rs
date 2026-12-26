//! Voice lifecycle on the control thread: preload (P-5, RT-03), start (CLK-03), voice limit
//! with stealing (AUD-66), seek (AUD-23).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::RingBuffer;
use sd_core::engines::{AudioEvent, VoiceId, VoiceSpec};
use sd_model::TimeUs;
use sd_model::entities::Curve;

use super::Engine;
use crate::dsp::db_to_lin;
use crate::error::AudioError;
use crate::io::{Feeder, IoCmd, OpenRequest, PreloadData, PreloadKey};
use crate::rt::{Cmd, Source, SourceShared, Voice, VoiceParams, VoiceShared};

#[derive(Debug)]
pub(crate) struct VoiceEntry {
    pub shared: Arc<VoiceShared>,
    pub source: Arc<SourceShared>,
    pub spec: VoiceSpec,
    pub seq: u64,
    pub stopping: bool,
    pub failed: bool,
}

#[derive(Debug)]
pub(crate) struct PreloadReady {
    pub head: Arc<[f32]>,
    pub spare: Option<Box<Feeder>>,
    pub duration: Option<TimeUs>,
}

#[derive(Debug)]
pub(crate) enum PreloadEntry {
    Loading,
    Ready(PreloadReady),
    Failed(String),
}

fn key_of(spec: &VoiceSpec) -> PreloadKey {
    PreloadKey {
        path: spec.path.clone(),
        start: spec.start,
    }
}

fn request(spec: &VoiceSpec, origin: u64, skip: u64) -> OpenRequest {
    OpenRequest {
        path: spec.path.clone(),
        start: spec.start,
        end: spec.end,
        looping: spec.looping,
        origin,
        skip,
    }
}

fn check_exists(spec: &VoiceSpec) -> Result<(), AudioError> {
    // A single stat: cheap enough for the control thread, gives an immediate typed error.
    if spec.path.is_file() {
        Ok(())
    } else {
        Err(AudioError::NotFound(spec.path.clone()))
    }
}

impl Engine {
    pub(super) fn preload_impl(&mut self, spec: &VoiceSpec) -> Result<(), AudioError> {
        check_exists(spec)?;
        let key = key_of(spec);
        if matches!(
            self.preloads.get(&key),
            Some(PreloadEntry::Loading | PreloadEntry::Ready(_))
        ) {
            return Ok(());
        }
        self.preloads.insert(key.clone(), PreloadEntry::Loading);
        let frames = self.cfg.secs_to_frames(self.cfg.preload_seconds);
        self.io.send_any(IoCmd::Preload {
            key,
            req: request(spec, 0, 0),
            frames,
        });
        Ok(())
    }

    pub(super) fn on_preloaded(
        &mut self,
        key: PreloadKey,
        result: Result<PreloadData, AudioError>,
    ) {
        // Dropped by `unload` in the meantime → discard.
        if !self.preloads.contains_key(&key) {
            return;
        }
        let path = key.path.clone();
        match result {
            Ok(d) => {
                let ready = PreloadReady {
                    head: d.head,
                    spare: Some(d.feeder),
                    duration: d.duration,
                };
                self.preloads.insert(key, PreloadEntry::Ready(ready));
                self.events.push(AudioEvent::Preloaded {
                    path,
                    ok: true,
                    error: None,
                });
            }
            Err(e) => {
                let msg = e.to_string();
                self.preloads.insert(key, PreloadEntry::Failed(msg.clone()));
                self.events.push(AudioEvent::Preloaded {
                    path,
                    ok: false,
                    error: Some(msg),
                });
            }
        }
    }

    /// AUD-66: if the limit is reached, fade out the oldest voice and report it.
    fn enforce_voice_limit(&mut self) {
        let active = self.voices.values().filter(|v| !v.stopping).count();
        if active < self.cfg.max_voices {
            return;
        }
        let oldest = self
            .voices
            .iter()
            .filter(|(_, v)| !v.stopping)
            .min_by_key(|(_, v)| v.seq);
        if let Some((&id, _)) = oldest {
            let frames = self.cfg.frames(self.cfg.steal_fade);
            if self
                .send(Cmd::Stop {
                    id,
                    frames,
                    curve: Curve::EqualPower,
                })
                .is_ok()
            {
                if let Some(v) = self.voices.get_mut(&id) {
                    v.stopping = true;
                }
                self.events.push(AudioEvent::VoiceLimit { stolen: id });
            }
        }
    }

    pub(super) fn start_impl(&mut self, spec: VoiceSpec) -> Result<VoiceId, AudioError> {
        check_exists(&spec)?;
        self.enforce_voice_limit();
        let id = VoiceId(self.next_id);
        self.next_id += 1;
        let rate = self.cfg.sample_rate;
        let (head, spare, duration) = match self.preloads.get_mut(&key_of(&spec)) {
            Some(PreloadEntry::Ready(r)) => (Some(Arc::clone(&r.head)), r.spare.take(), r.duration),
            _ => (None, None, None),
        };
        let cap = (self.cfg.secs_to_frames(self.cfg.ring_seconds) as usize) * 2;
        let (producer, consumer) = RingBuffer::new(cap);
        let src_shared = SourceShared::new();
        let trim_start = spec.start.to_samples(rate);
        let voice_shared = VoiceShared::new(trim_start);
        if let Some(d) = duration {
            voice_shared
                .duration_us
                .store(d.as_micros(), Ordering::Relaxed);
        }
        let head_frames = head.as_ref().map_or(0, |h| (h.len() / 2) as u64);
        match spare {
            Some(mut f) => {
                f.attach(producer, Arc::clone(&src_shared), 0);
                self.io.attach(id, spec.clock_locked, f);
            }
            None => {
                let open = IoCmd::Open {
                    id,
                    req: request(&spec, 0, head_frames),
                    producer,
                    shared: Arc::clone(&src_shared),
                    voice: Arc::clone(&voice_shared),
                };
                // Opening a movie may scan large MP4 tables before yielding PCM.
                // Never do that on a worker also feeding an audible music voice.
                if spec.clock_locked {
                    self.io.prepare_movie(open);
                } else {
                    self.io.prepare_start(open);
                }
            }
        }
        let source = Box::new(Source::new(head, consumer, Arc::clone(&src_shared), 0));
        let params = VoiceParams {
            id,
            bus_slot: self.buses.slot_of(&spec.bus).unwrap_or(u16::MAX),
            gain: db_to_lin(spec.gain_db),
            fade_in: (self.cfg.frames(spec.fade_in.duration), spec.fade_in.curve),
            fade_out: (self.cfg.frames(spec.fade_out.duration), spec.fade_out.curve),
            start_at: spec.at.map(|t| t.to_samples(rate)),
            trim_start,
            micro_fade: self.cfg.frames(self.cfg.micro_fade).max(1),
            clock_locked: spec.clock_locked,
        };
        let voice = Box::new(Voice::new(params, source, Arc::clone(&voice_shared)));
        if let Err(e) = self.send(Cmd::AddVoice(voice)) {
            voice_shared.finished.store(true, Ordering::Release);
            self.io.remove(id);
            return Err(e);
        }
        self.seq += 1;
        let entry = VoiceEntry {
            shared: voice_shared,
            source: src_shared,
            spec,
            seq: self.seq,
            stopping: false,
            failed: false,
        };
        self.voices.insert(id, entry);
        Ok(id)
    }

    pub(super) fn seek_impl(&mut self, id: VoiceId, position: TimeUs) {
        let rate = self.cfg.sample_rate;
        let Some(v) = self.voices.get(&id) else {
            return;
        };
        if v.stopping || v.shared.finished.load(Ordering::Acquire) {
            return;
        }
        if self.cmd_tx.is_full() {
            self.deferred_seeks.insert(id, position);
            return;
        }
        let mut origin = position.saturating_sub(v.spec.start).to_samples(rate);
        let loop_len = v.source.loop_frames.load(Ordering::Relaxed);
        if loop_len > 0 {
            origin %= loop_len;
        }
        let spec = v.spec.clone();
        let voice_shared = Arc::clone(&v.shared);
        let cap = (self.cfg.secs_to_frames(self.cfg.ring_seconds) as usize) * 2;
        let (producer, consumer) = RingBuffer::new(cap);
        let src_shared = SourceShared::new();
        let source = Box::new(Source::new(None, consumer, Arc::clone(&src_shared), origin));
        let fade = self.cfg.frames(self.cfg.micro_fade).max(1);
        if self.send(Cmd::Seek { id, source, fade }).is_err() {
            return;
        }
        let open = IoCmd::Open {
            id,
            req: request(&spec, origin, 0),
            producer,
            shared: Arc::clone(&src_shared),
            voice: voice_shared,
        };
        if spec.clock_locked {
            self.io.prepare_movie(open)
        } else {
            self.io.prepare_seek(open)
        }
        if let Some(v) = self.voices.get_mut(&id) {
            v.source.superseded.store(true, Ordering::Release);
            v.source = src_shared;
        }
    }

    /// Send a per-voice command if the voice is known.
    pub(super) fn voice_cmd(&mut self, id: VoiceId, make: impl FnOnce(&Engine, VoiceId) -> Cmd) {
        self.maintain();
        if self.voices.contains_key(&id) {
            let cmd = make(self, id);
            if matches!(cmd, Cmd::Stop { .. }) {
                if let Some(v) = self.voices.get_mut(&id) {
                    v.stopping = true;
                }
            }
            let _ = self.send(cmd);
        }
    }

    /// Engine-side preload status (for UI/preflight).
    pub fn preload_status(&self, spec: &VoiceSpec) -> Option<Result<bool, String>> {
        match self.preloads.get(&key_of(spec))? {
            PreloadEntry::Loading => Some(Ok(false)),
            PreloadEntry::Ready(_) => Some(Ok(true)),
            PreloadEntry::Failed(e) => Some(Err(e.clone())),
        }
    }

    /// Voices alive on the control side (not yet reported finished).
    pub fn active_voice_count(&self) -> usize {
        self.voices.len()
    }
}

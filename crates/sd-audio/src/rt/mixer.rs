//! The mixer: owns the RT graph and the voice pool; drains commands, renders blocks.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::{Consumer, Producer, PushError};

use super::voice::{Ctx, Outcome};
use super::{Cmd, EngineShared, Garbage, Graph, MAX_BLOCK, RtEvent, Voice, dispose};
use sd_core::engines::VoiceId;

#[derive(Debug)]
pub struct Mixer {
    graph: Box<Graph>,
    voices: Vec<Option<Box<Voice>>>,
    cmd_rx: Consumer<Cmd>,
    evt_tx: Producer<RtEvent>,
    garbage_tx: Producer<Garbage>,
    scratch: Vec<f32>,
    spectrum: Option<crate::spectrum::Tap>,
    shared: Arc<EngineShared>,
    /// Smoothing ramp for mute/pan/graph changes (RT-02).
    param_ramp: u32,
}

impl Mixer {
    pub fn new(
        graph: Box<Graph>,
        voice_slots: usize,
        cmd_rx: Consumer<Cmd>,
        evt_tx: Producer<RtEvent>,
        garbage_tx: Producer<Garbage>,
        shared: Arc<EngineShared>,
        param_ramp: u32,
    ) -> Self {
        let mut voices = Vec::with_capacity(voice_slots);
        voices.resize_with(voice_slots, || None);
        Self {
            graph,
            voices,
            cmd_rx,
            evt_tx,
            garbage_tx,
            scratch: vec![0.0; MAX_BLOCK * 2],
            spectrum: None,
            shared,
            param_ramp,
        }
    }

    pub fn shared(&self) -> &Arc<EngineShared> {
        &self.shared
    }

    pub(crate) fn set_spectrum_tap(&mut self, tap: crate::spectrum::Tap) {
        self.spectrum = Some(tap);
    }

    /// Number of occupied voice slots (diagnostics).
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.is_some()).count()
    }

    fn voice_mut(&mut self, id: VoiceId) -> Option<&mut Voice> {
        self.voices
            .iter_mut()
            .flatten()
            .find(|v| v.id == id)
            .map(|b| &mut **b)
    }

    fn add_voice(&mut self, v: Box<Voice>) {
        if let Some(slot) = self.voices.iter_mut().find(|s| s.is_none()) {
            *slot = Some(v);
        } else {
            let _ = self.evt_tx.push(RtEvent::Rejected(v.id));
            dispose(&mut self.garbage_tx, Garbage::Voice(v), &self.shared);
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        let ramp = self.param_ramp;
        match cmd {
            Cmd::AddVoice(v) => self.add_voice(v),
            Cmd::Stop { id, frames, curve } => {
                if let Some(v) = self.voice_mut(id) {
                    v.stop(frames, curve);
                }
            }
            Cmd::Pause { id, frames, curve } => {
                if let Some(v) = self.voice_mut(id) {
                    v.pause(frames, curve);
                }
            }
            Cmd::Resume { id, frames, curve } => {
                if let Some(v) = self.voice_mut(id) {
                    v.resume(frames, curve);
                }
            }
            Cmd::Seek { id, source, fade } => {
                let mut ctx = Ctx {
                    garbage: &mut self.garbage_tx,
                    shared: &self.shared,
                };
                match self.voices.iter_mut().flatten().find(|v| v.id == id) {
                    Some(v) => v.seek(source, fade, &mut ctx),
                    None => dispose(ctx.garbage, Garbage::Source(source), ctx.shared),
                }
            }
            Cmd::VoiceGain {
                id,
                gain,
                frames,
                curve,
            } => {
                if let Some(v) = self.voice_mut(id) {
                    v.set_gain(gain, frames, curve);
                }
            }
            Cmd::BusGain {
                slot,
                gain,
                frames,
                curve,
            } => {
                if let Some(b) = self.graph.bus_mut(slot) {
                    b.set_gain(gain, frames, curve);
                }
            }
            Cmd::BusPan { slot, pan, frames } => {
                if let Some(b) = self.graph.bus_mut(slot) {
                    b.set_pan(pan, frames);
                }
            }
            Cmd::BusMute { slot, mute } => {
                if let Some(b) = self.graph.bus_mut(slot) {
                    b.set_mute(mute, ramp);
                }
            }
            Cmd::BusSoloMute { slot, muted } => {
                if let Some(b) = self.graph.bus_mut(slot) {
                    b.set_solo_mute(muted, ramp);
                }
            }
            Cmd::BusTest { slot, signal } => {
                if let Some(b) = self.graph.bus_mut(slot) {
                    b.set_test(signal);
                }
            }
            Cmd::SetGraph(mut g) => {
                g.adopt(&mut self.graph, ramp);
                let old = std::mem::replace(&mut self.graph, g);
                dispose(&mut self.garbage_tx, Garbage::Graph(old), &self.shared);
            }
            #[cfg(test)]
            #[allow(clippy::panic)]
            Cmd::Panic => panic!("injected RT panic (test)"),
        }
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.cmd_rx.pop() {
            self.handle(cmd);
        }
    }

    /// Render interleaved stereo into `out` starting at the current master-clock frame.
    /// Does **not** advance the clock (the callback does). RT-safe.
    pub fn render(&mut self, out: &mut [f32]) {
        self.drain_commands();
        let mut frame = self.shared.frames.load(Ordering::Acquire);
        for chunk in out.chunks_mut(MAX_BLOCK * 2) {
            let n = chunk.len() / 2;
            self.render_block(&mut chunk[..n * 2], n, frame);
            frame += n as u64;
        }
    }

    fn render_block(&mut self, out: &mut [f32], n: usize, frame: u64) {
        self.graph.clear(n);
        for slot in self.voices.iter_mut() {
            let Some(v) = slot.as_mut() else { continue };
            let outcome = if v.is_finished() {
                Outcome::Finished
            } else {
                let bus = self.graph.input(v.bus_slot, n);
                let mut ctx = Ctx {
                    garbage: &mut self.garbage_tx,
                    shared: &self.shared,
                };
                v.render(bus, &mut self.scratch, n, frame, &mut ctx)
            };
            if outcome == Outcome::Alive {
                continue;
            }
            if !v.reported {
                let ev = if outcome == Outcome::Failed {
                    RtEvent::Failed(v.id)
                } else {
                    RtEvent::Finished(v.id)
                };
                if self.evt_tx.push(ev).is_err() {
                    continue; // retry next block
                }
                v.reported = true;
            }
            if let Some(b) = slot.take() {
                if let Err(PushError::Full(g)) = self.garbage_tx.push(Garbage::Voice(b)) {
                    match g {
                        Garbage::Voice(b) => *slot = Some(b), // retry next block
                        other => dispose(&mut self.garbage_tx, other, &self.shared),
                    }
                }
            }
        }
        let meters = self.shared.meters_enabled.load(Ordering::Relaxed);
        self.graph.process(n, out, meters);
        if let Some(tap) = &mut self.spectrum {
            tap.record(out);
        }
    }

    /// RT-05 recovery, called from the control thread while it holds the mixer lock: install
    /// a fresh graph, drop queued commands and hand back all voices (they are failed).
    pub(crate) fn reset_after_panic(&mut self, graph: Box<Graph>) -> usize {
        let old = std::mem::replace(&mut self.graph, graph);
        drop(old);
        while self.cmd_rx.pop().is_ok() {}
        self.voices.iter_mut().filter_map(Option::take).count()
    }
}

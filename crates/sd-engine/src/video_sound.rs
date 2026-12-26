//! Sound of videos (VID-40): the video backend shows only the picture, so the Show Runner
//! plays the file's audio track through the audio engine on a bus, next to the picture.
//!
//! * Both start at the **same planned master-clock time** (CLK-03): the voice gets `at`, the
//!   video gets `show_at(start_in)`; whichever side is ready late skips ahead instead of
//!   starting late (`VoiceSpec::clock_locked`, video timeline anchoring), so they stay in
//!   sync.
//! * Every transport action on a layer goes through the helpers here, so the sound follows
//!   the picture: pause/resume, seek, loop, clear (with the same fade), stop, panic, global
//!   pause, a document or another video taking the layer.
//! * Bus: the media cue's `bus` param, else a bus named `Video` if the project has one, else
//!   `Master` (always present, metered). Level: `volume_db`; `mute` = no sound at all.
//!   Layer opacity never changes the volume.
//! * Files without an audio track play silent without a message; a track the decoder cannot
//!   read (e.g. Opus, AC-3) raises one warning per file and the picture plays silent.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use sd_core::engines::{LayerSlot, Ramp, Transition, VoiceId, VoiceSpec};
use sd_model::entities::{Asset, Curve};
use sd_model::ids::BusId;
use sd_model::{AlertLevel, TimeUs};

use crate::params::{LoopSpec, MediaParams, OnEndSpec};
use crate::runner::ShowRunner;

/// Planned start delay of an armed video (decoder open, first frame decoded, sound
/// preloaded): ≈ one audio buffer plus margin, so the voice starts sample-accurately. The
/// first frame is on screen at once (held), NFR-03.
pub const AV_LEAD_ARMED: TimeUs = TimeUs::from_millis(30);
/// Planned start delay of a video that was not armed (Screens tab, unarmed GO): about the
/// time the ffmpeg decoder needs to deliver its first frame (≈ 80–150 ms measured), so the
/// beginning of the sound is not skipped. If the picture is later still, it skips ahead.
pub const AV_LEAD_UNARMED: TimeUs = TimeUs::from_millis(150);
/// `OnEnd::FadeOut` duration of the video engine (sd-video `DEFAULT_END_FADE`).
const END_FADE: TimeUs = TimeUs::from_millis(1_000);
/// Sound fade when the picture ends (the track may be a little longer than the picture).
const END_STOP: TimeUs = TimeUs::from_millis(50);
/// Name of the bus used for video sound when the cue does not name one.
pub const VIDEO_BUS: &str = "Video";

/// Runtime bookkeeping for video sound.
#[derive(Debug, Default)]
pub(crate) struct VideoSoundState {
    /// Video files whose sound was preloaded (their preload failures are ours to report).
    preloaded: HashSet<PathBuf>,
    /// Files known to have no playable sound: not tried again.
    silent: HashSet<PathBuf>,
    /// Files already reported as unsupported (one warning per file).
    warned: HashSet<PathBuf>,
}

/// `true` when the decoder said the file simply has no audio track (silent video).
fn is_no_audio_track(error: &str) -> bool {
    error.contains("no playable audio track")
}

/// The fade the sound takes for a video transition (dissolve → same length, cut → micro).
pub(crate) fn transition_fade(t: Transition) -> Ramp {
    match t {
        Transition::Dissolve(r) => r,
        Transition::Cut => Ramp::INSTANT,
    }
}

impl ShowRunner {
    /// Bus for a video's sound: explicit `bus`, else `Video`, else `Master`.
    pub(crate) fn video_bus(&mut self, bus: Option<&str>) -> Option<BusId> {
        if let Some(b) = bus {
            match self.bus_id(b) {
                Ok(id) => return Some(id),
                Err(_) => self.alert(
                    AlertLevel::Warning,
                    "video.sound_bus",
                    format!("bus «{b}» for the video sound does not exist; using the default"),
                    "Choose an existing bus in the cue's settings.",
                ),
            }
        }
        self.doc
            .buses
            .by_name_or_id(VIDEO_BUS)
            .or_else(|| self.doc.buses.master())
            .map(|b| b.id.clone())
    }

    /// Voice for the sound of `asset` at `path` (without the start time), or `None` when the
    /// video is muted or known to have no sound.
    pub(crate) fn video_voice_spec(
        &mut self,
        p: &MediaParams,
        asset: &Asset,
        path: &Path,
    ) -> Option<VoiceSpec> {
        if p.mute || self.vs.silent.contains(path) {
            return None;
        }
        // Probed at import (has a picture size) and no audio stream reported → silent.
        let pr = &asset.probe;
        if pr.width.is_some() && pr.channels.is_none() && pr.sample_rate.is_none() {
            return None;
        }
        let bus = self.video_bus(p.bus.as_deref())?;
        let mut spec = VoiceSpec::new(path, bus);
        spec.gain_db = p.volume_db;
        spec.start = p.in_us;
        // A loop must be exactly as long as the picture's loop (container duration).
        spec.end = p.out_us.or(if p.looping == LoopSpec::None {
            None
        } else {
            pr.duration_us
        });
        spec.looping = p.looping.into();
        if p.on_end == OnEndSpec::FadeOut {
            spec.fade_out = Ramp::new(END_FADE, Curve::Linear);
        }
        spec.clock_locked = true;
        Some(spec)
    }

    /// Preload the sound of an armed video (P-5) next to the decoder's preroll.
    pub(crate) fn preload_video_sound(&mut self, spec: &VoiceSpec) {
        self.vs.preloaded.insert(spec.path.clone());
        if let Err(e) = self.e.audio.preload(spec) {
            tracing::debug!(path = %spec.path.display(), "video sound preload: {e}");
        }
    }

    /// Start the sound of a video at master time `at` (the picture is anchored there too).
    pub(crate) fn start_video_sound(&mut self, mut spec: VoiceSpec, at: TimeUs) -> Option<VoiceId> {
        spec.at = Some(at);
        let path = spec.path.clone();
        match self.e.audio.start(spec) {
            Ok(v) => Some(v),
            Err(e) => {
                self.video_sound_failed(&path, &e.to_string());
                None
            }
        }
    }

    /// The sound of `path` cannot be played: silent videos quietly, others with one warning.
    fn video_sound_failed(&mut self, path: &Path, error: &str) {
        self.vs.silent.insert(path.to_path_buf());
        if is_no_audio_track(error) {
            tracing::debug!(path = %path.display(), "video has no sound");
            return;
        }
        if self.vs.warned.insert(path.to_path_buf()) {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into(),
            );
            self.alert(
                AlertLevel::Warning,
                "video.sound",
                format!("the sound of «{name}» cannot be played ({error}); the picture plays without sound"),
                "Check that FFmpeg is installed (for AC-3/DTS/TrueHD/Opus) or re-encode the audio track (e.g. to AAC).",
            );
        }
    }

    /// Audio engine reported a failed preload: ours if it is a video file.
    pub(crate) fn video_preload_failed(&mut self, path: &Path, error: &str) -> bool {
        if !self.vs.preloaded.remove(path) {
            return false;
        }
        self.video_sound_failed(path, error);
        true
    }

    /// A voice ended / failed: if it is a layer's sound, forget it (and report a failure).
    /// Returns `true` when the voice belonged to a layer.
    pub(crate) fn layer_voice_ended(&mut self, v: VoiceId, error: Option<&str>) -> bool {
        if let Some(slot) = self
            .slide_audio
            .iter()
            .find_map(|(s, id)| (*id == Some(v)).then(|| s.clone()))
        {
            self.slide_audio.insert(slot, None);
            if let Some(e) = error.filter(|e| !is_no_audio_track(e)) {
                self.alert(
                    AlertLevel::Warning,
                    "doc.audio",
                    e,
                    "Check the embedded audio track.",
                );
            }
            return true;
        }
        let Some((slot, path)) = self
            .layer_media
            .iter()
            .find_map(|(s, m)| (m.audio == Some(v)).then(|| (s.clone(), m.audio_path.clone())))
        else {
            return false;
        };
        if let Some(m) = self.layer_media.get_mut(&slot) {
            m.audio = None;
        }
        if let (Some(e), Some(p)) = (error, path) {
            self.video_sound_failed(&p, e);
        }
        true
    }

    /// The sound of a slot, if playing.
    pub(crate) fn slot_audio(&self, slot: &LayerSlot) -> Option<VoiceId> {
        self.slide_audio
            .get(slot)
            .copied()
            .flatten()
            .or_else(|| self.layer_media.get(slot).and_then(|m| m.audio))
    }

    /// Stop a slot's sound with `fade` (the picture is handled by the caller).
    pub(crate) fn stop_slot_audio(&mut self, slot: &LayerSlot, fade: Ramp) {
        self.slide_paused.remove(slot);
        if let Some(Some(v)) = self.slide_audio.remove(slot) {
            self.e.audio.stop(v, fade);
        }
        if let Some(v) = self.layer_media.get_mut(slot).and_then(|m| m.audio.take()) {
            self.e.audio.stop(v, fade);
        }
    }

    /// Forget what is on a slot; its sound stops with `fade` (the picture's transition).
    pub(crate) fn remove_layer_media(&mut self, slot: &LayerSlot, fade: Ramp) {
        self.stop_slot_audio(slot, fade);
        self.layer_media.remove(slot);
    }

    /// Pause / resume picture and sound of a slot together. The sound uses the 5 ms
    /// anti-click fade only: a longer fade would let it run ahead of the frozen picture.
    pub(crate) fn pause_slot(&mut self, slot: &LayerSlot, pause: bool) {
        if self.slide_audio.contains_key(slot) {
            self.slide_paused.insert(slot.clone(), pause);
            self.sync_slide_pause(slot);
        } else {
            self.set_slot_paused(slot, pause);
        }
    }

    pub(crate) fn sync_slide_pause(&mut self, slot: &LayerSlot) {
        let pause = self.screens.get(&slot.screen).is_some_and(|s| s.freeze)
            || self.paused_at.is_some()
            || self.slide_paused.get(slot) == Some(&true);
        self.set_slot_paused(slot, pause);
    }

    fn set_slot_paused(&mut self, slot: &LayerSlot, pause: bool) {
        let v = self.slot_audio(slot);
        if pause {
            self.e.video.pause(slot);
            if let Some(v) = v {
                self.e.audio.pause(v, Ramp::INSTANT);
            }
        } else {
            self.e.video.resume(slot);
            if let Some(v) = v {
                self.e.audio.resume(v, Ramp::INSTANT);
            }
        }
    }

    /// Seek picture and sound of a slot to a media position.
    pub(crate) fn seek_slot(&mut self, slot: &LayerSlot, position: TimeUs) {
        self.e.video.seek(slot, position);
        if let Some(v) = self.slot_audio(slot) {
            self.e.audio.seek(v, position);
        }
    }

    /// The picture ended (or failed): end its sound too (a track may outlast the picture).
    pub(crate) fn slot_content_ended(&mut self, slot: &LayerSlot) {
        self.stop_slot_audio(slot, Ramp::linear(END_STOP));
    }

    /// Volume of a layer's video sound (timeline automation, VID-14).
    pub(crate) fn set_slot_volume(&mut self, slot: &LayerSlot, volume_db: f32, ramp: Ramp) {
        self.e.video.set_volume(slot, volume_db, ramp);
        if let Some(v) = self.slot_audio(slot) {
            self.e.audio.set_voice_gain(v, volume_db, ramp);
        }
    }
}

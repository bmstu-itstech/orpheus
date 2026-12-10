//! MIDI controllers in the running app (CTL-20/22, CTL-42…45): owns the [`MidiSurface`],
//! applies the app-level [`MidiSettings`] live, and gives value mappings a view of the
//! project ([`DocTargets`]: current fader / opacity / mute values, persisting settled values
//! like the mixer does on release).
//!
//! Starting MIDI never blocks or fails the app: the GUI starts it on a background thread and
//! a missing MIDI subsystem only shows up as an error line in the MIDI dialog.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sd_core::CoreHandle;
use sd_io_control::fader;
use sd_io_control::midi::{MidiConfig, MidiFilter, MidiSurface, TargetState};
use sd_io_control::{ControlSurface, SharedMappings, SurfaceStatus};
use sd_model::entities::{ControlSource, Screen};
use sd_model::{Command, CommandPayload, CommandSource, Document};
use sd_storage::MidiSettings;

/// Reads targets from the project and persists settled values (as the mixer does on fader
/// release: `bus.update` / `screen.update`, one undo step; refused in Show mode).
#[derive(Clone)]
pub struct DocTargets {
    core: CoreHandle,
}

impl std::fmt::Debug for DocTargets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocTargets").finish_non_exhaustive()
    }
}

impl DocTargets {
    pub fn new(core: CoreHandle) -> Self {
        Self { core }
    }
}

/// Layer of `screen` by id, name or 1-based number (like `layer.*` commands).
fn layer_index(screen: &Screen, layer: &str) -> Option<usize> {
    screen
        .layers
        .iter()
        .position(|l| l.id.as_str() == layer || l.name == layer)
        .or_else(|| {
            layer
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=screen.layers.len()).contains(n))
                .map(|n| n - 1)
        })
}

/// Current value of a target in `doc` (see [`TargetState::current`]).
pub fn current_in(doc: &Document, cmd: &CommandPayload) -> Option<f64> {
    use CommandPayload as C;
    let on = |b: bool| if b { 1.0 } else { 0.0 };
    match cmd {
        C::BusGain { target, .. } => doc
            .buses
            .by_name_or_id(target)
            .map(|b| fader::db_to_pos(f64::from(b.gain_db))),
        C::BusMute { target, .. } => doc.buses.by_name_or_id(target).map(|b| on(b.mute)),
        C::BusSolo { target, .. } => doc.buses.by_name_or_id(target).map(|b| on(b.solo)),
        C::LayerOpacity { screen, layer, .. } => {
            let s = doc.screen(screen)?;
            let i = layer_index(s, layer)?;
            Some(f64::from(s.layers[i].opacity))
        }
        _ => None,
    }
}

/// The edit that stores a live change in `doc` (`None` = nothing to store / unchanged).
pub fn persist_edit(doc: &Document, cmd: &CommandPayload) -> Option<CommandPayload> {
    use CommandPayload as C;
    match cmd {
        C::BusGain { target, db, .. } => {
            let mut b = doc.buses.by_name_or_id(target)?.clone();
            let db = (db * 10.0).round() / 10.0;
            if (b.gain_db - db).abs() < 0.05 {
                return None;
            }
            b.gain_db = db;
            Some(C::BusUpdate { bus: b })
        }
        C::BusMute { target, on } | C::BusSolo { target, on } => {
            let mut b = doc.buses.by_name_or_id(target)?.clone();
            let flag = if matches!(cmd, C::BusMute { .. }) {
                &mut b.mute
            } else {
                &mut b.solo
            };
            if *flag == *on {
                return None;
            }
            *flag = *on;
            Some(C::BusUpdate { bus: b })
        }
        C::LayerOpacity {
            screen,
            layer,
            value,
            ..
        } => {
            let mut s = (**doc.screen(screen)?).clone();
            let i = layer_index(&s, layer)?;
            let v = value.clamp(0.0, 1.0);
            if (s.layers[i].opacity - v).abs() < 0.001 {
                return None;
            }
            s.layers[i].opacity = v;
            Some(C::ScreenUpdate { screen: s })
        }
        _ => None,
    }
}

impl TargetState for DocTargets {
    fn current(&self, cmd: &CommandPayload) -> Option<f64> {
        current_in(&self.core.snapshot(), cmd)
    }

    fn persist(&self, cmd: &CommandPayload) {
        let Some(edit) = persist_edit(&self.core.snapshot(), cmd) else {
            return;
        };
        if let Err(e) = self.core.request(Command::new(CommandSource::Midi, edit)) {
            // Show mode (SAFE-01) and read-only projects refuse edits: the live value stays.
            tracing::debug!(target: "midi", "not persisted: {}", e.message);
        }
    }
}

/// App-level MIDI settings → surface configuration.
pub fn config_for(s: &MidiSettings) -> MidiConfig {
    MidiConfig {
        filter: MidiFilter {
            devices: s.devices.clone(),
            channels: s
                .channels
                .iter()
                .copied()
                .filter(|c| (1..=16).contains(c))
                .collect(),
        },
        feedback_output: s.feedback_output.clone().filter(|p| !p.trim().is_empty()),
        ..MidiConfig::default()
    }
}

/// The MIDI surface of the running app.
pub struct MidiControl {
    core: CoreHandle,
    mappings: Arc<SharedMappings>,
    surface: Mutex<Option<MidiSurface>>,
    settings: Mutex<MidiSettings>,
    /// `--midi`: run even when disabled in the settings.
    forced: Mutex<bool>,
    error: Mutex<Option<String>>,
}

impl std::fmt::Debug for MidiControl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidiControl").finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl MidiControl {
    pub fn new(core: CoreHandle, mappings: Arc<SharedMappings>, settings: MidiSettings) -> Self {
        Self {
            core,
            mappings,
            surface: Mutex::new(None),
            settings: Mutex::new(settings),
            forced: Mutex::new(false),
            error: Mutex::new(None),
        }
    }

    pub fn settings(&self) -> MidiSettings {
        lock(&self.settings).clone()
    }

    fn wanted(&self) -> bool {
        lock(&self.settings).enabled || *lock(&self.forced)
    }

    /// Start (or restart with the current settings) when enabled; stop when disabled.
    /// Errors (no MIDI subsystem) are kept for the dialog and returned.
    pub fn apply(&self) -> Result<(), String> {
        let cfg = config_for(&self.settings());
        let mut slot = lock(&self.surface);
        if !self.wanted() {
            if let Some(mut s) = slot.take() {
                s.stop();
            }
            *lock(&self.error) = None;
            return Ok(());
        }
        let r = match slot.as_mut() {
            Some(s) if s.is_running() => {
                if *s.config() == cfg {
                    Ok(())
                } else {
                    s.reconfigure(cfg)
                }
            }
            _ => {
                let sink: Arc<dyn sd_io_control::CommandSink> = Arc::new(self.core.clone());
                let mut s = MidiSurface::new(cfg, sink, Arc::clone(&self.mappings))
                    .with_state(Arc::new(DocTargets::new(self.core.clone())));
                let r = s.start();
                *slot = Some(s);
                r
            }
        };
        let r = r.map_err(|e| e.to_string());
        *lock(&self.error) = r.as_ref().err().cloned();
        if let Err(e) = &r {
            tracing::warn!(target: "midi", "MIDI unavailable: {e}");
        }
        r
    }

    /// Start now (`--midi` forces it on regardless of the settings).
    pub fn start(&self, forced: bool) -> Result<(), String> {
        *lock(&self.forced) = forced;
        self.apply()
    }

    /// Start on a background thread: the GUI never waits for the OS MIDI subsystem.
    pub fn start_async(self: &Arc<Self>, forced: bool) {
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("orpheus-midi-start".into())
            .spawn(move || {
                let _ = me.start(forced);
            });
        if let Err(e) = spawned {
            tracing::warn!("cannot start MIDI: {e}");
        }
    }

    /// New settings from the dialog, applied live.
    pub fn set_settings(&self, s: MidiSettings) -> Result<(), String> {
        *lock(&self.settings) = s;
        self.apply()
    }

    pub fn stop(&self) {
        if let Some(mut s) = lock(&self.surface).take() {
            s.stop();
        }
    }

    pub fn status(&self) -> Option<SurfaceStatus> {
        lock(&self.surface).as_ref().map(|s| s.status())
    }

    pub fn last_error(&self) -> Option<String> {
        lock(&self.error).clone()
    }

    /// Connected inputs, all inputs the OS reports (when running), monitor and activity.
    pub fn with_surface<R>(&self, f: impl FnOnce(&MidiSurface) -> R) -> Option<R> {
        lock(&self.surface).as_ref().map(f)
    }

    /// Next control received, or `None` after `timeout` / when cancelled / not running. The
    /// surface lock is held only to arm the learner.
    pub fn learn(&self, timeout: Duration) -> Option<ControlSource> {
        let rx = {
            let slot = lock(&self.surface);
            let s = slot.as_ref().filter(|s| s.is_running())?;
            s.learn()
        };
        let r = rx.recv_timeout(timeout).ok();
        if r.is_none() {
            self.cancel_learn();
        }
        r
    }

    pub fn cancel_learn(&self) {
        if let Some(s) = lock(&self.surface).as_ref() {
            s.cancel_learn();
        }
    }

    pub fn mappings(&self) -> &Arc<SharedMappings> {
        &self.mappings
    }
}

impl Drop for MidiControl {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use sd_model::entities::{Bus, Layer};

    fn doc() -> Document {
        let mut d = Document::new_default("T", "2026-01-01T00:00:00Z", "0");
        let mut s = Screen::new("Stage", 1920, 1080, 30);
        s.layers = vec![Layer::new("Back"), Layer::new("Front")];
        d.screens.push(Arc::new(s));
        d
    }

    #[test]
    fn ctl_43_fader_law_matches_the_ui() {
        for i in 0..=1000 {
            let p = f64::from(i) / 1000.0;
            assert_eq!(fader::pos_to_db(p), sd_ui::fader::pos_to_db(p), "{p}");
            let db = -100.0 + f64::from(i) * 0.115;
            assert_eq!(fader::db_to_pos(db), sd_ui::fader::db_to_pos(db), "{db}");
        }
        assert_eq!(
            fader::db_for_command(f64::NEG_INFINITY),
            sd_ui::fader::db_for_command(f64::NEG_INFINITY)
        );
    }

    #[test]
    fn ctl_43_targets_read_and_persist_like_the_mixer() {
        let d = doc();
        let music: Bus = d.buses.by_name_or_id("music").unwrap().clone();
        let gain = |db| CommandPayload::BusGain {
            target: music.id.as_str().to_owned(),
            db,
            ramp_us: None,
        };
        assert!((current_in(&d, &gain(0.0)).unwrap() - fader::UNITY_POS).abs() < 1e-9);
        // −6.04 dB → stored rounded to 0.1 dB, like a mixer fader release.
        match persist_edit(&d, &gain(-6.04)) {
            Some(CommandPayload::BusUpdate { bus }) => {
                assert!((bus.gain_db + 6.0).abs() < 1e-6);
                assert_eq!(bus.name, music.name);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(persist_edit(&d, &gain(0.01)), None, "unchanged");
        let mute = CommandPayload::BusMute {
            target: "Music".into(),
            on: true,
        };
        assert_eq!(current_in(&d, &mute), Some(0.0));
        assert!(matches!(
            persist_edit(&d, &mute),
            Some(CommandPayload::BusUpdate { bus }) if bus.mute
        ));
        let op = |layer: &str, value| CommandPayload::LayerOpacity {
            screen: "Stage".into(),
            layer: layer.into(),
            value,
            fade_us: None,
        };
        assert_eq!(current_in(&d, &op("2", 0.0)), Some(1.0));
        assert_eq!(current_in(&d, &op("Back", 0.0)), Some(1.0));
        assert_eq!(current_in(&d, &op("9", 0.0)), None);
        match persist_edit(&d, &op("Front", 0.25)) {
            Some(CommandPayload::ScreenUpdate { screen }) => {
                assert_eq!(screen.layers[1].opacity, 0.25);
                assert_eq!(screen.layers[0].opacity, 1.0);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(persist_edit(&d, &CommandPayload::Go), None);
    }

    #[test]
    fn ctl_44_settings_to_config() {
        let s = MidiSettings {
            enabled: true,
            devices: vec!["nano".into()],
            channels: vec![0, 1, 16, 17],
            feedback_output: Some("  ".into()),
        };
        let c = config_for(&s);
        assert_eq!(c.filter.channels, vec![1, 16]);
        assert_eq!(c.filter.devices, vec!["nano".to_owned()]);
        assert_eq!(c.feedback_output, None);
    }
}

//! Pure MIDI routing (CTL-20/42/43): an incoming event + the mapping table → what to run.
//!
//! * **Trigger** mappings (`value: None`) fire on press: Note On, Program Change, a CC or
//!   pitch bend rising through the middle (so a fader sweeping up fires once). Note Off is
//!   ignored, except that it releases a *momentary* mapping bound to the same note.
//!   [`TriggerMode::Toggle`] flips on/off commands (mute, blackout, pause/resume…).
//! * **Value** mappings (`value: Some`) turn CC / pitch bend / velocity into the value of the
//!   target command (`bus.gain` along the mixer fader law, `layer.opacity`), with range,
//!   invert, relative encoders and soft takeover ("pickup").
//!
//! The router never touches the document: the current value of a target comes from a
//! [`TargetState`] (the application reads the project; tests use fixed values).

use std::collections::HashMap;

use sd_model::CommandPayload;
use sd_model::entities::{
    Mapping, MappingContext, MidiMessageKind, TriggerMode, ValueEncoding, ValueParams,
};
use sd_model::ids::MappingId;

use super::parse::{MidiEvent, MidiOut, PITCH_BEND_MAX};
use crate::fader;
use crate::mapping::MappingResolver;

/// CC value from which a controller counts as "pressed".
pub const CC_ON_THRESHOLD: u8 = 64;
/// Values closer than this (share of the travel) count as equal.
pub const VALUE_TOLERANCE: f64 = 0.01;
/// Soft takeover: the control "catches" the target within this distance (≈ 2–3 CC steps).
pub const PICKUP_TOLERANCE: f64 = 0.025;
/// One detent of a relative encoder moves the target by `1 / RELATIVE_STEPS` of its range.
pub const RELATIVE_STEPS: f64 = 100.0;

/// What the application knows about targets. Called from the MIDI worker thread.
pub trait TargetState: Send + Sync {
    /// Current position `0…1` of a value target (`bus.gain` → fader position, `layer.opacity`
    /// → opacity) or the state of an on/off command (`bus.mute` … → `1.0` on / `0.0` off).
    /// `None` = unknown.
    fn current(&self, command: &CommandPayload) -> Option<f64>;
    /// A change made live by MIDI has settled: store it in the project like releasing a mixer
    /// fader does (one undo step; refusals in Show mode are expected and ignored).
    fn persist(&self, _command: &CommandPayload) {}
}

/// Knows nothing (tests, headless without a document view).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoState;

impl TargetState for NoState {
    fn current(&self, _: &CommandPayload) -> Option<f64> {
        None
    }
}

/// Can `cmd` be the target of a value mapping?
pub fn is_value_target(cmd: &CommandPayload) -> bool {
    matches!(
        cmd,
        CommandPayload::BusGain { .. } | CommandPayload::LayerOpacity { .. }
    )
}

/// `cmd` with its value set from a travel position `0…1`.
pub fn with_value(cmd: &CommandPayload, pos: f64) -> Option<CommandPayload> {
    let pos = pos.clamp(0.0, 1.0);
    let mut c = cmd.clone();
    match &mut c {
        CommandPayload::BusGain { db, .. } => {
            *db = fader::db_for_command(fader::pos_to_db(pos));
        }
        CommandPayload::LayerOpacity { value, .. } => *value = pos as f32,
        _ => return None,
    }
    Some(c)
}

/// Is `cmd` an on/off command (toggle / momentary make sense)?
pub fn is_switch(cmd: &CommandPayload) -> bool {
    with_switch(cmd, true).is_some()
}

/// `cmd` switched on or off. Pause/resume all form one switch (on = paused).
pub fn with_switch(cmd: &CommandPayload, on: bool) -> Option<CommandPayload> {
    use CommandPayload as C;
    let mut c = cmd.clone();
    match &mut c {
        C::BusMute { on: o, .. }
        | C::BusSolo { on: o, .. }
        | C::ScreenBlackout { on: o, .. }
        | C::ScreenFreeze { on: o, .. }
        | C::ScreenTestPattern { on: o, .. }
        | C::LayerLoop { on: o, .. }
        | C::BusTestSignal { on: o, .. } => *o = on,
        C::DocBlack { on: o, .. } | C::DocWhite { on: o, .. } => *o = Some(on),
        C::StopAfterCurrent { enabled, .. } => *enabled = on,
        C::PauseAll | C::ResumeAll => {
            c = if on { C::PauseAll } else { C::ResumeAll };
        }
        _ => return None,
    }
    Some(c)
}

/// What to do with an incoming event.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Command(Box<CommandPayload>),
    /// New value for a value mapping: the worker coalesces by `id` (last value wins).
    Value {
        id: MappingId,
        command: Box<CommandPayload>,
        pos: f64,
    },
    /// No mapping, not a trigger edge, or waiting for pickup.
    Ignore,
}

/// Which mapping the last routed event matched (for the activity column of the UI).
#[derive(Debug, Clone, PartialEq)]
pub struct Matched {
    pub id: MappingId,
    /// Soft takeover is waiting for the control to reach the target's value.
    pub waiting: bool,
}

#[derive(Debug, Default, Clone)]
struct ValueState {
    /// Last position sent by this mapping (the live value while we own the target).
    last_sent: Option<f64>,
    /// Last value of the target as reported by [`TargetState`].
    seen: Option<f64>,
    picked: bool,
    last_in: Option<f64>,
}

#[derive(Debug, Default, Clone)]
struct ToggleState {
    on: bool,
    seen: Option<bool>,
}

/// Stateful but pure router (edge detection, toggles, pickup, feedback memory).
#[derive(Debug, Default)]
pub struct MidiRouter {
    edges: HashMap<(String, u8, u16), bool>,
    values: HashMap<MappingId, ValueState>,
    toggles: HashMap<MappingId, ToggleState>,
    feedback: HashMap<MappingId, u16>,
    matched: Option<Matched>,
}

fn changed(a: Option<f64>, b: f64) -> bool {
    a.is_none_or(|a| (a - b).abs() > VALUE_TOLERANCE)
}

/// Signed detents of a relative encoder message.
pub fn relative_delta(enc: ValueEncoding, v: u8) -> i32 {
    let v = i32::from(v & 0x7F);
    match enc {
        ValueEncoding::Absolute => 0,
        ValueEncoding::RelativeTwos => {
            if v < 64 {
                v
            } else {
                v - 128
            }
        }
        ValueEncoding::RelativeOffset => v - 64,
        ValueEncoding::RelativeSign => {
            if v < 64 {
                v
            } else {
                -(v - 64)
            }
        }
    }
}

impl MidiRouter {
    pub fn new() -> Self {
        Self::default()
    }

    /// The mapping matched by the last [`route`](Self::route) call, if any.
    pub fn last_match(&self) -> Option<&Matched> {
        self.matched.as_ref()
    }

    /// Edge detector for CC / pitch bend used as buttons: `Some(true)` on press, `Some(false)`
    /// on release, `None` otherwise.
    fn edge(&mut self, ev: &MidiEvent, device: &str) -> Option<bool> {
        let (number, on) = match ev.kind {
            MidiMessageKind::ControlChange => {
                (u16::from(ev.number), ev.value >= u16::from(CC_ON_THRESHOLD))
            }
            MidiMessageKind::PitchBend => (0x100, ev.value > PITCH_BEND_MAX / 2),
            _ => return None,
        };
        if self.edges.len() > 4096 {
            self.edges.clear();
        }
        let was = self
            .edges
            .insert((device.to_owned(), ev.channel, number), on)
            .unwrap_or(false);
        (on != was).then_some(on)
    }

    pub fn route(
        &mut self,
        ev: &MidiEvent,
        device: &str,
        resolver: &MappingResolver,
        ctx: MappingContext,
        state: &dyn TargetState,
    ) -> Route {
        self.matched = None;
        let edge = self.edge(ev, device);
        let found = resolver.resolve_mapping(&ev.to_source(Some(device)), ctx);
        if ev.kind == MidiMessageKind::NoteOff {
            // An explicit Note Off binding fires like a press (older projects use this).
            if let Some(m) = found.filter(|m| m.value.is_none()) {
                self.set_match(m, false);
                return self.press(m, state);
            }
            // Otherwise Note Off only releases a momentary mapping on the same note.
            let on = MidiEvent {
                kind: MidiMessageKind::NoteOn,
                ..*ev
            };
            return match resolver.resolve_mapping(&on.to_source(Some(device)), ctx) {
                Some(m) if m.value.is_none() && m.mode == TriggerMode::Momentary => {
                    self.set_match(m, false);
                    self.switch(m, false)
                }
                _ => Route::Ignore,
            };
        }
        let Some(m) = found else {
            return Route::Ignore;
        };
        if let Some(p) = m.value {
            return self.value(m, p, ev, state);
        }
        self.set_match(m, false);
        match ev.kind {
            MidiMessageKind::ControlChange | MidiMessageKind::PitchBend => match edge {
                Some(true) => self.press(m, state),
                Some(false) if m.mode == TriggerMode::Momentary => self.switch(m, false),
                _ => Route::Ignore,
            },
            _ => self.press(m, state),
        }
    }

    fn set_match(&mut self, m: &Mapping, waiting: bool) {
        self.matched = Some(Matched {
            id: m.id.clone(),
            waiting,
        });
    }

    fn switch(&self, m: &Mapping, on: bool) -> Route {
        match with_switch(&m.command, on) {
            Some(c) => Route::Command(Box::new(c)),
            None if on => Route::Command(m.command.clone()),
            None => Route::Ignore,
        }
    }

    fn press(&mut self, m: &Mapping, state: &dyn TargetState) -> Route {
        match m.mode {
            TriggerMode::Press => Route::Command(m.command.clone()),
            TriggerMode::Momentary => self.switch(m, true),
            TriggerMode::Toggle => {
                if !is_switch(&m.command) {
                    return Route::Command(m.command.clone());
                }
                let cur = state.current(&m.command).map(|v| v >= 0.5);
                let t = self.toggles.entry(m.id.clone()).or_default();
                // Changed elsewhere (UI, OSC) since our last press → start from that state.
                // Unchanged (e.g. Show mode: our change was not persisted) → our own state.
                let base = if cur.is_some() && cur != t.seen {
                    cur.unwrap_or(false)
                } else {
                    t.on
                };
                t.on = !base;
                t.seen = cur;
                let on = t.on;
                self.switch(m, on)
            }
        }
    }

    fn value(
        &mut self,
        m: &Mapping,
        p: ValueParams,
        ev: &MidiEvent,
        state: &dyn TargetState,
    ) -> Route {
        if !matches!(
            ev.kind,
            MidiMessageKind::ControlChange | MidiMessageKind::PitchBend | MidiMessageKind::NoteOn
        ) {
            self.set_match(m, false);
            return Route::Ignore;
        }
        let (min, max) = (f64::from(p.min), f64::from(p.max));
        let (lo, hi) = (min.min(max).clamp(0.0, 1.0), min.max(max).clamp(0.0, 1.0));
        let cur = state.current(&m.command);
        let st = self.values.entry(m.id.clone()).or_default();
        if let Some(c) = cur {
            let ours = st
                .last_sent
                .is_some_and(|l| (l - c).abs() <= VALUE_TOLERANCE);
            if changed(st.seen, c) && !ours {
                // Moved elsewhere: that is now the reference; pickup must catch it again.
                st.last_sent = None;
                st.last_in = None;
                st.picked = false;
            }
            st.seen = Some(c);
        }
        let reference = st.last_sent.or(cur);
        let relative =
            p.encoding != ValueEncoding::Absolute && ev.kind != MidiMessageKind::PitchBend;
        let target = if relative {
            let d = relative_delta(p.encoding, ev.value as u8);
            if d == 0 {
                self.set_match(m, false);
                return Route::Ignore;
            }
            let d = f64::from(if p.invert { -d } else { d });
            let base = reference.unwrap_or(lo);
            (base + d * (hi - lo) / RELATIVE_STEPS).clamp(lo, hi)
        } else {
            let mut x = ev.unit_value();
            if p.invert {
                x = 1.0 - x;
            }
            (min + x * (max - min)).clamp(lo, hi)
        };
        let mut waiting = false;
        if p.pickup && !relative && !st.picked {
            st.picked = match reference {
                None => true,
                Some(r) => {
                    (target - r).abs() <= PICKUP_TOLERANCE
                        || st.last_in.is_some_and(|li| (li - r) * (target - r) <= 0.0)
                }
            };
            waiting = !st.picked;
        }
        st.last_in = Some(target);
        if waiting || st.last_sent.is_some_and(|l| (l - target).abs() < 1e-9) {
            let id = m.id.clone();
            self.matched = Some(Matched { id, waiting });
            return Route::Ignore;
        }
        st.last_sent = Some(target);
        self.set_match(m, false);
        match with_value(&m.command, target) {
            Some(c) => Route::Value {
                id: m.id.clone(),
                command: Box::new(c),
                pos: target,
            },
            None => Route::Ignore,
        }
    }

    /// Value feedback (CTL-45): for every value mapping bound to a concrete CC (channel +
    /// controller) or pitch bend (channel), the message that puts the hardware control on the
    /// target's current value — only when the target changed since the last call, and never
    /// for a change that came from the control itself.
    pub fn feedback(
        &mut self,
        resolver: &MappingResolver,
        state: &dyn TargetState,
    ) -> Vec<MidiOut> {
        let mut out = Vec::new();
        for m in resolver.mappings() {
            let Some(p) = m.value else { continue };
            if p.encoding != ValueEncoding::Absolute {
                continue;
            }
            let sd_model::entities::ControlSource::Midi {
                msg,
                channel: Some(channel),
                controller,
                ..
            } = &m.source
            else {
                continue;
            };
            let pb = match (msg, controller) {
                (MidiMessageKind::PitchBend, _) => true,
                (MidiMessageKind::ControlChange, Some(_)) => false,
                _ => continue,
            };
            let Some(cur) = state.current(&m.command) else {
                continue;
            };
            let (min, max) = (f64::from(p.min), f64::from(p.max));
            let span = max - min;
            let mut x = if span.abs() < 1e-9 {
                0.0
            } else {
                ((cur - min) / span).clamp(0.0, 1.0)
            };
            if p.invert {
                x = 1.0 - x;
            }
            let full = if pb { f64::from(PITCH_BEND_MAX) } else { 127.0 };
            let raw = (x * full).round() as u16;
            if self.feedback.get(&m.id) == Some(&raw) {
                continue;
            }
            // Our own value coming back from the project: the control is already there.
            let ours = self
                .values
                .get(&m.id)
                .and_then(|v| v.last_sent)
                .is_some_and(|l| (l - cur).abs() <= VALUE_TOLERANCE);
            self.feedback.insert(m.id.clone(), raw);
            if ours {
                continue;
            }
            out.push(if pb {
                MidiOut::PitchBend {
                    channel: *channel,
                    value: raw,
                }
            } else {
                MidiOut::ControlChange {
                    channel: *channel,
                    controller: controller.unwrap_or(0),
                    value: raw.min(127) as u8,
                }
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::midi_source;
    use crate::midi::parse::parse;
    use sd_model::entities::ControlSource;
    use std::sync::Mutex;

    fn m(id: &str, src: ControlSource, cmd: CommandPayload) -> Mapping {
        Mapping::new(MappingId::from_raw(id), src, MappingContext::Global, cmd)
    }

    fn resolver() -> MappingResolver {
        MappingResolver::new(vec![
            m(
                "go",
                midi_source(MidiMessageKind::NoteOn, Some(1), Some(60)),
                CommandPayload::Go,
            ),
            m(
                "stop",
                midi_source(MidiMessageKind::ControlChange, None, Some(20)),
                CommandPayload::StopAll { fade_us: None },
            ),
            m(
                "pc",
                midi_source(MidiMessageKind::ProgramChange, None, Some(3)),
                CommandPayload::StandbyNext,
            ),
        ])
    }

    /// Target values the test controls.
    #[derive(Default)]
    struct Fixed(Mutex<Option<f64>>);
    impl Fixed {
        fn set(&self, v: Option<f64>) {
            *self.0.lock().unwrap() = v;
        }
    }
    impl TargetState for Fixed {
        fn current(&self, _: &CommandPayload) -> Option<f64> {
            *self.0.lock().unwrap()
        }
    }

    fn gain() -> CommandPayload {
        CommandPayload::BusGain {
            target: "music".into(),
            db: 0.0,
            ramp_us: None,
        }
    }

    fn fader_map(p: ValueParams) -> MappingResolver {
        let mut f = m(
            "f",
            midi_source(MidiMessageKind::ControlChange, Some(1), Some(7)),
            gain(),
        );
        f.value = Some(p);
        MappingResolver::new(vec![f])
    }

    fn pos(r: Route) -> Option<f64> {
        match r {
            Route::Value { pos, .. } => Some(pos),
            _ => None,
        }
    }

    #[test]
    fn ctl_20_route_notes_cc_edges_pc() {
        let r = resolver();
        let mut router = MidiRouter::new();
        let g = MappingContext::Global;
        let s = NoState;
        let go = parse(&[0x90, 60, 100]).unwrap();
        assert_eq!(
            router.route(&go, "dev", &r, g, &s),
            Route::Command(Box::new(CommandPayload::Go))
        );
        assert_eq!(router.last_match().unwrap().id.as_str(), "go");
        let other_ch = parse(&[0x91, 60, 100]).unwrap();
        assert_eq!(router.route(&other_ch, "dev", &r, g, &s), Route::Ignore);
        assert!(router.last_match().is_none());
        let off = parse(&[0x80, 60, 0]).unwrap();
        assert_eq!(router.route(&off, "dev", &r, g, &s), Route::Ignore);
        // CC: fires once on the rising edge.
        let cc = |v| parse(&[0xB5, 20, v]).unwrap();
        assert_eq!(router.route(&cc(10), "dev", &r, g, &s), Route::Ignore);
        assert!(matches!(
            router.route(&cc(100), "dev", &r, g, &s),
            Route::Command(_)
        ));
        assert_eq!(router.route(&cc(127), "dev", &r, g, &s), Route::Ignore);
        assert_eq!(router.route(&cc(0), "dev", &r, g, &s), Route::Ignore);
        assert!(matches!(
            router.route(&cc(127), "dev", &r, g, &s),
            Route::Command(_)
        ));
        // other device keeps its own edge state
        assert!(matches!(
            router.route(&cc(127), "dev2", &r, g, &s),
            Route::Command(_)
        ));
        let pc = parse(&[0xC0, 3]).unwrap();
        assert_eq!(
            router.route(&pc, "dev", &r, g, &s),
            Route::Command(Box::new(CommandPayload::StandbyNext))
        );
    }

    #[test]
    fn ctl_42_toggle_and_momentary() {
        let mut mute = m(
            "mute",
            midi_source(MidiMessageKind::NoteOn, Some(1), Some(10)),
            CommandPayload::BusMute {
                target: "music".into(),
                on: true,
            },
        );
        mute.mode = TriggerMode::Toggle;
        let mut black = m(
            "black",
            midi_source(MidiMessageKind::NoteOn, Some(1), Some(11)),
            CommandPayload::ScreenBlackout {
                target: "main".into(),
                on: true,
                fade_us: None,
            },
        );
        black.mode = TriggerMode::Momentary;
        let mut pause = m(
            "pause",
            midi_source(MidiMessageKind::ControlChange, Some(1), Some(12)),
            CommandPayload::PauseAll,
        );
        pause.mode = TriggerMode::Toggle;
        let r = MappingResolver::new(vec![mute, black, pause]);
        let g = MappingContext::Global;
        let mut router = MidiRouter::new();
        let st = Fixed::default();
        let on = |c: &Route| match c {
            Route::Command(c) => match **c {
                CommandPayload::BusMute { on, .. } => Some(on),
                CommandPayload::ScreenBlackout { on, .. } => Some(on),
                CommandPayload::PauseAll => Some(true),
                CommandPayload::ResumeAll => Some(false),
                _ => None,
            },
            _ => None,
        };
        let note = |n| parse(&[0x90, n, 100]).unwrap();
        let off = |n| parse(&[0x80, n, 0]).unwrap();
        // Unknown state: on, off, on…; Note Off does nothing.
        assert_eq!(
            on(&router.route(&note(10), "d", &r, g, &NoState)),
            Some(true)
        );
        assert_eq!(router.route(&off(10), "d", &r, g, &NoState), Route::Ignore);
        assert_eq!(
            on(&router.route(&note(10), "d", &r, g, &NoState)),
            Some(false)
        );
        // Known state (project says muted) → unmute; unchanged state (not persisted, e.g.
        // Show mode) → keep flipping our own state.
        st.set(Some(1.0));
        assert_eq!(on(&router.route(&note(10), "d", &r, g, &st)), Some(false));
        assert_eq!(on(&router.route(&note(10), "d", &r, g, &st)), Some(true));
        assert_eq!(on(&router.route(&note(10), "d", &r, g, &st)), Some(false));
        // Changed elsewhere to unmuted → next press mutes.
        st.set(Some(0.0));
        assert_eq!(on(&router.route(&note(10), "d", &r, g, &st)), Some(true));
        // Momentary: on while held.
        assert_eq!(
            on(&router.route(&note(11), "d", &r, g, &NoState)),
            Some(true)
        );
        assert_eq!(
            on(&router.route(&off(11), "d", &r, g, &NoState)),
            Some(false)
        );
        // CC toggle: pause / resume on presses only.
        let cc = |v| parse(&[0xB0, 12, v]).unwrap();
        assert_eq!(
            on(&router.route(&cc(127), "d", &r, g, &NoState)),
            Some(true)
        );
        assert_eq!(router.route(&cc(0), "d", &r, g, &NoState), Route::Ignore);
        assert_eq!(
            on(&router.route(&cc(127), "d", &r, g, &NoState)),
            Some(false)
        );
    }

    #[test]
    fn ctl_43_absolute_range_invert_and_fader_law() {
        let g = MappingContext::Global;
        let cc = |v| parse(&[0xB0, 7, v]).unwrap();
        let mut router = MidiRouter::new();
        let r = fader_map(ValueParams::default());
        let top = router.route(&cc(127), "d", &r, g, &NoState);
        match &top {
            Route::Value { id, command, pos } => {
                assert_eq!(id.as_str(), "f");
                assert!((pos - 1.0).abs() < 1e-9);
                assert!(
                    matches!(**command, CommandPayload::BusGain { db, .. } if (f64::from(db) - fader::MAX_DB).abs() < 1e-4)
                );
            }
            other => panic!("{other:?}"),
        }
        // Bottom = silence.
        let bottom = router.route(&cc(0), "d", &r, g, &NoState);
        assert!(matches!(
            bottom,
            Route::Value { ref command, .. } if matches!(**command, CommandPayload::BusGain { db, .. } if f64::from(db) == fader::SILENCE_DB)
        ));
        // Same value again → nothing new to send.
        assert_eq!(router.route(&cc(0), "d", &r, g, &NoState), Route::Ignore);

        // Range 0.2…0.8, inverted.
        let mut router = MidiRouter::new();
        let r = fader_map(ValueParams {
            min: 0.2,
            max: 0.8,
            invert: true,
            ..Default::default()
        });
        assert!((pos(router.route(&cc(0), "d", &r, g, &NoState)).unwrap() - 0.8).abs() < 1e-6);
        assert!((pos(router.route(&cc(127), "d", &r, g, &NoState)).unwrap() - 0.2).abs() < 1e-6);

        // Pitch bend (14 bit) on a layer opacity.
        let mut o = m(
            "o",
            midi_source(MidiMessageKind::PitchBend, Some(2), None),
            CommandPayload::LayerOpacity {
                screen: "s".into(),
                layer: "1".into(),
                value: 1.0,
                fade_us: None,
            },
        );
        o.value = Some(ValueParams::default());
        let r = MappingResolver::new(vec![o]);
        let pb = parse(&[0xE1, 0, 64]).unwrap();
        match router.route(&pb, "d", &r, g, &NoState) {
            Route::Value { command, .. } => match *command {
                CommandPayload::LayerOpacity { value, .. } => {
                    assert!((f64::from(value) - 8192.0 / 16383.0).abs() < 1e-6)
                }
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ctl_43_pickup_waits_for_the_control_to_reach_the_target() {
        let g = MappingContext::Global;
        let cc = |v| parse(&[0xB0, 7, v]).unwrap();
        let mut router = MidiRouter::new();
        let r = fader_map(ValueParams {
            pickup: true,
            ..Default::default()
        });
        let st = Fixed::default();
        st.set(Some(0.75)); // 0 dB in the project
        // Hardware fader at the bottom: ignored, flagged as waiting.
        assert_eq!(router.route(&cc(0), "d", &r, g, &st), Route::Ignore);
        assert!(router.last_match().unwrap().waiting);
        assert_eq!(router.route(&cc(40), "d", &r, g, &st), Route::Ignore);
        // Crossing the target value (jumped over it between two messages) picks it up.
        let p = pos(router.route(&cc(110), "d", &r, g, &st)).unwrap();
        assert!((p - 110.0 / 127.0).abs() < 1e-9);
        assert!(!router.last_match().unwrap().waiting);
        // From now on it follows, even while the project still has the old value (not
        // persisted yet, or Show mode).
        assert!(pos(router.route(&cc(20), "d", &r, g, &st)).is_some());
        // The UI moves the fader elsewhere → takeover needed again.
        st.set(Some(0.5));
        assert_eq!(router.route(&cc(100), "d", &r, g, &st), Route::Ignore);
        // Within the tolerance of 0.5 → caught.
        assert!(pos(router.route(&cc(64), "d", &r, g, &st)).is_some());
        // Our own value persisted into the project is not an outside change.
        st.set(Some(64.0 / 127.0));
        assert!(pos(router.route(&cc(70), "d", &r, g, &st)).is_some());
    }

    #[test]
    fn ctl_43_relative_encoders() {
        assert_eq!(relative_delta(ValueEncoding::RelativeTwos, 1), 1);
        assert_eq!(relative_delta(ValueEncoding::RelativeTwos, 127), -1);
        assert_eq!(relative_delta(ValueEncoding::RelativeOffset, 65), 1);
        assert_eq!(relative_delta(ValueEncoding::RelativeOffset, 62), -2);
        assert_eq!(relative_delta(ValueEncoding::RelativeSign, 3), 3);
        assert_eq!(relative_delta(ValueEncoding::RelativeSign, 67), -3);
        let g = MappingContext::Global;
        let cc = |v| parse(&[0xB0, 7, v]).unwrap();
        let mut router = MidiRouter::new();
        let r = fader_map(ValueParams {
            encoding: ValueEncoding::RelativeTwos,
            pickup: true, // ignored for encoders
            ..Default::default()
        });
        let st = Fixed::default();
        st.set(Some(0.5));
        let p = pos(router.route(&cc(5), "d", &r, g, &st)).unwrap();
        assert!((p - 0.55).abs() < 1e-9, "{p}");
        // Continues from our own value although the project lags behind.
        let p = pos(router.route(&cc(123), "d", &r, g, &st)).unwrap();
        assert!((p - 0.50).abs() < 1e-9, "{p}");
        // Clamped to the range.
        let p = pos(router.route(&cc(63), "d", &r, g, &st)).unwrap();
        let p2 = pos(router.route(&cc(63), "d", &r, g, &st));
        assert!((p - 1.0).abs() < 1e-9 && p2.is_none());
    }

    #[test]
    fn ctl_45_feedback_follows_outside_changes_only() {
        let g = MappingContext::Global;
        let mut router = MidiRouter::new();
        let r = fader_map(ValueParams::default());
        let st = Fixed::default();
        assert!(router.feedback(&r, &st).is_empty(), "unknown value");
        st.set(Some(0.75));
        assert_eq!(
            router.feedback(&r, &st),
            vec![MidiOut::ControlChange {
                channel: 1,
                controller: 7,
                value: 95
            }]
        );
        assert!(router.feedback(&r, &st).is_empty(), "unchanged");
        // The control itself moves the target: no echo once the project has the value.
        let p = pos(router.route(&parse(&[0xB0, 7, 20]).unwrap(), "d", &r, g, &st)).unwrap();
        st.set(Some(p));
        assert!(router.feedback(&r, &st).is_empty());
        // Changed in the UI: sent.
        st.set(Some(0.0));
        assert_eq!(
            router.feedback(&r, &st),
            vec![MidiOut::ControlChange {
                channel: 1,
                controller: 7,
                value: 0
            }]
        );
    }

    #[test]
    fn switch_and_value_helpers() {
        assert!(is_switch(&CommandPayload::PauseAll));
        assert!(!is_switch(&CommandPayload::Go));
        assert_eq!(
            with_switch(&CommandPayload::PauseAll, false),
            Some(CommandPayload::ResumeAll)
        );
        assert!(is_value_target(&gain()));
        assert!(!is_value_target(&CommandPayload::Go));
        assert_eq!(with_value(&CommandPayload::Go, 0.5), None);
    }
}

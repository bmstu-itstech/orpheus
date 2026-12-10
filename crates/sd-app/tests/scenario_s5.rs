//! Scenario S5 «Отказ оборудования» end to end, headless (§3.2, §8.7, §20 M5 exit criterion).
//!
//! The whole application runtime (core thread, Show Runner, plugin host, autosave) with the
//! real video engine (CPU compositor, two display outputs captured in memory) and the real
//! audio engine on a simulated sound card that can be unplugged. The projector and the sound
//! card disappear during the show and come back:
//!
//! * a clear alert for each (what happened + "the show continues on the remaining outputs"),
//!   output status events for the UI indicators (SAFE-03);
//! * the other output keeps receiving frames, cues keep running, GO keeps working;
//! * when the devices return they are used again automatically (Info alerts, frames resume).
//!
//! Real monitors / sound cards / window placement are in `docs/manual-tests-0.1.md`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use sd_app::{AppRuntime, AudioMode, RuntimeOptions};
use sd_audio::backend::{OpenedStream, StreamHandle, StreamHealth};
use sd_audio::{AudioBackend, AudioError, DeviceInfo, NullBackend, StreamRequest};
use sd_core::engines::{OutputFrame, OutputSink, VideoOutputs};
use sd_model::cue::{Cue, CueState, kinds};
use sd_model::entities::{AssetKind, FitMode, Output, OutputKind, Rect, ScreenMapping};
use sd_model::event::{DeviceStatus, RuntimeEvent};
use sd_model::ids::OutputId;
use sd_model::{AlertLevel, Command, CommandPayload as C, Event, TimeUs};
use serde_json::json;

/// A sound card that can be unplugged: renders through the silent null driver while present.
struct UnpluggableCard {
    present: Arc<AtomicBool>,
    inner: NullBackend,
}

struct CardStream {
    inner: Box<dyn StreamHandle>,
    present: Arc<AtomicBool>,
}

impl StreamHandle for CardStream {
    fn info(&self) -> &OpenedStream {
        self.inner.info()
    }
    fn health(&self) -> StreamHealth {
        if self.present.load(Ordering::SeqCst) {
            StreamHealth::Ok
        } else {
            StreamHealth::Failed("USB audio interface unplugged".into())
        }
    }
}

impl AudioBackend for UnpluggableCard {
    fn name(&self) -> &'static str {
        "test-card"
    }
    fn devices(&self) -> Result<Vec<DeviceInfo>, AudioError> {
        Ok(if self.present.load(Ordering::SeqCst) {
            vec![DeviceInfo {
                id: "card".into(),
                name: "Stage card".into(),
                is_default: false,
                max_channels: 2,
                sample_rates: vec![(48_000, 48_000)],
                buffer_range: None,
            }]
        } else {
            Vec::new()
        })
    }
    fn open(
        &mut self,
        req: &StreamRequest,
        callback: sd_audio::rt::RtCallback,
    ) -> Result<Box<dyn StreamHandle>, AudioError> {
        if req.device.as_deref() != Some("card") || !self.present.load(Ordering::SeqCst) {
            return Err(AudioError::Device("Stage card is not connected".into()));
        }
        let inner = self.inner.open(req, callback)?;
        Ok(Box::new(CardStream {
            inner,
            present: Arc::clone(&self.present),
        }))
    }
}

#[derive(Default)]
struct Capture(Mutex<HashMap<String, u64>>);

impl OutputSink for Capture {
    fn present(&self, output: &OutputId, _frame: OutputFrame) {
        *self
            .0
            .lock()
            .unwrap()
            .entry(output.to_string())
            .or_default() += 1;
    }
}

impl Capture {
    fn count(&self, id: &str) -> u64 {
        self.0.lock().unwrap().get(id).copied().unwrap_or(0)
    }
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for: {what}");
}

fn display(id: &str) -> Output {
    Output {
        id: OutputId::from_raw(id),
        kind: OutputKind::Display,
        device_id: String::new(),
        name: id.into(),
        latency_ms: 0.0,
        enabled: true,
        fallback_to_default: false,
        extra: Default::default(),
    }
}

#[test]
fn s5_projector_and_sound_card_fail_and_return_the_show_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let (root, _doc) = project(dir.path(), |root, d| {
        let bed = tone(root, "bed.wav", 220.0, 8.0);
        add_asset(d, "bed", AssetKind::Audio, &bed);
        let outs = std::sync::Arc::make_mut(&mut d.outputs);
        outs.outputs.push(display("projector"));
        outs.outputs.push(display("monitor"));
        outs.outputs.push(Output {
            kind: OutputKind::Audio,
            device_id: "card".into(),
            ..display("card")
        });
        let screen = std::sync::Arc::make_mut(&mut d.screens[0]);
        screen.width = 160;
        screen.height = 90;
        for o in ["projector", "monitor"] {
            screen.mappings.push(ScreenMapping {
                output: OutputId::from_raw(o),
                src: Rect::UNIT,
                dst: Rect::UNIT,
                fit: FitMode::Fit,
                warp: None,
            });
        }
        let bed = Cue::new(kinds::AUDIO, "Подложка")
            .with_number("1")
            .with_params(json!({"asset":"bed","bus":"Music"}));
        let mut wait = Cue::new(kinds::WAIT, "Пауза")
            .with_number("2")
            .with_params(json!({}));
        wait.timing.duration_us = Some(TimeUs::from_millis(300));
        push(d, vec![bed, wait]);
    });

    let telemetry = sd_core::telemetry::TelemetryHub::new();
    let sink = Arc::new(Capture::default());
    let video = sd_video::SdVideoEngine::new(
        sd_video::engine::VideoEngineConfig {
            telemetry: Some(Arc::clone(&telemetry)),
            ..Default::default()
        },
        sink.clone(),
    );
    let outputs: Arc<dyn VideoOutputs> = video.outputs_handle();
    let present = Arc::new(AtomicBool::new(true));
    let audio = sd_audio::Engine::with_backend(
        sd_audio::AudioConfig {
            device: Some("card".into()),
            ..Default::default()
        },
        Box::new(UnpluggableCard {
            present: Arc::clone(&present),
            inner: NullBackend::new(),
        }),
        Arc::clone(&telemetry),
    )
    .unwrap();
    let rt = AppRuntime::open_with(
        &root,
        RuntimeOptions {
            audio: AudioMode::Null,
            telemetry: Some(telemetry),
            ..Default::default()
        },
        Box::new(video),
        Some(Box::new(audio)),
    )
    .unwrap();
    let events = rt.core.subscribe();
    let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
    {
        let seen = Arc::clone(&seen);
        std::thread::spawn(move || {
            for e in events {
                seen.lock().unwrap().push((*e).clone());
            }
        });
    }
    let alerts = |code: &str, level: AlertLevel| {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, Event::Alert(a) if a.code == code && a.level == level))
            .count()
    };
    let cue_state = |n: &str| {
        let snap = rt.core.snapshot();
        let id = snap.sequences[0].find_by_number(n).unwrap().id.clone();
        let st = seen.lock().unwrap().iter().rev().find_map(|e| match e {
            Event::RuntimeChanged(RuntimeEvent::CueState { cue, state }) if *cue == id => {
                Some(*state)
            }
            _ => None,
        });
        st.unwrap_or(CueState::Idle)
    };
    let send = |p| rt.core.request(Command::ui(p)).unwrap();

    // Picture on both outputs (test pattern needs no media), music on the card.
    send(C::ScreenTestPattern {
        target: "Main".into(),
        on: true,
    });
    wait_until("frames on both outputs", || {
        sink.count("projector") > 3 && sink.count("monitor") > 3
    });
    send(C::Go);
    wait_until("music cue running", || cue_state("1") == CueState::Running);

    // ── The projector goes away.
    outputs.set_output_present(&OutputId::from_raw("projector"), false, "HDMI signal lost");
    wait_until("projector alert", || {
        alerts("video.output", AlertLevel::Error) == 1
    });
    wait_until("projector status for the UI", || {
        seen.lock().unwrap().iter().any(|e| {
            matches!(e, Event::RuntimeChanged(RuntimeEvent::OutputStatus { output, status })
                if output.as_str() == "projector" && *status == DeviceStatus::Missing)
        })
    });
    std::thread::sleep(Duration::from_millis(150));
    let (p0, m0) = (sink.count("projector"), sink.count("monitor"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        sink.count("projector") <= p0 + 1,
        "no frames to the missing projector"
    );
    assert!(
        sink.count("monitor") > m0 + 2,
        "the monitor keeps getting frames"
    );

    // ── The sound card goes away: alert, the show clock and cues keep running.
    present.store(false, Ordering::SeqCst);
    wait_until("sound card alert", || {
        alerts("audio.device", AlertLevel::Error) >= 1
    });
    let alert = seen
        .lock()
        .unwrap()
        .iter()
        .find_map(|e| match e {
            Event::Alert(a) if a.code == "audio.device" && a.level == AlertLevel::Error => {
                Some(a.clone())
            }
            _ => None,
        })
        .unwrap();
    assert!(!alert.message.is_empty(), "the alert says what happened");
    assert!(
        alert.hint.contains("continues"),
        "and what it means for the show: {}",
        alert.hint
    );
    send(C::Go);
    wait_until("the next cue runs without the card", || {
        cue_state("2") == CueState::Finished
    });

    // ── Both come back: reconnected automatically.
    present.store(true, Ordering::SeqCst);
    outputs.set_output_present(&OutputId::from_raw("projector"), true, "HDMI signal back");
    wait_until("sound card reconnected", || {
        alerts("audio.device", AlertLevel::Info) >= 1
    });
    wait_until("projector back", || {
        alerts("video.output", AlertLevel::Info) >= 1
    });
    let p1 = sink.count("projector");
    wait_until("frames on the projector again", || {
        sink.count("projector") > p1 + 2
    });
    assert!(
        alerts("video.output", AlertLevel::Error) == 1,
        "one alert per failure, no alert storm"
    );
    rt.shutdown();
}

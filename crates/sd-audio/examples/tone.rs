//! Plays a 1 s 440 Hz sine on the default output device through the full engine
//! (decoder → voice → bus → master limiter → cpal).
//!
//! `cargo run -p sd-audio --example tone`

use std::error::Error;
use std::time::{Duration, Instant};

use sd_audio::wav::{WavFormat, write_wav};
use sd_audio::{AudioConfig, Engine};
use sd_core::engines::{AudioEngine, AudioEvent, Ramp, VoiceSpec};
use sd_core::telemetry::TelemetryHub;
use sd_model::TimeUs;
use sd_model::entities::{Buses, Curve, Outputs};

fn main() -> Result<(), Box<dyn Error>> {
    for d in Engine::list_devices()? {
        println!(
            "device: {} [{}]{}",
            d.name,
            d.id,
            if d.is_default { " (default)" } else { "" }
        );
    }
    let rate = 48_000usize;
    let path = std::env::temp_dir().join("orpheus-tone-example.wav");
    let samples: Vec<f32> = (0..rate)
        .flat_map(|i| {
            let s = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.3;
            [s, s]
        })
        .collect();
    write_wav(&path, &samples, 2, rate as u32, WavFormat::Float32)?;

    let hub = TelemetryHub::new();
    let mut engine = Engine::with_cpal(AudioConfig::default(), hub.clone())?;
    let buses = Buses::default_set();
    engine.configure(&buses, &Outputs::default())?;
    let music = buses
        .by_name_or_id("Music")
        .ok_or("no Music bus")?
        .id
        .clone();

    // wait for the device to open
    let deadline = Instant::now() + Duration::from_secs(5);
    'open: while Instant::now() < deadline {
        for ev in engine.poll() {
            println!("event: {ev:?}");
            if matches!(ev, AudioEvent::Device { .. }) {
                break 'open;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let mut spec = VoiceSpec::new(&path, music);
    spec.fade_in = Ramp::new(TimeUs::from_millis(20), Curve::EqualPower);
    spec.fade_out = Ramp::new(TimeUs::from_millis(100), Curve::EqualPower);
    let t0 = engine.clock();
    let voice = engine.start(spec)?;
    let started = Instant::now();
    let mut finished = false;
    while started.elapsed() < Duration::from_secs(3) && !finished {
        for ev in engine.poll() {
            println!("event: {ev:?}");
            finished |= ev == AudioEvent::VoiceFinished(voice);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let clock = engine.clock() - t0;
    let meters = hub.snapshot_meters();
    println!(
        "finished={finished} wall={:?} engine_clock={} xruns={} master_meter={:?}",
        started.elapsed(),
        clock.display(),
        engine.xruns(),
        meters.get("Master")
    );
    let _ = std::fs::remove_file(&path);
    Ok(())
}

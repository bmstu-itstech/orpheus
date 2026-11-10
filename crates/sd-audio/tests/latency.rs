//! CLK-04 / AUD-63: per-output latency compensation, end to end through the offline engine.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use sd_core::engines::AudioEngine;
use sd_model::entities::{Output, OutputKind, Outputs};
use sd_model::ids::OutputId;

fn first_sound(latency_ms: f32) -> usize {
    let dir = temp_dir("latency");
    let f = wav(&dir, "dc.wav", RATE, 1, RATE, |_| 0.5);
    let (mut e, b) = engine(false);
    let outputs = Outputs {
        outputs: vec![Output {
            id: OutputId::from_raw("card"),
            kind: OutputKind::Audio,
            device_id: String::new(),
            name: "Card".into(),
            latency_ms,
            enabled: true,
            fallback_to_default: false,
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    e.configure(&b, &outputs).unwrap();
    e.render(512); // apply the graph
    e.start(spec(&f, &bus(&b, "Music"))).unwrap();
    let l = left(&e.render(RATE / 4));
    l.iter().position(|x| x.abs() > 1e-4).unwrap()
}

#[test]
fn clk_04_output_latency_delays_the_signal_by_exact_frames() {
    let base = first_sound(0.0);
    let delayed = first_sound(10.0);
    assert_eq!(
        delayed - base,
        RATE / 100,
        "10 ms compensation = 480 frames at 48 kHz"
    );
}

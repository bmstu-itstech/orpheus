//! §19.1 "RT-гарантии" / RT-01: the audio callback path must not allocate or free memory.
//! A counting global allocator records every (de)allocation made while the thread-local
//! "in RT" flag is set; the test drives the real callback with many voices, fades, seeks,
//! gain and bus changes and asserts the count stays zero.
#![allow(unsafe_code, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::*;
use sd_audio::AudioConfig;
use sd_core::engines::{AudioEngine, LoopMode, Ramp};
use sd_model::TimeUs;
use sd_model::command::TestSignal;
use sd_model::entities::Curve;

struct CountingAlloc;

thread_local! {
    static IN_RT: Cell<bool> = const { Cell::new(false) };
    /// Per-thread count, so parallel tests cannot disturb each other.
    static RT_ALLOCS: Cell<usize> = const { Cell::new(0) };
}

fn rt_allocs() -> usize {
    RT_ALLOCS.with(Cell::get)
}

fn note() {
    // `try_with`: TLS may be unavailable during thread teardown.
    if IN_RT.try_with(Cell::get).unwrap_or(false) {
        let _ = RT_ALLOCS.try_with(|c| c.set(c.get() + 1));
    }
}

// SAFETY: every method forwards to the system allocator unchanged; the extra work is a
// thread-local read and a thread-local increment (const-initialised `Cell`s, no lazy
// allocation), neither of which allocates.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note();
        // SAFETY: `ptr` was allocated by `System` with `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn rt<R>(f: impl FnOnce() -> R) -> R {
    IN_RT.with(|c| c.set(true));
    let r = f();
    IN_RT.with(|c| c.set(false));
    r
}

#[test]
fn allocator_detects_allocations() {
    let before = rt_allocs();
    let v = rt(|| vec![1u8; 64]);
    drop(v);
    assert!(rt_allocs() > before, "the detector itself must work");
}

#[test]
fn rt_01_callback_does_not_allocate_with_many_voices_and_fades() {
    let dir = temp_dir("noalloc");
    let files: Vec<_> = (0..4)
        .map(|k| {
            wav(
                &dir,
                &format!("f{k}.wav"),
                RATE,
                2,
                RATE * 4,
                sine(150.0 * (k + 1) as f32, 0.05, RATE),
            )
        })
        .collect();
    let mono = wav(
        &dir,
        "mono.wav",
        44_100,
        1,
        44_100 * 3,
        sine(500.0, 0.05, 44_100),
    );
    let cfg = AudioConfig {
        max_voices: 40,
        ..Default::default()
    };
    let hub = sd_core::telemetry::TelemetryHub::new();
    hub.spectrum_visible
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let mut e = sd_audio::OfflineAudioEngine::new(cfg, hub).unwrap();
    let b = buses(true);
    e.configure(&b, &Default::default()).unwrap();
    e.render(512);
    let music = bus(&b, "Music");
    let sfx = bus(&b, "SFX");
    // one preloaded voice (RAM head) among the streamed ones
    let mut pre = spec(&files[0], &sfx);
    pre.looping = LoopMode::Forever;
    e.preload(&pre).unwrap();
    wait_preloaded(&mut e);
    let mut ids = vec![e.start(pre).unwrap()];
    for i in 0..32 {
        let mut s = spec(if i % 5 == 0 { &mono } else { &files[i % 4] }, &music);
        s.fade_in = Ramp::new(TimeUs::from_millis(200), Curve::EqualPower);
        s.fade_out = Ramp::new(TimeUs::from_millis(500), Curve::Log);
        s.at = Some(e.clock() + TimeUs::from_millis((i * 7) as i64));
        if i % 8 == 1 {
            // VID-40 video sound: clock-locked, planned in the past → skips the late part
            s.clock_locked = true;
            s.at = Some(e.clock().saturating_sub(TimeUs::from_millis(40)));
        }
        ids.push(e.start(s).unwrap());
    }
    let mut block = vec![0.0f32; 512 * 2];
    let mut step = 0usize;
    let before = rt_allocs();
    for round in 0..300 {
        // control-thread work happens outside the RT window
        e.wait_for_io(512);
        match round {
            20 => e.set_bus_gain(&music, -6.0, Ramp::linear(TimeUs::from_millis(50))),
            40 => e.set_voice_gain(ids[3], -12.0, Ramp::INSTANT),
            60 => e.pause(ids[4], Ramp::linear(TimeUs::from_millis(30))),
            80 => e.resume(ids[4], Ramp::INSTANT),
            100 => e.seek(ids[5], TimeUs::from_millis(1500)),
            120 => e.stop(ids[6], Ramp::new(TimeUs::from_millis(100), Curve::SCurve)),
            140 => e.set_bus_mute(&sfx, true),
            160 => e.set_bus_solo(&music, true),
            180 => e.test_signal(&sfx, Some(TestSignal::PinkNoise)),
            _ => {}
        }
        rt(|| e.process_block(&mut block));
        step += 1;
        // drain garbage/events on the control side (this may free memory — allowed here)
        let _ = e.poll();
    }
    // the output-stage rate adapter (44.1 kHz devices) on the same RT path
    let cb = e.rt_callback();
    let mut adapter = sd_audio::backend::RateAdapter::new(48_000, 44_100);
    for _ in 0..50 {
        e.wait_for_io(512);
        rt(|| adapter.fill(&cb, &mut block));
        let _ = e.poll();
    }
    assert_eq!(step, 300);
    let n = rt_allocs() - before;
    assert_eq!(
        n, 0,
        "{n} allocations/frees happened inside the audio callback"
    );
}

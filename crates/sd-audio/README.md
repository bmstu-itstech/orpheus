# sd-audio

The Orpheus audio engine (spec §11). It implements `sd_core::engines::AudioEngine`, which is
the only interface `sd-engine` (the Show Runner) uses to play sound.

```
Voice (decoder → resampler → ring buffer · gain · fade · trim · loop · scheduled start)
  → Bus (sum · test signal · gain · mute/solo · pan · optional limiter · meter tap)
  → Master (brickwall look-ahead limiter, CLK-04 output delay) → device (cpal) / null driver / offline buffer
```

## Responsibility

- Decoding MP3, AAC/M4A, FLAC, WAV, OGG Vorbis (+ALAC/AIFF) with `symphonia`, behind the `Decoder`
  trait (AUD-01, AUD-06). The sound of videos decodes the same way (VID-40): MP4/MOV/M4V
  (`isomp4`) and MKV (`mkv`, a symphonia default) with AAC, MP3, ALAC, FLAC, Vorbis or PCM;
  Opus, AC-3, MPEG-TS and AVI are not supported (typed error, the app plays the picture
  silent). The AAC encoder delay (1024 frames ≈ 21 ms, not trimmed by symphonia) is dropped
  by `SymphoniaDecoder`. Mono is up-mixed to stereo. Multichannel files keep the front pair until
  the P1 matrix exists (AUD-03). Input is resampled to the engine rate (default 48 kHz) with
  `rubato` on the IO threads (AUD-04).
- `probe()` for import: duration, rate, channels, codec, title/artist/album, ReplayGain, and cover
  art. Every error is a typed `AudioError`; nothing panics (AUD-05).
- Voices: trim start/end, gain, fade-in, automatic fade-out before the end, `LoopMode`, and
  sample-accurate start at a master-clock time (CLK-03). A `clock_locked` voice (video sound,
  VID-40) whose data is not ready at its time — or right after a seek — skips the late part
  (in the RT callback, into the scratch buffer, with a 5 ms fade-in) instead of starting late,
  so it stays with the picture; ordinary voices never skip. Back-to-back scheduling is gapless
  (AUD-31). Stop, pause and resume take fades; a hard stop and a seek use a 5 ms micro-fade
  (AUD-23).
- Fade curves: linear, equal-power (default), S-curve and log. They are pure functions in
  `dsp::curve` (AUD-30..32). Every parameter change is a ramp of at least 10 ms (RT-02, AUD-37).
- Buses: −∞..+12 dB, mute, solo (a soloed bus keeps its ancestors and descendants audible), pan,
  an optional per-bus limiter, and a master brickwall limiter that is on by default (AUD-40/41).
  Each bus has a sine or pink-noise test signal at −18 dBFS (AUD-65).
- Voice limit of 64. When it is exceeded, the oldest voice is stolen with a 100 ms fade and
  `AudioEvent::VoiceLimit` is emitted (AUD-66).
- Meters: per-bus peak, RMS (300 ms), peak-hold (1.5 s) and clip latch (2 s). They are published
  at ≈30 Hz to `TelemetryHub::meter(bus_name)` from a non-RT thread, and can be switched off
  (AUD-52/55).
- Waveform peaks: `compute_peaks(path, &cancel)` builds mip-mapped min/max data, and
  `Peaks::to_bytes`/`from_bytes` serialise it for caching. The cache itself belongs to
  `sd-storage` (AUD-50).
- Devices: `AudioBackend` trait (AUD-06) with these implementations:
  - `CpalBackend`: enumerates devices, opens the chosen device, buffer 64–2048 frames, default
    512 (AUD-60, NFR-02).
  - `NullBackend`: real-time pacing with no device.
- Device supervision: a supervisor thread watches the cpal error callback and re-enumerates
  devices every second. When the device disappears it emits `AudioEvent::Device{Missing}`. It then
  falls back to the default device (`Fallback`) if that is allowed; otherwise it plays silence on
  the null driver so the clock keeps running. It reconnects when the device returns (`Ok`)
  (AUD-62, §8.7).
- Rate mismatch: if a device cannot run at the engine rate (for example a 44.1 kHz-only Bluetooth
  headset), the stream opens at the device rate and `RateAdapter` converts in the callback with
  cubic interpolation, without allocating.
- Clock: `clock()` is the number of frames rendered by whichever driver is active: device, null
  driver or offline renderer (CLK-02).
- `OfflineAudioEngine`: the same graph rendered into a `Vec<f32>`. It is used by the tests and by
  `sd-cli render-audio` (§19.1). `wav::write_wav` writes the result to a file.

## Public API (what `sd-app` uses)

```rust
use sd_audio::{AudioConfig, Engine, OfflineAudioEngine};

let engine = Engine::with_cpal(AudioConfig::default(), telemetry.clone())?;   // live
let engine = Engine::with_backend(cfg, Box::new(my_backend), telemetry)?;      // custom backend
let mut off = OfflineAudioEngine::new(cfg, telemetry)?;                         // tests / render-audio
let pcm: Vec<f32> = off.render(48_000);                                         // interleaved stereo

Engine::list_devices()?;               // AUD-60
sd_audio::probe(path)?;                // AUD-05
sd_audio::compute_peaks(path, &cancel)?; // AUD-50
```

Both `Engine` and `OfflineAudioEngine` implement `AudioEngine`. Extra methods on `Engine`:
`set_meters_enabled`, `xruns`, `underruns`, `preload_status` and `output_delay_frames`.

Routing: the Master bus's `route.output` (or the first enabled audio `Output`) selects the
device (`device_id`, where empty means the system default), `fallback_to_default` and
`latency_ms`. `latency_ms` is applied as a delay on that output path (CLK-04/AUD-63), up to 2 s.

## RT rules (spec §8.4), and how they are enforced

| Rule | Implementation |
|---|---|
| RT-01: no allocation, locks, I/O or logging in the callback | Voices, sources and graphs are allocated on the control thread and moved in through an `rtrb` SPSC command queue. Anything the RT side drops goes back through a garbage queue and is freed on the control thread. Events travel RT→control as plain data through another SPSC queue. Meters use atomics. **Test:** `tests/rt_no_alloc.rs` installs a counting `#[global_allocator]` and drives the real callback (33 voices, preloaded and streamed, with fades, seek, pause, stop, bus gain/mute/solo, test signal and the rate adapter) with zero allocations or frees. |
| | The mixer is shared between drivers (so that a device unplug or fallback does not lose voices) through `Arc<Mutex<Mixer>>`. The RT thread only calls **`try_lock`**, a single atomic compare-exchange that never waits. The control thread holds the lock only during RT-05 recovery; the device callback then outputs one block of silence. |
| RT-02: smoothing | Every gain, pan, mute and fade change is a per-sample `Env` ramp of at least `param_ramp` (10 ms). |
| RT-03: IO threads, ≥2 s ahead, ~10 s in RAM | An IO pool (2 threads by default) decodes into a 2.5 s ring per voice. `preload()` keeps the first 10 s in RAM plus a decoder positioned right after them, so the RAM part and the streamed part join with sample continuity. A streamed voice starts once 0.3 s is buffered. |
| RT-04: the RT side never sees the document | The control side converts everything to frames and plain structs before sending. |
| RT-05: panics | The render runs inside `catch_unwind`. On a panic the output is muted, `EngineShared::panicked` is set, and the next `poll()` resets the mixer, fails the live voices and emits `AudioEvent::Device{status: Error}` as the alert. |

## What must NOT be here (REP-02)

- No dependencies on `sd-video`, `sd-docs`, `sd-io-control`, `sd-plugin-host`, `sd-storage` or UI
  crates (§8.8). This crate depends only on `sd-model` and `sd-core`.
- No knowledge of cues, playlists, shuffle or queue logic. Those belong to `sd-engine`; this crate
  plays voices it is told to play.
- No caching on disk. Peaks and probe results are returned, and storing them is `sd-storage`'s job.
- No document access from audio threads, and no `tracing` calls on the RT path.
- No platform `cfg` code outside the backend implementations.

## Known limitations and next steps

- One output stream per engine (the Master route). Per-bus routes to *different* devices and
  the channel matrix (AUD-64) are not implemented. `first_channel` of the master route is honoured.
- The output device must be able to run either at the engine rate or at its own rate through
  `RateAdapter`. The engine rate itself is fixed for the engine's lifetime.
- Seeking inside `LoopMode::Times(n)` restarts the loop count from the seek point.
- If a stream is not ready at its scheduled `at` time (not preloaded and still buffering), it
  starts late rather than skipping audio (unless `clock_locked`). Preload cues for
  sample-accurate starts.
- The AAC delay is the fixed 1024 frames of AAC-LC: the MP4 edit list is not read, so files
  with a different priming (e.g. 2112 from Apple encoders) keep the difference (≈ 23 ms).
- EQ (AUD-44), ducking (AUD-36) and LUFS normalisation (AUD-42) are P1 and not implemented.
- The real-device soak test (NFR-02: 1 h, 0 xruns) is out of scope here. The tests include a
  proxy only: 32 stereo voices with fades render about 10× faster than real time in a debug build.

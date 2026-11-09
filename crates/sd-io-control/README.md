# sd-io-control

Control surfaces of Orpheus (§16): **OSC**, **MIDI**, **HTTP/WebSocket API + web remote**,
**hotkeys / mappings**.

## Responsibility

Translate external input into `sd_model::Command`s with the right `CommandSource`
(`osc`, `midi`, `http`, `ui`) and hand them to a `CommandSink` (normally `sd_core::CoreHandle`).
Edit/Show rules, validation and execution are the core's job (CTL-01): a surface never
decides whether a command is allowed. Each surface is a `ControlSurface` (CTL-02) with
independent `start`/`stop` and a `SurfaceStatus` (listening address, clients, counters,
last error — CTL-04).

Protocol modules (`osc`, `midi`, `http`, `keyboard`) do not depend on each other; shared code is
`sink`, `surface`, `mapping` (pure resolver) and `ratelimit`.

## Public API

```rust
use std::sync::Arc;
use sd_io_control::{ControlSurface, SurfaceManager};
use sd_io_control::mapping::{MappingResolver, SharedMappings};
use sd_io_control::osc::{OscConfig, OscSurface};
use sd_io_control::midi::{MidiConfig, MidiSurface, MidiOutputs, MidiOut};
use sd_io_control::http::{HttpConfig, HttpDeps, HttpSurface};
use sd_io_control::keyboard::KeyboardSurface;

let core: sd_core::CoreHandle = /* … */;
let sink: Arc<dyn sd_io_control::CommandSink> = Arc::new(core.clone());

// Mappings: project mappings first, then the built-in Cue List + Presentation profiles.
let mappings = SharedMappings::new(MappingResolver::with_defaults(&doc.mappings.mappings));
mappings.set_context(sd_model::entities::MappingContext::CueList); // UI focus changes

let mut surfaces = SurfaceManager::new();
surfaces.add(Box::new(OscSurface::new(OscConfig::default(), sink.clone(), mappings.clone())));
surfaces.add(Box::new(MidiSurface::new(MidiConfig::default(), sink.clone(), mappings.clone())));
surfaces.add(Box::new(HttpSurface::new(
    HttpConfig::default(),
    HttpDeps::from_core(&core, Some(telemetry_hub), mappings.clone()),
)));
surfaces.start("osc")?;           // each one independently, all off until started
let statuses = surfaces.statuses(); // for the UI (CTL-04)

// Keyboard: the UI forwards physical key presses.
let mut keys = KeyboardSurface::new(sink.clone(), mappings.clone(), std::time::Duration::from_millis(150));
keys.start()?;
keys.handle_key("PageDown", &[]);

// Outgoing (control cues, CTL-12 / CTL-21)
sd_io_control::osc::send_osc("192.168.1.20:53000", "/go", vec![])?;
MidiOutputs::new("Orpheus").send("IAC Driver Bus 1", &MidiOut::NoteOn { channel: 1, note: 60, velocity: 127 })?;
```

* **Learn mode** (TRG-04): `OscSurface::learn()`, `MidiSurface::learn()`, `KeyboardSurface::learn()`
  return a one-shot `Receiver<ControlSource>`; the next input is returned instead of executed.
* **Conflicts**: `MappingResolver::conflicts()` / `mapping::find_conflicts(&[Mapping])` — same
  (or overlapping MIDI wildcard) source in the same context.
* **Profiles**: `mapping::Profile` (`to_json` / `from_json`, ≤ 1 MiB),
  `presentation_profile()` (DOC-30), `cue_list_profile()` (`Space` = GO, `Escape` = stop all —
  never Panic, CUE-15/SAFE-02).
* Resolution: a mapping for the current context beats a `global` one; earlier mappings beat
  later ones (project before built-ins).

### Key names (CTL-41)

Qt `Qt::Key` names without the `Key_` prefix, for the physical unshifted key: `A`–`Z`, `0`–`9`,
`F1`–`F24`, `Space`, `Return` (main Enter), `Enter` (keypad), `Escape`, `Tab`, `Backspace`,
`Left`/`Right`/`Up`/`Down`, `PageUp`/`PageDown`, `Home`/`End`, `Period`, `Comma`, `Minus`…
Modifiers: `Shift`, `Ctrl`, `Alt`, `Meta`. Matching is case-insensitive; aliases such as `Esc`,
`.`, `,`, `→` are normalised (`mapping::normalize_key`).

### MIDI rules

Channels are 1-based. Mapping fields left `null` are wildcards; `device` matches as a
case-insensitive substring of the port name. Note On (velocity > 0), Note Off (incl. Note On
velocity 0) and Program Change fire on every message; **CC fires on the rising edge through
value 64** (button press / fader crossing the middle). Ports are re-scanned every second
(hot-plug); the midir callback only parses and enqueues, a worker thread resolves and submits.

## OSC address table (Appendix C)

UDP, default `127.0.0.1:8000`. All addresses start with `/sd/v1`. Args: `i`, `f`, `s`, `T/F`
(numbers also accept `h`/`d`; booleans accept numbers ≥ 0.5 and `on/off/true/false`).
Fades in seconds, `0..=3600`.

| Address | Args | Command `kind` |
|---|---|---|
| `/transport/go` · `/pause` · `/resume` · `/next` · `/prev` | — | `transport.*` |
| `/transport/stop` | `[f fade_s]` | `transport.stop` |
| `/transport/panic` | `[i hard]` | `transport.panic` |
| `/cue/{n}/start` · `/stop [f fade_s]` · `/pause` · `/resume` · `/arm` · `/disarm` · `/goto` | | `cue.*` |
| `/player/{name}/play` · `/pause [f]` · `/resume` · `/stop [f]` · `/next` · `/prev` | | `player.*` |
| `/player/{name}/mode` | `s sequential\|repeat_one\|repeat_all\|shuffle` | `player.mode` |
| `/player/{name}/queue/add` · `/queue/clear` | `s item_id [i next]` | `player.queue.*` |
| `/bus/{name}/gain` | `f db [f ramp_s]` | `bus.gain` |
| `/bus/{name}/mute` · `/solo` | `i 0\|1` | `bus.mute` / `bus.solo` |
| `/screen/{name}/blackout` | `i 0\|1 [f fade_s]` | `screen.blackout` |
| `/screen/{name}/freeze` · `/testpattern` | `i 0\|1` | `screen.*` |
| `/screen/{name}/layer/{n}/opacity` | `f 0..1 [f fade_s]` | `layer.opacity` |
| `/doc/{name}/next` · `/prev` · `/first` · `/last` | — | `doc.*` |
| `/doc/{name}/goto` | `i page` | `doc.goto` |
| `/doc/{name}/black` · `/white` | `[i 0\|1]` (none = toggle) | `doc.black` / `doc.white` |
| `/board/{name}/column/{n}/launch` | — | `action` `board.column.launch` |
| `/show/mode` | `s manual\|semi_auto\|auto` | `show.mode` |

`{n}` (cue): UUID-shaped → cue id, anything else → cue number; `/cue/id/{id}/…` and
`/cue/number/{n}/…` are explicit forms. `{name}`: slug or id (`[A-Za-z0-9._-]`, ≤ 128 chars).
Addresses from the project mapping table (`ControlSource::Osc`) are checked **before** the
built-in scheme. Unknown addresses are logged at debug level and counted in the status.
The translation is the pure function `osc::translate(address, args)`.

## HTTP API

See the table in `src/http/mod.rs`. Errors are `CommandError` JSON
(`{code, message, hint}`) with HTTP status: not_found 404, invalid_argument 400,
conflict/nothing_to_* 409, forbidden_in_show/read_only/permission_denied 403, locked 423,
unsupported 501, unavailable 503, internal 500; 401 bad token, 413 body too large, 429 rate limit.
WebSocket `/api/v1/events` messages: `{"type":"hello","state":…}`, `{"type":"event","data":<Event>}`,
`{"type":"telemetry","values":…,"meters":…}`, `{"type":"lagged","skipped":n}`; the client may send
`{"subscribe":["events","telemetry"]}`. The command `source` is always forced to `http`.

## Security defaults

| | Default |
|---|---|
| OSC | bound to `127.0.0.1:8000`; LAN only via `OscConfig::allow_lan()`; ≤ 500 packets/s (burst 200); ≤ 8 KiB per datagram; bundles ≤ 4 deep, ≤ 64 messages |
| HTTP | off until started; `127.0.0.1:8080`; **Bearer token mandatory for non-loopback binds** (start fails otherwise), ≥ 16 URL-safe chars, constant-time compare; WS may pass `?access_token=` (browser limitation); CORS disabled unless `cors_origins` set; 30 req/s per IP (burst 60); body ≤ 64 KiB; ≤ 16 WS clients, WS frames ≤ 16 KiB; telemetry ≤ 15 Hz |
| MIDI | local devices only; bounded queue (1024), overflow dropped and counted |
| Profiles | import ≤ 1 MiB |

## What must NOT be here

* No business rules (Edit/Show checks, cue logic, validation) — that is `sd-core`.
* No dependency on other protocol/engine crates (`sd-audio`, `sd-video`, `sd-docs`, `sd-ui`, …), and
  no dependency between the protocol modules of this crate.
* No UI code (learn dialogs, warnings) — only the APIs the UI calls.
* No blocking work on the midir callback thread or the core thread.

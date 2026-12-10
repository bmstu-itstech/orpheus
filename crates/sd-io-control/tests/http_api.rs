//! CTL-30..33: the HTTP/WebSocket server on an ephemeral port, hit with a real client.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use sd_core::EventBus;
use sd_core::telemetry::TelemetryHub;
use sd_io_control::http::{DocState, HttpConfig, HttpDeps, HttpSurface};
use sd_io_control::mapping::{MappingResolver, SharedMappings};
use sd_io_control::{ControlSurface, RecordingSink};
use sd_model::cue::{Cue, CueState, kinds};
use sd_model::entities::{ControlSource, Mapping, MappingContext};
use sd_model::event::RuntimeEvent;
use sd_model::ids::MappingId;
use sd_model::{CommandError, CommandPayload, CommandSource, Document, Event};
use tokio_tungstenite::tungstenite::Message;

struct Fixture {
    surface: HttpSurface,
    sink: Arc<RecordingSink>,
    bus: EventBus,
    telemetry: Arc<TelemetryHub>,
    doc: Document,
}

fn doc() -> Document {
    let mut d = Document::new_default("Gala", "2026-01-01T00:00:00Z", "0");
    let mut seq = (*d.sequences[0]).clone();
    seq.children = vec![
        Cue::new(kinds::AUDIO, "Intro").with_number("1"),
        Cue::new(kinds::DOCUMENT, "Slides").with_number("2"),
    ];
    d.sequences[0] = Arc::new(seq);
    d
}

fn fixture(cfg: HttpConfig) -> Fixture {
    let sink = Arc::new(RecordingSink::with_responder(|c| match &c.payload {
        CommandPayload::ProjectRename { .. } => {
            Err(CommandError::forbidden_in_show("project.rename"))
        }
        CommandPayload::CueStart { .. } => Err(CommandError::not_found("cue", "99")),
        _ => Ok(vec![Event::RuntimeChanged(RuntimeEvent::GlobalPause {
            paused: false,
        })]),
    }));
    let bus = EventBus::new();
    let telemetry = TelemetryHub::new();
    let d = doc();
    let mappings = SharedMappings::new(MappingResolver::new(vec![Mapping {
        id: MappingId::from_raw("h"),
        source: ControlSource::Http {
            path: "/scene/intro".into(),
        },
        context: MappingContext::Global,
        command: Box::new(CommandPayload::StandbyNext),
        name: String::new(),
        mode: Default::default(),
        value: None,
        extra: Default::default(),
    }]));
    let deps = HttpDeps {
        sink: sink.clone(),
        state: Arc::new(DocState::fixed(d.clone())),
        events: Some(bus.clone()),
        telemetry: Some(telemetry.clone()),
        mappings,
    };
    let mut surface = HttpSurface::new(HttpConfig { port: 0, ..cfg }, deps);
    surface.start().unwrap();
    Fixture {
        surface,
        sink,
        bus,
        telemetry,
        doc: d,
    }
}

fn base(addr: SocketAddr) -> String {
    format!("http://{addr}")
}

async fn sandbox_blocks_connect(addr: SocketAddr) -> bool {
    match tokio::net::TcpStream::connect(addr).await {
        Err(e)
            if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1) =>
        {
            eprintln!("skipping http test: sandbox restricts loopback tcp connect");
            true
        }
        _ => false,
    }
}

#[tokio::test]
async fn ctl_30_rest_endpoints() {
    let f = fixture(HttpConfig::default());
    let addr = f.surface.local_addr().unwrap();
    if sandbox_blocks_connect(addr).await {
        return;
    }
    let b = base(addr);
    let c = reqwest::Client::new();

    let st: serde_json::Value = c
        .get(format!("{b}/api/v1/state"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["project"]["name"], "Gala");
    assert_eq!(st["app_mode"], "edit");
    assert_eq!(st["cue_count"], 2);

    let cues: serde_json::Value = c
        .get(format!("{b}/api/v1/cues"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cues[1]["number"], "2");
    assert_eq!(cues[1]["kind"], "document");

    // POST /commands, payload form
    let r = c
        .post(format!("{b}/api/v1/commands"))
        .body(r#"{"kind":"bus.gain","target":"music","db":-6.0,"ramp_us":null}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let body: serde_json::Value = r.json().await.unwrap();
    assert_eq!(body["events"][0]["event"], "runtime_changed");
    // full Command form; source forced to http
    let r = c
        .post(format!("{b}/api/v1/commands"))
        .body(r#"{"source":"ui","payload":{"kind":"transport.go"}}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let cmds = f.sink.commands();
    assert!(cmds.iter().all(|c| c.source == CommandSource::Http));
    assert_eq!(cmds[1].payload, CommandPayload::Go);

    // CommandError → JSON with proper status (CTL-01: core says no, we pass it on)
    let r = c
        .post(format!("{b}/api/v1/commands"))
        .body(r#"{"kind":"project.rename","name":"x"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let e: serde_json::Value = r.json().await.unwrap();
    assert_eq!(e["code"], "forbidden_in_show");
    assert!(e["hint"].as_str().unwrap().contains("Edit mode"));
    let r = c
        .post(format!("{b}/api/v1/commands"))
        .body(r#"{"kind":"cue.start","cue":{"number":"99"}}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    let r = c
        .post(format!("{b}/api/v1/commands"))
        .body("not json")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(
        r.json::<serde_json::Value>().await.unwrap()["code"],
        "invalid_argument"
    );

    // transport shortcuts
    f.sink.clear();
    for a in ["go", "pause", "resume", "stop", "next", "prev"] {
        let r = c
            .post(format!("{b}/api/v1/transport/{a}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{a}");
    }
    let r = c
        .post(format!("{b}/api/v1/transport/panic"))
        .body(r#"{"hard":true}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = c
        .post(format!("{b}/api/v1/transport/stop"))
        .body(r#"{"fade_s":2}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let kinds: Vec<String> = f.sink.commands().iter().map(|c| c.payload.kind()).collect();
    assert_eq!(
        kinds,
        [
            "transport.go",
            "transport.pause",
            "transport.resume",
            "transport.stop",
            "transport.next",
            "transport.prev",
            "transport.panic",
            "transport.stop"
        ]
    );
    assert_eq!(
        f.sink.commands()[6].payload,
        CommandPayload::Panic { hard: true }
    );
    assert_eq!(
        c.post(format!("{b}/api/v1/transport/explode"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // mapping trigger
    let r = c
        .post(format!("{b}/api/v1/trigger/scene/intro"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        f.sink.commands().last().unwrap().payload,
        CommandPayload::StandbyNext
    );
    assert_eq!(
        c.post(format!("{b}/api/v1/trigger/nope"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // body size limit
    let big = format!(
        r#"{{"kind":"project.rename","name":"{}"}}"#,
        "x".repeat(100_000)
    );
    assert_eq!(
        c.post(format!("{b}/api/v1/commands"))
            .body(big)
            .send()
            .await
            .unwrap()
            .status(),
        413
    );

    // unknown endpoint, remote page, no CORS headers by default
    assert_eq!(
        c.get(format!("{b}/api/v1/nope"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let r = c
        .get(format!("{b}/remote"))
        .header("Origin", "http://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert!(
        r.headers().get("access-control-allow-origin").is_none(),
        "CTL-32: CORS off by default"
    );
    let html = r.text().await.unwrap();
    assert!(html.contains("/api/v1/transport/") || html.contains("transport/go"));
    assert!(html.contains("PANIC"));

    let status = f.surface.status();
    assert!(status.running);
    assert!(status.listening.unwrap().starts_with("http://127.0.0.1:"));
    assert!(status.errors >= 3);
    let _ = &f.doc;
}

#[tokio::test]
async fn ctl_32_token_required_and_checked() {
    let token = "s3cret-token-0123456789";
    let f = fixture(HttpConfig {
        token: Some(token.into()),
        ..HttpConfig::default()
    });
    let addr = f.surface.local_addr().unwrap();
    if sandbox_blocks_connect(addr).await {
        return;
    }
    let b = base(addr);
    let c = reqwest::Client::new();
    let r = c.get(format!("{b}/api/v1/state")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert!(r.headers().get("www-authenticate").is_some());
    let r = c
        .get(format!("{b}/api/v1/state"))
        .bearer_auth("wrong-token-0000000000")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = c
        .get(format!("{b}/api/v1/state"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        c.post(format!("{b}/api/v1/transport/go"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert!(f.sink.commands().is_empty());
    // query token is only for the WebSocket endpoint
    let r = c
        .get(format!("{b}/api/v1/state?access_token={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // WS with query token works, without it does not
    let addr = f.surface.local_addr().unwrap();
    assert!(
        tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/events"))
            .await
            .is_err()
    );
    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/events?access_token={token}"))
            .await
            .unwrap();
    let hello = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(hello.to_text().unwrap().contains("\"hello\""));
}

#[test]
fn ctl_32_lan_bind_without_token_is_refused() {
    let deps = HttpDeps {
        sink: RecordingSink::new(),
        state: Arc::new(DocState::fixed(doc())),
        events: None,
        telemetry: None,
        mappings: Arc::new(SharedMappings::default()),
    };
    let cfg = HttpConfig {
        bind: "0.0.0.0".parse().unwrap(),
        port: 0,
        ..HttpConfig::default()
    };
    let mut s = HttpSurface::new(cfg, deps);
    assert!(s.start().is_err());
    assert!(!s.status().running);
    assert!(s.status().last_error.unwrap().contains("CTL-32"));
}

#[tokio::test]
async fn ctl_32_rate_limit() {
    let f = fixture(HttpConfig {
        requests_per_sec: 1.0,
        burst: 3.0,
        ..HttpConfig::default()
    });
    let addr = f.surface.local_addr().unwrap();
    if sandbox_blocks_connect(addr).await {
        return;
    }
    let b = base(addr);
    let c = reqwest::Client::new();
    let mut codes = Vec::new();
    for _ in 0..6 {
        codes.push(
            c.get(format!("{b}/api/v1/state"))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16(),
        );
    }
    assert_eq!(&codes[..3], &[200, 200, 200]);
    assert!(codes[3..].contains(&429), "{codes:?}");
}

#[tokio::test]
async fn ctl_32_cors_when_configured() {
    let f = fixture(HttpConfig {
        cors_origins: vec!["http://console.local".into()],
        ..HttpConfig::default()
    });
    let addr = f.surface.local_addr().unwrap();
    if sandbox_blocks_connect(addr).await {
        return;
    }
    let b = base(addr);
    let r = reqwest::Client::new()
        .get(format!("{b}/api/v1/state"))
        .header("Origin", "http://console.local")
        .send()
        .await
        .unwrap();
    assert_eq!(
        r.headers().get("access-control-allow-origin").unwrap(),
        "http://console.local"
    );
}

#[tokio::test]
async fn ctl_31_websocket_events_and_throttled_telemetry() {
    let f = fixture(HttpConfig {
        telemetry_hz: 100.0,
        ..HttpConfig::default()
    });
    let addr = f.surface.local_addr().unwrap();
    if sandbox_blocks_connect(addr).await {
        return;
    }
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/v1/events"))
        .await
        .unwrap();
    let next_json =
        |m: Message| serde_json::from_str::<serde_json::Value>(m.to_text().unwrap()).unwrap();
    let hello = next_json(ws.next().await.unwrap().unwrap());
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["state"]["project"]["name"], "Gala");

    // wait until the session is registered
    for _ in 0..50 {
        if f.surface.status().clients == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(f.surface.status().clients, 1, "CTL-04: client count");

    // only events
    ws.send(Message::text(r#"{"subscribe":["events"]}"#))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let cue = f.doc.sequences[0].children[0].id.clone();
    f.bus.publish(Event::RuntimeChanged(RuntimeEvent::CueState {
        cue: cue.clone(),
        state: CueState::Running,
    }));
    let ev = loop {
        let m = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let v = next_json(m);
        if v["type"] == "event" {
            break v;
        }
    };
    assert_eq!(ev["data"]["event"], "runtime_changed");
    assert_eq!(ev["data"]["type"], "cue_state");
    // the bridge also fed the state provider
    let b = base(addr);
    let st: serde_json::Value = reqwest::get(format!("{b}/api/v1/state"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["current"]["number"], "1");

    // telemetry: rate clamped to 15 Hz, only on change
    ws.send(Message::text(r#"{"subscribe":["telemetry"]}"#))
        .await
        .unwrap();
    let slot = f.telemetry.slot("pos");
    let start = tokio::time::Instant::now();
    let mut count = 0u32;
    let mut i = 0;
    while start.elapsed() < Duration::from_millis(1000) {
        slot.set(serde_json::json!(i));
        i += 1;
        if let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_millis(5), ws.next()).await
            && next_json(m)["type"] == "telemetry"
        {
            count += 1;
        }
    }
    assert!(count >= 5, "telemetry should flow, got {count}");
    assert!(count <= 17, "CTL-31: ≤ 15 Hz, got {count} in 1 s");

    drop(ws);
    let mut s = f.surface;
    s.stop();
    assert!(!s.status().running);
    assert_eq!(s.status().clients, 0);
}

/// DOC-34: the clicker actions (next / prev / goto / black / white) are reachable over HTTP,
/// OSC and MIDI — all three become the same `doc.*` commands of the bus.
#[tokio::test]
async fn doc_34_document_actions_over_http_osc_and_midi() {
    let f = fixture(HttpConfig::default());
    let addr = f.surface.local_addr().unwrap();
    if !sandbox_blocks_connect(addr).await {
        let b = base(addr);
        let c = reqwest::Client::new();
        for body in [
            r#"{"kind":"doc.next","target":"presenter"}"#,
            r#"{"kind":"doc.prev","target":"presenter"}"#,
            r#"{"kind":"doc.goto","target":"presenter","page":3}"#,
            r#"{"kind":"doc.black","target":"presenter","on":true}"#,
            r#"{"kind":"doc.white","target":"presenter","on":null}"#,
        ] {
            let r = c
                .post(format!("{b}/api/v1/commands"))
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200, "{body}");
        }
        let cmds = f.sink.commands();
        assert_eq!(cmds.len(), 5);
        assert!(matches!(
            cmds[2].payload,
            CommandPayload::DocGoto { page: 3, .. }
        ));
        assert!(cmds.iter().all(|c| c.source == CommandSource::Http));
    }

    // OSC (Appendix C).
    let osc = sd_io_control::osc::translate::translate("/sd/v1/doc/presenter/next", &[]).unwrap();
    assert_eq!(
        osc,
        CommandPayload::DocNext {
            target: "presenter".into()
        }
    );
    // MIDI: a learned note bound to "next slide".
    let note = sd_io_control::mapping::midi_source(
        sd_model::entities::MidiMessageKind::NoteOn,
        Some(1),
        Some(60),
    );
    let r = MappingResolver::with_defaults(&[Mapping {
        id: MappingId::from_raw("m"),
        source: note.clone(),
        context: MappingContext::Global,
        command: Box::new(CommandPayload::DocNext {
            target: "presenter".into(),
        }),
        name: String::new(),
        mode: Default::default(),
        value: None,
        extra: Default::default(),
    }]);
    assert!(matches!(
        r.resolve(&note, MappingContext::Presenter),
        Some(CommandPayload::DocNext { .. })
    ));
}

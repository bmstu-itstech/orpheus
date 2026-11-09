//! Process plugin tests: Appendix B.2 handshake, PLG-11 supervisor, PLG-21 validation.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use sd_core::registry::Origin;
use sd_model::ids::CueId;
use sd_plugin_api::{CueNotification, CueRequest, PluginCueExecutor};
use sd_plugin_host::{PluginHost, PluginState};
use serde_json::json;

const WAIT: Duration = Duration::from_secs(10);
const ECHO: &str = env!("CARGO_BIN_EXE_orpheus-echo-plugin");

fn write_echo(dir: &Path, id: &str, mode: &str, caps: &str) -> PathBuf {
    let root = dir.join(id);
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let exe = root
        .join("bin")
        .join(if cfg!(windows) { "echo.exe" } else { "echo" });
    std::fs::copy(ECHO, &exe).unwrap();
    let rel = if cfg!(windows) {
        "bin/echo.exe"
    } else {
        "bin/echo"
    };
    std::fs::write(
        root.join("plugin.toml"),
        manifest(
            id,
            "process",
            "",
            caps,
            &format!(
                "[contributes]\ncue_kinds = [{{ id = \"echo.say\", title = \"Say\" }}, {{ id = \"echo.wait\", title = \"Wait\" }}, {{ id = \"echo.cmd\", title = \"Cmd\" }}]\n\n[plugin.entry]\nany = [\"{rel}\", \"{mode}\"]\n"
            ),
        ),
    )
    .unwrap();
    root
}

fn req(kind: &str, params: serde_json::Value) -> CueRequest {
    CueRequest {
        cue_id: CueId::new(),
        kind: kind.into(),
        params,
        at_us: None,
    }
}

fn logs_text(host: &PluginHost, id: &str) -> String {
    host.logs(id)
        .iter()
        .map(|l| l.message.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn settle(host: &PluginHost, id: &str) -> PluginState {
    host.wait_for(id, WAIT, |s| *s != PluginState::Loading)
        .unwrap()
}

#[test]
fn appendix_b2_handshake_registers_contributions() {
    let env = Env::new();
    write_echo(
        &env.user_dir(),
        "test.echo",
        "normal",
        "\"runtime.control\" = true",
    );
    let host = env.host(env.config());
    host.load_project(
        &env.doc(&[
            json!({"id": "test.echo", "granted": ["runtime.control"], "config": {"port": 4455}}),
        ]),
        None,
    );
    assert_eq!(settle(&host, "test.echo"), PluginState::Active);
    // `registered` from the initialize result + the `register` request.
    for k in ["echo.say", "echo.cmd", "echo.wait"] {
        assert!(
            wait_until(WAIT, || env.registries.cue_kinds.contains(k)),
            "{k} not registered"
        );
        assert!(host.handles(k));
    }
    let o = env
        .registries
        .cue_kinds
        .entries()
        .into_iter()
        .find(|(id, _, _)| id == "echo.say")
        .unwrap()
        .1;
    assert_eq!(o, Origin::Plugin("test.echo".into()));
    assert!(wait_until(WAIT, || logs_text(&host, "test.echo").contains(
        r#"granted=["runtime.control"] settings={"port":4455}"#
    )));
    let st = host
        .statuses()
        .into_iter()
        .find(|s| s.id == "test.echo")
        .unwrap();
    assert!(
        st.warnings.iter().any(|w| w.contains("not OS-sandboxed")),
        "PLG-03"
    );

    host.unload("test.echo");
    assert_eq!(host.state("test.echo"), None);
    assert!(!env.registries.cue_kinds.contains("echo.say"));
}

#[test]
fn plg_23_cue_start_finishes_and_stop_is_routed() {
    let env = Env::new();
    write_echo(&env.user_dir(), "test.echo2", "normal", "");
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.echo2"})]), None);
    assert_eq!(settle(&host, "test.echo2"), PluginState::Active);
    let r = req("echo.say", json!({"text": "hi"}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| {
        matches!(n, CueNotification::Finished { .. })
    })
    .unwrap();
    assert_eq!(n.cue_id(), &r.cue_id);

    assert!(wait_until(WAIT, || host.handles("echo.wait")));
    let w = req("echo.wait", json!({}));
    host.start(&w).unwrap();
    assert!(
        wait_note(
            &host,
            WAIT,
            |n| matches!(n, CueNotification::Running { cue_id } if cue_id == &w.cue_id)
        )
        .is_some()
    );
    host.stop(&w.cue_id);
    // The plugin answers cue.stop with cue.finished, which the host ignores (cue was stopped).
    assert!(
        wait_note(&host, Duration::from_millis(300), |n| n.cue_id()
            == &w.cue_id)
        .is_none()
    );
}

#[test]
fn bridge_command_send_requires_capability() {
    let env = Env::new();
    write_echo(&env.user_dir(), "test.echo3", "normal", "");
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.echo3"})]), None);
    assert_eq!(settle(&host, "test.echo3"), PluginState::Active);
    let r = req("echo.cmd", json!({"command": {"kind": "transport.go"}}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| matches!(n, CueNotification::Failed { .. })).unwrap();
    assert!(
        matches!(n, CueNotification::Failed { reason, .. } if reason.contains("runtime.control"))
    );
    assert!(env.runtime.lock().unwrap().is_empty());
}

#[test]
fn bridge_command_send_with_capability_reaches_core() {
    let env = Env::new();
    write_echo(
        &env.user_dir(),
        "test.echo4",
        "normal",
        "\"runtime.control\" = true",
    );
    let host = env.host(env.config());
    host.load_project(
        &env.doc(&[json!({"id": "test.echo4", "granted": ["runtime.control"]})]),
        None,
    );
    assert_eq!(settle(&host, "test.echo4"), PluginState::Active);
    host.start(&req(
        "echo.cmd",
        json!({"command": {"kind": "transport.go"}}),
    ))
    .unwrap();
    wait_note(&host, WAIT, |n| {
        matches!(n, CueNotification::Finished { .. })
    })
    .unwrap();
    assert_eq!(env.runtime.lock().unwrap().as_slice(), ["transport.go"]);
}

#[test]
fn plg_11_crash_restarts_three_times_then_failed() {
    let env = Env::new();
    let root = write_echo(&env.user_dir(), "test.crash", "crash", "");
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.crash"})]), None);
    let st = host.wait_for("test.crash", WAIT, |s| matches!(s, PluginState::Failed(_)));
    assert!(
        matches!(st, Some(PluginState::Failed(ref r)) if r.contains("3 restarts")),
        "{st:?}"
    );
    let spawns = std::fs::read_to_string(root.join("spawns.log")).unwrap();
    assert_eq!(spawns.lines().count(), 4, "1 start + 3 restarts");
    let alerts = env.alerts();
    assert_eq!(
        alerts
            .iter()
            .filter(|a| a.code == "plugin.restarting")
            .count(),
        3
    );
    assert!(alerts.iter().any(|a| a.code == "plugin.failed"));
}

#[test]
fn plg_11_crash_after_init_fails_running_cue_and_removes_contributions() {
    let env = Env::new();
    write_echo(&env.user_dir(), "test.crash2", "crash-after-init", "");
    let mut cfg = env.config();
    cfg.supervisor.max_restarts = 0;
    let host = env.host(cfg);
    host.load_project(&env.doc(&[json!({"id": "test.crash2"})]), None);
    let st = host.wait_for("test.crash2", WAIT, |s| matches!(s, PluginState::Failed(_)));
    assert!(matches!(st, Some(PluginState::Failed(_))), "{st:?}");
    assert!(!env.registries.cue_kinds.contains("echo.say"));
    assert!(host.start(&req("echo.say", json!({}))).is_err());
}

#[test]
fn plg_11_hang_is_detected_and_killed() {
    let env = Env::new();
    let root = write_echo(&env.user_dir(), "test.hang", "hang", "");
    let mut cfg = env.config();
    cfg.supervisor.max_restarts = 0;
    let host = env.host(cfg);
    let t0 = Instant::now();
    host.load_project(&env.doc(&[json!({"id": "test.hang"})]), None);
    let st = host.wait_for("test.hang", WAIT, |s| matches!(s, PluginState::Failed(_)));
    assert!(
        matches!(st, Some(PluginState::Failed(ref r)) if r.contains("hang")),
        "{st:?}"
    );
    assert!(t0.elapsed() < Duration::from_secs(5));
    #[cfg(unix)]
    {
        let pid = std::fs::read_to_string(root.join("pid")).unwrap();
        let alive = std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .status()
            .unwrap()
            .success();
        assert!(!alive, "hung plugin process {pid} must be killed");
    }
    #[cfg(not(unix))]
    let _ = root;
}

#[test]
fn plg_21_garbage_output_is_an_error_not_a_crash() {
    let env = Env::new();
    write_echo(&env.user_dir(), "test.garbage", "garbage", "");
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.garbage"})]), None);
    assert_eq!(settle(&host, "test.garbage"), PluginState::Active);
    assert!(wait_until(WAIT, || {
        let l = logs_text(&host, "test.garbage");
        l.contains("framing error") && l.contains("invalid message")
    }));
    let r = req("echo.say", json!({}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| {
        n.cue_id() == &r.cue_id && !matches!(n, CueNotification::Running { .. })
    })
    .unwrap();
    assert!(matches!(n, CueNotification::Finished { .. }), "{n:?}");
    assert_eq!(host.state("test.garbage"), Some(PluginState::Active));
}

#[test]
fn missing_executable_is_failed_without_restarts() {
    let env = Env::new();
    let root = write_echo(&env.user_dir(), "test.noexe", "normal", "");
    std::fs::remove_file(
        root.join("bin")
            .join(if cfg!(windows) { "echo.exe" } else { "echo" }),
    )
    .unwrap();
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.noexe"})]), None);
    let st = host.wait_for("test.noexe", WAIT, |s| matches!(s, PluginState::Failed(_)));
    assert!(
        matches!(st, Some(PluginState::Failed(ref r)) if r.contains("not found")),
        "{st:?}"
    );
}

#[test]
fn sdplugin_archive_is_discovered() {
    use std::io::Write;
    let env = Env::new();
    std::fs::create_dir_all(env.user_dir()).unwrap();
    let f = std::fs::File::create(env.user_dir().join("hello.sdplugin")).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default();
    z.start_file("hello/plugin.toml", opt).unwrap();
    z.write_all(manifest("test.zipped", "script", "entry = \"main.luau\"", "", "").as_bytes())
        .unwrap();
    z.start_file("hello/main.luau", opt).unwrap();
    z.write_all(b"sd.register_cue_kind({ id = \"zip.say\", start = function() end })")
        .unwrap();
    z.finish().unwrap();
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.zipped"})]), None);
    assert_eq!(settle(&host, "test.zipped"), PluginState::Active);
    assert!(host.handles("zip.say"));
}

#[test]
fn hello_python_example_if_python_available() {
    let python_ok = std::process::Command::new("python3")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !python_ok {
        eprintln!("python3 not available — skipping");
        return;
    }
    let env = Env::new();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples");
    let mut cfg = env.config();
    cfg.user_dirs = vec![example];
    let host = env.host(cfg);
    let id = "org.orpheus.examples.hello-python";
    host.load_project(&env.doc(&[json!({"id": id})]), None);
    assert_eq!(
        settle(&host, id),
        PluginState::Active,
        "{}",
        logs_text(&host, id)
    );
    assert!(host.handles("pydemo.say"));
    let r = req("pydemo.say", json!({"text": "Hello from the test"}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| n.cue_id() == &r.cue_id).unwrap();
    assert!(matches!(n, CueNotification::Finished { .. }), "{n:?}");
    assert!(wait_until(WAIT, || logs_text(&host, id)
        .contains("Hello from the test")));
    // Survives a few heartbeats.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(host.state(id), Some(PluginState::Active));
    host.unload(id);
}

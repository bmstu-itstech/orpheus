//! Script (Luau) plugin tests: PLG-01, PLG-02, PLG-12, PLG-13, PLG-20, PLG-23, §8.7.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use sd_core::registry::Origin;
use sd_model::ids::CueId;
use sd_plugin_api::{CueNotification, CueRequest, PluginCueExecutor};
use sd_plugin_host::PluginState;
use serde_json::json;

const WAIT: Duration = Duration::from_secs(5);

fn req(kind: &str, params: serde_json::Value) -> CueRequest {
    CueRequest {
        cue_id: CueId::new(),
        kind: kind.into(),
        params,
        at_us: None,
    }
}

fn logs_text(host: &sd_plugin_host::PluginHost, id: &str) -> String {
    host.logs(id)
        .iter()
        .map(|l| l.message.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

fn active(host: &sd_plugin_host::PluginHost, id: &str) -> PluginState {
    host.wait_for(id, WAIT, |s| *s != PluginState::Loading)
        .unwrap()
}

#[test]
fn plg_02_sandbox_escapes_are_blocked() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.sandbox",
        "",
        r#"
local function try(f) local ok = pcall(f) return tostring(ok) end
sd.log.info("os=" .. try(function() return os.execute("echo pwned") end))
sd.log.info("io=" .. try(function() return io.open("/etc/passwd") end))
sd.log.info("require=" .. try(function() return require("socket") end))
sd.log.info("loadstring=" .. try(function() return loadstring("return 1")() end))
sd.log.info("load=" .. try(function() return load("return 1")() end))
sd.log.info("getfenv=" .. try(function() return getfenv(1) end))
sd.log.info("debug=" .. tostring(debug == nil))
sd.log.info("tamper_sd=" .. try(function() sd.command = function() return true end end))
sd.log.info("tamper_string=" .. try(function() string.rep = nil end))
sd.log.info("tamper_meta=" .. try(function() getmetatable("").__index = {} end))
print("print goes to the log")
"#,
    );
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.sandbox"})]), None);
    assert_eq!(active(&host, "test.sandbox"), PluginState::Active);
    let logs = logs_text(&host, "test.sandbox");
    for expected in [
        "os=false",
        "io=false",
        "require=false",
        "loadstring=false",
        "load=false",
        "getfenv=false",
        "debug=true",
        "tamper_sd=false",
        "tamper_string=false",
        "tamper_meta=false",
        "print goes to the log",
    ] {
        assert!(logs.contains(expected), "missing `{expected}` in:\n{logs}");
    }
}

#[test]
fn plg_02_bytecode_is_rejected() {
    let env = Env::new();
    // Real, valid Luau bytecode: text-only chunk mode must refuse it.
    let root = write_script(&env.user_dir(), "test.bytecode", "", "");
    let bytecode = mlua::Compiler::new()
        .compile("sd.log.info('bytecode ran')")
        .unwrap();
    std::fs::write(root.join("main.luau"), bytecode).unwrap();
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.bytecode"})]), None);
    assert!(matches!(
        active(&host, "test.bytecode"),
        PluginState::Failed(_)
    ));
    assert!(!logs_text(&host, "test.bytecode").contains("bytecode ran"));
    assert!(
        matches!(host.state("test.bytecode"), Some(PluginState::Failed(r)) if r.contains("binary chunk"))
    );
}

#[test]
fn appendix_b3_register_cue_kind_and_start_roundtrip() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "org.example.demo",
        "",
        r#"
local sd = ...
sd.register_cue_kind({
  id    = "demo.say",
  title = "Log a message",
  schema = { type = "object", properties = { text = { type = "string" } } },
  start = function(cue)
    sd.log.info(cue.params.text)
    return "finished"
  end,
})
"#,
    );
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "org.example.demo"})]), None);
    assert_eq!(active(&host, "org.example.demo"), PluginState::Active);
    let entry = env
        .registries
        .cue_kinds
        .entries()
        .into_iter()
        .find(|(id, _, _)| id == "demo.say")
        .expect("registered");
    assert_eq!(entry.1, Origin::Plugin("org.example.demo".into()));
    assert_eq!(
        entry.2.params_schema["properties"]["text"]["type"],
        "string"
    );
    assert!(host.handles("demo.say"));

    let r = req("demo.say", json!({"text": "Hello from Luau"}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| n.cue_id() == &r.cue_id).expect("notification");
    assert_eq!(
        n,
        CueNotification::Finished {
            cue_id: r.cue_id.clone()
        }
    );
    assert!(logs_text(&host, "org.example.demo").contains("Hello from Luau"));

    // Unknown kind is an error, not a crash.
    assert!(host.start(&req("demo.nope", json!({}))).is_err());

    // Unload removes contributions (remove_origin).
    host.unload("org.example.demo");
    assert!(!env.registries.cue_kinds.contains("demo.say"));
    assert!(!host.handles("demo.say"));
}

#[test]
fn plg_23_running_cue_finishes_via_timer_and_stop_is_routed() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.timer",
        "\"timer\" = true",
        r#"
sd.register_cue_kind({
  id = "test.later",
  start = function(cue)
    sd.cue.progress(cue.id, 0.5, "half")
    sd.timer.after(30, function() sd.cue.finished(cue.id) end)
    return "running"
  end,
})
sd.register_cue_kind({
  id = "test.forever",
  start = function(cue) return "running" end,
  stop = function(cue) sd.log.info("stopped " .. cue.id) end,
})
"#,
    );
    let host = env.host(env.config());
    host.load_project(
        &env.doc(&[json!({"id": "test.timer", "granted": ["timer"]})]),
        None,
    );
    assert_eq!(active(&host, "test.timer"), PluginState::Active);
    let r = req("test.later", json!({}));
    host.start(&r).unwrap();
    let mut seen = Vec::new();
    let until = Instant::now() + WAIT;
    while Instant::now() < until
        && !seen
            .iter()
            .any(|n| matches!(n, CueNotification::Finished { .. }))
    {
        seen.extend(host.drain_notifications());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        matches!(seen[0], CueNotification::Progress { progress, .. } if (progress - 0.5).abs() < 1e-6)
    );
    assert!(
        seen.iter()
            .any(|n| matches!(n, CueNotification::Running { .. }))
    );
    assert!(matches!(
        seen.last(),
        Some(CueNotification::Finished { .. })
    ));

    let r = req("test.forever", json!({}));
    host.start(&r).unwrap();
    assert!(
        wait_note(&host, WAIT, |n| matches!(
            n,
            CueNotification::Running { .. }
        ))
        .is_some()
    );
    host.stop(&r.cue_id);
    assert!(wait_until(WAIT, || logs_text(&host, "test.timer")
        .contains(&format!("stopped {}", r.cue_id))));
}

#[test]
fn timer_without_capability_fails_the_cue() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.notimer",
        "",
        r#"sd.register_cue_kind({ id = "test.t", start = function(c) sd.timer.after(1, function() end) end })"#,
    );
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.notimer"})]), None);
    active(&host, "test.notimer");
    let r = req("test.t", json!({}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| n.cue_id() == &r.cue_id).unwrap();
    assert!(matches!(n, CueNotification::Failed { reason, .. } if reason.contains("timer")));
    assert_eq!(host.state("test.notimer"), Some(PluginState::Active));
}

#[test]
fn section_8_7_infinite_loop_is_interrupted() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.loop",
        "",
        r#"
sd.register_cue_kind({ id = "test.spin", start = function(cue)
  while true do pcall(function() while true do end end) end
end })
"#,
    );
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.loop"})]), None);
    assert_eq!(active(&host, "test.loop"), PluginState::Active);
    let r = req("test.spin", json!({}));
    let t0 = Instant::now();
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| n.cue_id() == &r.cue_id).expect("cue failed");
    let elapsed = t0.elapsed();
    assert!(matches!(n, CueNotification::Failed { .. }), "{n:?}");
    assert!(
        elapsed < Duration::from_secs(2),
        "interrupted after {elapsed:?}"
    );
    let st = host.wait_for("test.loop", WAIT, |s| matches!(s, PluginState::Failed(_)));
    assert!(
        matches!(st, Some(PluginState::Failed(ref r)) if r.contains("time budget")),
        "{st:?}"
    );
    assert!(!env.registries.cue_kinds.contains("test.spin"));
    assert!(env.alerts().iter().any(|a| a.code == "plugin.failed"));
}

#[test]
fn section_8_7_infinite_loop_at_load_time() {
    let env = Env::new();
    write_script(&env.user_dir(), "test.loadloop", "", "while true do end");
    let host = env.host(env.config());
    let t0 = Instant::now();
    host.load_project(&env.doc(&[json!({"id": "test.loadloop"})]), None);
    let st = host.wait_for("test.loadloop", WAIT, |s| {
        matches!(s, PluginState::Failed(_))
    });
    assert!(matches!(st, Some(PluginState::Failed(_))), "{st:?}");
    assert!(t0.elapsed() < Duration::from_secs(3));
}

#[test]
fn plg_02_memory_bomb_is_stopped() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.bomb",
        "",
        r#"
sd.register_cue_kind({ id = "test.bomb", start = function(cue)
  local t = {}
  for i = 1, 100000000 do t[i] = string.rep("x", 4096) .. i end
end })
"#,
    );
    let mut cfg = env.config();
    cfg.script.call_budget = Duration::from_secs(10);
    cfg.script.memory_bytes = 8 * 1024 * 1024;
    let host = env.host(cfg);
    host.load_project(&env.doc(&[json!({"id": "test.bomb"})]), None);
    assert_eq!(active(&host, "test.bomb"), PluginState::Active);
    let r = req("test.bomb", json!({}));
    host.start(&r).unwrap();
    let n = wait_note(&host, Duration::from_secs(10), |n| n.cue_id() == &r.cue_id).unwrap();
    assert!(matches!(n, CueNotification::Failed { .. }));
    let st = host.wait_for("test.bomb", WAIT, |s| matches!(s, PluginState::Failed(_)));
    assert!(
        matches!(st, Some(PluginState::Failed(ref r)) if r.contains("memory")),
        "{st:?}"
    );
}

const COMMANDER: &str = r#"
sd.register_cue_kind({ id = "test.go", start = function(cue)
  local ok, err = sd.command({ kind = "transport.go" })
  sd.log.info("go ok=" .. tostring(ok) .. " err=" .. tostring(err))
  local ok2, err2 = sd.command({ kind = "project.rename", name = "Hacked" })
  sd.log.info("rename ok=" .. tostring(ok2) .. " err=" .. tostring(err2))
  local ok3 = sd.command({ kind = "plugin.remove", id = "x.y" })
  sd.log.info("escalate ok=" .. tostring(ok3))
  local v, qerr = sd.query("project")
  sd.log.info("query=" .. tostring(v and v.name) .. " qerr=" .. tostring(qerr))
  return "finished"
end })
"#;

#[test]
fn bridge_capability_denial_of_sd_command() {
    let env = Env::new();
    write_script(&env.user_dir(), "test.cmd", "", COMMANDER);
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.cmd"})]), None);
    active(&host, "test.cmd");
    let r = req("test.go", json!({}));
    host.start(&r).unwrap();
    wait_note(&host, WAIT, |n| {
        matches!(n, CueNotification::Finished { .. })
    })
    .unwrap();
    let logs = logs_text(&host, "test.cmd");
    assert!(logs.contains("go ok=false"), "{logs}");
    assert!(logs.contains("runtime.control"), "{logs}");
    assert!(logs.contains("rename ok=false"), "{logs}");
    assert!(logs.contains("escalate ok=false"), "{logs}");
    assert!(logs.contains("query=nil"), "{logs}");
    assert!(env.runtime.lock().unwrap().is_empty());
    assert_eq!(env.core.snapshot().project.name, "Test show");
}

#[test]
fn bridge_commands_with_capabilities_reach_the_core() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.cmd2",
        "\"runtime.control\" = true\n\"project.write\" = true\n\"project.read\" = true",
        COMMANDER,
    );
    let host = env.host(env.config());
    host.load_project(
        &env.doc(&[json!({"id": "test.cmd2", "granted": ["runtime.control", "project.write", "project.read"]})]),
        None,
    );
    assert_eq!(active(&host, "test.cmd2"), PluginState::Active);
    host.start(&req("test.go", json!({}))).unwrap();
    wait_note(&host, WAIT, |n| {
        matches!(n, CueNotification::Finished { .. })
    })
    .unwrap();
    let logs = logs_text(&host, "test.cmd2");
    assert!(logs.contains("go ok=true"), "{logs}");
    assert!(logs.contains("rename ok=true"), "{logs}");
    assert!(logs.contains("escalate ok=false"), "{logs}");
    assert!(
        logs.contains("query=Test show") || logs.contains("query=Hacked"),
        "{logs}"
    );
    assert_eq!(env.runtime.lock().unwrap().as_slice(), ["transport.go"]);
    assert_eq!(env.core.snapshot().project.name, "Hacked");
}

#[test]
fn plg_01_needs_approval_until_granted() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.approve",
        "\"runtime.control\" = true",
        "",
    );
    let host = env.host(env.config());
    let doc = env.doc(&[json!({"id": "test.approve"})]);
    host.load_project(&doc, None);
    assert_eq!(
        host.state("test.approve"),
        Some(PluginState::NeedsApproval(vec!["runtime.control".into()]))
    );
    let granted: sd_model::entities::PluginRef =
        serde_json::from_value(json!({"id": "test.approve", "granted": ["runtime.control"]}))
            .unwrap();
    host.apply_plugin_ref(&granted, &doc);
    assert_eq!(active(&host, "test.approve"), PluginState::Active);
}

#[test]
fn plg_12_safe_mode_and_plg_13_missing_and_disabled() {
    let env = Env::new();
    write_script(&env.user_dir(), "test.a", "", "");
    write_script(&env.user_dir(), "test.unused", "", "");
    let mut cfg = env.config();
    cfg.safe_mode = true;
    let host = env.host(cfg);
    let doc = env.doc(&[json!({"id": "test.a"}), json!({"id": "test.missing"})]);
    host.load_project(&doc, None);
    assert_eq!(host.state("test.a"), Some(PluginState::Disabled));
    assert_eq!(host.state("test.missing"), Some(PluginState::Missing));
    assert_eq!(host.state("test.unused"), Some(PluginState::Disabled));
    drop(host);

    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.a", "enabled": false})]), None);
    assert_eq!(host.state("test.a"), Some(PluginState::Disabled));
    host.load_project(
        &env.doc(&[json!({"id": "test.a", "version_req": ">=2"})]),
        None,
    );
    assert!(matches!(
        host.state("test.a"),
        Some(PluginState::Incompatible(_))
    ));
}

#[test]
fn plg_20_incompatible_api_version() {
    let env = Env::new();
    let root = write_script(&env.user_dir(), "test.future", "", "");
    let toml = std::fs::read_to_string(root.join("plugin.toml"))
        .unwrap()
        .replace("api_version = \"1.0\"", "api_version = \"2.0\"");
    std::fs::write(root.join("plugin.toml"), toml).unwrap();
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.future"})]), None);
    assert!(matches!(
        host.state("test.future"),
        Some(PluginState::Incompatible(_))
    ));
}

#[test]
fn events_forwarded_per_subscription() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.events",
        "",
        r#"
sd.on("cue.finished", function(e) sd.log.info("finished " .. e.cue_id) end)
local ok = pcall(sd.on, "document.changed", function() end)
sd.log.info("doc_sub=" .. tostring(ok))
"#,
    );
    let host = env.host(env.config());
    host.load_project(&env.doc(&[json!({"id": "test.events"})]), None);
    assert_eq!(active(&host, "test.events"), PluginState::Active);
    env.core.bus().publish(sd_model::Event::RuntimeChanged(
        sd_model::RuntimeEvent::CueState {
            cue: CueId::from_raw("c42"),
            state: sd_model::CueState::Finished,
        },
    ));
    assert!(wait_until(WAIT, || logs_text(&host, "test.events")
        .contains("finished c42")));
    assert!(logs_text(&host, "test.events").contains("doc_sub=false"));
}

#[test]
fn settings_roundtrip_through_project() {
    let env = Env::new();
    write_script(
        &env.user_dir(),
        "test.settings",
        "",
        r#"
sd.log.info("host=" .. tostring(sd.settings.get("host")))
local ok = sd.settings.set("port", 4455)
sd.log.info("set=" .. tostring(ok))
"#,
    );
    let host = env.host(env.config());
    host.load_project(
        &env.doc(&[json!({"id": "test.settings", "config": {"host": "127.0.0.1"}})]),
        None,
    );
    active(&host, "test.settings");
    let logs = logs_text(&host, "test.settings");
    assert!(
        logs.contains("host=127.0.0.1") && logs.contains("set=true"),
        "{logs}"
    );
    assert_eq!(
        env.core.snapshot().plugin_settings["test.settings"],
        json!({"host": "127.0.0.1", "port": 4455})
    );
}

#[test]
fn hello_lua_example_works() {
    let env = Env::new();
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples");
    let mut cfg = env.config();
    cfg.user_dirs = vec![example];
    let host = env.host(cfg);
    host.load_project(
        &env.doc(&[json!({"id": "org.orpheus.examples.hello-lua"})]),
        None,
    );
    assert_eq!(
        active(&host, "org.orpheus.examples.hello-lua"),
        PluginState::Active
    );
    let r = req("demo.say", json!({"text": "Привет"}));
    host.start(&r).unwrap();
    let n = wait_note(&host, WAIT, |n| n.cue_id() == &r.cue_id).unwrap();
    assert!(matches!(n, CueNotification::Finished { .. }), "{n:?}");
    assert!(logs_text(&host, "org.orpheus.examples.hello-lua").contains("Привет"));
}

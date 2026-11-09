//! End-to-end tests of the `sd-cli` binary (M1: `sd-cli validate`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Output};

fn sd_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sd-cli"))
        .args(args)
        .output()
        .unwrap()
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn new_then_validate_and_info() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().join("Concert");
    let out = sd_cli(&["new", s(&base), "--name", "Big concert"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let root = t.path().join("Concert.sdshow");
    assert!(root.join("show.json").is_file());

    let out = sd_cli(&["validate", s(&root)]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("0 error(s)"));

    let out = sd_cli(&["info", s(&root)]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("Big concert") && text.contains("sequence:"),
        "{text}"
    );

    // Creating over an existing project fails with a hint.
    let out = sd_cli(&["new", s(&root)]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("hint:"));
}

#[test]
fn validate_reports_errors_with_exit_code_1() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("Bad.sdshow");
    assert!(sd_cli(&["new", s(&root)]).status.success());
    let seq_path = root.join("sequences/main.json");
    let mut seq: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&seq_path).unwrap()).unwrap();
    seq["children"] = serde_json::json!([
        {"id": "c1", "kind": "audio", "params": {"asset": "missing"}},
        {"id": "c2", "kind": "unknown.plugin"}
    ]);
    std::fs::write(&seq_path, serde_json::to_vec(&seq).unwrap()).unwrap();

    let out = sd_cli(&["validate", s(&root)]);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("missing asset"), "{text}");
    assert!(text.contains("unknown cue kind"), "{text}");

    let out = sd_cli(&["validate", "--json", s(&root)]);
    let issues: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        issues
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["severity"] == "error")
    );
}

#[test]
fn validate_golden_project_and_missing_project() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/v1/sunday.sdshow");
    let out = sd_cli(&["validate", s(&golden)]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    let out = sd_cli(&["info", "/definitely/not/here.sdshow"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("hint:"));
}

#[test]
fn arc_03_run_headless_and_render_audio() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("H.sdshow");
    let p = p.to_str().unwrap();
    assert_eq!(sd_cli(&["new", p]).status.code(), Some(0));
    // An empty cue list: GO has nothing on standby → error exit, but the runtime started.
    let out = sd_cli(&["run", p, "--no-audio", "--seconds", "1"]);
    assert_ne!(out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("standby"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = sd_cli(&["run", "/definitely/not/here.sdshow"]);
    assert_eq!(out.status.code(), Some(2));
}

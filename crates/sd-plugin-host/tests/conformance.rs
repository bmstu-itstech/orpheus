//! Conformance test suite for Orpheus plugin protocol (§15.6, PLG-24, PLG-14, PLG-31).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use common::*;
use sd_plugin_host::PluginState;
use serde_json::json;

#[test]
fn plg_14_script_hot_reload() {
    let env = Env::new();
    let user = env.user_dir();

    // Write initial script
    write_script(
        &user,
        "org.example.reloadable",
        "",
        r#"
local sd = ...
sd.register_cue_kind({
    id = "reload.cue",
    title = "Initial Version",
    start = function(req)
        return "finished"
    end
})
"#,
    );

    let doc = env.doc(&[json!({
        "id": "org.example.reloadable",
        "enabled": true,
        "version_req": "*"
    })]);

    let host = env.host(env.config());
    host.load_project(&doc, None);

    host.wait_for("org.example.reloadable", Duration::from_secs(2), |s| {
        s.is_active()
    })
    .unwrap();

    // Cue kind registered
    assert!(env.registries.cue_kinds.get("reload.cue").is_some());
    assert_eq!(
        env.registries.cue_kinds.get("reload.cue").unwrap().title,
        "Initial Version"
    );

    // Now update script file on disk
    write_script(
        &user,
        "org.example.reloadable",
        "",
        r#"
local sd = ...
sd.register_cue_kind({
    id = "reload.cue",
    title = "Updated Version",
    start = function(req)
        return "finished"
    end
})
"#,
    );

    // Hot-reload
    let new_state = host.reload_script("org.example.reloadable", &doc).unwrap();
    assert!(new_state.is_active() || matches!(new_state, PluginState::Loading));

    host.wait_for("org.example.reloadable", Duration::from_secs(2), |s| {
        s.is_active()
    })
    .unwrap();

    assert_eq!(
        env.registries.cue_kinds.get("reload.cue").unwrap().title,
        "Updated Version"
    );
}

#[test]
fn plg_31_inter_plugin_dependencies() {
    let env = Env::new();
    let user = env.user_dir();

    // Plugin A (base)
    write_script(&user, "org.example.base", "", "print('base')");

    // Plugin B (depends on A ^1.0)
    let b_dir = user.join("org.example.app");
    std::fs::create_dir_all(&b_dir).unwrap();
    std::fs::write(
        b_dir.join("plugin.toml"),
        manifest(
            "org.example.app",
            "script",
            "entry = \"main.luau\"",
            "",
            "[dependencies]\n\"org.example.base\" = \"^1.0\"\n",
        ),
    )
    .unwrap();
    std::fs::write(b_dir.join("main.luau"), "print('dep plugin loaded')").unwrap();

    let doc_only_b = env.doc(&[json!({
        "id": "org.example.app",
        "enabled": true,
        "version_req": "*"
    })]);

    let host = env.host(env.config());
    host.load_project(&doc_only_b, None);

    let state = host.state("org.example.app").unwrap();
    assert!(
        matches!(state, PluginState::Incompatible(ref msg) if msg.contains("missing required dependency")),
        "Expected missing dependency failure, got {:?}",
        state
    );

    // Now enable A as well
    let doc_both = env.doc(&[
        json!({
            "id": "org.example.base",
            "enabled": true,
            "version_req": "*"
        }),
        json!({
            "id": "org.example.app",
            "enabled": true,
            "version_req": "*"
        }),
    ]);

    host.apply_plugin_ref(&doc_both.project.plugins[0], &doc_both);
    let state_b = host.apply_plugin_ref(&doc_both.project.plugins[1], &doc_both);

    assert!(
        state_b.is_active() || matches!(state_b, PluginState::Loading),
        "Expected active after dependency satisfied, got {:?}",
        state_b
    );
}

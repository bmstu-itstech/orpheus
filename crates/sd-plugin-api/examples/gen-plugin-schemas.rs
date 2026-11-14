//! ARC-16, PLG-24: generate JSON Schemas for the plugin API into `docs/api/` and `sdk/schemas/`.
//! Run: `cargo run -p sd-plugin-api --example gen-plugin-schemas [-- <out_dir>]`.

use std::path::PathBuf;

use sd_plugin_api::capability::Capability;
use sd_plugin_api::manifest::Manifest;
use sd_plugin_api::rpc::{
    CommandSendParams, CueStartParams, CueStartResult, InitializeParams, InitializeResult,
    LogParams, QueryParams, RegisterParams, RpcError,
};
use sd_plugin_api::ui::UiPanel;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("docs/api"));
    std::fs::create_dir_all(&out)?;

    let schemas = [
        ("plugin-manifest", schemars::schema_for!(Manifest)),
        ("plugin-rpc-error", schemars::schema_for!(RpcError)),
        (
            "plugin-initialize-params",
            schemars::schema_for!(InitializeParams),
        ),
        (
            "plugin-initialize-result",
            schemars::schema_for!(InitializeResult),
        ),
        ("plugin-cue-start", schemars::schema_for!(CueStartParams)),
        (
            "plugin-cue-start-result",
            schemars::schema_for!(CueStartResult),
        ),
        ("plugin-register", schemars::schema_for!(RegisterParams)),
        (
            "plugin-command-send",
            schemars::schema_for!(CommandSendParams),
        ),
        ("plugin-query", schemars::schema_for!(QueryParams)),
        ("plugin-log", schemars::schema_for!(LogParams)),
        ("plugin-ui", schemars::schema_for!(UiPanel)),
        ("plugin-capability", schemars::schema_for!(Capability)),
    ];

    for (name, schema) in schemas {
        let path = out.join(format!("{name}.schema.json"));
        let mut text = serde_json::to_string_pretty(&schema)?;
        text.push('\n');
        std::fs::write(&path, text)?;
        println!("wrote {}", path.display());
    }

    Ok(())
}

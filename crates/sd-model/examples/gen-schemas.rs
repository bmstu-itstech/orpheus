//! ARC-16: generate JSON Schemas of the public API into `docs/api/` (single source of truth).
//! Run: `cargo run -p sd-model --example gen-schemas [-- <out_dir>]`.

use std::path::PathBuf;

use sd_model::cue::{Cue, Sequence};
use sd_model::entities::{Buses, Library, Mappings, Outputs, Player, Project, Screen};
use sd_model::timeline::Timeline;
use sd_model::{Command, CommandError, Event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("docs/api"));
    std::fs::create_dir_all(&out)?;
    let schemas = [
        ("command", schemars::schema_for!(Command)),
        ("command-error", schemars::schema_for!(CommandError)),
        ("event", schemars::schema_for!(Event)),
        ("project", schemars::schema_for!(Project)),
        ("library", schemars::schema_for!(Library)),
        ("buses", schemars::schema_for!(Buses)),
        ("player", schemars::schema_for!(Player)),
        ("outputs", schemars::schema_for!(Outputs)),
        ("screen", schemars::schema_for!(Screen)),
        ("sequence", schemars::schema_for!(Sequence)),
        ("cue", schemars::schema_for!(Cue)),
        ("mappings", schemars::schema_for!(Mappings)),
        ("timeline", schemars::schema_for!(Timeline)),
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

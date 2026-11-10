# sd-cli

Command-line tool `sd-cli` for scripting, CI and headless checks. Thin binary: argument parsing
(`clap` derive), `anyhow` at the boundary, all real work in library crates.

## Commands

| Command | Status | Description |
|---|---|---|
| `sd-cli new <path> [--name N]` | done | Creates `<path>.sdshow` with `Document::new_default`. |
| `sd-cli validate <path> [--json]` | done | Loads the project, prints `sd_model::validate` issues (cue kinds from `Registries::with_builtins()`). |
| `sd-cli info <path>` | done | Summary: schema, assets, buses, players, screens, sequences, mappings, plugins. |
| `sd-cli demo <path> [--force]` | done | Ready-to-run demo show (UI-13). |
| `sd-cli run <path> [--seconds N]` | done | Headless show runner (ARC-03): GO in Auto mode. |
| `sd-cli render-audio <path> --out x.wav --seconds N` | done | Offline audio render (§19.1). |
| `sd-cli collect <path> <dest> [--media-root D]…` | done | Collect / Package (DAT-08, S6): self-contained copy with all used media and local plugins; exit 1 if media are missing. |
| `sd-cli relink <path> [--search D]… [--media-root D]… [--save]` | done | Relink missing media (DAT-06): path → hint → name+size → SHA-256; `--save` writes the fixed references. |

Exit codes: `0` ok, `1` validation errors, `2` could not run (bad path/project, not implemented).
Errors print `error: …` and, for storage errors, `hint: …` on stderr.

Adding a subcommand: add a variant to `Cmd` in `src/main.rs` and a `cmd_*` function that calls
library code; add an end-to-end test in `tests/cli.rs`.

## What must NOT be here

* No project-format, validation or playback logic — call `sd-storage`, `sd-model`, `sd-core`,
  `sd-engine`.
* No UI code.

## REP-02

Pure Rust; `cargo build -p sd-cli` produces `target/<profile>/sd-cli`.
Dependency to record in the ADR: `clap 4.6` (derive), MIT OR Apache-2.0.

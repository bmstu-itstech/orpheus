//! # sd-app — composition root (§8.8 rule 5)
//!
//! The only crate that knows every other crate. It wires storage, core, Show Runner, engines,
//! control surfaces and (later) the Qt UI together:
//!
//! * [`runtime::AppRuntime`] — open a project (with crash recovery), start the core thread
//!   with a [`sd_engine::ShowRunner`], journal + autosave, control surfaces; save; shut down.
//! * [`resolver::ProjectResolver`] — DAT-05 media path resolution for the engine.
//! * [`control_out::IoControlOut`] — outgoing OSC/MIDI for `control` cues.
//! * [`diagnostics`] — logging (OBS-01) and local crash reports (OBS-03).
//! * [`null_video::NullVideo`] — stand-in video engine for headless runs.
//! * [`ui_services::AppServices`] — `sd_ui::UiServices` for the Qt UI (import, pages, save…).
//! * [`shell::AppShell`] — `sd_ui::ShellServices`: settings, recent projects, new/open/demo
//!   project, test tone, LibreOffice lookup (first-run wizard, welcome screen, File menu).
//! * [`midi::MidiControl`] — MIDI controllers: settings applied live, value mappings that
//!   read and persist project values.
//! * [`demo`] — the demo project generator.
//! * [`offline`] — offline audio rendering of a show (`sd-cli render-audio`, §19.1).

pub mod control_out;
pub mod demo;
pub mod diagnostics;
pub mod midi;
pub mod null_video;
pub mod offline;
pub mod plugins;
pub mod resolver;
pub mod runtime;
pub mod shell;
pub mod ui_services;
mod yandex_music;

pub use runtime::{AppRuntime, AudioMode, RuntimeOptions};

//! # sd-io-control
//!
//! Control surfaces of Orpheus (§16): OSC, MIDI, HTTP/WebSocket API and hotkey mappings.
//!
//! Every surface only **translates** external input into [`sd_model::Command`]s with the right
//! [`sd_model::CommandSource`] and hands them to a [`CommandSink`] (normally
//! [`sd_core::CoreHandle`]). Edit/Show rules are enforced by the core (CTL-01), never here.
//!
//! Modules are independent: no protocol module depends on another one. Shared pieces are the
//! [`CommandSink`] abstraction, the [`ControlSurface`] trait with its [`SurfaceStatus`], the
//! pure [`mapping`] resolver and a tiny [`ratelimit`] token bucket.
//!
//! See `README.md` for the public API, the OSC address table and the security defaults.

pub mod fader;
pub mod http;
pub mod keyboard;
pub mod mapping;
pub mod midi;
pub mod osc;
pub mod phone;
pub mod ratelimit;
pub mod sink;
pub mod surface;

pub use mapping::{LearnSlot, MappingResolver, Profile, SharedMappings};
pub use sink::{CommandSink, RecordingSink};
pub use surface::{ControlError, ControlSurface, SurfaceManager, SurfaceStatus};

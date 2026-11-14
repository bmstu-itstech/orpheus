//! # sd-engine — Show Runner
//!
//! Executes cues (§14) and drives media through the engine traits from `sd-core`
//! (`AudioEngine`, `VideoEngine`, `DocumentEngine`) — never through concrete crates (§8.8).
//!
//! * [`ShowRunner`] implements [`sd_core::RuntimeHandler`]: GO, standby, continue modes, holds,
//!   run modes, global pause, panic, chase, arming;
//! * [`player::PlayerController`] — AIMP-like playlist/queue logic;
//! * [`preshow`] — pre-show checklist (§14.8);
//! * [`timeline`] — timeline playback on the master clock (TL-03/05/06, TRG-01);
//! * [`testing`] — fake engines with virtual time for integration tests (§19.1).

pub mod chase;
mod exec;
pub mod layers;
pub mod params;
pub mod player;
pub mod preshow;
pub mod quiz_timer;
pub mod runner;
pub mod shuffle;
pub mod testing;
pub mod timeline;
pub mod triggers;
pub mod video_sound;

use std::path::PathBuf;

pub use runner::{EngineSet, ShowRunner};
use sd_model::entities::Asset;

/// Resolves an asset to an absolute file path (DAT-05/06). Implemented by `sd-storage`
/// in the app; `None` = file missing.
pub trait MediaResolver: Send + Sync {
    fn resolve(&self, asset: &Asset) -> Option<PathBuf>;
}

/// Sends outgoing control messages for `control` cues (CTL-12, CTL-21). Implemented by
/// `sd-io-control` in the app.
pub trait ControlOut: Send {
    fn send(&mut self, msg: &params::ControlMessage) -> Result<(), String>;
}

/// A `ControlOut` that drops everything (headless tests, control disabled).
#[derive(Debug, Default)]
pub struct NoControl;

impl ControlOut for NoControl {
    fn send(&mut self, _msg: &params::ControlMessage) -> Result<(), String> {
        Err("control output is disabled".to_owned())
    }
}

/// Resolver treating `path_rel` relative to a base directory, no relinking.
#[derive(Debug, Clone)]
pub struct DirResolver {
    pub base: PathBuf,
}

impl MediaResolver for DirResolver {
    fn resolve(&self, asset: &Asset) -> Option<PathBuf> {
        let p = self.base.join(&asset.media_ref.path_rel);
        p.exists().then_some(p)
    }
}

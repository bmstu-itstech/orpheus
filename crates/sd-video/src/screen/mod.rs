//! Per-screen runtime: layer state, the synchronous renderer and its render thread.

mod layer;
pub mod renderer;
pub mod worker;

pub use renderer::{RenderedFrame, ScreenCmd, ScreenRenderer};

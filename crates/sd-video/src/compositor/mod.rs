//! Compositors execute [`RenderPlan`]s. The CPU reference implementation lives here; a GPU
//! implementation (wgpu, or Qt RHI on the UI side) can replace it by implementing
//! [`Compositor`] for the same plans.

mod cpu;
pub mod pattern;
mod raster;
pub mod scale;

pub use cpu::CpuCompositor;

use sd_core::engines::RgbaImage;

use crate::plan::RenderPlan;
use crate::texture::TextureSet;

pub trait Compositor: Send + std::fmt::Debug {
    /// Draws the plan into a new frame. Quads whose texture is missing from `textures` are
    /// skipped.
    fn compose(&mut self, plan: &RenderPlan, textures: &TextureSet) -> RgbaImage;
    fn name(&self) -> &'static str;
}

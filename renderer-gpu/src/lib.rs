//! GPU renderer backed by `wgpu`: SDF quads for shapes, a glyph atlas for text.

mod gpu;
mod text;

pub use gpu::GpuRenderer;

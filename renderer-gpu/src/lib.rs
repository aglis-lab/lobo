mod batch;
mod gpu;
mod shared;
mod text;

pub use gpu::GpuRenderer;
pub use shared::{SharedGpu, remove_external_texture, set_external_texture, share_gpu};
/// The `wgpu` this backend is built on, for apps sharing its device.
pub use wgpu;

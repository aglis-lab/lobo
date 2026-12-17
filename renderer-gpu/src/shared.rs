//! Sharing the GPU with the app: Lobo draws on the app's device ([`share_gpu`]), so textures
//! the app renders there (a game viewport) show up as `DrawCmd::External` with no copy
//! ([`set_external_texture`]).

use std::collections::HashMap;
use std::sync::Mutex;

/// A device the app made (with the features and limits it needs), for Lobo to draw with.
#[derive(Clone, Debug)]
pub struct SharedGpu {
  pub instance: wgpu::Instance,
  pub adapter: wgpu::Adapter,
  pub device: wgpu::Device,
  pub queue: wgpu::Queue,
}

static SHARED: Mutex<Option<SharedGpu>> = Mutex::new(None);
static EXTERNAL: Mutex<Option<HashMap<u64, wgpu::Texture>>> = Mutex::new(None);

/// Makes windows opened from now on draw on `gpu` instead of a device of their own.
pub fn share_gpu(gpu: SharedGpu) {
  *SHARED.lock().unwrap() = Some(gpu);
}

pub(crate) fn shared_gpu() -> Option<SharedGpu> {
  SHARED.lock().unwrap().clone()
}

/// Shows `texture` wherever `ExternalImage` `id` is drawn (callable from any thread). It must
/// be on the [`share_gpu`] device with `TEXTURE_BINDING` usage, hold sRGB-encoded colors with
/// premultiplied alpha, and have a non-sRGB format (or list it in `view_formats`).
pub fn set_external_texture(id: u64, texture: wgpu::Texture) {
  EXTERNAL.lock().unwrap().get_or_insert_default().insert(id, texture);
}

/// Forgets the texture of `id` (it then draws as nothing).
pub fn remove_external_texture(id: u64) {
  if let Some(map) = EXTERNAL.lock().unwrap().as_mut() {
    map.remove(&id);
  }
}

pub(crate) fn external_texture(id: u64) -> Option<wgpu::Texture> {
  EXTERNAL.lock().unwrap().as_ref()?.get(&id).cloned()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
  use lobo_renderer::{DrawCmd, ExternalImage, ImageFit, Rect, Renderer};

  use super::*;
  use crate::GpuRenderer;

  #[test]
  fn an_external_texture_on_the_shared_device_is_drawn_without_a_copy() {
    let instance = wgpu::Instance::default();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
      eprintln!("skipping: no GPU adapter");
      return;
    };
    let desc = wgpu::DeviceDescriptor {
      required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
      ..Default::default()
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&desc)).unwrap();
    share_gpu(SharedGpu { instance, adapter, device: device.clone(), queue: queue.clone() });
    let mut r = GpuRenderer::headless(8.0, 8.0, 1.0).unwrap();

    let size = wgpu::Extent3d { width: 2, height: 2, depth_or_array_layers: 1 };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
      label: Some("app viewport"),
      size,
      mip_level_count: 1,
      sample_count: 1,
      dimension: wgpu::TextureDimension::D2,
      format: wgpu::TextureFormat::Rgba8UnormSrgb,
      usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
      view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
      texture_binding_view_dimension: None,
    });
    let green = [0u8, 200, 0, 255].repeat(4);
    let layout = wgpu::TexelCopyBufferLayout { bytes_per_row: Some(8), ..Default::default() };
    queue.write_texture(tex.as_image_copy(), &green, layout, size);

    let image = ExternalImage::new(2, 2);
    set_external_texture(image.id, tex);
    let cmd = DrawCmd::External { image, rect: Rect::new(0.0, 0.0, 8.0, 8.0), fit: ImageFit::Fill };
    r.draw_batch(
      Rect::new(0.0, 0.0, 8.0, 8.0),
      &[DrawCmd::Clear(lobo_renderer::Color::BLACK), cmd.clone()],
    );
    assert_eq!(&r.read_rgba8()[..4], &[0, 200, 0, 255], "sRGB bytes drawn as they are");

    remove_external_texture(image.id);
    r.draw_batch(
      Rect::new(0.0, 0.0, 8.0, 8.0),
      &[DrawCmd::Clear(lobo_renderer::Color::BLACK), cmd],
    );
    assert_eq!(&r.read_rgba8()[..4], &[0, 0, 0, 255], "no texture: nothing drawn");
  }
}

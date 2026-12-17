use std::cell::RefCell;
use std::collections::HashMap;
use std::error::Error;

use lobo_renderer::{
  Border, Color, DrawCmd, ExternalImage, IMAGE_CACHE_BUDGET_BYTES, ImageCache, ImageData, ImageFit,
  Offset, Rect, Renderer, Size, TextPaint,
};
use wgpu::CurrentSurfaceTexture;

use crate::batch::{Batch, DrawSegment, NO_UV, Vertex, corners, premul, push_quad};
use crate::text::TextEngine;

/// Canvas texels are the trait's sRGB-encoded colours, premultiplied, stored as is.
const CANVAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// `wgpu` renderer drawing into a persistent canvas texture.
///
/// The canvas keeps its pixels between frames; [`Renderer::draw_batch`] redraws only the
/// damaged rect. [`GpuRenderer::present`] copies the canvas to the window surface.
pub struct GpuRenderer {
  gpu: Gpu,
  window: Option<Window>,
  canvas: wgpu::Texture,
  canvas_bind: wgpu::BindGroup,
  size_uniform: wgpu::Buffer,
  atlas: wgpu::Texture,
  color_atlas: wgpu::Texture,
  shape_bind: wgpu::BindGroup,
  images: ImageCache<(wgpu::Texture, wgpu::BindGroup)>,
  /// Bind groups of the app textures drawn so far, by `ExternalImage` id.
  external: HashMap<u64, (wgpu::Texture, wgpu::BindGroup)>,
  vertices: wgpu::Buffer,
  text: RefCell<TextEngine>,
  pending: Batch,
  width: u32,
  height: u32,
  logical_width: f32,
  logical_height: f32,
  scale: f32,
}

impl GpuRenderer {
  /// Synchronously creates a renderer presenting to `target` (native platforms), on the
  /// [`share_gpu`](crate::share_gpu) device if there is one.
  #[cfg(not(target_arch = "wasm32"))]
  pub fn for_window(
    target: impl Into<wgpu::SurfaceTarget<'static>>,
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, Box<dyn Error>> {
    pollster::block_on(Self::for_window_async(target, logical_width, logical_height, scale))
  }

  /// Asynchronously creates a renderer presenting to `target` (works on WebGPU, WebGL2, and native).
  pub async fn for_window_async(
    target: impl Into<wgpu::SurfaceTarget<'static>>,
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, Box<dyn Error>> {
    let shared = crate::shared::shared_gpu();
    let instance = shared.as_ref().map_or_else(wgpu::Instance::default, |s| s.instance.clone());
    let surface = instance.create_surface(target)?;
    let (adapter, gpu) = match shared {
      Some(s) => (s.adapter, Gpu::with_device(s.device, s.queue)),
      None => {
        let adapter = instance
          .request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
          })
          .await?;
        let gpu = Gpu::new_async(&adapter).await?;
        (adapter, gpu)
      }
    };
    let mut r = GpuRenderer::new(gpu, logical_width, logical_height, scale);
    r.window = Some(Window::new(&r.gpu, &adapter, surface, r.width, r.height)?);
    Ok(r)
  }

  /// Synchronously creates an offscreen renderer (tests, PNG export on native), on the
  /// [`share_gpu`](crate::share_gpu) device if there is one.
  #[cfg(not(target_arch = "wasm32"))]
  pub fn headless(
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, Box<dyn Error>> {
    pollster::block_on(Self::headless_async(logical_width, logical_height, scale))
  }

  /// Asynchronously creates an offscreen renderer.
  pub async fn headless_async(
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, Box<dyn Error>> {
    let gpu = match crate::shared::shared_gpu() {
      Some(s) => Gpu::with_device(s.device, s.queue),
      None => {
        let instance = wgpu::Instance::default();
        Gpu::new_async(&instance.request_adapter(&Default::default()).await?).await?
      }
    };
    Ok(GpuRenderer::new(gpu, logical_width, logical_height, scale))
  }

  /// Creates an offscreen renderer on the same device and scale, for an overlay that
  /// [`GpuRenderer::present`] composites over the canvas (e.g. the perf HUD).
  pub fn overlay(&self, logical_width: f32, logical_height: f32) -> GpuRenderer {
    GpuRenderer::new(self.gpu.clone(), logical_width, logical_height, self.scale)
  }

  fn new(gpu: Gpu, logical_width: f32, logical_height: f32, scale: f32) -> Self {
    let scale = scale.max(0.25);
    let max = gpu.device.limits().max_texture_dimension_2d;
    let (width, height) = physical_size(logical_width, logical_height, scale, max);
    let (canvas, canvas_bind) = gpu.canvas(width, height);
    let device = &gpu.device;
    let size_uniform = device.create_buffer(&wgpu::BufferDescriptor {
      label: Some("lobo canvas size"),
      size: 16,
      usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
      mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&size_uniform, 0, bytemuck::cast_slice(&size_data(width, height)));
    let atlas = device.create_texture(&wgpu::TextureDescriptor {
      label: Some("lobo glyph atlas"),
      size: wgpu::Extent3d {
        width: TextEngine::ATLAS_SIZE,
        height: TextEngine::ATLAS_SIZE,
        depth_or_array_layers: 1,
      },
      mip_level_count: 1,
      sample_count: 1,
      dimension: wgpu::TextureDimension::D2,
      format: wgpu::TextureFormat::R8Unorm,
      usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
      view_formats: &[],
      texture_binding_view_dimension: None,
    });
    let color_atlas = device.create_texture(&wgpu::TextureDescriptor {
      label: Some("lobo color glyph atlas"),
      size: wgpu::Extent3d {
        width: TextEngine::COLOR_ATLAS_SIZE,
        height: TextEngine::COLOR_ATLAS_SIZE,
        depth_or_array_layers: 1,
      },
      mip_level_count: 1,
      sample_count: 1,
      dimension: wgpu::TextureDimension::D2,
      format: CANVAS_FORMAT,
      usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
      view_formats: &[],
      texture_binding_view_dimension: None,
    });
    let shape_bind = gpu.shape_bind_group(&atlas, &color_atlas, &size_uniform);
    let vertices = vertex_buffer(device, 1024 * size_of::<Vertex>() as u64);
    let logical = Size::new(logical_width, logical_height);
    GpuRenderer {
      window: None,
      canvas,
      canvas_bind,
      size_uniform,
      atlas,
      color_atlas,
      shape_bind,
      images: ImageCache::new(IMAGE_CACHE_BUDGET_BYTES),
      external: HashMap::new(),
      vertices,
      text: RefCell::new(TextEngine::new()),
      pending: Batch::new(scale, logical),
      width,
      height,
      logical_width,
      logical_height,
      scale,
      gpu,
    }
  }

  /// Resizes the canvas (and surface) for logical dimensions and HiDPI `scale`.
  /// Returns `true` if anything changed, which clears the canvas.
  pub fn resize_with_scale(&mut self, logical_width: f32, logical_height: f32, scale: f32) -> bool {
    let scale = scale.max(0.25);
    let max = self.gpu.device.limits().max_texture_dimension_2d;
    let (width, height) = physical_size(logical_width, logical_height, scale, max);
    if width == self.width
      && height == self.height
      && (logical_width - self.logical_width).abs() < f32::EPSILON
      && (logical_height - self.logical_height).abs() < f32::EPSILON
      && (scale - self.scale).abs() < f32::EPSILON
    {
      return false;
    }
    self.width = width;
    self.height = height;
    self.logical_width = logical_width;
    self.logical_height = logical_height;
    self.scale = scale;
    (self.canvas, self.canvas_bind) = self.gpu.canvas(width, height);
    self.gpu.queue.write_buffer(
      &self.size_uniform,
      0,
      bytemuck::cast_slice(&size_data(width, height)),
    );
    self.pending = Batch::new(scale, self.size());
    if let Some(window) = &mut self.window {
      window.config.width = width;
      window.config.height = height;
      window.surface.configure(&self.gpu.device, &window.config);
    }
    true
  }

  /// Canvas width in physical pixels.
  pub fn width(&self) -> u32 {
    self.width
  }

  /// Canvas height in physical pixels.
  pub fn height(&self) -> u32 {
    self.height
  }

  pub fn scale(&self) -> f32 {
    self.scale
  }

  /// Registers a custom font (TTF/OTF/TTC) with the text engine.
  pub fn register_font(&mut self, data: Vec<u8>) {
    self.text.get_mut().register_font(data);
  }

  /// Copies the canvas, then each overlay's canvas at its logical offset, to the window and
  /// presents it. Returns `false` when the window took no frame; always `true` headless.
  pub fn present(&mut self, overlays: &[(&GpuRenderer, Offset)]) -> bool {
    self.flush();
    let Some(window) = &self.window else {
      return true;
    };
    let (frame, suboptimal) = match window.surface.get_current_texture() {
      CurrentSurfaceTexture::Success(frame) => (frame, false),
      CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
      CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
        window.surface.configure(&self.gpu.device, &window.config);
        return false;
      }
      _ => return false,
    };
    let view = frame.texture.create_view(&Default::default());
    self.composite(&view, &window.blit, overlays);
    self.gpu.queue.present(frame);
    if suboptimal {
      window.surface.configure(&self.gpu.device, &window.config);
    }
    true
  }

  fn composite(
    &self,
    target: &wgpu::TextureView,
    blit: &Blit,
    overlays: &[(&GpuRenderer, Offset)],
  ) {
    let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
    {
      let mut pass = begin_pass(&mut encoder, target, wgpu::LoadOp::Clear(wgpu::Color::BLACK));
      pass.set_pipeline(&blit.copy);
      pass.set_bind_group(0, &self.canvas_bind, &[]);
      pass.set_viewport(0.0, 0.0, self.width as f32, self.height as f32, 0.0, 1.0);
      pass.draw(0..3, 0..1);
      pass.set_pipeline(&blit.over);
      for (overlay, offset) in overlays {
        let (x, y) = ((offset.x * self.scale).round(), (offset.y * self.scale).round());
        pass.set_bind_group(0, &overlay.canvas_bind, &[]);
        pass.set_viewport(x, y, overlay.width as f32, overlay.height as f32, 0.0, 1.0);
        pass.draw(0..3, 0..1);
      }
    }
    self.gpu.queue.submit([encoder.finish()]);
  }

  /// The canvas as premultiplied RGBA8, row-major, `width() * height() * 4` bytes.
  #[cfg(not(target_arch = "wasm32"))]
  pub fn read_rgba8(&mut self) -> Vec<u8> {
    self.flush();
    self.gpu.read(&self.canvas)
  }

  fn flush(&mut self) {
    if self.pending.clear.is_none() && self.pending.verts.is_empty() {
      return;
    }
    let clips = std::mem::take(&mut self.pending.clips);
    let opacities = std::mem::take(&mut self.pending.opacities);
    let fresh = Batch { clips, opacities, ..Batch::new(self.scale, self.size()) };
    let batch = std::mem::replace(&mut self.pending, fresh);
    self.render(&batch, None);
  }

  fn ensure_image_cached(&mut self, image: &ImageData) {
    let (gpu, color_atlas, size_uniform) = (&self.gpu, &self.color_atlas, &self.size_uniform);
    self.images.get_or_insert(image, |image| {
      let tex = upload_image(gpu, image);
      let bind = gpu.shape_bind_group(&tex, color_atlas, size_uniform);
      Some((tex, bind))
    });
  }

  /// Makes (or keeps) the bind group of app texture `id`, as `set_external_texture` left it.
  fn bind_external(&mut self, id: u64) {
    let Some(tex) = crate::shared::external_texture(id) else {
      self.external.remove(&id);
      return;
    };
    if self.external.get(&id).is_some_and(|(t, _)| *t == tex) {
      return;
    }
    let view = tex.create_view(&wgpu::TextureViewDescriptor {
      format: Some(tex.format().remove_srgb_suffix()),
      ..Default::default()
    });
    let bind = self.gpu.shape_bind_group_view(&view, &self.color_atlas, &self.size_uniform);
    self.external.insert(id, (tex, bind));
  }

  fn render(&mut self, batch: &Batch, damage: Option<[u32; 4]>) {
    // Upload any referenced images before creating the render pass.
    for seg in &batch.segments {
      match seg {
        DrawSegment::Image { image, .. } => self.ensure_image_cached(image),
        DrawSegment::External { id, .. } => self.bind_external(*id),
        DrawSegment::Shapes(_) => {}
      }
    }
    let gpu = &self.gpu;
    if batch.text {
      let te = self.text.get_mut();
      te.upload(&gpu.queue, &self.atlas);
      te.upload_color(&gpu.queue, &self.color_atlas);
    }
    let erase = if damage.is_some() { 6 } else { 0 };
    let count = erase + batch.verts.len();
    let bytes = (count * size_of::<Vertex>()) as u64;
    if bytes > self.vertices.size() {
      self.vertices = vertex_buffer(&gpu.device, bytes.next_power_of_two());
    }
    if erase > 0 {
      let mut quad = Vec::with_capacity(6);
      let canvas = [0.0, 0.0, self.width as f32, self.height as f32];
      push_quad(&mut quad, Vertex::default(), corners(canvas), NO_UV);
      gpu.queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&quad));
    }
    if !batch.verts.is_empty() {
      let offset = (erase * size_of::<Vertex>()) as u64;
      gpu.queue.write_buffer(&self.vertices, offset, bytemuck::cast_slice(&batch.verts));
    }
    let view = self.canvas.create_view(&Default::default());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
      let load = match batch.clear {
        Some(color) => {
          let [r, g, b, a] = premul(color).map(f64::from);
          wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a })
        }
        None => wgpu::LoadOp::Load,
      };
      let mut pass = begin_pass(&mut encoder, &view, load);
      pass.set_bind_group(0, &self.shape_bind, &[]);
      pass.set_vertex_buffer(0, self.vertices.slice(..));
      if let Some([x, y, w, h]) = damage {
        pass.set_scissor_rect(x, y, w, h);
        pass.set_pipeline(&gpu.replace);
        pass.draw(0..6, 0..1);
      }
      if !batch.verts.is_empty() {
        pass.set_pipeline(&gpu.blend);
        let base = erase as u32;
        for seg in &batch.segments {
          match seg {
            DrawSegment::Shapes(range) => {
              pass.set_bind_group(0, &self.shape_bind, &[]);
              pass.draw(base + range.start..base + range.end, 0..1);
            }
            DrawSegment::Image { image, range } => {
              if let Some((_, bind)) = self.images.get(image.id) {
                pass.set_bind_group(0, bind, &[]);
                pass.draw(base + range.start..base + range.end, 0..1);
              }
            }
            DrawSegment::External { id, range } => {
              if let Some((_, bind)) = self.external.get(id) {
                pass.set_bind_group(0, bind, &[]);
                pass.draw(base + range.start..base + range.end, 0..1);
              }
            }
          }
        }
      }
    }
    gpu.queue.submit([encoder.finish()]);
  }

  fn queue_cmd(&mut self, cmd: DrawCmd) {
    self.pending.push(&cmd, self.text.get_mut());
  }
}

impl Renderer for GpuRenderer {
  fn size(&self) -> Size {
    Size::new(self.logical_width, self.logical_height)
  }

  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    self.text.borrow_mut().measure_text(text, paint, self.scale)
  }

  fn clear(&mut self, color: Color) {
    self.pending.verts.clear();
    self.pending.segments.clear();
    self.pending.clear = Some(color);
  }

  fn fill_rect(&mut self, rect: Rect, color: Color, radius: f32) {
    self.queue_cmd(DrawCmd::FillRect { rect, color, radius });
  }

  fn stroke_rect(&mut self, rect: Rect, border: Border, radius: f32) {
    self.queue_cmd(DrawCmd::StrokeRect { rect, border, radius });
  }

  fn draw_line(&mut self, from: Offset, to: Offset, color: Color, width: f32) {
    self.queue_cmd(DrawCmd::Line { from, to, color, width });
  }

  fn fill_circle(&mut self, center: Offset, radius: f32, color: Color) {
    self.queue_cmd(DrawCmd::FillCircle { center, radius, color });
  }

  fn stroke_circle(&mut self, center: Offset, radius: f32, border: Border) {
    self.queue_cmd(DrawCmd::StrokeCircle { center, radius, border });
  }

  fn fill_polygon(&mut self, points: &[Offset], color: Color) {
    self.queue_cmd(DrawCmd::Polygon { points: points.into(), color });
  }

  fn fill_path(&mut self, d: &str, origin: Offset, scale: f32, color: Color) {
    self.queue_cmd(DrawCmd::FillPath { d: d.into(), origin, scale, color });
  }

  fn stroke_path(&mut self, d: &str, origin: Offset, scale: f32, border: Border) {
    self.queue_cmd(DrawCmd::StrokePath { d: d.into(), origin, scale, border });
  }

  fn draw_text(&mut self, origin: Offset, text: &str, paint: &TextPaint) {
    self.queue_cmd(DrawCmd::Text { origin, text: text.into(), paint: paint.clone() });
  }

  fn draw_image(&mut self, image: &ImageData, rect: Rect, fit: ImageFit) {
    self.queue_cmd(DrawCmd::Image { image: image.clone(), rect, fit });
  }

  fn draw_external(&mut self, image: &ExternalImage, rect: Rect, fit: ImageFit) {
    self.queue_cmd(DrawCmd::External { image: *image, rect, fit });
  }

  fn push_clip(&mut self, rect: Rect) {
    self.queue_cmd(DrawCmd::PushClip(rect));
  }

  fn push_clip_rrect(&mut self, rect: Rect, radius: f32) {
    self.queue_cmd(DrawCmd::PushClipRRect { rect, radius });
  }

  fn pop_clip(&mut self) {
    self.queue_cmd(DrawCmd::PopClip);
  }

  fn push_opacity(&mut self, opacity: f32) {
    self.queue_cmd(DrawCmd::PushOpacity(opacity));
  }

  fn pop_opacity(&mut self) {
    self.queue_cmd(DrawCmd::PopOpacity);
  }

  fn draw_batch(&mut self, damage: Rect, cmds: &[DrawCmd]) {
    self.flush();
    let s = self.scale;
    let (w, h) = (self.width as f32, self.height as f32);
    let x0 = (damage.x * s).floor().clamp(0.0, w) as u32;
    let y0 = (damage.y * s).floor().clamp(0.0, h) as u32;
    let x1 = (damage.right() * s).ceil().clamp(0.0, w) as u32;
    let y1 = (damage.bottom() * s).ceil().clamp(0.0, h) as u32;
    if x1 <= x0 || y1 <= y0 {
      return;
    }
    let mut batch = Batch::new(s, self.size());
    for cmd in cmds {
      batch.push(cmd, self.text.get_mut());
    }
    self.render(&batch, Some([x0, y0, x1 - x0, y1 - y0]));
  }
}

#[derive(Clone)]
struct Gpu {
  device: wgpu::Device,
  queue: wgpu::Queue,
  shader: wgpu::ShaderModule,
  shape_layout: wgpu::BindGroupLayout,
  blit_layout: wgpu::BindGroupLayout,
  sampler: wgpu::Sampler,
  linear_sampler: wgpu::Sampler,
  blend: wgpu::RenderPipeline,
  replace: wgpu::RenderPipeline,
}

impl Gpu {
  async fn new_async(adapter: &wgpu::Adapter) -> Result<Self, Box<dyn Error>> {
    #[cfg(target_arch = "wasm32")]
    let base_limits = wgpu::Limits::downlevel_webgl2_defaults();
    #[cfg(not(target_arch = "wasm32"))]
    let base_limits = wgpu::Limits::downlevel_defaults();

    let (device, queue) = adapter
      .request_device(&wgpu::DeviceDescriptor {
        label: Some("lobo"),
        required_limits: base_limits.using_resolution(adapter.limits()),
        ..Default::default()
      })
      .await?;
    Ok(Gpu::with_device(device, queue))
  }

  /// Lobo's pipelines on a device made elsewhere (by `new_async`, or the app's).
  fn with_device(device: wgpu::Device, queue: wgpu::Queue) -> Self {
    let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
    let texture_entry = |binding| wgpu::BindGroupLayoutEntry {
      binding,
      visibility: wgpu::ShaderStages::FRAGMENT,
      ty: wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
      },
      count: None,
    };
    let sampler_entry = |binding| wgpu::BindGroupLayoutEntry {
      binding,
      visibility: wgpu::ShaderStages::FRAGMENT,
      ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
      count: None,
    };
    let size_entry = wgpu::BindGroupLayoutEntry {
      binding: 2,
      visibility: wgpu::ShaderStages::VERTEX,
      ty: wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
      },
      count: None,
    };
    let shape_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("lobo shapes"),
      entries: &[
        texture_entry(0),
        sampler_entry(1),
        size_entry,
        texture_entry(3),
        sampler_entry(4),
      ],
    });
    let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("lobo blit"),
      entries: &[texture_entry(0), sampler_entry(1)],
    });
    let sampler = device.create_sampler(&Default::default());
    let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
      label: Some("lobo linear"),
      mag_filter: wgpu::FilterMode::Linear,
      min_filter: wgpu::FilterMode::Linear,
      ..Default::default()
    });
    let shape = |blend| {
      let target =
        wgpu::ColorTargetState { format: CANVAS_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL };
      pipeline(&device, &shader, &shape_layout, "shape", &[Some(Vertex::LAYOUT)], target, &[])
    };
    let blend = shape(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
    let replace = shape(None);
    Gpu {
      device,
      queue,
      shader,
      shape_layout,
      blit_layout,
      sampler,
      linear_sampler,
      blend,
      replace,
    }
  }

  fn shape_bind_group(
    &self,
    primary_tex: &wgpu::Texture,
    color_atlas: &wgpu::Texture,
    size_uniform: &wgpu::Buffer,
  ) -> wgpu::BindGroup {
    let view = primary_tex.create_view(&Default::default());
    self.shape_bind_group_view(&view, color_atlas, size_uniform)
  }

  fn shape_bind_group_view(
    &self,
    primary: &wgpu::TextureView,
    color_atlas: &wgpu::Texture,
    size_uniform: &wgpu::Buffer,
  ) -> wgpu::BindGroup {
    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
      label: Some("lobo shapes"),
      layout: &self.shape_layout,
      entries: &[
        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(primary) },
        wgpu::BindGroupEntry {
          binding: 1,
          resource: wgpu::BindingResource::Sampler(&self.sampler),
        },
        wgpu::BindGroupEntry { binding: 2, resource: size_uniform.as_entire_binding() },
        wgpu::BindGroupEntry {
          binding: 3,
          resource: wgpu::BindingResource::TextureView(
            &color_atlas.create_view(&Default::default()),
          ),
        },
        wgpu::BindGroupEntry {
          binding: 4,
          resource: wgpu::BindingResource::Sampler(&self.linear_sampler),
        },
      ],
    })
  }

  fn canvas(&self, width: u32, height: u32) -> (wgpu::Texture, wgpu::BindGroup) {
    let texture = self.device.create_texture(&wgpu::TextureDescriptor {
      label: Some("lobo canvas"),
      size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
      mip_level_count: 1,
      sample_count: 1,
      dimension: wgpu::TextureDimension::D2,
      format: CANVAS_FORMAT,
      usage: wgpu::TextureUsages::RENDER_ATTACHMENT
        | wgpu::TextureUsages::TEXTURE_BINDING
        | wgpu::TextureUsages::COPY_SRC,
      view_formats: &[],
      texture_binding_view_dimension: None,
    });
    let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
      label: Some("lobo canvas"),
      layout: &self.blit_layout,
      entries: &[
        wgpu::BindGroupEntry {
          binding: 0,
          resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
        },
        wgpu::BindGroupEntry {
          binding: 1,
          resource: wgpu::BindingResource::Sampler(&self.sampler),
        },
      ],
    });
    (texture, bind)
  }

  #[cfg(not(target_arch = "wasm32"))]
  fn read(&self, texture: &wgpu::Texture) -> Vec<u8> {
    let (width, height) = (texture.width(), texture.height());
    let row = width * 4;
    let padded =
      row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
      label: Some("lobo readback"),
      size: u64::from(padded * height),
      usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
      mapped_at_creation: false,
    });
    let mut encoder = self.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
      texture.as_image_copy(),
      wgpu::TexelCopyBufferInfo {
        buffer: &buffer,
        layout: wgpu::TexelCopyBufferLayout {
          offset: 0,
          bytes_per_row: Some(padded),
          rows_per_image: None,
        },
      },
      texture.size(),
    );
    self.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |_| {});
    self.device.poll(wgpu::PollType::wait_indefinitely()).expect("texture readback");
    let data = buffer.get_mapped_range(..).expect("texture readback mapped");
    let mut out = Vec::with_capacity((row * height) as usize);
    for line in data.chunks(padded as usize) {
      out.extend_from_slice(&line[..row as usize]);
    }
    out
  }
}

struct Window {
  surface: wgpu::Surface<'static>,
  config: wgpu::SurfaceConfiguration,
  blit: Blit,
}

impl Window {
  fn new(
    gpu: &Gpu,
    adapter: &wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    width: u32,
    height: u32,
  ) -> Result<Self, Box<dyn Error>> {
    let caps = surface.get_capabilities(adapter);
    let mut config =
      surface.get_default_config(adapter, width, height).ok_or("surface not supported")?;
    let plain = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm];
    if let Some(format) = caps.formats.iter().find(|f| plain.contains(f)) {
      config.format = *format;
    }
    if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
      config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
    }
    config.present_mode = wgpu::PresentMode::AutoVsync;
    surface.configure(&gpu.device, &config);
    let blit = Blit::new(gpu, config.format);
    Ok(Window { surface, config, blit })
  }
}

struct Blit {
  copy: wgpu::RenderPipeline,
  over: wgpu::RenderPipeline,
}

impl Blit {
  fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
    let constants =
      [("SRGB_TARGET", if format.remove_srgb_suffix() != format { 1.0 } else { 0.0 })];
    let blit = |blend| {
      let target = wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL };
      pipeline(&gpu.device, &gpu.shader, &gpu.blit_layout, "blit", &[], target, &constants)
    };
    Blit { copy: blit(None), over: blit(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)) }
  }
}

fn pipeline(
  device: &wgpu::Device,
  shader: &wgpu::ShaderModule,
  layout: &wgpu::BindGroupLayout,
  entry: &str,
  buffers: &[Option<wgpu::VertexBufferLayout>],
  target: wgpu::ColorTargetState,
  constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
  let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
    label: None,
    bind_group_layouts: &[Some(layout)],
    immediate_size: 0,
  });
  device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
    label: Some(entry),
    layout: Some(&layout),
    vertex: wgpu::VertexState {
      module: shader,
      entry_point: Some(&format!("vs_{entry}")),
      compilation_options: Default::default(),
      buffers,
    },
    fragment: Some(wgpu::FragmentState {
      module: shader,
      entry_point: Some(&format!("fs_{entry}")),
      compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
      targets: &[Some(target)],
    }),
    primitive: Default::default(),
    depth_stencil: None,
    multisample: Default::default(),
    multiview_mask: None,
    cache: None,
  })
}

fn begin_pass<'a>(
  encoder: &'a mut wgpu::CommandEncoder,
  view: &wgpu::TextureView,
  load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
  encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
    label: Some("lobo"),
    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
      view,
      depth_slice: None,
      resolve_target: None,
      ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
    })],
    ..Default::default()
  })
}

fn vertex_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
  device.create_buffer(&wgpu::BufferDescriptor {
    label: Some("lobo vertices"),
    size,
    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
    mapped_at_creation: false,
  })
}

fn size_data(width: u32, height: u32) -> [f32; 4] {
  [width as f32, height as f32, 0.0, 0.0]
}

fn physical_size(logical_width: f32, logical_height: f32, scale: f32, max: u32) -> (u32, u32) {
  let w = (logical_width * scale).round().clamp(1.0, max as f32) as u32;
  let h = (logical_height * scale).round().clamp(1.0, max as f32) as u32;
  (w, h)
}

/// A texture holding `image`, premultiplied.
fn upload_image(gpu: &Gpu, image: &ImageData) -> wgpu::Texture {
  let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
    label: Some("lobo image"),
    size: wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
    mip_level_count: 1,
    sample_count: 1,
    dimension: wgpu::TextureDimension::D2,
    format: CANVAS_FORMAT,
    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    view_formats: &[],
    texture_binding_view_dimension: None,
  });
  let mut premul_bytes = Vec::with_capacity(image.rgba.len());
  for &[r, g, b, a] in image.rgba.as_chunks::<4>().0 {
    if a == 255 {
      premul_bytes.extend_from_slice(&[r, g, b, 255]);
    } else if a == 0 {
      premul_bytes.extend_from_slice(&[0, 0, 0, 0]);
    } else {
      let af = u16::from(a);
      premul_bytes.extend_from_slice(&[
        ((u16::from(r) * af + 127) / 255) as u8,
        ((u16::from(g) * af + 127) / 255) as u8,
        ((u16::from(b) * af + 127) / 255) as u8,
        a,
      ]);
    }
  }
  gpu.queue.write_texture(
    wgpu::TexelCopyTextureInfo {
      texture: &tex,
      mip_level: 0,
      origin: wgpu::Origin3d::ZERO,
      aspect: wgpu::TextureAspect::All,
    },
    &premul_bytes,
    wgpu::TexelCopyBufferLayout {
      offset: 0,
      bytes_per_row: Some(image.width * 4),
      rows_per_image: None,
    },
    wgpu::Extent3d { width: image.width, height: image.height, depth_or_array_layers: 1 },
  );
  tex
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
  use super::*;

  fn composited(format: wgpu::TextureFormat) -> Option<Vec<u8>> {
    let mut r = GpuRenderer::headless(8.0, 4.0, 1.0).ok()?;
    r.clear(Color::RED);
    let mut overlay = r.overlay(2.0, 2.0);
    overlay.clear(Color::rgba(255, 255, 255, 128));
    r.flush();
    overlay.flush();
    let target = r.gpu.device.create_texture(&wgpu::TextureDescriptor {
      label: None,
      size: wgpu::Extent3d { width: 8, height: 4, depth_or_array_layers: 1 },
      mip_level_count: 1,
      sample_count: 1,
      dimension: wgpu::TextureDimension::D2,
      format,
      usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
      view_formats: &[],
      texture_binding_view_dimension: None,
    });
    let blit = Blit::new(&r.gpu, format);
    r.composite(
      &target.create_view(&Default::default()),
      &blit,
      &[(&overlay, Offset::new(4.0, 2.0))],
    );
    Some(r.gpu.read(&target))
  }

  #[test]
  fn composite_copies_canvas_and_blends_overlays_at_their_offset() {
    let Some(plain) = composited(wgpu::TextureFormat::Rgba8Unorm) else { return };
    let px = |data: &[u8], x: usize, y: usize| data[(y * 8 + x) * 4..][..4].to_vec();
    let red = vec![0xF4, 0x43, 0x36, 255];
    assert_eq!(px(&plain, 0, 0), red);
    assert_eq!(px(&plain, 3, 2), red);
    assert_eq!(px(&plain, 4, 2), [250, 161, 155, 255]);
    assert_eq!(px(&plain, 5, 3), [250, 161, 155, 255]);
    assert_eq!(px(&plain, 6, 2), red);

    let srgb = composited(wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
    for (a, b) in px(&srgb, 0, 0).iter().zip(&red) {
      assert!(a.abs_diff(*b) <= 1, "{:?}", px(&srgb, 0, 0));
    }
  }
}

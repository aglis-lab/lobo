use std::cell::RefCell;
use std::error::Error;

use renderer::{Border, Color, DrawCmd, Offset, Rect, Renderer, Size, TextPaint};
use wgpu::CurrentSurfaceTexture;

use crate::text::{GlyphQuad, TextEngine};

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
  /// The canvas as a blit source for `present`.
  canvas_bind: wgpu::BindGroup,
  /// Physical canvas size, for the vertex shader.
  size_uniform: wgpu::Buffer,
  atlas: wgpu::Texture,
  /// Atlas, sampler and canvas size, for the shape pipelines.
  shape_bind: wgpu::BindGroup,
  vertices: wgpu::Buffer,
  text: RefCell<TextEngine>,
  /// Immediate-mode draws, rendered at the next flush.
  pending: Batch,
  width: u32,
  height: u32,
  logical_width: f32,
  logical_height: f32,
  scale: f32,
}

impl GpuRenderer {
  /// Creates a renderer that presents to a window `target` (e.g. `Arc<winit::window::Window>`),
  /// sized in logical pixels at HiDPI `scale`.
  pub fn for_window(
    target: impl Into<wgpu::SurfaceTarget<'static>>,
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, Box<dyn Error>> {
    let instance = wgpu::Instance::default();
    let surface = instance.create_surface(target)?;
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
      compatible_surface: Some(&surface),
      ..Default::default()
    }))?;
    let mut r = GpuRenderer::new(Gpu::new(&adapter)?, logical_width, logical_height, scale);
    r.window = Some(Window::new(&r.gpu, &adapter, surface, r.width, r.height)?);
    Ok(r)
  }

  /// Creates an offscreen renderer (tests, PNG export); read it back with
  /// [`GpuRenderer::read_rgba8`].
  pub fn headless(
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, Box<dyn Error>> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    Ok(GpuRenderer::new(Gpu::new(&adapter)?, logical_width, logical_height, scale))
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
    });
    let shape_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
      label: Some("lobo shapes"),
      layout: &gpu.shape_layout,
      entries: &[
        wgpu::BindGroupEntry {
          binding: 0,
          resource: wgpu::BindingResource::TextureView(&atlas.create_view(&Default::default())),
        },
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&gpu.sampler) },
        wgpu::BindGroupEntry { binding: 2, resource: size_uniform.as_entire_binding() },
      ],
    });
    let vertices = vertex_buffer(device, 1024 * size_of::<Vertex>() as u64);
    let logical = Size::new(logical_width, logical_height);
    GpuRenderer {
      window: None,
      canvas,
      canvas_bind,
      size_uniform,
      atlas,
      shape_bind,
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
    // A new texture starts transparent; queued draws were for the old canvas.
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
  /// presents it. Returns `false` when the window took no frame (e.g. not yet visible), so
  /// the caller should try again; always `true` for a headless renderer.
  ///
  /// Overlays are shown as last rendered: their queued immediate draws are not flushed.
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
      // Timeout, occluded window (macOS before it is first shown) or a validation error.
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

  /// Replaces `target` with the canvas, then blends each overlay's canvas over it.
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
  pub fn read_rgba8(&mut self) -> Vec<u8> {
    self.flush();
    self.gpu.read(&self.canvas)
  }

  /// Renders queued immediate-mode draws, keeping the clip stack.
  fn flush(&mut self) {
    if self.pending.clear.is_none() && self.pending.verts.is_empty() {
      return;
    }
    let clips = std::mem::take(&mut self.pending.clips);
    let fresh = Batch { clips, ..Batch::new(self.scale, self.size()) };
    let batch = std::mem::replace(&mut self.pending, fresh);
    self.render(&batch, None);
  }

  /// Draws `batch` into the canvas in one pass. With `damage` (physical `[x, y, w, h]`), the
  /// pass is scissored to it and first erases it: the CPU backend also redraws damage from
  /// transparent, so a translucent first fill must not blend with the old frame.
  fn render(&mut self, batch: &Batch, damage: Option<[u32; 4]>) {
    let gpu = &self.gpu;
    if batch.text {
      self.text.get_mut().upload(&gpu.queue, &self.atlas);
    }
    let erase = if damage.is_some() { 6 } else { 0 };
    let count = erase + batch.verts.len();
    let bytes = (count * size_of::<Vertex>()) as u64;
    if bytes > self.vertices.size() {
      self.vertices = vertex_buffer(&gpu.device, bytes.next_power_of_two());
    }
    if erase > 0 {
      // A transparent quad over the canvas; its output is zero whatever the clip.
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
        pass.draw(erase as u32..count as u32, 0..1);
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
    // Everything queued so far would be covered: drop it and start the next pass with `color`.
    self.pending.verts.clear();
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

  fn push_clip(&mut self, rect: Rect) {
    self.queue_cmd(DrawCmd::PushClip(rect));
  }

  fn pop_clip(&mut self) {
    self.queue_cmd(DrawCmd::PopClip);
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

/// Device, queue and the canvas pipelines; shared (cloned) by overlays.
#[derive(Clone)]
struct Gpu {
  device: wgpu::Device,
  queue: wgpu::Queue,
  shader: wgpu::ShaderModule,
  /// Atlas, sampler and canvas size.
  shape_layout: wgpu::BindGroupLayout,
  /// A texture to blit, and the sampler.
  blit_layout: wgpu::BindGroupLayout,
  sampler: wgpu::Sampler,
  /// Shapes blended premultiplied source-over.
  blend: wgpu::RenderPipeline,
  /// Shapes replacing what is below (erasing damage).
  replace: wgpu::RenderPipeline,
}

impl Gpu {
  fn new(adapter: &wgpu::Adapter) -> Result<Self, Box<dyn Error>> {
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
      label: Some("lobo"),
      required_limits: wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
      ..Default::default()
    }))?;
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
    let sampler_entry = wgpu::BindGroupLayoutEntry {
      binding: 1,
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
      entries: &[texture_entry(0), sampler_entry, size_entry],
    });
    let blit_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
      label: Some("lobo blit"),
      entries: &[texture_entry(0), sampler_entry],
    });
    let sampler = device.create_sampler(&Default::default()); // Nearest.
    let shape = |blend| {
      let target =
        wgpu::ColorTargetState { format: CANVAS_FORMAT, blend, write_mask: wgpu::ColorWrites::ALL };
      pipeline(&device, &shader, &shape_layout, "shape", &[Some(Vertex::LAYOUT)], target, &[])
    };
    let blend = shape(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
    let replace = shape(None);
    Ok(Gpu { device, queue, shader, shape_layout, blit_layout, sampler, blend, replace })
  }

  /// A transparent canvas texture and its blit bind group.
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

  /// Copies a 4-byte-per-texel `texture` back to the CPU, row-major, without row padding.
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

/// A window surface and the pipelines that blit canvases onto it.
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
    // A plain 8-bit format passes canvas values through unchanged.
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

/// Pipelines that blit canvases onto a target of one format.
struct Blit {
  /// Replaces the target with the canvas.
  copy: wgpu::RenderPipeline,
  /// Blends an overlay canvas over the target.
  over: wgpu::RenderPipeline,
}

impl Blit {
  fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
    let constants = [("SRGB_TARGET", if format.is_srgb() { 1.0 } else { 0.0 })];
    let blit = |blend| {
      let target = wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL };
      pipeline(&gpu.device, &gpu.shader, &gpu.blit_layout, "blit", &[], target, &constants)
    };
    Blit { copy: blit(None), over: blit(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)) }
  }
}

/// A render pipeline over `vs_{entry}` / `fs_{entry}` in `shader.wgsl`, with values for its
/// `override` constants.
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

/// Premultiplied colour in 0..1, still sRGB-encoded (blending happens in that space).
fn premul(c: Color) -> [f32; 4] {
  let a = f32::from(c.a) / 255.0;
  [f32::from(c.r) / 255.0 * a, f32::from(c.g) / 255.0 * a, f32::from(c.b) / 255.0 * a, a]
}

// Primitive kinds; must match the constants in `shader.wgsl`.
const SOLID: u32 = 0;
const FILL: u32 = 1;
const STROKE: u32 = 2;
const LINE: u32 = 3;
const GLYPH: u32 = 4;

/// Clip rect that clips nothing.
const NO_CLIP: [f32; 4] = [-1e9, -1e9, 1e9, 1e9];
const NO_UV: [[f32; 2]; 4] = [[0.0; 2]; 4];

/// One vertex of a primitive; every coordinate is in physical pixels.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
  pos: [f32; 2],
  /// Atlas coordinates (glyphs only).
  uv: [f32; 2],
  /// Premultiplied RGBA.
  color: [f32; 4],
  /// Rounded rect: centre and half size; line: both end points.
  shape: [f32; 4],
  /// Corner radius, and half the stroke or line width.
  extra: [f32; 2],
  /// Clip rect: left, top, right, bottom.
  clip: [f32; 4],
  kind: u32,
}

impl Vertex {
  const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4,
    4 => Float32x2, 5 => Float32x4, 6 => Uint32,
  ];
  const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &Self::ATTRIBUTES,
  };
}

/// Vertices for one render pass, built from draw commands in order.
struct Batch {
  scale: f32,
  /// Logical canvas size, which `DrawCmd::Clear` fills.
  canvas: Size,
  verts: Vec<Vertex>,
  /// Clip stack in logical pixels; each entry is already intersected with the one below.
  clips: Vec<Rect>,
  /// Whether `TextEngine::begin_batch` ran for this batch (text or paths use the atlas).
  text: bool,
  /// Colour the pass starts by filling the canvas with (`Renderer::clear`).
  clear: Option<Color>,
}

impl Batch {
  fn new(scale: f32, canvas: Size) -> Self {
    Batch { scale, canvas, verts: Vec::new(), clips: Vec::new(), text: false, clear: None }
  }

  fn push(&mut self, cmd: &DrawCmd, text: &mut TextEngine) {
    let clipped_out = self.clips.last().is_some_and(Rect::is_empty);
    if clipped_out && !matches!(cmd, DrawCmd::PushClip(_) | DrawCmd::PopClip) {
      return;
    }
    let s = self.scale;
    match cmd {
      DrawCmd::Clear(color) => {
        let v = self.vertex(*color, SOLID);
        let size = self.canvas;
        push_quad(&mut self.verts, v, corners([0.0, 0.0, size.width * s, size.height * s]), NO_UV);
      }
      DrawCmd::FillRect { rect, color, radius } => {
        if color.a == 0 || rect.is_empty() {
          return;
        }
        let radius = radius.clamp(0.0, rect.width.min(rect.height) / 2.0);
        self.rounded_rect(FILL, *rect, radius, 0.0, *color);
      }
      DrawCmd::StrokeRect { rect, border, radius } => {
        if border.color.a == 0 || border.width <= 0.0 || rect.is_empty() {
          return;
        }
        // Like the CPU backend: stroke the rect inset by half the width, so it stays inside.
        let half = border.width.min(rect.width).min(rect.height) / 2.0;
        let line = rect.deflate(half, half, half, half);
        let radius = (radius - half).clamp(0.0, line.width.min(line.height) / 2.0);
        self.rounded_rect(STROKE, line, radius, half, border.color);
      }
      DrawCmd::FillCircle { center, radius, color } => {
        if color.a == 0 || *radius <= 0.0 {
          return;
        }
        self.rounded_rect(FILL, circle_bounds(*center, *radius), *radius, 0.0, *color);
      }
      DrawCmd::StrokeCircle { center, radius, border } => {
        if border.color.a == 0 || border.width <= 0.0 || *radius <= 0.0 {
          return;
        }
        let bounds = circle_bounds(*center, *radius);
        self.rounded_rect(STROKE, bounds, *radius, border.width / 2.0, border.color);
      }
      DrawCmd::Line { from, to, color, width } => {
        if color.a == 0 || *width <= 0.0 {
          return;
        }
        let (a, b) = ([from.x * s, from.y * s], [to.x * s, to.y * s]);
        let half = width * s / 2.0;
        // A quad along the segment, padded by the caps plus a pixel for anti-aliasing.
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        let (ux, uy) = if len > 0.0 { (dx / len, dy / len) } else { (1.0, 0.0) };
        let pad = half + 1.0;
        let (ex, ey, nx, ny) = (ux * pad, uy * pad, -uy * pad, ux * pad);
        let pos = [
          [a[0] - ex + nx, a[1] - ey + ny],
          [b[0] + ex + nx, b[1] + ey + ny],
          [b[0] + ex - nx, b[1] + ey - ny],
          [a[0] - ex - nx, a[1] - ey - ny],
        ];
        let v = Vertex {
          shape: [a[0], a[1], b[0], b[1]],
          extra: [0.0, half],
          ..self.vertex(*color, LINE)
        };
        push_quad(&mut self.verts, v, pos, NO_UV);
      }
      DrawCmd::Polygon { points, color } => {
        if color.a == 0 || points.len() < 3 {
          return;
        }
        // A triangle fan with aliased edges (fine for convex polygons).
        let v = self.vertex(*color, SOLID);
        let at = |p: &Offset| Vertex { pos: [p.x * s, p.y * s], ..v };
        for pair in points[1..].windows(2) {
          self.verts.extend([at(&points[0]), at(&pair[0]), at(&pair[1])]);
        }
      }
      DrawCmd::Text { origin, text: string, paint } => {
        if paint.color.a == 0 || string.is_empty() {
          return;
        }
        self.begin_atlas(text);
        let mut quads = Vec::new();
        text.glyph_quads(*origin, string, paint, s, &mut quads);
        for q in quads {
          self.glyph(q, paint.color);
        }
      }
      // Paths are rasterized on the CPU into the atlas, cached like glyphs.
      DrawCmd::FillPath { d, origin, scale, color } => {
        if color.a == 0 {
          return;
        }
        self.begin_atlas(text);
        if let Some(q) = text.path_quad(d, *origin, *scale, None, s) {
          self.glyph(q, *color);
        }
      }
      DrawCmd::StrokePath { d, origin, scale, border } => {
        if border.color.a == 0 || border.width <= 0.0 {
          return;
        }
        self.begin_atlas(text);
        if let Some(q) = text.path_quad(d, *origin, *scale, Some(border.width), s) {
          self.glyph(q, border.color);
        }
      }
      DrawCmd::PushClip(rect) => {
        let clip = self.clips.last().map_or(*rect, |c| c.intersect(rect));
        self.clips.push(clip);
      }
      DrawCmd::PopClip => {
        self.clips.pop();
      }
    }
  }

  fn begin_atlas(&mut self, text: &mut TextEngine) {
    if !self.text {
      text.begin_batch();
      self.text = true;
    }
  }

  /// A quad sampling the atlas, tinted `color`.
  fn glyph(&mut self, q: GlyphQuad, color: Color) {
    let v = self.vertex(color, GLYPH);
    let [x, y, w, h] = q.rect;
    let [u0, v0, u1, v1] = q.uv;
    let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    push_quad(&mut self.verts, v, corners([x, y, x + w, y + h]), uv);
  }

  /// A vertex template with `color`, `kind` and the current clip.
  fn vertex(&self, color: Color, kind: u32) -> Vertex {
    let s = self.scale;
    let clip =
      self.clips.last().map_or(NO_CLIP, |c| [c.x * s, c.y * s, c.right() * s, c.bottom() * s]);
    Vertex { color: premul(color), clip, kind, ..Vertex::default() }
  }

  /// A `FILL` or `STROKE` quad for the logical rounded rect `rect`, padded by the stroke's
  /// `half` width plus a pixel for anti-aliasing.
  fn rounded_rect(&mut self, kind: u32, rect: Rect, radius: f32, half: f32, color: Color) {
    let s = self.scale;
    let c = rect.center();
    let v = Vertex {
      shape: [c.x * s, c.y * s, rect.width * s / 2.0, rect.height * s / 2.0],
      extra: [radius * s, half * s],
      ..self.vertex(color, kind)
    };
    let pad = half * s + 1.0;
    let r = [rect.x * s - pad, rect.y * s - pad, rect.right() * s + pad, rect.bottom() * s + pad];
    push_quad(&mut self.verts, v, corners(r), NO_UV);
  }
}

fn circle_bounds(center: Offset, radius: f32) -> Rect {
  Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0)
}

/// Corners of `[left, top, right, bottom]`, clockwise from the top-left.
fn corners([x0, y0, x1, y1]: [f32; 4]) -> [[f32; 2]; 4] {
  [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// Appends the quad `pos` as two triangles, with atlas coordinates `uv`.
fn push_quad(out: &mut Vec<Vertex>, v: Vertex, pos: [[f32; 2]; 4], uv: [[f32; 2]; 4]) {
  for i in [0, 1, 2, 0, 2, 3] {
    out.push(Vertex { pos: pos[i], uv: uv[i], ..v });
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// What `present` puts in a window of `format`, read back as raw bytes.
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
    // Premultiplied half-white over red: 128 + c * 127 / 255.
    assert_eq!(px(&plain, 4, 2), [250, 161, 155, 255]);
    assert_eq!(px(&plain, 5, 3), [250, 161, 155, 255]);
    assert_eq!(px(&plain, 6, 2), red);

    // An sRGB window shows the same bytes for opaque pixels: the shader undoes its encoding.
    let srgb = composited(wgpu::TextureFormat::Rgba8UnormSrgb).unwrap();
    for (a, b) in px(&srgb, 0, 0).iter().zip(&red) {
      assert!(a.abs_diff(*b) <= 1, "{:?}", px(&srgb, 0, 0));
    }
  }
}

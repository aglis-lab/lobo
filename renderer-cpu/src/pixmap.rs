use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lobo_renderer::{
  Border, Color, DrawCmd, IMAGE_CACHE_BUDGET_BYTES, ImageCache, ImageData, ImageFit, Offset, Rect,
  Renderer, Size, TextPaint, compute_image_layout,
};
use vello_cpu::color::{AlphaColor, PremulRgba8, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Circle, Join, RoundedRect, Shape, Stroke};
use vello_cpu::peniko::{Extend, ImageQuality, ImageSampler};
use vello_cpu::{
  Image, ImageSource, Pixmap, PixmapMut, RasterizerSettings, RenderContext, RenderSettings,
  Resources, TargetInit,
};

use crate::font::TextEngine;

#[derive(Clone, Copy)]
enum ClipKind {
  Rect(Rect),
  RRect(Rect, f32),
}

/// Software RGBA pixmap renderer backed by `vello_cpu`.
///
/// The canvas keeps its pixels between frames; [`Renderer::draw_batch`] rasterizes
/// only the damaged rect and blits it onto the persistent canvas.
pub struct PixmapRenderer {
  width: u16,
  height: u16,
  logical_width: f32,
  logical_height: f32,
  scale: f32,
  canvas: Pixmap,
  canvas_purged: bool,
  ctx: RenderContext,
  resources: Resources,
  text: Rc<RefCell<TextEngine>>,
  images: ImageCache<Arc<Pixmap>>,
  clips: Vec<ClipKind>,
  opacities: Vec<f32>,
}

impl PixmapRenderer {
  /// Creates a blank 1x-scale pixmap renderer of `width` x `height` pixels.
  pub fn new(width: u16, height: u16) -> Self {
    Self::with_scale(f32::from(width), f32::from(height), 1.0)
  }

  /// Creates a blank pixmap renderer for logical dimensions at `scale` (e.g. 2.0 on Retina).
  pub fn with_scale(logical_width: f32, logical_height: f32, scale: f32) -> Self {
    let num_threads = default_cpu_render_threads();
    Self::with_options(
      logical_width,
      logical_height,
      scale,
      num_threads,
      Rc::new(RefCell::new(TextEngine::new())),
    )
  }

  /// Creates a lightweight single-threaded overlay renderer (e.g. perf HUD) that shares this
  /// renderer's text shaper and allocates no extra worker threads.
  pub fn new_overlay(&self, logical_width: f32, logical_height: f32) -> Self {
    Self::with_options(logical_width, logical_height, self.scale, 0, Rc::clone(&self.text))
  }

  fn with_options(
    logical_width: f32,
    logical_height: f32,
    scale: f32,
    num_threads: u16,
    text: Rc<RefCell<TextEngine>>,
  ) -> Self {
    let scale = scale.max(0.25);
    let (width, height) = physical_size(logical_width, logical_height, scale);
    let settings = RenderSettings { num_threads, ..RenderSettings::default() };
    PixmapRenderer {
      width,
      height,
      logical_width,
      logical_height,
      scale,
      canvas: Pixmap::new(width, height),
      canvas_purged: false,
      ctx: RenderContext::new_with(width, height, settings),
      resources: Resources::new(),
      text,
      images: ImageCache::new(IMAGE_CACHE_BUDGET_BYTES),
      clips: Vec::new(),
      opacities: Vec::new(),
    }
  }

  /// Registers a custom font (TTF/OTF/TTC) with the text engine.
  pub fn register_font(&mut self, data: Vec<u8>) {
    self.text.borrow_mut().register_font(data);
  }

  /// Creates a 1280x720 (`HD_720`) pixmap renderer.
  pub fn hd720() -> Self {
    Self::new(1280, 720)
  }

  /// Resizes the backing pixmap at 1x scale (contents are cleared if size changed).
  pub fn resize(&mut self, width: u16, height: u16) {
    let _ = self.resize_with_scale(f32::from(width), f32::from(height), 1.0);
  }

  /// Resizes the backing pixmap for logical dimensions and HiDPI `scale`.
  /// Returns `true` if dimensions or scale changed (which clears the canvas).
  pub fn resize_with_scale(&mut self, logical_width: f32, logical_height: f32, scale: f32) -> bool {
    let scale = scale.max(0.25);
    let (width, height) = physical_size(logical_width, logical_height, scale);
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
    self.unmark_purged_canvas();
    self.canvas = Pixmap::new(width, height);
    self.ctx.reset_and_resize(width, height);
    self.clips.clear();
    true
  }

  pub fn width(&self) -> u16 {
    self.width
  }

  pub fn height(&self) -> u16 {
    self.height
  }

  pub fn scale(&self) -> f32 {
    self.scale
  }

  /// Underlying `vello_cpu::Pixmap` (premultiplied RGBA8).
  pub fn pixmap(&self) -> &Pixmap {
    &self.canvas
  }

  /// Copies the canvas into a packed `0x00RRGGBB` pixel buffer (e.g. `softbuffer`).
  pub fn copy_to_xrgb8(&self, dst: &mut [u32]) {
    for (out, px) in dst.iter_mut().zip(self.canvas.data()) {
      *out = (u32::from(px.r) << 16) | (u32::from(px.g) << 8) | u32::from(px.b);
    }
  }

  /// Copies the premultiplied `RGBA8` canvas into a premultiplied `BGRA8` buffer
  /// (`[B, G, R, A]` per pixel) with row stride `dst_stride` bytes (e.g. macOS `IOSurface`).
  pub fn copy_bgra8_to(&self, dst: &mut [u8], dst_stride: usize) {
    let w = usize::from(self.width);
    let h = usize::from(self.height);
    let row_bytes = w * 4;
    if w == 0
      || h == 0
      || dst_stride < row_bytes
      || self.canvas_purged
      || self.canvas.width() != self.width
      || self.canvas.height() != self.height
    {
      return;
    }
    let src = self.canvas.data();
    for y in 0..h {
      let src_row = &src[y * w..(y + 1) * w];
      let dst_start = y * dst_stride;
      if dst_start + row_bytes > dst.len() {
        break;
      }
      let dst_row = &mut dst[dst_start..dst_start + row_bytes];
      for (out, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
        *out = [px.b, px.g, px.r, px.a];
      }
    }
  }

  /// Alpha-composites this renderer's premultiplied `RGBA8` canvas onto a premultiplied `BGRA8`
  /// buffer (`dst_w` x `dst_h` physical pixels, `dst_stride` bytes per row) at physical `(x, y)`.
  pub fn blit_overlay_to_bgra8(
    &self,
    dst: &mut [u8],
    dst_w: usize,
    dst_h: usize,
    dst_stride: usize,
    x: usize,
    y: usize,
  ) {
    let src_w = usize::from(self.width);
    let src_h = usize::from(self.height);
    if x >= dst_w || y >= dst_h || src_w == 0 || src_h == 0 {
      return;
    }
    let copy_w = src_w.min(dst_w - x);
    let copy_h = src_h.min(dst_h - y);
    let src = self.canvas.data();
    for row in 0..copy_h {
      let src_row = &src[row * src_w..row * src_w + copy_w];
      let dst_start = (y + row) * dst_stride + x * 4;
      let dst_end = dst_start + copy_w * 4;
      if dst_end > dst.len() {
        break;
      }
      let dst_row = &mut dst[dst_start..dst_end];
      for (chunk, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row) {
        if px.a == 0 {
          continue;
        }
        if px.a == 255 {
          *chunk = [px.b, px.g, px.r, 255];
        } else {
          let inv = 255 - u16::from(px.a);
          chunk[0] = (u16::from(px.b) + (u16::from(chunk[0]) * inv + 127) / 255).min(255) as u8;
          chunk[1] = (u16::from(px.g) + (u16::from(chunk[1]) * inv + 127) / 255).min(255) as u8;
          chunk[2] = (u16::from(px.r) + (u16::from(chunk[2]) * inv + 127) / 255).min(255) as u8;
          chunk[3] = (u16::from(px.a) + (u16::from(chunk[3]) * inv + 127) / 255).min(255) as u8;
        }
      }
    }
  }

  /// Alpha-composites this renderer's premultiplied canvas onto a `0x00RRGGBB` buffer
  /// (`dst_w` x `dst_h` physical pixels) with its top-left at physical `(x, y)`.
  pub fn blit_overlay_to_xrgb8(
    &self,
    dst: &mut [u32],
    dst_w: usize,
    dst_h: usize,
    x: usize,
    y: usize,
  ) {
    let src_w = usize::from(self.width);
    let src_h = usize::from(self.height);
    if x >= dst_w || y >= dst_h || src_w == 0 || src_h == 0 {
      return;
    }
    let copy_w = src_w.min(dst_w - x);
    let copy_h = src_h.min(dst_h - y);
    let src = self.canvas.data();
    for row in 0..copy_h {
      let src_row = &src[row * src_w..row * src_w + copy_w];
      let dst_row = &mut dst[(y + row) * dst_w + x..(y + row) * dst_w + x + copy_w];
      for (out, px) in dst_row.iter_mut().zip(src_row) {
        if px.a == 0 {
          continue;
        }
        if px.a == 255 {
          *out = (u32::from(px.r) << 16) | (u32::from(px.g) << 8) | u32::from(px.b);
        } else {
          let inv = 255 - u16::from(px.a);
          let bg = *out;
          let dr = ((bg >> 16) & 0xFF) as u16;
          let dg = ((bg >> 8) & 0xFF) as u16;
          let db = (bg & 0xFF) as u16;
          let r = (u16::from(px.r) + (dr * inv + 127) / 255).min(255) as u32;
          let g = (u16::from(px.g) + (dg * inv + 127) / 255).min(255) as u32;
          let b = (u16::from(px.b) + (db * inv + 127) / 255).min(255) as u32;
          *out = (r << 16) | (g << 8) | b;
        }
      }
    }
  }

  /// Alpha-composites `overlay`'s canvas onto `self` at physical `(x, y)`.
  pub fn composite_over(&mut self, overlay: &PixmapRenderer, x: usize, y: usize) {
    let dst_w = usize::from(self.width);
    let dst_h = usize::from(self.height);
    let src_w = usize::from(overlay.width);
    let src_h = usize::from(overlay.height);
    if x >= dst_w || y >= dst_h || src_w == 0 || src_h == 0 {
      return;
    }
    let copy_w = src_w.min(dst_w - x);
    let copy_h = src_h.min(dst_h - y);
    let src = overlay.canvas.data();
    let dst = self.canvas.data_mut();
    for row in 0..copy_h {
      let src_row = &src[row * src_w..row * src_w + copy_w];
      let dst_row = &mut dst[(y + row) * dst_w + x..(y + row) * dst_w + x + copy_w];
      for (d, s) in dst_row.iter_mut().zip(src_row) {
        *d = premul_over(*s, *d);
      }
    }
  }

  /// Premultiplied `[r, g, b, a]` bytes of the physical pixel at `(x, y)`.
  pub fn pixel(&self, x: u16, y: u16) -> [u8; 4] {
    let p = self.canvas.sample(x, y);
    [p.r, p.g, p.b, p.a]
  }

  /// Copies premultiplied RGBA8 pixels into `out` (`width * height * 4` bytes).
  pub fn copy_rgba_premul(&self, out: &mut Vec<u8>) {
    let src = self.canvas.data();
    out.clear();
    out.reserve(src.len() * 4);
    for px in src {
      out.extend_from_slice(&[px.r, px.g, px.b, px.a]);
    }
  }

  /// Copies straight-alpha (un-premultiplied) RGBA8 pixels into `out` (e.g. for HTML Canvas2D).
  pub fn copy_rgba_unpremul(&self, out: &mut Vec<u8>) {
    let src = self.canvas.data();
    out.clear();
    out.reserve(src.len() * 4);
    for px in src {
      if px.a == 255 || px.a == 0 {
        out.extend_from_slice(&[px.r, px.g, px.b, px.a]);
      } else {
        let a = u16::from(px.a);
        out.push(((u16::from(px.r) * 255 + a / 2) / a).min(255) as u8);
        out.push(((u16::from(px.g) * 255 + a / 2) / a).min(255) as u8);
        out.push(((u16::from(px.b) * 255 + a / 2) / a).min(255) as u8);
        out.push(px.a);
      }
    }
  }

  /// Returns whether `damage` covers the entire physical canvas.
  pub fn is_full_damage(&self, damage: Rect) -> bool {
    let x0 = ((damage.x * self.scale).floor() as i32).clamp(0, i32::from(self.width)) as u16;
    let y0 = ((damage.y * self.scale).floor() as i32).clamp(0, i32::from(self.height)) as u16;
    let x1 = ((damage.right() * self.scale).ceil() as i32).clamp(0, i32::from(self.width)) as u16;
    let y1 = ((damage.bottom() * self.scale).ceil() as i32).clamp(0, i32::from(self.height)) as u16;
    x0 == 0 && y0 == 0 && x1 == self.width && y1 == self.height
  }

  /// Releases the backing RGBA canvas pages while idle (used when the platform presenter
  /// retains a clean front buffer that can rehydrate the canvas before a partial redraw).
  ///
  /// On macOS this advises the kernel with `MADV_FREE_REUSABLE` on the page-aligned interior
  /// of the canvas, immediately subtracting it from `phys_footprint` (Activity Monitor Memory)
  /// without heap churn or allocator cache retention.
  pub fn release_canvas(&mut self) {
    if self.canvas_purged {
      return;
    }
    #[cfg(target_os = "macos")]
    madvise_canvas(&self.canvas, MADV_FREE_REUSABLE);
    #[cfg(not(target_os = "macos"))]
    if self.canvas.width() != 0 || self.canvas.height() != 0 {
      self.canvas = Pixmap::new(0, 0);
    }
    self.canvas_purged = true;
    self.ctx.reset();
  }

  /// Drops every cached image pixmap (they are re-made from their `ImageData` on next draw).
  pub fn release_images(&mut self) {
    self.images.clear();
  }

  /// Decoded image bytes held by the image cache.
  pub fn image_cache_bytes(&self) -> usize {
    self.images.bytes()
  }

  /// Whether the backing RGBA canvas was released by [`Self::release_canvas`].
  pub fn is_canvas_released(&self) -> bool {
    self.canvas_purged
  }

  /// Rehydrates a released canvas from a premultiplied `BGRA8` buffer (`src_stride` bytes/row).
  pub fn restore_canvas_from_bgra8(&mut self, src: &[u8], src_stride: usize) {
    let w = usize::from(self.width);
    let h = usize::from(self.height);
    let row_bytes = w * 4;
    if w == 0 || h == 0 || src_stride < row_bytes {
      return;
    }
    self.ensure_canvas();
    let dst = self.canvas.data_mut();
    for y in 0..h {
      let src_start = y * src_stride;
      if src_start + row_bytes > src.len() {
        break;
      }
      let src_row = &src[src_start..src_start + row_bytes];
      let dst_row = &mut dst[y * w..(y + 1) * w];
      for (out, px) in dst_row.iter_mut().zip(src_row.as_chunks::<4>().0) {
        *out = PremulRgba8 { r: px[2], g: px[1], b: px[0], a: px[3] };
      }
    }
  }

  fn unmark_purged_canvas(&mut self) {
    if self.canvas_purged {
      #[cfg(target_os = "macos")]
      madvise_canvas(&self.canvas, MADV_FREE_REUSE);
      self.canvas_purged = false;
    }
  }

  fn ensure_canvas(&mut self) {
    self.unmark_purged_canvas();
    if self.canvas.width() != self.width || self.canvas.height() != self.height {
      self.canvas = Pixmap::new(self.width, self.height);
    }
  }

  /// Encodes the current canvas as PNG bytes.
  pub fn to_png(&self) -> Result<Vec<u8>, String> {
    self.canvas.clone().into_png().map_err(|e| e.to_string())
  }

  fn render_region(&mut self, damage: Rect, cmds: &[DrawCmd]) {
    let x0 = ((damage.x * self.scale).floor() as i32).clamp(0, i32::from(self.width)) as u16;
    let y0 = ((damage.y * self.scale).floor() as i32).clamp(0, i32::from(self.height)) as u16;
    let x1 = ((damage.right() * self.scale).ceil() as i32).clamp(0, i32::from(self.width)) as u16;
    let y1 = ((damage.bottom() * self.scale).ceil() as i32).clamp(0, i32::from(self.height)) as u16;
    if x1 <= x0 || y1 <= y0 {
      return;
    }

    let dw = x1 - x0;
    let dh = y1 - y0;
    let is_full = x0 == 0 && y0 == 0 && dw == self.width && dh == self.height;
    let is_full_width = x0 == 0 && dw == self.width;
    self.ensure_canvas();
    self.ctx.reset();
    if !is_full_width {
      self.ctx.push_clip_rect(&vello_cpu::kurbo::Rect::new(
        f64::from(x0),
        f64::from(y0),
        f64::from(x1),
        f64::from(y1),
      ));
    }
    if (self.scale - 1.0).abs() > f32::EPSILON {
      self.ctx.set_transform(Affine::scale(f64::from(self.scale)));
    }

    let mut clip_depth = 0usize;
    let mut opacity_depth = 0usize;
    let mut text = self.text.borrow_mut();
    for cmd in cmds {
      apply_cmd(
        &mut self.ctx,
        &mut self.resources,
        &mut text,
        &mut self.images,
        cmd,
        self.scale,
        &mut clip_depth,
        &mut opacity_depth,
      );
    }
    while opacity_depth > 0 {
      self.ctx.pop_layer();
      opacity_depth -= 1;
    }
    while clip_depth > 0 {
      self.ctx.pop_clip();
      clip_depth -= 1;
    }
    if !is_full_width {
      self.ctx.pop_clip();
    }

    self.ctx.flush();
    if is_full {
      self.ctx.render(&mut self.canvas, &mut self.resources);
      return;
    }

    // Rasterize partial damage directly into the damaged rows of `self.canvas` with zero
    // scratch allocation. For sub-width damage, clear only `[x0..x1]` in place and composite
    // clipped commands with `TargetInit::SrcOver` so pixels outside `[x0..x1]` stay intact.
    if !is_full_width {
      let dst_w = usize::from(self.width);
      let clear_x0 = usize::from(x0);
      let clear_x1 = usize::from(x1);
      let dst = self.canvas.data_mut();
      let transparent = PremulRgba8::from_u32(0);
      for y in usize::from(y0)..usize::from(y1) {
        let row_start = y * dst_w;
        dst[row_start + clear_x0..row_start + clear_x1].fill(transparent);
      }
    }

    let row_bytes = usize::from(self.width) * 4;
    let start = usize::from(y0) * row_bytes;
    let end = usize::from(y1) * row_bytes;
    let slice = &mut self.canvas.data_as_u8_slice_mut()[start..end];
    if let Some(target) = PixmapMut::new(self.width, dh, slice) {
      let settings = RasterizerSettings {
        target_init: if is_full_width {
          TargetInit::Clear(AlphaColor::TRANSPARENT)
        } else {
          TargetInit::SrcOver
        },
        offset: (0, -i32::from(y0)),
        ..RasterizerSettings::default()
      };
      self.ctx.render_with(target, &mut self.resources, settings);
    }
  }

  fn run_immediate(&mut self, cmd: DrawCmd) {
    let clips = self.clips.clone();
    let opacities = self.opacities.clone();
    let mut cmds = Vec::with_capacity(clips.len() * 2 + opacities.len() * 2 + 1);
    for c in &clips {
      match *c {
        ClipKind::Rect(r) => cmds.push(DrawCmd::PushClip(r)),
        ClipKind::RRect(rect, radius) => cmds.push(DrawCmd::PushClipRRect { rect, radius }),
      }
    }
    for &op in &opacities {
      cmds.push(DrawCmd::PushOpacity(op));
    }
    cmds.push(cmd);
    for _ in &opacities {
      cmds.push(DrawCmd::PopOpacity);
    }
    for _ in &clips {
      cmds.push(DrawCmd::PopClip);
    }
    self.ctx.reset();
    if (self.scale - 1.0).abs() > f32::EPSILON {
      self.ctx.set_transform(Affine::scale(f64::from(self.scale)));
    }
    let mut clip_depth = 0usize;
    let mut opacity_depth = 0usize;
    let mut text = self.text.borrow_mut();
    for c in &cmds {
      apply_cmd(
        &mut self.ctx,
        &mut self.resources,
        &mut text,
        &mut self.images,
        c,
        self.scale,
        &mut clip_depth,
        &mut opacity_depth,
      );
    }
    self.ctx.flush();
    let mut layer = Pixmap::new(self.width, self.height);
    self.ctx.render(&mut layer, &mut self.resources);
    for (dst, src) in self.canvas.data_mut().iter_mut().zip(layer.data()) {
      *dst = premul_over(*src, *dst);
    }
  }
}

fn default_cpu_render_threads() -> u16 {
  #[cfg(target_arch = "wasm32")]
  {
    0
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    // Cap worker threads so `vello_cpu` stays fast without allocating per-core scratch buffers
    // for 12-16 threads on high-core desktops.
    std::thread::available_parallelism().map_or(2, |n| n.get().min(4).saturating_sub(1)) as u16
  }
}

fn physical_size(logical_width: f32, logical_height: f32, scale: f32) -> (u16, u16) {
  let w = (logical_width * scale).round().clamp(1.0, f32::from(u16::MAX)) as u16;
  let h = (logical_height * scale).round().clamp(1.0, f32::from(u16::MAX)) as u16;
  (w, h)
}

impl Renderer for PixmapRenderer {
  fn size(&self) -> Size {
    Size::new(self.logical_width, self.logical_height)
  }

  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    self.text.borrow_mut().measure_text(text, paint, self.scale)
  }

  fn clear(&mut self, color: Color) {
    self.ctx.reset();
    self.ctx.set_paint(to_paint(color));
    self.ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
      0.0,
      0.0,
      f64::from(self.width),
      f64::from(self.height),
    ));
    self.ctx.flush();
    self.ctx.render(&mut self.canvas, &mut self.resources);
  }

  fn fill_rect(&mut self, rect: Rect, color: Color, radius: f32) {
    self.run_immediate(DrawCmd::FillRect { rect, color, radius });
  }

  fn stroke_rect(&mut self, rect: Rect, border: Border, radius: f32) {
    self.run_immediate(DrawCmd::StrokeRect { rect, border, radius });
  }

  fn draw_line(&mut self, from: Offset, to: Offset, color: Color, width: f32) {
    self.run_immediate(DrawCmd::Line { from, to, color, width });
  }

  fn fill_circle(&mut self, center: Offset, radius: f32, color: Color) {
    self.run_immediate(DrawCmd::FillCircle { center, radius, color });
  }

  fn stroke_circle(&mut self, center: Offset, radius: f32, border: Border) {
    self.run_immediate(DrawCmd::StrokeCircle { center, radius, border });
  }

  fn fill_polygon(&mut self, points: &[Offset], color: Color) {
    self.run_immediate(DrawCmd::Polygon { points: points.into(), color });
  }

  fn fill_path(&mut self, d: &str, origin: Offset, scale: f32, color: Color) {
    self.run_immediate(DrawCmd::FillPath { d: d.into(), origin, scale, color });
  }

  fn stroke_path(&mut self, d: &str, origin: Offset, scale: f32, border: Border) {
    self.run_immediate(DrawCmd::StrokePath { d: d.into(), origin, scale, border });
  }

  fn draw_text(&mut self, origin: Offset, text: &str, paint: &TextPaint) {
    self.run_immediate(DrawCmd::Text { origin, text: text.into(), paint: paint.clone() });
  }

  fn draw_image(&mut self, image: &ImageData, rect: Rect, fit: ImageFit) {
    self.run_immediate(DrawCmd::Image { image: image.clone(), rect, fit });
  }

  fn push_clip(&mut self, rect: Rect) {
    self.clips.push(ClipKind::Rect(rect));
  }

  fn push_clip_rrect(&mut self, rect: Rect, radius: f32) {
    if radius <= 0.0 {
      self.clips.push(ClipKind::Rect(rect));
    } else {
      self.clips.push(ClipKind::RRect(rect, radius));
    }
  }

  fn pop_clip(&mut self) {
    self.clips.pop();
  }

  fn push_opacity(&mut self, opacity: f32) {
    self.opacities.push(opacity.clamp(0.0, 1.0));
  }

  fn pop_opacity(&mut self) {
    self.opacities.pop();
  }

  fn draw_batch(&mut self, damage: Rect, cmds: &[DrawCmd]) {
    self.render_region(damage, cmds);
  }
}

fn to_paint(c: Color) -> AlphaColor<Srgb> {
  AlphaColor::<Srgb>::from_rgba8(c.r, c.g, c.b, c.a)
}

fn rect_path(r: Rect, radius: f32) -> BezPath {
  let max_r = (r.width.min(r.height) * 0.5).max(0.0);
  let rad = radius.clamp(0.0, max_r);
  let krect = vello_cpu::kurbo::Rect::new(
    f64::from(r.x),
    f64::from(r.y),
    f64::from(r.right()),
    f64::from(r.bottom()),
  );
  if rad > 0.0 {
    RoundedRect::from_rect(krect, f64::from(rad)).to_path(0.1)
  } else {
    krect.to_path(0.1)
  }
}

#[allow(clippy::too_many_arguments)]
fn apply_cmd(
  ctx: &mut RenderContext,
  resources: &mut Resources,
  text_engine: &mut TextEngine,
  images: &mut ImageCache<Arc<Pixmap>>,
  cmd: &DrawCmd,
  scale: f32,
  clip_depth: &mut usize,
  opacity_depth: &mut usize,
) {
  match cmd {
    DrawCmd::Clear(color) => {
      ctx.set_paint(to_paint(*color));
      ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
        0.0,
        0.0,
        f64::from(ctx.width()) / f64::from(scale),
        f64::from(ctx.height()) / f64::from(scale),
      ));
    }
    DrawCmd::FillRect { rect, color, radius } => {
      if color.a == 0 || rect.is_empty() {
        return;
      }
      ctx.set_paint(to_paint(*color));
      if *radius <= 0.0 {
        ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
          f64::from(rect.x),
          f64::from(rect.y),
          f64::from(rect.right()),
          f64::from(rect.bottom()),
        ));
      } else {
        ctx.fill_path(&rect_path(*rect, *radius));
      }
    }
    DrawCmd::StrokeRect { rect, border, radius } => {
      if border.color.a == 0 || border.width <= 0.0 || rect.is_empty() {
        return;
      }
      let stroke_w = border.width.min(rect.width).min(rect.height);
      let half = stroke_w * 0.5;
      let inset = rect.deflate(half, half, half, half);
      let path = rect_path(inset, (*radius - half).max(0.0));
      ctx.set_paint(to_paint(border.color));
      ctx.set_stroke(Stroke::new(f64::from(stroke_w)).with_join(Join::Round));
      ctx.stroke_path(&path);
    }
    DrawCmd::Line { from, to, color, width } => {
      if color.a == 0 || *width <= 0.0 {
        return;
      }
      let mut path = BezPath::new();
      path.move_to((f64::from(from.x), f64::from(from.y)));
      path.line_to((f64::from(to.x), f64::from(to.y)));
      ctx.set_paint(to_paint(*color));
      ctx.set_stroke(Stroke::new(f64::from(*width)).with_caps(Cap::Round).with_join(Join::Round));
      ctx.stroke_path(&path);
    }
    DrawCmd::FillCircle { center, radius, color } => {
      if color.a == 0 || *radius <= 0.0 {
        return;
      }
      let path =
        Circle::new((f64::from(center.x), f64::from(center.y)), f64::from(*radius)).to_path(0.1);
      ctx.set_paint(to_paint(*color));
      ctx.fill_path(&path);
    }
    DrawCmd::StrokeCircle { center, radius, border } => {
      if border.color.a == 0 || border.width <= 0.0 || *radius <= 0.0 {
        return;
      }
      let path =
        Circle::new((f64::from(center.x), f64::from(center.y)), f64::from(*radius)).to_path(0.1);
      ctx.set_paint(to_paint(border.color));
      ctx.set_stroke(Stroke::new(f64::from(border.width)));
      ctx.stroke_path(&path);
    }
    DrawCmd::Polygon { points, color } => {
      if color.a == 0 || points.len() < 3 {
        return;
      }
      let mut path = BezPath::new();
      path.move_to((f64::from(points[0].x), f64::from(points[0].y)));
      for p in &points[1..] {
        path.line_to((f64::from(p.x), f64::from(p.y)));
      }
      path.close_path();
      ctx.set_paint(to_paint(*color));
      ctx.fill_path(&path);
    }
    DrawCmd::FillPath { d, origin, scale, color } => {
      if let Some(path) = placed_path(d, *origin, *scale) {
        ctx.set_paint(to_paint(*color));
        ctx.fill_path(&path);
      }
    }
    DrawCmd::StrokePath { d, origin, scale, border } => {
      if let Some(path) = placed_path(d, *origin, *scale) {
        let width = f64::from(border.width * scale);
        ctx.set_paint(to_paint(border.color));
        ctx.set_stroke(Stroke::new(width).with_caps(Cap::Round).with_join(Join::Round));
        ctx.stroke_path(&path);
      }
    }
    DrawCmd::Text { origin, text, paint } => {
      text_engine.draw_text(ctx, resources, *origin, text, paint, scale);
    }
    DrawCmd::Image { image, rect, fit } => {
      let Some(pixmap) = images.get_or_insert(image, premultiplied_pixmap).cloned() else {
        return;
      };
      let (draw_rect, uv) =
        compute_image_layout(image.width as f32, image.height as f32, *rect, *fit);
      if draw_rect.is_empty() || uv.is_empty() {
        return;
      }
      let src_w = uv.width * image.width as f32;
      let src_h = uv.height * image.height as f32;
      if src_w <= 0.0 || src_h <= 0.0 {
        return;
      }
      let sx = f64::from(draw_rect.width / src_w);
      let sy = f64::from(draw_rect.height / src_h);
      let tx = f64::from(draw_rect.x) - f64::from(uv.x * image.width as f32) * sx;
      let ty = f64::from(draw_rect.y) - f64::from(uv.y * image.height as f32) * sy;
      let sampler = ImageSampler::new().with_extend(Extend::Pad).with_quality(ImageQuality::Medium);
      ctx.set_paint(Image { image: ImageSource::Pixmap(pixmap), sampler });
      ctx.set_paint_transform(Affine::translate((tx, ty)) * Affine::scale_non_uniform(sx, sy));
      ctx.fill_rect(&vello_cpu::kurbo::Rect::new(
        f64::from(draw_rect.x),
        f64::from(draw_rect.y),
        f64::from(draw_rect.right()),
        f64::from(draw_rect.bottom()),
      ));
      ctx.reset_paint_transform();
    }
    DrawCmd::PushClip(rect) => {
      let krect = vello_cpu::kurbo::Rect::new(
        f64::from(rect.x),
        f64::from(rect.y),
        f64::from(rect.right()),
        f64::from(rect.bottom()),
      );
      ctx.push_clip_rect(&krect);
      *clip_depth += 1;
    }
    DrawCmd::PushClipRRect { rect, radius } => {
      ctx.push_clip_path(&rect_path(*rect, *radius));
      *clip_depth += 1;
    }
    DrawCmd::PopClip => {
      if *clip_depth > 0 {
        ctx.pop_clip();
        *clip_depth -= 1;
      }
    }
    // App textures live on a GPU device this backend has no access to.
    DrawCmd::External { .. } => {}
    DrawCmd::PushOpacity(opacity) => {
      ctx.push_opacity_layer(opacity.clamp(0.0, 1.0));
      *opacity_depth += 1;
    }
    DrawCmd::PopOpacity => {
      if *opacity_depth > 0 {
        ctx.pop_layer();
        *opacity_depth -= 1;
      }
    }
  }
}

fn premultiplied_pixmap(image: &ImageData) -> Option<Arc<Pixmap>> {
  let w = u16::try_from(image.width).ok()?;
  let h = u16::try_from(image.height).ok()?;
  if w == 0 || h == 0 {
    return None;
  }
  let pixels: Vec<PremulRgba8> = image
    .rgba
    .as_chunks::<4>()
    .0
    .iter()
    .map(|&[r, g, b, a]| {
      if a == 255 {
        PremulRgba8 { r, g, b, a: 255 }
      } else if a == 0 {
        PremulRgba8 { r: 0, g: 0, b: 0, a: 0 }
      } else {
        let af = u16::from(a);
        PremulRgba8 {
          r: ((u16::from(r) * af + 127) / 255) as u8,
          g: ((u16::from(g) * af + 127) / 255) as u8,
          b: ((u16::from(b) * af + 127) / 255) as u8,
          a,
        }
      }
    })
    .collect();
  let mut pm = Pixmap::new(w, h);
  let dst = pm.data_mut();
  if pixels.len() != dst.len() {
    return None;
  }
  dst.copy_from_slice(&pixels);
  Some(Arc::new(pm))
}

/// SVG path data `d` scaled by `scale` and moved to `origin`; `None` if it doesn't parse.
fn placed_path(d: &str, origin: Offset, scale: f32) -> Option<BezPath> {
  let mut path = BezPath::from_svg(d).ok()?;
  let at = Affine::translate((f64::from(origin.x), f64::from(origin.y)));
  path.apply_affine(at * Affine::scale(f64::from(scale)));
  Some(path)
}

fn premul_over(src: PremulRgba8, dst: PremulRgba8) -> PremulRgba8 {
  if src.a == 255 {
    return src;
  }
  if src.a == 0 {
    return dst;
  }
  let inv = 255 - u16::from(src.a);
  let blend = |s: u8, d: u8| -> u8 {
    let v = u16::from(s) + (u16::from(d) * inv + 127) / 255;
    v.min(255) as u8
  };
  PremulRgba8 {
    r: blend(src.r, dst.r),
    g: blend(src.g, dst.g),
    b: blend(src.b, dst.b),
    a: blend(src.a, dst.a),
  }
}

impl Drop for PixmapRenderer {
  fn drop(&mut self) {
    self.unmark_purged_canvas();
  }
}

#[cfg(target_os = "macos")]
const MADV_FREE_REUSABLE: i32 = 7;
#[cfg(target_os = "macos")]
const MADV_FREE_REUSE: i32 = 8;

#[cfg(target_os = "macos")]
fn madvise_canvas(canvas: &Pixmap, advice: i32) {
  const SC_PAGESIZE: i32 = 29;
  unsafe extern "C" {
    fn madvise(addr: *mut std::ffi::c_void, len: usize, advice: i32) -> i32;
    fn sysconf(name: i32) -> isize;
  }
  let page = unsafe { sysconf(SC_PAGESIZE) };
  if page <= 0 {
    return;
  }
  let page = page as usize;
  let bytes = canvas.data_as_u8_slice();
  let base = bytes.as_ptr() as usize;
  let start = (base + page - 1) & !(page - 1);
  let end = (base + bytes.len()) & !(page - 1);
  if end > start {
    // SAFETY: `[start..end]` lies strictly inside the page-aligned interior of `canvas`.
    let _ = unsafe { madvise(start as *mut std::ffi::c_void, end - start, advice) };
  }
}

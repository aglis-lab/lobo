//! Vertex batch builder for `GpuRenderer`: converts [`DrawCmd`] streams into one GPU
//! vertex buffer + ordered draw segments (batched shapes interleaved with cached images).

use std::ops::Range;

use lobo_renderer::{
  Color, DrawCmd, ImageData, ImageFit, Offset, Rect, Size, compute_image_layout,
};

use crate::text::{GlyphQuad, TextEngine};

// Primitive kinds; must match constants in `shader.wgsl`.
pub(crate) const SOLID: u32 = 0;
pub(crate) const FILL: u32 = 1;
pub(crate) const STROKE: u32 = 2;
pub(crate) const LINE: u32 = 3;
pub(crate) const GLYPH: u32 = 4;
pub(crate) const COLOR_GLYPH: u32 = 5;
pub(crate) const POLY_EDGE: u32 = 6;
pub(crate) const PATH_LINEAR: u32 = 7;
pub(crate) const IMAGE_QUAD: u32 = 8;

/// Clip rect that clips nothing.
pub(crate) const NO_CLIP: [f32; 4] = [-1e9, -1e9, 1e9, 1e9];
pub(crate) const NO_UV: [[f32; 2]; 4] = [[0.0; 2]; 4];

/// One vertex of a primitive; every coordinate is in physical pixels.
#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Vertex {
  pub pos: [f32; 2],
  /// Atlas coordinates (glyphs/images) or AA fringe weight (`POLY_EDGE`).
  pub uv: [f32; 2],
  /// Premultiplied RGBA (for `COLOR_GLYPH`/`IMAGE_QUAD`, `color[3]` carries opacity).
  pub color: [f32; 4],
  /// Rounded rect: centre and half size; line: both end points.
  pub shape: [f32; 4],
  /// Corner radius, and half the stroke or line width.
  pub extra: [f32; 2],
  /// Clip rect: left, top, right, bottom.
  pub clip: [f32; 4],
  pub kind: u32,
  /// Rounded-rect clip corner radius in physical pixels (`0.0` = rectangular clip).
  pub clip_radius: f32,
}

impl Vertex {
  const ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
    0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4,
    4 => Float32x2, 5 => Float32x4, 6 => Uint32, 7 => Float32,
  ];
  pub(crate) const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Vertex>() as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &Self::ATTRIBUTES,
  };
}

/// One active clip entry on the clip stack (in logical pixels).
#[derive(Clone, Copy)]
pub(crate) struct ClipEntry {
  pub rect: Rect,
  pub radius: f32,
}

/// Ordered draw slice inside a [`Batch`]: either batched shapes or a single textured image.
pub(crate) enum DrawSegment {
  Shapes(Range<u32>),
  Image {
    image: ImageData,
    range: Range<u32>,
  },
  /// An app texture (`DrawCmd::External`) by id.
  External {
    id: u64,
    range: Range<u32>,
  },
}

/// Vertices and draw segments for one render pass, built from draw commands in order.
pub(crate) struct Batch {
  pub scale: f32,
  pub canvas: Size,
  pub verts: Vec<Vertex>,
  pub segments: Vec<DrawSegment>,
  pub clips: Vec<ClipEntry>,
  pub opacities: Vec<f32>,
  pub text: bool,
  pub clear: Option<Color>,
}

impl Batch {
  pub(crate) fn new(scale: f32, canvas: Size) -> Self {
    Batch {
      scale,
      canvas,
      verts: Vec::new(),
      segments: Vec::new(),
      clips: Vec::new(),
      opacities: Vec::new(),
      text: false,
      clear: None,
    }
  }

  /// Pushes the quad of a `width` x `height` texture fitted into `rect`; `false` if empty.
  fn image_quad(&mut self, width: u32, height: u32, rect: Rect, fit: ImageFit) -> bool {
    let (draw_rect, uv_rect) = compute_image_layout(width as f32, height as f32, rect, fit);
    if draw_rect.is_empty() || uv_rect.is_empty() {
      return false;
    }
    let s = self.scale;
    let op = self.current_opacity();
    let v = Vertex { color: [1.0, 1.0, 1.0, op], ..self.vertex(Color::WHITE, IMAGE_QUAD) };
    let pos =
      corners([draw_rect.x * s, draw_rect.y * s, draw_rect.right() * s, draw_rect.bottom() * s]);
    let uv = [
      [uv_rect.x, uv_rect.y],
      [uv_rect.right(), uv_rect.y],
      [uv_rect.right(), uv_rect.bottom()],
      [uv_rect.x, uv_rect.bottom()],
    ];
    push_quad(&mut self.verts, v, pos, uv);
    true
  }

  fn current_opacity(&self) -> f32 {
    self.opacities.last().copied().unwrap_or(1.0)
  }

  fn record_shapes(&mut self, start: usize) {
    let end = self.verts.len();
    if end <= start {
      return;
    }
    let range = start as u32..end as u32;
    if let Some(DrawSegment::Shapes(prev)) = self.segments.last_mut()
      && prev.end == range.start
    {
      prev.end = range.end;
      return;
    }
    self.segments.push(DrawSegment::Shapes(range));
  }

  pub(crate) fn push(&mut self, cmd: &DrawCmd, text: &mut TextEngine) {
    let clipped_out = self.clips.last().is_some_and(|c| c.rect.is_empty());
    let invisible = self.current_opacity() <= 0.0;
    if (clipped_out || invisible)
      && !matches!(
        cmd,
        DrawCmd::PushClip(_)
          | DrawCmd::PushClipRRect { .. }
          | DrawCmd::PopClip
          | DrawCmd::PushOpacity(_)
          | DrawCmd::PopOpacity
      )
    {
      return;
    }
    let s = self.scale;
    let start = self.verts.len();
    match cmd {
      DrawCmd::Clear(color) => {
        let v = self.vertex(*color, SOLID);
        let size = self.canvas;
        push_quad(&mut self.verts, v, corners([0.0, 0.0, size.width * s, size.height * s]), NO_UV);
        self.record_shapes(start);
      }
      DrawCmd::FillRect { rect, color, radius } => {
        if color.a == 0 || rect.is_empty() {
          return;
        }
        let radius = radius.clamp(0.0, rect.width.min(rect.height) / 2.0);
        self.rounded_rect(FILL, *rect, radius, 0.0, *color);
        self.record_shapes(start);
      }
      DrawCmd::StrokeRect { rect, border, radius } => {
        if border.color.a == 0 || border.width <= 0.0 || rect.is_empty() {
          return;
        }
        let half = border.width.min(rect.width).min(rect.height) / 2.0;
        let line = rect.deflate(half, half, half, half);
        let radius = (radius - half).clamp(0.0, line.width.min(line.height) / 2.0);
        self.rounded_rect(STROKE, line, radius, half, border.color);
        self.record_shapes(start);
      }
      DrawCmd::FillCircle { center, radius, color } => {
        if color.a == 0 || *radius <= 0.0 {
          return;
        }
        self.rounded_rect(FILL, circle_bounds(*center, *radius), *radius, 0.0, *color);
        self.record_shapes(start);
      }
      DrawCmd::StrokeCircle { center, radius, border } => {
        if border.color.a == 0 || border.width <= 0.0 || *radius <= 0.0 {
          return;
        }
        let bounds = circle_bounds(*center, *radius);
        self.rounded_rect(STROKE, bounds, *radius, border.width / 2.0, border.color);
        self.record_shapes(start);
      }
      DrawCmd::Line { from, to, color, width } => {
        if color.a == 0 || *width <= 0.0 {
          return;
        }
        let (a, b) = ([from.x * s, from.y * s], [to.x * s, to.y * s]);
        let half = width * s / 2.0;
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
        self.record_shapes(start);
      }
      DrawCmd::Polygon { points, color } => {
        if color.a == 0 || points.len() < 3 {
          return;
        }
        self.push_polygon_aa(points, *color);
        self.record_shapes(start);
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
        self.record_shapes(start);
      }
      DrawCmd::FillPath { d, origin, scale, color } => {
        if color.a == 0 {
          return;
        }
        self.begin_atlas(text);
        if let Some(q) = text.path_quad(d, *origin, *scale, None, s) {
          self.glyph(q, *color);
        }
        self.record_shapes(start);
      }
      DrawCmd::StrokePath { d, origin, scale, border } => {
        if border.color.a == 0 || border.width <= 0.0 {
          return;
        }
        self.begin_atlas(text);
        if let Some(q) = text.path_quad(d, *origin, *scale, Some(border.width), s) {
          self.glyph(q, border.color);
        }
        self.record_shapes(start);
      }
      DrawCmd::Image { image, rect, fit } => {
        if self.image_quad(image.width, image.height, *rect, *fit) {
          let range = start as u32..self.verts.len() as u32;
          self.segments.push(DrawSegment::Image { image: image.clone(), range });
        }
      }
      DrawCmd::External { image, rect, fit } => {
        if self.image_quad(image.width, image.height, *rect, *fit) {
          let range = start as u32..self.verts.len() as u32;
          self.segments.push(DrawSegment::External { id: image.id, range });
        }
      }
      DrawCmd::PushClip(rect) => {
        let clip = self.clips.last().map_or(*rect, |c| c.rect.intersect(rect));
        let radius = self.clips.last().map_or(0.0, |c| if c.rect == clip { c.radius } else { 0.0 });
        self.clips.push(ClipEntry { rect: clip, radius });
      }
      DrawCmd::PushClipRRect { rect, radius } => {
        let clip = self.clips.last().map_or(*rect, |c| c.rect.intersect(rect));
        self.clips.push(ClipEntry { rect: clip, radius: radius.max(0.0) });
      }
      DrawCmd::PopClip => {
        self.clips.pop();
      }
      DrawCmd::PushOpacity(opacity) => {
        let next = self.current_opacity() * opacity.clamp(0.0, 1.0);
        self.opacities.push(next);
      }
      DrawCmd::PopOpacity => {
        self.opacities.pop();
      }
    }
  }

  fn push_polygon_aa(&mut self, points: &[Offset], color: Color) {
    let s = self.scale;
    // Interior triangle fan.
    let v = self.vertex(color, SOLID);
    let at = |p: &Offset| Vertex { pos: [p.x * s, p.y * s], ..v };
    for pair in points[1..].windows(2) {
      self.verts.extend([at(&points[0]), at(&pair[0]), at(&pair[1])]);
    }
    // Anti-aliased 1px outward fringe along every polygon edge.
    let mut area2 = 0.0f32;
    let n = points.len();
    for i in 0..n {
      let a = points[i];
      let b = points[(i + 1) % n];
      area2 += a.x * b.y - b.x * a.y;
    }
    if area2.abs() < 1e-4 {
      return;
    }
    let sign = if area2 > 0.0 { 1.0 } else { -1.0 };
    let edge_v = self.vertex(color, POLY_EDGE);
    for i in 0..n {
      let a = [points[i].x * s, points[i].y * s];
      let b = [points[(i + 1) % n].x * s, points[(i + 1) % n].y * s];
      let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
      let len = dx.hypot(dy);
      if len < 1e-3 {
        continue;
      }
      // Outward unit normal in y-down screen coordinates.
      let (nx, ny) = (dy / len * sign, -dx / len * sign);
      let pos = [a, b, [b[0] + nx, b[1] + ny], [a[0] + nx, a[1] + ny]];
      let uv = [[1.0, 0.0], [1.0, 0.0], [0.0, 0.0], [0.0, 0.0]];
      push_quad(&mut self.verts, edge_v, pos, uv);
    }
  }

  fn begin_atlas(&mut self, text: &mut TextEngine) {
    if !self.text {
      text.begin_batch();
      self.text = true;
    }
  }

  fn glyph(&mut self, q: GlyphQuad, color: Color) {
    let kind = if q.color {
      COLOR_GLYPH
    } else if q.linear {
      PATH_LINEAR
    } else {
      GLYPH
    };
    let mut v = self.vertex(color, kind);
    if q.color {
      v.color = [1.0, 1.0, 1.0, self.current_opacity()];
    }
    let [x, y, w, h] = q.rect;
    let [u0, v0, u1, v1] = q.uv;
    let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    push_quad(&mut self.verts, v, corners([x, y, x + w, y + h]), uv);
  }

  fn vertex(&self, color: Color, kind: u32) -> Vertex {
    let s = self.scale;
    let (clip, clip_radius) = self.clips.last().map_or((NO_CLIP, 0.0), |c| {
      ([c.rect.x * s, c.rect.y * s, c.rect.right() * s, c.rect.bottom() * s], c.radius * s)
    });
    let op = self.current_opacity();
    let mut c = premul(color);
    if op < 1.0 {
      for ch in &mut c {
        *ch *= op;
      }
    }
    Vertex { color: c, clip, kind, clip_radius, ..Vertex::default() }
  }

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

pub(crate) fn premul(c: Color) -> [f32; 4] {
  let a = f32::from(c.a) / 255.0;
  [f32::from(c.r) / 255.0 * a, f32::from(c.g) / 255.0 * a, f32::from(c.b) / 255.0 * a, a]
}

fn circle_bounds(center: Offset, radius: f32) -> Rect {
  Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0)
}

pub(crate) fn corners([x0, y0, x1, y1]: [f32; 4]) -> [[f32; 2]; 4] {
  [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

pub(crate) fn push_quad(out: &mut Vec<Vertex>, v: Vertex, pos: [[f32; 2]; 4], uv: [[f32; 2]; 4]) {
  for i in [0, 1, 2, 0, 2, 3] {
    out.push(Vertex { pos: pos[i], uv: uv[i], ..v });
  }
}

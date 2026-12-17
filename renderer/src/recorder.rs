use std::sync::Arc;

use crate::{
  Border, Color, DisplayList, DrawCmd, ExternalImage, ImageData, ImageFit, Item, LayerId, Offset,
  Rect, Renderer, Size, TextPaint,
};

/// A [`Renderer`] that records primitives into a [`DisplayList`].
///
/// Size queries, `measure_text`, and `snap_rect` are forwarded to the real backend
/// so layout and painting behave identically to immediate rendering.
pub struct Recorder<'a> {
  backend: &'a dyn Renderer,
  items: DisplayList,
  clips: Vec<Rect>,
}

impl<'a> Recorder<'a> {
  pub fn new(backend: &'a dyn Renderer) -> Self {
    Recorder { backend, items: Vec::new(), clips: Vec::new() }
  }

  /// Inserts a child layer slot at the current position.
  pub fn child(&mut self, id: LayerId) {
    self.items.push(Item::Child(id));
  }

  /// Inserts an overlay layer slot drawn after the whole tree.
  pub fn overlay(&mut self, id: LayerId) {
    self.items.push(Item::Overlay(id));
  }

  /// Finishes recording and returns the built [`DisplayList`].
  pub fn finish(self) -> DisplayList {
    self.items
  }

  fn push_cmd(&mut self, cmd: DrawCmd, raw: Rect) {
    let clipped = self.clips.last().map_or(raw, |c| raw.intersect(c));
    if clipped.is_empty() {
      return;
    }
    // Pad 1 px for anti-aliased edge pixels.
    self.items.push(Item::Cmd(cmd, clipped.inflate(1.0)));
  }
}

impl Renderer for Recorder<'_> {
  fn size(&self) -> Size {
    self.backend.size()
  }

  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    self.backend.measure_text(text, paint)
  }

  fn clear(&mut self, color: Color) {
    let bounds = Rect::from_origin(Offset::ZERO, self.backend.size());
    self.items.push(Item::Cmd(DrawCmd::Clear(color), bounds));
  }

  fn fill_rect(&mut self, rect: Rect, color: Color, radius: f32) {
    if color.a == 0 || rect.is_empty() {
      return;
    }
    self.push_cmd(DrawCmd::FillRect { rect, color, radius }, rect);
  }

  fn stroke_rect(&mut self, rect: Rect, border: Border, radius: f32) {
    if border.color.a == 0 || border.width <= 0.0 || rect.is_empty() {
      return;
    }
    self.push_cmd(DrawCmd::StrokeRect { rect, border, radius }, rect);
  }

  fn draw_line(&mut self, from: Offset, to: Offset, color: Color, width: f32) {
    if color.a == 0 || width <= 0.0 {
      return;
    }
    let x0 = from.x.min(to.x);
    let y0 = from.y.min(to.y);
    let x1 = from.x.max(to.x);
    let y1 = from.y.max(to.y);
    let raw = Rect::new(x0, y0, x1 - x0, y1 - y0).inflate(width * 0.5);
    self.push_cmd(DrawCmd::Line { from, to, color, width }, raw);
  }

  fn fill_circle(&mut self, center: Offset, radius: f32, color: Color) {
    if color.a == 0 || radius <= 0.0 {
      return;
    }
    let raw = Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0);
    self.push_cmd(DrawCmd::FillCircle { center, radius, color }, raw);
  }

  fn stroke_circle(&mut self, center: Offset, radius: f32, border: Border) {
    if border.color.a == 0 || border.width <= 0.0 || radius <= 0.0 {
      return;
    }
    let r = radius + border.width * 0.5;
    let raw = Rect::new(center.x - r, center.y - r, r * 2.0, r * 2.0);
    self.push_cmd(DrawCmd::StrokeCircle { center, radius, border }, raw);
  }

  fn fill_polygon(&mut self, points: &[Offset], color: Color) {
    if color.a == 0 || points.len() < 3 {
      return;
    }
    let (x0, y0) = points.iter().fold((f32::MAX, f32::MAX), |(x, y), p| (x.min(p.x), y.min(p.y)));
    let (x1, y1) = points.iter().fold((f32::MIN, f32::MIN), |(x, y), p| (x.max(p.x), y.max(p.y)));
    let raw = Rect::new(x0, y0, x1 - x0, y1 - y0);
    self.push_cmd(DrawCmd::Polygon { points: Arc::from(points), color }, raw);
  }

  fn fill_path(&mut self, d: &str, origin: Offset, scale: f32, color: Color) {
    if color.a == 0 || scale <= 0.0 {
      return;
    }
    let Some(raw) = path_bounds(d, origin, scale) else { return };
    let d = Arc::from(d);
    self.push_cmd(DrawCmd::FillPath { d, origin, scale, color }, raw);
  }

  fn stroke_path(&mut self, d: &str, origin: Offset, scale: f32, border: Border) {
    if border.color.a == 0 || border.width <= 0.0 || scale <= 0.0 {
      return;
    }
    let Some(raw) = path_bounds(d, origin, scale) else { return };
    let raw = raw.inflate(border.width * scale * 0.5);
    let d = Arc::from(d);
    self.push_cmd(DrawCmd::StrokePath { d, origin, scale, border }, raw);
  }

  fn draw_text(&mut self, origin: Offset, text: &str, paint: &TextPaint) {
    if paint.color.a == 0 || text.is_empty() {
      return;
    }
    let size = self.backend.measure_text(text, paint);
    let raw = Rect::from_origin(origin, size);
    self.push_cmd(DrawCmd::Text { origin, text: Arc::from(text), paint: paint.clone() }, raw);
  }

  fn draw_image(&mut self, image: &ImageData, rect: Rect, fit: ImageFit) {
    if rect.is_empty() || image.width == 0 || image.height == 0 {
      return;
    }
    self.push_cmd(DrawCmd::Image { image: image.clone(), rect, fit }, rect);
  }

  fn draw_external(&mut self, image: &ExternalImage, rect: Rect, fit: ImageFit) {
    if rect.is_empty() || image.width == 0 || image.height == 0 {
      return;
    }
    self.push_cmd(DrawCmd::External { image: *image, rect, fit }, rect);
  }

  fn push_clip(&mut self, rect: Rect) {
    let effective = self.clips.last().map_or(rect, |c| c.intersect(&rect));
    self.clips.push(effective);
    self.items.push(Item::Cmd(DrawCmd::PushClip(rect), rect));
  }

  fn push_clip_rrect(&mut self, rect: Rect, radius: f32) {
    let effective = self.clips.last().map_or(rect, |c| c.intersect(&rect));
    self.clips.push(effective);
    if radius <= 0.0 {
      self.items.push(Item::Cmd(DrawCmd::PushClip(rect), rect));
    } else {
      self.items.push(Item::Cmd(DrawCmd::PushClipRRect { rect, radius }, rect));
    }
  }

  fn pop_clip(&mut self) {
    self.clips.pop();
    self.items.push(Item::Cmd(DrawCmd::PopClip, Rect::ZERO));
  }

  fn push_opacity(&mut self, opacity: f32) {
    self.items.push(Item::Cmd(DrawCmd::PushOpacity(opacity.clamp(0.0, 1.0)), Rect::ZERO));
  }

  fn pop_opacity(&mut self) {
    self.items.push(Item::Cmd(DrawCmd::PopOpacity, Rect::ZERO));
  }

  fn snap_rect(&self, rect: Rect) -> Rect {
    self.backend.snap_rect(rect)
  }
}

/// Canvas bounds of SVG path data `d` placed at `origin` and `scale`; `None` if it doesn't parse.
fn path_bounds(d: &str, origin: Offset, scale: f32) -> Option<Rect> {
  use kurbo::Shape;
  let b = kurbo::BezPath::from_svg(d).ok()?.bounding_box();
  let s = f64::from(scale);
  Some(Rect::new(
    origin.x + (b.x0 * s) as f32,
    origin.y + (b.y0 * s) as f32,
    (b.width() * s) as f32,
    (b.height() * s) as f32,
  ))
}

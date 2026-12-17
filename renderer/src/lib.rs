//! Drawing trait, geometry, paint types, and retained display-list scene.
//!
//! Backends implement [`Renderer`] primitives; [`Recorder`] builds per-layer
//! [`DisplayList`]s and [`Scene`] diffs them to submit one clipped batch per frame.

mod cmd;
mod frame_codec;
mod geometry;
mod paint;
mod recorder;
mod scene;
#[cfg(feature = "text")]
mod text_shaper;

pub use cmd::{DisplayList, DrawCmd, Item, LayerId};
pub use geometry::{HD_720, Offset, Rect, Size};
pub use paint::{
  Border, BoxPaint, Color, DEFAULT_TEXT_FONT, DEFAULT_TEXT_FONT_FAMILY, ExternalImage, ICON_FONT,
  ICON_FONT_FAMILY, IMAGE_CACHE_BUDGET_BYTES, IconData, ImageCache, ImageData, ImageFit, TextPaint,
  ToggleColors, TrackColors, compute_image_layout,
};
pub use recorder::Recorder;
pub use scene::{Frame, Scene, SceneTimings};
#[cfg(feature = "text")]
pub use text_shaper::{DEFAULT_FONT_FAMILIES, MeasureRenderer, ParleyTextShaper};

/// The one interface through which all text and widgets are drawn.
///
/// Coordinates are logical pixels from the top-left of the canvas.
pub trait Renderer {
  /// Canvas size in logical pixels.
  fn size(&self) -> Size;

  /// Size of `text` on one line (no wrapping). Layout uses this.
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size;

  /// Fills the whole canvas, ignoring the clip.
  fn clear(&mut self, color: Color);

  /// Fills `rect`. A translucent `color` is blended over what is below.
  fn fill_rect(&mut self, rect: Rect, color: Color, radius: f32);

  /// Outlines `rect`, inside its bounds.
  fn stroke_rect(&mut self, rect: Rect, border: Border, radius: f32);

  fn draw_line(&mut self, from: Offset, to: Offset, color: Color, width: f32);

  fn fill_circle(&mut self, center: Offset, radius: f32, color: Color);

  fn stroke_circle(&mut self, center: Offset, radius: f32, border: Border);

  /// Fills the convex polygon through `points` (in order; fewer than three draws nothing).
  fn fill_polygon(&mut self, points: &[Offset], color: Color);

  /// Fills SVG path data `d` (nonzero rule): each point is scaled by `scale`, then moved by
  /// `origin`. Invalid path data draws nothing.
  fn fill_path(&mut self, d: &str, origin: Offset, scale: f32, color: Color);

  /// Strokes SVG path data `d` with round caps and joins, placed like [`Renderer::fill_path`].
  /// `border.width` is in path units, so it scales with the path.
  fn stroke_path(&mut self, d: &str, origin: Offset, scale: f32, border: Border);

  /// Draws `text` on one line with its top-left at `origin`.
  fn draw_text(&mut self, origin: Offset, text: &str, paint: &TextPaint);

  /// Draws decoded RGBA8 `image` into `rect` using `fit`.
  fn draw_image(&mut self, _image: &ImageData, _rect: Rect, _fit: ImageFit) {}

  /// Draws an app-rendered texture (see [`ExternalImage`]); backends without one skip it.
  fn draw_external(&mut self, _image: &ExternalImage, _rect: Rect, _fit: ImageFit) {}

  /// Restricts drawing to `rect` (intersected with the current clip) until `pop_clip`.
  fn push_clip(&mut self, rect: Rect);

  /// Restricts drawing to a rounded rectangle until `pop_clip`.
  fn push_clip_rrect(&mut self, rect: Rect, _radius: f32) {
    self.push_clip(rect);
  }

  fn pop_clip(&mut self);

  /// Multiplies the opacity of subsequent draw calls by `opacity` (`0.0..=1.0`) until `pop_opacity`.
  fn push_opacity(&mut self, _opacity: f32) {}

  fn pop_opacity(&mut self) {}

  /// `rect` aligned to this backend's device grid: what the backend will actually cover.
  /// Pixel backends return it unchanged.
  fn snap_rect(&self, rect: Rect) -> Rect {
    rect
  }

  /// Draws one damaged frame batch. Surfaces keep their pixels between frames;
  /// only `damage` is redrawn.
  fn draw_batch(&mut self, _damage: Rect, cmds: &[DrawCmd]) {
    for cmd in cmds {
      cmd.apply(self);
    }
  }
}

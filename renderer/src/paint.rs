use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Offset, Rect, Size};

/// sRGB color with straight (non-premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
  pub r: u8,
  pub g: u8,
  pub b: u8,
  pub a: u8,
}

impl Color {
  pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);
  pub const BLACK: Color = Color::rgb(0, 0, 0);
  pub const WHITE: Color = Color::rgb(255, 255, 255);
  pub const RED: Color = Color::hex(0xF44336);
  pub const GREEN: Color = Color::hex(0x4CAF50);
  pub const BLUE: Color = Color::hex(0x2196F3);
  pub const YELLOW: Color = Color::hex(0xFFEB3B);
  pub const ORANGE: Color = Color::hex(0xFF9800);
  pub const PURPLE: Color = Color::hex(0x9C27B0);
  pub const GREY: Color = Color::hex(0x9E9E9E);

  pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
    Color { r, g, b, a: 255 }
  }

  pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
    Color { r, g, b, a }
  }

  /// Opaque color from `0xRRGGBB`.
  pub const fn hex(rgb: u32) -> Self {
    Color::rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
  }

  /// Same color with alpha set to `opacity` (0.0..=1.0).
  /// The color `t` (0..1) of the way from `self` to `to`.
  pub fn lerp(self, to: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color::rgba(mix(self.r, to.r), mix(self.g, to.g), mix(self.b, to.b), mix(self.a, to.a))
  }

  pub fn with_opacity(self, opacity: f32) -> Self {
    Color { a: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8, ..self }
  }

  /// This color composited over `below` (source-over).
  pub fn over(self, below: Color) -> Color {
    if self.a == 255 || below.a == 0 {
      return self;
    }
    if self.a == 0 {
      return below;
    }
    let sa = self.a as f32 / 255.0;
    let da = below.a as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    let mix = |s: u8, d: u8| ((s as f32 * sa + d as f32 * da * (1.0 - sa)) / out_a).round() as u8;
    Color::rgba(
      mix(self.r, below.r),
      mix(self.g, below.g),
      mix(self.b, below.b),
      (out_a * 255.0).round() as u8,
    )
  }
}

/// Fully resolved text style, as a backend sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPaint {
  pub color: Color,
  /// Font family registered with the backend (e.g. [`ICON_FONT_FAMILY`]); `None` is the
  /// system UI font.
  pub family: Option<&'static str>,
  /// Font size in logical pixels.
  pub size: f32,
  pub bold: bool,
  pub italic: bool,
  pub underline: bool,
}

impl Default for TextPaint {
  fn default() -> Self {
    TextPaint {
      color: Color::BLACK,
      family: None,
      size: 14.0,
      bold: false,
      italic: false,
      underline: false,
    }
  }
}

/// The bundled icon font ([Lucide](https://lucide.dev), ISC, subset to lobo's `Icons`).
/// Every backend registers it, so [`IconData::Font`] glyphs draw everywhere.
pub const ICON_FONT: &[u8] = include_bytes!("../assets/lucide.ttf");

/// Family name of [`ICON_FONT`], for [`TextPaint::family`].
pub const ICON_FONT_FAMILY: &str = "lucide";

/// Bundled MIT-licensed geometric sans fallback font (`Lobo Sans`, ~14 KB) so browsers
/// (`wasm32`) and headless environments without OS fonts never render blank text.
pub const DEFAULT_TEXT_FONT: &[u8] = include_bytes!("../assets/default_sans.ttf");

/// Family name of [`DEFAULT_TEXT_FONT`].
pub const DEFAULT_TEXT_FONT_FAMILY: &str = "Lobo Sans";

/// An icon: a glyph of the bundled icon font, or SVG path data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IconData {
  /// A code point of [`ICON_FONT`], drawn as text.
  Font(char),
  /// SVG path data on a `size` x `size` grid (its `viewBox`). With `stroke`, the path is
  /// stroked that wide (in grid units) with round caps and joins, like Lucide; without, filled.
  Path { d: &'static str, size: f32, stroke: Option<f32> },
}

/// An outline: `Border { color: Color::RED, width: 1.0 }`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
  pub color: Color,
  pub width: f32,
}

impl Border {
  pub const fn new(color: Color, width: f32) -> Self {
    Border { color, width }
  }
}

/// Background, outline and shadow of a box (card, button, sheet, dialog...).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxPaint {
  pub color: Color,
  pub border: Option<Border>,
  /// Corner radius.
  pub radius: f32,
  /// Material elevation in dp; 0 draws no shadow.
  pub elevation: f32,
}

impl Default for BoxPaint {
  fn default() -> Self {
    BoxPaint { color: Color::TRANSPARENT, border: None, radius: 0.0, elevation: 0.0 }
  }
}

/// Colors of a two-state control (checkbox, radio, switch).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleColors {
  /// Fill when on / selected.
  pub active: Color,
  /// Mark drawn on top of `active` (check, switch thumb).
  pub on_active: Color,
  /// Outline / track when off.
  pub inactive: Color,
  /// Track fill when off (switch only).
  pub on_inactive: Color,
}

/// Colors of a track with progress (slider, progress indicators).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackColors {
  pub active: Color,
  pub inactive: Color,
  pub thumb: Color,
}

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

/// How an image is fitted inside its target [`Rect`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImageFit {
  /// Stretch to fill the target box (may distort aspect ratio).
  Fill,
  /// Scale uniformly to fit entirely inside the box (letterboxed if aspect differs).
  #[default]
  Contain,
  /// Scale uniformly to cover the entire box (cropping overflow).
  Cover,
  /// Like `Contain`, but never scales larger than the source image's natural size.
  ScaleDown,
  /// Draw centered at 1:1 logical pixels without scaling (cropping overflow).
  None,
}

/// Decoded RGBA8 bitmap ready to send across threads to any [`Renderer`](crate::Renderer).
///
/// Pixels are stored row-major, straight-alpha sRGB (`width * height * 4` bytes).
/// Backends cache uploaded textures/pixmaps keyed by [`ImageData::id`].
#[derive(Clone, Debug)]
pub struct ImageData {
  pub id: u64,
  pub width: u32,
  pub height: u32,
  pub rgba: Arc<[u8]>,
}

impl PartialEq for ImageData {
  fn eq(&self, other: &Self) -> bool {
    self.id == other.id
      && self.width == other.width
      && self.height == other.height
      && (Arc::ptr_eq(&self.rgba, &other.rgba) || *self.rgba == *other.rgba)
  }
}

impl ImageData {
  /// Creates a new image with an auto-assigned unique cache id.
  /// Returns `None` if `width == 0`, `height == 0`, or `rgba.len() != width * height * 4`.
  pub fn new(width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Option<Self> {
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let rgba: Arc<[u8]> = rgba.into();
    if width == 0 || height == 0 || rgba.len() != expected {
      return None;
    }
    let id = NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed);
    Some(ImageData { id, width, height, rgba })
  }

  /// Creates an image with a caller-supplied stable `id` (e.g. a content hash).
  pub fn with_id(id: u64, width: u32, height: u32, rgba: impl Into<Arc<[u8]>>) -> Option<Self> {
    let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let rgba: Arc<[u8]> = rgba.into();
    if width == 0 || height == 0 || rgba.len() != expected {
      return None;
    }
    Some(ImageData { id, width, height, rgba })
  }

  /// Logical size of this bitmap at 1:1 pixels.
  pub fn size(&self) -> Size {
    Size::new(self.width as f32, self.height as f32)
  }
}

/// Computes `(destination_rect, source_uv_rect)` for fitting a `(src_w, src_h)` image into `dst`.
/// `source_uv_rect` is normalized in `0.0..=1.0` coordinates.
pub fn compute_image_layout(src_w: f32, src_h: f32, dst: Rect, fit: ImageFit) -> (Rect, Rect) {
  if src_w <= 0.0 || src_h <= 0.0 || dst.is_empty() {
    return (Rect::ZERO, Rect::new(0.0, 0.0, 1.0, 1.0));
  }
  let full_uv = Rect::new(0.0, 0.0, 1.0, 1.0);
  match fit {
    ImageFit::Fill => (dst, full_uv),
    ImageFit::Contain => {
      let s = (dst.width / src_w).min(dst.height / src_h);
      let (w, h) = (src_w * s, src_h * s);
      let x = dst.x + (dst.width - w) * 0.5;
      let y = dst.y + (dst.height - h) * 0.5;
      (Rect::new(x, y, w, h), full_uv)
    }
    ImageFit::ScaleDown => {
      let s = (dst.width / src_w).min(dst.height / src_h).min(1.0);
      let (w, h) = (src_w * s, src_h * s);
      let x = dst.x + (dst.width - w) * 0.5;
      let y = dst.y + (dst.height - h) * 0.5;
      (Rect::new(x, y, w, h), full_uv)
    }
    ImageFit::Cover => {
      let s = (dst.width / src_w).max(dst.height / src_h);
      let vis_w = (dst.width / s) / src_w;
      let vis_h = (dst.height / s) / src_h;
      let uv = Rect::new((1.0 - vis_w) * 0.5, (1.0 - vis_h) * 0.5, vis_w, vis_h);
      (dst, uv)
    }
    ImageFit::None => {
      let w = src_w.min(dst.width);
      let h = src_h.min(dst.height);
      let draw = Rect::from_origin(
        Offset::new(dst.x + (dst.width - w) * 0.5, dst.y + (dst.height - h) * 0.5),
        Size::new(w, h),
      );
      let vis_w = (w / src_w).min(1.0);
      let vis_h = (h / src_h).min(1.0);
      let uv = Rect::new((1.0 - vis_w) * 0.5, (1.0 - vis_h) * 0.5, vis_w, vis_h);
      (draw, uv)
    }
  }
}

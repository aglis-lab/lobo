//! Shared Parley text shaper and UI-side [`MeasureRenderer`].
//!
//! Used by the UI thread for layout/recording and by both `renderer-cpu` and `renderer-gpu`
//! for glyph placement, guaranteeing that measured and drawn text agree pixel-for-pixel.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use parley::fontique::{Collection, CollectionOptions, SourceCache, SourceCacheOptions};
use parley::{
  FontContext, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily, Layout,
  LayoutContext, LineHeight, StyleProperty,
};

use crate::{
  Border, Color, DEFAULT_TEXT_FONT, DEFAULT_TEXT_FONT_FAMILY, ICON_FONT, Offset, Rect, Renderer,
  Size, TextPaint,
};

const MAX_CACHE_ENTRIES: usize = 512;

/// Process-wide shared `fontique` font collection & source cache so the UI thread and render
/// thread share one system font database instead of duplicating OS font tables per context.
fn shared_font_context() -> FontContext {
  static SHARED: OnceLock<(Collection, SourceCache)> = OnceLock::new();
  let (collection, source_cache) = SHARED.get_or_init(|| {
    let mut collection = Collection::new(CollectionOptions { shared: true, system_fonts: true });
    collection.register_fonts(ICON_FONT.to_vec().into(), None);
    collection.register_fonts(DEFAULT_TEXT_FONT.to_vec().into(), None);
    let source_cache = SourceCache::new(SourceCacheOptions { shared: true });
    (collection, source_cache)
  });
  FontContext { collection: collection.clone(), source_cache: source_cache.clone() }
}

/// Platform-tuned fallback font list shared across UI layout and every pixel backend.
pub const DEFAULT_FONT_FAMILIES: &[FontFamilyName<'static>] = &[
  #[cfg(target_arch = "wasm32")]
  FontFamilyName::Named(Cow::Borrowed(DEFAULT_TEXT_FONT_FAMILY)),
  FontFamilyName::Generic(GenericFamily::SystemUi),
  FontFamilyName::Generic(GenericFamily::SansSerif),
  #[cfg(target_os = "macos")]
  FontFamilyName::Named(Cow::Borrowed("Apple Symbols")),
  #[cfg(target_os = "macos")]
  FontFamilyName::Named(Cow::Borrowed("Zapf Dingbats")),
  #[cfg(target_os = "ios")]
  FontFamilyName::Named(Cow::Borrowed("Helvetica Neue")),
  #[cfg(target_os = "windows")]
  FontFamilyName::Named(Cow::Borrowed("Segoe UI")),
  #[cfg(target_os = "windows")]
  FontFamilyName::Named(Cow::Borrowed("Segoe UI Symbol")),
  #[cfg(target_os = "android")]
  FontFamilyName::Named(Cow::Borrowed("Roboto")),
  #[cfg(target_os = "android")]
  FontFamilyName::Named(Cow::Borrowed("Noto Sans")),
  #[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "windows",
    target_os = "android",
    target_arch = "wasm32"
  )))]
  FontFamilyName::Named(Cow::Borrowed("DejaVu Sans")),
  #[cfg(not(target_arch = "wasm32"))]
  FontFamilyName::Named(Cow::Borrowed(DEFAULT_TEXT_FONT_FAMILY)),
];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
  text: String,
  family: Option<&'static str>,
  size_bits: u32,
  scale_bits: u32,
  bold: bool,
  italic: bool,
}

fn shared_layout_cache() -> &'static Mutex<HashMap<CacheKey, Arc<Layout<()>>>> {
  static CACHE: OnceLock<Mutex<HashMap<CacheKey, Arc<Layout<()>>>>> = OnceLock::new();
  CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Parley-backed text shaper and measurement cache shared by UI layout and backends.
pub struct ParleyTextShaper {
  font_cx: FontContext,
  layout_cx: LayoutContext<()>,
}

impl Default for ParleyTextShaper {
  fn default() -> Self {
    Self::new()
  }
}

impl ParleyTextShaper {
  pub fn new() -> Self {
    ParleyTextShaper { font_cx: shared_font_context(), layout_cx: LayoutContext::new() }
  }

  /// Registers a custom font (TTF/OTF/TTC) once into the shared collection and clears cached layouts.
  pub fn register_font(&mut self, data: Vec<u8>) {
    static REGISTERED: OnceLock<Mutex<HashSet<u64>>> = OnceLock::new();
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    let key = h.finish();
    let is_new = REGISTERED
      .get_or_init(|| Mutex::new(HashSet::new()))
      .lock()
      .is_ok_and(|mut set| set.insert(key));
    if is_new {
      self.font_cx.collection.register_fonts(data.into(), None);
      if let Ok(mut cache) = shared_layout_cache().lock() {
        cache.clear();
      }
    }
  }

  /// Shapes and lays out single-line `text` at HiDPI `scale`, returning a cached Parley `Layout`.
  pub fn layout(&mut self, text: &str, paint: &TextPaint, scale: f32) -> Arc<Layout<()>> {
    let size = paint.size.max(1.0);
    let key = CacheKey {
      text: text.to_owned(),
      family: paint.family,
      size_bits: size.to_bits(),
      scale_bits: scale.to_bits(),
      bold: paint.bold,
      italic: paint.italic,
    };
    if let Ok(cache) = shared_layout_cache().lock()
      && let Some(cached) = cache.get(&key)
    {
      return Arc::clone(cached);
    }

    let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, text, scale, true);
    let family = match paint.family {
      Some(name) => FontFamily::Single(FontFamilyName::Named(Cow::Borrowed(name))),
      None => FontFamily::List(Cow::Borrowed(DEFAULT_FONT_FAMILIES)),
    };
    builder.push_default(StyleProperty::FontFamily(family));
    builder.push_default(StyleProperty::FontSize(size));
    builder.push_default(StyleProperty::LineHeight(LineHeight::NORMAL));
    if paint.bold {
      builder.push_default(StyleProperty::FontWeight(FontWeight::SEMI_BOLD));
    }
    if paint.italic {
      builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }

    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let layout = Arc::new(layout);
    if let Ok(mut cache) = shared_layout_cache().lock() {
      if cache.len() >= MAX_CACHE_ENTRIES {
        cache.clear();
      }
      cache.insert(key, Arc::clone(&layout));
    }
    layout
  }

  /// Measures single-line `text` in logical pixels.
  pub fn measure_text(&mut self, text: &str, paint: &TextPaint, scale: f32) -> Size {
    let inv_scale = 1.0 / scale.max(0.25);
    if text.is_empty() {
      let probe = self.layout(" ", paint, scale);
      return Size::new(0.0, probe.height() * inv_scale);
    }
    let layout = self.layout(text, paint, scale);
    let width = layout.full_width() * inv_scale;
    let height = if layout.height() > 0.0 {
      layout.height() * inv_scale
    } else {
      self.layout(" ", paint, scale).height() * inv_scale
    };
    Size::new(width, height)
  }
}

/// UI-thread [`Renderer`] that measures text with [`ParleyTextShaper`] and discards draw calls.
///
/// Allows the UI thread to run layout and record display lists into a [`Scene`](crate::Scene)
/// independently while a dedicated render thread rasterizes and presents the previous frame.
pub struct MeasureRenderer {
  size: Size,
  scale: f32,
  shaper: Rc<RefCell<ParleyTextShaper>>,
}

impl MeasureRenderer {
  pub fn new(size: Size, scale: f32) -> Self {
    MeasureRenderer {
      size,
      scale: scale.max(0.25),
      shaper: Rc::new(RefCell::new(ParleyTextShaper::new())),
    }
  }

  /// Creates another `MeasureRenderer` with a different viewport size sharing the same shaper
  /// and layout cache (e.g. for the perf overlay measurer).
  pub fn share_with_size(&self, size: Size) -> Self {
    MeasureRenderer { size, scale: self.scale, shaper: Rc::clone(&self.shaper) }
  }

  /// Updates viewport logical `size` and HiDPI `scale`; returns whether either changed.
  pub fn resize_with_scale(&mut self, size: Size, scale: f32) -> bool {
    let scale = scale.max(0.25);
    if (self.size.width - size.width).abs() < f32::EPSILON
      && (self.size.height - size.height).abs() < f32::EPSILON
      && (self.scale - scale).abs() < f32::EPSILON
    {
      return false;
    }
    self.size = size;
    self.scale = scale;
    true
  }

  pub fn scale(&self) -> f32 {
    self.scale
  }

  /// Registers a custom font so UI-side measurement matches the render backend.
  pub fn register_font(&mut self, data: Vec<u8>) {
    self.shaper.borrow_mut().register_font(data);
  }
}

impl Renderer for MeasureRenderer {
  fn size(&self) -> Size {
    self.size
  }

  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    self.shaper.borrow_mut().measure_text(text, paint, self.scale)
  }

  fn clear(&mut self, _: Color) {}
  fn fill_rect(&mut self, _: Rect, _: Color, _: f32) {}
  fn stroke_rect(&mut self, _: Rect, _: Border, _: f32) {}
  fn draw_line(&mut self, _: Offset, _: Offset, _: Color, _: f32) {}
  fn fill_circle(&mut self, _: Offset, _: f32, _: Color) {}
  fn stroke_circle(&mut self, _: Offset, _: f32, _: Border) {}
  fn fill_polygon(&mut self, _: &[Offset], _: Color) {}
  fn fill_path(&mut self, _: &str, _: Offset, _: f32, _: Color) {}
  fn stroke_path(&mut self, _: &str, _: Offset, _: f32, _: Border) {}
  fn draw_text(&mut self, _: Offset, _: &str, _: &TextPaint) {}
  fn push_clip(&mut self, _: Rect) {}
  fn pop_clip(&mut self) {}
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn bundled_default_sans_font_shapes_and_measures() {
    let mut shaper = ParleyTextShaper::new();
    let paint =
      TextPaint { family: Some(DEFAULT_TEXT_FONT_FAMILY), size: 16.0, ..TextPaint::default() };
    let a = shaper.measure_text("Hello", &paint, 2.0);
    let b = shaper.measure_text("Hello, world! 123…", &paint, 2.0);
    assert!(a.width > 10.0 && a.height > 10.0, "unexpected size: {a:?}");
    assert!(b.width > a.width, "longer string should measure wider: {b:?} vs {a:?}");
  }
}

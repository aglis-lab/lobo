//! Raster [`Image`] widget supporting in-memory [`ImageData`], compressed PNG bytes,
//! and file paths decoded off the UI thread via [`crate::worker::run`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{ExternalImage, ImageData, ImageFit, Renderer, Size};
use crate::{Context, Element, NodeCx, Signal, Slot, Widget};

const MAX_DECODED_IMAGES: usize = 128;

/// Source of pixels for an [`Image`] widget.
#[derive(Clone, Debug)]
pub enum ImageSource {
  /// Pre-decoded RGBA8 image buffer.
  Data(ImageData),
  /// Compressed PNG bytes (decoded off the UI thread on native targets, cached by content hash).
  PngBytes(Arc<[u8]>),
  /// Path to a PNG image file on disk (read & decoded off the UI thread).
  File(PathBuf),
}

impl ImageSource {
  /// Convenience helper for owned/static PNG bytes.
  pub fn png(bytes: impl Into<Arc<[u8]>>) -> Self {
    ImageSource::PngBytes(bytes.into())
  }

  /// Convenience helper for a PNG file path.
  pub fn file(path: impl Into<PathBuf>) -> Self {
    ImageSource::File(path.into())
  }

  fn cache_key(&self) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match self {
      ImageSource::Data(d) => {
        0u8.hash(&mut h);
        d.id.hash(&mut h);
      }
      ImageSource::PngBytes(bytes) => {
        1u8.hash(&mut h);
        bytes.len().hash(&mut h);
        // Hash full content for collision resistance.
        bytes.as_ref().hash(&mut h);
      }
      ImageSource::File(path) => {
        2u8.hash(&mut h);
        path.hash(&mut h);
      }
    }
    h.finish()
  }
}

impl From<ImageData> for ImageSource {
  fn from(data: ImageData) -> Self {
    ImageSource::Data(data)
  }
}

/// Decodes PNG bytes into straight-alpha RGBA8 [`ImageData`].
pub fn decode_png_rgba(bytes: &[u8]) -> Result<ImageData, String> {
  let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
  decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
  let mut reader = decoder.read_info().map_err(|e| format!("PNG header decode failed: {e}"))?;
  let buf_len = reader
    .output_buffer_size()
    .ok_or_else(|| "PNG image dimensions overflow buffer size".to_string())?;
  let mut buf = vec![0u8; buf_len];
  let info = reader.next_frame(&mut buf).map_err(|e| format!("PNG frame decode failed: {e}"))?;
  let raw = &buf[..info.buffer_size()];
  let pixels = usize::try_from(info.width)
    .ok()
    .and_then(|w| usize::try_from(info.height).ok().and_then(|h| w.checked_mul(h)))
    .ok_or_else(|| "PNG image pixel count overflow".to_string())?;
  let rgba = match info.color_type {
    png::ColorType::Rgba => raw.to_vec(),
    png::ColorType::Rgb => {
      let mut out = Vec::with_capacity(pixels * 4);
      for px in raw.as_chunks::<3>().0 {
        out.extend_from_slice(&[px[0], px[1], px[2], 255]);
      }
      out
    }
    png::ColorType::GrayscaleAlpha => {
      let mut out = Vec::with_capacity(pixels * 4);
      for px in raw.as_chunks::<2>().0 {
        out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
      }
      out
    }
    png::ColorType::Grayscale => {
      let mut out = Vec::with_capacity(pixels * 4);
      for &g in raw {
        out.extend_from_slice(&[g, g, g, 255]);
      }
      out
    }
    other => return Err(format!("Unsupported PNG color type: {other:?}")),
  };
  ImageData::new(info.width, info.height, rgba)
    .ok_or_else(|| "PNG decoded buffer size mismatch".to_string())
}

thread_local! {
  static DECODED_CACHE: RefCell<HashMap<u64, ImageData>> = RefCell::new(HashMap::new());
}

fn cache_get(key: u64) -> Option<ImageData> {
  DECODED_CACHE.with(|c| c.borrow().get(&key).cloned())
}

fn cache_insert(key: u64, data: ImageData) {
  DECODED_CACHE.with(|c| {
    let mut map = c.borrow_mut();
    if map.len() >= MAX_DECODED_IMAGES {
      map.clear();
    }
    map.insert(key, data);
  });
}

#[derive(Clone, PartialEq)]
enum LoadStatus {
  Loading,
  Ready(ImageData),
  Failed,
}

#[derive(Default)]
struct ImageState {
  key: Option<u64>,
  status: Option<Signal<LoadStatus>>,
  slot: Slot,
}

/// Renders a raster image with configurable [`ImageFit`], rounded corners, and optional
/// loading placeholder / error fallback.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct Image {
  pub source: ImageSource,
  #[widget(optional)]
  pub width: Option<f32>,
  #[widget(optional)]
  pub height: Option<f32>,
  #[widget(optional)]
  pub fit: ImageFit,
  #[widget(optional)]
  pub border_radius: f32,
  #[widget(optional)]
  pub placeholder: Option<Widget>,
  #[widget(optional)]
  pub error_widget: Option<Widget>,
}

impl Element for Image {
  fn attach(&self, cx: &NodeCx) {
    let key = self.source.cache_key();
    let state = cx.state::<ImageState>();
    let mut st = state.borrow_mut();
    let status = st.status.get_or_insert_with(|| Signal::new(LoadStatus::Loading)).clone();
    if st.key == Some(key) {
      return;
    }
    st.key = Some(key);
    st.slot.cancel();

    match &self.source {
      ImageSource::Data(data) => {
        status.set(LoadStatus::Ready(data.clone()));
      }
      ImageSource::PngBytes(bytes) => {
        if let Some(cached) = cache_get(key) {
          status.set(LoadStatus::Ready(cached));
          return;
        }
        status.set(LoadStatus::Loading);
        let bytes = Arc::clone(bytes);
        #[cfg(not(target_arch = "wasm32"))]
        {
          if tokio::runtime::Handle::try_current().is_ok() {
            let status_sig = status.clone();
            st.slot.restart(async move {
              match crate::worker::run(move || decode_png_rgba(&bytes)).await {
                Ok(Ok(data)) => {
                  cache_insert(key, data.clone());
                  status_sig.set(LoadStatus::Ready(data));
                }
                _ => status_sig.set(LoadStatus::Failed),
              }
              Ok(())
            });
            return;
          }
        }
        // Fallback when mounted outside an async executor (e.g. headless sync render_png / wasm):
        match decode_png_rgba(&bytes) {
          Ok(data) => {
            cache_insert(key, data.clone());
            status.set(LoadStatus::Ready(data));
          }
          Err(_) => status.set(LoadStatus::Failed),
        }
      }
      ImageSource::File(path) => {
        if let Some(cached) = cache_get(key) {
          status.set(LoadStatus::Ready(cached));
          return;
        }
        status.set(LoadStatus::Loading);
        let path = path.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
          if tokio::runtime::Handle::try_current().is_ok() {
            let status_sig = status.clone();
            st.slot.restart(async move {
              let decoded = crate::worker::run(move || {
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                decode_png_rgba(&bytes)
              })
              .await;
              match decoded {
                Ok(Ok(data)) => {
                  cache_insert(key, data.clone());
                  status_sig.set(LoadStatus::Ready(data));
                }
                _ => status_sig.set(LoadStatus::Failed),
              }
              Ok(())
            });
            return;
          }
        }
        match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| decode_png_rgba(&b)) {
          Ok(data) => {
            cache_insert(key, data.clone());
            status.set(LoadStatus::Ready(data));
          }
          Err(_) => status.set(LoadStatus::Failed),
        }
      }
    }
  }

  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<ImageState>();
    let status =
      state.borrow_mut().status.get_or_insert_with(|| Signal::new(LoadStatus::Loading)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(status));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(ImageBody { image: self.clone() }))
  }
}

struct ImageBody {
  image: Image,
}

impl Element for ImageBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let status = context.read::<Signal<LoadStatus>>().get();
    match status {
      LoadStatus::Ready(data) => Some(Widget::from(ImagePaint {
        data,
        width: self.image.width,
        height: self.image.height,
        fit: self.image.fit,
        border_radius: self.image.border_radius,
      })),
      LoadStatus::Loading => Some(self.image.placeholder.clone().unwrap_or_else(|| {
        Widget::from(ImagePlaceholder {
          width: self.image.width,
          height: self.image.height,
          radius: self.image.border_radius,
          is_error: false,
        })
      })),
      LoadStatus::Failed => Some(self.image.error_widget.clone().unwrap_or_else(|| {
        Widget::from(ImagePlaceholder {
          width: self.image.width,
          height: self.image.height,
          radius: self.image.border_radius,
          is_error: true,
        })
      })),
    }
  }
}

struct ImagePaint {
  data: ImageData,
  width: Option<f32>,
  height: Option<f32>,
  fit: ImageFit,
  border_radius: f32,
}

impl Element for ImagePaint {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let nat = Size::new(self.data.width as f32, self.data.height as f32);
    let w = self.width.unwrap_or_else(|| {
      if constraints.has_bounded_width() { nat.width.min(constraints.max_width) } else { nat.width }
    });
    let h = self.height.unwrap_or_else(|| {
      if constraints.has_bounded_height() {
        nat.height.min(constraints.max_height)
      } else {
        nat.height
      }
    });
    constraints.constrain(Size::new(w, h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    if self.border_radius > 0.0 {
      cx.renderer.push_clip_rrect(rect, self.border_radius);
      cx.renderer.draw_image(&self.data, rect, self.fit);
      cx.renderer.pop_clip();
    } else {
      cx.renderer.draw_image(&self.data, rect, self.fit);
    }
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::Image,
        ..Default::default()
      },
      None,
    );
  }
}

struct ImagePlaceholder {
  width: Option<f32>,
  height: Option<f32>,
  radius: f32,
  is_error: bool,
}

impl Element for ImagePlaceholder {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(self.width.unwrap_or(64.0), self.height.unwrap_or(64.0)))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let s = cx.theme().color_scheme;
    let color = if self.is_error { s.error_container } else { s.surface_container_high };
    cx.renderer.fill_rect(cx.rect(), color, self.radius);
  }
}

/// Shows an app-rendered GPU texture (a game or scene viewport) filling the space it is given,
/// fitted by `fit`. The app renders into the texture on the shared device and sets `image` to
/// `image.next_frame(..)`: only this widget repaints, and no pixels are copied. Backends
/// without a shared GPU device draw nothing here.
#[derive(Widget)]
#[non_exhaustive]
pub struct ExternalView {
  pub image: Signal<ExternalImage>,
  #[widget(optional)]
  pub fit: ImageFit,
}

impl Element for ExternalView {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let nat = self.image.with(|i| Size::new(i.width as f32, i.height as f32));
    let w = if constraints.has_bounded_width() { constraints.max_width } else { nat.width };
    let h = if constraints.has_bounded_height() { constraints.max_height } else { nat.height };
    constraints.constrain(Size::new(w, h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let image = self.image.get();
    cx.renderer.draw_external(&image, cx.rect(), self.fit);
  }
}

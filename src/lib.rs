//! Flutter-inspired declarative Rust UI framework with reactive signals, retained rendering,
//! Material 3 widgets, and cross-platform desktop/web/mobile runners.
//!
//! Re-exports the pure headless core ([`lobo_core`]) alongside the platform application runner
//! ([`run_app`]), dedicated off-UI render thread, Web canvas/worker host, mobile C ABI FFI,
//! and headless PNG export.

// Lets `lobo::...` paths and `ui!` macro output resolve inside this crate too.
extern crate self as lobo;

pub use lobo_core::*;

#[cfg(all(target_os = "android", feature = "android", any(feature = "cpu", feature = "gpu")))]
pub mod android;
pub mod clipboard;
pub mod desktop_a11y;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffi;
#[cfg(all(
  not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
  any(feature = "cpu", feature = "gpu")
))]
mod file_dialog;
#[cfg(all(target_os = "macos", any(feature = "cpu", feature = "gpu")))]
mod mac_menu;
#[cfg(all(feature = "cpu", target_os = "macos"))]
mod present;
#[cfg(all(not(target_arch = "wasm32"), any(feature = "cpu", feature = "gpu")))]
pub mod render_thread;
#[cfg(all(not(target_arch = "wasm32"), any(feature = "cpu", feature = "gpu")))]
mod runner;
#[cfg(all(not(target_arch = "wasm32"), any(feature = "cpu", feature = "gpu")))]
mod secondary;
#[cfg(target_arch = "wasm32")]
pub mod web;
#[cfg(target_arch = "wasm32")]
pub mod web_a11y;

#[cfg(all(target_os = "android", feature = "android", any(feature = "cpu", feature = "gpu")))]
pub use android::run_android;
pub use desktop_a11y::DesktopAccessibilityAdapter;
#[cfg(all(
  not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")),
  any(feature = "cpu", feature = "gpu")
))]
pub use file_dialog::{pick_file, pick_folder};
/// GPU sharing for zero-copy viewports: draw Lobo on the app's `wgpu` device and show the
/// app's textures in an [`ExternalView`].
#[cfg(all(feature = "gpu", not(target_arch = "wasm32")))]
pub use lobo_renderer_gpu::{
  SharedGpu, remove_external_texture, set_external_texture, share_gpu, wgpu,
};
#[cfg(target_arch = "wasm32")]
pub use web::{WebAppOptions, run_web, run_web_with_options};

/// UI-thread [`ViewportMeasurer`] backed by [`lobo_renderer::MeasureRenderer`] (`parley`),
/// matching both `renderer-cpu` and `renderer-gpu` font shaping pixel-for-pixel.
pub struct ParleyMeasurer(lobo_renderer::MeasureRenderer);

impl ParleyMeasurer {
  pub fn new(size: Size, scale: f32) -> Self {
    ParleyMeasurer(lobo_renderer::MeasureRenderer::new(size, scale))
  }

  /// Creates another measurer with a different viewport size sharing the same text shaper.
  pub fn share_with_size(&self, size: Size) -> Self {
    ParleyMeasurer(self.0.share_with_size(size))
  }
}

impl Renderer for ParleyMeasurer {
  fn size(&self) -> Size {
    self.0.size()
  }

  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    self.0.measure_text(text, paint)
  }

  fn clear(&mut self, c: Color) {
    self.0.clear(c);
  }
  fn fill_rect(&mut self, r: Rect, c: Color, rad: f32) {
    self.0.fill_rect(r, c, rad);
  }
  fn stroke_rect(&mut self, r: Rect, b: Border, rad: f32) {
    self.0.stroke_rect(r, b, rad);
  }
  fn draw_line(&mut self, a: Offset, b: Offset, c: Color, w: f32) {
    self.0.draw_line(a, b, c, w);
  }
  fn fill_circle(&mut self, c: Offset, r: f32, col: Color) {
    self.0.fill_circle(c, r, col);
  }
  fn stroke_circle(&mut self, c: Offset, r: f32, b: Border) {
    self.0.stroke_circle(c, r, b);
  }
  fn fill_polygon(&mut self, pts: &[Offset], c: Color) {
    self.0.fill_polygon(pts, c);
  }
  fn fill_path(&mut self, d: &str, o: Offset, s: f32, c: Color) {
    self.0.fill_path(d, o, s, c);
  }
  fn stroke_path(&mut self, d: &str, o: Offset, s: f32, b: Border) {
    self.0.stroke_path(d, o, s, b);
  }
  fn draw_text(&mut self, o: Offset, t: &str, p: &TextPaint) {
    self.0.draw_text(o, t, p);
  }
  fn push_clip(&mut self, r: Rect) {
    self.0.push_clip(r);
  }
  fn pop_clip(&mut self) {
    self.0.pop_clip();
  }
}

impl ViewportMeasurer for ParleyMeasurer {
  fn set_viewport(&mut self, size: Size, scale: f32) -> bool {
    self.0.resize_with_scale(size, scale)
  }

  fn scale(&self) -> f32 {
    self.0.scale()
  }

  fn register_font(&mut self, data: Vec<u8>) {
    self.0.register_font(data);
  }
}

/// Convenience helper: mounts `widget` inside a host-driven [`Engine`] using `parley`
/// text shaping on the UI thread.
pub fn new_engine(
  widget: Widget,
  size: Size,
  scale: f32,
  wake: impl Fn() + Send + Sync + 'static,
) -> Result<Engine, String> {
  let main = ParleyMeasurer::new(size, scale);
  let overlay = main.share_with_size(PERF_OVERLAY_SIZE);
  Engine::new(widget, Box::new(main), Box::new(overlay), wake)
}

/// Runs `widget` in a native window with an off-UI-thread render thread and UI async executor.
///
/// ```no_run
/// use lobo::{App, Text, ThemeData, ThemeMode, run_app, ui};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// run_app(ui!(App {
///   title: "My App",
///   theme: ThemeData::light(),
///   dark_theme: ThemeData::dark(),
///   theme_mode: ThemeMode::System,
///   home: Text { text: "Hello" },
/// }))
/// # }
/// ```
#[cfg(all(not(target_arch = "wasm32"), any(feature = "cpu", feature = "gpu")))]
pub fn run_app(widget: Widget) -> Result<(), Box<dyn std::error::Error>> {
  runner::run(widget)
}

/// Runs `widget` in the browser (`wasm32-unknown-unknown`) on a full-viewport `<canvas>`.
#[cfg(target_arch = "wasm32")]
pub fn run_app(widget: Widget) -> Result<(), wasm_bindgen::JsValue> {
  web::run_web(widget)
}

/// Like [`render_png`], but `interact` runs between the first frame and the picture: it
/// may dispatch pointer and key events and call the `frame` it gets to present the result
/// (e.g. a press, then a drag). For screenshots of interactive states in tests.
#[cfg(feature = "embedded-cpu")]
pub fn render_png_with(
  widget: Widget,
  width: u16,
  height: u16,
  interact: impl FnOnce(&mut dyn FnMut()),
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
  use lobo_renderer_cpu::PixmapRenderer;

  let mut renderer = PixmapRenderer::new(width, height);
  let mut scene = Scene::new();
  let mut perf = PerfLayer::new();
  let root = Node::mount(widget, Context::default());
  let (_, fonts) = registered_app_fonts();
  for font in fonts {
    renderer.register_font(font.to_vec());
  }
  {
    let mut frame = || {
      root.update();
      perf.present_app(&root, &mut scene, &mut renderer, 0.0);
    };
    frame();
    interact(&mut frame);
    frame();
  }
  Ok(renderer.to_png()?)
}

/// Renders `widget` headlessly to PNG bytes at `width` x `height` (1x scale) using `renderer-cpu`.
#[cfg(feature = "embedded-cpu")]
pub fn render_png(
  widget: Widget,
  width: u16,
  height: u16,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
  use lobo_renderer_cpu::PixmapRenderer;

  let mut renderer = PixmapRenderer::new(width, height);
  let mut scene = Scene::new();
  let mut perf = PerfLayer::new();
  let root = Node::mount(widget, Context::default());
  let (_, fonts) = registered_app_fonts();
  for font in fonts {
    renderer.register_font(font.to_vec());
  }
  perf.present_app(&root, &mut scene, &mut renderer, 0.0);
  #[cfg(debug_assertions)]
  {
    let mut perf_renderer = renderer.new_overlay(PERF_OVERLAY_SIZE.width, PERF_OVERLAY_SIZE.height);
    if perf.render_overlay(0.0, &mut perf_renderer) {
      let ox =
        usize::from(renderer.width()).saturating_sub(usize::from(perf_renderer.width()) + 16);
      renderer.composite_over(&perf_renderer, ox, 72);
    }
  }
  Ok(renderer.to_png()?)
}

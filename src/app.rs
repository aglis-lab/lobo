//! Top-level [`App`] widget (Flutter's `MaterialApp` equivalent) and internal window runner.
//!
//! Configures the active [`ThemeData`] (`theme`, `dark_theme`, `theme_mode`),
//! application `title`, and debug `perf_monitor` toggle. The OS event loop is
//! completely encapsulated inside [`App::run_widget`] / [`run_app`] and never
//! exposed to user code.

use std::cell::{Cell, RefCell};

use crate::theme::{Theme, ThemeData};
use crate::{Context, Element, Widget, ui};

// Internal desktop window runner (never exposed to user code).
#[cfg(any(feature = "cpu", feature = "gpu"))]
mod runner;

/// Selects which theme [`App`] applies to its subtree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
  #[default]
  Light,
  Dark,
}

thread_local! {
  static APP_TITLE: RefCell<String> = const { RefCell::new(String::new()) };
  static APP_MAX_FPS: Cell<Option<u32>> = const { Cell::new(None) };
}

fn set_app_max_fps(max_fps: u32) {
  let cap = if max_fps == 0 { None } else { Some(max_fps.clamp(1, 240)) };
  APP_MAX_FPS.with(|f| f.set(cap));
}

/// Returns the active [`App::max_fps`] cap, if configured.
#[inline]
pub fn current_max_fps() -> Option<u32> {
  APP_MAX_FPS.with(Cell::get)
}

#[cfg(debug_assertions)]
thread_local! {
  static PERF_MONITOR_ENABLED: Cell<bool> = const { Cell::new(false) };
  static PERF_MONITOR_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
  static SHOW_DAMAGE_ENABLED: Cell<bool> = const { Cell::new(false) };
  static SHOW_DAMAGE_OVERRIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Returns whether the active [`App`] has `perf_monitor` enabled.
///
/// Always returns `false` in release builds (`not(debug_assertions)`).
#[inline]
pub fn is_perf_monitor_enabled() -> bool {
  #[cfg(debug_assertions)]
  {
    PERF_MONITOR_OVERRIDE.with(Cell::get).unwrap_or_else(|| PERF_MONITOR_ENABLED.with(Cell::get))
  }
  #[cfg(not(debug_assertions))]
  {
    false
  }
}

/// Returns whether the debug damage/repaint visualizer is enabled (`App::show_damage` or `F4`).
///
/// Always returns `false` in release builds (`not(debug_assertions)`).
#[inline]
pub fn is_show_damage_enabled() -> bool {
  #[cfg(debug_assertions)]
  {
    SHOW_DAMAGE_OVERRIDE.with(Cell::get).unwrap_or_else(|| SHOW_DAMAGE_ENABLED.with(Cell::get))
  }
  #[cfg(not(debug_assertions))]
  {
    false
  }
}

#[inline]
fn set_perf_monitor_enabled(enabled: bool) {
  #[cfg(debug_assertions)]
  {
    PERF_MONITOR_ENABLED.with(|f| f.set(enabled));
  }
  #[cfg(not(debug_assertions))]
  {
    let _ = enabled;
  }
}

#[inline]
fn set_show_damage_enabled(enabled: bool) {
  #[cfg(debug_assertions)]
  {
    SHOW_DAMAGE_ENABLED.with(|f| f.set(enabled));
  }
  #[cfg(not(debug_assertions))]
  {
    let _ = enabled;
  }
}

#[cfg(all(any(feature = "cpu", feature = "gpu"), debug_assertions))]
fn toggle_perf_monitor_override() {
  let next = !is_perf_monitor_enabled();
  PERF_MONITOR_OVERRIDE.with(|o| o.set(Some(next)));
}

#[cfg(all(any(feature = "cpu", feature = "gpu"), debug_assertions))]
fn toggle_show_damage_override() {
  let next = !is_show_damage_enabled();
  SHOW_DAMAGE_OVERRIDE.with(|o| o.set(Some(next)));
}

fn set_app_title(title: &str) {
  if !title.is_empty() {
    APP_TITLE.with(|t| {
      let mut cur = t.borrow_mut();
      if cur.as_str() != title {
        cur.clear();
        cur.push_str(title);
      }
    });
  }
}

#[cfg(any(feature = "cpu", feature = "gpu"))]
fn current_app_title() -> String {
  APP_TITLE.with(|t| {
    let s = t.borrow();
    if s.is_empty() { String::from("Lobo App") } else { s.clone() }
  })
}

/// Top-level application widget providing [`ThemeData`] and debug performance monitoring.
///
/// ```ignore
/// run_app(ui!(App {
///   title: "My App",
///   theme: ThemeData::light(),
///   dark_theme: ThemeData::dark(),
///   theme_mode: ThemeMode::Light,
///   perf_monitor: true,
///   home: my_root_widget,
/// }))
/// ```
#[derive(Widget)]
#[non_exhaustive]
pub struct App {
  /// Application / window title.
  #[widget(optional)]
  pub title: String,
  /// Light theme (defaults to [`ThemeData::light`]).
  #[widget(optional)]
  pub theme: Option<ThemeData>,
  /// Dark theme (defaults to [`ThemeData::dark`] when `theme_mode` is [`ThemeMode::Dark`]).
  #[widget(optional)]
  pub dark_theme: Option<ThemeData>,
  /// Chooses between `theme` and `dark_theme`.
  #[widget(optional)]
  pub theme_mode: ThemeMode,
  /// Turns on the separate-renderer performance overlay in debug builds.
  /// Completely stripped out in release builds.
  #[widget(optional)]
  pub perf_monitor: bool,
  /// Highlights redrawn damage regions on screen in debug builds (also toggleable with `F4`).
  /// Completely stripped out in release builds.
  #[widget(optional)]
  pub show_damage: bool,
  /// Optional maximum frame rate cap in FPS (e.g. `max_fps: 60` or `max_fps: 30`).
  ///
  /// `0` (the default) automatically paces animations to the monitor's refresh rate.
  /// Any non-zero value caps all frame redraws to at most `max_fps` FPS (`1..=240`)
  /// to keep CPU usage bounded.
  #[widget(optional)]
  pub max_fps: u32,
  /// Root widget of the application.
  pub home: Widget,
}

impl App {
  /// Resolves the active [`ThemeData`] for the current `theme_mode`.
  pub fn resolved_theme(&self) -> ThemeData {
    match self.theme_mode {
      ThemeMode::Light => self.theme.clone().unwrap_or_else(ThemeData::light),
      ThemeMode::Dark => self.dark_theme.clone().unwrap_or_else(ThemeData::dark),
    }
  }

  /// Runs a root widget (such as `ui!(App { ... })` or a widget that builds `App`)
  /// in a native desktop window. The OS event loop is managed internally.
  #[cfg(any(feature = "cpu", feature = "gpu"))]
  pub fn run_widget(widget: Widget) -> Result<(), Box<dyn std::error::Error>> {
    runner::run(widget)
  }

  /// Renders a root widget headlessly to PNG bytes at `width` x `height` (1x scale).
  #[cfg(feature = "cpu")]
  pub fn render_png(
    widget: Widget,
    width: u16,
    height: u16,
  ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use renderer_cpu::PixmapRenderer;

    use crate::{Node, PerfLayer, Scene};

    let mut renderer = PixmapRenderer::new(width, height);
    let mut scene = Scene::new();
    let mut perf = PerfLayer::new();
    let root = Node::mount(widget, Context::default());
    perf.present_app(&root, &mut scene, &mut renderer, 0.0);
    #[cfg(debug_assertions)]
    {
      let mut perf_renderer = PixmapRenderer::with_scale(
        crate::PERF_OVERLAY_SIZE.width,
        crate::PERF_OVERLAY_SIZE.height,
        1.0,
      );
      if perf.render_overlay(0.0, &mut perf_renderer) {
        let ox =
          usize::from(renderer.width()).saturating_sub(usize::from(perf_renderer.width()) + 16);
        renderer.composite_over(&perf_renderer, ox, 72);
      }
    }
    Ok(renderer.to_png()?)
  }
}

/// Convenience entry point: runs `widget` in a native desktop window.
#[cfg(any(feature = "cpu", feature = "gpu"))]
pub fn run_app(widget: Widget) -> Result<(), Box<dyn std::error::Error>> {
  App::run_widget(widget)
}

impl Element for App {
  fn build(&self, _context: &Context) -> Option<Widget> {
    set_app_title(&self.title);
    set_perf_monitor_enabled(self.perf_monitor);
    set_show_damage_enabled(self.show_damage);
    set_app_max_fps(self.max_fps);
    let data = self.resolved_theme();
    Some(ui!(Theme { data, child: self.home.clone() }))
  }
}

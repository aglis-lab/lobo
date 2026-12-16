//! Top-level [`App`] widget (Flutter's `MaterialApp` equivalent) and application metadata.
//!
//! Configures the active [`ThemeData`] (`theme`, `dark_theme`, `theme_mode`),
//! application `title`, initial `window_size`, custom `fonts`, close-confirmation hook,
//! and debug `perf_monitor` toggle.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use crate::render::Size;
use crate::signal::Signal;
use crate::theme::{Theme, ThemeData};
use crate::{Context, Element, Widget, ui};

/// Selects which theme [`App`] applies to its subtree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
  #[default]
  Light,
  Dark,
  /// Follows the operating system / browser color scheme (`WindowEvent::ThemeChanged` or
  /// `prefers-color-scheme: dark`).
  System,
}

/// Mouse cursor icon requested by widgets or pointer regions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorIcon {
  #[default]
  Default,
  Pointer,
  Text,
  Grab,
  Grabbing,
  Move,
  NotAllowed,
  Crosshair,
  ResizeNs,
  ResizeEw,
  ResizeNwse,
  ResizeNesw,
  Wait,
  Progress,
}

/// Callback invoked when the user requests to close the application window.
/// Return `true` to allow closing, or `false` to veto and keep the window open.
#[derive(Clone)]
pub struct CloseHandler(Rc<dyn Fn() -> bool>);

impl CloseHandler {
  pub fn allow_close(&self) -> bool {
    (self.0)()
  }
}

impl<F: Fn() -> bool + 'static> From<F> for CloseHandler {
  fn from(f: F) -> Self {
    CloseHandler(Rc::new(f))
  }
}

thread_local! {
  static APP_TITLE: RefCell<String> = const { RefCell::new(String::new()) };
  static APP_WINDOW_SIZE: Cell<Option<Size>> = const { Cell::new(None) };
  static APP_MAX_FPS: Cell<Option<u32>> = const { Cell::new(None) };
  static SYSTEM_DARK_MODE: Signal<bool> = Signal::new(false);
  static CURSOR_ICON: Cell<CursorIcon> = const { Cell::new(CursorIcon::Default) };
  static HOVER_CURSOR_ICON: Cell<Option<CursorIcon>> = const { Cell::new(None) };
  static CLOSE_HANDLER: RefCell<Option<CloseHandler>> = const { RefCell::new(None) };
  static APP_FONTS: RefCell<Vec<Arc<[u8]>>> = const { RefCell::new(Vec::new()) };
  static APP_FONTS_GENERATION: Cell<u64> = const { Cell::new(0) };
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

/// Updates the host-reported OS / browser dark-mode preference.
/// When [`App::theme_mode`] is [`ThemeMode::System`], changing this rebuilds the theme.
pub fn set_system_dark_mode(dark: bool) {
  SYSTEM_DARK_MODE.with(|s| s.set(dark));
}

/// Returns the current host-reported dark-mode preference (subscribes the current observer).
pub fn is_system_dark_mode() -> bool {
  SYSTEM_DARK_MODE.with(|s| s.get())
}

/// Sets the cursor icon requested for the current pointer position.
pub fn set_cursor_icon(icon: CursorIcon) {
  CURSOR_ICON.with(|c| c.set(icon));
}

/// Exchanges this window's hover cursor with `other` (see `window`).
pub(crate) fn swap_window_state(other: &mut Option<CursorIcon>) {
  HOVER_CURSOR_ICON.with(|c| {
    let mine = c.replace(*other);
    *other = mine;
  });
}

pub(crate) fn begin_hover_cursor_frame() {
  HOVER_CURSOR_ICON.with(|c| c.set(None));
}

pub(crate) fn set_hover_cursor_icon(icon: CursorIcon) {
  HOVER_CURSOR_ICON.with(|c| c.set(Some(icon)));
}

/// Returns the currently requested [`CursorIcon`]: a running drag's, else the pointer
/// region's under the pointer, else a hovered widget's, else the one set with
/// [`set_cursor_icon`].
pub fn current_cursor_icon() -> CursorIcon {
  crate::drag::cursor()
    .or_else(crate::pointer::region_cursor)
    .or_else(|| HOVER_CURSOR_ICON.with(Cell::get))
    .unwrap_or_else(|| CURSOR_ICON.with(Cell::get))
}

/// Returns the initial window size configured on [`App`], if any.
pub fn current_window_size() -> Option<Size> {
  APP_WINDOW_SIZE.with(Cell::get)
}

/// Checks the active [`App::on_close_requested`] hook; returns `true` if closing is allowed.
pub fn allow_window_close() -> bool {
  CLOSE_HANDLER.with(|h| h.borrow().as_ref().is_none_or(CloseHandler::allow_close))
}

/// Returns all custom fonts registered via [`App::fonts`] alongside a monotonic generation counter.
pub fn registered_app_fonts() -> (u64, Vec<Arc<[u8]>>) {
  let generation = APP_FONTS_GENERATION.with(Cell::get);
  let fonts = APP_FONTS.with(|f| f.borrow().clone());
  (generation, fonts)
}

fn sync_app_fonts(fonts: &[Arc<[u8]>]) {
  APP_FONTS.with(|store| {
    let mut store = store.borrow_mut();
    let mut added = false;
    for font in fonts {
      if !store.iter().any(|existing| Arc::ptr_eq(existing, font)) {
        store.push(Arc::clone(font));
        added = true;
      }
    }
    if added {
      APP_FONTS_GENERATION.with(|g| g.set(g.get() + 1));
    }
  });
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

#[cfg(debug_assertions)]
pub fn toggle_perf_monitor_override() {
  let next = !is_perf_monitor_enabled();
  PERF_MONITOR_OVERRIDE.with(|o| o.set(Some(next)));
}

#[cfg(debug_assertions)]
pub fn toggle_show_damage_override() {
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

/// Returns the current application / window title.
pub fn current_app_title() -> String {
  APP_TITLE.with(|t| {
    let s = t.borrow();
    if s.is_empty() { String::from("Lobo App") } else { s.clone() }
  })
}

/// Top-level application widget providing [`ThemeData`] and debug performance monitoring.
///
/// ```
/// # extern crate lobo_core as lobo;
/// use lobo::{App, Context, Node, Text, ThemeData, ThemeMode, ui};
///
/// let app = ui!(App {
///   title: "My App",
///   theme: ThemeData::light(),
///   dark_theme: ThemeData::dark(),
///   theme_mode: ThemeMode::System,
///   perf_monitor: true,
///   home: Text { text: "Hello" },
/// });
/// let _root = Node::mount(app, Context::default());
/// ```
#[derive(Widget)]
#[non_exhaustive]
pub struct App {
  /// Application / window title (updates the window dynamically when rebuilt).
  #[widget(optional)]
  pub title: String,
  /// Initial logical window size (defaults to `1280 x 720` when unset).
  #[widget(optional)]
  pub window_size: Option<Size>,
  /// Custom font files (TTF/OTF/TTC) registered with the UI text shaper and renderer backends.
  #[widget(optional)]
  pub fonts: Vec<Arc<[u8]>>,
  /// Light theme (defaults to [`ThemeData::light`]).
  #[widget(optional)]
  pub theme: Option<ThemeData>,
  /// Dark theme (defaults to [`ThemeData::dark`] when dark mode is active).
  #[widget(optional)]
  pub dark_theme: Option<ThemeData>,
  /// Chooses between `theme`, `dark_theme`, or following the OS/browser (`ThemeMode::System`).
  #[widget(optional)]
  pub theme_mode: ThemeMode,
  /// Optional hook invoked when the window close button is pressed; return `false` to veto close.
  #[widget(optional)]
  pub on_close_requested: Option<CloseHandler>,
  /// Turns on the separate-renderer performance overlay in debug builds.
  /// Completely stripped out in release builds.
  #[widget(optional)]
  pub perf_monitor: bool,
  /// Highlights redrawn damage regions on screen in debug builds (also toggleable with `F4`).
  /// Completely stripped out in release builds.
  #[widget(optional)]
  pub show_damage: bool,
  /// The window's title bar; `TitleBarStyle::Transparent` puts the content under it on
  /// macOS so the app can draw its own (see [`crate::WindowTitleBar`]). Read when the window
  /// is created.
  #[widget(optional)]
  pub title_bar: crate::TitleBarStyle,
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
      ThemeMode::System => {
        if is_system_dark_mode() {
          self.dark_theme.clone().unwrap_or_else(ThemeData::dark)
        } else {
          self.theme.clone().unwrap_or_else(ThemeData::light)
        }
      }
    }
  }
}

impl Element for App {
  fn build(&self, _context: &Context) -> Option<Widget> {
    set_app_title(&self.title);
    APP_WINDOW_SIZE.with(|s| s.set(self.window_size));
    CLOSE_HANDLER.with(|h| *h.borrow_mut() = self.on_close_requested.clone());
    if !self.fonts.is_empty() {
      sync_app_fonts(&self.fonts);
    }
    set_perf_monitor_enabled(self.perf_monitor);
    set_show_damage_enabled(self.show_damage);
    set_app_max_fps(self.max_fps);
    crate::window_chrome::set_title_bar_style(self.title_bar);
    let data = self.resolved_theme();
    Some(ui!(Theme {
      data,
      child: crate::Overlay { child: crate::ScaffoldMessenger { child: self.home.clone() } },
    }))
  }
}

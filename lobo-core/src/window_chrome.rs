//! A title bar drawn by the app.
//!
//! With `App { title_bar: TitleBarStyle::Transparent }` the window content reaches the top
//! edge on macOS: the system title bar becomes transparent, its title is hidden, and only the
//! traffic-light buttons stay, over the app's own top bar ([`WindowTitleBar`]). Elsewhere the
//! window keeps its usual frame and [`WindowTitleBar`] is a plain bar.
//!
//! The host (lobo's winit runner) reads the style when it creates the window, and after each
//! press takes the window requests [`WindowTitleBar`] made ([`take_window_action`]):
//! start a window drag, or zoom.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Color, Offset, Rect, Size};
use crate::{Container, Element, Expanded, PointerEvent, Row, Signal, SizedBox, Widget, ui};

/// How the window's title bar looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitleBarStyle {
  /// The platform's title bar.
  #[default]
  Standard,
  /// macOS: content under a transparent title bar with only the traffic lights (draw your
  /// own bar with [`WindowTitleBar`]). Other platforms: the same as `Standard`.
  Transparent,
}

/// What a press on a [`WindowTitleBar`] asks the window to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowAction {
  /// Move the window with the pointer (the press continues as a window drag).
  pub drag: bool,
  /// Zoom (maximize) or restore the window, as a double-click on a title bar does.
  pub zoom: bool,
}

/// Width the macOS traffic lights take at the left of a transparent title bar.
const TRAFFIC_LIGHTS: f32 = 78.0;
/// Height of the macOS title bar the traffic lights are centered in.
const MAC_TITLE_BAR: f32 = 28.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

thread_local! {
  static STYLE: Cell<TitleBarStyle> = const { Cell::new(TitleBarStyle::Standard) };
  static REQUEST: Cell<WindowAction> = const { Cell::new(WindowAction { drag: false, zoom: false }) };
  /// Set by the host: a real window whose buttons overlap the content. A signal, since
  /// the window is created after the first build: title bars rebuild with the room.
  static HOSTED: Signal<bool> = Signal::new(false);
  /// Full screen hides the traffic lights; [`WindowTitleBar`] rebuilds when it changes.
  static FULLSCREEN: Signal<bool> = Signal::new(false);
}

pub(crate) fn set_title_bar_style(style: TitleBarStyle) {
  STYLE.with(|s| s.set(style));
}

/// The style set on [`crate::App`], read by the host when it creates the window.
pub fn current_title_bar_style() -> TitleBarStyle {
  STYLE.with(Cell::get)
}

/// Called by the host once its window uses [`current_title_bar_style`]; until then (tests,
/// headless rendering) no room is kept for window buttons.
pub fn set_title_bar_hosted(hosted: bool) {
  HOSTED.with(|h| {
    if h.peek() != hosted {
      h.set(hosted);
    }
  });
}

/// Called by the host when the window enters or leaves full screen.
pub fn set_window_fullscreen(fullscreen: bool) {
  FULLSCREEN.with(|f| {
    if f.peek() != fullscreen {
      f.set(fullscreen);
    }
  });
}

/// Asks the host to start moving the window with the pointer (call from a press).
pub fn start_window_drag() {
  REQUEST.with(|r| r.set(WindowAction { drag: true, ..r.get() }));
}

/// Asks the host to zoom or restore the window.
pub fn toggle_window_zoom() {
  REQUEST.with(|r| r.set(WindowAction { zoom: true, ..r.get() }));
}

/// The requests made since the last call, clearing them (for the host).
pub fn take_window_action() -> WindowAction {
  REQUEST.with(|r| r.replace(WindowAction::default()))
}

/// Room the window's own buttons take inside the content, and the height of the bar they
/// sit in; zero when they do not overlap the content.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TitleBarInsets {
  pub leading: f32,
  pub height: f32,
}

/// The insets for the current style and platform. Subscribes the caller to full-screen
/// changes when read in `build`.
pub fn title_bar_insets() -> TitleBarInsets {
  // Both read (and subscribed to) before anything can short-circuit.
  let fullscreen = FULLSCREEN.with(Signal::get);
  let hosted = HOSTED.with(Signal::get);
  let overlaps = cfg!(target_os = "macos")
    && current_title_bar_style() == TitleBarStyle::Transparent
    && hosted
    && !fullscreen;
  if overlaps {
    TitleBarInsets { leading: TRAFFIC_LIGHTS, height: MAC_TITLE_BAR }
  } else {
    TitleBarInsets::default()
  }
}

/// The app's own title bar: a bar of `height` whose empty parts move the window when
/// dragged and zoom it when double-clicked. On macOS with [`TitleBarStyle::Transparent`] it
/// starts after the traffic lights. Put buttons and text in `child`; they get their own
/// presses.
#[derive(crate::Widget)]
#[non_exhaustive]
pub struct WindowTitleBar {
  pub child: Widget,
  /// Bar height; unset is 30 px when it holds the macOS traffic lights, else 36 px.
  #[widget(optional)]
  pub height: Option<f32>,
  #[widget(optional)]
  pub color: Option<Color>,
  /// Extra space before `child`, after the window buttons.
  #[widget(optional)]
  pub leading: f32,
}

impl Element for WindowTitleBar {
  fn build(&self, _cx: &crate::Context) -> Option<Widget> {
    let insets = title_bar_insets();
    let height = self.height.unwrap_or(if insets.height > 0.0 { 30.0 } else { 36.0 });
    let bar = ui!(Row {
      children: [
        SizedBox { width: insets.leading + self.leading },
        Expanded { child: self.child.clone() }
      ],
    });
    let bar = match self.color {
      Some(color) => ui!(Container { height: height, color: color, child: bar }),
      None => ui!(Container { height: height, child: bar }),
    };
    Some(Widget::from(DragArea { child: bar }))
  }
}

/// Registers its whole area as a window-drag region under its child.
struct DragArea {
  child: Widget,
}

#[derive(Default)]
struct DragState {
  region: Option<u64>,
  last_press: Rc<Cell<Option<(Instant, Offset)>>>,
}

impl Element for DragArea {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = cx.layout_child(0, constraints);
    cx.place_child(0, Offset::ZERO);
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<DragState>();
    let (id, last) = {
      let mut s = state.borrow_mut();
      (*s.region.get_or_insert_with(crate::pointer::alloc_region_id), s.last_press.clone())
    };
    // Registered before the children, so their buttons, registered later, are on top.
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| {
        let Some(pos) = ev.is_primary_down() else { return false };
        // Buttons in the bar are focus targets, which lobo hit-tests after regions: leave
        // their presses alone.
        if crate::pointer::focus_target_at(pos) {
          return false;
        }
        let now = Instant::now();
        let double = last.get().is_some_and(|(at, p)| {
          now.duration_since(at) < DOUBLE_CLICK
            && (p.x - pos.x).abs() < 4.0
            && (p.y - pos.y).abs() < 4.0
        });
        if double {
          last.set(None);
          toggle_window_zoom();
        } else {
          last.set(Some((now, pos)));
          start_window_drag();
        }
        true
      }),
    );
    cx.paint_children();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn insets_only_for_a_hosted_transparent_mac_window_out_of_full_screen() {
    set_title_bar_style(TitleBarStyle::Standard);
    set_title_bar_hosted(true);
    assert_eq!(title_bar_insets(), TitleBarInsets::default());
    set_title_bar_style(TitleBarStyle::Transparent);
    let mac = TitleBarInsets { leading: TRAFFIC_LIGHTS, height: MAC_TITLE_BAR };
    let expect = if cfg!(target_os = "macos") { mac } else { TitleBarInsets::default() };
    assert_eq!(title_bar_insets(), expect);
    set_window_fullscreen(true);
    assert_eq!(title_bar_insets(), TitleBarInsets::default());
    set_window_fullscreen(false);
    set_title_bar_hosted(false);
    assert_eq!(title_bar_insets(), TitleBarInsets::default());
    set_title_bar_style(TitleBarStyle::Standard);
  }

  #[test]
  fn requests_are_taken_once() {
    start_window_drag();
    toggle_window_zoom();
    assert_eq!(take_window_action(), WindowAction { drag: true, zoom: true });
    assert_eq!(take_window_action(), WindowAction::default());
  }
}

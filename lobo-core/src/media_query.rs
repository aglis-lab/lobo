//! Viewport metrics, safe-area insets, keyboard `view_insets`, and [`SafeArea`].
//!
//! Mirrors Flutter's `MediaQuery` and `SafeArea` so layouts adapt cleanly across desktop,
//! web, iOS notch/Dynamic Island/home indicator, Android cutouts/system bars, and soft keyboards.

use std::cell::RefCell;
use std::rc::Rc;

use anymap3::AnyMap;

use crate::layout::{Constraints, LayoutCx};
use crate::render::{Offset, Size};
use crate::{Context, Element, NodeCx, Padding, Signal, Widget};

/// Screen metrics and platform environment invariants available to widgets via [`MediaQuery::of`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaQueryData {
  /// Logical viewport size in dp.
  pub size: Size,
  /// Physical pixels per logical pixel (HiDPI / Retina scale).
  pub device_pixel_ratio: f32,
  /// System-obstructed safe-area insets (status bar, notch, home indicator, navigation bar).
  pub padding: Padding,
  /// Transient UI intrusions such as an on-screen soft keyboard (`bottom`).
  pub view_insets: Padding,
  /// Whether the host platform currently prefers dark mode.
  pub dark_mode: bool,
  /// Whether an assistive technology / screen reader is active.
  pub accessible_navigation: bool,
  /// Whether the user requested reduced motion / disabled animations.
  pub disable_animations: bool,
}

impl Default for MediaQueryData {
  fn default() -> Self {
    MediaQueryData {
      size: Size::new(1280.0, 720.0),
      device_pixel_ratio: 1.0,
      padding: Padding::ZERO,
      view_insets: Padding::ZERO,
      dark_mode: false,
      accessible_navigation: false,
      disable_animations: false,
    }
  }
}

thread_local! {
  static HOST_MEDIA_QUERY: RefCell<Signal<MediaQueryData>> =
    RefCell::new(Signal::new(MediaQueryData::default()));
}

/// Exchanges this window's media query signal with `other` (see `window`).
pub(crate) fn swap_window_state(other: &mut Signal<MediaQueryData>) {
  HOST_MEDIA_QUERY.with(|m| std::mem::swap(&mut *m.borrow_mut(), other));
}

/// Returns the current host [`MediaQueryData`], subscribing the caller if inside a reactive build.
pub fn host_media_query() -> MediaQueryData {
  HOST_MEDIA_QUERY.with(|m| m.borrow().get())
}

/// Peeks the current host [`MediaQueryData`] without subscribing.
pub fn peek_host_media_query() -> MediaQueryData {
  HOST_MEDIA_QUERY.with(|m| m.borrow().peek())
}

/// Replaces the host [`MediaQueryData`] (used by [`crate::Engine`] and tests).
pub fn set_host_media_query(data: MediaQueryData) {
  HOST_MEDIA_QUERY.with(|m| m.borrow().set(data));
}

pub(crate) fn update_host_media_query(f: impl FnOnce(&mut MediaQueryData)) {
  HOST_MEDIA_QUERY.with(|m| {
    let sig = m.borrow();
    let mut next = sig.peek();
    f(&mut next);
    if next != sig.peek() {
      sig.set(next);
    }
  });
}

/// Supplies [`MediaQueryData`] to its subtree (Flutter's `MediaQuery`).
#[derive(Widget)]
#[non_exhaustive]
pub struct MediaQuery {
  pub data: MediaQueryData,
  pub child: Widget,
}

impl MediaQuery {
  /// Returns the nearest enclosing [`MediaQuery`] data, or the live host viewport metrics.
  pub fn of(context: &Context) -> MediaQueryData {
    context.try_read::<MediaQueryData>().map_or_else(host_media_query, |d| *d)
  }
}

impl Element for MediaQuery {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let mut values = AnyMap::new();
    values.insert(Rc::new(self.data));
    Some(cx.context().with_scope(values))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(self.child.clone())
  }
}

/// Insets its `child` to avoid OS intrusions (notch, status bar, home indicator, system bars).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct SafeArea {
  /// Avoid left safe-area inset (default `true`).
  #[widget(optional)]
  pub left: Option<bool>,
  /// Avoid top safe-area inset (default `true`).
  #[widget(optional)]
  pub top: Option<bool>,
  /// Avoid right safe-area inset (default `true`).
  #[widget(optional)]
  pub right: Option<bool>,
  /// Avoid bottom safe-area inset (default `true`).
  #[widget(optional)]
  pub bottom: Option<bool>,
  /// Minimum padding applied on each edge even when safe-area insets are 0.
  #[widget(optional)]
  pub minimum: Padding,
  pub child: Widget,
}

impl Element for SafeArea {
  fn build(&self, context: &Context) -> Option<Widget> {
    let mq = MediaQuery::of(context);
    let pad = Padding {
      left: if self.left.unwrap_or(true) {
        mq.padding.left.max(self.minimum.left)
      } else {
        self.minimum.left
      },
      top: if self.top.unwrap_or(true) {
        mq.padding.top.max(self.minimum.top)
      } else {
        self.minimum.top
      },
      right: if self.right.unwrap_or(true) {
        mq.padding.right.max(self.minimum.right)
      } else {
        self.minimum.right
      },
      bottom: if self.bottom.unwrap_or(true) {
        mq.padding.bottom.max(self.minimum.bottom)
      } else {
        self.minimum.bottom
      },
    };
    let child_mq = MediaQueryData {
      padding: Padding {
        left: if self.left.unwrap_or(true) { 0.0 } else { mq.padding.left },
        top: if self.top.unwrap_or(true) { 0.0 } else { mq.padding.top },
        right: if self.right.unwrap_or(true) { 0.0 } else { mq.padding.right },
        bottom: if self.bottom.unwrap_or(true) { 0.0 } else { mq.padding.bottom },
      },
      ..mq
    };
    Some(Widget::from(SafeAreaBox {
      padding: pad,
      child: Widget::from(MediaQuery { data: child_mq, child: self.child.clone() }),
    }))
  }
}

struct SafeAreaBox {
  padding: Padding,
  child: Widget,
}

impl Element for SafeAreaBox {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let inner = constraints.deflate(self.padding);
    let child = cx.layout_child(0, inner);
    cx.place_child(0, Offset::new(self.padding.left, self.padding.top));
    constraints.constrain(Size::new(
      child.width + self.padding.horizontal(),
      child.height + self.padding.vertical(),
    ))
  }
}

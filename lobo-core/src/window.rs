//! Several windows on one UI thread.
//!
//! Each [`Engine`](crate::Engine) drives one window's tree. The input and frame state of a
//! window (pointer regions, Tab order, key listeners and focus, IME target, hover cursor,
//! drop targets, semantics, media query) lives in thread-locals; when another engine runs,
//! it [`activate`]s its own copy. One engine never swaps anything. The drag session is
//! shared, so a drag can move from one window to another.
//!
//! An app asks for more windows with [`SecondaryWindow`]: while it is mounted, a host that
//! supports it ([`multi_window_supported`]) opens an OS window running its `child`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};

use crate::accessibility::A11yFrameState;
use crate::app::CursorIcon;
use crate::drag::DropHandler;
use crate::layout::{Constraints, LayoutCx, PaintCx, focus};
use crate::media_query::MediaQueryData;
use crate::pointer::PointerState;
use crate::render::{Offset, Rect, Size};
use crate::text_edit::ImeGlobalState;
use crate::widget::EventRegistration;
use crate::{Callback, Element, NodeCx, Signal, ValueChanged, Widget};

/// What one window keeps while another window's engine runs.
#[derive(Default)]
pub(crate) struct WindowState {
  pointer: PointerState,
  raw_input: crate::raw_input::RawInputState,
  focus: focus::State,
  ime: ImeGlobalState,
  a11y: A11yFrameState,
  listeners: Vec<EventRegistration>,
  focused: Option<String>,
  hover_cursor: Option<CursorIcon>,
  drop_targets: Vec<(Rect, DropHandler)>,
  media: Signal<MediaQueryData>,
  heroes: HashMap<String, Rect>,
  origin: Offset,
}

impl WindowState {
  /// Exchanges every field with the thread's current state.
  fn swap(&mut self) {
    crate::pointer::swap_window_state(&mut self.pointer);
    crate::raw_input::swap_window_state(&mut self.raw_input);
    focus::swap_window_state(&mut self.focus);
    crate::text_edit::swap_window_state(&mut self.ime);
    crate::accessibility::swap_window_state(&mut self.a11y);
    crate::widget::swap_window_state(&mut self.listeners, &mut self.focused);
    crate::app::swap_window_state(&mut self.hover_cursor);
    crate::drag::swap_window_state(&mut self.drop_targets);
    crate::media_query::swap_window_state(&mut self.media);
    crate::navigator::swap_window_state(&mut self.heroes);
    ORIGIN.with(|o| {
      let mine = o.replace(self.origin);
      self.origin = mine;
    });
  }
}

/// No engine has run yet: the first one keeps the thread's state as its own.
const NONE: u64 = 0;

thread_local! {
  static ACTIVE: Cell<u64> = const { Cell::new(NONE) };
  /// The active engine was dropped: its state is thrown away, not kept.
  static ACTIVE_RETIRED: Cell<bool> = const { Cell::new(false) };
  static PARKED: RefCell<HashMap<u64, WindowState>> = RefCell::new(HashMap::new());
  static NEXT_ENGINE: Cell<u64> = const { Cell::new(NONE) };
  static ORIGIN: Cell<Offset> = const { Cell::new(Offset::new(0.0, 0.0)) };
  static SUPPORTED: Cell<bool> = const { Cell::new(false) };
  static REQUESTS: RefCell<(u64, BTreeMap<u64, WindowRequest>)> =
    const { RefCell::new((0, BTreeMap::new())) };
}

/// A new engine id.
pub(crate) fn new_engine_id() -> u64 {
  NEXT_ENGINE.with(|n| {
    n.set(n.get() + 1);
    n.get()
  })
}

/// Makes the window state of engine `id` the thread's current state.
pub(crate) fn activate(id: u64) {
  let active = ACTIVE.with(Cell::get);
  if active == id {
    return;
  }
  ACTIVE.with(|a| a.set(id));
  if active == NONE {
    return;
  }
  let mut state = PARKED.with(|p| p.borrow_mut().remove(&id)).unwrap_or_default();
  state.swap();
  // `state` now holds the previously active window's state.
  if !ACTIVE_RETIRED.with(|r| r.replace(false)) {
    PARKED.with(|p| p.borrow_mut().insert(active, state));
  }
}

/// Engine `id` is going away: its state is current while its tree unmounts, then dropped.
pub(crate) fn retire(id: u64) {
  activate(id);
  ACTIVE_RETIRED.with(|r| r.set(true));
}

/// The engine whose window state is current.
pub(crate) fn current() -> u64 {
  ACTIVE.with(Cell::get)
}

/// Where the current window's content starts on the screen, in logical px (set by hosts
/// with several windows; zero otherwise).
pub fn window_origin() -> Offset {
  ORIGIN.with(Cell::get)
}

pub(crate) fn set_window_origin(origin: Offset) {
  ORIGIN.with(|o| o.set(origin));
}

/// Whether the host opens [`SecondaryWindow`]s (desktop). Where it doesn't (web, mobile),
/// apps show that content inside the main window instead.
pub fn multi_window_supported() -> bool {
  SUPPORTED.with(Cell::get)
}

/// Called by hosts that open [`SecondaryWindow`]s.
pub fn set_multi_window_supported(supported: bool) {
  SUPPORTED.with(|s| s.set(supported));
}

/// A window a [`SecondaryWindow`] asks the host for.
#[derive(Clone)]
pub struct WindowRequest {
  pub id: u64,
  pub title: String,
  /// Position on the screen and size, in logical px.
  pub rect: Rect,
  /// The window's content; the host mounts it in the window's own tree.
  pub child: Widget,
  /// Called with the new screen rect when the user moves or resizes the window.
  pub on_change: Option<ValueChanged<Rect>>,
  /// Called when the user closes the window (the app then unmounts its request).
  pub on_close: Option<Callback>,
}

/// The windows asked for now, with a number that changes whenever they change.
pub fn window_requests() -> (u64, Vec<WindowRequest>) {
  REQUESTS.with(|r| {
    let r = r.borrow();
    (r.0, r.1.values().cloned().collect())
  })
}

fn set_request(id: u64, request: Option<WindowRequest>) {
  REQUESTS.with(|r| {
    let mut r = r.borrow_mut();
    r.0 += 1;
    match request {
      Some(req) => r.1.insert(id, req),
      None => r.1.remove(&id),
    };
  });
  crate::signal::wake();
}

/// Asks the host for a separate OS window running `child`, for as long as this widget is
/// mounted (see [`multi_window_supported`]). It takes no space in its own tree. Each `id`
/// names one window: a rebuild with new fields updates it.
#[derive(Widget)]
#[non_exhaustive]
pub struct SecondaryWindow {
  pub id: u64,
  #[widget(optional)]
  pub title: String,
  /// Position on the screen and size, in logical px.
  pub rect: Rect,
  #[widget(optional)]
  pub on_change: Option<ValueChanged<Rect>>,
  #[widget(optional)]
  pub on_close: Option<Callback>,
  pub child: Widget,
}

#[derive(Default)]
struct Registered(Option<u64>);

impl Element for SecondaryWindow {
  fn attach(&self, cx: &NodeCx) {
    let state = cx.state::<Registered>();
    let previous = state.borrow_mut().0.replace(self.id);
    if let Some(old) = previous.filter(|old| *old != self.id) {
      set_request(old, None);
    }
    set_request(
      self.id,
      Some(WindowRequest {
        id: self.id,
        title: self.title.clone(),
        rect: self.rect,
        child: self.child.clone(),
        on_change: self.on_change.clone(),
        on_close: self.on_close.clone(),
      }),
    );
  }

  fn dispose(&self, cx: &NodeCx) {
    if let Some(id) = cx.state::<Registered>().borrow().0 {
      set_request(id, None);
    }
  }

  fn layout(&self, _cx: &mut LayoutCx, _constraints: Constraints) -> Size {
    Size::ZERO
  }

  fn paint(&self, _cx: &mut PaintCx) {}
}

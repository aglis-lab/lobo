//! Drag and drop. One drag session runs at a time and carries a typed payload. Drop
//! targets are told when a drag enters, moves over, leaves or drops on them; a ghost
//! follows the pointer and the cursor shows the drag.
//!
//! [`Draggable`] and [`DragTarget`] are the widgets. A custom source (a dock tab, a list
//! row) drives a session itself with [`start`], [`update`] and [`finish`] from its pointer
//! handler; Escape or the pointer leaving the window [`cancel`]s it.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use crate::app::CursorIcon;
use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Offset, Rect, Renderer, Size};
use crate::{Callback, Element, PointerEvent, Signal, ValueChanged, Widget};

/// Pointer travel in logical px before a press becomes a drag.
pub const DRAG_THRESHOLD: f32 = 4.0;

/// What is being dragged, and where the pointer is.
#[derive(Clone)]
pub struct DragData {
  payload: Rc<dyn Any>,
  position: Offset,
}

impl DragData {
  /// The payload, if it is a `T`.
  pub fn get<T: 'static>(&self) -> Option<&T> {
    self.payload.downcast_ref()
  }

  /// The pointer position, in logical px.
  pub fn position(&self) -> Offset {
    self.position
  }
}

/// Decides whether a [`DragTarget`] takes a drag.
#[derive(Clone)]
pub struct DragFilter(Rc<dyn Fn(&DragData) -> bool>);

impl<F: Fn(&DragData) -> bool + 'static> From<F> for DragFilter {
  fn from(f: F) -> Self {
    DragFilter(Rc::new(f))
  }
}

struct Session {
  data: DragData,
  ghost: Option<Widget>,
  /// The target under the pointer (possibly in another window than this frame's).
  over: Option<DropHandler>,
  cursor: CursorIcon,
  /// The window the drag started in: only it draws the ghost.
  window: u64,
}

/// A drop target registered by the last painted frame.
#[derive(Clone)]
pub(crate) struct DropHandler {
  id: u64,
  can_accept: Option<DragFilter>,
  /// Without a filter, a target with only the legacy `on_accept` takes `String`s.
  strings_only: bool,
  on_enter: Option<ValueChanged<DragData>>,
  on_move: Option<ValueChanged<DragData>>,
  on_leave: Option<Callback>,
  on_drop: Option<ValueChanged<DragData>>,
  on_accept: Option<ValueChanged<String>>,
}

impl DropHandler {
  fn accepts(&self, data: &DragData) -> bool {
    match &self.can_accept {
      Some(f) => (f.0)(data),
      None => !self.strings_only || data.get::<String>().is_some(),
    }
  }
}

thread_local! {
  static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
  static TARGETS: RefCell<Vec<(Rect, DropHandler)>> = const { RefCell::new(Vec::new()) };
  /// Where the ghost is drawn; read by `DragGhost`, so only it updates as the pointer moves.
  static GHOST_AT: Signal<Option<Offset>> = Signal::new(None);
  static ACTIVE: Signal<bool> = Signal::new(false);
}

/// Starts a drag of `payload` at `pos`, with `ghost` drawn under the pointer (translucent)
/// until it ends. Replaces a running drag.
pub fn start(payload: Rc<dyn Any>, pos: Offset, ghost: Option<Widget>) {
  cancel();
  let data = DragData { payload, position: pos };
  SESSION.with(|s| {
    let window = crate::window::current();
    *s.borrow_mut() =
      Some(Session { data, ghost, over: None, cursor: CursorIcon::Grabbing, window })
  });
  ACTIVE.with(|a| a.set(true));
  update(pos);
}

/// Moves the running drag to `pos`: tells the target under it (the topmost that accepts
/// the payload) and the one it left.
pub fn update(pos: Offset) {
  let Some((data, over)) = SESSION.with(|s| {
    let mut s = s.borrow_mut();
    let s = s.as_mut()?;
    s.data.position = pos;
    Some((s.data.clone(), s.over.clone()))
  }) else {
    return;
  };
  let targets = TARGETS.with(|t| t.borrow().clone());
  let hit = targets.iter().rev().find(|(r, h)| r.contains(pos) && h.accepts(&data)).map(|(_, h)| h);
  if hit.map(|h| h.id) != over.as_ref().map(|h| h.id) {
    SESSION.with(|s| s.borrow_mut().as_mut().map(|s| s.over = hit.cloned()));
    if let Some(cb) = over.and_then(|h| h.on_leave) {
      cb.call();
    }
    if let Some(cb) = hit.and_then(|h| h.on_enter.clone()) {
      cb.call(data.clone());
    }
  }
  if let Some(cb) = hit.and_then(|h| h.on_move.clone()) {
    cb.call(data);
  }
  GHOST_AT.with(|g| g.set(Some(pos)));
}

/// Drops the running drag at `pos` on the target under it. Returns whether a target took
/// it; the drag ends either way.
pub fn finish(pos: Offset) -> bool {
  update(pos);
  let Some(session) = end() else { return false };
  let Some(target) = &session.over else { return false };
  if let Some(cb) = &target.on_drop {
    cb.call(session.data.clone());
  }
  if let (Some(cb), Some(text)) = (&target.on_accept, session.data.get::<String>()) {
    cb.call(text.clone());
  }
  true
}

/// Ends the running drag without dropping it.
pub fn cancel() {
  let Some(session) = end() else { return };
  if let Some(cb) = session.over.and_then(|h| h.on_leave) {
    cb.call();
  }
}

fn end() -> Option<Session> {
  let session = SESSION.with(|s| s.borrow_mut().take())?;
  GHOST_AT.with(|g| g.set(None));
  ACTIVE.with(|a| a.set(false));
  Some(session)
}

/// The running drag, if any.
pub fn current() -> Option<DragData> {
  SESSION.with(|s| s.borrow().as_ref().map(|s| s.data.clone()))
}

/// Whether a drag is running. Read in `build`, `layout` or `paint`, it rebuilds the widget
/// when a drag starts or ends.
pub fn is_active() -> bool {
  ACTIVE.with(|a| a.get())
}

/// The cursor shown while the drag runs (`Grabbing` by default; e.g. `NotAllowed` over a
/// place that refuses it).
pub fn set_cursor(icon: CursorIcon) {
  SESSION.with(|s| s.borrow_mut().as_mut().map(|s| s.cursor = icon));
}

/// The cursor of the running drag; it overrides hover cursors.
pub(crate) fn cursor() -> Option<CursorIcon> {
  SESSION.with(|s| s.borrow().as_ref().map(|s| s.cursor))
}

pub(crate) fn begin_frame() {
  TARGETS.with(|t| t.borrow_mut().clear());
}

/// Exchanges this window's drop targets with `other` (see `window`). The session itself
/// is shared: a drag can go from one window to another.
pub(crate) fn swap_window_state(other: &mut Vec<(Rect, DropHandler)>) {
  TARGETS.with(|t| std::mem::swap(&mut *t.borrow_mut(), other));
}

pub(crate) fn register_target(rect: Rect, handler: DropHandler) {
  TARGETS.with(|t| t.borrow_mut().push((rect, handler)));
}

// ---------------------------------------------------------------------------
// Draggable
// ---------------------------------------------------------------------------

struct DraggableState {
  region_id: Option<u64>,
  pressed_at: Option<Offset>,
  dragging: Signal<bool>,
}

impl Default for DraggableState {
  fn default() -> Self {
    DraggableState { region_id: None, pressed_at: None, dragging: Signal::new(false) }
  }
}

/// Makes `child` draggable, carrying a string `data` payload to any [`DragTarget`]. The
/// drag starts once the pointer moves [`DRAG_THRESHOLD`] px; `feedback` (or the child)
/// follows the pointer meanwhile.
#[derive(Widget)]
#[non_exhaustive]
pub struct Draggable {
  pub data: String,
  #[widget(optional)]
  pub feedback: Option<Widget>,
  #[widget(optional)]
  pub on_drag_started: Option<Callback>,
  #[widget(optional)]
  pub on_drag_end: Option<Callback>,
  pub child: Widget,
}

impl Element for Draggable {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<DraggableState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let dragging = state.borrow().dragging.clone();
    let (data, ghost) = (self.data.clone(), self.feedback.clone().unwrap_or(self.child.clone()));
    let (on_start, on_end) = (self.on_drag_started.clone(), self.on_drag_end.clone());
    let st = state.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| {
        if let Some(pos) = ev.is_primary_down() {
          st.borrow_mut().pressed_at = Some(pos);
          return true;
        }
        let pressed_at = st.borrow().pressed_at;
        if let Some(pos) = ev.is_move()
          && let Some(at) = pressed_at
        {
          if !dragging.peek() && (pos.x - at.x).hypot(pos.y - at.y) >= DRAG_THRESHOLD {
            dragging.set(true);
            start(Rc::new(data.clone()), pos, Some(ghost.clone()));
            if let Some(cb) = &on_start {
              cb.call();
            }
          } else if dragging.peek() {
            update(pos);
          }
          return true;
        }
        let up = ev.is_primary_up();
        if up.is_some() || matches!(ev, PointerEvent::TouchCancel { .. }) {
          st.borrow_mut().pressed_at = None;
          if !dragging.peek() {
            return pressed_at.is_some();
          }
          dragging.set(false);
          match up {
            Some(pos) => {
              finish(pos);
            }
            None => cancel(),
          }
          if let Some(cb) = &on_end {
            cb.call();
          }
          return true;
        }
        false
      }),
    );
    if state.borrow().dragging.get() {
      cx.renderer.push_opacity(0.6);
      cx.paint_children();
      cx.renderer.pop_opacity();
    } else {
      cx.paint_children();
    }
  }
}

// ---------------------------------------------------------------------------
// DragTarget
// ---------------------------------------------------------------------------

#[derive(Default)]
struct DragTargetState {
  id: Option<u64>,
}

/// Receives drags over its bounds: `on_enter` / `on_move` / `on_leave` while a drag it
/// accepts (`can_accept`, everything by default) is over it, then `on_drop`. The legacy
/// `on_accept` receives a dropped [`Draggable`]'s string.
#[derive(Widget)]
#[non_exhaustive]
pub struct DragTarget {
  #[widget(optional)]
  pub on_accept: Option<ValueChanged<String>>,
  #[widget(optional)]
  pub can_accept: Option<DragFilter>,
  #[widget(optional)]
  pub on_enter: Option<ValueChanged<DragData>>,
  #[widget(optional)]
  pub on_move: Option<ValueChanged<DragData>>,
  #[widget(optional)]
  pub on_leave: Option<Callback>,
  #[widget(optional)]
  pub on_drop: Option<ValueChanged<DragData>>,
  pub child: Widget,
}

impl Element for DragTarget {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<DragTargetState>();
    let id = *state.borrow_mut().id.get_or_insert_with(crate::pointer::alloc_region_id);
    cx.register_drop_target(DropHandler {
      id,
      can_accept: self.can_accept.clone(),
      strings_only: self.on_accept.is_some() && self.on_drop.is_none(),
      on_enter: self.on_enter.clone(),
      on_move: self.on_move.clone(),
      on_leave: self.on_leave.clone(),
      on_drop: self.on_drop.clone(),
      on_accept: self.on_accept.clone(),
    });
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// Ghost
// ---------------------------------------------------------------------------

/// Draws the running drag's ghost under the pointer. `Overlay` puts one above everything.
pub(crate) struct DragGhost;

/// Ghost offset from the pointer, so it doesn't hide what is under it.
const GHOST_OFFSET: Offset = Offset::new(12.0, 12.0);

impl Element for DragGhost {
  fn children(&self) -> Vec<Widget> {
    let here = crate::window::current();
    SESSION
      .with(|s| s.borrow().as_ref().filter(|s| s.window == here).and_then(|s| s.ghost.clone()))
      .into_iter()
      .collect()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    // Read here so a pointer move re-runs only this (relayout boundary) node.
    let at = GHOST_AT.with(|g| g.get());
    if cx.child_count() > 0 {
      cx.layout_child(0, Constraints::loose(constraints.biggest()));
      cx.place_child(0, at.unwrap_or(Offset::ZERO) + GHOST_OFFSET);
    }
    constraints.biggest()
  }

  fn paint(&self, cx: &mut PaintCx) {
    if cx.child_count() > 0 && GHOST_AT.with(|g| g.get()).is_some() {
      cx.renderer.push_opacity(0.6);
      cx.paint_children();
      cx.renderer.pop_opacity();
    }
  }

  fn is_relayout_boundary(&self, constraints: Constraints) -> bool {
    constraints.min_width == constraints.max_width
      && constraints.min_height == constraints.max_height
  }
}

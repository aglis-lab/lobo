//! Pointer, mouse, and multi-touch input: hit-testing, click-to-focus, hover/press states,
//! touch tap-vs-scroll disambiguation, scroll, and [`GestureDetector`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::app::CursorIcon;
use crate::layout::{Constraints, LayoutCx, PaintCx, focus};
use crate::render::{Offset, Rect, Size};
use crate::signal::wake;
use crate::{
  Callback, Element, EventKey, ValueChanged, Widget, dispatch_event, global_events, keys,
};

/// Minimum finger travel in logical pixels before a touch becomes a drag/scroll instead of a tap.
pub const TOUCH_SLOP: f32 = 8.0;

/// Unique identifier for an active pointer or touch finger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PointerId(pub u64);

impl PointerId {
  /// Reserved identifier for the primary mouse cursor.
  pub const MOUSE: PointerId = PointerId(0);
}

/// Physical input device kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PointerKind {
  #[default]
  Mouse,
  Touch,
  Pen,
}

/// Mouse / pointer button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerButton {
  Primary,
  Secondary,
  Middle,
}

/// Logical-pixel pointer or touch event delivered to [`dispatch_pointer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerEvent {
  Move(Offset),
  Down {
    pos: Offset,
    button: PointerButton,
  },
  Up {
    pos: Offset,
    button: PointerButton,
  },
  /// Scroll deltas in logical pixels (positive `delta_y` = scroll down, positive `delta_x` =
  /// scroll right). A plain mouse wheel sends `delta_x: 0.0`.
  Scroll {
    pos: Offset,
    delta_x: f32,
    delta_y: f32,
  },
  Leave,
  /// Touch finger pressed down.
  TouchDown {
    id: PointerId,
    pos: Offset,
  },
  /// Touch finger moved.
  TouchMove {
    id: PointerId,
    pos: Offset,
  },
  /// Touch finger lifted.
  TouchUp {
    id: PointerId,
    pos: Offset,
  },
  /// Touch finger cancelled by the OS (e.g. incoming gesture / call / window lost focus).
  TouchCancel {
    id: PointerId,
  },
}

impl PointerEvent {
  /// Logical position carried by this event, if any.
  pub fn position(&self) -> Option<Offset> {
    match *self {
      PointerEvent::Move(p)
      | PointerEvent::Down { pos: p, .. }
      | PointerEvent::Up { pos: p, .. }
      | PointerEvent::Scroll { pos: p, .. }
      | PointerEvent::TouchDown { pos: p, .. }
      | PointerEvent::TouchMove { pos: p, .. }
      | PointerEvent::TouchUp { pos: p, .. } => Some(p),
      PointerEvent::Leave | PointerEvent::TouchCancel { .. } => None,
    }
  }

  /// Pointer identifier for this event (`PointerId::MOUSE` for mouse events).
  pub fn pointer_id(&self) -> PointerId {
    match *self {
      PointerEvent::TouchDown { id, .. }
      | PointerEvent::TouchMove { id, .. }
      | PointerEvent::TouchUp { id, .. }
      | PointerEvent::TouchCancel { id } => id,
      _ => PointerId::MOUSE,
    }
  }

  /// Device kind for this event.
  pub fn kind(&self) -> PointerKind {
    match *self {
      PointerEvent::TouchDown { .. }
      | PointerEvent::TouchMove { .. }
      | PointerEvent::TouchUp { .. }
      | PointerEvent::TouchCancel { .. } => PointerKind::Touch,
      _ => PointerKind::Mouse,
    }
  }

  /// Returns the position if this event is a primary mouse press or touch-down.
  pub fn is_primary_down(&self) -> Option<Offset> {
    match *self {
      PointerEvent::Down { pos, button: PointerButton::Primary }
      | PointerEvent::TouchDown { pos, .. } => Some(pos),
      _ => None,
    }
  }

  /// Returns the position if this event is a primary mouse release or touch-up.
  pub fn is_primary_up(&self) -> Option<Offset> {
    match *self {
      PointerEvent::Up { pos, button: PointerButton::Primary }
      | PointerEvent::TouchUp { pos, .. } => Some(pos),
      _ => None,
    }
  }

  /// Returns the position if this event is a mouse move or touch move.
  pub fn is_move(&self) -> Option<Offset> {
    match *self {
      PointerEvent::Move(pos) | PointerEvent::TouchMove { pos, .. } => Some(pos),
      _ => None,
    }
  }
}

/// Callback invoked when a pointer event hits a registered region.
/// Returns `true` if handled (stops propagation to widgets behind it).
pub type PointerCallback = Rc<dyn Fn(&PointerEvent, Rect) -> bool>;

/// How a region takes part in drag selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DragRole {
  #[default]
  None,
  /// Only taps (a `GestureDetector` without `on_drag`): once a press on it moves
  /// [`DRAG_THRESHOLD`](crate::DRAG_THRESHOLD) px, a `Claims` region under the press
  /// takes the pointer, and this region gets `TouchCancel` instead of the release.
  Yields,
  /// Takes drags that start on a `Yields` region inside it (a `SelectionArea`).
  Claims,
}

#[derive(Clone)]
pub(crate) struct PointerRegion {
  pub(crate) id: u64,
  pub(crate) rect: Rect,
  pub(crate) handler: PointerCallback,
  /// Shown while the pointer is over the region (or the region has captured it).
  pub(crate) cursor: Option<CursorIcon>,
  pub(crate) role: DragRole,
}

#[derive(Clone)]
struct FocusTarget {
  id: String,
  rect: Rect,
  /// When `false` (e.g. `TextField`), clicking focuses the widget without firing Enter/activate.
  activate_on_click: bool,
}

#[derive(Clone)]
struct ActiveTouch {
  start: Offset,
  captured_region: Option<u64>,
  pressed_focus: Option<String>,
  slop_exceeded: bool,
}

#[derive(Default)]
pub(crate) struct PointerState {
  /// Focusable widgets in paint order (last = topmost).
  focus_targets: Vec<FocusTarget>,
  /// While a modal is painted (dialog, scrim): how many regions and focus targets were
  /// painted before it. Presses never reach those.
  region_floor: usize,
  focus_floor: usize,
  /// Custom pointer regions (sliders, scroll views, `GestureDetector`) in paint order.
  regions: Vec<PointerRegion>,
  /// Currently hovered focus id.
  hovered_focus: Option<String>,
  /// Currently pressed focus id (primary mouse button held down).
  pressed_focus: Option<String>,
  /// Currently captured custom region id (while primary mouse button is held down).
  captured_region: Option<u64>,
  /// The region that took a secondary or middle press: it gets moves and that button's
  /// release until the button goes up, even outside its rect or the window.
  button_capture: Option<(PointerButton, u64)>,
  /// Active simultaneous touches keyed by `PointerId`.
  touches: HashMap<PointerId, ActiveTouch>,
  /// Last known pointer position in logical pixels.
  last_pos: Option<Offset>,
  /// Where the primary button went down on a `DragRole::Yields` region, until the
  /// press turns into a drag or ends.
  press_origin: Option<Offset>,
}

impl PointerState {
  /// The region holding the pointer: the primary press's, else a secondary / middle one's.
  fn captured_id(&self) -> Option<u64> {
    self.captured_region.or(self.button_capture.map(|(_, id)| id))
  }
}

thread_local! {
  static STATE: RefCell<PointerState> = RefCell::new(PointerState::default());
  /// Shared by every window, so region (and drop target) ids are unique across them.
  static NEXT_REGION_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub(crate) fn alloc_region_id() -> u64 {
  NEXT_REGION_ID.with(|n| {
    n.set(n.get() + 1);
    n.get()
  })
}

/// Exchanges this window's pointer state with `other` (see `window`).
pub(crate) fn swap_window_state(other: &mut PointerState) {
  STATE.with(|s| std::mem::swap(&mut *s.borrow_mut(), other));
}

pub(crate) fn begin_frame() {
  STATE.with(|s| {
    let mut s = s.borrow_mut();
    s.focus_targets.clear();
    s.regions.clear();
    s.region_floor = 0;
    s.focus_floor = 0;
  });
}

/// A modal is painted here: what was painted so far no longer gets presses.
pub(crate) fn mark_modal_floor() {
  STATE.with(|s| {
    let mut s = s.borrow_mut();
    s.region_floor = s.regions.len();
    s.focus_floor = s.focus_targets.len();
  });
}

pub(crate) fn register_focus_target(id: &str, rect: Rect, activate_on_click: bool) {
  STATE.with(|s| {
    s.borrow_mut().focus_targets.push(FocusTarget { id: id.to_string(), rect, activate_on_click });
  });
}

pub(crate) fn register_region(region: PointerRegion) {
  STATE.with(|s| {
    s.borrow_mut().regions.push(region);
  });
}

/// Whether the focusable widget with `id` is currently hovered by the pointer.
pub(crate) fn is_focus_hovered(id: &str) -> bool {
  STATE.with(|s| s.borrow().hovered_focus.as_deref() == Some(id))
}

/// Whether the focusable widget with `id` is currently pressed by mouse or any touch finger.
pub(crate) fn is_focus_pressed(id: &str) -> bool {
  STATE.with(|s| {
    let st = s.borrow();
    st.pressed_focus.as_deref() == Some(id)
      || st.touches.values().any(|t| t.pressed_focus.as_deref() == Some(id))
  })
}

/// Clears all pointer state (useful in tests).
pub fn clear_pointer_state() {
  STATE.with(|s| *s.borrow_mut() = PointerState::default());
}

/// Dispatches a pointer or touch event into the last painted frame's hit-test regions.
/// Returns `true` if any widget or hover/press visual state changed.
pub fn dispatch_pointer(event: PointerEvent) -> bool {
  match event {
    PointerEvent::Move(pos) => handle_move(pos),
    PointerEvent::Down { pos, button } => handle_down(pos, button),
    PointerEvent::Up { pos, button } => handle_up(pos, button),
    PointerEvent::Scroll { .. } => handle_scroll(event),
    PointerEvent::Leave => handle_leave(),
    PointerEvent::TouchDown { id, pos } => handle_touch_down(id, pos),
    PointerEvent::TouchMove { id, pos } => handle_touch_move(id, pos),
    PointerEvent::TouchUp { id, pos } => handle_touch_up(id, pos),
    PointerEvent::TouchCancel { id } => handle_touch_cancel(id),
  }
}

/// Whether a focusable widget (a button, a field) is under `pos`.
pub(crate) fn focus_target_at(pos: Offset) -> bool {
  hit_focus_target(pos).is_some()
}

/// The topmost focus target under `pos` above the modal floor.
fn hit_focus_target(pos: Offset) -> Option<FocusTarget> {
  STATE.with(|s| {
    let s = s.borrow();
    s.focus_targets.iter().skip(s.focus_floor).rev().find(|t| t.rect.contains(pos)).cloned()
  })
}

fn find_region(id: u64) -> Option<PointerRegion> {
  STATE.with(|s| s.borrow().regions.iter().rev().find(|r| r.id == id).cloned())
}

/// The cursor of the region that captured the pointer, else of the topmost region under
/// it that names one.
pub(crate) fn region_cursor() -> Option<CursorIcon> {
  STATE.with(|s| {
    let st = s.borrow();
    if let Some(id) = st.captured_id() {
      return st.regions.iter().rev().find(|r| r.id == id).and_then(|r| r.cursor);
    }
    let pos = st.last_pos?;
    st.regions.iter().rev().filter(|r| r.rect.contains(pos)).find_map(|r| r.cursor)
  })
}

/// A press on a tap-only region that moved far enough becomes a drag of the `Claims`
/// region under where it started (text selection across clickable rows).
fn hand_over_drag(pos: Offset) -> bool {
  let handover = STATE.with(|s| {
    let mut st = s.borrow_mut();
    let origin = st.press_origin?;
    if (pos.x - origin.x).hypot(pos.y - origin.y) < crate::DRAG_THRESHOLD {
      return None;
    }
    st.press_origin = None;
    let cap_id = st.captured_region?;
    let captured = st.regions.iter().rev().find(|r| r.id == cap_id)?.clone();
    if captured.role != DragRole::Yields {
      return None;
    }
    let claimer = st
      .regions
      .iter()
      .rev()
      .find(|r| r.role == DragRole::Claims && r.rect.contains(origin))?
      .clone();
    Some((origin, captured, claimer))
  });
  let Some((origin, captured, claimer)) = handover else {
    return false;
  };
  (captured.handler)(&PointerEvent::TouchCancel { id: PointerId::MOUSE }, captured.rect);
  let down = PointerEvent::Down { pos: origin, button: PointerButton::Primary };
  let taken = (claimer.handler)(&down, claimer.rect);
  STATE.with(|s| s.borrow_mut().captured_region = taken.then_some(claimer.id));
  if taken {
    (claimer.handler)(&PointerEvent::Move(pos), claimer.rect);
  }
  wake();
  true
}

fn handle_move(pos: Offset) -> bool {
  if hand_over_drag(pos) {
    STATE.with(|s| s.borrow_mut().last_pos = Some(pos));
    return true;
  }
  let cursor_before = region_cursor();
  let captured = STATE.with(|s| {
    let mut st = s.borrow_mut();
    st.last_pos = Some(pos);
    let cap_id = st.captured_id()?;
    st.regions.iter().rev().find(|r| r.id == cap_id).cloned()
  });

  let mut changed = false;
  if let Some(region) = captured {
    changed |= (region.handler)(&PointerEvent::Move(pos), region.rect);
  } else {
    let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
    for region in regions.iter().rev() {
      if region.rect.contains(pos) && (region.handler)(&PointerEvent::Move(pos), region.rect) {
        changed = true;
        break;
      }
    }
  }

  let next_hover = hit_focus_target(pos).map(|t| t.id);
  let hover_changed = STATE.with(|s| {
    let mut st = s.borrow_mut();
    if st.hovered_focus != next_hover {
      st.hovered_focus = next_hover;
      true
    } else {
      false
    }
  });
  if hover_changed || region_cursor() != cursor_before {
    wake();
    changed = true;
  }
  changed
}

fn handle_down(pos: Offset, button: PointerButton) -> bool {
  STATE.with(|s| s.borrow_mut().last_pos = Some(pos));
  if button != PointerButton::Primary {
    return deliver_other_button(PointerEvent::Down { pos, button }, pos);
  }

  // Regions under a modal never get the press.
  let regions: Vec<PointerRegion> =
    STATE.with(|s| s.borrow().regions.iter().skip(s.borrow().region_floor).cloned().collect());
  for region in regions.iter().rev() {
    if region.rect.contains(pos)
      && (region.handler)(&PointerEvent::Down { pos, button }, region.rect)
    {
      STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.captured_region = Some(region.id);
        st.press_origin = (region.role == DragRole::Yields).then_some(pos);
      });
      if let Some(target) = hit_focus_target(pos) {
        focus::focus_by_id(&target.id);
      }
      wake();
      return true;
    }
  }

  if let Some(target) = hit_focus_target(pos) {
    focus::focus_by_id(&target.id);
    STATE.with(|s| {
      let mut st = s.borrow_mut();
      st.pressed_focus = Some(target.id.clone());
      st.hovered_focus = Some(target.id);
    });
    wake();
    true
  } else {
    let had = global_events.current_focus().is_some();
    focus::set(None);
    STATE.with(|s| s.borrow_mut().pressed_focus = None);
    if had {
      wake();
    }
    had
  }
}

fn handle_up(pos: Offset, button: PointerButton) -> bool {
  if button != PointerButton::Primary {
    return deliver_other_button(PointerEvent::Up { pos, button }, pos);
  }

  let captured = STATE.with(|s| {
    let mut st = s.borrow_mut();
    st.press_origin = None;
    let cap_id = st.captured_region.take()?;
    st.regions.iter().rev().find(|r| r.id == cap_id).cloned()
  });
  if let Some(region) = captured {
    let handled = (region.handler)(&PointerEvent::Up { pos, button }, region.rect);
    wake();
    return handled;
  }

  let pressed = STATE.with(|s| s.borrow_mut().pressed_focus.take());
  if let Some(pressed_id) = pressed {
    if let Some(target) = hit_focus_target(pos)
      && target.id == pressed_id
      && target.activate_on_click
    {
      dispatch_event(&EventKey::new(keys::ENTER));
    }
    wake();
    return true;
  }
  false
}

/// A middle / secondary press goes to the topmost region under the pointer that handles it,
/// without focus changes; that region captures the pointer until the button is released.
fn deliver_other_button(event: PointerEvent, pos: Offset) -> bool {
  if let PointerEvent::Up { button, .. } = event {
    let captured = STATE.with(|s| {
      let mut st = s.borrow_mut();
      let (_, id) = st.button_capture.filter(|(held, _)| *held == button)?;
      st.button_capture = None;
      st.regions.iter().rev().find(|r| r.id == id).cloned()
    });
    if let Some(region) = captured {
      let handled = (region.handler)(&event, region.rect);
      wake();
      return handled;
    }
  }
  let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
  for region in regions.iter().rev() {
    if region.rect.contains(pos) && (region.handler)(&event, region.rect) {
      if let PointerEvent::Down { button, .. } = event {
        STATE.with(|s| s.borrow_mut().button_capture = Some((button, region.id)));
      }
      wake();
      return true;
    }
  }
  false
}

fn handle_scroll(event: PointerEvent) -> bool {
  let Some(pos) = event.position() else { return false };
  let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
  for region in regions.iter().rev() {
    if region.rect.contains(pos) && (region.handler)(&event, region.rect) {
      wake();
      return true;
    }
  }
  false
}

fn handle_leave() -> bool {
  // A pressed (captured) pointer keeps sending moves and its release from outside the
  // window, so a drag can leave it; otherwise the pointer is gone, and so is any drag.
  if STATE.with(|s| s.borrow().captured_id().is_some()) {
    return false;
  }
  crate::drag::cancel();
  let changed = STATE.with(|s| {
    let mut st = s.borrow_mut();
    let had = st.hovered_focus.take().is_some() || st.pressed_focus.take().is_some();
    st.captured_region = None;
    st.last_pos = None;
    had
  });
  if changed {
    wake();
  }
  changed
}

fn handle_touch_down(id: PointerId, pos: Offset) -> bool {
  STATE.with(|s| s.borrow_mut().last_pos = Some(pos));
  let ev = PointerEvent::TouchDown { id, pos };
  let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
  for region in regions.iter().rev() {
    if region.rect.contains(pos) && (region.handler)(&ev, region.rect) {
      STATE.with(|s| {
        s.borrow_mut().touches.insert(
          id,
          ActiveTouch {
            start: pos,
            captured_region: Some(region.id),
            pressed_focus: None,
            slop_exceeded: false,
          },
        );
      });
      if let Some(target) = hit_focus_target(pos) {
        focus::focus_by_id(&target.id);
      }
      wake();
      return true;
    }
  }

  if let Some(target) = hit_focus_target(pos) {
    focus::focus_by_id(&target.id);
    STATE.with(|s| {
      s.borrow_mut().touches.insert(
        id,
        ActiveTouch {
          start: pos,
          captured_region: None,
          pressed_focus: Some(target.id),
          slop_exceeded: false,
        },
      );
    });
    wake();
    true
  } else {
    let had = global_events.current_focus().is_some();
    focus::set(None);
    STATE.with(|s| {
      s.borrow_mut().touches.insert(
        id,
        ActiveTouch {
          start: pos,
          captured_region: None,
          pressed_focus: None,
          slop_exceeded: false,
        },
      );
    });
    if had {
      wake();
    }
    had
  }
}

fn handle_touch_move(id: PointerId, pos: Offset) -> bool {
  let ev = PointerEvent::TouchMove { id, pos };
  let touch = STATE.with(|s| {
    let mut st = s.borrow_mut();
    st.last_pos = Some(pos);
    st.touches.get(&id).cloned()
  });
  let Some(mut touch) = touch else {
    return false;
  };

  if let Some(cap_id) = touch.captured_region {
    if let Some(region) = find_region(cap_id) {
      let changed = (region.handler)(&ev, region.rect);
      if changed {
        wake();
      }
      return changed;
    }
    return false;
  }

  let dist = (pos.x - touch.start.x).hypot(pos.y - touch.start.y);
  let mut changed = false;
  if !touch.slop_exceeded && dist >= TOUCH_SLOP {
    touch.slop_exceeded = true;
    if touch.pressed_focus.take().is_some() {
      changed = true;
    }
  }

  if touch.slop_exceeded {
    let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
    for region in regions.iter().rev() {
      if region.rect.contains(touch.start) && (region.handler)(&ev, region.rect) {
        touch.captured_region = Some(region.id);
        changed = true;
        break;
      }
    }
  }

  STATE.with(|s| {
    s.borrow_mut().touches.insert(id, touch);
  });
  if changed {
    wake();
  }
  changed
}

fn handle_touch_up(id: PointerId, pos: Offset) -> bool {
  let touch = STATE.with(|s| s.borrow_mut().touches.remove(&id));
  let Some(touch) = touch else {
    return false;
  };
  let ev = PointerEvent::TouchUp { id, pos };

  if let Some(cap_id) = touch.captured_region {
    if let Some(region) = find_region(cap_id) {
      let handled = (region.handler)(&ev, region.rect);
      wake();
      return handled;
    }
    return false;
  }

  if let Some(pressed_id) = touch.pressed_focus {
    if !touch.slop_exceeded
      && let Some(target) = hit_focus_target(pos)
      && target.id == pressed_id
      && target.activate_on_click
    {
      dispatch_event(&EventKey::new(keys::ENTER));
    }
    wake();
    return true;
  }

  // Notify any passive observers (e.g. scroll views clearing touch state).
  let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
  let mut handled = false;
  for region in regions.iter().rev() {
    if region.rect.contains(touch.start) && (region.handler)(&ev, region.rect) {
      handled = true;
      break;
    }
  }
  if handled {
    wake();
  }
  handled
}

fn handle_touch_cancel(id: PointerId) -> bool {
  let touch = STATE.with(|s| s.borrow_mut().touches.remove(&id));
  let Some(touch) = touch else {
    return false;
  };
  let ev = PointerEvent::TouchCancel { id };
  if let Some(cap_id) = touch.captured_region
    && let Some(region) = find_region(cap_id)
  {
    let handled = (region.handler)(&ev, region.rect);
    wake();
    return handled;
  }
  let regions: Vec<PointerRegion> = STATE.with(|s| s.borrow().regions.clone());
  for region in regions.iter().rev() {
    if region.rect.contains(touch.start) && (region.handler)(&ev, region.rect) {
      wake();
      return true;
    }
  }
  if touch.pressed_focus.is_some() {
    wake();
    return true;
  }
  false
}

// ---------------------------------------------------------------------------
// GestureDetector widget
// ---------------------------------------------------------------------------

#[derive(Default)]
struct GestureState {
  region_id: Option<u64>,
  pressed: bool,
  hovered: bool,
  /// Pointer position at the press or the last drag update.
  last: Offset,
  /// When and where the last tap ended, to spot a double tap.
  last_tap: Option<(web_time::Instant, Offset)>,
}

/// Longest gap between the taps of a double tap / double click.
pub const DOUBLE_TAP_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(350);
/// Farthest the second tap of a double tap may land from the first, in logical pixels.
pub const DOUBLE_TAP_SLOP: f32 = 4.0;

/// Detects pointer taps, hover, drags and scrolling on its `child` (Flutter's `GestureDetector`).
#[derive(Widget)]
#[non_exhaustive]
pub struct GestureDetector {
  #[widget(optional)]
  pub on_tap: Option<Callback>,
  /// A second tap within [`DOUBLE_TAP_TIMEOUT`] and [`DOUBLE_TAP_SLOP`] of the first (a double
  /// click). `on_tap` still runs for both taps.
  #[widget(optional)]
  pub on_double_tap: Option<Callback>,
  #[widget(optional)]
  pub on_hover: Option<ValueChanged<bool>>,
  /// Pointer movement since the last update, while the primary button is held after a
  /// press on the child (Flutter's `onPanUpdate` delta). It follows the pointer outside.
  #[widget(optional)]
  pub on_drag: Option<ValueChanged<Offset>>,
  /// Scroll-wheel delta over the child in logical pixels (positive = scroll down).
  #[widget(optional)]
  pub on_scroll: Option<ValueChanged<f32>>,
  pub child: Widget,
}

impl Element for GestureDetector {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<GestureState>();
    let id = {
      let mut st = state.borrow_mut();
      *st.region_id.get_or_insert_with(alloc_region_id)
    };
    let on_tap = self.on_tap.clone();
    let on_double_tap = self.on_double_tap.clone();
    let on_hover = self.on_hover.clone();
    let on_drag = self.on_drag.clone();
    let on_scroll = self.on_scroll.clone();
    let state_cb = state.clone();
    // A tap-only detector lets a drag that starts on it select text instead.
    let role = if self.on_drag.is_none() { DragRole::Yields } else { DragRole::None };
    cx.register_pointer_role(
      id,
      role,
      Rc::new(move |ev: &PointerEvent, rect: Rect| match ev {
        ev if ev.is_primary_down().is_some() => {
          let pos = ev.is_primary_down().unwrap();
          if on_tap.is_some() || on_double_tap.is_some() || on_drag.is_some() {
            let mut st = state_cb.borrow_mut();
            st.pressed = true;
            st.last = pos;
            true
          } else {
            false
          }
        }
        ev if ev.is_primary_up().is_some() => {
          let pos = ev.is_primary_up().unwrap();
          let was_pressed = std::mem::replace(&mut state_cb.borrow_mut().pressed, false);
          if was_pressed && rect.contains(pos) {
            if let Some(cb) = &on_tap {
              cb.call();
            }
            let now = web_time::Instant::now();
            let prev = state_cb.borrow_mut().last_tap.replace((now, pos));
            let double = prev.is_some_and(|(at, p)| {
              now.duration_since(at) <= DOUBLE_TAP_TIMEOUT
                && (pos.x - p.x).hypot(pos.y - p.y) <= DOUBLE_TAP_SLOP
            });
            if double && let Some(cb) = &on_double_tap {
              state_cb.borrow_mut().last_tap = None;
              cb.call();
            }
            true
          } else {
            false
          }
        }
        PointerEvent::TouchCancel { .. } => {
          std::mem::replace(&mut state_cb.borrow_mut().pressed, false)
        }
        ev if ev.is_move().is_some() => {
          let pos = ev.is_move().unwrap();
          if let Some(cb) = &on_drag {
            let delta = {
              let mut st = state_cb.borrow_mut();
              let last = std::mem::replace(&mut st.last, pos);
              st.pressed.then_some(pos - last)
            };
            if let Some(delta) = delta {
              cb.call(delta);
              return true;
            }
          }
          if let Some(cb) = &on_hover {
            let mut st = state_cb.borrow_mut();
            if !st.hovered {
              st.hovered = true;
              cb.call(true);
            }
          }
          false
        }
        PointerEvent::Scroll { delta_y, .. } => match &on_scroll {
          Some(cb) => {
            cb.call(*delta_y);
            true
          }
          None => false,
        },
        _ => false,
      }),
    );
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// PointerListener widget
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ListenerState {
  region_id: Option<u64>,
}

/// Calls `on_event` with the raw pointer events over `child` (Flutter's `Listener`): moves,
/// presses and releases of every button, scrolls and touches, with `child`'s rect.
/// Widgets inside it that handle an event get it first. Returning `true` handles the
/// event, so widgets behind don't get it; a handled primary
/// press also captures the pointer, so the moves and the release go here even outside.
#[derive(Widget)]
#[non_exhaustive]
pub struct PointerListener {
  // Kept as literal `Rc<dyn ...>` because `#[derive(Widget)]` inspects it syntactically.
  #[allow(clippy::type_complexity)]
  pub on_event: Rc<dyn Fn(&PointerEvent, Rect) -> bool>,
  /// Cursor shown while the pointer is over `child`.
  #[widget(optional)]
  pub cursor: Option<CursorIcon>,
  pub child: Widget,
}

impl Element for PointerListener {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<ListenerState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(alloc_region_id);
    // Registered before the children: widgets inside (buttons) get their events first.
    let rect = cx.rect();
    cx.register_region(id, rect, self.cursor, self.on_event.clone());
    cx.paint_children();
  }
}

//! Core declarative wrapper, animation, cursor, swipe-dismiss, and drag-and-drop widgets:
//! [`Opacity`], [`ClipRRect`], [`MouseRegion`], [`AnimatedContainer`], [`AnimatedOpacity`],
//! [`AnimatedSwitcher`], [`Dismissible`], [`Draggable`], [`DragTarget`].

use std::cell::RefCell;
use std::rc::Rc;

use crate::anim::{Curve, lerp_color};
use crate::app::CursorIcon;
use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Border, BoxPaint, Color, Offset, Rect, Renderer, Size, draw_box};
use crate::{Callback, Element, Padding, PointerEvent, Signal, ValueChanged, Widget};

// ---------------------------------------------------------------------------
// Opacity & ClipRRect (Tier 1)
// ---------------------------------------------------------------------------

/// Paints its `child` inside a translucent layer (`0.0` = transparent, `1.0` = opaque).
#[derive(Widget)]
#[non_exhaustive]
pub struct Opacity {
  pub opacity: f32,
  pub child: Widget,
}

impl Element for Opacity {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let alpha = self.opacity.clamp(0.0, 1.0);
    if alpha <= 0.0 {
      return;
    }
    if alpha < 0.999 {
      cx.renderer.push_opacity(alpha);
      cx.paint_children();
      cx.renderer.pop_opacity();
    } else {
      cx.paint_children();
    }
  }
}

/// Clips its `child` to a rounded rectangle with corner `radius`.
#[derive(Widget)]
#[non_exhaustive]
pub struct ClipRRect {
  #[widget(optional)]
  pub radius: f32,
  pub child: Widget,
}

impl Element for ClipRRect {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    cx.paint_clipped_rrect(rect, self.radius, |cx| cx.paint_children());
  }
}

// ---------------------------------------------------------------------------
// MouseRegion (Tier 1)
// ---------------------------------------------------------------------------

struct MouseRegionState {
  region_id: Option<u64>,
  hovered: Signal<bool>,
}

impl Default for MouseRegionState {
  fn default() -> Self {
    MouseRegionState { region_id: None, hovered: Signal::new(false) }
  }
}

/// Tracks pointer hover enter/exit/move over `child` and sets the OS cursor icon while hovered.
#[derive(Widget)]
#[non_exhaustive]
pub struct MouseRegion {
  #[widget(optional)]
  pub cursor: CursorIcon,
  #[widget(optional)]
  pub on_enter: Option<Callback>,
  #[widget(optional)]
  pub on_exit: Option<Callback>,
  #[widget(optional)]
  pub on_hover: Option<ValueChanged<Offset>>,
  pub child: Widget,
}

impl Element for MouseRegion {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<MouseRegionState>();
    let hovered_sig = state.borrow().hovered.clone();
    let is_hovered = hovered_sig.get();
    if is_hovered {
      cx.set_hover_cursor(self.cursor);
    }
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let on_enter = self.on_enter.clone();
    let on_exit = self.on_exit.clone();
    let on_hover = self.on_hover.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, rect: Rect| match ev {
        PointerEvent::Move(pos) => {
          let inside = rect.contains(*pos);
          let was = hovered_sig.peek();
          if inside && !was {
            hovered_sig.set(true);
            if let Some(cb) = &on_enter {
              cb.call();
            }
          } else if !inside && was {
            hovered_sig.set(false);
            if let Some(cb) = &on_exit {
              cb.call();
            }
          }
          if inside && let Some(cb) = &on_hover {
            cb.call(*pos);
          }
          false
        }
        PointerEvent::Leave => {
          if hovered_sig.peek() {
            hovered_sig.set(false);
            if let Some(cb) = &on_exit {
              cb.call();
            }
          }
          false
        }
        _ => false,
      }),
    );
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// Implicit Animations: AnimatedContainer, AnimatedOpacity, AnimatedSwitcher (Tier 2)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct AnimColorState {
  from: Option<Color>,
  to: Option<Color>,
  t: crate::anim::AnimatedF32,
}

/// Container that smoothly animates `width`, `height`, `color`, and `radius` changes.
#[derive(Widget)]
#[non_exhaustive]
pub struct AnimatedContainer {
  #[widget(optional)]
  pub width: Option<f32>,
  #[widget(optional)]
  pub height: Option<f32>,
  #[widget(optional)]
  pub padding: Padding,
  #[widget(optional)]
  pub color: Option<Color>,
  #[widget(optional)]
  pub border: Option<Border>,
  #[widget(optional)]
  pub radius: f32,
  /// Animation duration in ms (default `220.0`).
  #[widget(optional)]
  pub duration_ms: f32,
  #[widget(optional)]
  pub curve: Curve,
  #[widget(optional)]
  pub child: Option<Widget>,
}

impl Element for AnimatedContainer {
  fn children(&self) -> Vec<Widget> {
    self.child.iter().cloned().collect()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let inner = constraints.tighten(self.width, self.height).deflate(self.padding);
    if cx.child_count() > 0 {
      let s = cx.layout_child(0, inner.loosen());
      cx.place_child(0, Offset::new(self.padding.left, self.padding.top));
      constraints.tighten(self.width, self.height).constrain(Size::new(
        s.width + self.padding.horizontal(),
        s.height + self.padding.vertical(),
      ))
    } else {
      constraints.tighten(self.width, self.height).constrain(Size::new(
        self.width.unwrap_or(self.padding.horizontal()),
        self.height.unwrap_or(self.padding.vertical()),
      ))
    }
  }

  fn paint(&self, cx: &mut PaintCx) {
    let dur = if self.duration_ms > 0.0 { self.duration_ms } else { 220.0 };
    let radius = cx.animate_f32(self.radius, dur, self.curve);
    let target_color = self.color.unwrap_or(Color::TRANSPARENT);
    let color_state = cx.state::<AnimColorState>();
    let color = {
      let mut st = color_state.borrow_mut();
      if st.to != Some(target_color) {
        let cur = match (st.from, st.to) {
          (Some(a), Some(b)) => lerp_color(a, b, st.t.advance(1.0, dur, self.curve).0),
          _ => target_color,
        };
        st.from = Some(cur);
        st.to = Some(target_color);
        st.t = crate::anim::AnimatedF32::default();
        let _ = st.t.advance(0.0, 0.0, self.curve);
      }
      let (t, active) = st.t.advance(1.0, dur, self.curve);
      if active {
        cx.request_repaint();
      }
      lerp_color(st.from.unwrap_or(target_color), target_color, t)
    };
    let rect = cx.rect();
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint { color, border: self.border, radius, elevation: 0.0 },
    );
    cx.paint_children();
  }
}

/// Implicitly animates its child's opacity whenever `opacity` changes.
#[derive(Widget)]
#[non_exhaustive]
pub struct AnimatedOpacity {
  pub opacity: f32,
  #[widget(optional)]
  pub duration_ms: f32,
  #[widget(optional)]
  pub curve: Curve,
  pub child: Widget,
}

impl Element for AnimatedOpacity {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let dur = if self.duration_ms > 0.0 { self.duration_ms } else { 200.0 };
    let alpha = cx.animate_f32(self.opacity.clamp(0.0, 1.0), dur, self.curve).clamp(0.0, 1.0);
    if alpha <= 0.001 {
      return;
    }
    if alpha < 0.999 {
      cx.renderer.push_opacity(alpha);
      cx.paint_children();
      cx.renderer.pop_opacity();
    } else {
      cx.paint_children();
    }
  }
}

#[derive(Default)]
struct SwitcherState {
  last_sig: Option<(std::any::TypeId, Option<u64>)>,
  anim: crate::anim::AnimatedF32,
}

/// Smoothly fades in the new `child` whenever the child's widget type or key changes.
#[derive(Widget)]
#[non_exhaustive]
pub struct AnimatedSwitcher {
  #[widget(optional)]
  pub duration_ms: f32,
  #[widget(optional)]
  pub curve: Curve,
  pub child: Widget,
}

impl Element for AnimatedSwitcher {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let dur = if self.duration_ms > 0.0 { self.duration_ms } else { 220.0 };
    let sig = (self.child.type_id, self.child.key);
    let state = cx.state::<SwitcherState>();
    let alpha = {
      let mut st = state.borrow_mut();
      if st.last_sig.is_some() && st.last_sig != Some(sig) {
        st.anim = crate::anim::AnimatedF32::default();
        let _ = st.anim.advance(0.0, 0.0, self.curve);
      }
      st.last_sig = Some(sig);
      let (t, active) = st.anim.advance(1.0, dur, self.curve);
      if active {
        cx.request_repaint();
      }
      t.clamp(0.0, 1.0)
    };
    if alpha < 0.999 {
      cx.renderer.push_opacity(alpha);
      cx.paint_children();
      cx.renderer.pop_opacity();
    } else {
      cx.paint_children();
    }
  }
}

// ---------------------------------------------------------------------------
// Dismissible (Tier 3 swipe-to-dismiss)
// ---------------------------------------------------------------------------

struct DismissState {
  region_id: Option<u64>,
  dragging: bool,
  start_x: f32,
  offset_x: Signal<f32>,
}

impl Default for DismissState {
  fn default() -> Self {
    DismissState { region_id: None, dragging: false, start_x: 0.0, offset_x: Signal::new(0.0) }
  }
}

/// Swipe-to-dismiss wrapper (Flutter's `Dismissible`). Dragging horizontally past `threshold`
/// (default `0.4` of width) invokes `on_dismissed`.
#[derive(Widget)]
#[non_exhaustive]
pub struct Dismissible {
  pub child: Widget,
  #[widget(optional)]
  pub background: Option<Widget>,
  #[widget(optional)]
  pub threshold: f32,
  #[widget(optional)]
  pub on_dismissed: Option<Callback>,
}

impl Element for Dismissible {
  fn children(&self) -> Vec<Widget> {
    let mut out = Vec::with_capacity(2);
    if let Some(bg) = &self.background {
      out.push(bg.clone());
    }
    out.push(self.child.clone());
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let offset = cx.state::<DismissState>().borrow().offset_x.get();
    let child_idx = usize::from(self.background.is_some());
    let s = cx.layout_child(child_idx, constraints);
    if self.background.is_some() {
      cx.layout_child(0, Constraints::tight(s));
      cx.place_child(0, Offset::ZERO);
    }
    cx.place_child(child_idx, Offset::new(offset, 0.0));
    s
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let state = cx.state::<DismissState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let threshold = if self.threshold > 0.0 { self.threshold.clamp(0.1, 0.95) } else { 0.4 };
    let on_dismissed = self.on_dismissed.clone();
    let st_cb = state.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, r: Rect| {
        if let Some(pos) = ev.is_primary_down() {
          let mut st = st_cb.borrow_mut();
          st.dragging = true;
          st.start_x = pos.x;
          return true;
        }
        if let Some(pos) = ev.is_move() {
          let st = st_cb.borrow();
          if st.dragging {
            let dx = pos.x - st.start_x;
            st.offset_x.set(dx);
            return true;
          }
        }
        if ev.is_primary_up().is_some() || matches!(ev, PointerEvent::TouchCancel { .. }) {
          let (was, dx) = {
            let mut st = st_cb.borrow_mut();
            let was = std::mem::replace(&mut st.dragging, false);
            let dx = st.offset_x.peek();
            st.offset_x.set(0.0);
            (was, dx)
          };
          if was
            && dx.abs() >= r.width * threshold
            && let Some(cb) = &on_dismissed
          {
            cb.call();
          }
          return was;
        }
        false
      }),
    );
    cx.paint_clipped(rect, |cx| cx.paint_children());
  }
}

// ---------------------------------------------------------------------------
// Draggable & DragTarget (Tier 3 drag-and-drop)
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct ActiveDrag {
  payload: Option<String>,
  pos: Offset,
}

thread_local! {
  static DRAG_SESSION: RefCell<ActiveDrag> = RefCell::new(ActiveDrag::default());
}

#[derive(Default)]
struct DraggableState {
  region_id: Option<u64>,
  dragging: bool,
}

/// Makes `child` draggable, carrying a string `data` payload to any [`DragTarget`].
#[derive(Widget)]
#[non_exhaustive]
pub struct Draggable {
  pub data: String,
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
    let data = self.data.clone();
    let on_start = self.on_drag_started.clone();
    let on_end = self.on_drag_end.clone();
    let st_cb = state.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| {
        if let Some(pos) = ev.is_primary_down() {
          st_cb.borrow_mut().dragging = true;
          DRAG_SESSION.with(|s| {
            let mut d = s.borrow_mut();
            d.payload = Some(data.clone());
            d.pos = pos;
          });
          if let Some(cb) = &on_start {
            cb.call();
          }
          return true;
        }
        if let Some(pos) = ev.is_move()
          && st_cb.borrow().dragging
        {
          DRAG_SESSION.with(|s| s.borrow_mut().pos = pos);
          return true;
        }
        if let Some(pos) = ev.is_primary_up()
          && std::mem::replace(&mut st_cb.borrow_mut().dragging, false)
        {
          let payload = DRAG_SESSION.with(|s| s.borrow_mut().payload.take());
          if let Some(p) = payload {
            deliver_drop(pos, p);
          }
          if let Some(cb) = &on_end {
            cb.call();
          }
          return true;
        }
        if matches!(ev, PointerEvent::TouchCancel { .. })
          && std::mem::replace(&mut st_cb.borrow_mut().dragging, false)
        {
          DRAG_SESSION.with(|s| s.borrow_mut().payload = None);
          return true;
        }
        false
      }),
    );
    if state.borrow().dragging {
      cx.set_hover_cursor(CursorIcon::Grabbing);
      cx.renderer.push_opacity(0.6);
      cx.paint_children();
      cx.renderer.pop_opacity();
    } else {
      cx.paint_children();
    }
  }
}

pub(crate) type DropHandler = Rc<dyn Fn(String)>;

thread_local! {
  static DROP_TARGETS: RefCell<Vec<(Rect, DropHandler)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn begin_drag_frame() {
  DROP_TARGETS.with(|t| t.borrow_mut().clear());
}

pub(crate) fn register_drop_target(rect: Rect, handler: DropHandler) {
  DROP_TARGETS.with(|t| t.borrow_mut().push((rect, handler)));
}

fn deliver_drop(pos: Offset, payload: String) {
  let targets = DROP_TARGETS.with(|t| t.borrow().clone());
  for (rect, handler) in targets.into_iter().rev() {
    if rect.contains(pos) {
      handler(payload);
      return;
    }
  }
}

/// Receives a payload dropped by a [`Draggable`] widget over its bounds.
#[derive(Widget)]
#[non_exhaustive]
pub struct DragTarget {
  #[widget(optional)]
  pub on_accept: Option<ValueChanged<String>>,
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
    if let Some(cb) = self.on_accept.clone() {
      cx.register_drop_target(Rc::new(move |payload| cb.call(payload)));
    }
    cx.paint_children();
  }
}

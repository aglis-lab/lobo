//! Layout and paint protocol, in the style of Flutter's render boxes.
//!
//! Each frame, the framework lays the tree out top-down: a parent passes
//! [`Constraints`] to each child, the child returns its size, and the parent
//! places it. Then it paints top-down: a widget paints itself and calls
//! `paint_children` where its children go. Children painted "on top" are painted
//! after the whole tree.
//!
//! Keyboard focus: focusable `InputEvent`s register in paint order; Tab / Shift-Tab
//! move the focus, and the focused listener gets keys before the global ones.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::Padding;
use crate::anim::{AnimatedF32, Curve};
use crate::pointer::{self, PointerCallback, PointerRegion};
use crate::render::{Offset, Recorder, Rect, Renderer, Scene, Size, TextPaint};
use crate::theme::{TextStyle, ThemeData};
use crate::tree::{Node, WalkEvent};

// ---------------------------------------------------------------------------
// Constraints
// ---------------------------------------------------------------------------

/// Allowed sizes for a child. `max_*` may be `f32::INFINITY` (unbounded).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Constraints {
  pub min_width: f32,
  pub max_width: f32,
  pub min_height: f32,
  pub max_height: f32,
}

impl Constraints {
  /// Exactly `size`.
  pub fn tight(size: Size) -> Self {
    Constraints {
      min_width: size.width,
      max_width: size.width,
      min_height: size.height,
      max_height: size.height,
    }
  }

  /// Anything up to `size`.
  pub fn loose(size: Size) -> Self {
    Constraints { min_width: 0.0, max_width: size.width, min_height: 0.0, max_height: size.height }
  }

  /// Same maximums, no minimums.
  pub fn loosen(&self) -> Self {
    Constraints { min_width: 0.0, min_height: 0.0, ..*self }
  }

  /// Clamps `size` into these constraints. An infinite size becomes the minimum.
  pub fn constrain(&self, size: Size) -> Size {
    let w = if size.width.is_finite() { size.width } else { self.min_width };
    let h = if size.height.is_finite() { size.height } else { self.min_height };
    Size::new(
      w.clamp(self.min_width, self.max_width.max(self.min_width)),
      h.clamp(self.min_height, self.max_height.max(self.min_height)),
    )
  }

  /// Room left inside `padding`.
  pub fn deflate(&self, padding: Padding) -> Self {
    let h = padding.left + padding.right;
    let v = padding.top + padding.bottom;
    Constraints {
      min_width: (self.min_width - h).max(0.0),
      max_width: (self.max_width - h).max(0.0),
      min_height: (self.min_height - v).max(0.0),
      max_height: (self.max_height - v).max(0.0),
    }
  }

  /// Forces the given dimensions (clamped to what is allowed).
  pub fn tighten(&self, width: Option<f32>, height: Option<f32>) -> Self {
    let mut c = *self;
    if let Some(w) = width {
      let w = w.clamp(self.min_width, self.max_width);
      c.min_width = w;
      c.max_width = w;
    }
    if let Some(h) = height {
      let h = h.clamp(self.min_height, self.max_height);
      c.min_height = h;
      c.max_height = h;
    }
    c
  }

  pub fn with_max_width(&self, w: f32) -> Self {
    Constraints { max_width: w, min_width: self.min_width.min(w), ..*self }
  }

  pub fn with_max_height(&self, h: f32) -> Self {
    Constraints { max_height: h, min_height: self.min_height.min(h), ..*self }
  }

  pub fn biggest(&self) -> Size {
    Size::new(self.max_width, self.max_height)
  }

  pub fn smallest(&self) -> Size {
    Size::new(self.min_width, self.min_height)
  }

  pub fn has_bounded_width(&self) -> bool {
    self.max_width.is_finite()
  }

  pub fn has_bounded_height(&self) -> bool {
    self.max_height.is_finite()
  }
}

/// How a flexible child of a `Row` / `Column` fills its share.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexFit {
  /// Exactly its share (`Expanded`).
  #[default]
  Tight,
  /// At most its share (`Flexible`).
  Loose,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flex {
  pub flex: f32,
  pub fit: FlexFit,
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// What a widget's `layout` can do with its children.
pub struct LayoutCx<'a> {
  pub(crate) kids: &'a [Rc<Node>],
  pub(crate) renderer: &'a dyn Renderer,
  pub(crate) theme: &'a ThemeData,
  /// Style in effect at this widget.
  pub(crate) style: &'a TextStyle,
  /// Style passed to the children (`set_child_style`).
  pub(crate) child_style: TextStyle,
  pub(crate) state: &'a RefCell<Option<Rc<dyn Any>>>,
}

/// State kept on the node between frames; created with `Default` on first use.
pub(crate) fn node_state<T: Default + 'static>(
  slot: &RefCell<Option<Rc<dyn Any>>>,
) -> Rc<RefCell<T>> {
  let mut slot = slot.borrow_mut();
  if let Some(state) = slot.as_ref().and_then(|s| s.clone().downcast::<RefCell<T>>().ok()) {
    return state;
  }
  let state = Rc::new(RefCell::new(T::default()));
  *slot = Some(state.clone());
  state
}

impl LayoutCx<'_> {
  /// This widget's state, kept for the node's whole life: across frames, rebuilds and
  /// in-place updates (it is lost only when the node is unmounted). Same value as
  /// `PaintCx::state` and `NodeCx::state`.
  pub fn state<T: Default + 'static>(&self) -> Rc<RefCell<T>> {
    node_state(self.state)
  }

  /// Data a child exposes to its parent (`Element::parent_data`), e.g. `Positioned`.
  pub fn child_data<T: 'static>(&self, i: usize) -> Option<T> {
    self.kids[i].widget().element.parent_data().and_then(|d| d.downcast::<T>().ok()).map(|b| *b)
  }

  pub fn child_count(&self) -> usize {
    self.kids.len()
  }

  /// Text style for the children, merged over the inherited one. Call it before
  /// `layout_child`; it also applies when they paint.
  pub fn set_child_style(&mut self, style: TextStyle) {
    self.child_style = style.merge(self.style);
  }

  /// Lays out child `i` and returns its size. Call once per child per frame.
  pub fn layout_child(&mut self, i: usize, constraints: Constraints) -> Size {
    self.kids[i].layout(constraints, self.renderer, &self.child_style)
  }

  /// Positions child `i`, relative to this widget's top-left.
  pub fn place_child(&mut self, i: usize, at: Offset) {
    self.kids[i].offset.set(at);
  }

  pub fn child_size(&self, i: usize) -> Size {
    self.kids[i].size.get()
  }

  /// Flex factor of child `i`, if it is `Expanded` / `Flexible` / `Spacer`.
  pub fn child_flex(&self, i: usize) -> Option<Flex> {
    self.child_data::<Flex>(i)
  }

  pub fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    self.renderer.measure_text(text, paint)
  }

  pub fn theme(&self) -> &ThemeData {
    self.theme
  }

  /// The text style in effect at this widget.
  pub fn text_style(&self) -> &TextStyle {
    self.style
  }

  pub fn text_paint(&self) -> TextPaint {
    self.style.resolve(self.theme)
  }

  /// Default layout: every child gets the same constraints and sits at the top-left;
  /// the size is the largest child (or the smallest allowed size with no children).
  pub fn layout_stacked(&mut self, constraints: Constraints) -> Size {
    let mut size = constraints.smallest();
    for i in 0..self.child_count() {
      let s = self.layout_child(i, constraints);
      size.width = size.width.max(s.width);
      size.height = size.height.max(s.height);
    }
    size
  }

  /// Lays out the only child inside `padding` and returns the padded size.
  pub fn layout_padded(&mut self, constraints: Constraints, padding: Padding) -> Size {
    if self.child_count() == 0 {
      return constraints
        .constrain(Size::new(padding.left + padding.right, padding.top + padding.bottom));
    }
    let s = self.layout_child(0, constraints.deflate(padding).loosen());
    self.place_child(0, Offset::new(padding.left, padding.top));
    Size::new(s.width + padding.left + padding.right, s.height + padding.top + padding.bottom)
  }
}

// ---------------------------------------------------------------------------
// Paint
// ---------------------------------------------------------------------------

/// Interaction state propagated down the paint walk from an enclosing `InputEvent`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InteractionState {
  pub(crate) focused: bool,
  pub(crate) hovered: bool,
  pub(crate) pressed: bool,
}

/// What a widget's `paint` gets: the recorder, where it was laid out, and its children.
pub struct PaintCx<'a> {
  pub renderer: Recorder<'a>,
  pub(crate) layer_id: crate::render::LayerId,
  pub(crate) rect: Rect,
  pub(crate) kids: &'a [Rc<Node>],
  pub(crate) theme: &'a ThemeData,
  pub(crate) style: &'a TextStyle,
  /// Inside the focused/hovered/pressed `InputEvent` (or it is this widget).
  pub(crate) interaction: InteractionState,
  /// Active ancestor clip rectangle in canvas coordinates (clips pointer/focus hit-testing).
  pub(crate) clip: Option<Rect>,
  pub(crate) paint_dirty: &'a Rc<Cell<bool>>,
  pub(crate) state: &'a RefCell<Option<Rc<dyn Any>>>,
  pub(crate) backend: &'a dyn Renderer,
  pub(crate) scene: &'a mut Scene,
  pub(crate) overlays: &'a mut VecDeque<(Rc<Node>, Offset, InteractionState)>,
  pub(crate) events: &'a mut Vec<WalkEvent>,
}

impl PaintCx<'_> {
  /// This widget's state (see `LayoutCx::state`).
  pub fn state<T: Default + 'static>(&self) -> Rc<RefCell<T>> {
    node_state(self.state)
  }

  pub fn child_count(&self) -> usize {
    self.kids.len()
  }

  /// Paints every child, in order (later ones on top).
  pub fn paint_children(&mut self) {
    for i in 0..self.kids.len() {
      self.paint_child(i);
    }
  }

  /// Paints child `i` now.
  pub fn paint_child(&mut self, i: usize) {
    self.renderer.child(self.kids[i].layer_id);
    self.events.push(WalkEvent::Child(i, self.clip));
    self.kids[i].walk_paint(
      self.rect.origin(),
      self.interaction,
      self.clip,
      self.scene,
      self.backend,
      self.overlays,
    );
  }

  /// Pushes a rectangular render & hit-test clip for the duration of `f`.
  pub fn paint_clipped(&mut self, clip_rect: Rect, f: impl FnOnce(&mut Self)) {
    let prev = self.clip;
    self.clip = Some(prev.map_or(clip_rect, |c| c.intersect(&clip_rect)));
    self.renderer.push_clip(clip_rect);
    f(self);
    self.renderer.pop_clip();
    self.clip = prev;
  }

  /// Pushes a rounded-rect render clip and bounding-rect hit-test clip for the duration of `f`.
  pub fn paint_clipped_rrect(&mut self, clip_rect: Rect, radius: f32, f: impl FnOnce(&mut Self)) {
    let prev = self.clip;
    self.clip = Some(prev.map_or(clip_rect, |c| c.intersect(&clip_rect)));
    if radius > 0.0 {
      self.renderer.push_clip_rrect(clip_rect, radius);
    } else {
      self.renderer.push_clip(clip_rect);
    }
    f(self);
    self.renderer.pop_clip();
    self.clip = prev;
  }

  #[inline]
  fn clipped_rect(&self) -> Rect {
    self.clip.map_or(self.rect, |c| self.rect.intersect(&c))
  }

  /// Paints child `i` after the whole tree, above everything (menus, popups).
  pub fn paint_child_on_top(&mut self, i: usize) {
    self.renderer.overlay(self.kids[i].layer_id);
    self.events.push(WalkEvent::Overlay(i));
    self.overlays.push_back((self.kids[i].clone(), self.rect.origin(), self.interaction));
  }

  /// This widget's bounds on the canvas.
  pub fn rect(&self) -> Rect {
    self.rect
  }

  /// Bounds of child `i` on the canvas.
  pub fn child_rect(&self, i: usize) -> Rect {
    let kid = &self.kids[i];
    Rect::from_origin(self.rect.origin() + kid.offset.get(), kid.size.get())
  }

  pub fn theme(&self) -> &ThemeData {
    self.theme
  }

  pub fn text_style(&self) -> &TextStyle {
    self.style
  }

  pub fn text_paint(&self) -> TextPaint {
    self.style.resolve(self.theme)
  }

  /// Whether this widget is inside the keyboard-focused `InputEvent`.
  pub fn is_focused(&self) -> bool {
    self.interaction.focused
  }

  /// Whether the pointer is currently hovering over this widget's focusable `InputEvent`.
  pub fn is_hovered(&self) -> bool {
    self.interaction.hovered
  }

  /// Whether the primary pointer button is currently pressed on this widget's `InputEvent`.
  pub fn is_pressed(&self) -> bool {
    self.interaction.pressed
  }

  /// Marks this node dirty for the next frame and requests an animation frame.
  /// Internal to framework widgets; user code should use declarative animation widgets
  /// (`AnimatedValue`, `AnimatedSpring`) or `CustomPaint` + `CustomPainter::should_repaint`.
  pub(crate) fn request_repaint(&self) {
    self.paint_dirty.set(true);
    crate::anim::request_frame();
  }

  /// Smoothly animates a persistent `f32` value toward `target` over `duration_ms`.
  /// Automatically schedules follow-up frames only for this node while animating.
  pub fn animate_f32(&self, target: f32, duration_ms: f32, curve: Curve) -> f32 {
    let state = self.state::<AnimatedF32>();
    let (val, active) = state.borrow_mut().advance(target, duration_ms, curve);
    if active {
      self.paint_dirty.set(true);
    }
    val
  }

  /// Smoothly animates a persistent `f32` value toward `target` using damped spring physics.
  /// When `repeat_period_ms` is `Some(period)`, continuously alternates the spring target
  /// between `1.0` and `0.0` every `period / 2` ms. Automatically schedules follow-up frames.
  pub fn animate_spring(&self, target: f32, repeat_period_ms: Option<f32>) -> f32 {
    #[derive(Default)]
    struct SpringLoopState {
      spring: crate::anim::Spring,
      phase: crate::anim::LoopingPhase,
    }
    let state = self.state::<SpringLoopState>();
    let mut st = state.borrow_mut();
    let eff_target = if let Some(period) = repeat_period_ms {
      let p = st.phase.sample(period);
      if p < 0.5 { 1.0 } else { 0.0 }
    } else {
      target
    };
    let (val, active) = st.spring.advance(eff_target);
    if active || (repeat_period_ms.is_some() && crate::anim::is_enabled()) {
      self.paint_dirty.set(true);
    }
    val
  }

  /// Returns a continuously looping `0.0..1.0` phase over `period_ms`.
  /// Automatically schedules follow-up frames only for this node while animations are enabled.
  pub fn animate_loop(&self, period_ms: f32) -> f32 {
    let state = self.state::<crate::anim::LoopingPhase>();
    let p = state.borrow().sample(period_ms);
    if crate::anim::is_enabled() {
      self.paint_dirty.set(true);
    }
    p
  }

  /// Adds this widget to the Tab order under `id` (a `global_events` focus id);
  /// returns whether it has the focus. Its subtree then sees `is_focused`, `is_hovered`,
  /// and `is_pressed`.
  pub(crate) fn register_focus(&mut self, id: &str, activate_on_click: bool) -> bool {
    let focused = focus::register(id, self.rect);
    let hit = self.clipped_rect();
    let hit_rect = (!hit.is_empty()).then_some(hit);
    if let Some(hr) = hit_rect {
      pointer::register_focus_target(id, hr, activate_on_click);
    }
    let hovered = pointer::is_focus_hovered(id);
    let pressed = pointer::is_focus_pressed(id);
    self.events.push(WalkEvent::Focus {
      id: id.to_string(),
      hit_rect,
      was_focused: focused,
      was_hovered: hovered,
      was_pressed: pressed,
      activate_on_click,
    });
    self.interaction.focused |= focused;
    self.interaction.hovered |= hovered;
    self.interaction.pressed |= pressed;
    focused
  }

  /// Registers a custom pointer hit-test region clipped to the active viewport clip.
  pub(crate) fn register_pointer(&mut self, id: u64, handler: PointerCallback) {
    let rect = self.rect;
    self.register_region(id, rect, None, handler);
  }

  /// Like `register_pointer`, with a role in drag selection (see `pointer::DragRole`).
  pub(crate) fn register_pointer_role(
    &mut self,
    id: u64,
    role: pointer::DragRole,
    handler: PointerCallback,
  ) {
    let hit = self.clip.map_or(self.rect, |c| self.rect.intersect(&c));
    if hit.is_empty() {
      return;
    }
    let region = PointerRegion { id, rect: hit, handler, cursor: None, role };
    pointer::register_region(region.clone());
    self.events.push(WalkEvent::Pointer(region));
  }

  /// Runs `hook` now and again on every frame that replays this widget's cached paint,
  /// at the same point of the walk (after what this widget registered before it).
  pub(crate) fn on_walk(&mut self, hook: Rc<dyn Fn()>) {
    hook();
    self.events.push(WalkEvent::Hook(hook));
  }

  /// A handle that repaints this widget later (e.g. when a selection over it changes).
  pub(crate) fn repaint_handle(&self) -> crate::tree::Repaint {
    crate::tree::Repaint::new(self.paint_dirty.clone())
  }

  /// Listens to pointer events over `rect` (clipped like the widget), above everything
  /// painted so far, like a [`PointerListener`](crate::PointerListener) there: `handler`
  /// gets the event and `rect` and returns whether it handled it (a handled primary press
  /// captures the pointer). `slot` tells this widget's regions apart across frames, so a
  /// captured drag keeps going; `cursor` shows while the pointer is over `rect`.
  pub fn listen_pointer(
    &mut self,
    slot: u16,
    rect: Rect,
    cursor: Option<crate::app::CursorIcon>,
    handler: PointerCallback,
  ) {
    // Ids apart from `pointer::alloc_region_id`'s small counter values.
    let id = (1 << 63) | (self.layer_id.0 << 16) | u64::from(slot);
    self.register_region(id, rect, cursor, handler);
  }

  pub(crate) fn register_region(
    &mut self,
    id: u64,
    rect: Rect,
    cursor: Option<crate::app::CursorIcon>,
    handler: PointerCallback,
  ) {
    let hit = self.clip.map_or(rect, |c| rect.intersect(&c));
    if hit.is_empty() {
      return;
    }
    let region = PointerRegion { id, rect: hit, handler, cursor, role: pointer::DragRole::None };
    pointer::register_region(region.clone());
    self.events.push(WalkEvent::Pointer(region));
  }

  /// Registers an active IME / soft-keyboard target for the focused input widget.
  pub(crate) fn register_ime(
    &mut self,
    request: crate::text_edit::ImeRequest,
    handler: crate::text_edit::ImeCallback,
  ) {
    crate::text_edit::register_active_ime(request, handler.clone());
    self.events.push(WalkEvent::Ime(request, handler));
  }

  /// Requests a hover cursor icon for this frame (replayed on cached paints too).
  pub(crate) fn set_hover_cursor(&mut self, icon: crate::app::CursorIcon) {
    crate::app::set_hover_cursor_icon(icon);
    self.events.push(WalkEvent::Cursor(icon));
  }

  /// Marks a modal focus barrier: Tab/Shift-Tab will only cycle through focusable widgets
  /// painted after this point until the barrier closes (replayed on cached paints too).
  pub(crate) fn mark_modal_barrier(&mut self) {
    focus::mark_modal_barrier();
    self.events.push(WalkEvent::ModalBarrier);
  }

  /// Registers a drag-and-drop target clipped to the active viewport clip.
  pub(crate) fn register_drop_target(&mut self, handler: crate::drag::DropHandler) {
    let hit = self.clipped_rect();
    if hit.is_empty() {
      return;
    }
    crate::drag::register_target(hit, handler.clone());
    self.events.push(WalkEvent::DropTarget(hit, handler));
  }

  /// Stable [`SemanticsId`] backed by this node's retained layer identity.
  pub(crate) fn semantics_id(&self) -> crate::accessibility::SemanticsId {
    crate::accessibility::SemanticsId(self.layer_id.0)
  }

  /// Registers semantic accessibility metadata & optional action handler for this widget
  /// (replayed automatically on cached display lists).
  pub(crate) fn register_semantics(
    &mut self,
    data: crate::accessibility::SemanticsData,
    handler: Option<crate::accessibility::SemanticsActionHandler>,
  ) {
    let id = self.semantics_id();
    let reg = crate::accessibility::RegisteredSemantics { id, rect: self.rect, data, handler };
    crate::accessibility::register(reg.clone());
    self.events.push(WalkEvent::Semantics(reg));
  }
}

// ---------------------------------------------------------------------------
// Focus
// ---------------------------------------------------------------------------

/// Tab order over the focusable `InputEvent`s of the last painted frame.
///
/// Which listener has the focus is `global_events`' focus id; this module keeps the
/// order and moves that id. A focusable widget rebuilt with a new id keeps the focus
/// by its position.
pub mod focus {
  use super::*;
  use crate::global_events;

  #[derive(Default)]
  pub(crate) struct State {
    entries: Vec<(String, Rect)>,
    current: Option<usize>,
    /// Start index in `entries` of the topmost active modal scope (0 when no modal is open).
    modal_floor: usize,
    /// The next widget to register takes the focus (`request_next`).
    pending: bool,
    /// The focus id this module last set (to tell it from one the app set).
    synced: Option<String>,
  }

  thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
  }

  /// Exchanges this window's Tab order with `other` (see `window`).
  pub(crate) fn swap_window_state(other: &mut State) {
    STATE.with(|s| std::mem::swap(&mut *s.borrow_mut(), other));
  }

  pub(crate) fn begin_frame() {
    STATE.with(|s| {
      let mut s = s.borrow_mut();
      s.entries.clear();
      s.modal_floor = 0;
      s.pending = false;
    });
  }

  /// Traps subsequent Tab/Shift-Tab cycling to focusable widgets painted after this call.
  pub(crate) fn mark_modal_barrier() {
    STATE.with(|s| {
      let mut s = s.borrow_mut();
      s.modal_floor = s.entries.len();
    });
    // Presses, too, reach only what is painted from here on.
    crate::pointer::mark_modal_floor();
  }

  fn active_range(entries_len: usize, modal_floor: usize) -> (usize, usize) {
    if modal_floor < entries_len { (modal_floor, entries_len) } else { (0, entries_len) }
  }

  pub(crate) fn is_pending() -> bool {
    STATE.with(|s| s.borrow().pending)
  }

  pub(crate) fn end_frame() {
    let focused = global_events.current_focus();
    let resync = STATE.with(|s| {
      let mut s = s.borrow_mut();
      let present = focused.as_ref().is_some_and(|f| s.entries.iter().any(|e| &e.0 == f));
      if present || focused.is_none() {
        if focused.is_none() {
          s.current = None;
        }
        return None;
      }
      if focused != s.synced {
        // The app focused something outside the Tab order.
        s.current = None;
        return None;
      }
      // Our widget was rebuilt with a new id: keep the focus at its position.
      let len = s.entries.len();
      s.current = s.current.map(|i| i.min(len.saturating_sub(1))).filter(|_| len > 0);
      let id = s.current.map(|i| s.entries[i].0.clone());
      s.synced = id.clone();
      Some(id)
    });
    if let Some(id) = resync {
      global_events.set_focus(id);
    }
  }

  /// Adds a focusable widget; returns whether it has the focus.
  pub(crate) fn register(id: &str, rect: Rect) -> bool {
    let take = STATE.with(|s| {
      let mut s = s.borrow_mut();
      s.entries.push((id.to_string(), rect));
      std::mem::take(&mut s.pending)
    });
    if take {
      focus_id(id);
    }
    let focused = global_events.is_focused(id);
    if focused {
      STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.current = Some(s.entries.len() - 1);
      });
    }
    focused
  }

  fn focus_id(id: &str) {
    STATE.with(|s| s.borrow_mut().synced = Some(id.to_string()));
    global_events.set_focus(Some(id));
  }

  /// Focuses the widget with `id` (updating `current` if it is in the Tab order).
  pub(crate) fn focus_by_id(id: &str) {
    STATE.with(|s| {
      let mut s = s.borrow_mut();
      s.current = s.entries.iter().position(|e| e.0 == id);
      s.synced = Some(id.to_string());
    });
    global_events.set_focus(Some(id));
  }

  /// Gives focus to the next focusable widget painted after this call. A menu calls it
  /// from `paint` when it opens, so its first item takes the focus.
  pub fn request_next() {
    STATE.with(|s| s.borrow_mut().pending = true);
  }

  /// Focuses the `index`-th focusable widget in paint order (`None` clears focus).
  pub fn set(index: Option<usize>) {
    let id = STATE.with(|s| {
      let mut s = s.borrow_mut();
      match index {
        Some(i) if i < s.entries.len() => {
          s.current = Some(i);
          Some(s.entries[i].0.clone())
        }
        Some(_) => s.current.and_then(|i| s.entries.get(i)).map(|e| e.0.clone()),
        None => {
          s.current = None;
          None
        }
      }
    });
    match id {
      Some(id) => focus_id(&id),
      None if index.is_none() => {
        STATE.with(|s| s.borrow_mut().synced = None);
        global_events.set_focus(None::<String>);
      }
      None => {}
    }
  }

  /// Moves focus to the next focusable widget within the active scope (wraps around).
  pub fn next() {
    let target = STATE.with(|s| {
      let (floor, len) = active_range(s.borrow().entries.len(), s.borrow().modal_floor);
      if len <= floor {
        return None;
      }
      let span = len - floor;
      let cur = s.borrow().current;
      let next = match cur {
        Some(i) if i >= floor && i < len => floor + (i - floor + 1) % span,
        _ => floor,
      };
      Some(next)
    });
    if let Some(i) = target {
      set(Some(i));
    }
  }

  /// Moves focus to the previous focusable widget within the active scope (wraps around).
  pub fn previous() {
    let target = STATE.with(|s| {
      let (floor, len) = active_range(s.borrow().entries.len(), s.borrow().modal_floor);
      if len <= floor {
        return None;
      }
      let span = len - floor;
      let cur = s.borrow().current;
      let prev = match cur {
        Some(i) if i >= floor && i < len => floor + (i - floor + span - 1) % span,
        _ => len - 1,
      };
      Some(prev)
    });
    if let Some(i) = target {
      set(Some(i));
    }
  }

  /// Index of the topmost active modal focus floor (`0` when no modal is open).
  pub fn modal_floor() -> usize {
    STATE.with(|s| s.borrow().modal_floor)
  }

  pub fn current() -> Option<usize> {
    STATE.with(|s| s.borrow().current)
  }

  /// Number of focusable widgets in the last frame.
  pub fn count() -> usize {
    STATE.with(|s| s.borrow().entries.len())
  }

  /// Bounds of the focused widget in the last frame.
  pub fn current_rect() -> Option<Rect> {
    STATE.with(|s| {
      let s = s.borrow();
      s.current.and_then(|i| s.entries.get(i)).map(|e| e.1)
    })
  }
}

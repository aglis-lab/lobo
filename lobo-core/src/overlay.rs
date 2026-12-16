//! Modal barriers, floating [`Overlay`] stacks, [`show_dialog`], [`show_modal_bottom_sheet`],
//! and queued auto-dismissing [`ScaffoldMessenger`] snack bars.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use anymap3::AnyMap;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::focus_on_open;
use crate::render::{Color, Offset, Rect, Renderer, Size};
use crate::task::Slot;
use crate::{
  Alignment, BottomSheet, Callback, Context, Element, EventKey, InputEvent, NodeCx, PointerEvent,
  Positioned, Signal, SnackBar, SnackBarAction, Stack, StackFit, Widget, keys, ui,
};

// ---------------------------------------------------------------------------
// ModalBarrier
// ---------------------------------------------------------------------------

#[derive(Default)]
struct BarrierState {
  region_id: Option<u64>,
}

/// Full-viewport modal scrim that blocks pointer/touch/scroll events to widgets behind it,
/// traps Tab/Shift-Tab focus inside content painted above it, and optionally dismisses on
/// outside tap, Escape, or system Back.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct ModalBarrier {
  /// Optional scrim color; defaults to `theme.color_scheme.scrim.with_opacity(0.45)`.
  #[widget(optional)]
  pub color: Option<Color>,
  /// Whether tapping the barrier or pressing Escape/Back invokes `on_dismiss` (default `true`).
  #[widget(optional)]
  pub dismissible: Option<bool>,
  #[widget(optional)]
  pub on_dismiss: Option<Callback>,
}

impl Element for ModalBarrier {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let dismissible = self.dismissible.unwrap_or(true);
    let body = Widget::from(ModalBarrierBody {
      color: self.color,
      dismissible,
      on_dismiss: self.on_dismiss.clone(),
    });
    if dismissible && let Some(cb) = self.on_dismiss.clone() {
      Some(Widget::from(InputEvent {
        event: Rc::new(move |ev: &EventKey| {
          if ev.key == keys::ESCAPE || ev.key == keys::BACK {
            cb.call();
            ev.handle();
          }
        }),
        focus_id: None,
        focusable: false,
        activate_on_click: None,
        child: Some(body),
      }))
    } else {
      Some(body)
    }
  }
}

struct ModalBarrierBody {
  color: Option<Color>,
  dismissible: bool,
  on_dismiss: Option<Callback>,
}

impl Element for ModalBarrierBody {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(constraints.biggest())
  }

  fn paint(&self, cx: &mut PaintCx) {
    let color = self.color.unwrap_or_else(|| cx.theme().color_scheme.scrim.with_opacity(0.45));
    let rect = cx.rect();
    if color.a > 0 {
      cx.renderer.fill_rect(rect, color, 0.0);
    }
    cx.mark_modal_barrier();
    focus_on_open(cx);

    let state = cx.state::<BarrierState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let dismissible = self.dismissible;
    let on_dismiss = self.on_dismiss.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| {
        if let Some(pos) = ev.is_primary_down() {
          // A button painted above the scrim (in a sheet or dialog) gets its press.
          if crate::pointer::focus_target_at(pos) {
            return false;
          }
          if dismissible && let Some(cb) = &on_dismiss {
            cb.call();
          }
          return true;
        }
        // Block clicks, touches, and scrolls from reaching content behind the scrim.
        matches!(
          ev,
          PointerEvent::Down { .. }
            | PointerEvent::Up { .. }
            | PointerEvent::Scroll { .. }
            | PointerEvent::TouchMove { .. }
            | PointerEvent::TouchUp { .. }
        )
      }),
    );
  }
}

// ---------------------------------------------------------------------------
// Overlay
// ---------------------------------------------------------------------------

type OverlayBuilderFn = Rc<dyn Fn() -> Widget>;

/// One floating entry managed by an [`OverlayController`].
#[derive(Clone)]
pub struct OverlayEntry {
  pub id: u64,
  builder: OverlayBuilderFn,
}

impl PartialEq for OverlayEntry {
  fn eq(&self, other: &Self) -> bool {
    self.id == other.id
  }
}

impl OverlayEntry {
  pub fn new(id: u64, builder: impl Fn() -> Widget + 'static) -> Self {
    OverlayEntry { id, builder: Rc::new(builder) }
  }
}

/// Handle returned when inserting an entry into an [`OverlayController`].
#[derive(Clone)]
pub struct OverlayHandle {
  controller: OverlayController,
  id: u64,
}

impl OverlayHandle {
  pub fn id(&self) -> u64 {
    self.id
  }

  /// Removes this overlay entry if still mounted.
  pub fn remove(&self) {
    self.controller.remove(self.id);
  }
}

/// Manages a stack of floating widgets above an [`Overlay`] subtree (dialogs, sheets, tooltips,
/// popups).
#[derive(Clone)]
pub struct OverlayController {
  entries: Signal<Vec<OverlayEntry>>,
  next_id: Rc<Cell<u64>>,
}

impl Default for OverlayController {
  fn default() -> Self {
    Self::new()
  }
}

impl OverlayController {
  pub fn new() -> Self {
    OverlayController { entries: Signal::new(Vec::new()), next_id: Rc::new(Cell::new(1)) }
  }

  /// Inserts a new overlay widget built by `builder` on top of the stack.
  pub fn insert(&self, builder: impl Fn() -> Widget + 'static) -> OverlayHandle {
    let id = self.next_id.get();
    self.next_id.set(id + 1);
    let mut list = self.entries.peek();
    list.push(OverlayEntry::new(id, builder));
    self.entries.set(list);
    OverlayHandle { controller: self.clone(), id }
  }

  /// Removes the entry with `id`. Returns `true` if found.
  pub fn remove(&self, id: u64) -> bool {
    let mut list = self.entries.peek();
    let before = list.len();
    list.retain(|e| e.id != id);
    if list.len() != before {
      self.entries.set(list);
      true
    } else {
      false
    }
  }

  /// Removes the topmost overlay entry, if any.
  pub fn pop(&self) -> bool {
    let mut list = self.entries.peek();
    if list.pop().is_some() {
      self.entries.set(list);
      true
    } else {
      false
    }
  }

  /// Removes all entries.
  pub fn clear(&self) {
    if !self.entries.peek().is_empty() {
      self.entries.set(Vec::new());
    }
  }

  pub fn len(&self) -> usize {
    self.entries.peek().len()
  }

  pub fn is_empty(&self) -> bool {
    self.entries.peek().is_empty()
  }
}

#[derive(Default)]
struct OverlayMountState {
  controller: Option<OverlayController>,
}

/// Hosts floating [`OverlayEntry`] layers above `child` (Flutter's `Overlay`).
///
/// Automatically installed by [`crate::App`], so `Overlay::of(context)`, [`show_dialog`], and
/// [`show_modal_bottom_sheet`] work anywhere inside an `App`.
#[derive(Widget)]
#[non_exhaustive]
pub struct Overlay {
  #[widget(optional)]
  pub controller: Option<OverlayController>,
  pub child: Widget,
}

impl Overlay {
  /// Returns the nearest enclosing [`OverlayController`].
  pub fn of(context: &Context) -> Option<OverlayController> {
    context.try_read::<OverlayController>().map(|c| (*c).clone())
  }
}

impl Element for Overlay {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<OverlayMountState>();
    let ctrl = self.controller.clone().unwrap_or_else(|| {
      state.borrow_mut().controller.get_or_insert_with(OverlayController::new).clone()
    });
    let mut values = AnyMap::new();
    values.insert(Rc::new(ctrl));
    Some(cx.context().with_scope(values))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(OverlayBody { child: self.child.clone() }))
  }
}

struct OverlayBody {
  child: Widget,
}

impl Element for OverlayBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let ctrl = context.read::<OverlayController>();
    let entries = ctrl.entries.get();
    let mut children = Vec::with_capacity(1 + entries.len());
    children.push(self.child.clone().with_key("overlay:base"));
    for entry in entries {
      children.push((entry.builder)().with_key(entry.id));
    }
    children.push(Widget::from(crate::drag::DragGhost).with_key("overlay:drag-ghost"));
    Some(ui!(Stack { fit: StackFit::Expand, children: children }))
  }
}

/// Context-scoped dismiss callback supplied by [`show_dialog`] when `barrier_dismissible` is true.
#[derive(Clone)]
pub(crate) struct ModalDismissHandler(pub(crate) Callback);

/// Set inside [`show_dialog`]: its barrier already dims the screen and blocks input.
#[derive(Clone)]
pub(crate) struct InModalRoute;

struct ModalDismissScope {
  dismiss: Option<Callback>,
  child: Widget,
}

impl Element for ModalDismissScope {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let mut values = AnyMap::new();
    values.insert(Rc::new(InModalRoute));
    if let Some(cb) = self.dismiss.clone() {
      values.insert(Rc::new(ModalDismissHandler(cb)));
    }
    Some(cx.context().with_scope(values))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(self.child.clone())
  }
}

/// Shows a modal dialog in the nearest [`Overlay`], complete with a click-blocking scrim,
/// focus trapping, and Escape/Back/outside-tap dismissal.
///
/// The `builder` receives a [`Callback`] that closes the dialog when invoked (e.g. from an
/// action button).
pub fn show_dialog(
  context: &Context,
  barrier_dismissible: bool,
  builder: impl Fn(Callback) -> Widget + 'static,
) -> Option<OverlayHandle> {
  let overlay = Overlay::of(context)?;
  let handle_slot: Rc<RefCell<Option<OverlayHandle>>> = Rc::new(RefCell::new(None));
  let builder = Rc::new(builder);
  let close_slot = handle_slot.clone();
  let close = Callback::from(move || {
    if let Some(h) = close_slot.borrow().as_ref() {
      h.remove();
    }
  });
  let close_barrier = close.clone();
  let handle = overlay.insert(move || {
    let dialog = (builder)(close.clone());
    let scoped_dialog = Widget::from(ModalDismissScope {
      dismiss: barrier_dismissible.then(|| close_barrier.clone()),
      child: dialog,
    });
    ui!(Stack {
      fit: StackFit::Expand,
      alignment: Alignment::CENTER,
      children: [
        ModalBarrier { dismissible: barrier_dismissible, on_dismiss: close_barrier.clone() },
        scoped_dialog,
      ],
    })
  });
  *handle_slot.borrow_mut() = Some(handle.clone());
  Some(handle)
}

/// Shows a modal bottom sheet in the nearest [`Overlay`] with scrim, focus trap, and dismissal.
pub fn show_modal_bottom_sheet(
  context: &Context,
  show_drag_handle: bool,
  builder: impl Fn(Callback) -> Widget + 'static,
) -> Option<OverlayHandle> {
  let overlay = Overlay::of(context)?;
  let handle_slot: Rc<RefCell<Option<OverlayHandle>>> = Rc::new(RefCell::new(None));
  let builder = Rc::new(builder);
  let close_slot = handle_slot.clone();
  let close = Callback::from(move || {
    if let Some(h) = close_slot.borrow().as_ref() {
      h.remove();
    }
  });
  let close_barrier = close.clone();
  let handle = overlay.insert(move || {
    let content = (builder)(close.clone());
    ui!(Stack {
      fit: StackFit::Expand,
      children: [
        ModalBarrier { dismissible: true, on_dismiss: close_barrier.clone() },
        Positioned {
          left: 0.0,
          right: 0.0,
          bottom: 0.0,
          child: BottomSheet { show_drag_handle: show_drag_handle, modal: false, child: content },
        },
      ],
    })
  });
  *handle_slot.borrow_mut() = Some(handle.clone());
  Some(handle)
}

// ---------------------------------------------------------------------------
// ScaffoldMessenger (queued auto-dismissing SnackBar)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct QueuedSnackBar {
  id: u64,
  content: Widget,
  action: Option<SnackBarAction>,
  duration_ms: u64,
}

impl PartialEq for QueuedSnackBar {
  fn eq(&self, other: &Self) -> bool {
    self.id == other.id
  }
}

struct MessengerInner {
  next_id: u64,
  queue: VecDeque<QueuedSnackBar>,
  timer: Slot,
}

/// Manages a FIFO queue of [`SnackBar`] notifications with automatic timer dismissal.
#[derive(Clone)]
pub struct ScaffoldMessengerController {
  inner: Rc<RefCell<MessengerInner>>,
  active: Signal<Option<QueuedSnackBar>>,
}

impl Default for ScaffoldMessengerController {
  fn default() -> Self {
    Self::new()
  }
}

impl ScaffoldMessengerController {
  pub fn new() -> Self {
    ScaffoldMessengerController {
      inner: Rc::new(RefCell::new(MessengerInner {
        next_id: 1,
        queue: VecDeque::new(),
        timer: Slot::default(),
      })),
      active: Signal::new(None),
    }
  }

  /// Enqueues a snack bar with `duration_ms` auto-dismiss (default 4000 ms; pass `0` for persistent).
  pub fn show_snack_bar(
    &self,
    content: impl Into<Widget>,
    action: Option<SnackBarAction>,
    duration_ms: u64,
  ) {
    let item = {
      let mut st = self.inner.borrow_mut();
      let id = st.next_id;
      st.next_id += 1;
      let item = QueuedSnackBar { id, content: content.into(), action, duration_ms };
      st.queue.push_back(item.clone());
      if st.queue.len() == 1 { Some(item) } else { None }
    };
    if let Some(first) = item {
      self.activate(first);
    }
  }

  /// Dismisses the currently displayed snack bar and advances to the next queued one, if any.
  pub fn hide_current(&self) {
    let next = {
      let mut st = self.inner.borrow_mut();
      st.timer.cancel();
      st.queue.pop_front();
      st.queue.front().cloned()
    };
    match next {
      Some(item) => self.activate(item),
      None => self.active.set(None),
    }
  }

  /// Clears the active snack bar and all queued items.
  pub fn clear(&self) {
    {
      let mut st = self.inner.borrow_mut();
      st.timer.cancel();
      st.queue.clear();
    }
    self.active.set(None);
  }

  /// Returns `true` if a snack bar is currently visible.
  pub fn has_active(&self) -> bool {
    self.active.peek().is_some()
  }

  fn activate(&self, item: QueuedSnackBar) {
    let id = item.id;
    let duration_ms = item.duration_ms;
    self.active.set(Some(item));
    if duration_ms > 0 {
      #[cfg(not(target_arch = "wasm32"))]
      {
        if tokio::runtime::Handle::try_current().is_ok() {
          let ctrl = self.clone();
          self.inner.borrow().timer.restart(async move {
            tokio::time::sleep(Duration::from_millis(duration_ms)).await;
            let matches_front = ctrl.inner.borrow().queue.front().is_some_and(|q| q.id == id);
            if matches_front {
              ctrl.hide_current();
            }
            Ok(())
          });
        }
      }
      #[cfg(target_arch = "wasm32")]
      {
        let _ = (id, Duration::from_millis(duration_ms));
      }
    }
  }
}

#[derive(Default)]
struct MessengerMountState {
  controller: Option<ScaffoldMessengerController>,
}

/// Provides a [`ScaffoldMessengerController`] to its subtree and displays active [`SnackBar`]s
/// above `child` (Flutter's `ScaffoldMessenger`). Automatically installed by [`crate::App`].
#[derive(Widget)]
#[non_exhaustive]
pub struct ScaffoldMessenger {
  #[widget(optional)]
  pub controller: Option<ScaffoldMessengerController>,
  pub child: Widget,
}

impl ScaffoldMessenger {
  pub fn of(context: &Context) -> Option<ScaffoldMessengerController> {
    context.try_read::<ScaffoldMessengerController>().map(|c| (*c).clone())
  }
}

impl Element for ScaffoldMessenger {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<MessengerMountState>();
    let ctrl = self.controller.clone().unwrap_or_else(|| {
      state.borrow_mut().controller.get_or_insert_with(ScaffoldMessengerController::new).clone()
    });
    let mut values = AnyMap::new();
    values.insert(Rc::new(ctrl));
    Some(cx.context().with_scope(values))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(ScaffoldMessengerBody { child: self.child.clone() }))
  }
}

struct ScaffoldMessengerBody {
  child: Widget,
}

impl Element for ScaffoldMessengerBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let ctrl = context.read::<ScaffoldMessengerController>();
    let active = ctrl.active.get();
    let mut children = vec![self.child.clone().with_key("messenger:base")];
    if let Some(item) = active {
      let mq = crate::media_query::host_media_query();
      let bottom_pad = mq.padding.bottom.max(mq.view_insets.bottom) + 16.0;
      children.push(
        ui!(Positioned {
          left: 16.0,
          right: 16.0,
          bottom: bottom_pad,
          child: SnackBar { content: item.content, action: item.action },
        })
        .with_key(item.id),
      );
    }
    Some(ui!(Stack { fit: StackFit::Expand, children: children }))
  }
}

#[allow(dead_code)]
fn _offset_import_guard(_: Offset) {}

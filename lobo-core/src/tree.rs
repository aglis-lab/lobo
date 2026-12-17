//! Retained tree: one `Node` per mounted widget. A node caches what its
//! widget built, and rebuilds only when a signal it read has changed.
//! Each frame, changed subtrees are laid out and re-recorded into a [`Scene`].
//!
//! When a node rebuilds, its new child widgets are matched against its current
//! child nodes (by key, else by position and type). A matched node is updated in
//! place: it keeps its state, its focus and its own children, which are matched
//! the same way. Only unmatched widgets are mounted, and only unmatched nodes are
//! unmounted.

use std::any::{Any, TypeId};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write;
use std::rc::{Rc, Weak};

use crate::app::{self, CursorIcon};
use crate::layout::{Constraints, InteractionState, LayoutCx, PaintCx, focus, node_state};
use crate::pointer::{self, PointerRegion};
use crate::render::{Frame, LayerId, Offset, Recorder, Rect, Renderer, Scene, Size};
use crate::signal::{Observer, track, wake};
use crate::task::with_owner;
use crate::text_edit::{self, ImeCallback, ImeRequest};
use crate::theme::{TextStyle, ThemeData};
use crate::{Context, Widget, global_events};

const BACKDROP_LAYER: LayerId = LayerId(0);

pub(crate) struct TreeState {
  next_layer: u64,
  pub(crate) removed_layers: Vec<LayerId>,
  pub(crate) layout_dirty: bool,
  pub(crate) dirty_boundaries: Vec<Weak<Node>>,
  pub(crate) last_size: Option<Size>,
  /// Mounted nodes with a global key (`Widget::with_global_key`).
  global_keys: HashMap<u64, Weak<Node>>,
  /// Global-keyed nodes their parent dropped in this update pass: a widget with the same
  /// key mounted elsewhere in the pass takes the node over; the rest are unmounted after.
  inactive: Vec<Rc<Node>>,
}

impl TreeState {
  fn new() -> Self {
    TreeState {
      next_layer: 1,
      removed_layers: Vec::new(),
      layout_dirty: true,
      dirty_boundaries: Vec::new(),
      last_size: None,
      global_keys: HashMap::new(),
      inactive: Vec::new(),
    }
  }

  fn alloc_layer(&mut self) -> LayerId {
    let id = LayerId(self.next_layer);
    self.next_layer += 1;
    id
  }
}

/// Handle for requesting a repaint of a node without rebuilding or laying out.
#[derive(Clone)]
pub struct Repaint {
  dirty: Rc<Cell<bool>>,
}

impl Repaint {
  pub(crate) fn new(dirty: Rc<Cell<bool>>) -> Self {
    Repaint { dirty }
  }

  /// Marks this node's display list dirty and wakes the run loop.
  pub fn mark(&self) {
    self.dirty.set(true);
    wake();
  }
}

/// Handle for laying a node out again (and repainting it) without rebuilding it, e.g. a
/// split whose sizes change on every pointer move. Its own layout re-runs, so it should be
/// a relayout boundary (`Element::is_relayout_boundary`) to keep the work local.
#[derive(Clone)]
pub struct Relayout {
  node: Weak<Node>,
}

impl Relayout {
  /// Marks the node's layout and display list dirty and wakes the run loop.
  pub fn mark(&self) {
    if let Some(node) = self.node.upgrade() {
      node.paint_dirty.set(true);
      node.mark_layout_dirty();
      wake();
    }
  }
}

#[derive(Clone)]
pub(crate) enum WalkEvent {
  Focus {
    id: String,
    hit_rect: Option<Rect>,
    was_focused: bool,
    was_hovered: bool,
    was_pressed: bool,
    activate_on_click: bool,
  },
  Pointer(PointerRegion),
  Ime(ImeRequest, ImeCallback),
  Cursor(CursorIcon),
  ModalBarrier,
  DropTarget(Rect, crate::drag::DropHandler),
  Semantics(crate::accessibility::RegisteredSemantics),
  /// Runs again on every cached replay, in walk order (see `PaintCx::on_walk`).
  Hook(Rc<dyn Fn()>),
  Child(usize, Option<Rect>),
  Overlay(usize),
}

struct Recorded {
  rect: Rect,
  clip: Option<Rect>,
  interaction: InteractionState,
  style: TextStyle,
  events: Vec<WalkEvent>,
}

pub struct Node {
  widget: RefCell<Widget>,
  /// The context this node's widget is built in (set by its parent).
  context: RefCell<Context>,
  /// Replaced on every rebuild, which drops stale subscriptions.
  /// Signals read in `build`, `layout` and `paint` all subscribe it.
  observer: RefCell<Rc<Observer>>,
  composite: Cell<bool>,
  kids: RefCell<Vec<Rc<Node>>>,
  parent: RefCell<Weak<Node>>,
  /// Laid-out size, and position relative to the parent's top-left.
  pub(crate) size: Cell<Size>,
  pub(crate) offset: Cell<Offset>,
  /// Cached constraints from the last layout, used for subtree-only relayout at boundaries.
  last_constraints: Cell<Option<Constraints>>,
  /// Text style in effect here (inherited), from the last layout.
  style: RefCell<TextStyle>,
  /// Widget state kept for the node's whole life: across frames, rebuilds and
  /// in-place updates (`LayoutCx::state`, `NodeCx::state`), e.g. a list's scroll offset.
  state: RefCell<Option<Rc<dyn Any>>>,
  pub(crate) layer_id: LayerId,
  tree: Rc<RefCell<TreeState>>,
  paint_dirty: Rc<Cell<bool>>,
  recorded: RefCell<Option<Recorded>>,
}

/// What `Element::attach`, `dispose` and `scope` get: the node's context, state, and repaint handle.
pub struct NodeCx<'a> {
  context: &'a Context,
  state: &'a RefCell<Option<Rc<dyn Any>>>,
  repaint: &'a Rc<Cell<bool>>,
  node: Weak<Node>,
}

impl NodeCx<'_> {
  /// The context the widget is built in (from its parent).
  pub fn context(&self) -> &Context {
    self.context
  }

  /// The node's state (same value as `LayoutCx::state` / `PaintCx::state`); created
  /// with `Default` on first use and dropped when the node is unmounted.
  pub fn state<T: Default + 'static>(&self) -> Rc<RefCell<T>> {
    node_state(self.state)
  }

  /// Returns a handle that schedules a repaint of this node on `mark()`.
  pub fn repaint(&self) -> Repaint {
    Repaint { dirty: self.repaint.clone() }
  }

  /// Returns a handle that re-runs this node's layout on `mark()`, without a rebuild.
  pub fn relayout(&self) -> Relayout {
    Relayout { node: self.node.clone() }
  }
}

impl Node {
  pub fn mount(widget: Widget, context: Context) -> Rc<Node> {
    let tree = Rc::new(RefCell::new(TreeState::new()));
    let root = Node::mount_with(widget, context, tree, Weak::new());
    root.drop_inactive();
    root
  }

  fn mount_with(
    widget: Widget,
    context: Context,
    tree: Rc<RefCell<TreeState>>,
    parent: Weak<Node>,
  ) -> Rc<Node> {
    let layer_id = tree.borrow_mut().alloc_layer();
    let node = Rc::new(Node {
      widget: RefCell::new(widget),
      context: RefCell::new(context),
      observer: RefCell::new(Observer::new()),
      composite: Cell::new(false),
      kids: RefCell::new(Vec::new()),
      parent: RefCell::new(parent),
      size: Cell::new(Size::ZERO),
      offset: Cell::new(Offset::ZERO),
      last_constraints: Cell::new(None),
      style: RefCell::new(TextStyle::default()),
      state: RefCell::new(None),
      layer_id,
      tree,
      paint_dirty: Rc::new(Cell::new(true)),
      recorded: RefCell::new(None),
    });
    if let Some(key) = node.widget.borrow().global_key {
      node.tree.borrow_mut().global_keys.insert(key, Rc::downgrade(&node));
    }
    node.attach();
    node.rebuild();
    node
  }

  /// The widget currently on this node.
  pub fn widget(&self) -> Widget {
    self.widget.borrow().clone()
  }

  /// The context this node's widget is built in.
  pub fn context(&self) -> Context {
    self.context.borrow().clone()
  }

  fn attach(self: &Rc<Self>) {
    let (widget, context) = (self.widget(), self.context());
    with_owner(context.task_owner(), || {
      widget.element.attach(&NodeCx {
        context: &context,
        state: &self.state,
        repaint: &self.paint_dirty,
        node: Rc::downgrade(self),
      })
    });
  }

  /// Puts `widget` (same type as the current one) on this node, built in `context`,
  /// and rebuilds the node, unless both are the very same as before.
  fn update_with(self: &Rc<Self>, widget: Widget, context: Context) {
    let old_widget = self.widget.borrow().clone();
    let same_ctx = self.context.borrow().same(&context);
    if same_ctx && Rc::ptr_eq(&old_widget.element, &widget.element) {
      return;
    }
    if same_ctx
      && let Some(old_any) = old_widget.element.as_any()
      && !widget.element.should_repaint(old_any)
    {
      *self.widget.borrow_mut() = widget;
      return;
    }
    *self.widget.borrow_mut() = widget;
    *self.context.borrow_mut() = context;
    self.attach();
    self.rebuild();
  }

  fn mark_layout_dirty(self: &Rc<Self>) {
    // Walk up to the nearest already-laid-out relayout boundary; if found, only relayout that
    // subtree instead of invalidating the entire root tree.
    let mut cur = Some(Rc::clone(self));
    while let Some(node) = cur {
      if let Some(c) = node.last_constraints.get()
        && node.widget.borrow().element.is_relayout_boundary(c)
      {
        let mut tree = node.tree.borrow_mut();
        if !tree.layout_dirty {
          let weak = Rc::downgrade(&node);
          if !tree.dirty_boundaries.iter().any(|w| w.ptr_eq(&weak)) {
            tree.dirty_boundaries.push(weak);
          }
        }
        return;
      }
      cur = node.parent.borrow().upgrade();
    }
    self.tree.borrow_mut().layout_dirty = true;
  }

  fn rebuild(self: &Rc<Self>) {
    self.paint_dirty.set(true);
    self.mark_layout_dirty();

    let observer = Observer::new();
    *self.observer.borrow_mut() = observer.clone();

    let (widget, context) = (self.widget(), self.context());
    // Tasks started while building belong to the nearest `Provider` above.
    let (built, scope, children) = with_owner(context.task_owner(), || {
      let (built, scope) = track(&observer, || {
        let built = widget.element.build(&context);
        let scope = widget.element.scope(&NodeCx {
          context: &context,
          state: &self.state,
          repaint: &self.paint_dirty,
          node: Rc::downgrade(self),
        });
        (built, scope)
      });
      let children = if built.is_none() { widget.element.children() } else { Vec::new() };
      (built, scope, children)
    });
    self.composite.set(built.is_some());
    let widgets = match built {
      Some(w) => vec![w],
      None => children,
    };
    let child_context = scope.unwrap_or(context);
    // Outside `track`: children subscribe themselves, not us.
    self.reconcile(widgets, child_context);
  }

  /// Matches `widgets` against the current children: a keyed widget takes the old
  /// child with the same key and type, an unkeyed one the unkeyed old child of the same
  /// type at the same index. Matched children are updated, the rest mounted, and old
  /// children nobody took are unmounted (before the new ones are mounted).
  fn reconcile(self: &Rc<Self>, widgets: Vec<Widget>, context: Context) {
    let mut old: Vec<Option<Rc<Node>>> =
      std::mem::take(&mut *self.kids.borrow_mut()).into_iter().map(Some).collect();
    let mut keyed: HashMap<(TypeId, u64), usize> = HashMap::new();
    for (i, kid) in old.iter().enumerate() {
      let w = kid.as_ref().unwrap().widget.borrow();
      if let Some(key) = w.key {
        keyed.entry((w.type_id, key)).or_insert(i);
      }
    }
    let matched: Vec<Option<Rc<Node>>> = widgets
      .iter()
      .enumerate()
      .map(|(i, w)| match w.key {
        Some(key) => keyed.remove(&(w.type_id, key)).and_then(|j| old[j].take()),
        None => {
          let fits = old.get(i).and_then(Option::as_ref).is_some_and(|kid| {
            let k = kid.widget.borrow();
            k.key.is_none() && k.type_id == w.type_id
          });
          if fits { old[i].take() } else { None }
        }
      })
      .collect();
    // Global-keyed nodes, also inside dropped subtrees, wait until the end of the pass for
    // a new parent.
    let (mut inactive, dropped): (Vec<_>, Vec<_>) =
      old.into_iter().flatten().partition(|kid| kid.widget.borrow().global_key.is_some());
    if !self.tree.borrow().global_keys.is_empty() {
      dropped.iter().for_each(|n| n.collect_global(&mut inactive));
    }
    drop(dropped);
    self.tree.borrow_mut().inactive.extend(inactive);

    let parent_weak = Rc::downgrade(self);
    let kids = widgets
      .into_iter()
      .zip(matched)
      .map(|(w, kid)| match kid.or_else(|| self.take_global(&w)) {
        Some(kid) => {
          *kid.parent.borrow_mut() = parent_weak.clone();
          kid.update_with(w, context.clone());
          kid
        }
        None => Node::mount_with(w, context.clone(), self.tree.clone(), parent_weak.clone()),
      })
      .collect();
    *self.kids.borrow_mut() = kids;
  }

  /// The node already mounted for `widget`'s global key, taken from where it was: from the
  /// nodes dropped earlier in this pass, or from its current parent (which is then
  /// repainted). `None` without a global key, for another widget type, or when the node is
  /// this node or one of its ancestors.
  fn take_global(self: &Rc<Self>, widget: &Widget) -> Option<Rc<Node>> {
    let key = widget.global_key?;
    let fits = |n: &Rc<Node>| {
      let w = n.widget.borrow();
      w.global_key == Some(key) && w.type_id == widget.type_id
    };
    let mut tree = self.tree.borrow_mut();
    if let Some(i) = tree.inactive.iter().position(fits) {
      return Some(tree.inactive.swap_remove(i));
    }
    let node = tree.global_keys.get(&key)?.upgrade().filter(fits)?;
    drop(tree);
    let mut up = Some(self.clone());
    while let Some(n) = up {
      if Rc::ptr_eq(&n, &node) {
        return None;
      }
      up = n.parent.borrow().upgrade();
    }
    let parent = node.parent.borrow().upgrade()?;
    // A parent in the middle of its own reconcile holds its children elsewhere.
    let mut kids = parent.kids.try_borrow_mut().ok()?;
    let at = kids.iter().position(|k| Rc::ptr_eq(k, &node))?;
    kids.remove(at);
    drop(kids);
    parent.paint_dirty.set(true);
    parent.mark_layout_dirty();
    Some(node)
  }

  /// The topmost global-keyed nodes below this one.
  fn collect_global(&self, out: &mut Vec<Rc<Node>>) {
    for kid in self.kids.borrow().iter() {
      if kid.widget.borrow().global_key.is_some() {
        out.push(kid.clone());
      } else {
        kid.collect_global(out);
      }
    }
  }

  /// Unmounts the global-keyed nodes no widget took over in this pass.
  fn drop_inactive(&self) {
    loop {
      let inactive = std::mem::take(&mut self.tree.borrow_mut().inactive);
      if inactive.is_empty() {
        return;
      }
      // Dropping may unmount global-keyed descendants into the list again.
      drop(inactive);
    }
  }

  /// Advances active declarative animations and rebuilds nodes whose signals changed;
  /// clean nodes are only walked. Returns whether anything was rebuilt.
  pub fn update(self: &Rc<Self>) -> bool {
    crate::anim::tick_animations();
    crate::scroll::tick_scroll_animations();
    let rebuilt = self.update_inner();
    self.drop_inactive();
    rebuilt
  }

  fn update_inner(self: &Rc<Self>) -> bool {
    let mut rebuilt = false;
    if self.observer.borrow().is_dirty() {
      self.rebuild();
      rebuilt = true;
    }
    // Children kept by the rebuild (or untouched by it) may be dirty themselves.
    let kids = self.kids.borrow().clone();
    for kid in kids {
      rebuilt |= kid.update_inner();
    }
    rebuilt
  }

  /// Size and position from the last layout, on the canvas, given the parent's origin.
  pub fn rect_in(&self, parent_origin: Offset) -> Rect {
    Rect::from_origin(parent_origin + self.offset.get(), self.size.get())
  }

  /// Lays this node out within `constraints`; returns (and stores) its size.
  /// `inherited` is the text style in effect here.
  pub fn layout(
    &self,
    constraints: Constraints,
    renderer: &dyn Renderer,
    inherited: &TextStyle,
  ) -> Size {
    let widget = self.widget();
    let theme = ThemeData::of(&self.context.borrow());
    let kids = self.kids.borrow().clone();
    // A child the widget doesn't place sits at the top-left.
    for kid in &kids {
      kid.offset.set(Offset::ZERO);
    }
    let observer = self.observer.borrow().clone();
    let size = track(&observer, || {
      let mut cx = LayoutCx {
        kids: &kids,
        renderer,
        theme: &theme,
        style: inherited,
        child_style: inherited.clone(),
        state: &self.state,
      };
      widget.element.layout(&mut cx, constraints)
    });
    let size = constraints.constrain(size);
    self.size.set(size);
    self.last_constraints.set(Some(constraints));
    *self.style.borrow_mut() = inherited.clone();
    size
  }

  fn run_pending_layout(&self, size: Size, measurer: &dyn Renderer) {
    let (full_relayout, boundaries) = {
      let mut tree = self.tree.borrow_mut();
      let full = tree.layout_dirty || tree.last_size != Some(size);
      tree.layout_dirty = false;
      tree.last_size = Some(size);
      let boundaries = std::mem::take(&mut tree.dirty_boundaries);
      (full, boundaries)
    };
    if full_relayout {
      self.layout(Constraints::tight(size), measurer, &TextStyle::default());
    } else {
      for weak in boundaries {
        if let Some(boundary) = weak.upgrade()
          && let Some(c) = boundary.last_constraints.get()
        {
          let style = boundary.style.borrow().clone();
          boundary.layout(c, measurer, &style);
        }
      }
    }
  }

  /// Lays out if needed, re-records changed nodes into `scene`, and produces an owned [`Frame`]
  /// for a render thread without touching any rendering backend.
  pub fn build_frame(
    &self,
    scene: &mut Scene,
    measurer: &dyn Renderer,
    scale: f32,
  ) -> Option<Frame> {
    self.build_frame_inner(scene, measurer, scale, true)
  }

  /// Like [`Node::build_frame`], without touching the global keyboard focus ring.
  #[cfg(debug_assertions)]
  pub(crate) fn build_frame_isolated(
    &self,
    scene: &mut Scene,
    measurer: &dyn Renderer,
    scale: f32,
  ) -> Option<Frame> {
    self.build_frame_inner(scene, measurer, scale, false)
  }

  /// Lays out if needed, re-records changed nodes into `scene`, and submits the damaged batch.
  /// Returns the damaged rect, or `None` when nothing changed.
  pub fn present(&self, scene: &mut Scene, backend: &mut dyn Renderer) -> Option<Rect> {
    let frame = self.build_frame_inner(scene, backend, 1.0, true)?;
    backend.draw_batch(frame.damage, &frame.cmds);
    Some(frame.damage)
  }

  /// Like [`Node::present`], without touching the global keyboard focus ring.
  /// Used for standalone overlay trees (e.g. `PerfLayer`) rendered to a separate renderer.
  #[cfg(debug_assertions)]
  pub(crate) fn present_isolated(
    &self,
    scene: &mut Scene,
    backend: &mut dyn Renderer,
  ) -> Option<Rect> {
    let frame = self.build_frame_inner(scene, backend, 1.0, false)?;
    backend.draw_batch(frame.damage, &frame.cmds);
    Some(frame.damage)
  }

  fn build_frame_inner(
    &self,
    scene: &mut Scene,
    measurer: &dyn Renderer,
    scale: f32,
    manage_focus: bool,
  ) -> Option<Frame> {
    let removed = std::mem::take(&mut self.tree.borrow_mut().removed_layers);
    for id in removed {
      scene.remove(id);
    }

    let size = measurer.size();
    self.run_pending_layout(size, measurer);

    let mut backdrop = Recorder::new(measurer);
    backdrop.clear(ThemeData::of(&self.context.borrow()).color_scheme.surface);
    backdrop.child(self.layer_id);
    scene.set_root(BACKDROP_LAYER);
    scene.set(BACKDROP_LAYER, backdrop.finish());

    if manage_focus {
      focus::begin_frame();
      pointer::begin_frame();
      crate::raw_input::begin_frame();
      text_edit::begin_ime_frame();
      app::begin_hover_cursor_frame();
      crate::drag::begin_frame();
      crate::accessibility::begin_frame();
    }
    let mut overlays = VecDeque::new();
    self.walk_paint(
      Offset::ZERO,
      InteractionState::default(),
      None,
      scene,
      measurer,
      &mut overlays,
    );
    while let Some((node, origin, interaction)) = overlays.pop_front() {
      node.walk_paint(origin, interaction, None, scene, measurer, &mut overlays);
    }
    if manage_focus {
      focus::end_frame();
    }

    scene.build_frame(size, scale)
  }

  /// Like [`Node::build_frame`], returning UI-thread phase timings alongside the owned [`Frame`].
  #[cfg(debug_assertions)]
  pub fn build_frame_timed(
    &self,
    scene: &mut Scene,
    measurer: &dyn Renderer,
    scale: f32,
  ) -> (Option<Frame>, crate::FrameTimings) {
    let removed = std::mem::take(&mut self.tree.borrow_mut().removed_layers);
    for id in removed {
      scene.remove(id);
    }

    let size = measurer.size();
    let t_layout = web_time::Instant::now();
    self.run_pending_layout(size, measurer);
    let layout_ms = t_layout.elapsed().as_secs_f32() * 1000.0;

    let t_paint = web_time::Instant::now();
    let mut backdrop = Recorder::new(measurer);
    backdrop.clear(ThemeData::of(&self.context.borrow()).color_scheme.surface);
    backdrop.child(self.layer_id);
    scene.set_root(BACKDROP_LAYER);
    scene.set(BACKDROP_LAYER, backdrop.finish());

    focus::begin_frame();
    pointer::begin_frame();
    crate::raw_input::begin_frame();
    text_edit::begin_ime_frame();
    app::begin_hover_cursor_frame();
    crate::drag::begin_frame();
    crate::accessibility::begin_frame();
    let mut overlays = VecDeque::new();
    self.walk_paint(
      Offset::ZERO,
      InteractionState::default(),
      None,
      scene,
      measurer,
      &mut overlays,
    );
    while let Some((node, origin, interaction)) = overlays.pop_front() {
      node.walk_paint(origin, interaction, None, scene, measurer, &mut overlays);
    }
    focus::end_frame();
    let paint_ms = t_paint.elapsed().as_secs_f32() * 1000.0;

    let (frame, scene_ms) = scene.build_frame_timed(size, scale);
    let cmd_count = frame.as_ref().map_or(0, |f| f.cmds.len());
    let timings = crate::FrameTimings {
      update_ms: 0.0,
      layout_ms,
      paint_ms,
      scene_ms,
      raster_ms: 0.0,
      present_ms: 0.0,
      cmd_count,
    };
    (frame, timings)
  }

  /// Like [`Node::present`], also returning per-phase [`FrameTimings`](crate::FrameTimings).
  #[cfg(debug_assertions)]
  pub fn present_timed(
    &self,
    scene: &mut Scene,
    backend: &mut dyn Renderer,
  ) -> (Option<Rect>, crate::FrameTimings) {
    let (frame, mut timings) = self.build_frame_timed(scene, backend, 1.0);
    let Some(frame) = frame else {
      return (None, timings);
    };
    let t_raster = web_time::Instant::now();
    backend.draw_batch(frame.damage, &frame.cmds);
    timings.raster_ms = t_raster.elapsed().as_secs_f32() * 1000.0;
    (Some(frame.damage), timings)
  }

  /// Walks this node for retained painting, re-recording its layer only when invalidated.
  pub(crate) fn walk_paint(
    &self,
    parent_origin: Offset,
    interaction: InteractionState,
    clip: Option<Rect>,
    scene: &mut Scene,
    backend: &dyn Renderer,
    overlays: &mut VecDeque<(Rc<Node>, Offset, InteractionState)>,
  ) {
    let rect = self.rect_in(parent_origin);
    let style = self.style.borrow().clone();
    let kids = self.kids.borrow().clone();

    let cached_events = if !self.paint_dirty.get() {
      self.recorded.borrow().as_ref().and_then(|rec| {
        if rec.rect != rect
          || rec.clip != clip
          || rec.interaction != interaction
          || rec.style != style
        {
          return None;
        }
        let mut pending = focus::is_pending();
        for event in &rec.events {
          if let WalkEvent::Focus { id, was_focused, was_hovered, was_pressed, .. } = event {
            let now_focused = pending || global_events.is_focused(id);
            pending = false;
            let now_hovered = pointer::is_focus_hovered(id);
            let now_pressed = pointer::is_focus_pressed(id);
            if now_focused != *was_focused
              || now_hovered != *was_hovered
              || now_pressed != *was_pressed
            {
              return None;
            }
          }
        }
        Some(rec.events.clone())
      })
    } else {
      None
    };

    if let Some(events) = cached_events {
      let mut cur = interaction;
      for event in events {
        match event {
          WalkEvent::Focus { id, hit_rect, activate_on_click, .. } => {
            cur.focused |= focus::register(&id, rect);
            if let Some(hr) = hit_rect {
              pointer::register_focus_target(&id, hr, activate_on_click);
            }
            cur.hovered |= pointer::is_focus_hovered(&id);
            cur.pressed |= pointer::is_focus_pressed(&id);
          }
          WalkEvent::Pointer(region) => {
            pointer::register_region(region);
          }
          WalkEvent::Ime(req, cb) => {
            text_edit::register_active_ime(req, cb);
          }
          WalkEvent::Cursor(icon) => {
            app::set_hover_cursor_icon(icon);
          }
          WalkEvent::ModalBarrier => {
            focus::mark_modal_barrier();
          }
          WalkEvent::DropTarget(r, cb) => {
            crate::drag::register_target(r, cb);
          }
          WalkEvent::Semantics(reg) => {
            crate::accessibility::register(reg);
          }
          WalkEvent::Hook(hook) => hook(),
          WalkEvent::Child(i, child_clip) => {
            kids[i].walk_paint(rect.origin(), cur, child_clip, scene, backend, overlays);
          }
          WalkEvent::Overlay(i) => {
            overlays.push_back((kids[i].clone(), rect.origin(), cur));
          }
        }
      }
      return;
    }

    self.paint_dirty.set(false);
    let widget = self.widget();
    let theme = ThemeData::of(&self.context.borrow());
    let observer = self.observer.borrow().clone();
    let mut events = Vec::new();
    let list = track(&observer, || {
      let mut cx = PaintCx {
        renderer: Recorder::new(backend),
        layer_id: self.layer_id,
        rect,
        kids: &kids,
        theme: &theme,
        style: &style,
        interaction,
        clip,
        paint_dirty: &self.paint_dirty,
        state: &self.state,
        backend,
        scene,
        overlays,
        events: &mut events,
      };
      widget.element.paint(&mut cx);
      cx.renderer.finish()
    });
    scene.set(self.layer_id, list);
    *self.recorded.borrow_mut() = Some(Recorded { rect, clip, interaction, style, events });
  }

  /// Prints the widget tree (one line per node); never calls `build`.
  /// Composite widgets are shown as `Name()`.
  pub fn debug_tree(&self, depth: usize, out: &mut String) {
    let suffix = if self.composite.get() { "()" } else { "" };
    writeln!(out, "{}{}{}", "  ".repeat(depth), self.widget.borrow().name(), suffix).unwrap();
    for kid in self.kids.borrow().iter() {
      kid.debug_tree(depth + 1, out);
    }
  }
}

impl Drop for Node {
  fn drop(&mut self) {
    let widget = self.widget.get_mut().clone();
    {
      let mut tree = self.tree.borrow_mut();
      tree.removed_layers.push(self.layer_id);
      if let Some(key) = widget.global_key
        && tree.global_keys.get(&key).is_some_and(|w| w.upgrade().is_none())
      {
        tree.global_keys.remove(&key);
      }
    }
    let context = self.context.get_mut().clone();
    widget.element.dispose(&NodeCx {
      context: &context,
      state: &self.state,
      repaint: &self.paint_dirty,
      node: Weak::new(),
    });
  }
}

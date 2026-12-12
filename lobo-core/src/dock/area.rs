//! [`DockArea`], the panel parent: lays out one area of the layout, hosts its floating
//! frames and drop preview, takes dropped panels and provides the [`DockController`].

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::{
  Center, Constraints, Context, CursorIcon, DragData, DragTarget, Element, EventKey, InputEvent,
  LayoutCx, NodeCx, Offset, Overlay, PaintCx, Rect, Relayout, SecondaryWindow, Signal, Size, Text,
  TextStyle, Theme, ThemeData, Widget, current_ime_request, drag, keys, ui,
};
use anymap3::AnyMap;

use crate::dock::controller::DockController;
use crate::dock::drop::{
  DockDrag, Dragged, DropOverlay, Metrics, Preview, child_mins, content_at, frame_rect, hit_test,
};
use crate::dock::floating::FloatingFrame;
use crate::dock::split::DockSplit;
use crate::dock::tabs::DockTabs;
use crate::dock::theme::DockTheme;
use crate::dock::tree::{
  AreaId, ChildSize, DockNode, DockRect, DropTarget, FloatingPanel, NodeId, PanelId,
};

/// Decides which panels a [`DockArea`] takes.
#[derive(Clone)]
pub struct PanelFilter(Rc<dyn Fn(&PanelId) -> bool>);

impl<F: Fn(&PanelId) -> bool + 'static> From<F> for PanelFilter {
  fn from(f: F) -> Self {
    PanelFilter(Rc::new(f))
  }
}

/// Shows the area `area` of the controller's layout: splits with draggable splitters, tab
/// groups, floating frames and maximized panels. Panels dragged by their tab can be dropped
/// on it, as a tab or a split, unless `accepts` refuses them. Its subtree can read the
/// controller with `context.read::<DockController>()`.
#[derive(crate::Widget)]
#[non_exhaustive]
pub struct DockArea {
  pub controller: DockController,
  pub area: String,
  #[widget(optional)]
  pub accepts: Option<PanelFilter>,
  /// Defaults to [`DockTheme::from_theme`] of the app theme.
  #[widget(optional)]
  pub theme: Option<DockTheme>,
}

/// The pointer press an area is following (one at a time).
#[derive(Clone, Debug)]
pub(crate) enum Press {
  /// On a tab; `dragging` once it moved past the drag threshold.
  Tab { panel: PanelId, at: Offset, dragging: bool },
  /// On the splitter after child `index` of `split`, with the sizes when it was pressed.
  Splitter { split: NodeId, index: usize, start: f32, sizes: Vec<ChildSize>, px: Vec<f32> },
  /// On a floating frame's title bar (`edges == 0`) or its edges (`LEFT | TOP | ...`).
  Frame { root: NodeId, at: Offset, start: DockRect, edges: u8, dragging: bool },
}

/// Transient state of one mounted area: what drags and splitters change between layout
/// changes, and geometry the widgets report.
#[derive(Default)]
pub(crate) struct AreaShared {
  pub hover: Signal<Option<Preview>>,
  pub target: RefCell<Option<DropTarget>>,
  /// The area's rect on the canvas, from the last paint.
  pub area_rect: Cell<Rect>,
  /// Split sizes while their splitter is dragged, by split.
  pub live_sizes: RefCell<HashMap<NodeId, Vec<ChildSize>>>,
  /// Floating frame rects while they are moved or resized, by root node.
  pub live_rects: RefCell<HashMap<NodeId, DockRect>>,
  /// Children's pixel sizes of each split, from the last layout.
  pub px: RefCell<HashMap<NodeId, Vec<f32>>>,
  pub relayout: RefCell<HashMap<NodeId, Relayout>>,
  pub frame_relayout: RefCell<Option<Relayout>>,
  pub tab_widths: RefCell<HashMap<PanelId, f32>>,
  /// Horizontal scroll of each tab strip.
  pub scroll: RefCell<HashMap<NodeId, f32>>,
  pub press: RefCell<Option<Press>>,
  /// The last click, for double clicks.
  pub last_click: RefCell<Option<(String, web_time::Instant)>>,
  /// The group whose overflow list of tabs is open.
  pub overflow: Signal<Option<NodeId>>,
}

impl AreaShared {
  /// Whether this click on `what` follows another one quickly (and records it).
  pub fn double_click(&self, what: String) -> bool {
    let now = web_time::Instant::now();
    let mut last = self.last_click.borrow_mut();
    let double =
      last.as_ref().is_some_and(|(w, t)| *w == what && now.duration_since(*t).as_millis() < 400);
    *last = if double { None } else { Some((what, now)) };
    double
  }
}

/// What every widget of an area gets.
#[derive(Clone)]
pub(crate) struct AreaCx {
  pub controller: DockController,
  pub area: AreaId,
  pub theme: Rc<DockTheme>,
  pub shared: Rc<AreaShared>,
  pub accepts: Option<PanelFilter>,
  /// In a floating panel's own window: a node of that floating panel.
  pub window: Option<NodeId>,
}

impl AreaCx {
  pub fn with_metrics<R>(&self, f: impl FnOnce(&Metrics) -> R) -> R {
    let widths = self.shared.tab_widths.borrow();
    let scroll = self.shared.scroll.borrow();
    let tab_width = |p: &PanelId| widths.get(p).copied().unwrap_or(0.0);
    let scroll_of = |n: NodeId| scroll.get(&n).copied().unwrap_or(0.0);
    f(&Metrics {
      registry: self.controller.registry(),
      tab_height: self.theme.tab_height,
      title_height: self.theme.title_height,
      tab_width: &tab_width,
      scroll: &scroll_of,
      window: self.window,
    })
  }

  pub fn live_rect(&self, id: NodeId) -> Option<DockRect> {
    self.shared.live_rects.borrow().get(&id).copied()
  }

  pub fn relayout_frames(&self) {
    if let Some(r) = self.shared.frame_relayout.borrow().as_ref() {
      r.mark();
    }
  }

  /// The widget for `node`, keyed by its id.
  pub fn node_widget(&self, node: &DockNode) -> Widget {
    match node {
      DockNode::Split { id, axis, children, sizes } => {
        let mins = self.with_metrics(|m| child_mins(*axis, children, m));
        let defaults = children.iter().map(|c| self.controller.default_size(*id, c.id())).collect();
        Widget::from(DockSplit {
          cx: self.clone(),
          id: *id,
          axis: *axis,
          sizes: sizes.clone(),
          mins,
          defaults,
          children: children.iter().map(|c| self.node_widget(c)).collect(),
        })
        .with_key(*id)
      }
      DockNode::Tabs { id, panels, active } => Widget::from(DockTabs {
        cx: self.clone(),
        id: *id,
        panels: panels.clone(),
        active: *active,
      })
      .with_key(*id),
      DockNode::Empty => {
        let style = TextStyle { color: Some(self.theme.text), ..TextStyle::default() };
        ui!(Center { child: Text { text: "Drop a panel here", style } })
      }
    }
  }
}

#[derive(Default)]
struct AreaState {
  shared: Rc<AreaShared>,
  /// The last parent context and the child context made from it.
  scope: Option<(Context, Context)>,
}

/// The child context of an area: it provides the controller and the area's shared state.
fn area_scope(cx: &NodeCx, controller: &DockController) -> Context {
  let state = cx.state::<AreaState>();
  let mut state = state.borrow_mut();
  let parent = cx.context();
  if let Some((last, child)) = &state.scope
    && last.same(parent)
  {
    return child.clone();
  }
  let mut values = AnyMap::new();
  values.insert(Rc::new(controller.clone()));
  values.insert(state.shared.clone());
  let child = parent.with_scope(values);
  state.scope = Some((parent.clone(), child.clone()));
  child
}

impl Element for DockArea {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    Some(area_scope(cx, &self.controller))
  }

  fn build(&self, _: &Context) -> Option<Widget> {
    Some(Widget::from(AreaBody {
      controller: self.controller.clone(),
      area: self.area.clone(),
      accepts: self.accepts.clone(),
      theme: self.theme.clone(),
      window: None,
    }))
  }
}

/// The content of a floating panel's own OS window: that floating panel, docked in the
/// window, on the app's one controller.
struct FloatWindow {
  controller: DockController,
  area: AreaId,
  root: NodeId,
  accepts: Option<PanelFilter>,
  theme: DockTheme,
  app_theme: ThemeData,
}

impl Element for FloatWindow {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    Some(area_scope(cx, &self.controller))
  }

  fn build(&self, _: &Context) -> Option<Widget> {
    let body = Widget::from(AreaBody {
      controller: self.controller.clone(),
      area: self.area.clone(),
      accepts: self.accepts.clone(),
      theme: Some(self.theme.clone()),
      window: Some(self.root),
    });
    Some(ui!(Theme { data: self.app_theme.clone(), child: Overlay { child: body } }))
  }
}

/// Built inside the area's scope, so it reads the area's shared state.
struct AreaBody {
  controller: DockController,
  area: AreaId,
  accepts: Option<PanelFilter>,
  theme: Option<DockTheme>,
  /// Set in a floating panel's own window (see `FloatWindow`).
  window: Option<NodeId>,
}

impl Element for AreaBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let app_theme = ThemeData::of(context);
    let theme = self.theme.clone().unwrap_or_else(|| DockTheme::from_theme(&app_theme));
    let cx = AreaCx {
      controller: self.controller.clone(),
      area: self.area.clone(),
      theme: Rc::new(theme),
      shared: context.read::<AreaShared>(),
      accepts: self.accepts.clone(),
      window: self.window,
    };
    let layout = self.controller.layout().get();
    let tree = layout.tree(&self.area).cloned().unwrap_or_default();
    let mut children = Vec::new();
    let mut floats = Vec::new();
    let mut windows = Vec::new();
    if let Some(w) = self.window {
      let node = tree.floating.iter().find(|f| f.node.find_node(w).is_some()).map(|f| &f.node);
      children.push(cx.node_widget(node.unwrap_or(&DockNode::Empty)).with_key("docked"));
    } else {
      let maximized = tree.maximized.as_ref().and_then(|p| crate::dock::drop::group_of(&tree, p));
      children.push(cx.node_widget(maximized.unwrap_or(&tree.root)).with_key("docked"));
      for f in &tree.floating {
        let Some(id) = f.node.id() else { continue };
        if !crate::dock::drop::in_area(f) {
          windows.push(os_window(&cx, f, &app_theme));
          continue;
        }
        floats.push((id, f.rect));
        children.push(FloatingFrame::widget(&cx, f));
      }
    }
    let overlay = DropOverlay {
      hover: cx.shared.hover.clone(),
      color: cx.theme.drop_preview,
      accent: cx.theme.accent,
    };
    children.push(Widget::from(overlay).with_key("drop-overlay"));
    children.extend(windows);
    let frame = Widget::from(AreaFrame { cx: cx.clone(), floats, children });
    let (on_move, on_leave, on_drop) = (cx.clone(), cx.clone(), cx.clone());
    let keys = cx.clone();
    Some(ui!(InputEvent {
      event: move |e: &EventKey| shortcut(&keys, e),
      child: DragTarget {
        can_accept: |d: &DragData| d.get::<DockDrag>().is_some(),
        on_move: move |d: DragData| hover(&on_move, &d),
        on_leave: move || {
          on_leave.shared.hover.set(None);
          on_leave.shared.target.borrow_mut().take();
        },
        on_drop: move |d: DragData| dropped(&on_drop, &d),
        child: frame,
      },
    }))
  }
}

/// Asks the host for the OS window of floating panel `f`: moving or resizing the window
/// moves the panel, closing it puts the panel's tabs back in their default places.
fn os_window(cx: &AreaCx, f: &FloatingPanel, app_theme: &ThemeData) -> Widget {
  let root = f.node.id().expect("floating panels are never empty");
  let shown = match &f.node {
    DockNode::Tabs { panels, active, .. } => panels.get(*active).cloned(),
    node => node.panels().first().map(|p| (*p).clone()),
  };
  let title = shown.map_or_else(String::new, |p| crate::dock::tabs::tab_title(cx, &p));
  let child = Widget::from(FloatWindow {
    controller: cx.controller.clone(),
    area: cx.area.clone(),
    root,
    accepts: cx.accepts.clone(),
    theme: (*cx.theme).clone(),
    app_theme: app_theme.clone(),
  });
  let id = {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("lobo::dock window", &cx.area, root.0).hash(&mut h);
    h.finish()
  };
  let (moved, closed) = (cx.controller.clone(), cx.controller.clone());
  let host = f.host;
  ui!(SecondaryWindow {
    id,
    title,
    rect: Rect::from(f.rect),
    on_change: move |r: Rect| {
      moved.set_float(root, DockRect::from(r), host);
    },
    on_close: move || closed.redock(root),
    child,
  })
  .with_key(id)
}

/// Updates the drop target and preview for a drag at `d`.
fn hover(cx: &AreaCx, d: &DragData) {
  let Some(drag) = d.get::<DockDrag>() else { return };
  let refused = match &drag.what {
    Dragged::Panel(p) => cx.accepts.as_ref().is_some_and(|f| !(f.0)(p)),
    Dragged::Node(n) => {
      let layout = cx.controller.layout().peek();
      let panels: Vec<PanelId> =
        layout.node(*n).map_or(Vec::new(), |n| n.panels().into_iter().cloned().collect());
      cx.accepts.as_ref().is_some_and(|f| panels.iter().any(|p| !(f.0)(p)))
    }
  };
  let skip = match &drag.what {
    Dragged::Node(n) => Some(*n),
    Dragged::Panel(_) => None,
  };
  let layout = cx.controller.layout().peek();
  let area = cx.shared.area_rect.get();
  let live = |id| cx.live_rect(id);
  let found = (!refused)
    .then(|| cx.with_metrics(|m| hit_test(&layout, &cx.area, area, d.position(), skip, &live, m)))
    .flatten();
  let preview = found.as_ref().and_then(|t| {
    cx.with_metrics(|m| {
      crate::dock::drop::preview(&layout, &drag.what, t, &cx.area, area, &live, m)
    })
  });
  // No preview for a drop that would change something: too small for the panels.
  let refused =
    refused || (preview.is_none() && found.as_ref().is_some_and(|t| moves(&layout, &drag.what, t)));
  drag::set_cursor(if refused { CursorIcon::NotAllowed } else { CursorIcon::Grabbing });
  *cx.shared.target.borrow_mut() = preview.as_ref().and(found);
  let cross = skip.and_then(|_| {
    let tree = layout.tree(&cx.area)?;
    cx.with_metrics(|m| content_at(tree, area, d.position(), skip, &live, &layout, m))
  });
  let shown = match (preview, cross) {
    (preview, Some(cross)) => Some(Preview { cross: Some(cross), ..preview.unwrap_or_default() }),
    (preview, None) => preview,
  };
  cx.shared.hover.set(shown);
}

/// Whether dropping `what` at `target` changes the layout.
fn moves(layout: &crate::dock::tree::DockLayout, what: &Dragged, target: &DropTarget) -> bool {
  let mut next = layout.clone();
  match what {
    Dragged::Panel(p) => next.move_panel(p, target.clone()),
    Dragged::Node(n) => next.move_node(*n, target.clone()),
  }
}

fn dropped(cx: &AreaCx, d: &DragData) {
  let Some(drag) = d.get::<DockDrag>() else { return };
  cx.shared.hover.set(None);
  let target = cx.shared.target.borrow_mut().take();
  match (&drag.what, target) {
    (Dragged::Panel(p), Some(t)) => {
      cx.controller.move_panel(p, t);
      cx.controller.set_focused(p);
    }
    (Dragged::Node(n), Some(t)) => {
      cx.shared.live_rects.borrow_mut().remove(n);
      cx.controller.move_node(*n, t);
    }
    (Dragged::Node(n), None) => commit_frame(cx, *n),
    (Dragged::Panel(_), None) => {}
  }
}

/// Stores a floating frame's live rect (after a move or resize) in the layout.
pub(crate) fn commit_frame(cx: &AreaCx, node: NodeId) {
  let Some(rect) = cx.shared.live_rects.borrow_mut().remove(&node) else { return };
  let area = cx.shared.area_rect.get();
  let r = frame_rect(rect, Rect::new(0.0, 0.0, area.width, area.height));
  let rect = DockRect::new(r.x, r.y, r.width, r.height);
  if !cx.controller.move_node(node, DropTarget::Float { area: cx.area.clone(), rect }) {
    cx.relayout_frames();
  }
}

/// Keyboard shortcuts for the focused panel of this area (docs/docking.md §7.4).
fn shortcut(cx: &AreaCx, e: &EventKey) {
  let Some(focused) = cx.controller.focused() else { return };
  let layout = cx.controller.layout().peek();
  let Some(loc) = layout.find(&focused) else { return };
  if loc.area != cx.area {
    return;
  }
  let m = e.modifiers;
  if e.key == ' ' && m.shift && !m.ctrl && !m.meta && !m.alt {
    if current_ime_request().is_none() {
      cx.controller.toggle_maximize(&focused);
      e.handle();
    }
    return;
  }
  if (e.key == keys::TAB || e.key == keys::BACK_TAB) && m.ctrl {
    let back = e.key == keys::BACK_TAB || m.shift;
    if let Some(DockNode::Tabs { panels, .. }) = layout.node(loc.node) {
      let n = panels.len();
      let next = if back { (loc.index + n - 1) % n } else { (loc.index + 1) % n };
      cx.controller.activate(&panels[next]);
      cx.controller.set_focused(&panels[next]);
      e.handle();
    }
    return;
  }
  if (e.key == keys::PAGE_UP || e.key == keys::PAGE_DOWN) && m.is_primary() {
    let groups = groups_in_order(&layout, &cx.area);
    let Some(i) = groups.iter().position(|(id, _)| *id == loc.node) else { return };
    let n = groups.len();
    let next = if e.key == keys::PAGE_UP { (i + n - 1) % n } else { (i + 1) % n };
    cx.controller.set_focused(&groups[next].1);
    e.handle();
  }
}

/// Each tab group of `area` (docked, then floating) with its shown panel.
fn groups_in_order(layout: &crate::dock::tree::DockLayout, area: &str) -> Vec<(NodeId, PanelId)> {
  fn walk(n: &DockNode, out: &mut Vec<(NodeId, PanelId)>) {
    match n {
      DockNode::Tabs { id, panels, active } => out.push((*id, panels[*active].clone())),
      DockNode::Split { children, .. } => children.iter().for_each(|c| walk(c, out)),
      DockNode::Empty => {}
    }
  }
  let mut out = Vec::new();
  if let Some(t) = layout.tree(area) {
    walk(&t.root, &mut out);
    t.floating.iter().for_each(|f| walk(&f.node, &mut out));
  }
  out
}

/// Lays out the docked tree over the whole area, each floating frame at its rect, and the
/// drop overlay on top; records the area's rect.
struct AreaFrame {
  cx: AreaCx,
  floats: Vec<(NodeId, DockRect)>,
  children: Vec<Widget>,
}

impl Element for AreaFrame {
  fn attach(&self, cx: &NodeCx) {
    *self.cx.shared.frame_relayout.borrow_mut() = Some(cx.relayout());
  }

  fn children(&self) -> Vec<Widget> {
    self.children.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.constrain(constraints.biggest());
    let full = Rect::new(0.0, 0.0, size.width, size.height);
    for i in 0..cx.child_count() {
      let rect = match i.checked_sub(1).and_then(|f| self.floats.get(f)) {
        Some((id, stored)) => frame_rect(self.cx.live_rect(*id).unwrap_or(*stored), full),
        None => full,
      };
      cx.layout_child(i, Constraints::tight(rect.size()));
      cx.place_child(i, Offset::new(rect.x, rect.y));
    }
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    self.cx.shared.area_rect.set(rect);
    cx.paint_clipped(rect, |cx| cx.paint_children());
  }

  fn is_relayout_boundary(&self, c: Constraints) -> bool {
    c.min_width == c.max_width && c.min_height == c.max_height
  }
}

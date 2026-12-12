//! [`DockController`]: owns the layout signal and the panel registry, and makes every
//! change to the layout.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::{Signal, Size, Slot};

use crate::dock::registry::{DefaultLocation, PanelDef, PanelRegistry};
use crate::dock::tree::{
  AreaId, ChildSize, DockLayout, DockNode, DockRect, DropTarget, FloatHost, NodeId, PanelId, Side,
};

/// Wait after the last layout change before `on_layout_changed` runs.
const AUTOSAVE_MS: u64 = 500;

/// The app's docking state: one layout signal for every [`DockArea`](crate::dock::DockArea), the
/// registry, presets and the focused panel. Cheap to clone; every `DockArea` provides it
/// to its panels (`context.read::<DockController>()`).
#[derive(Clone)]
pub struct DockController(Rc<Inner>);

type LayoutHook = Rc<dyn Fn(&DockLayout)>;

struct Inner {
  layout: Signal<DockLayout>,
  registry: PanelRegistry,
  focused: Signal<Option<PanelId>>,
  /// Content size of each panel, written by its host on layout (`PanelCx::size`).
  sizes: RefCell<HashMap<PanelId, Signal<Size>>>,
  presets: RefCell<Vec<(String, DockLayout)>>,
  on_changed: RefCell<Option<LayoutHook>>,
  /// A change `on_changed` has not seen yet.
  pending: Cell<bool>,
  timer: Slot,
  /// The tab whose context menu is open, and whether it shows the "Move to…" targets.
  menu: Signal<Option<(PanelId, bool)>>,
}

impl Drop for Inner {
  fn drop(&mut self) {
    if self.pending.replace(false)
      && let Some(f) = self.on_changed.borrow().clone()
    {
      f(&self.layout.peek());
    }
  }
}

impl DockController {
  /// A controller for `layout`, with the panels of `registry`. Panels the registry does
  /// not know are dropped from the layout.
  pub fn new(layout: Signal<DockLayout>, registry: PanelRegistry) -> Self {
    let mut l = layout.peek();
    l.retain_panels(|p| registry.knows(p));
    layout.set(l);
    DockController(Rc::new(Inner {
      layout,
      registry,
      focused: Signal::new(None),
      sizes: RefCell::new(HashMap::new()),
      presets: RefCell::new(Vec::new()),
      on_changed: RefCell::new(None),
      pending: Cell::new(false),
      timer: Slot::default(),
      menu: Signal::new(None),
    }))
  }

  /// Adds a named layout to load with [`load_preset`](Self::load_preset). The first one is
  /// the default: [`reset_layout`](Self::reset_layout) loads it, and a double-clicked
  /// splitter gives pixel-sized panels their size in it.
  pub fn preset(self, name: impl Into<String>, layout: DockLayout) -> Self {
    self.0.presets.borrow_mut().push((name.into(), layout));
    self
  }

  /// Called with the layout about half a second after it last changed (e.g. to save it).
  /// A change still waiting runs when the last clone of the controller is dropped, or on
  /// [`flush`](Self::flush).
  pub fn on_layout_changed(self, f: impl Fn(&DockLayout) + 'static) -> Self {
    *self.0.on_changed.borrow_mut() = Some(Rc::new(f));
    self
  }

  /// The layout signal (read it with `get` to rebuild when it changes).
  pub fn layout(&self) -> Signal<DockLayout> {
    self.0.layout.clone()
  }

  pub fn registry(&self) -> &PanelRegistry {
    &self.0.registry
  }

  /// Preset names, in the order added.
  pub fn presets(&self) -> Vec<String> {
    self.0.presets.borrow().iter().map(|(n, _)| n.clone()).collect()
  }

  /// Replaces the layout with the preset `name`. Returns `false` if there is none.
  pub fn load_preset(&self, name: &str) -> bool {
    let preset = self.0.presets.borrow().iter().find(|(n, _)| n == name).map(|(_, l)| l.clone());
    let Some(mut layout) = preset else { return false };
    layout.retain_panels(|p| self.0.registry.knows(p));
    self.change(|l| {
      *l = layout;
      true
    });
    true
  }

  /// Loads the default (first) preset.
  pub fn reset_layout(&self) {
    let first = self.0.presets.borrow().first().map(|(n, _)| n.clone());
    if let Some(name) = first {
      self.load_preset(&name);
    }
  }

  /// Runs `on_layout_changed` now if a change is waiting.
  pub fn flush(&self) {
    self.0.timer.cancel();
    if self.0.pending.replace(false)
      && let Some(f) = self.0.on_changed.borrow().clone()
    {
      f(&self.0.layout.peek());
    }
  }

  /// Shows `panel`: activates it if it is open, else opens it at its default location.
  /// Returns its id.
  pub fn open(&self, panel: impl Into<PanelId>) -> PanelId {
    let id = panel.into();
    if self.0.layout.peek().find(&id).is_some() {
      self.activate(&id);
      return id;
    }
    let Some(def) = self.0.registry.get(&id.kind).cloned() else { return id };
    self.change(|l| {
      let target = default_target(l, &self.0.registry, &def);
      l.insert(id.clone(), target)
    });
    id
  }

  /// Opens a new instance of `kind` (the lowest free number, e.g. `inspector#2`). A kind
  /// that is not `multi_instance` is just shown.
  pub fn open_new(&self, kind: &str) -> PanelId {
    let multi = self.0.registry.get(kind).is_some_and(|d| d.multi_instance);
    let layout = self.0.layout.peek();
    let instance = if multi {
      (1..).find(|&n| layout.find(&PanelId::new(kind, n)).is_none()).unwrap()
    } else {
      1
    };
    self.open(PanelId::new(kind, instance))
  }

  /// Closes `panel` if its kind is closable. Returns whether it closed.
  pub fn close(&self, panel: &PanelId) -> bool {
    if !self.0.registry.get(&panel.kind).is_none_or(|d| d.closable) {
      return false;
    }
    if self.0.focused.peek().as_ref() == Some(panel) {
      self.0.focused.set(None);
    }
    self.change(|l| l.remove_panel(panel))
  }

  /// Shows `panel` (opening it if needed) and makes it the focused panel.
  pub fn focus(&self, panel: impl Into<PanelId>) {
    let id = self.open(panel);
    self.0.focused.set(Some(id));
  }

  /// The panel last clicked or focused, if it is still open.
  pub fn focused(&self) -> Option<PanelId> {
    self.0.focused.peek().filter(|p| self.0.layout.peek().find(p).is_some())
  }

  pub fn move_panel(&self, panel: &PanelId, target: DropTarget) -> bool {
    self.change(|l| l.move_panel(panel, target))
  }

  pub fn move_node(&self, node: NodeId, target: DropTarget) -> bool {
    self.change(|l| l.move_node(node, target))
  }

  /// Moves (and resizes) the floating panel `node`, shown in `host`.
  pub fn set_float(&self, node: NodeId, rect: DockRect, host: FloatHost) -> bool {
    self.change(|l| l.set_float(node, rect, host))
  }

  /// Floats `panel` in a window of its own at `rect` (screen position and size, logical
  /// px). Shown in the main window where the host has no extra windows.
  pub fn float_in_window(&self, panel: &PanelId, rect: DockRect) -> bool {
    self.change(|l| {
      let Some(area) = l.find(panel).map(|loc| loc.area) else { return false };
      if !l.move_panel(panel, DropTarget::Float { area, rect }) {
        return false;
      }
      let Some(loc) = l.find(panel) else { return false };
      let root = loc.floating.and_then(|i| l.areas[&loc.area].floating[i].node.id());
      root.is_some_and(|r| l.set_float(r, rect, FloatHost::OsWindow { monitor_hint: None }))
    })
  }

  /// Puts every panel of the floating panel `node` back at its default location (when
  /// its window is closed).
  pub fn redock(&self, node: NodeId) {
    self.change(|l| {
      let Some(panels) = l.node(node).map(|n| n.panels().into_iter().cloned().collect::<Vec<_>>())
      else {
        return false;
      };
      for p in panels {
        l.remove_panel(&p);
        if let Some(def) = self.0.registry.get(&p.kind) {
          let target = default_target(l, &self.0.registry, def);
          l.insert(p, target);
        }
      }
      true
    });
  }

  pub fn set_sizes(&self, split: NodeId, sizes: Vec<ChildSize>) {
    self.change(|l| {
      l.set_sizes(split, sizes);
      true
    });
  }

  pub fn activate(&self, panel: &PanelId) {
    self.change(|l| {
      l.activate(panel);
      true
    });
  }

  pub fn toggle_maximize(&self, panel: &PanelId) {
    self.change(|l| {
      l.toggle_maximize(panel);
      true
    });
  }

  /// Applies `f` to a copy of the layout and publishes it if `f` returns `true` and the
  /// layout changed; returns what `f` returned.
  fn change(&self, f: impl FnOnce(&mut DockLayout) -> bool) -> bool {
    let mut layout = self.0.layout.peek();
    if !f(&mut layout) {
      return false;
    }
    if self.0.layout.peek_with(|old| *old != layout) {
      self.0.layout.set(layout);
      self.schedule_save();
    }
    true
  }

  fn schedule_save(&self) {
    if self.0.on_changed.borrow().is_none() {
      return;
    }
    self.0.pending.set(true);
    #[cfg(not(target_arch = "wasm32"))]
    if tokio::runtime::Handle::try_current().is_ok() {
      let weak = Rc::downgrade(&self.0);
      self.0.timer.restart(async move {
        tokio::time::sleep(std::time::Duration::from_millis(AUTOSAVE_MS)).await;
        if let Some(inner) = weak.upgrade() {
          DockController(inner).flush();
        }
        Ok(())
      });
      return;
    }
    // No timer available (web, tests): save right away.
    let _ = AUTOSAVE_MS;
    self.flush();
  }

  /// The pixel size of `node` in the default preset when it is a pixel-sized child of
  /// split `split` there.
  pub(crate) fn default_size(&self, split: NodeId, node: Option<NodeId>) -> Option<ChildSize> {
    let presets = self.0.presets.borrow();
    let (_, preset) = presets.first()?;
    let DockNode::Split { children, sizes, .. } = preset.node(split)? else { return None };
    let i = children.iter().position(|c| c.id() == node && node.is_some())?;
    Some(sizes[i])
  }

  pub(crate) fn focused_signal(&self) -> Signal<Option<PanelId>> {
    self.0.focused.clone()
  }

  pub(crate) fn set_focused(&self, panel: &PanelId) {
    if self.0.focused.peek().as_ref() != Some(panel) {
      self.0.focused.set(Some(panel.clone()));
    }
  }

  pub(crate) fn size_signal(&self, panel: &PanelId) -> Signal<Size> {
    self.0.sizes.borrow_mut().entry(panel.clone()).or_default().clone()
  }

  pub(crate) fn menu(&self) -> Signal<Option<(PanelId, bool)>> {
    self.0.menu.clone()
  }
}

/// The main area: `"main"` if the layout has it, else the first one.
pub(crate) fn main_area(layout: &DockLayout) -> Option<AreaId> {
  if layout.areas.contains_key("main") {
    return Some("main".into());
  }
  layout.areas.keys().next().cloned()
}

/// Where `open` puts a panel of `def`: in the group of an open panel with the same default
/// location, else at that edge of the main area (the centre group for `Center`).
fn default_target(layout: &DockLayout, registry: &PanelRegistry, def: &PanelDef) -> DropTarget {
  let area = main_area(layout).unwrap_or_else(|| "main".into());
  let sibling = layout
    .panels()
    .find(|p| registry.get(&p.kind).is_some_and(|d| d.default_location == def.default_location));
  if let Some(loc) = sibling.and_then(|p| layout.find(p))
    && def.default_location != DefaultLocation::Float
  {
    return DropTarget::Tab { node: loc.node, index: None };
  }
  let root = layout.tree(&area).map(|t| &t.root);
  let side = match def.default_location {
    DefaultLocation::Left => Side::Left,
    DefaultLocation::Right => Side::Right,
    DefaultLocation::Bottom => Side::Bottom,
    DefaultLocation::Float => {
      let (w, h) = (def.min_size.width.max(360.0), def.min_size.height.max(260.0));
      return DropTarget::Float { area, rect: DockRect::new(80.0, 80.0, w, h) };
    }
    DefaultLocation::Center => match root.and_then(center_group) {
      Some(node) => return DropTarget::Tab { node, index: None },
      None => return DropTarget::Fill { area },
    },
  };
  match root {
    Some(DockNode::Empty) | None => DropTarget::Fill { area },
    Some(_) => DropTarget::AreaEdge { area, side },
  }
}

/// The group reached by always going into the first fraction-sized child: the one that
/// grows with the area (between the fixed sidebars).
fn center_group(node: &DockNode) -> Option<NodeId> {
  match node {
    DockNode::Tabs { id, .. } => Some(*id),
    DockNode::Split { children, sizes, .. } => {
      let i = sizes.iter().position(|s| matches!(s, ChildSize::Fraction(_))).unwrap_or(0);
      center_group(&children[i])
    }
    DockNode::Empty => None,
  }
}

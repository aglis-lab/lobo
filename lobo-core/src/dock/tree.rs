//! The dock layout as plain data: areas of split and tab nodes, floating panels and the
//! operations that change them. No widgets or closures, so it is cheap to clone, compare,
//! serialize and test.
//!
//! Every operation that restructures the tree ends with one [`DockLayout::normalize`],
//! which restores the invariants (docs/docking.md §4.1). Moves resolve their target by
//! [`NodeId`] *before* normalizing, so a target stays valid while the source collapses.

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use crate::{Axis, Rect};
use serde::{Deserialize, Serialize};

/// Names one dock area of the app, e.g. `"main"`.
pub type AreaId = String;

/// Format version written into saved layouts.
pub const LAYOUT_VERSION: u32 = 1;

/// Share of the area a panel dropped on an outer edge takes.
pub(crate) const EDGE_FRACTION: f32 = 0.25;

/// The layout of every dock area in the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockLayout {
  pub version: u32,
  pub areas: BTreeMap<AreaId, DockTree>,
  pub next_node_id: u64,
}

/// One area: its docked tree, its floating panels (back to front) and the maximized panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DockTree {
  pub root: DockNode,
  #[serde(default)]
  pub floating: Vec<FloatingPanel>,
  #[serde(default)]
  pub maximized: Option<PanelId>,
}

/// Stable id of a split or tab node, unique across the whole layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u64);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum DockNode {
  /// Children side by side along `axis`, one size each.
  Split {
    id: NodeId,
    #[serde(with = "axis_serde")]
    axis: Axis,
    children: Vec<DockNode>,
    sizes: Vec<ChildSize>,
  },
  /// A tab group: its panels in order and the index of the shown one.
  Tabs { id: NodeId, panels: Vec<PanelId>, active: usize },
  /// Nothing docked. Only allowed as the root of an area.
  #[default]
  Empty,
}

/// Size of one child of a split.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChildSize {
  /// Share of the space left after pixel-sized siblings. Fractions in a split sum to 1.0.
  Fraction(f32),
  /// Fixed size in logical px. Keeps its size when the area resizes (sidebars, consoles).
  Pixels(f32),
}

impl ChildSize {
  fn half(self) -> ChildSize {
    match self {
      ChildSize::Fraction(f) => ChildSize::Fraction(f / 2.0),
      ChildSize::Pixels(p) => ChildSize::Pixels(p / 2.0),
    }
  }
}

/// A sub-tree shown in its own frame above the docked panels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingPanel {
  pub node: DockNode,
  /// `InWindow`: logical px relative to the area. `OsWindow`: screen position and size.
  pub rect: DockRect,
  #[serde(default)]
  pub host: FloatHost,
}

/// A serializable rectangle in logical px (converts to and from [`Rect`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DockRect {
  pub x: f32,
  pub y: f32,
  pub w: f32,
  pub h: f32,
}

impl DockRect {
  pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
    DockRect { x, y, w, h }
  }
}

impl From<DockRect> for Rect {
  fn from(r: DockRect) -> Rect {
    Rect::new(r.x, r.y, r.w, r.h)
  }
}

impl From<Rect> for DockRect {
  fn from(r: Rect) -> DockRect {
    DockRect::new(r.x, r.y, r.width, r.height)
  }
}

/// Where a floating panel is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FloatHost {
  /// A frame inside the area.
  #[default]
  InWindow,
  /// A separate OS window. Shown in-window where the host has no extra windows.
  OsWindow { monitor_hint: Option<u32> },
}

/// A panel: its kind plus an instance number. Written as `"inspector"` (instance 1) or
/// `"inspector#2"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", from = "String")]
pub struct PanelId {
  pub kind: String,
  pub instance: u32,
}

impl PanelId {
  pub fn new(kind: impl Into<String>, instance: u32) -> Self {
    PanelId { kind: kind.into(), instance: instance.max(1) }
  }
}

impl fmt::Display for PanelId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.instance {
      1 => write!(f, "{}", self.kind),
      n => write!(f, "{}#{n}", self.kind),
    }
  }
}

impl From<&str> for PanelId {
  fn from(s: &str) -> Self {
    match s.rsplit_once('#') {
      Some((kind, n)) if !kind.is_empty() => match n.parse::<u32>() {
        Ok(n) if n >= 1 => PanelId::new(kind, n),
        _ => PanelId::new(s, 1),
      },
      _ => PanelId::new(s, 1),
    }
  }
}

impl From<String> for PanelId {
  fn from(s: String) -> Self {
    PanelId::from(s.as_str())
  }
}

impl From<&PanelId> for PanelId {
  fn from(id: &PanelId) -> Self {
    id.clone()
  }
}

impl From<PanelId> for String {
  fn from(id: PanelId) -> String {
    id.to_string()
  }
}

/// Which side of a node a dropped panel goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
  Left,
  Right,
  Top,
  Bottom,
}

impl Side {
  pub fn axis(self) -> Axis {
    match self {
      Side::Left | Side::Right => Axis::Horizontal,
      Side::Top | Side::Bottom => Axis::Vertical,
    }
  }

  /// Whether the new node goes before the existing one.
  fn is_start(self) -> bool {
    matches!(self, Side::Left | Side::Top)
  }
}

/// Where a dragged panel (or floating sub-tree) lands.
#[derive(Clone, Debug, PartialEq)]
pub enum DropTarget {
  /// Add as a tab to the Tabs node `node`, before the tab at `index` (None = at the end).
  Tab { node: NodeId, index: Option<usize> },
  /// Split next to `node` (docked or floating), putting the panel on `side`.
  Split { node: NodeId, side: Side },
  /// Split the whole area (outer edge zones).
  AreaEdge { area: AreaId, side: Side },
  /// The area is empty: the panel becomes its only Tabs node.
  Fill { area: AreaId },
  /// A new floating panel in `area` at `rect`.
  Float { area: AreaId, rect: DockRect },
}

/// Where a panel is: its area, its Tabs node, its index in that node, and which floating
/// panel holds it (`None` = docked).
#[derive(Clone, Debug, PartialEq)]
pub struct Location {
  pub area: AreaId,
  pub floating: Option<usize>,
  pub node: NodeId,
  pub index: usize,
}

impl DockNode {
  pub fn id(&self) -> Option<NodeId> {
    match self {
      DockNode::Split { id, .. } | DockNode::Tabs { id, .. } => Some(*id),
      DockNode::Empty => None,
    }
  }

  /// The node with `id` in this sub-tree.
  pub fn find_node(&self, id: NodeId) -> Option<&DockNode> {
    if self.id() == Some(id) {
      return Some(self);
    }
    match self {
      DockNode::Split { children, .. } => children.iter().find_map(|c| c.find_node(id)),
      _ => None,
    }
  }

  fn find_node_mut(&mut self, id: NodeId) -> Option<&mut DockNode> {
    if self.id() == Some(id) {
      return Some(self);
    }
    match self {
      DockNode::Split { children, .. } => children.iter_mut().find_map(|c| c.find_node_mut(id)),
      _ => None,
    }
  }

  /// The Tabs node holding `panel`, and the panel's index in it.
  fn find_panel(&self, panel: &PanelId) -> Option<(NodeId, usize)> {
    match self {
      DockNode::Tabs { id, panels, .. } => panels.iter().position(|p| p == panel).map(|i| (*id, i)),
      DockNode::Split { children, .. } => children.iter().find_map(|c| c.find_panel(panel)),
      DockNode::Empty => None,
    }
  }

  /// Every panel of this sub-tree, in tree order.
  pub fn panels(&self) -> Vec<&PanelId> {
    let mut out = Vec::new();
    self.collect_panels(&mut out);
    out
  }

  pub(crate) fn collect_panels<'a>(&'a self, out: &mut Vec<&'a PanelId>) {
    match self {
      DockNode::Tabs { panels, .. } => out.extend(panels),
      DockNode::Split { children, .. } => children.iter().for_each(|c| c.collect_panels(out)),
      DockNode::Empty => {}
    }
  }

  /// Every node id of this sub-tree.
  pub(crate) fn node_ids(&self, out: &mut Vec<NodeId>) {
    out.extend(self.id());
    if let DockNode::Split { children, .. } = self {
      children.iter().for_each(|c| c.node_ids(out));
    }
  }

  /// Puts `new` on `side` of the node `target` inside this sub-tree. A same-axis parent
  /// split gets `new` as a sibling with half of the target's size; otherwise the target
  /// is wrapped in a new split with id `split_id`.
  fn insert_beside(&mut self, target: NodeId, side: Side, new: DockNode, split_id: NodeId) -> bool {
    if self.id() == Some(target) {
      let old = std::mem::take(self);
      *self = two_way_split(split_id, side, old, new, ChildSize::Fraction(0.5));
      return true;
    }
    let DockNode::Split { axis, children, sizes, .. } = self else { return false };
    if let Some(i) = children.iter().position(|c| c.id() == Some(target)) {
      if *axis == side.axis() {
        let half = sizes[i].half();
        sizes[i] = half;
        let at = if side.is_start() { i } else { i + 1 };
        children.insert(at, new);
        sizes.insert(at, half);
      } else {
        let old = std::mem::take(&mut children[i]);
        children[i] = two_way_split(split_id, side, old, new, ChildSize::Fraction(0.5));
      }
      return true;
    }
    let mut new = Some(new);
    for child in children.iter_mut() {
      if child.find_node(target).is_some() {
        return child.insert_beside(target, side, new.take().unwrap(), split_id);
      }
    }
    false
  }
}

/// `old` and `new` side by side along `side`'s axis; `new` gets `share` of the space.
fn two_way_split(
  id: NodeId,
  side: Side,
  old: DockNode,
  new: DockNode,
  share: ChildSize,
) -> DockNode {
  let ChildSize::Fraction(f) = share else { unreachable!("edge shares are fractions") };
  let (children, sizes) = if side.is_start() {
    (vec![new, old], vec![ChildSize::Fraction(f), ChildSize::Fraction(1.0 - f)])
  } else {
    (vec![old, new], vec![ChildSize::Fraction(1.0 - f), ChildSize::Fraction(f)])
  };
  DockNode::Split { id, axis: side.axis(), children, sizes }
}

impl Default for DockLayout {
  fn default() -> Self {
    DockLayout::new()
  }
}

impl DockLayout {
  /// A layout with no areas.
  pub fn new() -> Self {
    DockLayout { version: LAYOUT_VERSION, areas: BTreeMap::new(), next_node_id: 1 }
  }

  fn alloc(&mut self) -> NodeId {
    let id = NodeId(self.next_node_id);
    self.next_node_id += 1;
    id
  }

  /// A new tab group of `panels` (the first one shown), for building layouts in code.
  pub fn tabs<P: Into<PanelId>>(&mut self, panels: impl IntoIterator<Item = P>) -> DockNode {
    let panels = panels.into_iter().map(Into::into).collect();
    DockNode::Tabs { id: self.alloc(), panels, active: 0 }
  }

  /// A new split of `children`, each with its size, for building layouts in code.
  pub fn split(
    &mut self,
    axis: Axis,
    children: impl IntoIterator<Item = (DockNode, ChildSize)>,
  ) -> DockNode {
    let (children, sizes) = children.into_iter().unzip();
    DockNode::Split { id: self.alloc(), axis, children, sizes }
  }

  /// Sets the docked tree of `area` (creating the area) and normalizes.
  pub fn set_area(&mut self, area: impl Into<AreaId>, root: DockNode) {
    self.areas.entry(area.into()).or_default().root = root;
    self.normalize();
  }

  /// The tree of `area`, if the layout has it.
  pub fn tree(&self, area: &str) -> Option<&DockTree> {
    self.areas.get(area)
  }

  /// The node with `id`, docked or floating, in any area.
  pub fn node(&self, id: NodeId) -> Option<&DockNode> {
    self.areas.values().find_map(|t| {
      t.root.find_node(id).or_else(|| t.floating.iter().find_map(|f| f.node.find_node(id)))
    })
  }

  fn node_mut(&mut self, id: NodeId) -> Option<&mut DockNode> {
    self.areas.values_mut().find_map(|t| {
      if t.root.find_node(id).is_some() {
        return t.root.find_node_mut(id);
      }
      t.floating.iter_mut().find_map(|f| f.node.find_node_mut(id))
    })
  }

  /// The area holding node `id` and, if it is floating, the index of its floating panel.
  pub fn node_area(&self, id: NodeId) -> Option<(AreaId, Option<usize>)> {
    self.areas.iter().find_map(|(area, t)| {
      if t.root.find_node(id).is_some() {
        return Some((area.clone(), None));
      }
      let i = t.floating.iter().position(|f| f.node.find_node(id).is_some())?;
      Some((area.clone(), Some(i)))
    })
  }

  /// Where `panel` is, if it is in the layout.
  pub fn find(&self, panel: &PanelId) -> Option<Location> {
    self.areas.iter().find_map(|(area, t)| {
      if let Some((node, index)) = t.root.find_panel(panel) {
        return Some(Location { area: area.clone(), floating: None, node, index });
      }
      t.floating.iter().enumerate().find_map(|(i, f)| {
        let (node, index) = f.node.find_panel(panel)?;
        Some(Location { area: area.clone(), floating: Some(i), node, index })
      })
    })
  }

  /// Whether `panel` is on screen: the shown tab of its group, and not hidden behind another
  /// panel maximized in its area.
  pub fn is_visible(&self, panel: &PanelId) -> bool {
    let Some(loc) = self.find(panel) else { return false };
    let Some(DockNode::Tabs { active, .. }) = self.node(loc.node) else { return false };
    if *active != loc.index {
      return false;
    }
    match (&loc.floating, self.areas.get(&loc.area).and_then(|t| t.maximized.as_ref())) {
      (None, Some(max)) => self.find(max).is_some_and(|m| m.node == loc.node),
      _ => true,
    }
  }

  /// Every panel in the layout.
  pub fn panels(&self) -> impl Iterator<Item = &PanelId> {
    let mut out = Vec::new();
    for t in self.areas.values() {
      t.root.collect_panels(&mut out);
      t.floating.iter().for_each(|f| f.node.collect_panels(&mut out));
    }
    out.into_iter()
  }

  /// Removes `panel` (closing it). Returns whether it was in the layout.
  pub fn remove_panel(&mut self, panel: &PanelId) -> bool {
    let found = self.take_panel(panel);
    self.normalize();
    found
  }

  /// Takes `panel` out of its group without normalizing: an emptied group stays in place
  /// so every node id stays valid until the caller normalizes.
  fn take_panel(&mut self, panel: &PanelId) -> bool {
    let Some(loc) = self.find(panel) else { return false };
    let tree = self.areas.get_mut(&loc.area).unwrap();
    if tree.maximized.as_ref() == Some(panel) {
      tree.maximized = None;
    }
    if let Some(DockNode::Tabs { panels, active, .. }) = self.node_mut(loc.node) {
      panels.remove(loc.index);
      if loc.index < *active {
        *active -= 1;
      }
      *active = (*active).min(panels.len().saturating_sub(1));
    }
    true
  }

  /// Adds `panel` at `target`. Returns `false` (and changes nothing) when the target does
  /// not exist or the panel is already in the layout.
  pub fn insert(&mut self, panel: PanelId, target: DropTarget) -> bool {
    if self.find(&panel).is_some() || !self.target_is_valid(&target) {
      return false;
    }
    let node = DockNode::Tabs { id: self.alloc(), panels: vec![panel], active: 0 };
    self.place(node, &target);
    self.normalize();
    true
  }

  fn target_is_valid(&self, target: &DropTarget) -> bool {
    match target {
      DropTarget::Tab { node, .. } => matches!(self.node(*node), Some(DockNode::Tabs { .. })),
      DropTarget::Split { node, .. } => self.node(*node).is_some(),
      DropTarget::AreaEdge { area, .. } | DropTarget::Float { area, .. } => {
        self.areas.contains_key(area)
      }
      DropTarget::Fill { area } => self.areas.get(area).is_some_and(|t| t.root == DockNode::Empty),
    }
  }

  /// Puts the sub-tree `node` at a valid `target`, without normalizing. For a `Tab`
  /// target its panels join the group (the first one shown).
  fn place(&mut self, node: DockNode, target: &DropTarget) {
    match target {
      DropTarget::Tab { node: group, index } => {
        let moved: Vec<PanelId> = node.panels().into_iter().cloned().collect();
        if let Some(DockNode::Tabs { panels, active, .. }) = self.node_mut(*group) {
          let at = index.unwrap_or(panels.len()).min(panels.len());
          panels.splice(at..at, moved);
          *active = at;
        }
      }
      DropTarget::Split { node: beside, side } => {
        let split_id = self.alloc();
        let (area, floating) = self.node_area(*beside).unwrap();
        let tree = self.areas.get_mut(&area).unwrap();
        let root = match floating {
          Some(i) => &mut tree.floating[i].node,
          None => &mut tree.root,
        };
        root.insert_beside(*beside, *side, node, split_id);
      }
      DropTarget::AreaEdge { area, side } => {
        let split_id = self.alloc();
        let tree = self.areas.get_mut(area).unwrap();
        let old = std::mem::take(&mut tree.root);
        tree.root = match old {
          DockNode::Empty => node,
          old => two_way_split(split_id, *side, old, node, ChildSize::Fraction(EDGE_FRACTION)),
        };
      }
      DropTarget::Fill { area } => self.areas.get_mut(area).unwrap().root = node,
      DropTarget::Float { area, rect } => {
        let floating = FloatingPanel { node, rect: *rect, host: FloatHost::InWindow };
        self.areas.get_mut(area).unwrap().floating.push(floating);
      }
    }
  }

  /// Moves `panel` to `target`; it becomes the shown tab of its new group. Returns `false`
  /// (and changes nothing) for a missing panel or target, and for drops that would leave
  /// the layout as it is (docs/docking.md §7.2).
  pub fn move_panel(&mut self, panel: &PanelId, target: DropTarget) -> bool {
    let Some(loc) = self.find(panel) else { return false };
    if !self.target_is_valid(&target) || self.is_noop(&loc, &target) {
      return false;
    }
    let target = match target {
      // The index counts the tabs before the panel left.
      DropTarget::Tab { node, index: Some(i) } if node == loc.node && i > loc.index => {
        DropTarget::Tab { node, index: Some(i - 1) }
      }
      t => t,
    };
    self.take_panel(panel);
    let node = DockNode::Tabs { id: self.alloc(), panels: vec![panel.clone()], active: 0 };
    self.place(node, &target);
    self.normalize();
    true
  }

  fn is_noop(&self, loc: &Location, target: &DropTarget) -> bool {
    let group_len = match self.node(loc.node) {
      Some(DockNode::Tabs { panels, .. }) => panels.len(),
      _ => 0,
    };
    match target {
      DropTarget::Tab { node, index } if *node == loc.node => match index {
        Some(i) => *i == loc.index || *i == loc.index + 1,
        None => loc.index + 1 == group_len,
      },
      DropTarget::Split { node, .. } => *node == loc.node && group_len == 1,
      DropTarget::AreaEdge { area, .. } => {
        *area == loc.area
          && loc.floating.is_none()
          && group_len == 1
          && self.areas[area].root.id() == Some(loc.node)
      }
      _ => false,
    }
  }

  /// Moves the whole sub-tree `node` (e.g. a floating panel) to `target`. A `Tab` target
  /// gets its panels in tree order; other targets get the sub-tree as a new child. A
  /// `Float` target in the node's own area moves and raises a floating panel.
  pub fn move_node(&mut self, node: NodeId, target: DropTarget) -> bool {
    let Some(subtree) = self.node(node) else { return false };
    let mut inside = Vec::new();
    subtree.node_ids(&mut inside);
    let target_node = match &target {
      DropTarget::Tab { node, .. } | DropTarget::Split { node, .. } => Some(*node),
      _ => None,
    };
    if target_node.is_some_and(|t| inside.contains(&t)) || !self.target_is_valid(&target) {
      return false;
    }
    let (area, floating) = self.node_area(node).unwrap();
    let moved_panels: Vec<PanelId> = subtree.panels().into_iter().cloned().collect();
    let placeholder = DockNode::Tabs { id: self.alloc(), panels: Vec::new(), active: 0 };
    let tree = self.areas.get_mut(&area).unwrap();
    if tree.maximized.as_ref().is_some_and(|m| moved_panels.contains(m)) {
      tree.maximized = None;
    }
    let taken = match floating.filter(|&i| tree.floating[i].node.id() == Some(node)) {
      Some(i) => tree.floating.remove(i).node,
      None => std::mem::replace(self.node_mut(node).unwrap(), placeholder),
    };
    self.place(taken, &target);
    self.normalize();
    true
  }

  /// Moves (and resizes) the floating panel whose root is `node`, shown in `host`, without
  /// raising it. Returns `false` if `node` is not a floating root.
  pub fn set_float(&mut self, node: NodeId, rect: DockRect, host: FloatHost) -> bool {
    for tree in self.areas.values_mut() {
      if let Some(f) = tree.floating.iter_mut().find(|f| f.node.id() == Some(node)) {
        f.rect = rect;
        f.host = host;
        return true;
      }
    }
    false
  }

  /// Sets the sizes of split `split` (one per child) and normalizes.
  pub fn set_sizes(&mut self, split: NodeId, sizes: Vec<ChildSize>) {
    if let Some(DockNode::Split { sizes: old, .. }) = self.node_mut(split)
      && old.len() == sizes.len()
    {
      *old = sizes;
      self.normalize();
    }
  }

  /// Shows `panel` in its group.
  pub fn activate(&mut self, panel: &PanelId) {
    if let Some(loc) = self.find(panel)
      && let Some(DockNode::Tabs { active, .. }) = self.node_mut(loc.node)
    {
      *active = loc.index;
      self.normalize();
    }
  }

  /// Shows `panel` filling its whole area, or back in its place if it already is.
  pub fn toggle_maximize(&mut self, panel: &PanelId) {
    let Some(loc) = self.find(panel) else { return };
    let tree = self.areas.get_mut(&loc.area).unwrap();
    if tree.maximized.as_ref() == Some(panel) {
      tree.maximized = None;
    } else {
      tree.maximized = Some(panel.clone());
      self.activate(panel);
    }
  }

  /// Restores the invariants of docs/docking.md §4.1: no empty or one-child splits, sizes
  /// matching children with fractions summing to 1, no same-axis fraction-sized nesting,
  /// no empty groups, each panel and node id once, and a valid `maximized`.
  pub fn normalize(&mut self) {
    self.version = LAYOUT_VERSION;
    let mut all = Vec::new();
    for t in self.areas.values() {
      t.root.node_ids(&mut all);
      t.floating.iter().for_each(|f| f.node.node_ids(&mut all));
    }
    let max = all.iter().map(|id| id.0).max().unwrap_or(0);
    let mut cx =
      NormCx { next: self.next_node_id.max(max + 1), ids: HashSet::new(), panels: HashSet::new() };
    for tree in self.areas.values_mut() {
      tree.root = normalize_node(std::mem::take(&mut tree.root), &mut cx).unwrap_or_default();
      let floating = std::mem::take(&mut tree.floating);
      tree.floating = floating
        .into_iter()
        .filter_map(|mut f| {
          f.node = normalize_node(f.node, &mut cx)?;
          Some(f)
        })
        .collect();
      let shown = |n: &DockNode, p: &PanelId| {
        n.find_panel(p).is_some_and(
          |(id, i)| matches!(n.find_node(id), Some(DockNode::Tabs { active, .. }) if *active == i),
        )
      };
      if let Some(p) = &tree.maximized
        && !shown(&tree.root, p)
        && !tree.floating.iter().any(|f| shown(&f.node, p))
      {
        tree.maximized = None;
      }
    }
    self.next_node_id = cx.next;
  }
}

struct NormCx {
  next: u64,
  ids: HashSet<NodeId>,
  panels: HashSet<PanelId>,
}

impl NormCx {
  /// `id`, or a fresh id if it was already used.
  fn unique(&mut self, id: NodeId) -> NodeId {
    if self.ids.insert(id) {
      return id;
    }
    let fresh = NodeId(self.next);
    self.next += 1;
    self.ids.insert(fresh);
    fresh
  }
}

/// The normalized node, or `None` when nothing is left of it.
fn normalize_node(node: DockNode, cx: &mut NormCx) -> Option<DockNode> {
  match node {
    DockNode::Empty => None,
    DockNode::Tabs { id, panels, active } => {
      let shown = panels.get(active).cloned();
      let panels: Vec<PanelId> =
        panels.into_iter().filter(|p| cx.panels.insert(p.clone())).collect();
      if panels.is_empty() {
        return None;
      }
      let active = shown
        .and_then(|s| panels.iter().position(|p| *p == s))
        .unwrap_or(active.min(panels.len() - 1));
      Some(DockNode::Tabs { id: cx.unique(id), panels, active })
    }
    DockNode::Split { id, axis, children, mut sizes } => {
      let id = cx.unique(id);
      sizes.resize(children.len(), ChildSize::Fraction(1.0));
      let mut kids = Vec::with_capacity(children.len());
      let mut kid_sizes = Vec::with_capacity(children.len());
      for (child, size) in children.into_iter().zip(sizes) {
        let Some(child) = normalize_node(child, cx) else { continue };
        match (child, sanitize(size)) {
          // Same axis and fraction-sized: its children join this split.
          (DockNode::Split { axis: a, children: grand, sizes: gs, .. }, ChildSize::Fraction(f))
            if a == axis =>
          {
            for (g, s) in grand.into_iter().zip(gs) {
              kids.push(g);
              kid_sizes.push(match s {
                ChildSize::Fraction(gf) => ChildSize::Fraction(f * gf),
                px => px,
              });
            }
          }
          (child, size) => {
            kids.push(child);
            kid_sizes.push(size);
          }
        }
      }
      match kids.len() {
        0 => None,
        1 => kids.pop(),
        _ => {
          normalize_fractions(&mut kid_sizes);
          Some(DockNode::Split { id, axis, children: kids, sizes: kid_sizes })
        }
      }
    }
  }
}

fn sanitize(size: ChildSize) -> ChildSize {
  match size {
    ChildSize::Fraction(f) if f > 0.0 && f.is_finite() => ChildSize::Fraction(f),
    ChildSize::Fraction(_) => ChildSize::Fraction(1.0),
    ChildSize::Pixels(p) if p.is_finite() => ChildSize::Pixels(p.max(0.0)),
    ChildSize::Pixels(_) => ChildSize::Pixels(0.0),
  }
}

/// Makes the fractions sum to 1.0; a split of only pixel sizes gets its last child as
/// the one that takes the rest.
fn normalize_fractions(sizes: &mut [ChildSize]) {
  if !sizes.iter().any(|s| matches!(s, ChildSize::Fraction(_))) {
    *sizes.last_mut().unwrap() = ChildSize::Fraction(1.0);
  }
  let sum: f32 = sizes.iter().map(|s| if let ChildSize::Fraction(f) = s { *f } else { 0.0 }).sum();
  // Already summing to 1: leave them, so normalizing twice changes nothing.
  if (sum - 1.0).abs() < 1e-5 {
    return;
  }
  for s in sizes.iter_mut() {
    if let ChildSize::Fraction(f) = s {
      *f /= sum;
    }
  }
}

/// `Axis` as `"horizontal"` / `"vertical"` in saved layouts.
mod axis_serde {
  use crate::Axis;
  use serde::{Deserialize, Deserializer, Serializer};

  pub fn serialize<S: Serializer>(axis: &Axis, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(match axis {
      Axis::Horizontal => "horizontal",
      Axis::Vertical => "vertical",
    })
  }

  pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Axis, D::Error> {
    match String::deserialize(d)?.as_str() {
      "horizontal" => Ok(Axis::Horizontal),
      "vertical" => Ok(Axis::Vertical),
      other => Err(serde::de::Error::unknown_variant(other, &["horizontal", "vertical"])),
    }
  }
}

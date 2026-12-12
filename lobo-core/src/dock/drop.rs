//! Where things are and where a drop lands (docs/docking.md §7.2): node rects (the same
//! the widgets lay out), drop-zone hit-testing, the exact preview of a drop, and the
//! overlay that paints it.

use crate::{
  Axis, Border, BoxPaint, Constraints, Element, LayoutCx, Offset, PaintCx, Rect, Signal, Size,
  draw_box,
};

use crate::dock::registry::PanelRegistry;
use crate::dock::split::{SPLITTER, resolve_sizes};
use crate::dock::tree::{
  ChildSize, DockLayout, DockNode, DockRect, DockTree, DropTarget, FloatHost, FloatingPanel,
  NodeId, PanelId, Side,
};

/// Width of the band along an area's outer edge that splits the whole area.
pub(crate) const EDGE_BAND: f32 = 24.0;
/// Share of a group's content, on each side, that splits it.
const SPLIT_BAND: f32 = 0.25;

/// Sizes the geometry depends on.
pub(crate) struct Metrics<'a> {
  pub registry: &'a PanelRegistry,
  pub tab_height: f32,
  pub title_height: f32,
  /// Laid-out width of each panel's tab (zero before its first layout).
  pub tab_width: &'a dyn Fn(&PanelId) -> f32,
  /// How far each group's tab strip is scrolled.
  pub scroll: &'a dyn Fn(NodeId) -> f32,
  /// Set in a floating panel's own window: the floating panel holding this node is all
  /// the window shows.
  pub window: Option<NodeId>,
}

/// What is being dragged over the docks.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Dragged {
  Panel(PanelId),
  /// A floating panel's whole sub-tree, by its title bar.
  Node(NodeId),
}

/// The payload of a dock drag.
#[derive(Clone, Debug)]
pub(crate) struct DockDrag {
  pub what: Dragged,
}

/// What the overlay shows during a drag: the rect a drop would fill, the tab insertion
/// caret, and (while a floating frame is moved) the docking cross over the hovered group.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Preview {
  pub rect: Option<Rect>,
  pub caret: Option<Rect>,
  pub cross: Option<Rect>,
}

/// Size of each box of the docking cross.
const CROSS_BOX: f32 = 32.0;
const CROSS_GAP: f32 = 4.0;

/// The boxes of the docking cross over a group's `content`: the centre (add as tabs), then
/// one per side (split).
pub(crate) fn cross_boxes(content: Rect) -> [(Option<Side>, Rect); 5] {
  let (c, b, d) = (content.center(), CROSS_BOX, CROSS_BOX + CROSS_GAP);
  let at = |dx: f32, dy: f32| Rect::new(c.x - b / 2.0 + dx, c.y - b / 2.0 + dy, b, b);
  [
    (None, at(0.0, 0.0)),
    (Some(Side::Left), at(-d, 0.0)),
    (Some(Side::Right), at(d, 0.0)),
    (Some(Side::Top), at(0.0, -d)),
    (Some(Side::Bottom), at(0.0, d)),
  ]
}

/// Which part of a group a drop zone covers.
#[derive(Clone, Copy, PartialEq)]
enum Zone {
  Strip,
  /// The five zones over the whole content.
  Content,
  /// Only the docking cross in the middle of the content: moving a floating frame over a
  /// group elsewhere just moves it.
  Cross,
}

/// The smallest size `node` can be laid out at.
pub(crate) fn node_min(node: &DockNode, m: &Metrics) -> Size {
  match node {
    DockNode::Tabs { panels, .. } => {
      let mut s = Size::ZERO;
      for p in panels {
        let min = m.registry.min_size(p);
        s = Size::new(s.width.max(min.width), s.height.max(min.height));
      }
      Size::new(s.width, s.height + m.tab_height)
    }
    DockNode::Split { axis, children, .. } => {
      let gaps = SPLITTER * children.len().saturating_sub(1) as f32;
      let mins: Vec<Size> = children.iter().map(|c| node_min(c, m)).collect();
      let (main, cross) = mins.iter().fold((gaps, 0.0f32), |(main, cross), s| match axis {
        Axis::Horizontal => (main + s.width, cross.max(s.height)),
        Axis::Vertical => (main + s.height, cross.max(s.width)),
      });
      match axis {
        Axis::Horizontal => Size::new(main, cross),
        Axis::Vertical => Size::new(cross, main),
      }
    }
    DockNode::Empty => Size::ZERO,
  }
}

/// Minimum main-axis size of each child of a split.
pub(crate) fn child_mins(axis: Axis, children: &[DockNode], m: &Metrics) -> Vec<f32> {
  children
    .iter()
    .map(|c| {
      let s = node_min(c, m);
      if axis == Axis::Horizontal { s.width } else { s.height }
    })
    .collect()
}

/// The rects of a split's children inside `rect`, with a splitter gap between each two.
pub(crate) fn child_rects(axis: Axis, rect: Rect, sizes: &[ChildSize], mins: &[f32]) -> Vec<Rect> {
  let gaps = SPLITTER * sizes.len().saturating_sub(1) as f32;
  let main = if axis == Axis::Horizontal { rect.width } else { rect.height };
  let px = resolve_sizes(sizes, mins, (main - gaps).max(0.0));
  let mut at = 0.0;
  px.iter()
    .map(|&len| {
      let r = match axis {
        Axis::Horizontal => Rect::new(rect.x + at, rect.y, len, rect.height),
        Axis::Vertical => Rect::new(rect.x, rect.y + at, rect.width, len),
      };
      at += len + SPLITTER;
      r
    })
    .collect()
}

/// Every node of `node` laid out in `rect`, parents before children.
pub(crate) fn node_rects(node: &DockNode, rect: Rect, m: &Metrics, out: &mut Vec<(NodeId, Rect)>) {
  out.extend(node.id().map(|id| (id, rect)));
  if let DockNode::Split { axis, children, sizes, .. } = node {
    let mins = child_mins(*axis, children, m);
    for (child, r) in children.iter().zip(child_rects(*axis, rect, sizes, &mins)) {
      node_rects(child, r, m, out);
    }
  }
}

/// A floating frame's rect on the canvas: its stored (or live) rect, relative to the area,
/// kept inside the area.
pub(crate) fn frame_rect(rect: DockRect, area: Rect) -> Rect {
  let w = rect.w.min(area.width).max(0.0);
  let h = rect.h.min(area.height).max(0.0);
  let x = rect.x.clamp(0.0, (area.width - w).max(0.0));
  let y = rect.y.clamp(0.0, (area.height - h).max(0.0));
  Rect::new(area.x + x, area.y + y, w, h)
}

/// Whether floating panel `f` is shown inside its area: unless it has an OS window of its
/// own (on hosts that have them).
pub(crate) fn in_area(f: &FloatingPanel) -> bool {
  !matches!(f.host, FloatHost::OsWindow { .. }) || !crate::multi_window_supported()
}

/// What an area shows: the docked nodes, and each floating frame (root id, frame rect and
/// its nodes) back to front.
pub(crate) struct Shown {
  pub docked: NodeRects,
  pub frames: Vec<(NodeId, Rect, NodeRects)>,
}

/// Nodes with their rects.
pub(crate) type NodeRects = Vec<(NodeId, Rect)>;

pub(crate) fn shown(
  tree: &DockTree,
  area: Rect,
  live: &dyn Fn(NodeId) -> Option<DockRect>,
  m: &Metrics,
) -> Shown {
  let mut docked = Vec::new();
  if let Some(w) = m.window {
    if let Some(f) = tree.floating.iter().find(|f| f.node.find_node(w).is_some()) {
      node_rects(&f.node, area, m, &mut docked);
    }
    return Shown { docked, frames: Vec::new() };
  }
  match tree.maximized.as_ref().and_then(|p| group_of(tree, p)) {
    Some(group) => node_rects(group, area, m, &mut docked),
    None => node_rects(&tree.root, area, m, &mut docked),
  }
  let frames = tree
    .floating
    .iter()
    .filter(|f| in_area(f))
    .filter_map(|f| {
      let id = f.node.id()?;
      let frame = frame_rect(live(id).unwrap_or(f.rect), area);
      let content = frame.deflate(0.0, m.title_height, 0.0, 0.0);
      let mut nodes = Vec::new();
      node_rects(&f.node, content, m, &mut nodes);
      Some((id, frame, nodes))
    })
    .collect();
  Shown { docked, frames }
}

/// The tab group holding `panel` in `tree`.
pub(crate) fn group_of<'a>(tree: &'a DockTree, panel: &PanelId) -> Option<&'a DockNode> {
  std::iter::once(&tree.root).chain(tree.floating.iter().map(|f| &f.node)).find_map(|root| {
    let mut found = None;
    walk(root, &mut |n| {
      if let DockNode::Tabs { panels, .. } = n
        && panels.contains(panel)
      {
        found = Some(n);
      }
    });
    found
  })
}

fn walk<'a>(node: &'a DockNode, f: &mut dyn FnMut(&'a DockNode)) {
  f(node);
  if let DockNode::Split { children, .. } = node {
    children.iter().for_each(|c| walk(c, f));
  }
}

/// The tab strip of a group laid out in `rect`.
fn strip(rect: Rect, m: &Metrics) -> Rect {
  Rect::new(rect.x, rect.y, rect.width, m.tab_height.min(rect.height))
}

/// Left edge of each tab of `panels` in a strip starting at `x`, plus the end.
fn tab_edges(panels: &[PanelId], x: f32, m: &Metrics) -> Vec<f32> {
  let mut edges = vec![x];
  for p in panels {
    edges.push(edges.last().unwrap() + (m.tab_width)(p));
  }
  edges
}

/// The drop target under `pos` in `area`, by the precedence of docs/docking.md §7.2:
/// floating frames front to back, tab strips, the area's outer band, a group's five
/// zones, then a whole empty area. `skip` is a floating frame being moved itself: then
/// only tab strips and the docking cross of each group are targets.
pub(crate) fn hit_test(
  layout: &DockLayout,
  area_id: &str,
  area: Rect,
  pos: Offset,
  skip: Option<NodeId>,
  live: &dyn Fn(NodeId) -> Option<DockRect>,
  m: &Metrics,
) -> Option<DropTarget> {
  let content = if skip.is_some() { Zone::Cross } else { Zone::Content };
  let tree = layout.tree(area_id)?;
  let shown = shown(tree, area, live, m);
  for (root, frame, nodes) in shown.frames.iter().rev() {
    if Some(*root) == skip || !frame.contains(pos) {
      continue;
    }
    if pos.y < frame.y + m.title_height {
      return match layout.node(*root) {
        Some(DockNode::Tabs { .. }) => Some(DropTarget::Tab { node: *root, index: None }),
        _ => None,
      };
    }
    return group_zone(layout, nodes, pos, Zone::Strip, m)
      .or_else(|| group_zone(layout, nodes, pos, content, m));
  }
  if let Some(t) = group_zone(layout, &shown.docked, pos, Zone::Strip, m) {
    return Some(t);
  }
  if !area.contains(pos) {
    return None;
  }
  if m.window.is_some() {
    // A floating panel's own window: no area edges, no empty area to fill.
    return group_zone(layout, &shown.docked, pos, content, m);
  }
  if tree.root == DockNode::Empty && tree.maximized.is_none() {
    return Some(DropTarget::Fill { area: area_id.into() });
  }
  let edge = [
    (pos.x - area.x, Side::Left),
    (area.right() - pos.x, Side::Right),
    (pos.y - area.y, Side::Top),
    (area.bottom() - pos.y, Side::Bottom),
  ]
  .into_iter()
  .filter(|(d, _)| *d < EDGE_BAND && content == Zone::Content)
  .min_by(|a, b| a.0.total_cmp(&b.0));
  if let Some((_, side)) = edge {
    return Some(DropTarget::AreaEdge { area: area_id.into(), side });
  }
  group_zone(layout, &shown.docked, pos, content, m)
}

/// The content rect of the group under `pos` (for the docking cross), skipping the
/// floating frame `skip`.
pub(crate) fn content_at(
  tree: &DockTree,
  area: Rect,
  pos: Offset,
  skip: Option<NodeId>,
  live: &dyn Fn(NodeId) -> Option<DockRect>,
  layout: &DockLayout,
  m: &Metrics,
) -> Option<Rect> {
  let shown = shown(tree, area, live, m);
  let in_group = |nodes: &[(NodeId, Rect)]| {
    nodes.iter().find_map(|(id, r)| {
      let tabs = matches!(layout.node(*id), Some(DockNode::Tabs { .. }));
      let c = r.deflate(0.0, m.tab_height.min(r.height), 0.0, 0.0);
      (tabs && c.contains(pos)).then_some(c)
    })
  };
  for (root, frame, nodes) in shown.frames.iter().rev() {
    if Some(*root) != skip && frame.contains(pos) {
      return in_group(nodes);
    }
  }
  in_group(&shown.docked)
}

/// The target in the tab strips (`strips`) or the contents of the groups in `nodes`.
fn group_zone(
  layout: &DockLayout,
  nodes: &[(NodeId, Rect)],
  pos: Offset,
  zone: Zone,
  m: &Metrics,
) -> Option<DropTarget> {
  nodes.iter().find_map(|(id, rect)| {
    let Some(DockNode::Tabs { panels, .. }) = layout.node(*id) else { return None };
    let bar = strip(*rect, m);
    if zone == Zone::Strip {
      if !bar.contains(pos) {
        return None;
      }
      let edges = tab_edges(panels, bar.x - (m.scroll)(*id), m);
      let index = (0..panels.len()).find(|&i| pos.x < (edges[i] + edges[i + 1]) / 2.0);
      return Some(DropTarget::Tab { node: *id, index: Some(index.unwrap_or(panels.len())) });
    }
    let c = rect.deflate(0.0, bar.height, 0.0, 0.0);
    if !c.contains(pos) {
      return None;
    }
    if zone == Zone::Cross {
      let (side, _) = cross_boxes(c).into_iter().find(|(_, b)| b.contains(pos))?;
      return Some(match side {
        Some(side) => DropTarget::Split { node: *id, side },
        None => DropTarget::Tab { node: *id, index: None },
      });
    }
    let (fx, fy) = ((pos.x - c.x) / c.width, (pos.y - c.y) / c.height);
    let side =
      [(fx, Side::Left), (1.0 - fx, Side::Right), (fy, Side::Top), (1.0 - fy, Side::Bottom)]
        .into_iter()
        .filter(|(d, _)| *d < SPLIT_BAND)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    Some(match side {
      Some((_, side)) => DropTarget::Split { node: *id, side },
      None => DropTarget::Tab { node: *id, index: None },
    })
  })
}

/// Where `dragged` would end up if dropped at `target` (in `area_id`, laid out in
/// `area`): the rect it would fill, computed on the layout after the move. `None` when the
/// drop changes nothing, or leaves the dragged panels or the split target smaller than
/// their minimum size.
pub(crate) fn preview(
  layout: &DockLayout,
  dragged: &Dragged,
  target: &DropTarget,
  area_id: &str,
  area: Rect,
  live: &dyn Fn(NodeId) -> Option<DockRect>,
  m: &Metrics,
) -> Option<Preview> {
  let mut next = layout.clone();
  let moved = match dragged {
    Dragged::Panel(p) => next.move_panel(p, target.clone()),
    Dragged::Node(n) => next.move_node(*n, target.clone()),
  };
  if !moved {
    return None;
  }
  let tree = next.tree(area_id)?;
  let shown = shown(tree, area, live, m);
  let all: Vec<(NodeId, Rect)> =
    shown.docked.iter().chain(shown.frames.iter().flat_map(|f| &f.2)).copied().collect();
  let rect_of = |id: NodeId| all.iter().find(|(n, _)| *n == id).map(|(_, r)| *r);
  let first_panel = match dragged {
    Dragged::Panel(p) => p.clone(),
    Dragged::Node(n) => layout.node(*n)?.panels().first().cloned().cloned()?,
  };
  let group = next.find(&first_panel)?.node;
  let landed = match (dragged, target) {
    (
      Dragged::Node(n),
      DropTarget::Split { .. } | DropTarget::AreaEdge { .. } | DropTarget::Fill { .. },
    ) => rect_of(*n).or(rect_of(group))?,
    _ => rect_of(group)?,
  };
  // A split zone halves the target: both halves must fit their panels.
  if let DropTarget::Split { node, side } = target {
    let r = layout.tree(area_id).and_then(|t| shown_rect(t, area, live, m, *node))?;
    let main = |s: Size| if side.axis() == Axis::Horizontal { s.width } else { s.height };
    let half = (main(r.size()) - SPLITTER) / 2.0 + 0.5;
    let moving = match dragged {
      Dragged::Panel(p) => {
        let tabs = DockNode::Tabs { id: NodeId(0), panels: vec![p.clone()], active: 0 };
        node_min(&tabs, m)
      }
      Dragged::Node(n) => node_min(layout.node(*n)?, m),
    };
    if half < main(moving) || half < main(node_min(layout.node(*node)?, m)) {
      return None;
    }
  }
  let caret = match target {
    DropTarget::Tab { node, index: Some(i) } => {
      let old = layout.tree(area_id).map(|t| shown_rect(t, area, live, m, *node))?;
      let Some(DockNode::Tabs { panels, .. }) = layout.node(*node) else { return None };
      let bar = strip(old?, m);
      let x = tab_edges(panels, bar.x - (m.scroll)(*node), m)[(*i).min(panels.len())];
      Some(Rect::new(x - 1.0, bar.y + 3.0, 2.0, bar.height - 6.0))
    }
    _ => None,
  };
  Some(Preview { rect: Some(landed), caret, cross: None })
}

fn shown_rect(
  tree: &DockTree,
  area: Rect,
  live: &dyn Fn(NodeId) -> Option<DockRect>,
  m: &Metrics,
  node: NodeId,
) -> Option<Rect> {
  let s = shown(tree, area, live, m);
  s.docked
    .iter()
    .chain(s.frames.iter().flat_map(|f| &f.2))
    .find(|(n, _)| *n == node)
    .map(|(_, r)| *r)
}

/// Paints the drop preview of the area's running drag. Only it repaints while a drag moves.
pub(crate) struct DropOverlay {
  pub hover: Signal<Option<Preview>>,
  pub color: crate::Color,
  pub accent: crate::Color,
}

impl Element for DropOverlay {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.biggest()
  }

  fn paint(&self, cx: &mut PaintCx) {
    let Some(preview) = self.hover.get() else { return };
    let paint = BoxPaint {
      color: self.color,
      border: Some(Border::new(self.accent, 2.0)),
      radius: 3.0,
      elevation: 0.0,
    };
    if let Some(content) = preview.cross {
      for (_, b) in cross_boxes(content) {
        draw_box(&mut cx.renderer, b, &paint);
      }
    }
    if let Some(rect) = preview.rect {
      draw_box(&mut cx.renderer, rect.deflate(2.0, 2.0, 2.0, 2.0), &paint);
    }
    if let Some(caret) = preview.caret {
      let caret_paint = BoxPaint { color: self.accent, border: None, radius: 1.0, elevation: 0.0 };
      draw_box(&mut cx.renderer, caret, &caret_paint);
    }
  }

  fn is_relayout_boundary(&self, c: Constraints) -> bool {
    c.min_width == c.max_width && c.min_height == c.max_height
  }
}

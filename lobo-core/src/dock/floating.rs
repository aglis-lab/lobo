//! Floating frames (docs/docking.md §7.5): a title bar to move the frame or re-dock its
//! whole sub-tree, edges and corners to resize it; clicking it brings it to the front.

use std::rc::Rc;

use crate::{
  AccessibilityRole, Alignment, Border, BoxPaint, Constraints, Container, CrossAxisAlignment,
  CursorIcon, DRAG_THRESHOLD, Element, GestureDetector, Icon, Icons, LayoutCx, Offset, Padding,
  PaintCx, PointerEvent, PointerListener, Rect, Row, Semantics, Size, Spacer, Text, TextStyle,
  Widget, drag, draw_box, ui,
};

use crate::dock::area::{AreaCx, Press, commit_frame};
use crate::dock::drop::{DockDrag, Dragged, node_min};
use crate::dock::tabs::tab_title;
use crate::dock::tree::{DockNode, DockRect, DropTarget, FloatingPanel, NodeId, PanelId};

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const TOP: u8 = 4;
const BOTTOM: u8 = 8;
/// Width of the resize bands along the frame's edges (corners are twice as long).
const EDGE: f32 = 5.0;

pub(crate) struct FloatingFrame {
  cx: AreaCx,
  root: NodeId,
  children: Vec<Widget>,
}

impl FloatingFrame {
  /// The frame of floating panel `f`, keyed by its root node.
  pub fn widget(cx: &AreaCx, f: &FloatingPanel) -> Widget {
    let root = f.node.id().expect("floating panels are never empty");
    let shown = match &f.node {
      DockNode::Tabs { panels, active, .. } => panels.get(*active).cloned(),
      node => node.panels().first().map(|p| (*p).clone()),
    };
    let title = shown.as_ref().map_or_else(String::new, |p| tab_title(cx, p));
    let panels: Vec<PanelId> = f.node.panels().into_iter().cloned().collect();
    let (controller, theme) = (cx.controller.clone(), &cx.theme);
    let close = ui!(GestureDetector {
      on_tap: move || panels.iter().for_each(|p| {
        controller.close(p);
      }),
      child: Icon { icon: Icons::CLOSE, size: 12.0, color: theme.text },
    });
    let bar = ui!(Container {
      height: theme.title_height,
      padding: Padding::symmetric(8.0, 0.0),
      alignment: Alignment::CENTER_LEFT,
      color: theme.tab_bar,
      child: Row {
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          Text {
            text: title.clone(),
            max_lines: 1,
            style: TextStyle { size: 12.0, color: theme.text_active }
          },
          Spacer {},
          close,
        ],
      },
    });
    let handle = Handle { cx: cx.clone(), root, edges: 0 };
    let bar = ui!(PointerListener {
      on_event: move |ev: &PointerEvent, _: Rect| handle.on_pointer(ev),
      child: bar,
    });
    let frame =
      FloatingFrame { cx: cx.clone(), root, children: vec![bar, cx.node_widget(&f.node)] };
    ui!(Semantics { role: AccessibilityRole::Dialog, label: title, child: Widget::from(frame) })
      .with_key(("lobo::dock frame", root))
  }
}

impl Element for FloatingFrame {
  fn children(&self) -> Vec<Widget> {
    self.children.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.constrain(constraints.biggest());
    let bar = self.cx.theme.title_height.min(size.height);
    cx.layout_child(0, Constraints::tight(Size::new(size.width, bar)));
    cx.layout_child(1, Constraints::tight(Size::new(size.width, size.height - bar)));
    cx.place_child(1, Offset::new(0.0, bar));
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let r = cx.rect();
    let theme = &self.cx.theme;
    let paint = BoxPaint {
      color: theme.panel,
      border: Some(Border::new(theme.splitter, 1.0)),
      radius: 4.0,
      elevation: 8.0,
    };
    draw_box(&mut cx.renderer, r, &paint);
    cx.paint_clipped_rrect(r, 4.0, |cx| cx.paint_children());
    let (w, h, c) = (r.width, r.height, 2.0 * EDGE);
    let bands = [
      (LEFT, Rect::new(r.x, r.y + c, EDGE, h - 2.0 * c), CursorIcon::ResizeEw),
      (RIGHT, Rect::new(r.right() - EDGE, r.y + c, EDGE, h - 2.0 * c), CursorIcon::ResizeEw),
      (TOP, Rect::new(r.x + c, r.y, w - 2.0 * c, EDGE), CursorIcon::ResizeNs),
      (BOTTOM, Rect::new(r.x + c, r.bottom() - EDGE, w - 2.0 * c, EDGE), CursorIcon::ResizeNs),
      (TOP | LEFT, Rect::new(r.x, r.y, c, c), CursorIcon::ResizeNwse),
      (BOTTOM | RIGHT, Rect::new(r.right() - c, r.bottom() - c, c, c), CursorIcon::ResizeNwse),
      (TOP | RIGHT, Rect::new(r.right() - c, r.y, c, c), CursorIcon::ResizeNesw),
      (BOTTOM | LEFT, Rect::new(r.x, r.bottom() - c, c, c), CursorIcon::ResizeNesw),
    ];
    for (slot, (edges, band, cursor)) in bands.into_iter().enumerate() {
      let handle = Handle { cx: self.cx.clone(), root: self.root, edges };
      cx.listen_pointer(
        slot as u16 + 1,
        band,
        Some(cursor),
        Rc::new(move |ev, _| handle.on_pointer(ev)),
      );
    }
    // On top and never handling: a press anywhere brings the frame to the front.
    let (cx2, root) = (self.cx.clone(), self.root);
    cx.listen_pointer(
      0,
      r,
      None,
      Rc::new(move |ev: &PointerEvent, _| {
        if matches!(ev, PointerEvent::Down { .. } | PointerEvent::TouchDown { .. }) {
          raise(&cx2, root);
        }
        false
      }),
    );
  }

  fn is_relayout_boundary(&self, c: Constraints) -> bool {
    c.min_width == c.max_width && c.min_height == c.max_height
  }
}

/// Brings the floating panel `root` to the front of its area.
fn raise(cx: &AreaCx, root: NodeId) {
  let layout = cx.controller.layout().peek();
  let Some(tree) = layout.tree(&cx.area) else { return };
  let Some(f) = tree.floating.iter().find(|f| f.node.id() == Some(root)) else { return };
  if tree.floating.last().and_then(|l| l.node.id()) != Some(root) {
    cx.controller.move_node(root, DropTarget::Float { area: cx.area.clone(), rect: f.rect });
  }
}

/// The title bar (`edges == 0`) or a resize band of the frame of `root`.
struct Handle {
  cx: AreaCx,
  root: NodeId,
  edges: u8,
}

impl Handle {
  /// The frame's rect now (live while it is moved or resized), relative to the area.
  fn rect(&self) -> Option<DockRect> {
    if let Some(r) = self.cx.live_rect(self.root) {
      return Some(r);
    }
    let layout = self.cx.controller.layout().peek();
    let tree = layout.tree(&self.cx.area)?;
    tree.floating.iter().find(|f| f.node.id() == Some(self.root)).map(|f| f.rect)
  }

  fn min_size(&self) -> Size {
    let layout = self.cx.controller.layout().peek();
    let min =
      layout.node(self.root).map_or(Size::ZERO, |n| self.cx.with_metrics(|m| node_min(n, m)));
    Size::new(min.width.max(80.0), min.height + self.cx.theme.title_height)
  }

  fn set_live(&self, rect: DockRect) {
    self.cx.shared.live_rects.borrow_mut().insert(self.root, rect);
    self.cx.relayout_frames();
  }

  fn on_pointer(&self, ev: &PointerEvent) -> bool {
    let shared = &self.cx.shared;
    if let Some(at) = ev.is_primary_down() {
      let Some(start) = self.rect() else { return false };
      *shared.press.borrow_mut() =
        Some(Press::Frame { root: self.root, at, start, edges: self.edges, dragging: false });
      return true;
    }
    let press = shared.press.borrow().clone();
    let Some(Press::Frame { root, at, start, edges, dragging }) = press else { return false };
    if root != self.root || edges != self.edges {
      return false;
    }
    if let Some(pos) = ev.is_move() {
      let (dx, dy) = (pos.x - at.x, pos.y - at.y);
      if edges != 0 {
        self.set_live(resized(start, edges, dx, dy, self.min_size()));
        return true;
      }
      if !dragging && dx.hypot(dy) >= DRAG_THRESHOLD {
        *shared.press.borrow_mut() = Some(Press::Frame { root, at, start, edges, dragging: true });
        drag::start(Rc::new(DockDrag { what: Dragged::Node(root) }), pos, None);
      }
      if drag::is_active() {
        self.set_live(DockRect::new(start.x + dx, start.y + dy, start.w, start.h));
        drag::update(pos);
      }
      return true;
    }
    let up = ev.is_primary_up();
    if up.is_none() && !matches!(ev, PointerEvent::TouchCancel { .. }) {
      return false;
    }
    shared.press.borrow_mut().take();
    match up {
      // A move dropped outside every area stays where it is.
      Some(pos) if edges == 0 && drag::is_active() => {
        if !drag::finish(pos) {
          commit_frame(&self.cx, root);
        }
      }
      Some(_) if edges != 0 => commit_frame(&self.cx, root),
      _ => {
        drag::cancel();
        shared.live_rects.borrow_mut().remove(&root);
        self.cx.relayout_frames();
      }
    }
    true
  }
}

/// `start` with the `edges` moved by (`dx`, `dy`), no smaller than `min`.
fn resized(start: DockRect, edges: u8, dx: f32, dy: f32, min: Size) -> DockRect {
  let mut r = start;
  if edges & LEFT != 0 {
    r.x = (start.x + dx).min(start.x + start.w - min.width);
    r.w = start.x + start.w - r.x;
  }
  if edges & RIGHT != 0 {
    r.w = (start.w + dx).max(min.width);
  }
  if edges & TOP != 0 {
    r.y = (start.y + dy).min(start.y + start.h - min.height);
    r.h = start.y + start.h - r.y;
  }
  if edges & BOTTOM != 0 {
    r.h = (start.h + dy).max(min.height);
  }
  r
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn resizing_moves_the_dragged_edges_and_keeps_the_minimum() {
    let start = DockRect::new(100.0, 100.0, 300.0, 200.0);
    let min = Size::new(120.0, 80.0);
    assert_eq!(
      resized(start, RIGHT | BOTTOM, 20.0, 10.0, min),
      DockRect::new(100.0, 100.0, 320.0, 210.0)
    );
    assert_eq!(resized(start, LEFT, 50.0, 0.0, min), DockRect::new(150.0, 100.0, 250.0, 200.0));
    assert_eq!(
      resized(start, LEFT | TOP, 500.0, 500.0, min),
      DockRect::new(280.0, 220.0, 120.0, 80.0)
    );
    assert_eq!(resized(start, RIGHT, -500.0, 0.0, min).w, 120.0);
  }
}

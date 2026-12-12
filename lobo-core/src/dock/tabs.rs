//! Tab groups: the tab strip (tabs are the drag handles), the shown panel, and each tab's
//! context menu.

use std::any::Any;
use std::rc::Rc;

use crate::{
  AccessibilityRole, Alignment, Border, Color, Constraints, Container, Context, CrossAxisAlignment,
  DRAG_THRESHOLD, Element, EventKey, GestureDetector, Icon, Icons, KeyHandler, LayoutCx,
  MainAxisSize, MenuAnchor, MenuItemButton, NodeCx, Offset, Opacity, Padding, PaintCx,
  PointerButton, PointerEvent, PointerListener, Positioned, Rect, Relayout, Renderer, Row,
  Semantics, Size, Stack, Text, TextStyle, Widget, drag, focusable, keys, ui,
};

use crate::dock::area::{AreaCx, Press};
use crate::dock::drop::{DockDrag, Dragged};
use crate::dock::registry::PanelCx;
use crate::dock::tree::{DockNode, DockRect, DropTarget, NodeId, PanelId, Side};

/// A tab group: its tab strip over the shown panel. Only the shown panel is built.
pub(crate) struct DockTabs {
  pub cx: AreaCx,
  pub id: NodeId,
  pub panels: Vec<PanelId>,
  pub active: usize,
}

impl Element for DockTabs {
  fn children(&self) -> Vec<Widget> {
    let group = Rc::new(self.panels.clone());
    let tabs = self
      .panels
      .iter()
      .enumerate()
      .map(|(i, p)| {
        let tab = DockTab {
          cx: self.cx.clone(),
          node: self.id,
          panel: p.clone(),
          group: group.clone(),
          active: i == self.active,
        };
        Widget::from(tab).with_key(p.clone())
      })
      .collect();
    let row = TabRow {
      cx: self.cx.clone(),
      node: self.id,
      panels: self.panels.clone(),
      tabs,
      more: self.more_button(),
    };
    let strip = ui!(Semantics { role: AccessibilityRole::TabList, child: Widget::from(row) });
    let shown = self.panels[self.active].clone();
    let host = PanelHost { cx: self.cx.clone(), panel: shown.clone() };
    vec![strip, Widget::from(host).with_global_key(("lobo::dock panel", shown))]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.constrain(constraints.biggest());
    let bar = self.cx.theme.tab_height.min(size.height);
    cx.layout_child(0, Constraints::tight(Size::new(size.width, bar)));
    cx.layout_child(1, Constraints::tight(Size::new(size.width, size.height - bar)));
    cx.place_child(1, Offset::new(0.0, bar));
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let bar = self.cx.theme.tab_height.min(rect.height);
    cx.renderer.fill_rect(Rect::new(rect.x, rect.y, rect.width, bar), self.cx.theme.tab_bar, 0.0);
    let content = rect.deflate(0.0, bar, 0.0, 0.0);
    cx.renderer.fill_rect(content, self.cx.theme.panel, 0.0);
    cx.paint_children();
  }

  fn is_relayout_boundary(&self, c: Constraints) -> bool {
    c.min_width == c.max_width && c.min_height == c.max_height
  }
}

impl DockTabs {
  /// "▾": the list of the group's tabs, shown when they don't all fit.
  fn more_button(&self) -> Widget {
    let overflow = self.cx.shared.overflow.clone();
    let open = overflow.get() == Some(self.id);
    let items: Vec<Widget> = self
      .panels
      .iter()
      .map(|p| {
        let (cx, p, overflow) = (self.cx.clone(), p.clone(), overflow.clone());
        let title = tab_title(&cx, &p);
        ui!(MenuItemButton {
          child: Text { text: title },
          on_pressed: move || {
            overflow.set(None);
            cx.controller.activate(&p);
            cx.controller.set_focused(&p);
          },
        })
      })
      .collect();
    let (toggle, dismiss, id) = (overflow.clone(), overflow, self.id);
    let face = ui!(Container {
      width: 24.0,
      height: self.cx.theme.tab_height,
      alignment: Alignment::CENTER,
      color: self.cx.theme.tab_bar,
      child: Icon { icon: Icons::EXPAND_MORE, size: 14.0, color: self.cx.theme.text },
    });
    ui!(MenuAnchor {
      open,
      menu_children: items,
      on_dismiss: move || dismiss.set(None),
      child: GestureDetector {
        on_tap: move || toggle.set(if toggle.peek() == Some(id) { None } else { Some(id) }),
        child: face,
      },
    })
  }
}

/// The title of `panel`'s tab: its kind's title, numbered after the first instance.
pub(crate) fn tab_title(cx: &AreaCx, panel: &PanelId) -> String {
  let title =
    cx.controller.registry().get(&panel.kind).map_or(panel.kind.clone(), |d| d.title.clone());
  match panel.instance {
    1 => title,
    n => format!("{title} {n}"),
  }
}

#[derive(Default)]
struct RowState {
  relayout: Option<Relayout>,
  /// Whether the tabs are wider than the strip (the "▾" list is shown).
  overflow: bool,
  more_width: f32,
}

/// The tabs side by side, scrolled with the wheel when they overflow, and the "▾" list.
struct TabRow {
  cx: AreaCx,
  node: NodeId,
  panels: Vec<PanelId>,
  tabs: Vec<Widget>,
  more: Widget,
}

impl Element for TabRow {
  fn attach(&self, cx: &NodeCx) {
    cx.state::<RowState>().borrow_mut().relayout = Some(cx.relayout());
  }

  fn children(&self) -> Vec<Widget> {
    let mut out = self.tabs.clone();
    out.push(self.more.clone());
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.constrain(constraints.biggest());
    let n = self.tabs.len();
    let more = cx.layout_child(n, Constraints::loose(size));
    let tab = Constraints {
      min_width: 0.0,
      max_width: f32::INFINITY,
      min_height: size.height,
      max_height: size.height,
    };
    let mut widths = Vec::with_capacity(n);
    for i in 0..n {
      widths.push(cx.layout_child(i, tab).width);
    }
    let total: f32 = widths.iter().sum();
    let overflow = total > size.width;
    let room = if overflow { size.width - more.width } else { size.width };
    let mut scroll = self.cx.shared.scroll.borrow_mut();
    let offset = scroll.entry(self.node).or_insert(0.0);
    *offset = offset.clamp(0.0, (total - room).max(0.0));
    let mut x = -*offset;
    let mut recorded = self.cx.shared.tab_widths.borrow_mut();
    for (i, w) in widths.iter().enumerate() {
      cx.place_child(i, Offset::new(x, 0.0));
      recorded.insert(self.panels[i].clone(), *w);
      x += w;
    }
    cx.place_child(n, Offset::new(size.width - more.width, 0.0));
    let state = cx.state::<RowState>();
    let mut st = state.borrow_mut();
    st.overflow = overflow;
    st.more_width = more.width;
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let state = cx.state::<RowState>();
    let (overflow, more_width) = {
      let st = state.borrow();
      (st.overflow, st.more_width)
    };
    let n = self.tabs.len();
    let clip = if overflow { rect.deflate(0.0, 0.0, more_width, 0.0) } else { rect };
    cx.paint_clipped(clip, |cx| (0..n).for_each(|i| cx.paint_child(i)));
    if overflow {
      cx.paint_child(n);
    }
    let (shared, node) = (self.cx.shared.clone(), self.node);
    cx.listen_pointer(
      0,
      rect,
      None,
      Rc::new(move |ev: &PointerEvent, _| {
        let PointerEvent::Scroll { delta_y, .. } = ev else { return false };
        *shared.scroll.borrow_mut().entry(node).or_insert(0.0) += delta_y;
        if let Some(r) = state.borrow().relayout.as_ref() {
          r.mark();
        }
        true
      }),
    );
  }
}

/// One tab: click to show its panel, drag to move it, middle-click or × to close it,
/// double-click to maximize it, right-click (or `m` when focused) for its menu.
struct DockTab {
  cx: AreaCx,
  node: NodeId,
  panel: PanelId,
  group: Rc<Vec<PanelId>>,
  active: bool,
}

impl Element for DockTab {
  fn build(&self, _: &Context) -> Option<Widget> {
    let cx = &self.cx;
    let theme = &cx.theme;
    let def = cx.controller.registry().get(&self.panel.kind).cloned();
    let title = tab_title(cx, &self.panel);
    let group_focused =
      cx.controller.focused_signal().with(|f| f.as_ref().is_some_and(|f| self.group.contains(f)));
    let menu = cx.controller.menu().get();
    let menu_open = menu.as_ref().is_some_and(|(p, _)| *p == self.panel);
    let dragged = drag::is_active()
      && matches!(&*cx.shared.press.borrow(), Some(Press::Tab { panel, dragging: true, .. }) if *panel == self.panel);

    let color = if self.active { theme.text_active } else { theme.text };
    let mut row = Vec::new();
    if let Some(icon) = def.as_ref().and_then(|d| d.icon) {
      row.push(ui!(Icon { icon, size: 14.0, color }));
    }
    row.push(ui!(Text {
      text: title.clone(),
      max_lines: 1,
      style: TextStyle { size: 12.5, color }
    }));
    if self.active && def.as_ref().is_some_and(|d| d.closable) {
      let (controller, panel) = (cx.controller.clone(), self.panel.clone());
      row.push(ui!(GestureDetector {
        on_tap: move || {
          controller.close(&panel);
        },
        child: Icon { icon: Icons::CLOSE, size: 12.0, color: theme.text },
      }));
    }
    let face = ui!(Container {
      height: theme.tab_height,
      padding: Padding::symmetric(10.0, 0.0),
      color: self.active.then_some(theme.tab_active),
      alignment: Alignment::CENTER_LEFT,
      child: Row {
        spacing: 6.0,
        main_axis_size: MainAxisSize::Min,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: row,
      },
    });
    let accent = if self.active && group_focused { theme.accent } else { Color::TRANSPARENT };
    let face = ui!(Stack {
      children: [
        face,
        Positioned {
          left: 0.0,
          right: 0.0,
          top: 0.0,
          child: Container { height: 2.0, color: accent }
        }
      ],
    });
    let tab = self.clone_tab();
    let listener = ui!(PointerListener {
      on_event: move |ev: &PointerEvent, _: Rect| tab.on_pointer(ev),
      child: Opacity { opacity: if dragged { 0.4 } else { 1.0 }, child: face },
    });
    let semantics = ui!(Semantics {
      role: AccessibilityRole::Tab,
      label: title,
      selected: self.active,
      child: listener,
    });
    let menu_signal = cx.controller.menu();
    let items = menu
      .filter(|(p, _)| *p == self.panel)
      .map(|(_, move_to)| menu_items(cx, &self.panel, move_to));
    Some(ui!(MenuAnchor {
      open: menu_open,
      menu_children: items.unwrap_or_default(),
      on_dismiss: move || menu_signal.set(None),
      child: focusable(self.clone_tab(), semantics),
    }))
  }
}

impl DockTab {
  fn clone_tab(&self) -> TabHandle {
    TabHandle { cx: self.cx.clone(), node: self.node, panel: self.panel.clone() }
  }
}

/// What a tab's pointer and key handlers need.
#[derive(Clone)]
struct TabHandle {
  cx: AreaCx,
  node: NodeId,
  panel: PanelId,
}

impl TabHandle {
  fn on_pointer(&self, ev: &PointerEvent) -> bool {
    let (cx, panel) = (&self.cx, &self.panel);
    match ev {
      PointerEvent::Down { button: PointerButton::Middle, .. } => {
        cx.controller.close(panel);
        return true;
      }
      PointerEvent::Down { button: PointerButton::Secondary, .. } => {
        cx.controller.menu().set(Some((panel.clone(), false)));
        return true;
      }
      PointerEvent::Up { button: PointerButton::Middle | PointerButton::Secondary, .. } => {
        return true;
      }
      _ => {}
    }
    if let Some(at) = ev.is_primary_down() {
      *cx.shared.press.borrow_mut() =
        Some(Press::Tab { panel: panel.clone(), at, dragging: false });
      return true;
    }
    let press = cx.shared.press.borrow().clone();
    let Some(Press::Tab { panel: pressed, at, dragging }) = press else { return false };
    if pressed != *panel {
      return false;
    }
    if let Some(pos) = ev.is_move() {
      if !dragging && (pos.x - at.x).hypot(pos.y - at.y) >= DRAG_THRESHOLD {
        *cx.shared.press.borrow_mut() =
          Some(Press::Tab { panel: panel.clone(), at, dragging: true });
        let payload = DockDrag { what: Dragged::Panel(panel.clone()) };
        drag::start(Rc::new(payload), pos, Some(self.ghost()));
      } else if dragging && drag::is_active() {
        drag::update(pos);
      }
      return true;
    }
    let up = ev.is_primary_up();
    if up.is_none() && !matches!(ev, PointerEvent::TouchCancel { .. }) {
      return false;
    }
    cx.shared.press.borrow_mut().take();
    match (up, dragging) {
      (Some(pos), true) if drag::is_active() => {
        if !drag::finish(pos) {
          self.float_at(pos);
        }
        cx.controller.set_focused(panel);
      }
      (Some(_), true) => {}
      (Some(_), false) => {
        // A click: show it (only now, so dragging never builds it here).
        cx.controller.activate(panel);
        cx.controller.set_focused(panel);
        if cx.shared.double_click(format!("tab {panel}")) {
          cx.controller.toggle_maximize(panel);
        }
      }
      (None, _) => drag::cancel(),
    }
    let _ = self.node;
    true
  }

  /// Floats the panel where it was dropped outside every area: in a window of its own when
  /// that is outside this window (and the host has windows), else in this area.
  fn float_at(&self, pos: Offset) {
    let (cx, panel) = (&self.cx, &self.panel);
    let min = cx.controller.registry().min_size(panel);
    let (w, h) = (min.width.max(360.0), min.height.max(260.0));
    let window = crate::peek_host_media_query().size;
    let outside = pos.x < 0.0 || pos.y < 0.0 || pos.x >= window.width || pos.y >= window.height;
    if crate::multi_window_supported() && outside {
      let origin = crate::window_origin();
      let rect = DockRect::new(origin.x + pos.x - 40.0, origin.y + pos.y - 12.0, w, h);
      cx.controller.float_in_window(panel, rect);
      return;
    }
    if cx.window.is_some() {
      return;
    }
    let area = cx.shared.area_rect.get();
    let rect = DockRect::new(pos.x - area.x - 40.0, pos.y - area.y - 12.0, w, h);
    cx.controller.move_panel(panel, DropTarget::Float { area: cx.area.clone(), rect });
  }

  /// What follows the pointer while the tab is dragged.
  fn ghost(&self) -> Widget {
    let theme = &self.cx.theme;
    ui!(Container {
      padding: Padding::symmetric(10.0, 5.0),
      radius: 4.0,
      color: theme.tab_active,
      border: Border::new(theme.accent, 1.0),
      child: Text {
        text: tab_title(&self.cx, &self.panel),
        style: TextStyle { size: 12.5, color: theme.text_active }
      },
    })
  }
}

impl KeyHandler for TabHandle {
  fn on_key(&self, e: &EventKey) -> bool {
    let c = &self.cx.controller;
    match e.key {
      keys::ENTER | ' ' if e.modifiers == crate::Modifiers::NONE => {
        c.activate(&self.panel);
        c.set_focused(&self.panel);
      }
      keys::DELETE => {
        c.close(&self.panel);
      }
      'm' if e.modifiers == crate::Modifiers::NONE => {
        c.menu().set(Some((self.panel.clone(), false)))
      }
      _ => return false,
    }
    true
  }
}

/// The context menu of `panel`'s tab, or its "Move to…" targets.
fn menu_items(cx: &AreaCx, panel: &PanelId, move_to: bool) -> Vec<Widget> {
  let item = |label: String, f: Box<dyn Fn()>| {
    let menu = cx.controller.menu();
    ui!(MenuItemButton {
      child: Text { text: label },
      on_pressed: move || {
        menu.set(None);
        f();
      },
    })
  };
  let (c, p) = (cx.controller.clone(), panel.clone());
  let layout = c.layout().peek();
  let Some(loc) = layout.find(panel) else { return Vec::new() };
  let group: Vec<PanelId> = match layout.node(loc.node) {
    Some(DockNode::Tabs { panels, .. }) => panels.clone(),
    _ => Vec::new(),
  };
  let float_rect = DockRect::new(60.0, 60.0, 360.0, 260.0);
  let mut out = Vec::new();
  if move_to {
    for (area, tree) in &layout.areas {
      let mut groups = Vec::new();
      collect_groups(&tree.root, &mut groups);
      tree.floating.iter().for_each(|f| collect_groups(&f.node, &mut groups));
      for (node, panels) in groups {
        if node == loc.node {
          continue;
        }
        let titles: Vec<String> = panels.iter().map(|q| tab_title(cx, q)).collect();
        let (c, p) = (c.clone(), p.clone());
        let f = move || {
          c.move_panel(&p, DropTarget::Tab { node, index: None });
        };
        out.push(item(format!("Tab with {}", titles.join(", ")), Box::new(f)));
      }
      for (side, name) in
        [(Side::Left, "Left"), (Side::Right, "Right"), (Side::Top, "Top"), (Side::Bottom, "Bottom")]
      {
        let (c, p, area) = (c.clone(), p.clone(), area.clone());
        let label = format!("{name} edge of {area}");
        out.push(item(
          label,
          Box::new(move || {
            c.move_panel(&p, DropTarget::AreaEdge { area: area.clone(), side });
          }),
        ));
      }
    }
    return out;
  }
  let closable = |q: &PanelId| c.registry().get(&q.kind).is_none_or(|d| d.closable);
  if closable(panel) {
    let (c, p) = (c.clone(), p.clone());
    out.push(item(
      "Close".into(),
      Box::new(move || {
        c.close(&p);
      }),
    ));
  }
  let others: Vec<PanelId> = group.iter().filter(|q| *q != panel).cloned().collect();
  if others.iter().any(closable) {
    let c = c.clone();
    out.push(item(
      "Close Others".into(),
      Box::new(move || {
        others.iter().for_each(|q| {
          c.close(q);
        })
      }),
    ));
  }
  if group.iter().any(closable) {
    let c = c.clone();
    out.push(item(
      "Close All in Group".into(),
      Box::new(move || {
        group.iter().for_each(|q| {
          c.close(q);
        })
      }),
    ));
  }
  let area = loc.area.clone();
  let (c2, p2) = (c.clone(), p.clone());
  out.push(item(
    "Float".into(),
    Box::new(move || {
      c2.move_panel(&p2, DropTarget::Float { area: area.clone(), rect: float_rect });
    }),
  ));
  if crate::multi_window_supported() {
    let (c2, p2) = (c.clone(), p.clone());
    out.push(item(
      "Float in New Window".into(),
      Box::new(move || {
        let o = crate::window_origin();
        c2.float_in_window(&p2, DockRect::new(o.x + 80.0, o.y + 80.0, 420.0, 300.0));
      }),
    ));
  }
  let maximized = layout.tree(&loc.area).is_some_and(|t| t.maximized.as_ref() == Some(panel));
  let (c2, p2) = (c.clone(), p.clone());
  let label = if maximized { "Restore" } else { "Maximize" };
  out.push(item(label.into(), Box::new(move || c2.toggle_maximize(&p2))));
  let (menu, p2) = (c.menu(), p.clone());
  // Keeps the menu open, showing the targets.
  out.push(ui!(MenuItemButton {
    child: Text { text: "Move to…" },
    on_pressed: move || menu.set(Some((p2.clone(), true))),
  }));
  if !c.presets().is_empty() {
    let c2 = c.clone();
    out.push(item("Reset Layout".into(), Box::new(move || c2.reset_layout())));
  }
  out
}

fn collect_groups(node: &DockNode, out: &mut Vec<(NodeId, Vec<PanelId>)>) {
  match node {
    DockNode::Tabs { id, panels, .. } => out.push((*id, panels.clone())),
    DockNode::Split { children, .. } => children.iter().for_each(|c| collect_groups(c, out)),
    DockNode::Empty => {}
  }
}

/// The shown panel of a group: built from its definition once, then kept while it stays
/// shown (a rebuild of the dock doesn't rebuild it). Clicking in it focuses it.
pub(crate) struct PanelHost {
  pub cx: AreaCx,
  pub panel: PanelId,
}

impl Element for PanelHost {
  fn build(&self, _: &Context) -> Option<Widget> {
    let c = &self.cx.controller;
    let content = match c.registry().get(&self.panel.kind) {
      Some(def) => (def.build)(&PanelCx {
        id: self.panel.clone(),
        focused: c.focused_signal(),
        size: c.size_signal(&self.panel),
      }),
      None => ui!(Text { text: format!("No panel kind \"{}\"", self.panel.kind) }),
    };
    let label = tab_title(&self.cx, &self.panel);
    Some(ui!(Semantics { role: AccessibilityRole::TabPanel, label, child: content }))
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = cx.layout_stacked(constraints);
    let signal = self.cx.controller.size_signal(&self.panel);
    if signal.peek() != size {
      signal.set(size);
    }
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.paint_children();
    let (controller, panel) = (self.cx.controller.clone(), self.panel.clone());
    // On top and never handling: sees every press in the panel first.
    cx.listen_pointer(
      0,
      cx.rect(),
      None,
      Rc::new(move |ev: &PointerEvent, _| {
        if matches!(ev, PointerEvent::Down { .. } | PointerEvent::TouchDown { .. }) {
          controller.set_focused(&panel);
        }
        false
      }),
    );
  }

  fn as_any(&self) -> Option<&dyn Any> {
    Some(self)
  }

  fn should_repaint(&self, old: &dyn Any) -> bool {
    old.downcast_ref::<PanelHost>().is_none_or(|o| o.panel != self.panel)
  }

  fn is_relayout_boundary(&self, c: Constraints) -> bool {
    c.min_width == c.max_width && c.min_height == c.max_height
  }
}

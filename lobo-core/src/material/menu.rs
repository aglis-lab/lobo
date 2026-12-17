//! Menus: `MenuAnchor`, `MenuItemButton`, `DropdownMenu`, `PopupMenuButton`, `MenuBar`, and
//! `SubmenuButton` with outside-tap and Escape/Back dismissal.

use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{Callback, ValueChanged, disabled_fg, focus_on_open, pressable};
use crate::render::{
  Border, BoxPaint, IconData, Offset, Rect, Renderer, Size, TextPaint, draw_box, draw_focus,
  draw_icon,
};
use crate::{
  Context, Element, EventKey, Icons, InputEvent, MainAxisSize, Padding, PointerEvent, Row, Signal,
  Text, Widget, keys, ui,
};

// ---------------------------------------------------------------------------
// MenuAnchor & MenuItemButton
// ---------------------------------------------------------------------------

/// Shows `menu_children` in a popup below `child` while `open` is true. The popup is
/// painted above everything else, its first item takes keyboard focus, and clicking outside
/// or pressing Escape/Back invokes `on_dismiss`.
#[derive(Widget)]
#[non_exhaustive]
pub struct MenuAnchor {
  pub child: Widget,
  pub menu_children: Vec<Widget>,
  #[widget(optional)]
  pub open: bool,
  #[widget(optional)]
  pub on_dismiss: Option<Callback>,
  /// Lines the popup's right edge up with the anchor's, for an anchor at the right of the
  /// window (the default lines up the left edges).
  #[widget(optional)]
  pub align_end: bool,
  /// Puts the popup's top-left here, relative to the anchor's (a context menu at the
  /// pointer), instead of below the anchor.
  #[widget(optional)]
  pub position: Option<Offset>,
}

impl Element for MenuAnchor {
  fn children(&self) -> Vec<Widget> {
    let mut out = vec![self.child.clone()];
    if self.open {
      let panel = Widget::from(MenuPanel {
        items: self.menu_children.clone(),
        on_dismiss: self.on_dismiss.clone(),
      });
      if let Some(cb) = self.on_dismiss.clone() {
        out.push(Widget::from(InputEvent {
          event: Rc::new(move |ev: &EventKey| {
            if ev.key == keys::ESCAPE || ev.key == keys::BACK {
              cb.call();
              ev.handle();
            }
          }),
          focus_id: None,
          focusable: false,
          activate_on_click: None,
          child: Some(panel),
        }));
      } else {
        out.push(panel);
      }
    }
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let anchor = cx.layout_child(0, constraints);
    if cx.child_count() > 1 {
      let menu = cx.layout_child(1, Constraints::loose(Size::new(280.0, f32::INFINITY)));
      let x = if self.align_end { anchor.width - menu.width } else { 0.0 };
      cx.place_child(1, self.position.unwrap_or(Offset::new(x, anchor.height + 4.0)));
    }
    anchor
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.paint_child(0);
    if cx.child_count() > 1 {
      cx.paint_child_on_top(1);
    }
  }
}

#[derive(Default)]
struct MenuPanelState {
  dismiss_region_id: Option<u64>,
}

struct MenuPanel {
  items: Vec<Widget>,
  on_dismiss: Option<Callback>,
}

impl Element for MenuPanel {
  fn children(&self) -> Vec<Widget> {
    self.items.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let n = cx.child_count();
    let mut width: f32 = 148.0;
    for i in 0..n {
      width = width.max(
        cx.layout_child(i, Constraints::loose(Size::new(constraints.max_width, f32::INFINITY)))
          .width,
      );
    }
    let width = width.min(constraints.max_width.max(148.0));
    let mut y = 4.0;
    for i in 0..n {
      let s = cx.layout_child(
        i,
        Constraints {
          min_width: width,
          max_width: width,
          min_height: 0.0,
          max_height: f32::INFINITY,
        },
      );
      cx.place_child(i, Offset::new(0.0, y));
      y += s.height;
    }
    Size::new(width, y + 4.0)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let s = cx.theme().color_scheme;
    let rect = cx.rect();
    if let Some(on_dismiss) = self.on_dismiss.clone() {
      // Register a full-screen invisible hit-region behind the menu items so clicks outside `rect`
      // dismiss the menu cleanly.
      let state = cx.state::<MenuPanelState>();
      let id =
        *state.borrow_mut().dismiss_region_id.get_or_insert_with(crate::pointer::alloc_region_id);
      let screen = Rect::new(0.0, 0.0, 100_000.0, 100_000.0);
      let region = crate::pointer::PointerRegion {
        cursor: None,
        role: crate::pointer::DragRole::None,
        id,
        rect: screen,
        handler: Rc::new(move |ev: &PointerEvent, _| {
          if let PointerEvent::Down { pos, .. } | PointerEvent::TouchDown { pos, .. } = *ev
            && !rect.contains(pos)
          {
            on_dismiss.call();
            return true;
          }
          false
        }),
      };
      crate::pointer::register_region(region);
    }
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint {
        color: s.surface,
        border: Some(Border { color: s.outline_variant, width: 1.0 }),
        radius: 6.0,
        elevation: 2.0,
      },
    );
    focus_on_open(cx);
    cx.paint_children();
  }
}

/// An item of a `MenuAnchor`, `MenuBar`, or `SubmenuButton`.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct MenuItemButton {
  pub child: Widget,
  #[widget(optional)]
  pub leading_icon: Option<IconData>,
  #[widget(optional)]
  pub on_pressed: Option<Callback>,
}

impl Element for MenuItemButton {
  fn build(&self, _: &Context) -> Option<Widget> {
    Some(pressable(Widget::from(MenuItemBody(self.clone())), self.on_pressed.clone()))
  }
}

struct MenuItemBody(MenuItemButton);

impl std::ops::Deref for MenuItemBody {
  type Target = MenuItemButton;
  fn deref(&self) -> &MenuItemButton {
    &self.0
  }
}

impl Element for MenuItemBody {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let t = cx.theme();
    let color = if self.on_pressed.is_some() { t.color_scheme.on_surface } else { disabled_fg(t) };
    let style = t.text_theme.body_medium.clone().with_color(color);
    cx.set_child_style(style);
    let left = 12.0 + if self.leading_icon.is_some() { 18.0 + 8.0 } else { 0.0 };
    let item_h = 34.0;
    let child = cx.layout_child(
      0,
      Constraints::loose(Size::new((constraints.max_width - left - 12.0).max(0.0), item_h)),
    );
    cx.place_child(0, Offset::new(left, (item_h - child.height) / 2.0));
    constraints.constrain(Size::new(left + child.width + 12.0, item_h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let s = cx.theme().color_scheme;
    let r = cx.rect();
    if (cx.is_focused() || cx.is_hovered()) && self.on_pressed.is_some() {
      cx.renderer.fill_rect(r.deflate(4.0, 1.0, 4.0, 1.0), s.secondary_container, 4.0);
    }
    if let Some(icon) = self.leading_icon {
      let color =
        if self.on_pressed.is_some() { s.on_surface_variant } else { disabled_fg(cx.theme()) };
      draw_icon(
        &mut cx.renderer,
        Rect::new(r.x + 12.0, r.center().y - 9.0, 18.0, 18.0),
        icon,
        color,
      );
    }
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// DropdownMenu (Tier 1)
// ---------------------------------------------------------------------------

/// One selectable option in a [`DropdownMenu`].
#[derive(Widget, Clone)]
pub struct DropdownMenuEntry {
  pub value: String,
  pub label: String,
  #[widget(optional)]
  pub leading_icon: Option<IconData>,
}

#[derive(Default)]
struct OpenSignalState {
  open: Option<Signal<bool>>,
}

/// Self-contained select / dropdown picker (Flutter's `DropdownMenu`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct DropdownMenu {
  pub entries: Vec<DropdownMenuEntry>,
  #[widget(optional)]
  pub selected: Option<String>,
  #[widget(optional)]
  pub hint: Option<String>,
  #[widget(optional)]
  pub label: Option<String>,
  #[widget(optional)]
  pub width: Option<f32>,
  #[widget(optional)]
  pub on_selected: Option<ValueChanged<String>>,
}

impl Element for DropdownMenu {
  fn scope(&self, cx: &crate::NodeCx) -> Option<Context> {
    let st = cx.state::<OpenSignalState>();
    let open = st.borrow_mut().open.get_or_insert_with(|| Signal::new(false)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(open));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(DropdownMenuBody { menu: self.clone() }))
  }
}

struct DropdownMenuBody {
  menu: DropdownMenu,
}

impl Element for DropdownMenuBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let open_sig = (*context.read::<Signal<bool>>()).clone();
    let is_open = open_sig.get();
    let display = self
      .menu
      .selected
      .as_ref()
      .and_then(|v| self.menu.entries.iter().find(|e| &e.value == v).map(|e| e.label.clone()))
      .or_else(|| self.menu.hint.clone())
      .unwrap_or_else(|| "Select…".to_string());
    let has_value = self.menu.selected.is_some();

    let toggle_sig = open_sig.clone();
    let trigger = pressable(
      Widget::from(DropdownTrigger {
        text: display,
        label: self.menu.label.clone(),
        has_value,
        is_open,
        width: self.menu.width.unwrap_or(220.0),
      }),
      Some(Callback::from(move || toggle_sig.set(!toggle_sig.peek()))),
    );

    let items: Vec<Widget> = self
      .menu
      .entries
      .iter()
      .map(|entry| {
        let val = entry.value.clone();
        let on_sel = self.menu.on_selected.clone();
        let close = open_sig.clone();
        ui!(MenuItemButton {
          leading_icon: entry.leading_icon,
          on_pressed: move || {
            close.set(false);
            if let Some(cb) = &on_sel {
              cb.call(val.clone());
            }
          },
          child: Text { text: entry.label.clone() },
        })
      })
      .collect();

    let dismiss_sig = open_sig.clone();
    Some(ui!(MenuAnchor {
      open: is_open,
      on_dismiss: move || dismiss_sig.set(false),
      child: trigger,
      menu_children: items,
    }))
  }
}

struct DropdownTrigger {
  text: String,
  label: Option<String>,
  has_value: bool,
  is_open: bool,
  width: f32,
}

impl Element for DropdownTrigger {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let h = if self.label.is_some() { 62.0 } else { 40.0 };
    constraints.constrain(Size::new(self.width.min(constraints.max_width), h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let outer = cx.rect();
    let mut y = outer.y;
    if let Some(label) = &self.label {
      let lp = TextPaint { color: s.on_surface, size: 13.5, bold: true, ..Default::default() };
      cx.renderer.draw_text(Offset::new(outer.x, y), label, &lp);
      y += 22.0;
    }
    let r = cx.renderer.snap_rect(Rect::new(outer.x, y, outer.width, 40.0));
    draw_box(
      &mut cx.renderer,
      r,
      &BoxPaint {
        color: s.surface,
        border: Some(Border {
          color: if self.is_open { s.primary } else { s.outline },
          width: 1.0,
        }),
        radius: 6.0,
        elevation: 0.0,
      },
    );
    let paint = t
      .text_theme
      .body_medium
      .clone()
      .with_color(if self.has_value { s.on_surface } else { s.on_surface_variant })
      .resolve(&t);
    let ts = cx.renderer.measure_text(&self.text, &paint);
    cx.renderer.draw_text(
      Offset::new(r.x + 12.0, r.center().y - ts.height / 2.0),
      &self.text,
      &paint,
    );
    draw_icon(
      &mut cx.renderer,
      Rect::new(r.right() - 28.0, r.center().y - 10.0, 20.0, 20.0),
      if self.is_open { Icons::EXPAND_LESS } else { Icons::EXPAND_MORE },
      s.on_surface_variant,
    );
    if cx.is_focused() {
      draw_focus(&mut cx.renderer, r, s.secondary, 6.0);
    }
  }
}

// ---------------------------------------------------------------------------
// PopupMenuButton (Tier 1)
// ---------------------------------------------------------------------------

/// One item in a [`PopupMenuButton`].
#[derive(Widget, Clone)]
pub struct PopupMenuItem {
  pub value: String,
  pub label: String,
  #[widget(optional)]
  pub icon: Option<IconData>,
}

/// Button that opens a popup menu of [`PopupMenuItem`]s on click (Flutter's `PopupMenuButton`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct PopupMenuButton {
  pub items: Vec<PopupMenuItem>,
  #[widget(optional)]
  pub icon: Option<IconData>,
  #[widget(optional)]
  pub child: Option<Widget>,
  #[widget(optional)]
  pub on_selected: Option<ValueChanged<String>>,
}

impl Element for PopupMenuButton {
  fn scope(&self, cx: &crate::NodeCx) -> Option<Context> {
    let st = cx.state::<OpenSignalState>();
    let open = st.borrow_mut().open.get_or_insert_with(|| Signal::new(false)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(open));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(PopupMenuBody { menu: self.clone() }))
  }
}

struct PopupMenuBody {
  menu: PopupMenuButton,
}

impl Element for PopupMenuBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let open_sig = (*context.read::<Signal<bool>>()).clone();
    let is_open = open_sig.get();
    let toggle_sig = open_sig.clone();
    let trigger = match &self.menu.child {
      Some(c) => {
        pressable(c.clone(), Some(Callback::from(move || toggle_sig.set(!toggle_sig.peek()))))
      }
      None => ui!(crate::IconButton {
        icon: self.menu.icon.unwrap_or(Icons::MORE_VERT),
        on_pressed: move || toggle_sig.set(!toggle_sig.peek()),
      }),
    };

    let entries: Vec<Widget> = self
      .menu
      .items
      .iter()
      .map(|item| {
        let val = item.value.clone();
        let on_sel = self.menu.on_selected.clone();
        let close = open_sig.clone();
        ui!(MenuItemButton {
          leading_icon: item.icon,
          on_pressed: move || {
            close.set(false);
            if let Some(cb) = &on_sel {
              cb.call(val.clone());
            }
          },
          child: Text { text: item.label.clone() },
        })
      })
      .collect();

    let dismiss_sig = open_sig.clone();
    Some(ui!(MenuAnchor {
      open: is_open,
      on_dismiss: move || dismiss_sig.set(false),
      child: trigger,
      menu_children: entries,
    }))
  }
}

// ---------------------------------------------------------------------------
// ContextMenu
// ---------------------------------------------------------------------------

/// Opens a menu of [`PopupMenuItem`]s where `child` is right-clicked (secondary button).
/// Choosing an item, clicking elsewhere or pressing Escape closes it.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct ContextMenu {
  pub items: Vec<PopupMenuItem>,
  pub child: Widget,
  #[widget(optional)]
  pub on_selected: Option<ValueChanged<String>>,
}

#[derive(Default)]
struct ContextMenuState {
  at: Option<Signal<Option<Offset>>>,
}

impl Element for ContextMenu {
  fn scope(&self, cx: &crate::NodeCx) -> Option<Context> {
    let st = cx.state::<ContextMenuState>();
    let at = st.borrow_mut().at.get_or_insert_with(|| Signal::new(None)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(at));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(ContextMenuBody { menu: self.clone() }))
  }
}

struct ContextMenuBody {
  menu: ContextMenu,
}

impl Element for ContextMenuBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let at = (*context.read::<Signal<Option<Offset>>>()).clone();
    let entries: Vec<Widget> = self
      .menu
      .items
      .iter()
      .map(|item| {
        let (val, on_sel, close) = (item.value.clone(), self.menu.on_selected.clone(), at.clone());
        ui!(MenuItemButton {
          leading_icon: item.icon,
          on_pressed: move || {
            close.set(None);
            if let Some(cb) = &on_sel {
              cb.call(val.clone());
            }
          },
          child: Text { text: item.label.clone() },
        })
      })
      .collect();
    let (open_at, dismiss) = (at.clone(), at.clone());
    Some(ui!(MenuAnchor {
      open: at.get().is_some(),
      position: at.get(),
      on_dismiss: move || dismiss.set(None),
      child: crate::PointerListener {
        on_event: move |ev: &PointerEvent, rect: Rect| match *ev {
          PointerEvent::Down { pos, button: crate::PointerButton::Secondary } => {
            open_at.set(Some(Offset::new(pos.x - rect.x, pos.y - rect.y)));
            true
          }
          _ => false,
        },
        child: self.menu.child.clone(),
      },
      menu_children: entries,
    }))
  }
}

// ---------------------------------------------------------------------------
// MenuBar & SubmenuButton (Tier 3)
// ---------------------------------------------------------------------------

/// A menu bar trigger that opens a cascading submenu popup (Flutter's `SubmenuButton`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct SubmenuButton {
  pub child: Widget,
  pub menu_children: Vec<Widget>,
}

impl Element for SubmenuButton {
  fn scope(&self, cx: &crate::NodeCx) -> Option<Context> {
    let st = cx.state::<OpenSignalState>();
    let open = st.borrow_mut().open.get_or_insert_with(|| Signal::new(false)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(open));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(SubmenuBody { sub: self.clone() }))
  }
}

struct SubmenuBody {
  sub: SubmenuButton,
}

impl Element for SubmenuBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let open_sig = (*context.read::<Signal<bool>>()).clone();
    let is_open = open_sig.get();
    let toggle = open_sig.clone();
    let dismiss = open_sig.clone();
    let trigger = ui!(crate::TextButton {
      on_pressed: move || toggle.set(!toggle.peek()),
      child: self.sub.child.clone(),
    });
    Some(ui!(MenuAnchor {
      open: is_open,
      on_dismiss: move || dismiss.set(false),
      child: trigger,
      menu_children: self.sub.menu_children.clone(),
    }))
  }
}

/// Horizontal desktop-style menu bar grouping [`SubmenuButton`] or [`MenuItemButton`] children.
#[derive(Widget)]
#[non_exhaustive]
pub struct MenuBar {
  pub children: Vec<Widget>,
}

impl Element for MenuBar {
  fn children(&self) -> Vec<Widget> {
    vec![ui!(Row {
      spacing: 4.0,
      main_axis_size: MainAxisSize::Min,
      children: self.children.clone(),
    })]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_padded(constraints, Padding::symmetric(8.0, 4.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let s = cx.theme().color_scheme;
    let rect = cx.rect();
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint {
        color: s.surface_container_low,
        border: Some(Border { color: s.outline_variant, width: 1.0 }),
        radius: 6.0,
        elevation: 1.0,
      },
    );
    cx.paint_children();
  }
}

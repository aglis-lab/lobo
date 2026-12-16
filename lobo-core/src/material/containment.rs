//! Containment: dialogs, bottom sheets, cards, dividers, list tiles.

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{Callback, disabled_fg, focus_on_open, pressable, styled};
use crate::render::{Border, BoxPaint, Color, Offset, Rect, Renderer, Size, draw_box};
use crate::theme::ThemeData;
use crate::{
  Center, Column, CrossAxisAlignment, Element, Flexible, Icon, MainAxisAlignment, MainAxisSize,
  Padding, Row, SingleChildScrollView, Widget, ui,
};

// ---------------------------------------------------------------------------
// Dialog
// ---------------------------------------------------------------------------

/// Space kept between a dialog and the window edges (Flutter's default `insetPadding`).
const DIALOG_INSET: Padding = Padding { left: 40.0, right: 40.0, top: 24.0, bottom: 24.0 };

/// A Material 3 dialog: a centered surface for any content (Flutter's `Dialog`).
///
/// Open it with [`crate::show_dialog`], which adds the scrim, traps focus, and closes it on
/// Escape or an outside tap. Placed directly (last in a `Stack` above the screen), it draws
/// its own scrim and does the same with `on_dismiss`.
///
/// The dialog is `width` wide (by default as wide as fits, 280 to 560 px), never wider or
/// taller than the window minus a margin, and as tall as its child up to `max_height`. A
/// child taller than that should scroll (e.g. a `SingleChildScrollView`, or an
/// [`AlertDialog`], whose content scrolls).
#[derive(Widget)]
#[non_exhaustive]
pub struct Dialog {
  pub child: Widget,
  /// Preferred width; unset is as wide as fits between 280 and 560 px.
  #[widget(optional)]
  pub width: Option<f32>,
  /// Tallest the dialog may be; unset is the window height minus the margin.
  #[widget(optional)]
  pub max_height: Option<f32>,
  /// Space inside the surface; unset is 24 px.
  #[widget(optional)]
  pub padding: Option<Padding>,
  /// Surface color; unset is `surface_container_high`.
  #[widget(optional)]
  pub color: Option<Color>,
  #[widget(optional)]
  pub border: Option<Border>,
  /// Corner radius; unset is 28 px.
  #[widget(optional)]
  pub radius: Option<f32>,
  /// Shadow depth; unset is 3.
  #[widget(optional)]
  pub elevation: Option<f32>,
  /// Called on Escape/Back or a tap outside the surface. Inside [`crate::show_dialog`] the
  /// dialog closes itself (when `barrier_dismissible`), so this is optional there.
  #[widget(optional)]
  pub on_dismiss: Option<Callback>,
}

impl Element for Dialog {
  fn build(&self, context: &crate::Context) -> Option<Widget> {
    let dismiss = self
      .on_dismiss
      .clone()
      .or_else(|| context.try_read::<crate::overlay::ModalDismissHandler>().map(|h| h.0.clone()));
    let in_route = context.try_read::<crate::overlay::InModalRoute>().is_some();
    let surface = Widget::from(DialogSurface {
      child: self.child.clone(),
      width: self.width,
      max_height: self.max_height,
      padding: self.padding.unwrap_or(Padding::all(24.0)),
      color: self.color,
      border: self.border,
      radius: self.radius.unwrap_or(28.0),
      elevation: self.elevation.unwrap_or(3.0),
      on_dismiss: dismiss.clone(),
      // `show_dialog`'s barrier already dims the screen.
      scrim: !in_route,
    });
    // Escape/Back closes it; listeners without a focus id get keys nobody focused handled.
    Some(match dismiss {
      Some(cb) => Widget::from(crate::InputEvent {
        event: std::rc::Rc::new(move |ev: &crate::EventKey| {
          if ev.key == crate::keys::ESCAPE || ev.key == crate::keys::BACK {
            cb.call();
            ev.handle();
          }
        }),
        focus_id: None,
        focusable: false,
        activate_on_click: None,
        child: Some(surface),
      }),
      None => surface,
    })
  }
}

struct DialogSurface {
  child: Widget,
  width: Option<f32>,
  max_height: Option<f32>,
  padding: Padding,
  color: Option<Color>,
  border: Option<Border>,
  radius: f32,
  elevation: f32,
  on_dismiss: Option<Callback>,
  scrim: bool,
}

#[derive(Default)]
struct DialogScrimState {
  region_id: Option<u64>,
}

impl DialogSurface {
  /// The panel's width in a `size` viewport.
  fn panel_width(&self, size: Size) -> f32 {
    let room = (size.width - DIALOG_INSET.horizontal()).max(0.0);
    match self.width {
      Some(w) => w.min(room),
      None => room.clamp(280.0_f32.min(room), 560.0),
    }
  }
}

impl Element for DialogSurface {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.constrain(constraints.biggest());
    let width = self.panel_width(size);
    let room = (size.height - DIALOG_INSET.vertical()).max(0.0);
    let height = self.max_height.map_or(room, |h| h.min(room));
    let inner_w = (width - self.padding.horizontal()).max(0.0);
    let child = cx.layout_child(
      0,
      Constraints {
        min_width: inner_w,
        max_width: inner_w,
        min_height: 0.0,
        max_height: (height - self.padding.vertical()).max(0.0),
      },
    );
    let panel = Size::new(width, child.height + self.padding.vertical());
    let at = Offset::new((size.width - panel.width) / 2.0, (size.height - panel.height) / 2.0);
    cx.place_child(0, Offset::new(at.x + self.padding.left, at.y + self.padding.top));
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let scheme = cx.theme().color_scheme;
    let rect = cx.rect();
    if self.scrim {
      cx.renderer.fill_rect(rect, scheme.scrim.with_opacity(0.45), 0.0);
    }
    // Same geometry as `layout`: the child sits `padding` inside a centered panel.
    let child = cx.child_rect(0);
    let width = self.panel_width(rect.size());
    let panel = Rect::new(
      rect.center().x - width / 2.0,
      child.y - self.padding.top,
      width,
      child.height + self.padding.vertical(),
    );
    draw_box(
      &mut cx.renderer,
      panel,
      &BoxPaint {
        color: self.color.unwrap_or(scheme.surface_container_high),
        border: self.border,
        radius: self.radius,
        elevation: self.elevation,
      },
    );
    // Trap Tab focus inside the dialog, and keep presses from what is painted behind it
    // (before the region below, so the region is above that floor).
    cx.mark_modal_barrier();
    // Block pointer input behind the dialog; a press outside the panel dismisses it.
    let state = cx.state::<DialogScrimState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let on_dismiss = self.on_dismiss.clone();
    cx.register_pointer(
      id,
      std::rc::Rc::new(move |ev: &crate::PointerEvent, _r: Rect| {
        if let Some(pos) = ev.is_primary_down() {
          if panel.contains(pos) {
            // Buttons in the dialog take their own presses; the rest of the panel absorbs.
            return !crate::pointer::focus_target_at(pos);
          }
          if let Some(cb) = &on_dismiss {
            cb.call();
          }
          return true;
        }
        matches!(
          ev,
          crate::PointerEvent::Up { .. }
            | crate::PointerEvent::Scroll { .. }
            | crate::PointerEvent::TouchUp { .. }
        )
      }),
    );
    focus_on_open(cx);
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::Dialog,
        live_region: crate::accessibility::LiveRegion::Assertive,
        ..Default::default()
      },
      None,
    );
    cx.paint_children();
  }
}

/// A Material 3 alert dialog: optional icon, title, content and actions on a [`Dialog`]
/// (Flutter's `AlertDialog`). Content taller than the window scrolls.
///
/// ```ignore
/// show_dialog(cx, true, |close| ui!(AlertDialog {
///   title: Text { text: "Delete item?" },
///   actions: [TextButton { on_pressed: move || close.call(), child: Text { text: "Cancel" } }],
/// }));
/// ```
#[derive(Widget)]
#[non_exhaustive]
pub struct AlertDialog {
  #[widget(optional)]
  pub icon: Option<crate::render::IconData>,
  #[widget(optional)]
  pub title: Option<Widget>,
  #[widget(optional)]
  pub content: Option<Widget>,
  #[widget(optional)]
  pub actions: Vec<Widget>,
  /// Optional callback invoked when the scrim outside the dialog panel is clicked or Escape/Back is pressed.
  #[widget(optional)]
  pub on_dismiss: Option<Callback>,
  /// Preferred width (see [`Dialog::width`]).
  #[widget(optional)]
  pub width: Option<f32>,
}

impl Element for AlertDialog {
  fn build(&self, _context: &crate::Context) -> Option<Widget> {
    let mut column = Vec::new();
    // With an icon, the icon and title are centered (Material 3).
    let centered = self.icon.is_some();
    if let Some(icon) = self.icon {
      column.push(styled(ui!(Center { child: Icon { icon } }), |t| {
        crate::TextStyle::default().with_color(t.color_scheme.secondary)
      }));
    }
    if let Some(title) = &self.title {
      let title = styled(title.clone(), |t| {
        t.text_theme.headline_small.clone().with_color(t.color_scheme.on_surface)
      });
      column.push(if centered { ui!(Center { child: title }) } else { title });
    }
    if let Some(content) = &self.content {
      let content = styled(content.clone(), |t| {
        t.text_theme.body_medium.clone().with_color(t.color_scheme.on_surface_variant)
      });
      column.push(ui!(Flexible { child: SingleChildScrollView { child: content } }));
    }
    if !self.actions.is_empty() {
      column.push(ui!(Row {
        spacing: 8.0,
        main_axis_alignment: MainAxisAlignment::End,
        children: self.actions.clone()
      }));
    }
    let body = ui!(Column {
      spacing: 16.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Start,
      children: column,
    });
    Some(match (&self.on_dismiss, self.width) {
      (Some(cb), Some(w)) => ui!(Dialog { child: body, on_dismiss: cb.clone(), width: w }),
      (Some(cb), None) => ui!(Dialog { child: body, on_dismiss: cb.clone() }),
      (None, Some(w)) => ui!(Dialog { child: body, width: w }),
      (None, None) => ui!(Dialog { child: body }),
    })
  }
}

// ---------------------------------------------------------------------------
// Bottom sheet
// ---------------------------------------------------------------------------

/// Read by `Scaffold`: whether the sheet blocks the screen behind it.
#[derive(Clone, Copy)]
pub(crate) struct SheetData {
  pub modal: bool,
}

/// A surface anchored to the bottom of the screen. Put it in `Scaffold::bottom_sheet`;
/// `modal: true` dims the screen behind it (Flutter's `showModalBottomSheet`).
#[derive(Widget)]
#[non_exhaustive]
pub struct BottomSheet {
  pub child: Widget,
  #[widget(optional)]
  pub show_drag_handle: bool,
  #[widget(optional)]
  pub modal: bool,
}

impl Element for BottomSheet {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn parent_data(&self) -> Option<Box<dyn std::any::Any>> {
    Some(Box::new(SheetData { modal: self.modal }))
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let top = if self.show_drag_handle { 48.0 } else { 16.0 };
    let padding = Padding { left: 0.0, right: 0.0, top, bottom: 16.0 };
    let child = cx.layout_child(
      0,
      constraints.deflate(padding).loosen().tighten(Some(constraints.max_width), None),
    );
    cx.place_child(0, Offset::new(0.0, top));
    constraints.constrain(Size::new(constraints.max_width, child.height + padding.vertical()))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let scheme = cx.theme().color_scheme;
    let rect = cx.rect();
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint { color: scheme.surface_container_low, border: None, radius: 28.0, elevation: 1.0 },
    );
    if self.show_drag_handle {
      let handle = Rect::new(rect.center().x - 16.0, rect.y + 22.0, 32.0, 4.0);
      cx.renderer.fill_rect(handle, scheme.on_surface_variant.with_opacity(0.4), 2.0);
    }
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// Card
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardVariant {
  #[default]
  Elevated,
  Filled,
  Outlined,
}

/// A rounded surface grouping related content (Flutter's `Card`, `Card.filled`, `Card.outlined`).
#[derive(Widget)]
#[non_exhaustive]
pub struct Card {
  pub child: Widget,
  #[widget(optional)]
  pub variant: CardVariant,
  #[widget(optional)]
  pub color: Option<Color>,
  /// Space around the card; unset is 4 px.
  #[widget(optional)]
  pub margin: Option<Padding>,
}

impl Card {
  fn margin(&self) -> Padding {
    self.margin.unwrap_or(Padding::all(4.0))
  }
}

impl Element for Card {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_padded(constraints, self.margin())
  }

  fn paint(&self, cx: &mut PaintCx) {
    let s = cx.theme().color_scheme;
    let m = self.margin();
    let rect = cx.rect().deflate(m.left, m.top, m.right, m.bottom);
    let paint = match self.variant {
      CardVariant::Elevated => BoxPaint {
        color: s.surface,
        border: Some(Border { color: s.outline_variant, width: 1.0 }),
        radius: 8.0,
        elevation: 1.0,
      },
      CardVariant::Filled => BoxPaint {
        color: s.surface_container,
        border: Some(Border { color: s.outline_variant, width: 1.0 }),
        radius: 8.0,
        elevation: 0.0,
      },
      CardVariant::Outlined => BoxPaint {
        color: s.surface,
        border: Some(Border { color: s.outline_variant, width: 1.0 }),
        radius: 8.0,
        elevation: 0.0,
      },
    };
    let paint = BoxPaint { color: self.color.unwrap_or(paint.color), ..paint };
    draw_box(&mut cx.renderer, rect, &paint);
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// Dividers
// ---------------------------------------------------------------------------

/// A thin horizontal line, in a box `height` tall (default 16).
#[derive(Widget)]
#[non_exhaustive]
pub struct Divider {
  #[widget(optional)]
  pub height: f32,
  #[widget(optional)]
  pub thickness: f32,
  #[widget(optional)]
  pub indent: f32,
  #[widget(optional)]
  pub end_indent: f32,
  #[widget(optional)]
  pub color: Option<Color>,
}

impl Element for Divider {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let h = if self.height > 0.0 { self.height } else { 16.0 };
    let w = if constraints.has_bounded_width() { constraints.max_width } else { 0.0 };
    constraints.constrain(Size::new(w, h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let color = self.color.unwrap_or(cx.theme().color_scheme.outline_variant);
    let r = cx.rect();
    let y = r.center().y;
    let thickness = if self.thickness > 0.0 { self.thickness } else { 1.0 };
    cx.renderer.draw_line(
      Offset::new(r.x + self.indent, y),
      Offset::new(r.right() - self.end_indent, y),
      color,
      thickness,
    );
  }
}

/// A thin vertical line, in a box `width` wide (default 16).
#[derive(Widget)]
#[non_exhaustive]
pub struct VerticalDivider {
  #[widget(optional)]
  pub width: f32,
  #[widget(optional)]
  pub thickness: f32,
  #[widget(optional)]
  pub color: Option<Color>,
}

impl Element for VerticalDivider {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let w = if self.width > 0.0 { self.width } else { 16.0 };
    let h = if constraints.has_bounded_height() { constraints.max_height } else { 0.0 };
    constraints.constrain(Size::new(w, h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let color = self.color.unwrap_or(cx.theme().color_scheme.outline_variant);
    let r = cx.rect();
    let x = r.center().x;
    let thickness = if self.thickness > 0.0 { self.thickness } else { 1.0 };
    cx.renderer.draw_line(Offset::new(x, r.y), Offset::new(x, r.bottom()), color, thickness);
  }
}

// ---------------------------------------------------------------------------
// List tile
// ---------------------------------------------------------------------------

/// One row of a list: optional leading widget, title, subtitle and trailing widget.
/// Focusable when `on_tap` is set.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct ListTile {
  #[widget(optional)]
  pub leading: Option<Widget>,
  #[widget(optional)]
  pub title: Option<Widget>,
  #[widget(optional)]
  pub subtitle: Option<Widget>,
  #[widget(optional)]
  pub trailing: Option<Widget>,
  #[widget(optional)]
  pub on_tap: Option<Callback>,
  #[widget(optional)]
  pub selected: bool,
  #[widget(optional)]
  pub disabled: bool,
}

/// The laid-out tile; `ListTile` wraps it to make it focusable.
struct ListTileBody(ListTile);

impl std::ops::Deref for ListTileBody {
  type Target = ListTile;
  fn deref(&self) -> &ListTile {
    &self.0
  }
}

impl Element for ListTile {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let on_tap = self.on_tap.clone().filter(|_| !self.disabled);
    Some(pressable(Widget::from(ListTileBody(self.clone())), on_tap))
  }
}

impl Element for ListTileBody {
  fn children(&self) -> Vec<Widget> {
    let (selected, disabled) = (self.selected, self.disabled);
    let color = move |t: &ThemeData, normal: Color| {
      if disabled {
        disabled_fg(t)
      } else if selected {
        t.color_scheme.primary
      } else {
        normal
      }
    };
    let mut out = Vec::new();
    if let Some(w) = &self.leading {
      out.push(styled(w.clone(), move |t| {
        crate::TextStyle::default().with_color(color(t, t.color_scheme.on_surface_variant))
      }));
    }
    if let Some(w) = &self.title {
      out.push(styled(w.clone(), move |t| {
        t.text_theme.body_large.clone().with_color(color(t, t.color_scheme.on_surface))
      }));
    }
    if let Some(w) = &self.subtitle {
      out.push(styled(w.clone(), move |t| {
        t.text_theme.body_medium.clone().with_color(if disabled {
          disabled_fg(t)
        } else {
          t.color_scheme.on_surface_variant
        })
      }));
    }
    if let Some(w) = &self.trailing {
      out.push(styled(w.clone(), move |t| {
        t.text_theme.label_small.clone().with_color(color(t, t.color_scheme.on_surface_variant))
      }));
    }
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let (pad_l, pad_r, gap) = (16.0, 24.0, 16.0);
    let width = if constraints.has_bounded_width() { constraints.max_width } else { 360.0 };
    let mut i = 0;
    let mut next = |present: bool| {
      present.then(|| {
        i += 1;
        i - 1
      })
    };
    let (lead, title, sub, trail) = (
      next(self.leading.is_some()),
      next(self.title.is_some()),
      next(self.subtitle.is_some()),
      next(self.trailing.is_some()),
    );

    let free = Constraints::loose(Size::new(width, f32::INFINITY));
    let lead_s = lead.map(|i| cx.layout_child(i, free)).unwrap_or(Size::ZERO);
    let trail_s = trail.map(|i| cx.layout_child(i, free)).unwrap_or(Size::ZERO);
    let text_x = pad_l + if lead.is_some() { lead_s.width + gap } else { 0.0 };
    let text_w =
      (width - text_x - pad_r - if trail.is_some() { trail_s.width + gap } else { 0.0 }).max(0.0);
    let text_c = Constraints::loose(Size::new(text_w, f32::INFINITY));
    let title_s = title.map(|i| cx.layout_child(i, text_c)).unwrap_or(Size::ZERO);
    let sub_s = sub.map(|i| cx.layout_child(i, text_c)).unwrap_or(Size::ZERO);

    let text_h = title_s.height + sub_s.height;
    let min_h: f32 = if sub.is_some() { 72.0 } else { 56.0 };
    let height = min_h.max(text_h + 16.0).max(lead_s.height + 16.0).max(trail_s.height + 16.0);

    if let Some(i) = lead {
      cx.place_child(i, Offset::new(pad_l, (height - lead_s.height) / 2.0));
    }
    let top = (height - text_h) / 2.0;
    if let Some(i) = title {
      cx.place_child(i, Offset::new(text_x, top));
    }
    if let Some(i) = sub {
      cx.place_child(i, Offset::new(text_x, top + title_s.height));
    }
    if let Some(i) = trail {
      cx.place_child(
        i,
        Offset::new(width - pad_r - trail_s.width, (height - trail_s.height) / 2.0),
      );
    }
    constraints.constrain(Size::new(width, height))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let s = cx.theme().color_scheme;
    let rect = cx.rect();
    let inset = rect.deflate(6.0, 2.0, 6.0, 2.0);
    if (self.selected || cx.is_focused()) && !self.disabled {
      cx.renderer.fill_rect(inset, s.secondary_container, 6.0);
    } else if cx.is_hovered() && !self.disabled {
      cx.renderer.fill_rect(inset, s.secondary_container.with_opacity(0.55), 6.0);
    }
    cx.paint_children();
  }
}

//! Chips: compact elements for tags, filters, choices, and actions.

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{Callback, ValueChanged, control, disabled_fg};
use crate::render::{
  Border, BoxPaint, IconData, Offset, Rect, Renderer, Size, TextPaint, draw_box, draw_focus,
  draw_icon,
};
use crate::theme::ThemeData;
use crate::{Element, EventKey, Icons, KeyHandler, Widget, keys};

/// Internal: the box every chip variant is drawn with.
#[derive(Clone)]
struct ChipBox {
  label: String,
  leading: Option<IconData>,
  selected: bool,
  on_pressed: Option<Callback>,
  on_deleted: Option<Callback>,
  enabled: bool,
}

impl KeyHandler for ChipBox {
  fn on_key(&self, event: &EventKey) -> bool {
    if keys::is_activate(event.key)
      && let Some(cb) = &self.on_pressed
    {
      cb.call();
      return true;
    }
    if matches!(event.key, keys::DELETE | keys::BACKSPACE | 'x')
      && let Some(cb) = &self.on_deleted
    {
      cb.call();
      return true;
    }
    false
  }
}

impl ChipBox {
  /// The chip, focusable when it can be pressed or deleted.
  fn into_widget(self) -> Widget {
    let enabled = self.enabled && (self.on_pressed.is_some() || self.on_deleted.is_some());
    control(&self.clone(), self, enabled)
  }

  fn paint_text(&self, t: &ThemeData) -> TextPaint {
    let s = &t.color_scheme;
    let color = if !self.enabled {
      disabled_fg(t)
    } else if self.selected {
      s.on_secondary_container
    } else {
      s.on_surface_variant
    };
    t.text_theme.label_large.clone().with_color(color).resolve(t)
  }

  fn pads(&self) -> (f32, f32) {
    (
      if self.leading.is_some() { 8.0 } else { 16.0 },
      if self.on_deleted.is_some() { 8.0 } else { 16.0 },
    )
  }
}

impl Element for ChipBox {
  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let text = cx.measure_text(&self.label, &self.paint_text(cx.theme()));
    let (l, r) = self.pads();
    let icon = if self.leading.is_some() { 18.0 + 8.0 } else { 0.0 };
    let delete = if self.on_deleted.is_some() { 8.0 + 18.0 } else { 0.0 };
    constraints.constrain(Size::new(l + icon + text.width + delete + r, 32.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let r = cx.rect();
    let paint = if self.selected && self.enabled {
      BoxPaint {
        color: s.secondary_container,
        border: Some(Border { color: s.outline, width: 1.0 }),
        radius: 6.0,
        elevation: 0.0,
      }
    } else {
      let border = if self.enabled { s.outline_variant } else { s.on_surface.with_opacity(0.12) };
      BoxPaint {
        color: s.surface,
        border: Some(Border { color: border, width: 1.0 }),
        radius: 6.0,
        elevation: 0.0,
      }
    };
    draw_box(&mut cx.renderer, r, &paint);
    let text = self.paint_text(&t);
    let (l, _) = self.pads();
    let mut x = r.x + l;
    if let Some(icon) = self.leading {
      let color = if self.enabled {
        if self.selected { s.on_secondary_container } else { s.primary }
      } else {
        text.color
      };
      draw_icon(&mut cx.renderer, Rect::new(x, r.center().y - 9.0, 18.0, 18.0), icon, color);
      x += 18.0 + 8.0;
    }
    let size = cx.renderer.measure_text(&self.label, &text);
    cx.renderer.draw_text(Offset::new(x, r.center().y - size.height / 2.0), &self.label, &text);
    if self.on_deleted.is_some() {
      let at = Rect::new(x + size.width + 8.0, r.center().y - 9.0, 18.0, 18.0);
      draw_icon(&mut cx.renderer, at, Icons::CLOSE, text.color);
    }
    if cx.is_focused() {
      let color = s.secondary;
      draw_focus(&mut cx.renderer, r, color, 6.0);
    }
  }
}

/// A compact element showing a label, with an optional avatar icon and delete button.
#[derive(Widget)]
#[non_exhaustive]
pub struct Chip {
  pub label: String,
  #[widget(optional)]
  pub avatar: Option<IconData>,
  /// Shows a delete icon; Delete / `x` calls it when focused.
  #[widget(optional)]
  pub on_deleted: Option<Callback>,
}

impl Element for Chip {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    Some(ChipBox::into_widget(ChipBox {
      label: self.label.clone(),
      leading: self.avatar,
      selected: false,
      on_pressed: None,
      on_deleted: self.on_deleted.clone(),
      enabled: true,
    }))
  }
}

/// A chip that triggers an action (Material 3 assist chip).
#[derive(Widget)]
#[non_exhaustive]
pub struct ActionChip {
  pub label: String,
  #[widget(optional)]
  pub avatar: Option<IconData>,
  #[widget(optional)]
  pub on_pressed: Option<Callback>,
}

impl Element for ActionChip {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    Some(ChipBox::into_widget(ChipBox {
      label: self.label.clone(),
      leading: self.avatar,
      selected: false,
      on_pressed: self.on_pressed.clone(),
      on_deleted: None,
      enabled: self.on_pressed.is_some(),
    }))
  }
}

/// A chip that toggles a filter; shows a check when selected.
#[derive(Widget)]
#[non_exhaustive]
pub struct FilterChip {
  pub label: String,
  pub selected: bool,
  #[widget(optional)]
  pub on_selected: Option<ValueChanged<bool>>,
}

impl Element for FilterChip {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let selected = self.selected;
    Some(ChipBox::into_widget(ChipBox {
      label: self.label.clone(),
      leading: selected.then_some(Icons::CHECK),
      selected,
      on_pressed: self.on_selected.clone().map(|cb| Callback::from(move || cb.call(!selected))),
      on_deleted: None,
      enabled: self.on_selected.is_some(),
    }))
  }
}

/// One choice among a set of chips (single selection).
#[derive(Widget)]
#[non_exhaustive]
pub struct ChoiceChip {
  pub label: String,
  pub selected: bool,
  #[widget(optional)]
  pub on_selected: Option<ValueChanged<bool>>,
}

impl Element for ChoiceChip {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let selected = self.selected;
    Some(ChipBox::into_widget(ChipBox {
      label: self.label.clone(),
      leading: selected.then_some(Icons::CHECK),
      selected,
      on_pressed: self.on_selected.clone().map(|cb| Callback::from(move || cb.call(!selected))),
      on_deleted: None,
      enabled: self.on_selected.is_some(),
    }))
  }
}

/// A chip for a piece of user input (a contact, a tag), usually deletable.
#[derive(Widget)]
#[non_exhaustive]
pub struct InputChip {
  pub label: String,
  #[widget(optional)]
  pub avatar: Option<IconData>,
  #[widget(optional)]
  pub selected: bool,
  #[widget(optional)]
  pub on_pressed: Option<Callback>,
  #[widget(optional)]
  pub on_deleted: Option<Callback>,
}

impl Element for InputChip {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    Some(ChipBox::into_widget(ChipBox {
      label: self.label.clone(),
      leading: self.avatar,
      selected: self.selected,
      on_pressed: self.on_pressed.clone(),
      on_deleted: self.on_deleted.clone(),
      enabled: true,
    }))
  }
}

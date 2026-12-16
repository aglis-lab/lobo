//! Selection controls: `Checkbox` (with optional tristate), `Radio`, `Switch`, `Slider` (with
//! optional value label popup), `RangeSlider`, `CheckboxListTile`, `SwitchListTile`, and
//! `RadioListTile`.

use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{ValueChanged, control, control_no_activate, disabled_fg};
use crate::render::{
  Offset, Rect, Renderer, Size, TextPaint, ToggleColors, TrackColors, draw_checkbox_sized,
  draw_focus, draw_radio, draw_slider, draw_switch_at,
};
use crate::theme::ThemeData;
use crate::{Element, EventKey, KeyHandler, ListTile, Widget, keys, ui};

fn toggle_colors(t: &ThemeData, enabled: bool) -> ToggleColors {
  let s = &t.color_scheme;
  if enabled {
    ToggleColors {
      active: s.primary,
      on_active: s.on_primary,
      inactive: s.outline,
      on_inactive: s.surface_container_highest,
    }
  } else {
    let d = disabled_fg(t);
    ToggleColors {
      active: d,
      on_active: s.surface,
      inactive: d,
      on_inactive: s.surface_container_highest,
    }
  }
}

// ---------------------------------------------------------------------------
// Checkbox (including Tier 3 tristate), Radio, Switch
// ---------------------------------------------------------------------------

/// A box that is checked, unchecked, or (when `tristate: true`) indeterminate (`tri_value: None`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct Checkbox {
  pub value: bool,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<bool>>,
  /// Enables tristate mode (`false -> true -> None -> false`).
  #[widget(optional)]
  pub tristate: bool,
  /// Indeterminate state override when `tristate: true` (`Some(true)` checked, `Some(false)`
  /// unchecked, `None` indeterminate).
  #[widget(optional)]
  pub tri_value: Option<Option<bool>>,
  #[widget(optional)]
  pub on_tri_changed: Option<ValueChanged<Option<bool>>>,
  /// Side of the box in px (default 16, inside a 40 px touch target). When set, the control
  /// is just the box plus 4 px, for dense lists.
  #[widget(optional)]
  pub size: Option<f32>,
}

impl Checkbox {
  fn side(&self) -> f32 {
    self.size.unwrap_or(16.0)
  }

  fn is_enabled(&self) -> bool {
    self.on_changed.is_some() || self.on_tri_changed.is_some()
  }

  fn effective_state(&self) -> Option<bool> {
    if self.tristate { self.tri_value.unwrap_or(Some(self.value)) } else { Some(self.value) }
  }
}

impl KeyHandler for Checkbox {
  fn on_key(&self, event: &EventKey) -> bool {
    if !keys::is_activate(event.key) {
      return false;
    }
    if self.tristate
      && let Some(cb) = &self.on_tri_changed
    {
      let next = match self.effective_state() {
        Some(false) => Some(true),
        Some(true) => None,
        None => Some(false),
      };
      cb.call(next);
      return true;
    }
    if let Some(cb) = &self.on_changed {
      cb.call(!self.value);
      return true;
    }
    false
  }
}

struct CheckboxBody(Checkbox);

impl std::ops::Deref for CheckboxBody {
  type Target = Checkbox;
  fn deref(&self) -> &Checkbox {
    &self.0
  }
}

impl Element for Checkbox {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    Some(control(self, CheckboxBody(self.clone()), self.is_enabled()))
  }
}

impl Element for CheckboxBody {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let s = self.size.map_or(40.0, |s| s + 4.0);
    constraints.constrain(Size::new(s, s))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let colors = toggle_colors(cx.theme(), self.is_enabled());
    let rect = cx.rect();
    let side = self.side();
    match self.effective_state() {
      Some(checked) => draw_checkbox_sized(&mut cx.renderer, rect, side, checked, &colors),
      None => {
        // Indeterminate: filled primary box with horizontal dash.
        let k = side / 16.0;
        let box_rect = rect.center_rect(Size::new(side + 2.0 * k, side + 2.0 * k));
        cx.renderer.fill_rect(box_rect, colors.active, 2.0 * k);
        cx.renderer.draw_line(
          Offset::new(box_rect.x + 4.0 * k, box_rect.center().y),
          Offset::new(box_rect.right() - 4.0 * k, box_rect.center().y),
          colors.on_active,
          2.0 * k,
        );
      }
    }
    if cx.is_focused() {
      let color = cx.theme().color_scheme.secondary;
      draw_focus(&mut cx.renderer, rect, color, 6.0);
    }
    let state_opt = self.effective_state();
    let enabled = self.is_enabled();
    let a11y_cb = self.0.clone();
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::Checkbox,
        checked: state_opt,
        mixed: state_opt.is_none(),
        disabled: !enabled,
        focused: cx.is_focused(),
        actions: if enabled {
          vec![crate::accessibility::AccessibilityActionKind::Click]
        } else {
          Vec::new()
        },
        ..Default::default()
      },
      enabled.then(|| {
        Rc::new(move |act: &crate::accessibility::AccessibilityAction| {
          if matches!(act, crate::accessibility::AccessibilityAction::Click) {
            a11y_cb.on_key(&EventKey::new(keys::ENTER))
          } else {
            false
          }
        }) as crate::accessibility::SemanticsActionHandler
      }),
    );
  }
}

/// One option of a group: selected when `value == group_value`.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct Radio {
  pub value: usize,
  #[widget(optional)]
  pub group_value: Option<usize>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<usize>>,
}

impl KeyHandler for Radio {
  fn on_key(&self, event: &EventKey) -> bool {
    match &self.on_changed {
      Some(cb) if keys::is_activate(event.key) => {
        cb.call(self.value);
        true
      }
      _ => false,
    }
  }
}

struct RadioBody(Radio);

impl std::ops::Deref for RadioBody {
  type Target = Radio;
  fn deref(&self) -> &Radio {
    &self.0
  }
}

impl Element for Radio {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let enabled = self.on_changed.is_some();
    Some(control(self, RadioBody(self.clone()), enabled))
  }
}

impl Element for RadioBody {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(40.0, 40.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let colors = toggle_colors(cx.theme(), self.on_changed.is_some());
    let rect = cx.rect();
    let checked = self.group_value == Some(self.value);
    draw_radio(&mut cx.renderer, rect, checked, &colors);
    if cx.is_focused() {
      let color = cx.theme().color_scheme.secondary;
      draw_focus(&mut cx.renderer, rect, color, 6.0);
    }
    let enabled = self.on_changed.is_some();
    let a11y_cb = self.0.clone();
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::Radio,
        checked: Some(checked),
        selected: checked,
        disabled: !enabled,
        focused: cx.is_focused(),
        actions: if enabled {
          vec![crate::accessibility::AccessibilityActionKind::Click]
        } else {
          Vec::new()
        },
        ..Default::default()
      },
      enabled.then(|| {
        Rc::new(move |act: &crate::accessibility::AccessibilityAction| {
          if matches!(act, crate::accessibility::AccessibilityAction::Click) {
            a11y_cb.on_key(&EventKey::new(keys::ENTER))
          } else {
            false
          }
        }) as crate::accessibility::SemanticsActionHandler
      }),
    );
  }
}

/// An on/off toggle.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct Switch {
  pub value: bool,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<bool>>,
}

impl KeyHandler for Switch {
  fn on_key(&self, event: &EventKey) -> bool {
    match &self.on_changed {
      Some(cb) if keys::is_activate(event.key) => {
        cb.call(!self.value);
        true
      }
      _ => false,
    }
  }
}

struct SwitchBody(Switch);

impl std::ops::Deref for SwitchBody {
  type Target = Switch;
  fn deref(&self) -> &Switch {
    &self.0
  }
}

impl Element for Switch {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let enabled = self.on_changed.is_some();
    Some(control(self, SwitchBody(self.clone()), enabled))
  }
}

impl Element for SwitchBody {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(60.0, 40.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let colors = toggle_colors(cx.theme(), self.on_changed.is_some());
    let rect = cx.rect();
    let t = cx.animate_f32(if self.value { 1.0 } else { 0.0 }, 160.0, crate::Curve::FastOutSlowIn);
    draw_switch_at(&mut cx.renderer, rect, t, &colors);
    if cx.is_focused() {
      let color = cx.theme().color_scheme.secondary;
      draw_focus(&mut cx.renderer, rect, color, 6.0);
    }
    let enabled = self.on_changed.is_some();
    let a11y_cb = self.0.clone();
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::Switch,
        checked: Some(self.value),
        disabled: !enabled,
        focused: cx.is_focused(),
        actions: if enabled {
          vec![crate::accessibility::AccessibilityActionKind::Click]
        } else {
          Vec::new()
        },
        ..Default::default()
      },
      enabled.then(|| {
        Rc::new(move |act: &crate::accessibility::AccessibilityAction| {
          if matches!(act, crate::accessibility::AccessibilityAction::Click) {
            a11y_cb.on_key(&EventKey::new(keys::ENTER))
          } else {
            false
          }
        }) as crate::accessibility::SemanticsActionHandler
      }),
    );
  }
}

// ---------------------------------------------------------------------------
// CheckboxListTile, SwitchListTile, RadioListTile (Tier 1)
// ---------------------------------------------------------------------------

/// A [`ListTile`] combined with a [`Checkbox`]. Tapping the row toggles the checkbox.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct CheckboxListTile {
  pub value: bool,
  pub title: Widget,
  #[widget(optional)]
  pub subtitle: Option<Widget>,
  #[widget(optional)]
  pub secondary: Option<Widget>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<bool>>,
}

impl Element for CheckboxListTile {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let val = self.value;
    let on_tap = self.on_changed.clone().map(|cb| crate::Callback::from(move || cb.call(!val)));
    Some(ui!(ListTile {
      leading: self.secondary.clone(),
      title: self.title.clone(),
      subtitle: self.subtitle.clone(),
      trailing: Checkbox { value: self.value, on_changed: self.on_changed.clone() },
      on_tap: on_tap,
    }))
  }
}

/// A [`ListTile`] combined with a [`Switch`]. Tapping the row toggles the switch.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct SwitchListTile {
  pub value: bool,
  pub title: Widget,
  #[widget(optional)]
  pub subtitle: Option<Widget>,
  #[widget(optional)]
  pub secondary: Option<Widget>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<bool>>,
}

impl Element for SwitchListTile {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let val = self.value;
    let on_tap = self.on_changed.clone().map(|cb| crate::Callback::from(move || cb.call(!val)));
    Some(ui!(ListTile {
      leading: self.secondary.clone(),
      title: self.title.clone(),
      subtitle: self.subtitle.clone(),
      trailing: Switch { value: self.value, on_changed: self.on_changed.clone() },
      on_tap: on_tap,
    }))
  }
}

/// A [`ListTile`] combined with a [`Radio`]. Tapping the row selects this radio option.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct RadioListTile {
  pub value: usize,
  #[widget(optional)]
  pub group_value: Option<usize>,
  pub title: Widget,
  #[widget(optional)]
  pub subtitle: Option<Widget>,
  #[widget(optional)]
  pub secondary: Option<Widget>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<usize>>,
}

impl Element for RadioListTile {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let val = self.value;
    let on_tap = self.on_changed.clone().map(|cb| crate::Callback::from(move || cb.call(val)));
    let radio = Widget::from(Radio {
      value: self.value,
      group_value: self.group_value,
      on_changed: self.on_changed.clone(),
    });
    Some(ui!(ListTile {
      leading: radio,
      title: self.title.clone(),
      subtitle: self.subtitle.clone(),
      trailing: self.secondary.clone(),
      on_tap: on_tap,
    }))
  }
}

// ---------------------------------------------------------------------------
// Slider (with Tier 2 value label popup) & RangeSlider (Tier 2)
// ---------------------------------------------------------------------------

/// Picks a value in `min..=max` (default `0..=1`). Set `label` to show a value pill above the
/// thumb while dragging or focused.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct Slider {
  pub value: f32,
  #[widget(optional)]
  pub min: f32,
  #[widget(optional)]
  pub max: Option<f32>,
  #[widget(optional)]
  pub divisions: Option<u32>,
  /// Optional value indicator label rendered above the thumb while dragging or focused.
  #[widget(optional)]
  pub label: Option<String>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<f32>>,
}

impl Slider {
  fn max(&self) -> f32 {
    self.max.unwrap_or(1.0)
  }

  fn fraction(&self) -> f32 {
    let span = self.max() - self.min;
    if span <= 0.0 { 0.0 } else { ((self.value - self.min) / span).clamp(0.0, 1.0) }
  }
}

impl KeyHandler for Slider {
  fn on_key(&self, event: &EventKey) -> bool {
    let Some(cb) = &self.on_changed else { return false };
    let span = self.max() - self.min;
    let step = match self.divisions {
      Some(d) if d > 0 => span / d as f32,
      _ => span / 20.0,
    };
    let delta = match event.key {
      keys::LEFT | keys::DOWN | '-' => -step,
      keys::RIGHT | keys::UP | '+' | '=' => step,
      _ => return false,
    };
    let mut next = (self.value + delta).clamp(self.min, self.max());
    if let Some(d) = self.divisions.filter(|d| *d > 0) {
      let i = ((next - self.min) / span * d as f32).round();
      next = self.min + i * span / d as f32;
    }
    if next != self.value {
      cb.call(next);
    }
    true
  }
}

struct SliderBody(Slider);

impl std::ops::Deref for SliderBody {
  type Target = Slider;
  fn deref(&self) -> &Slider {
    &self.0
  }
}

#[derive(Default)]
struct SliderPointerState {
  region_id: Option<u64>,
  dragging: bool,
}

impl Element for Slider {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let enabled = self.on_changed.is_some();
    Some(control_no_activate(self, SliderBody(self.clone()), enabled))
  }
}

impl Element for SliderBody {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let w = if constraints.has_bounded_width() { constraints.max_width } else { 200.0 };
    constraints.constrain(Size::new(w, 40.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let enabled = self.on_changed.is_some();
    let s = t.color_scheme;
    let colors = if enabled {
      TrackColors { active: s.primary, inactive: s.secondary_container, thumb: s.primary }
    } else {
      let d = disabled_fg(&t);
      TrackColors { active: d, inactive: s.on_surface.with_opacity(0.12), thumb: d }
    };
    let rect = cx.rect();
    let track = Rect::new(rect.x + 12.0, rect.y, (rect.width - 24.0).max(0.0), rect.height);
    let state = cx.state::<SliderPointerState>();
    let dragging = state.borrow().dragging;

    if let Some(cb) = self.on_changed.clone() {
      let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
      let min = self.min;
      let max = self.max();
      let divisions = self.divisions;
      let state_cb = state.clone();
      cx.register_pointer(
        id,
        Rc::new(move |ev: &crate::PointerEvent, r: Rect| {
          let x = if let Some(pos) = ev.is_primary_down() {
            state_cb.borrow_mut().dragging = true;
            pos.x
          } else if let Some(pos) = ev.is_move() {
            if !state_cb.borrow().dragging {
              return false;
            }
            pos.x
          } else if ev.is_primary_up().is_some()
            || matches!(ev, crate::PointerEvent::TouchCancel { .. })
          {
            state_cb.borrow_mut().dragging = false;
            return true;
          } else {
            return false;
          };
          let track_w = (r.width - 24.0).max(1.0);
          let frac = ((x - (r.x + 12.0)) / track_w).clamp(0.0, 1.0);
          let span = max - min;
          let mut next = min + frac * span;
          if let Some(d) = divisions.filter(|d| *d > 0) {
            let i = ((next - min) / span * d as f32).round();
            next = (min + i * span / d as f32).clamp(min, max);
          }
          cb.call(next);
          true
        }),
      );
    }

    let frac = self.fraction();
    draw_slider(&mut cx.renderer, track, frac, &colors);
    if (dragging || cx.is_focused())
      && let Some(label) = &self.label
    {
      let thumb_x = track.x + frac * track.width;
      let paint = TextPaint { color: s.on_primary, size: 11.5, bold: true, ..Default::default() };
      let ts = cx.renderer.measure_text(label, &paint);
      let pill_w = (ts.width + 14.0).max(28.0);
      let pill = Rect::new(thumb_x - pill_w * 0.5, rect.y - 26.0, pill_w, 22.0);
      cx.renderer.fill_rect(pill, s.primary, 11.0);
      cx.renderer.draw_text(pill.center_rect(ts).origin(), label, &paint);
    }
    if cx.is_focused() {
      let color = s.secondary;
      draw_focus(&mut cx.renderer, rect, color, 6.0);
    }
    let a11y_slider = self.0.clone();
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::Slider,
        value: Some(self.label.clone().unwrap_or_else(|| format!("{:.2}", self.value))),
        disabled: !enabled,
        focused: cx.is_focused(),
        actions: if enabled {
          vec![
            crate::accessibility::AccessibilityActionKind::Increment,
            crate::accessibility::AccessibilityActionKind::Decrement,
          ]
        } else {
          Vec::new()
        },
        ..Default::default()
      },
      enabled.then(|| {
        Rc::new(move |act: &crate::accessibility::AccessibilityAction| match act {
          crate::accessibility::AccessibilityAction::Increment => {
            a11y_slider.on_key(&EventKey::new(keys::RIGHT))
          }
          crate::accessibility::AccessibilityAction::Decrement => {
            a11y_slider.on_key(&EventKey::new(keys::LEFT))
          }
          _ => false,
        }) as crate::accessibility::SemanticsActionHandler
      }),
    );
  }
}

/// Start and end values for a [`RangeSlider`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RangeValues {
  pub start: f32,
  pub end: f32,
}

impl RangeValues {
  pub fn new(start: f32, end: f32) -> Self {
    if start <= end { RangeValues { start, end } } else { RangeValues { start: end, end: start } }
  }
}

#[derive(Default)]
struct RangeSliderState {
  region_id: Option<u64>,
  /// `Some(0)` = dragging start thumb, `Some(1)` = dragging end thumb.
  active_thumb: Option<u8>,
}

/// Dual-thumb slider selecting a `[start, end]` range in `min..=max` (Flutter's `RangeSlider`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct RangeSlider {
  pub values: RangeValues,
  #[widget(optional)]
  pub min: f32,
  #[widget(optional)]
  pub max: Option<f32>,
  #[widget(optional)]
  pub divisions: Option<u32>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<RangeValues>>,
}

impl Element for RangeSlider {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let w = if constraints.has_bounded_width() { constraints.max_width } else { 220.0 };
    constraints.constrain(Size::new(w, 40.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme();
    let s = &t.color_scheme;
    let enabled = self.on_changed.is_some();
    let active = if enabled { s.primary } else { disabled_fg(t) };
    let inactive = if enabled { s.secondary_container } else { s.on_surface.with_opacity(0.12) };

    let rect = cx.rect();
    let max = self.max.unwrap_or(1.0);
    let min = self.min;
    let span = (max - min).max(f32::EPSILON);
    let track_x = rect.x + 12.0;
    let track_w = (rect.width - 24.0).max(1.0);
    let cy = rect.center().y;

    let f0 = ((self.values.start - min) / span).clamp(0.0, 1.0);
    let f1 = ((self.values.end - min) / span).clamp(f0, 1.0);
    let x0 = track_x + f0 * track_w;
    let x1 = track_x + f1 * track_w;

    cx.renderer.fill_rect(Rect::new(track_x, cy - 2.0, track_w, 4.0), inactive, 2.0);
    cx.renderer.fill_rect(Rect::new(x0, cy - 2.0, (x1 - x0).max(2.0), 4.0), active, 2.0);
    cx.renderer.fill_circle(Offset::new(x0, cy), 8.0, active);
    cx.renderer.fill_circle(Offset::new(x1, cy), 8.0, active);

    if let Some(cb) = self.on_changed.clone() {
      let state = cx.state::<RangeSliderState>();
      let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
      let values = self.values;
      let divisions = self.divisions;
      let st_cb = state.clone();
      cx.register_pointer(
        id,
        Rc::new(move |ev: &crate::PointerEvent, r: Rect| {
          let tw = (r.width - 24.0).max(1.0);
          let to_val = |x: f32| {
            let f = ((x - (r.x + 12.0)) / tw).clamp(0.0, 1.0);
            let mut v = min + f * span;
            if let Some(d) = divisions.filter(|d| *d > 0) {
              let i = ((v - min) / span * d as f32).round();
              v = (min + i * span / d as f32).clamp(min, max);
            }
            v
          };
          if let Some(pos) = ev.is_primary_down() {
            let v = to_val(pos.x);
            let pick = if (v - values.start).abs() <= (v - values.end).abs() { 0 } else { 1 };
            st_cb.borrow_mut().active_thumb = Some(pick);
            let next = if pick == 0 {
              RangeValues { start: v.min(values.end), end: values.end }
            } else {
              RangeValues { start: values.start, end: v.max(values.start) }
            };
            cb.call(next);
            return true;
          }
          if let Some(pos) = ev.is_move() {
            let Some(pick) = st_cb.borrow().active_thumb else { return false };
            let v = to_val(pos.x);
            let next = if pick == 0 {
              RangeValues { start: v.min(values.end), end: values.end }
            } else {
              RangeValues { start: values.start, end: v.max(values.start) }
            };
            cb.call(next);
            return true;
          }
          if ev.is_primary_up().is_some() || matches!(ev, crate::PointerEvent::TouchCancel { .. }) {
            return st_cb.borrow_mut().active_thumb.take().is_some();
          }
          false
        }),
      );
    }
  }
}

//! Communication: badges, progress indicators, snack bars.

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::actions::{ButtonBox, ButtonLook, label};
use crate::material::common::Callback;
use crate::render::{
  BoxPaint, Color, Offset, Rect, Renderer, Size, TextPaint, TrackColors, draw_box,
  draw_circular_progress_at, draw_linear_progress_at,
};
use crate::theme::ThemeData;
use crate::{Element, MainAxisSize, Padding, Row, Spacer, Widget, ui};

/// A small status marker on the top-right corner of `child`: a dot, or a short label.
#[derive(Widget)]
#[non_exhaustive]
pub struct Badge {
  /// Text such as a count; `None` shows a small dot.
  #[widget(optional)]
  pub label: Option<String>,
  #[widget(optional)]
  pub hidden: bool,
  pub child: Widget,
}

impl Element for Badge {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.paint_children();
    if self.hidden {
      return;
    }
    let scheme = cx.theme().color_scheme;
    let child = cx.child_rect(0);
    match &self.label {
      None => {
        cx.renderer.fill_circle(Offset::new(child.right() - 3.0, child.y + 3.0), 3.0, scheme.error);
      }
      Some(text) => {
        let paint =
          TextPaint { color: scheme.on_error, size: 11.0, bold: true, ..TextPaint::default() };
        let s = cx.renderer.measure_text(text, &paint);
        let w = (s.width + 8.0).max(16.0);
        let rect = Rect::new(child.right() - w / 2.0, child.y - 4.0, w, 16.0);
        cx.renderer.fill_rect(rect, scheme.error, 8.0);
        let at = rect.center_rect(s).origin();
        cx.renderer.draw_text(at, text, &paint);
      }
    }
  }
}

fn track_colors(theme: &ThemeData) -> TrackColors {
  let s = &theme.color_scheme;
  TrackColors { active: s.primary, inactive: s.secondary_container, thumb: s.primary }
}

/// Horizontal progress bar. `value` is 0.0..=1.0; unset means indeterminate
/// (drawn as a still frame: there is no animation yet).
#[derive(Widget)]
#[non_exhaustive]
pub struct LinearProgressIndicator {
  #[widget(optional)]
  pub value: Option<f32>,
  /// Bar height; 0 is the default 4.
  #[widget(optional)]
  pub min_height: f32,
}

impl Element for LinearProgressIndicator {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let h = if self.min_height > 0.0 { self.min_height } else { 4.0 };
    let w = if constraints.has_bounded_width() { constraints.max_width } else { 200.0 };
    constraints.constrain(Size::new(w, h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let colors = track_colors(cx.theme());
    let rect = cx.rect();
    let phase = if self.value.is_none() {
      cx.request_repaint();
      cx.state::<crate::LoopingPhase>().borrow().sample(1400.0)
    } else {
      0.0
    };
    draw_linear_progress_at(&mut cx.renderer, rect, self.value, phase, &colors);
  }
}

/// Circular progress ring (48x48). `value` unset means indeterminate (animated).
#[derive(Widget)]
#[non_exhaustive]
pub struct CircularProgressIndicator {
  #[widget(optional)]
  pub value: Option<f32>,
}

impl Element for CircularProgressIndicator {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(48.0, 48.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let colors = track_colors(cx.theme());
    let rect = cx.rect();
    let phase = if self.value.is_none() {
      cx.request_repaint();
      cx.state::<crate::LoopingPhase>().borrow().sample(1100.0)
    } else {
      0.0
    };
    draw_circular_progress_at(&mut cx.renderer, rect, self.value, phase, &colors);
  }
}

/// Infinite spinning loader (shadcn/ui `Spinner` / `Loader2` style).
#[derive(Widget)]
#[non_exhaustive]
pub struct Spinner {
  /// Diameter in logical pixels (defaults to `24.0`).
  #[widget(optional)]
  pub size: f32,
  /// Stroke thickness in logical pixels (defaults to `2.5`).
  #[widget(optional)]
  pub stroke_width: f32,
  /// Optional color override (defaults to `theme.color_scheme.primary`).
  #[widget(optional)]
  pub color: Option<Color>,
  /// Full rotation duration in milliseconds (defaults to `800.0`).
  #[widget(optional)]
  pub period_ms: f32,
}

impl Element for Spinner {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let s = if self.size > 0.0 { self.size } else { 24.0 };
    constraints.constrain(Size::new(s, s))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let color = self.color.unwrap_or(cx.theme().color_scheme.primary);
    let stroke = if self.stroke_width > 0.0 { self.stroke_width } else { 2.5 };
    let period = if self.period_ms > 0.0 { self.period_ms } else { 800.0 };

    cx.request_repaint();
    let phase = cx.state::<crate::LoopingPhase>().borrow().sample(period);

    let c = rect.center();
    let radius = (rect.width.min(rect.height) * 0.5 - stroke * 0.5).max(1.0);
    // Faint background ring
    cx.renderer.stroke_circle(
      c,
      radius,
      crate::render::Border { color: color.with_opacity(0.18), width: stroke },
    );
    // Smooth 270-degree rotating arc
    let sweep = 0.72f32;
    let steps = 28usize;
    let point = |t: f32| {
      let a = (phase + t) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
      Offset::new(c.x + radius * a.cos(), c.y + radius * a.sin())
    };
    for i in 0..steps {
      let t0 = sweep * i as f32 / steps as f32;
      let t1 = sweep * (i + 1) as f32 / steps as f32;
      cx.renderer.draw_line(point(t0), point(t1), color, stroke);
    }
  }
}

/// The button of a `SnackBar`.
#[derive(Widget, Clone)]
pub struct SnackBarAction {
  pub label: String,
  #[widget(optional)]
  pub on_pressed: Option<Callback>,
}

/// A short message at the bottom of the screen. Put it in `Scaffold::snack_bar` while
/// it should show; there is no timer or animation, so the app removes it.
#[derive(Widget)]
#[non_exhaustive]
pub struct SnackBar {
  pub content: Widget,
  #[widget(optional)]
  pub action: Option<SnackBarAction>,
}

impl Element for SnackBar {
  fn children(&self) -> Vec<Widget> {
    let mut row = vec![self.content.clone(), ui!(Spacer {})];
    if let Some(action) = &self.action {
      // Flutter's SnackBarAction: inverse-primary text.
      row.push(ButtonBox::into_widget(ButtonBox {
        child: label(&action.label),
        on_pressed: action.on_pressed.clone(),
        look: std::rc::Rc::new(|t: &ThemeData, _| ButtonLook {
          bg: Color::TRANSPARENT,
          fg: t.color_scheme.inverse_primary,
          border: None,
          elevation: 0.0,
        }),
        padding: Padding::symmetric(12.0, 0.0),
        min: Size::new(48.0, 40.0),
        radius: 20.0,
        font_size: None,
      }));
    }
    vec![ui!(Row {
      spacing: 8.0,
      main_axis_size: MainAxisSize::Max,
      cross_axis_alignment: crate::CrossAxisAlignment::Center,
      children: row
    })]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let t = cx.theme();
    cx.set_child_style(
      t.text_theme.body_medium.clone().with_color(t.color_scheme.on_inverse_surface),
    );
    let padding = Padding { left: 16.0, right: 8.0, top: 4.0, bottom: 4.0 };
    let child = cx.layout_child(
      0,
      constraints
        .deflate(padding)
        .with_max_height(f32::INFINITY)
        .loosen()
        .tighten(Some(constraints.max_width - padding.horizontal()), None),
    );
    let h = (child.height + padding.vertical()).max(48.0);
    cx.place_child(0, Offset::new(padding.left, (h - child.height) / 2.0));
    constraints.constrain(Size::new(constraints.max_width, h))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let scheme = cx.theme().color_scheme;
    let rect = cx.rect();
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint { color: scheme.inverse_surface, border: None, radius: 4.0, elevation: 3.0 },
    );
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// Tooltip (Tier 1)
// ---------------------------------------------------------------------------

struct TooltipState {
  region_id: Option<u64>,
  visible: crate::Signal<bool>,
}

impl Default for TooltipState {
  fn default() -> Self {
    TooltipState { region_id: None, visible: crate::Signal::new(false) }
  }
}

/// Shows a floating message bubble above or below `child` on pointer hover, touch press, or
/// keyboard focus (Flutter's `Tooltip`). Works on both focusable and non-focusable widgets.
#[derive(Widget)]
#[non_exhaustive]
pub struct Tooltip {
  pub message: String,
  /// Prefer placing the tooltip below the child (default `true`).
  #[widget(optional)]
  pub prefer_below: Option<bool>,
  pub child: Widget,
}

impl Element for Tooltip {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone(), Widget::from(TooltipBubble { message: self.message.clone() })]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let anchor = cx.layout_child(0, constraints);
    let bubble = cx.layout_child(1, Constraints::loose(Size::new(280.0, 64.0)));
    let x = (anchor.width - bubble.width) * 0.5;
    let y =
      if self.prefer_below.unwrap_or(true) { anchor.height + 6.0 } else { -bubble.height - 6.0 };
    cx.place_child(1, Offset::new(x, y));
    anchor
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<TooltipState>();
    let vis = state.borrow().visible.clone();
    let show = vis.get() || cx.is_focused();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let vis_cb = vis.clone();
    cx.register_pointer(
      id,
      std::rc::Rc::new(move |ev: &crate::PointerEvent, rect: Rect| match ev {
        crate::PointerEvent::Move(pos) => {
          let inside = rect.contains(*pos);
          if vis_cb.peek() != inside {
            vis_cb.set(inside);
          }
          false
        }
        crate::PointerEvent::TouchDown { .. } => {
          vis_cb.set(true);
          false
        }
        crate::PointerEvent::Leave
        | crate::PointerEvent::TouchUp { .. }
        | crate::PointerEvent::TouchCancel { .. } => {
          if vis_cb.peek() {
            vis_cb.set(false);
          }
          false
        }
        _ => false,
      }),
    );
    cx.paint_child(0);
    if show {
      cx.paint_child_on_top(1);
    }
  }
}

struct TooltipBubble {
  message: String,
}

impl Element for TooltipBubble {
  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let t = cx.theme();
    let paint =
      t.text_theme.body_small.clone().with_color(t.color_scheme.on_inverse_surface).resolve(t);
    let s = cx.measure_text(&self.message, &paint);
    constraints.constrain(Size::new(s.width + 16.0, (s.height + 8.0).max(24.0)))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let rect = cx.rect();
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint { color: s.inverse_surface, border: None, radius: 4.0, elevation: 2.0 },
    );
    let paint = t.text_theme.body_small.clone().with_color(s.on_inverse_surface).resolve(&t);
    let ts = cx.renderer.measure_text(&self.message, &paint);
    cx.renderer.draw_text(rect.center_rect(ts).origin(), &self.message, &paint);
  }
}

//! Drawing interface re-exported from [`renderer`], plus Material widget drawing helpers.
//!
//! Backends implement [`Renderer`] primitives; widgets paint through `Recorder` into a
//! retained [`Scene`] using these free functions for Material controls.

pub use lobo_renderer::*;

/// Soft shadow under a box of the given elevation.
pub fn draw_shadow(r: &mut dyn Renderer, rect: Rect, radius: f32, elevation: f32) {
  if elevation <= 0.0 {
    return;
  }
  let spread = (elevation * 1.5).min(6.0);
  let shadow =
    Rect::new(rect.x, rect.y + spread * 0.5, rect.width, rect.height).inflate(spread * 0.25);
  r.fill_rect(shadow, Color::BLACK.with_opacity(0.06), radius + spread * 0.25);
}

/// A soft, layered shadow (several blurred-looking rings that fade out), darker and
/// wider with `elevation`; `color` is usually black or a tint of the box's color.
pub fn draw_soft_shadow(
  r: &mut dyn Renderer,
  rect: Rect,
  radius: f32,
  elevation: f32,
  color: Color,
) {
  if elevation <= 0.0 {
    return;
  }
  const LAYERS: usize = 5;
  let reach = elevation.min(24.0);
  let base = (color.a as f32 / 255.0) * 0.07;
  for i in (0..LAYERS).rev() {
    let f = (i + 1) as f32 / LAYERS as f32;
    let grow = reach * f * 0.8;
    let shadow =
      Rect::new(rect.x, rect.y + reach * f * 0.45, rect.width, rect.height).inflate(grow);
    r.fill_rect(shadow, color.with_opacity(base * (1.2 - f)), radius + grow);
  }
}

/// Fills `rect` with a linear gradient from `from` to `to` (left to right, or top to
/// bottom when `vertical`), with rounded corners of `radius`.
pub fn fill_gradient(
  r: &mut dyn Renderer,
  rect: Rect,
  from: Color,
  to: Color,
  radius: f32,
  vertical: bool,
) {
  if rect.width <= 0.0 || rect.height <= 0.0 {
    return;
  }
  if from == to {
    r.fill_rect(rect, from, radius);
    return;
  }
  let len = if vertical { rect.height } else { rect.width };
  let radius = radius.min(rect.width / 2.0).min(rect.height / 2.0);
  // The rounded ends in their end colors, then bands in between.
  let cap = (radius * 2.0).min(len / 2.0);
  let (head, tail) = if vertical {
    (
      Rect::new(rect.x, rect.y, rect.width, cap),
      Rect::new(rect.x, rect.bottom() - cap, rect.width, cap),
    )
  } else {
    (
      Rect::new(rect.x, rect.y, cap, rect.height),
      Rect::new(rect.right() - cap, rect.y, cap, rect.height),
    )
  };
  r.fill_rect(head, from, radius);
  r.fill_rect(tail, to, radius);
  let inner = (len - 2.0 * radius).max(0.0);
  let steps = ((inner / 3.0).ceil() as usize).clamp(1, 96);
  let step = inner / steps as f32;
  for i in 0..steps {
    let a = radius + i as f32 * step;
    let c = from.lerp(to, (a + step / 2.0) / len);
    // Overlap by half a pixel so bands leave no seams.
    let band = if vertical {
      Rect::new(rect.x, rect.y + a, rect.width, step + 0.5)
    } else {
      Rect::new(rect.x + a, rect.y, step + 0.5, rect.height)
    };
    r.fill_rect(band, c, 0.0);
  }
}

/// A Material surface: shadow, fill, then outline.
pub fn draw_box(r: &mut dyn Renderer, rect: Rect, paint: &BoxPaint) {
  draw_shadow(r, rect, paint.radius, paint.elevation);
  if paint.color.a > 0 {
    r.fill_rect(rect, paint.color, paint.radius);
  }
  if let Some(border) = paint.border {
    r.stroke_rect(rect, border, paint.radius);
  }
}

/// Draws `icon` centered in `rect`.
pub fn draw_icon(r: &mut dyn Renderer, rect: Rect, icon: IconData, color: Color) {
  let side = rect.height.min(rect.width);
  match icon {
    IconData::Font(ch) => {
      let paint =
        TextPaint { color, size: side, family: Some(ICON_FONT_FAMILY), ..TextPaint::default() };
      let mut buf = [0u8; 4];
      let glyph = ch.encode_utf8(&mut buf);
      let size = r.measure_text(glyph, &paint);
      r.draw_text(rect.center_rect(size).origin(), glyph, &paint);
    }
    IconData::Path { d, size, stroke } => {
      let origin = rect.center_rect(Size::new(side, side)).origin();
      let scale = side / size;
      match stroke {
        Some(width) => r.stroke_path(d, origin, scale, Border::new(color, width)),
        None => r.fill_path(d, origin, scale, color),
      }
    }
  }
}

/// Checkbox centered in `rect` (shadcn/ui 16 px rounded-sm box).
pub fn draw_checkbox(r: &mut dyn Renderer, rect: Rect, checked: bool, colors: &ToggleColors) {
  draw_checkbox_sized(r, rect, 16.0, checked, colors);
}

/// [`draw_checkbox`] with a `side` px box; the mark and corners scale with it.
pub fn draw_checkbox_sized(
  r: &mut dyn Renderer,
  rect: Rect,
  side: f32,
  checked: bool,
  colors: &ToggleColors,
) {
  let k = side / 16.0;
  let b = rect.center_rect(Size::new(side, side));
  if checked {
    r.fill_rect(b, colors.active, 4.0 * k);
    let c = b.center();
    r.draw_line(
      Offset::new(b.x + 3.5 * k, c.y + 0.5 * k),
      Offset::new(c.x - 1.0 * k, b.bottom() - 4.0 * k),
      colors.on_active,
      1.75 * k.max(0.75),
    );
    r.draw_line(
      Offset::new(c.x - 1.0 * k, b.bottom() - 4.0 * k),
      Offset::new(b.right() - 3.5 * k, b.y + 4.5 * k),
      colors.on_active,
      1.75 * k.max(0.75),
    );
  } else {
    r.stroke_rect(b, Border { color: colors.active, width: 1.5 }, 4.0 * k);
  }
}

/// Radio button centered in `rect` (shadcn/ui 16 px ring).
pub fn draw_radio(r: &mut dyn Renderer, rect: Rect, selected: bool, colors: &ToggleColors) {
  let c = rect.center();
  r.stroke_circle(c, 8.0, Border { color: colors.active, width: 1.5 });
  if selected {
    r.fill_circle(c, 4.0, colors.active);
  }
}

/// Switch centered in `rect` (44x24 shadcn/ui track).
pub fn draw_switch(r: &mut dyn Renderer, rect: Rect, on: bool, colors: &ToggleColors) {
  draw_switch_at(r, rect, if on { 1.0 } else { 0.0 }, colors);
}

/// Switch centered in `rect` at animated progress `t` (`0.0` = off, `1.0` = on).
pub fn draw_switch_at(r: &mut dyn Renderer, rect: Rect, t: f32, colors: &ToggleColors) {
  let t = t.clamp(0.0, 1.0);
  let track = rect.center_rect(Size::new(44.0, 24.0));
  let track_color = crate::anim::lerp_color(colors.on_inactive, colors.active, t);
  r.fill_rect(track, track_color, 12.0);
  let thumb_x = crate::anim::lerp(track.x + 12.0, track.right() - 12.0, t);
  r.fill_circle(Offset::new(thumb_x, track.center().y), 9.5, colors.on_active);
}

/// Horizontal slider across `rect`; `fraction` is 0.0..=1.0 (shadcn/ui style).
pub fn draw_slider(r: &mut dyn Renderer, rect: Rect, fraction: f32, colors: &TrackColors) {
  let y = rect.center().y;
  let x = rect.x + rect.width * fraction.clamp(0.0, 1.0);
  r.fill_rect(Rect::new(rect.x, y - 3.0, rect.width, 6.0), colors.inactive, 3.0);
  r.fill_rect(Rect::new(rect.x, y - 3.0, (x - rect.x).max(0.0), 6.0), colors.active, 3.0);
  r.fill_circle(Offset::new(x, y), 8.5, Color::WHITE);
  r.stroke_circle(Offset::new(x, y), 8.5, Border { color: colors.thumb, width: 2.0 });
}

/// Linear progress bar across `rect`. `None` is indeterminate.
pub fn draw_linear_progress(
  r: &mut dyn Renderer,
  rect: Rect,
  value: Option<f32>,
  colors: &TrackColors,
) {
  draw_linear_progress_at(r, rect, value, 0.2, colors);
}

/// Linear progress bar with explicit indeterminate `phase` (`0.0..1.0`).
pub fn draw_linear_progress_at(
  r: &mut dyn Renderer,
  rect: Rect,
  value: Option<f32>,
  phase: f32,
  colors: &TrackColors,
) {
  r.fill_rect(rect, colors.inactive, rect.height / 2.0);
  let (start, end) = match value {
    Some(v) => (0.0, v.clamp(0.0, 1.0)),
    None => {
      let head = (phase * 1.4).min(1.0);
      let tail = ((phase - 0.35) * 1.54).clamp(0.0, 1.0);
      (tail, head.max(tail))
    }
  };
  let bar = Rect::new(rect.x + rect.width * start, rect.y, rect.width * (end - start), rect.height);
  r.fill_rect(bar, colors.active, rect.height / 2.0);
}

/// Circular progress ring in `rect`. `None` is indeterminate.
pub fn draw_circular_progress(
  r: &mut dyn Renderer,
  rect: Rect,
  value: Option<f32>,
  colors: &TrackColors,
) {
  draw_circular_progress_at(r, rect, value, 0.0, colors);
}

/// Circular progress ring with explicit indeterminate `phase` (`0.0..1.0`).
pub fn draw_circular_progress_at(
  r: &mut dyn Renderer,
  rect: Rect,
  value: Option<f32>,
  phase: f32,
  colors: &TrackColors,
) {
  let c = rect.center();
  let radius = rect.width.min(rect.height) / 2.0 - 2.0;
  r.stroke_circle(c, radius, Border { color: colors.inactive, width: 4.0 });
  let (start_turn, sweep) = match value {
    Some(v) => (0.0, v.clamp(0.0, 1.0)),
    None => (phase, 0.28 + 0.14 * (phase * std::f32::consts::TAU).sin()),
  };
  // Arc as short segments, clockwise from 12 o'clock.
  let steps = (sweep * 48.0).ceil().max(1.0) as usize;
  let point = |t: f32| {
    let a = (start_turn + t) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
    Offset::new(c.x + radius * a.cos(), c.y + radius * a.sin())
  };
  for i in 0..steps {
    let t0 = sweep * i as f32 / steps as f32;
    let t1 = sweep * (i + 1) as f32 / steps as f32;
    r.draw_line(point(t0), point(t1), colors.active, 4.0);
  }
}

/// Keyboard focus indicator around `rect` (shadcn/ui soft ring).
pub fn draw_focus(r: &mut dyn Renderer, rect: Rect, color: Color, radius: f32) {
  r.stroke_rect(
    rect.inflate(2.0),
    Border { color: color.with_opacity(0.55), width: 1.5 },
    radius + 2.0,
  );
}

/// Text-input caret with its top at `at`.
pub fn draw_caret(r: &mut dyn Renderer, at: Offset, height: f32, color: Color) {
  r.draw_line(at, Offset::new(at.x, at.y + height), color, 2.0);
}

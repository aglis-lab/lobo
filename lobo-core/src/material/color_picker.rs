//! Color editing: `ColorPicker` (saturation/value square, hue and alpha bars) and `ColorWell`
//! (a swatch that opens a `ColorPicker` in a popup).

use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::pressable;
use crate::render::{Border, Color, ImageData, ImageFit, Offset, Rect, Renderer, Size, TextPaint};
use crate::{Callback, Context, Element, MenuAnchor, Padding, PointerEvent, Signal, Widget, ui};

/// Compact HSV + alpha color editor: a saturation/value square, a hue bar and an alpha bar,
/// with the hex value under them. Dragging any of them edits `value`.
#[derive(Widget)]
#[non_exhaustive]
pub struct ColorPicker {
  pub value: Signal<Color>,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
  Square,
  Hue,
  Alpha,
}

#[derive(Default)]
struct PickerState {
  region: Option<u64>,
  /// The last color shown and its HSV, so hue survives grey and black.
  hsv: Option<(Color, [f32; 3])>,
  drag: Option<Part>,
  square: Option<ImageData>,
  alpha: Option<ImageData>,
}

impl PickerState {
  fn hsv_of(&mut self, c: Color) -> [f32; 3] {
    match self.hsv {
      Some((shown, hsv)) if shown == c => hsv,
      _ => {
        let mut hsv = rgb_to_hsv(c);
        if let Some((_, [h, ..])) = self.hsv.filter(|_| hsv[1] == 0.0 || hsv[2] == 0.0) {
          hsv[0] = h;
        }
        self.hsv = Some((c, hsv));
        hsv
      }
    }
  }
}

const SIDE: f32 = 200.0;
const BAR: f32 = 12.0;
const GAP: f32 = 8.0;

/// Rects of the square and the two bars inside the picker's `r`.
fn parts(r: Rect) -> [(Part, Rect); 3] {
  let w = r.width;
  let square = Rect::new(r.x, r.y, w, (w * 0.6).round());
  let hue = Rect::new(r.x, square.bottom() + GAP, w, BAR);
  let alpha = Rect::new(r.x, hue.bottom() + GAP, w, BAR);
  [(Part::Square, square), (Part::Hue, hue), (Part::Alpha, alpha)]
}

impl Element for ColorPicker {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let w = SIDE.min(constraints.max_width);
    constraints.constrain(Size::new(w, (w * 0.6).round() + 2.0 * (GAP + BAR) + GAP + 16.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let color = self.value.get();
    let state = cx.state::<PickerState>();
    let r = cx.rect();
    let [(_, square), (_, hue), (_, alpha)] = parts(r);
    let [h, s, v] = state.borrow_mut().hsv_of(color);
    let (square_img, alpha_img) = {
      let mut st = state.borrow_mut();
      let img =
        |slot: &mut Option<ImageData>, w: u32, h_px: u32, px: &dyn Fn(u32, u32) -> Color| {
          let rgba: Vec<u8> = (0..h_px)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
              let c = px(x, y);
              [c.r, c.g, c.b, c.a]
            })
            .collect();
          let next = match slot.as_ref() {
            Some(prev) => prev.next_frame(w, h_px, rgba),
            None => ImageData::new(w, h_px, rgba),
          };
          slot.clone_from(&next);
          next
        };
      let sq =
        img(&mut st.square, 32, 32, &|x, y| hsv_to_rgb(h, x as f32 / 31.0, 1.0 - y as f32 / 31.0));
      let opaque = Color { a: 255, ..color };
      let al = img(&mut st.alpha, 32, 1, &|x, _| opaque.with_opacity(x as f32 / 31.0));
      (sq, al)
    };
    let edge = Border::new(cx.theme().color_scheme.outline_variant, 1.0);
    if let Some(img) = &square_img {
      cx.renderer.draw_image(img, square, ImageFit::Fill);
    }
    for i in 0..24 {
      let seg = Rect::new(hue.x + hue.width * i as f32 / 24.0, hue.y, hue.width / 24.0 + 0.5, BAR);
      cx.renderer.fill_rect(seg, hsv_to_rgb(i as f32 * 15.0 + 7.5, 1.0, 1.0), 0.0);
    }
    for i in 0..(alpha.width / 6.0) as usize {
      let light = i % 2 == 0;
      let x = alpha.x + i as f32 * 6.0;
      let top = Rect::new(x, alpha.y, 6.0, BAR / 2.0);
      let bottom = Rect::new(x, alpha.y + BAR / 2.0, 6.0, BAR / 2.0);
      let (a, b) = if light { (0xDDDDDD, 0xFFFFFF) } else { (0xFFFFFF, 0xDDDDDD) };
      cx.renderer.fill_rect(top, Color::hex(a), 0.0);
      cx.renderer.fill_rect(bottom, Color::hex(b), 0.0);
    }
    if let Some(img) = &alpha_img {
      cx.renderer.draw_image(img, alpha, ImageFit::Fill);
    }
    for part in [square, hue, alpha] {
      cx.renderer.stroke_rect(part, edge, 0.0);
    }
    let ring = Offset::new(square.x + s * square.width, square.y + (1.0 - v) * square.height);
    cx.renderer.stroke_circle(ring, 5.0, Border::new(Color::WHITE, 2.0));
    cx.renderer.stroke_circle(ring, 6.5, Border::new(Color::BLACK.with_opacity(0.5), 1.0));
    for (bar, t) in [(hue, h / 360.0), (alpha, color.a as f32 / 255.0)] {
      let x = bar.x + t * bar.width;
      let thumb = Rect::new(x - 2.0, bar.y - 2.0, 4.0, BAR + 4.0);
      cx.renderer.fill_rect(thumb, Color::WHITE, 1.0);
      cx.renderer.stroke_rect(thumb, Border::new(Color::BLACK.with_opacity(0.6), 1.0), 1.0);
    }
    let hex = format!("#{:02X}{:02X}{:02X}{:02X}", color.r, color.g, color.b, color.a);
    let text = TextPaint {
      color: cx.theme().color_scheme.on_surface_variant,
      size: 12.0,
      ..TextPaint::default()
    };
    cx.renderer.draw_text(Offset::new(r.x, alpha.bottom() + GAP), &hex, &text);

    let id = *state.borrow_mut().region.get_or_insert_with(crate::pointer::alloc_region_id);
    let value = self.value.clone();
    cx.register_region(
      id,
      r,
      None,
      Rc::new(move |ev: &PointerEvent, rect: Rect| {
        let mut st = state.borrow_mut();
        let pos = match *ev {
          PointerEvent::Down { pos, button: crate::PointerButton::Primary } => {
            st.drag = parts(rect).into_iter().find(|(_, r)| r.contains(pos)).map(|(p, _)| p);
            pos
          }
          PointerEvent::Move(pos) if st.drag.is_some() => pos,
          PointerEvent::Up { .. } => return st.drag.take().is_some(),
          _ => return false,
        };
        let Some(part) = st.drag else { return false };
        let at = parts(rect).into_iter().find(|(p, _)| *p == part).map(|(_, r)| r).unwrap();
        let tx = ((pos.x - at.x) / at.width).clamp(0.0, 1.0);
        let ty = ((pos.y - at.y) / at.height).clamp(0.0, 1.0);
        let old = value.peek();
        let [mut h, mut s, mut v] = st.hsv_of(old);
        let mut a = old.a;
        match part {
          Part::Square => (s, v) = (tx, 1.0 - ty),
          Part::Hue => h = (tx * 360.0).min(359.9),
          Part::Alpha => a = (tx * 255.0).round() as u8,
        }
        let c = Color { a, ..hsv_to_rgb(h, s, v) };
        st.hsv = Some((c, [h, s, v]));
        drop(st);
        value.set(c);
        true
      }),
    );
  }
}

/// A color swatch that opens a [`ColorPicker`] for `value` below it when pressed.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct ColorWell {
  pub value: Signal<Color>,
}

#[derive(Default)]
struct WellState {
  open: Option<Signal<bool>>,
}

impl Element for ColorWell {
  fn scope(&self, cx: &crate::NodeCx) -> Option<Context> {
    let st = cx.state::<WellState>();
    let open = st.borrow_mut().open.get_or_insert_with(|| Signal::new(false)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(open));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(WellBody { value: self.value.clone() }))
  }
}

/// Reads the open flag `ColorWell::scope` provides.
struct WellBody {
  value: Signal<Color>,
}

impl Element for WellBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let open = (*context.read::<Signal<bool>>()).clone();
    let (toggle, close) = (open.clone(), open.clone());
    let swatch = pressable(
      Widget::from(Swatch { value: self.value.clone() }),
      Some(Callback::from(move || toggle.set(!toggle.peek()))),
    );
    Some(ui!(MenuAnchor {
      open: open.get(),
      on_dismiss: move || close.set(false),
      child: swatch,
      menu_children: vec![ui!(crate::Container {
        padding: Padding::all(8.0),
        child: ColorPicker { value: self.value.clone() },
      })],
    }))
  }
}

struct Swatch {
  value: Signal<Color>,
}

impl Element for Swatch {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(36.0, 20.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let r = cx.rect();
    let c = self.value.get();
    let half = Rect::new(r.x + r.width / 2.0, r.y, r.width / 2.0, r.height);
    cx.renderer.fill_rect(r, Color { a: 255, ..c }, 3.0);
    if c.a < 255 {
      cx.renderer.fill_rect(half, Color::WHITE, 0.0);
      cx.renderer.fill_rect(half, c, 0.0);
    }
    let edge = Border::new(cx.theme().color_scheme.outline, 1.0);
    cx.renderer.stroke_rect(r, edge, 3.0);
  }
}

/// `h` in degrees, `s` and `v` in 0..=1, to an opaque color.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Color {
  let c = v * s;
  let hp = (h.rem_euclid(360.0)) / 60.0;
  let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
  let (r, g, b) = match hp as u32 {
    0 => (c, x, 0.0),
    1 => (x, c, 0.0),
    2 => (0.0, c, x),
    3 => (0.0, x, c),
    4 => (x, 0.0, c),
    _ => (c, 0.0, x),
  };
  let m = v - c;
  let to = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
  Color::rgb(to(r), to(g), to(b))
}

/// A color's `[hue_deg, saturation, value]` (alpha ignored).
pub fn rgb_to_hsv(c: Color) -> [f32; 3] {
  let (r, g, b) = (c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0);
  let max = r.max(g).max(b);
  let d = max - r.min(g).min(b);
  let h = if d == 0.0 {
    0.0
  } else if max == r {
    60.0 * ((g - b) / d).rem_euclid(6.0)
  } else if max == g {
    60.0 * ((b - r) / d + 2.0)
  } else {
    60.0 * ((r - g) / d + 4.0)
  };
  [h, if max == 0.0 { 0.0 } else { d / max }, max]
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn hsv_round_trips_primary_and_mixed_colors() {
    for c in [Color::RED, Color::GREEN, Color::BLUE, Color::hex(0x336699), Color::hex(0xFFEB3B)] {
      let [h, s, v] = rgb_to_hsv(c);
      assert_eq!(hsv_to_rgb(h, s, v), c);
    }
    assert_eq!(rgb_to_hsv(Color::hex(0x00FFFF)), [180.0, 1.0, 1.0]);
  }
}

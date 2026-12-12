//! Splits (docs/docking.md §7.3): resolving [`ChildSize`]s to pixels, splitter drags and
//! resets, and the split widget with its splitters.

use std::rc::Rc;

use crate::{
  AccessibilityRole, Axis, Constraints, CursorIcon, Element, EventKey, KeyHandler, LayoutCx,
  NodeCx, Offset, PaintCx, PointerEvent, Rect, Renderer, Semantics, Size, Widget, focusable, keys,
  ui,
};

use crate::dock::area::{AreaCx, Press};
use crate::dock::drop::child_rects;
use crate::dock::tree::{ChildSize, NodeId};

/// Layout px between two children of a split (the splitter's visible line).
pub const SPLITTER: f32 = 1.0;

/// Pixel size of each child of a split `total` px long. `Pixels` children keep their size
/// (at least their minimum) and `Fraction` children share the rest, never below their
/// minimum. When the space is too small, fraction children shrink to their minimum first,
/// then pixel children from the last one backwards; what still doesn't fit overflows.
pub fn resolve_sizes(sizes: &[ChildSize], mins: &[f32], total: f32) -> Vec<f32> {
  let min = |i: usize| mins.get(i).copied().unwrap_or(0.0);
  let mut out: Vec<f32> = sizes
    .iter()
    .enumerate()
    .map(|(i, s)| match s {
      ChildSize::Pixels(p) => p.max(min(i)),
      ChildSize::Fraction(_) => min(i),
    })
    .collect();
  let fractions: Vec<(usize, f32)> = sizes
    .iter()
    .enumerate()
    .filter_map(|(i, s)| if let ChildSize::Fraction(f) = s { Some((i, *f)) } else { None })
    .collect();
  let pixels: f32 =
    sizes.iter().zip(&out).filter(|(s, _)| matches!(s, ChildSize::Pixels(_))).map(|(_, p)| p).sum();
  let free = (total - pixels).max(0.0);
  let fraction_mins: f32 = fractions.iter().map(|&(i, _)| min(i)).sum();
  if free < fraction_mins {
    // Fractions are at their minimum; pixel children give up the rest, last first.
    let mut deficit = pixels + fraction_mins - total;
    for i in (0..sizes.len()).rev() {
      if deficit <= 0.0 {
        break;
      }
      if matches!(sizes[i], ChildSize::Pixels(_)) {
        let take = (out[i] - min(i)).max(0.0).min(deficit);
        out[i] -= take;
        deficit -= take;
      }
    }
    return out;
  }
  // Share `free` by fraction; a child whose share is below its minimum takes the
  // minimum and leaves the others the rest.
  let mut rest = fractions;
  let mut space = free;
  loop {
    let sum: f32 = rest.iter().map(|&(_, f)| f).sum::<f32>().max(f32::EPSILON);
    let before = rest.len();
    rest.retain(|&(i, f)| {
      if space * f / sum < min(i) {
        space -= min(i);
        false
      } else {
        true
      }
    });
    if rest.len() == before {
      for &(i, f) in &rest {
        out[i] = space * f / sum;
      }
      return out;
    }
  }
}

/// New sizes after dragging the splitter between child `i` and `i + 1` by `delta` px.
/// `px` are the children's current pixel sizes. Only those two children change size,
/// each kept at or above its minimum; a pixel child gets a new pixel size, and fractions
/// are recomputed so every other child keeps its pixel size.
pub fn drag_sizes(
  sizes: &[ChildSize],
  px: &[f32],
  mins: &[f32],
  i: usize,
  delta: f32,
) -> Vec<ChildSize> {
  let min = |k: usize| mins.get(k).copied().unwrap_or(0.0);
  let (a, b) = (px[i], px[i + 1]);
  let hi = (a + b - min(i + 1)).max(min(i));
  let new_a = (a + delta).clamp(min(i), hi);
  let mut px = px.to_vec();
  px[i] = new_a;
  px[i + 1] = a + b - new_a;
  let free: f32 = sizes
    .iter()
    .zip(&px)
    .filter(|(s, _)| matches!(s, ChildSize::Fraction(_)))
    .map(|(_, p)| p)
    .sum();
  sizes
    .iter()
    .enumerate()
    .map(|(k, s)| match s {
      ChildSize::Pixels(_) if k == i || k == i + 1 => ChildSize::Pixels(px[k]),
      ChildSize::Fraction(_) if free > 0.0 => ChildSize::Fraction(px[k] / free),
      other => *other,
    })
    .collect()
}

/// Sizes after double-clicking the splitter between child `i` and `i + 1`: two fraction
/// children get equal shares, and a pixel child goes back to `defaults[k]` (its size in
/// the default preset) when there is one.
pub fn reset_sizes(
  sizes: &[ChildSize],
  defaults: &[Option<ChildSize>],
  i: usize,
) -> Vec<ChildSize> {
  let mut out = sizes.to_vec();
  if let (ChildSize::Fraction(a), ChildSize::Fraction(b)) = (sizes[i], sizes[i + 1]) {
    out[i] = ChildSize::Fraction((a + b) / 2.0);
    out[i + 1] = ChildSize::Fraction((a + b) / 2.0);
    return out;
  }
  for k in [i, i + 1] {
    if let (ChildSize::Pixels(_), Some(Some(ChildSize::Pixels(p)))) = (sizes[k], defaults.get(k)) {
      out[k] = ChildSize::Pixels(*p);
    }
  }
  out
}

// ---------------------------------------------------------------------------
// DockSplit and its splitters
// ---------------------------------------------------------------------------

/// Hit area of a splitter across its line.
const SPLITTER_HIT: f32 = 4.0;
/// How far the arrow keys move a focused splitter.
const KEY_STEP: f32 = 10.0;

/// A split node: its children at their sizes along `axis`, with a splitter between each
/// two. While a splitter is dragged only this node is laid out again; the sizes are
/// stored in the layout when it is released.
pub(crate) struct DockSplit {
  pub cx: AreaCx,
  pub id: NodeId,
  pub axis: Axis,
  pub sizes: Vec<ChildSize>,
  /// Minimum size of each child along the axis.
  pub mins: Vec<f32>,
  /// Each child's size in the default preset, for double-click resets.
  pub defaults: Vec<Option<ChildSize>>,
  pub children: Vec<Widget>,
}

impl Element for DockSplit {
  fn attach(&self, cx: &NodeCx) {
    self.cx.shared.relayout.borrow_mut().insert(self.id, cx.relayout());
  }

  fn children(&self) -> Vec<Widget> {
    let mut out = self.children.clone();
    let px = self.cx.shared.px.borrow().get(&self.id).cloned().unwrap_or_default();
    for index in 0..self.children.len().saturating_sub(1) {
      let splitter = Splitter {
        cx: self.cx.clone(),
        split: self.id,
        axis: self.axis,
        index,
        sizes: self.sizes.clone(),
        mins: self.mins.clone(),
        defaults: self.defaults.clone(),
      };
      let share = match (px.get(index), px.get(index + 1)) {
        (Some(a), Some(b)) if a + b > 0.0 => format!("{:.0}%", a / (a + b) * 100.0),
        _ => "50%".to_string(),
      };
      let band = ui!(Semantics {
        role: AccessibilityRole::Separator,
        label: "Resize panels",
        value: share,
        child: Widget::from(splitter.clone()),
      });
      out.push(focusable(splitter, band).with_key(("splitter", index)));
    }
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.constrain(constraints.biggest());
    let n = self.children.len();
    let live = self.cx.shared.live_sizes.borrow().get(&self.id).cloned();
    let sizes = live.unwrap_or_else(|| self.sizes.clone());
    let rects =
      child_rects(self.axis, Rect::new(0.0, 0.0, size.width, size.height), &sizes, &self.mins);
    for (i, r) in rects.iter().enumerate() {
      cx.layout_child(i, Constraints::tight(r.size()));
      cx.place_child(i, r.origin());
    }
    for (i, before) in rects.iter().enumerate().take(n.saturating_sub(1)) {
      let r = match self.axis {
        Axis::Horizontal => Rect::new(
          before.right() + (SPLITTER - SPLITTER_HIT) / 2.0,
          0.0,
          SPLITTER_HIT,
          size.height,
        ),
        Axis::Vertical => Rect::new(
          0.0,
          before.bottom() + (SPLITTER - SPLITTER_HIT) / 2.0,
          size.width,
          SPLITTER_HIT,
        ),
      };
      cx.layout_child(n + i, Constraints::tight(r.size()));
      cx.place_child(n + i, r.origin());
    }
    let main = |r: &Rect| if self.axis == Axis::Horizontal { r.width } else { r.height };
    self.cx.shared.px.borrow_mut().insert(self.id, rects.iter().map(main).collect());
    size
  }

  fn is_relayout_boundary(&self, c: Constraints) -> bool {
    c.min_width == c.max_width && c.min_height == c.max_height
  }
}

/// The splitter after child `index` of `split`: drag it, double-click it to reset its two
/// neighbours, or focus it and use the arrow keys.
#[derive(Clone)]
struct Splitter {
  cx: AreaCx,
  split: NodeId,
  axis: Axis,
  index: usize,
  sizes: Vec<ChildSize>,
  mins: Vec<f32>,
  defaults: Vec<Option<ChildSize>>,
}

impl Splitter {
  fn current(&self) -> Vec<ChildSize> {
    self
      .cx
      .shared
      .live_sizes
      .borrow()
      .get(&self.split)
      .cloned()
      .unwrap_or_else(|| self.sizes.clone())
  }

  fn px(&self) -> Vec<f32> {
    self.cx.shared.px.borrow().get(&self.split).cloned().unwrap_or_default()
  }

  fn relayout(&self) {
    if let Some(r) = self.cx.shared.relayout.borrow().get(&self.split) {
      r.mark();
    }
  }

  fn main(&self, p: Offset) -> f32 {
    if self.axis == Axis::Horizontal { p.x } else { p.y }
  }

  fn is_pressed(&self) -> bool {
    matches!(&*self.cx.shared.press.borrow(),
      Some(Press::Splitter { split, index, .. }) if *split == self.split && *index == self.index)
  }

  fn on_pointer(&self, ev: &PointerEvent) -> bool {
    let shared = &self.cx.shared;
    if let Some(pos) = ev.is_primary_down() {
      if shared.double_click(format!("splitter {} {}", self.split.0, self.index)) {
        let sizes = reset_sizes(&self.current(), &self.defaults, self.index);
        self.cx.controller.set_sizes(self.split, sizes);
        return true;
      }
      let (sizes, px) = (self.current(), self.px());
      let start = self.main(pos);
      *shared.press.borrow_mut() =
        Some(Press::Splitter { split: self.split, index: self.index, start, sizes, px });
      return true;
    }
    if let Some(pos) = ev.is_move() {
      let press = shared.press.borrow().clone();
      let Some(Press::Splitter { split, index, start, sizes, px }) = press else { return false };
      if split != self.split || index != self.index || px.len() != sizes.len() {
        return false;
      }
      let live = drag_sizes(&sizes, &px, &self.mins, index, self.main(pos) - start);
      shared.live_sizes.borrow_mut().insert(split, live);
      self.relayout();
      return true;
    }
    let up = ev.is_primary_up().is_some();
    if (up || matches!(ev, PointerEvent::TouchCancel { .. })) && self.is_pressed() {
      shared.press.borrow_mut().take();
      let live = shared.live_sizes.borrow_mut().remove(&self.split);
      if let (Some(live), true) = (live, up) {
        self.cx.controller.set_sizes(self.split, live);
      }
      self.relayout();
      return true;
    }
    false
  }
}

impl KeyHandler for Splitter {
  fn on_key(&self, e: &EventKey) -> bool {
    let delta = match (self.axis, e.key) {
      (Axis::Horizontal, keys::LEFT) | (Axis::Vertical, keys::UP) => -KEY_STEP,
      (Axis::Horizontal, keys::RIGHT) | (Axis::Vertical, keys::DOWN) => KEY_STEP,
      _ => return false,
    };
    let (current, px) = (self.current(), self.px());
    if px.len() == current.len() {
      self
        .cx
        .controller
        .set_sizes(self.split, drag_sizes(&current, &px, &self.mins, self.index, delta));
    }
    true
  }
}

impl Element for Splitter {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(constraints.biggest())
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let active = cx.is_focused() || self.is_pressed();
    let color = if active { self.cx.theme.accent } else { self.cx.theme.splitter };
    let width = if active { 2.0 } else { SPLITTER };
    let line = match self.axis {
      Axis::Horizontal => Rect::new(rect.center().x - width / 2.0, rect.y, width, rect.height),
      Axis::Vertical => Rect::new(rect.x, rect.center().y - width / 2.0, rect.width, width),
    };
    cx.renderer.fill_rect(line, color, 0.0);
    let cursor = match self.axis {
      Axis::Horizontal => CursorIcon::ResizeEw,
      Axis::Vertical => CursorIcon::ResizeNs,
    };
    let this = self.clone();
    cx.listen_pointer(
      0,
      rect,
      Some(cursor),
      Rc::new(move |ev: &PointerEvent, _| this.on_pointer(ev)),
    );
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use ChildSize::{Fraction as Fr, Pixels as Px};

  #[test]
  fn pixels_keep_their_size_and_fractions_share_the_rest() {
    let sizes = [Px(240.0), Fr(1.0), Px(300.0)];
    assert_eq!(resolve_sizes(&sizes, &[0.0; 3], 1000.0), [240.0, 460.0, 300.0]);
    assert_eq!(resolve_sizes(&sizes, &[0.0; 3], 1200.0), [240.0, 660.0, 300.0]);
    let sizes = [Fr(0.25), Fr(0.75)];
    assert_eq!(resolve_sizes(&sizes, &[0.0; 2], 400.0), [100.0, 300.0]);
  }

  #[test]
  fn a_fraction_below_its_minimum_takes_the_minimum() {
    let sizes = [Fr(0.1), Fr(0.9)];
    assert_eq!(resolve_sizes(&sizes, &[50.0, 0.0], 200.0), [50.0, 150.0]);
    // Stored pixel sizes below the minimum are raised.
    assert_eq!(resolve_sizes(&[Px(10.0), Fr(1.0)], &[40.0, 0.0], 100.0), [40.0, 60.0]);
  }

  #[test]
  fn shrinking_takes_fractions_to_their_minimum_then_pixels_from_the_last() {
    let sizes = [Px(240.0), Fr(1.0), Px(300.0)];
    let mins = [100.0, 200.0, 100.0];
    // 740 px wanted at the minimum fraction: the last pixel child gives 200 px first.
    assert_eq!(resolve_sizes(&sizes, &mins, 540.0), [240.0, 200.0, 100.0]);
    assert_eq!(resolve_sizes(&sizes, &mins, 500.0), [200.0, 200.0, 100.0]);
    // Below every minimum: everything at its minimum, the rest overflows (clipped).
    assert_eq!(resolve_sizes(&sizes, &mins, 300.0), [100.0, 200.0, 100.0]);
    // The stored sizes are untouched, so growing back restores the layout.
    assert_eq!(resolve_sizes(&sizes, &mins, 1000.0), [240.0, 460.0, 300.0]);
  }

  #[test]
  fn dragging_changes_only_the_two_neighbours() {
    let sizes = [Px(240.0), Fr(0.5), Fr(0.5), Px(300.0)];
    let px = resolve_sizes(&sizes, &[0.0; 4], 1140.0);
    assert_eq!(px, [240.0, 300.0, 300.0, 300.0]);
    let after = drag_sizes(&sizes, &px, &[0.0; 4], 1, 60.0);
    assert_eq!(resolve_sizes(&after, &[0.0; 4], 1140.0), [240.0, 360.0, 240.0, 300.0]);
    // A pixel child next to a fraction: the pixel size changes, the other fraction keeps px.
    let after = drag_sizes(&sizes, &px, &[0.0; 4], 0, 60.0);
    assert_eq!(after[0], Px(300.0));
    assert_eq!(resolve_sizes(&after, &[0.0; 4], 1140.0), [300.0, 240.0, 300.0, 300.0]);
    // Clamped by the minimums on both sides.
    let after = drag_sizes(&sizes, &px, &[0.0, 100.0, 250.0, 0.0], 1, -500.0);
    assert_eq!(resolve_sizes(&after, &[0.0; 4], 1140.0)[1], 100.0);
    let after = drag_sizes(&sizes, &px, &[0.0, 100.0, 250.0, 0.0], 1, 500.0);
    assert_eq!(resolve_sizes(&after, &[0.0; 4], 1140.0)[2], 250.0);
  }

  #[test]
  fn reset_equalizes_fractions_and_restores_pixel_defaults() {
    assert_eq!(reset_sizes(&[Fr(0.2), Fr(0.8)], &[], 0), [Fr(0.5), Fr(0.5)]);
    let defaults = [Some(Px(240.0)), Some(Fr(1.0))];
    assert_eq!(reset_sizes(&[Px(400.0), Fr(1.0)], &defaults, 0), [Px(240.0), Fr(1.0)]);
    assert_eq!(reset_sizes(&[Px(400.0), Fr(1.0)], &[], 0), [Px(400.0), Fr(1.0)]);
  }
}

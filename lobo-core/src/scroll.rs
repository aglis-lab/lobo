//! Shared scroll controller, touch drag + momentum fling + overscroll bounce physics,
//! [`SingleChildScrollView`], and [`Scrollbar`].

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use web_time::Instant;

use crate::anchor_scroll::{AnchorConfig, AnchorState, WindowSpec};
use crate::anim::Curve;
use crate::pointer::{PointerId, TOUCH_SLOP};
use crate::render::Offset;
pub use crate::scroll_widgets::{Scrollbar, SingleChildScrollView};
use crate::signal::wake;
use crate::{Axis, PointerEvent, Signal};

const VELOCITY_WINDOW_SECS: f32 = 0.12;
const MIN_FLING_VELOCITY: f32 = 40.0;
const STOP_FLING_VELOCITY: f32 = 8.0;
const FLING_DECEL: f32 = 4.5;
const BOUNCE_STIFFNESS: f32 = 14.0;
const OVERSCROLL_RESISTANCE: f32 = 0.35;
const MAX_OVERSCROLL: f32 = 96.0;

/// Where a target item should sit inside the viewport after [`ScrollController::jump_to_index`]
/// or [`ScrollController::animate_to_index`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ScrollAlignment {
  /// Align the item's leading edge with the viewport's leading edge.
  #[default]
  Start,
  /// Center the item in the viewport.
  Center,
  /// Align the item's trailing edge with the viewport's trailing edge.
  End,
  /// Minimal scroll needed to bring the item fully into view (no-op if already fully visible).
  Nearest,
  /// Fractional viewport anchor in `0.0..=1.0` (`0.0` = Start, `0.5` = Center, `1.0` = End).
  Fraction(f32),
}

#[derive(Clone, Debug, Default)]
enum ItemLayout {
  #[default]
  None,
  Variable(Vec<(f32, f32)>),
}

impl ItemLayout {
  fn item_span(&self, index: usize) -> Option<(f32, f32)> {
    match self {
      ItemLayout::None => None,
      ItemLayout::Variable(items) => items.get(index).copied(),
    }
  }
}

#[derive(Clone, Copy)]
struct PendingIndexTarget {
  index: usize,
  alignment: ScrollAlignment,
  animate: Option<(f32, Curve)>,
}

#[derive(Clone, Copy)]
struct ScrollAnim {
  from: f32,
  to: f32,
  start: Instant,
  duration_ms: f32,
  curve: Curve,
}

struct ScrollInner {
  offset: Signal<f32>,
  max_offset: f32,
  viewport_extent: f32,
  content_extent: f32,
  has_metrics: bool,
  items: ItemLayout,
  anchor: Option<AnchorState>,
  pending_index: Option<PendingIndexTarget>,
  anim: Option<ScrollAnim>,
  /// Active finger tracking for touch scrolling.
  active_touch: Option<(PointerId, Offset, bool)>,
  /// Rolling samples `(time, axis_pos)` for release velocity estimation.
  samples: VecDeque<(Instant, f32)>,
  /// Active momentum fling velocity (logical px / sec along scroll axis).
  velocity: f32,
  /// Timestamp of last physics tick.
  last_tick: Option<Instant>,
}

impl Default for ScrollInner {
  fn default() -> Self {
    ScrollInner {
      offset: Signal::new(0.0),
      max_offset: 0.0,
      viewport_extent: 0.0,
      content_extent: 0.0,
      has_metrics: false,
      items: ItemLayout::None,
      anchor: None,
      pending_index: None,
      anim: None,
      active_touch: None,
      samples: VecDeque::with_capacity(8),
      velocity: 0.0,
      last_tick: None,
    }
  }
}

thread_local! {
  static ACTIVE_SCROLLERS: RefCell<Vec<Weak<RefCell<ScrollInner>>>> = const { RefCell::new(Vec::new()) };
}

fn register_active_scroller(inner: &Rc<RefCell<ScrollInner>>) {
  ACTIVE_SCROLLERS.with(|list| {
    let mut list = list.borrow_mut();
    let ptr = Rc::as_ptr(inner);
    if !list.iter().any(|w| w.as_ptr() == ptr) {
      list.push(Rc::downgrade(inner));
    }
  });
}

/// Advances all active scroll animations, momentum flings, and overscroll bounces.
/// Called once per frame from [`crate::Node::update`].
pub(crate) fn tick_scroll_animations() {
  let scrollers: Vec<Rc<RefCell<ScrollInner>>> =
    ACTIVE_SCROLLERS.with(|list| list.borrow_mut().drain(..).filter_map(|w| w.upgrade()).collect());
  let mut keep = Vec::new();
  for inner in scrollers {
    let ctrl = ScrollController { inner };
    if ctrl.tick_physics() {
      keep.push(Rc::downgrade(&ctrl.inner));
    }
  }
  if !keep.is_empty() {
    ACTIVE_SCROLLERS.with(|list| {
      let mut list = list.borrow_mut();
      for w in keep {
        if !list.iter().any(|existing| existing.as_ptr() == w.as_ptr()) {
          list.push(w);
        }
      }
    });
  }
}

fn resolve_aligned_offset(
  item_start: f32,
  item_extent: f32,
  viewport: f32,
  current: f32,
  max_offset: f32,
  alignment: ScrollAlignment,
) -> f32 {
  let raw = match alignment {
    ScrollAlignment::Start => item_start,
    ScrollAlignment::Center => item_start - (viewport - item_extent) * 0.5,
    ScrollAlignment::End => item_start + item_extent - viewport,
    ScrollAlignment::Fraction(f) => item_start - (viewport - item_extent) * f.clamp(0.0, 1.0),
    ScrollAlignment::Nearest => {
      let item_end = item_start + item_extent;
      if item_extent >= viewport {
        if item_start <= current && item_end >= current + viewport { current } else { item_start }
      } else if item_start >= current && item_end <= current + viewport {
        current
      } else if item_start < current {
        item_start
      } else {
        item_end - viewport
      }
    }
  };
  raw.clamp(0.0, max_offset.max(0.0))
}

/// Controls and observes a scrollable widget (`ListView`, `ListViewBuilder`,
/// `SingleChildScrollView`, `GridView`, `Scrollbar`).
#[derive(Clone)]
pub struct ScrollController {
  inner: Rc<RefCell<ScrollInner>>,
}

impl Default for ScrollController {
  fn default() -> Self {
    Self::new()
  }
}

impl ScrollController {
  pub fn new() -> Self {
    ScrollController { inner: Rc::new(RefCell::new(ScrollInner::default())) }
  }

  /// Current scroll offset (subscribes the calling reactive widget).
  pub fn offset(&self) -> f32 {
    self.inner.borrow().offset.get()
  }

  /// Current scroll offset without subscribing.
  pub fn peek_offset(&self) -> f32 {
    self.inner.borrow().offset.peek()
  }

  /// Maximum valid scroll offset (`(content - viewport).max(0.0)`).
  pub fn max_scroll_extent(&self) -> f32 {
    self.inner.borrow().max_offset
  }

  /// Last laid-out viewport extent along the scroll axis.
  pub fn viewport_extent(&self) -> f32 {
    self.inner.borrow().viewport_extent
  }

  /// Last laid-out content extent along the scroll axis.
  pub fn content_extent(&self) -> f32 {
    self.inner.borrow().content_extent
  }

  /// Current anchored (first visible) item index for virtualized lists/grids, or `0`.
  pub fn anchor_index(&self) -> usize {
    self.inner.borrow().anchor.as_ref().map_or(0, |a| a.anchor_row * a.cfg.cols())
  }

  /// Immediately jumps to `offset`, stopping any active animation or momentum fling.
  pub fn jump_to(&self, offset: f32) {
    let mut st = self.inner.borrow_mut();
    st.velocity = 0.0;
    st.last_tick = None;
    st.anim = None;
    st.pending_index = None;
    if let Some(anchor) = &mut st.anchor {
      anchor.jump_to_pixel(offset);
      let derived = anchor.derived_offset();
      st.offset.set(derived);
      return;
    }
    let clamped = if st.has_metrics { offset.clamp(0.0, st.max_offset) } else { offset.max(0.0) };
    st.offset.set(clamped);
  }

  /// Smoothly animates the scroll offset to `offset` over `duration_ms` using `curve`.
  ///
  /// When `duration_ms <= 0.0` or animations are disabled (`anim::set_enabled(false)`),
  /// jumps immediately. Any user wheel or touch scroll cancels the animation.
  pub fn animate_to(&self, offset: f32, duration_ms: f32, curve: Curve) {
    let should_register = {
      let mut guard = self.inner.borrow_mut();
      let st = &mut *guard;
      st.velocity = 0.0;
      st.last_tick = None;
      st.pending_index = None;
      if let Some(anchor) = &mut st.anchor {
        st.anim = None;
        let started = anchor.animate_to_pixel(offset, duration_ms, curve);
        let derived = anchor.derived_offset();
        st.offset.set(derived);
        if started {
          crate::anim::request_frame();
          wake();
        }
        started
      } else {
        let target =
          if st.has_metrics { offset.clamp(0.0, st.max_offset) } else { offset.max(0.0) };
        let from = st.offset.peek();
        if duration_ms <= 0.0 || !crate::anim::is_enabled() || (target - from).abs() < 0.25 {
          st.anim = None;
          st.offset.set(target);
          false
        } else {
          st.anim =
            Some(ScrollAnim { from, to: target, start: Instant::now(), duration_ms, curve });
          crate::anim::request_frame();
          wake();
          true
        }
      }
    };
    if should_register {
      register_active_scroller(&self.inner);
    }
  }

  /// Computes the target pixel offset for item `index` with `alignment`, if layout metrics are
  /// known and `index` is in bounds.
  pub fn item_offset(&self, index: usize, alignment: ScrollAlignment) -> Option<f32> {
    let st = self.inner.borrow();
    if let Some(anchor) = &st.anchor {
      if !anchor.has_viewport {
        return None;
      }
      return anchor.estimate_item_offset(index, alignment);
    }
    if !st.has_metrics {
      return None;
    }
    let (start, extent) = st.items.item_span(index)?;
    Some(resolve_aligned_offset(
      start,
      extent,
      st.viewport_extent,
      st.offset.peek(),
      st.max_offset,
      alignment,
    ))
  }

  /// Immediately scrolls to bring item `index` into view with `alignment`.
  ///
  /// On [`crate::ListViewBuilder`] and [`crate::GridView`], anchors directly to `index` and
  /// mounts only the visible window around it — supporting variable item heights without measuring
  /// or rendering skipped items. If called before first mount/layout, the target is queued and
  /// applied automatically. Returns `false` if item count is known and `index` is out of bounds.
  pub fn jump_to_index(&self, index: usize, alignment: ScrollAlignment) -> bool {
    let target = {
      let mut guard = self.inner.borrow_mut();
      let st = &mut *guard;
      if let Some(anchor) = &mut st.anchor {
        st.velocity = 0.0;
        st.last_tick = None;
        st.anim = None;
        st.pending_index = None;
        let ok = anchor.jump_to_index(index, alignment);
        if ok {
          let derived = anchor.derived_offset();
          st.offset.set(derived);
        }
        return ok;
      }
      if !st.has_metrics || matches!(st.items, ItemLayout::None) {
        st.velocity = 0.0;
        st.last_tick = None;
        st.anim = None;
        st.pending_index = Some(PendingIndexTarget { index, alignment, animate: None });
        wake();
        return true;
      }
      let Some((start, extent)) = st.items.item_span(index) else {
        return false;
      };
      resolve_aligned_offset(
        start,
        extent,
        st.viewport_extent,
        st.offset.peek(),
        st.max_offset,
        alignment,
      )
    };
    self.jump_to(target);
    true
  }

  /// Smoothly animates to bring item `index` into view with `alignment` over `duration_ms`.
  ///
  /// On [`crate::ListViewBuilder`] and [`crate::GridView`], smoothly scrolls in-view targets and
  /// cross-slides directly to distant targets without building or rendering intermediate items.
  /// Returns `false` if item count is known and `index` is out of bounds.
  pub fn animate_to_index(
    &self,
    index: usize,
    alignment: ScrollAlignment,
    duration_ms: f32,
    curve: Curve,
  ) -> bool {
    enum Outcome {
      Done(bool, bool),
      Pixel(f32),
    }
    let outcome = {
      let mut guard = self.inner.borrow_mut();
      let st = &mut *guard;
      if let Some(anchor) = &mut st.anchor {
        st.velocity = 0.0;
        st.last_tick = None;
        st.anim = None;
        st.pending_index = None;
        let (ok, started) = anchor.animate_to_index(index, alignment, duration_ms, curve);
        if ok {
          let derived = anchor.derived_offset();
          st.offset.set(derived);
          if started {
            crate::anim::request_frame();
            wake();
          }
        }
        Outcome::Done(ok, started)
      } else if !st.has_metrics || matches!(st.items, ItemLayout::None) {
        st.velocity = 0.0;
        st.last_tick = None;
        st.anim = None;
        st.pending_index =
          Some(PendingIndexTarget { index, alignment, animate: Some((duration_ms, curve)) });
        wake();
        Outcome::Done(true, false)
      } else {
        match st.items.item_span(index) {
          Some((start, extent)) => Outcome::Pixel(resolve_aligned_offset(
            start,
            extent,
            st.viewport_extent,
            st.offset.peek(),
            st.max_offset,
            alignment,
          )),
          None => Outcome::Done(false, false),
        }
      }
    };
    match outcome {
      Outcome::Done(ok, started) => {
        if started {
          register_active_scroller(&self.inner);
        }
        ok
      }
      Outcome::Pixel(target) => {
        self.animate_to(target, duration_ms, curve);
        true
      }
    }
  }

  /// Returns `true` if a programmatic animation, momentum fling, or overscroll bounce is active.
  pub fn is_animating(&self) -> bool {
    let st = self.inner.borrow();
    if let Some(anchor) = &st.anchor {
      return anchor.has_programmatic_anim()
        || st.velocity.abs() >= STOP_FLING_VELOCITY
        || anchor.overscroll.abs() > 0.5;
    }
    let cur = st.offset.peek();
    st.anim.is_some()
      || st.velocity.abs() >= STOP_FLING_VELOCITY
      || cur < -0.5
      || cur > st.max_offset + 0.5
  }

  /// Syncs a virtualized list/grid's configuration into the index-anchored engine and subscribes
  /// the caller exclusively to [`WindowSpec`] (avoiding rebuilds on sub-item scroll changes).
  pub(crate) fn sync_anchor(
    &self,
    cfg: AnchorConfig,
    controlled_offset: Option<f32>,
  ) -> WindowSpec {
    let (spec, should_register) = {
      let mut guard = self.inner.borrow_mut();
      let st = &mut *guard;
      let anchor = match &mut st.anchor {
        Some(a) => {
          a.configure(cfg);
          a
        }
        slot @ None => slot.insert(AnchorState::new(cfg)),
      };
      let mut started_anim = false;
      if let Some(px) = controlled_offset {
        if (anchor.derived_offset() - px).abs() > 0.01 {
          anchor.jump_to_pixel(px);
        }
      } else if let Some(pending) = st.pending_index.take() {
        match pending.animate {
          None => {
            let _ = anchor.jump_to_index(pending.index, pending.alignment);
          }
          Some((dur, curve)) => {
            let (_, started) =
              anchor.animate_to_index(pending.index, pending.alignment, dur, curve);
            started_anim = started;
          }
        }
      }
      let content = anchor.estimated_content_extent();
      let max_off = anchor.max_scroll_extent();
      let derived = anchor.derived_offset();
      let spec = anchor.window_signal.get();
      st.content_extent = content;
      st.max_offset = max_off;
      if (st.offset.peek() - derived).abs() > 0.01 {
        st.offset.set(derived);
      }
      (spec, started_anim)
    };
    if should_register {
      crate::anim::request_frame();
      register_active_scroller(&self.inner);
    }
    spec
  }

  /// Lays out a virtual slice's rows against their real measured heights and subscribes the
  /// slice's layout pass to anchor/animation revisions.
  pub(crate) fn layout_anchor_slice(
    &self,
    first_row: usize,
    measured_heights: &[f32],
    viewport_h: f32,
    is_outgoing: bool,
  ) -> Vec<f32> {
    let mut st = self.inner.borrow_mut();
    let dragging = st.active_touch.is_some_and(|(_, _, active)| active);
    let flinging = st.velocity.abs() >= STOP_FLING_VELOCITY;
    let Some(anchor) = &mut st.anchor else {
      return vec![0.0; measured_heights.len()];
    };
    let _ = anchor.revision.get();
    let allow_overscroll = dragging || flinging || anchor.overscroll.abs() > 0.5;
    let res =
      anchor.layout_slice(first_row, measured_heights, viewport_h, is_outgoing, allow_overscroll);
    if !is_outgoing {
      st.viewport_extent = viewport_h.max(0.0);
      st.content_extent = res.reported_content;
      st.max_offset = (res.reported_content - st.viewport_extent).max(0.0);
      st.has_metrics = true;
      if (st.offset.peek() - res.reported_offset).abs() > 0.01 {
        st.offset.set(res.reported_offset);
      }
    }
    res.row_ys
  }

  /// Registers variable-height child spans `(top, height)` (`ListView`).
  pub(crate) fn set_variable_items(&self, spans: &[(f32, f32)]) {
    self.inner.borrow_mut().items = ItemLayout::Variable(spans.to_vec());
  }

  /// Updates viewport and content extents after layout, applying any queued `*_to_index` target
  /// and clamping offset if not dragging/bouncing.
  pub(crate) fn update_metrics(&self, viewport: f32, content: f32) -> f32 {
    let deferred_anim = {
      let mut st = self.inner.borrow_mut();
      st.viewport_extent = viewport.max(0.0);
      st.content_extent = content.max(0.0);
      st.max_offset = (content - viewport).max(0.0);
      st.has_metrics = true;

      if let Some(pending) = st.pending_index.take()
        && let Some((start, extent)) = st.items.item_span(pending.index)
      {
        let target = resolve_aligned_offset(
          start,
          extent,
          st.viewport_extent,
          st.offset.peek(),
          st.max_offset,
          pending.alignment,
        );
        match pending.animate {
          None => {
            st.offset.set(target);
            None
          }
          Some((dur, curve)) => Some((target, dur, curve)),
        }
      } else {
        None
      }
    };

    if let Some((target, dur, curve)) = deferred_anim {
      self.animate_to(target, dur, curve);
    }

    let st = self.inner.borrow();
    let cur = st.offset.get();
    let dragging = st.active_touch.is_some_and(|(_, _, active)| active);
    if !dragging && st.anim.is_none() && st.velocity.abs() < STOP_FLING_VELOCITY {
      let clamped = cur.clamp(0.0, st.max_offset);
      if (clamped - cur).abs() > 0.01 {
        st.offset.set(clamped);
        return clamped;
      }
    }
    cur
  }

  /// Advances active scroll animation, momentum fling, or overscroll bounce.
  /// Returns `true` if another frame is needed.
  pub(crate) fn tick_physics(&self) -> bool {
    let mut st = self.inner.borrow_mut();
    if st.active_touch.is_some_and(|(_, _, active)| active) {
      return false;
    }

    if st.anchor.is_some() {
      let mut velocity = st.velocity;
      let mut last_tick = st.last_tick;
      let (active, derived) = st.anchor.as_mut().unwrap().tick_physics(
        &mut velocity,
        &mut last_tick,
        STOP_FLING_VELOCITY,
        FLING_DECEL,
        BOUNCE_STIFFNESS,
        MAX_OVERSCROLL,
      );
      st.velocity = velocity;
      st.last_tick = last_tick;
      if (st.offset.peek() - derived).abs() > 0.01 {
        st.offset.set(derived);
      }
      if active {
        crate::anim::request_frame();
      }
      return active;
    }

    // 1. Programmatic `animate_to` / `animate_to_index` transition.
    if let Some(anim) = st.anim {
      let target = if st.has_metrics { anim.to.clamp(0.0, st.max_offset) } else { anim.to };
      let elapsed_ms = anim.start.elapsed().as_secs_f32() * 1000.0;
      let t =
        if anim.duration_ms > 0.0 { (elapsed_ms / anim.duration_ms).clamp(0.0, 1.0) } else { 1.0 };
      if !crate::anim::is_enabled() || t >= 1.0 {
        st.anim = None;
        st.offset.set(target);
        return false;
      }
      let next = anim.from + (target - anim.from) * anim.curve.apply(t);
      st.offset.set(next);
      crate::anim::request_frame();
      return true;
    }

    // 2. Momentum fling / overscroll bounce.
    let cur = st.offset.peek();
    let max_off = st.max_offset;
    let overscrolled = cur < -0.5 || cur > max_off + 0.5;
    if st.velocity.abs() < STOP_FLING_VELOCITY && !overscrolled {
      st.velocity = 0.0;
      st.last_tick = None;
      if cur != cur.clamp(0.0, max_off) {
        st.offset.set(cur.clamp(0.0, max_off));
      }
      return false;
    }

    let now = Instant::now();
    let dt = st
      .last_tick
      .map_or(1.0 / 60.0, |prev| now.duration_since(prev).as_secs_f32().clamp(0.001, 0.05));
    st.last_tick = Some(now);

    let mut next;
    if overscrolled {
      // Exponential spring-back toward nearest bound.
      let target = cur.clamp(0.0, max_off);
      let diff = target - cur;
      next = cur + diff * (1.0 - (-BOUNCE_STIFFNESS * dt).exp());
      st.velocity *= (-FLING_DECEL * 3.0 * dt).exp();
      if (next - target).abs() < 0.5 {
        next = target;
        st.velocity = 0.0;
      }
    } else {
      next = cur + st.velocity * dt;
      st.velocity *= (-FLING_DECEL * dt).exp();
      if next < 0.0 {
        next = next.max(-MAX_OVERSCROLL);
        st.velocity *= 0.25;
      } else if next > max_off {
        next = next.min(max_off + MAX_OVERSCROLL);
        st.velocity *= 0.25;
      }
      if st.velocity.abs() < STOP_FLING_VELOCITY {
        st.velocity = 0.0;
      }
    }

    if (next - cur).abs() > 0.01 {
      st.offset.set(next);
    }
    let active = st.velocity.abs() >= STOP_FLING_VELOCITY || next < -0.5 || next > max_off + 0.5;
    if active {
      crate::anim::request_frame();
    } else {
      st.last_tick = None;
    }
    active
  }

  /// Processes wheel and touch drag/fling events along `axis`. Returns `true` if handled.
  pub(crate) fn handle_pointer(&self, ev: &PointerEvent, axis: Axis) -> bool {
    let pick = |p: Offset| match axis {
      Axis::Vertical => p.y,
      Axis::Horizontal => p.x,
    };
    let mut st = self.inner.borrow_mut();
    match *ev {
      PointerEvent::Scroll { delta_x, delta_y, .. } => {
        // A horizontal view takes sideways deltas, and a plain wheel's vertical ones.
        let delta_y = match axis {
          Axis::Horizontal if delta_x != 0.0 => delta_x,
          _ => delta_y,
        };
        st.velocity = 0.0;
        st.last_tick = None;
        st.anim = None;
        st.pending_index = None;
        if let Some(anchor) = &mut st.anchor {
          anchor.cancel_animation();
          let moved = anchor.scroll_by(delta_y, false, 0.0);
          let derived = anchor.derived_offset();
          if (st.offset.peek() - derived).abs() > 0.01 {
            st.offset.set(derived);
          }
          return moved;
        }
        let cur = st.offset.peek();
        let next = (cur + delta_y).clamp(0.0, st.max_offset);
        if (next - cur).abs() > 0.01 {
          st.offset.set(next);
          return true;
        }
        false
      }
      PointerEvent::TouchDown { id, pos } => {
        // Record start passively (`return false`) so buttons inside can still be tapped;
        // once movement exceeds `TOUCH_SLOP`, `TouchMove` captures and scrolls.
        st.velocity = 0.0;
        st.last_tick = None;
        st.anim = None;
        st.pending_index = None;
        if let Some(anchor) = &mut st.anchor {
          anchor.cancel_animation();
          let derived = anchor.derived_offset();
          if (st.offset.peek() - derived).abs() > 0.01 {
            st.offset.set(derived);
          }
        }
        st.active_touch = Some((id, pos, false));
        st.samples.clear();
        st.samples.push_back((Instant::now(), pick(pos)));
        false
      }
      PointerEvent::TouchMove { id, pos } => {
        let Some((tid, last, was_active)) = st.active_touch else {
          return false;
        };
        if tid != id {
          return false;
        }
        let delta_primary = pick(last) - pick(pos);
        let delta_cross = match axis {
          Axis::Vertical => (pos.x - last.x).abs(),
          Axis::Horizontal => (pos.y - last.y).abs(),
        };
        if !was_active && (delta_primary.abs() < TOUCH_SLOP || delta_primary.abs() < delta_cross) {
          return false;
        }
        st.active_touch = Some((id, pos, true));
        let now = Instant::now();
        st.samples.push_back((now, pick(pos)));
        while st.samples.len() > 2
          && now.duration_since(st.samples[0].0).as_secs_f32() > VELOCITY_WINDOW_SECS
        {
          st.samples.pop_front();
        }
        if let Some(anchor) = &mut st.anchor {
          let effective_delta = if (anchor.overscroll > 0.0 && delta_primary < 0.0)
            || (anchor.overscroll < 0.0 && delta_primary > 0.0)
          {
            delta_primary * OVERSCROLL_RESISTANCE
          } else {
            delta_primary
          };
          anchor.scroll_by(effective_delta, true, MAX_OVERSCROLL);
          let derived = anchor.derived_offset();
          if (st.offset.peek() - derived).abs() > 0.01 {
            st.offset.set(derived);
          }
          return true;
        }
        let cur = st.offset.peek();
        let max_off = st.max_offset;
        let effective_delta =
          if (cur < 0.0 && delta_primary < 0.0) || (cur > max_off && delta_primary > 0.0) {
            delta_primary * OVERSCROLL_RESISTANCE
          } else {
            delta_primary
          };
        let next = (cur + effective_delta).clamp(-MAX_OVERSCROLL, max_off + MAX_OVERSCROLL);
        if (next - cur).abs() > 0.01 {
          st.offset.set(next);
        }
        true
      }
      PointerEvent::TouchUp { id, .. } | PointerEvent::TouchCancel { id } => {
        let Some((tid, _, was_active)) = st.active_touch else {
          return false;
        };
        if tid != id {
          return false;
        }
        st.active_touch = None;
        if !was_active {
          st.samples.clear();
          return false;
        }
        // Estimate release velocity along scroll axis (scroll delta is negative finger delta).
        let vel = if st.samples.len() >= 2 {
          let (t0, p0) = st.samples.front().copied().unwrap();
          let (t1, p1) = st.samples.back().copied().unwrap();
          let dt = t1.duration_since(t0).as_secs_f32();
          if dt > 0.002 { (p0 - p1) / dt } else { 0.0 }
        } else {
          0.0
        };
        st.samples.clear();
        if vel.abs() >= MIN_FLING_VELOCITY {
          st.velocity = vel.clamp(-4000.0, 4000.0);
          st.last_tick = Some(Instant::now());
          crate::anim::request_frame();
          drop(st);
          register_active_scroller(&self.inner);
        } else {
          let needs_bounce = if let Some(anchor) = &st.anchor {
            anchor.overscroll.abs() > 0.5
          } else {
            let cur = st.offset.peek();
            cur < 0.0 || cur > st.max_offset
          };
          if needs_bounce {
            st.last_tick = Some(Instant::now());
            crate::anim::request_frame();
            drop(st);
            register_active_scroller(&self.inner);
          }
        }
        true
      }
      _ => false,
    }
  }
}

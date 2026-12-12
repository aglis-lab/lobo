//! Index-anchored virtual scroll engine for [`crate::ListViewBuilder`] and [`crate::GridView`].
//!
//! Tracks scroll position by `(anchor_row, anchor_offset)` rather than summing pixel heights from
//! item `0`. Supports arbitrary variable item heights, O(visible) `jump_to_index` (rendering only
//! the visible window around the target), and zero-intermediate-item `animate_to_index` cross-slide
//! transitions for distant jumps.

use std::collections::HashMap;

use web_time::Instant;

mod layout;
use layout::{aligned_y_for, resolve_nearest_y};

use crate::Signal;
use crate::anim::Curve;
use crate::scroll::ScrollAlignment;

const DEFAULT_ESTIMATED_EXTENT: f32 = 48.0;
const MAX_HEIGHT_CACHE: usize = 4096;

/// Configuration synced from a virtualized list or grid widget on build/layout.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AnchorConfig {
  pub item_count: usize,
  pub cross_axis_count: usize,
  pub fixed_extent: Option<f32>,
  pub estimated_extent: Option<f32>,
  pub padding_start: f32,
  pub padding_end: f32,
  pub spacing: f32,
  pub overscan: usize,
}

impl AnchorConfig {
  #[inline]
  pub fn cols(&self) -> usize {
    self.cross_axis_count.max(1)
  }

  #[inline]
  pub fn row_count(&self) -> usize {
    self.item_count.div_ceil(self.cols())
  }
}

/// Smooth relative pixel-delta animation used when the target is already in view.
#[derive(Clone, Copy)]
pub(crate) struct DeltaAnim {
  pub total_delta: f32,
  pub applied: f32,
  pub start: Instant,
  pub duration_ms: f32,
  pub curve: Curve,
}

/// Direct two-window slide transition for distant `animate_to_index` jumps.
/// Renders only the outgoing window and target window — never any intermediate items.
#[derive(Clone, Copy)]
pub(crate) struct CrossSlide {
  pub old_window: (usize, usize),
  pub old_anchor: (usize, f32),
  pub direction: f32,
  pub start: Instant,
  pub duration_ms: f32,
  pub curve: Curve,
  pub progress: f32,
  pub from_offset: f32,
  pub to_offset: f32,
}

/// Snapshot of what `VirtualListBody` / `VirtualGridBody` needs to build.
/// Subscribing only to this signal means sub-item scrolling does not re-run `item_builder`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowSpec {
  pub active_slot: u8,
  pub active_window: (usize, usize),
  pub outgoing_window: Option<(usize, usize)>,
}

/// Output of laying out a mounted virtual slice against real measured row heights.
pub(crate) struct SliceLayoutResult {
  pub row_ys: Vec<f32>,
  pub reported_offset: f32,
  pub reported_content: f32,
}

/// Index-anchored scroll state shared between `ScrollController` and a virtualized list/grid.
pub(crate) struct AnchorState {
  pub cfg: AnchorConfig,
  pub viewport_extent: f32,
  pub has_viewport: bool,

  /// Current anchor row (`0..row_count`) and its viewport-local top Y coordinate.
  pub anchor_row: usize,
  pub anchor_offset: f32,
  /// Pending alignment to resolve from the target row's real measured height on layout.
  pub pending_align: Option<(usize, ScrollAlignment)>,

  /// Sparse cache of real measured row heights (variable-height mode).
  heights: HashMap<usize, f32>,
  measured_sum: f64,
  measured_count: usize,
  estimated_extent: f32,

  /// Last laid-out active rows `(row, top_y, height)` for `Nearest` & in-view animation.
  visible_spans: Vec<(usize, f32, f32)>,
  /// Signed overscroll distance (`> 0` past top, `< 0` past bottom, `0` within bounds).
  pub overscroll: f32,
  pub at_top: bool,
  pub at_bottom: bool,

  /// Active slot id (`0` or `1`) toggled on cross-slide so slices keep their mounted keys.
  pub active_slot: u8,
  pub cross_slide: Option<CrossSlide>,
  pub delta_anim: Option<DeltaAnim>,

  /// Signal read by `VirtualListBody` / `VirtualGridBody` (`build` only fires on window change).
  pub window_signal: Signal<WindowSpec>,
  /// Signal bumped whenever `anchor_offset` or `cross_slide.progress` moves (`layout` subscribes).
  pub revision: Signal<u64>,
}

impl AnchorState {
  pub fn new(cfg: AnchorConfig) -> Self {
    let est =
      cfg.fixed_extent.or(cfg.estimated_extent).unwrap_or(DEFAULT_ESTIMATED_EXTENT).max(1.0);
    let state = AnchorState {
      cfg,
      viewport_extent: 600.0,
      has_viewport: false,
      anchor_row: 0,
      anchor_offset: cfg.padding_start,
      pending_align: None,
      heights: HashMap::new(),
      measured_sum: 0.0,
      measured_count: 0,
      estimated_extent: est,
      visible_spans: Vec::new(),
      overscroll: 0.0,
      at_top: true,
      at_bottom: cfg.item_count == 0,
      active_slot: 0,
      cross_slide: None,
      delta_anim: None,
      window_signal: Signal::new(WindowSpec {
        active_slot: 0,
        active_window: (0, 0),
        outgoing_window: None,
      }),
      revision: Signal::new(0),
    };
    let initial = state.compute_window(0, cfg.padding_start, state.viewport_extent);
    state.set_window_spec(initial, None);
    state
  }

  /// Syncs updated widget configuration (item count, spacing, extent, overscan).
  pub fn configure(&mut self, cfg: AnchorConfig) {
    let prev_rows = self.cfg.row_count();
    let prev_fixed = self.cfg.fixed_extent;
    self.cfg = cfg;
    if let Some(fixed) = cfg.fixed_extent {
      self.estimated_extent = fixed.max(1.0);
    } else if prev_fixed.is_some()
      && let Some(est) = cfg.estimated_extent
    {
      self.estimated_extent = est.max(1.0);
    } else if self.measured_count == 0
      && let Some(est) = cfg.estimated_extent
    {
      self.estimated_extent = est.max(1.0);
    }

    let rows = cfg.row_count();
    if rows == 0 {
      self.anchor_row = 0;
      self.anchor_offset = cfg.padding_start;
      self.pending_align = None;
      self.cross_slide = None;
      self.delta_anim = None;
      self.visible_spans.clear();
      self.heights.clear();
      self.at_top = true;
      self.at_bottom = true;
      self.overscroll = 0.0;
      self.set_window_spec((0, 0), None);
      return;
    }

    if rows != prev_rows {
      if rows < prev_rows {
        self.heights.retain(|&r, _| r < rows);
      }
      if self.anchor_row >= rows {
        self.anchor_row = rows - 1;
        self.anchor_offset = 0.0;
      }
      let win = self.compute_window(self.anchor_row, self.anchor_offset, self.viewport_extent);
      let outgoing = self.cross_slide.map(|cs| cs.old_window);
      self.set_window_spec(win, outgoing);
    } else if self.window_signal.peek().active_window == (0, 0) {
      let win = self.compute_window(self.anchor_row, self.anchor_offset, self.viewport_extent);
      self.set_window_spec(win, self.cross_slide.map(|cs| cs.old_window));
    }
  }

  #[inline]
  pub fn row_height(&self, row: usize) -> f32 {
    if let Some(fixed) = self.cfg.fixed_extent {
      return fixed.max(1.0);
    }
    self.heights.get(&row).copied().unwrap_or(self.estimated_extent).max(1.0)
  }

  #[inline]
  pub fn row_stride(&self, row: usize) -> f32 {
    self.row_height(row) + self.cfg.spacing.max(0.0)
  }

  #[inline]
  fn avg_stride(&self) -> f32 {
    self.estimated_extent.max(1.0) + self.cfg.spacing.max(0.0)
  }

  #[inline]
  pub fn bump_revision(&self) {
    self.revision.set(self.revision.peek().wrapping_add(1));
  }

  fn set_window_spec(
    &self,
    active_window: (usize, usize),
    outgoing_window: Option<(usize, usize)>,
  ) {
    self.window_signal.set(WindowSpec {
      active_slot: self.active_slot,
      active_window,
      outgoing_window,
    });
  }

  pub fn estimated_content_extent(&self) -> f32 {
    let rows = self.cfg.row_count();
    if rows == 0 {
      return self.cfg.padding_start + self.cfg.padding_end;
    }
    let spacing = self.cfg.spacing.max(0.0);
    if let Some(fixed) = self.cfg.fixed_extent {
      return self.cfg.padding_start
        + self.cfg.padding_end
        + rows as f32 * fixed.max(1.0)
        + rows.saturating_sub(1) as f32 * spacing;
    }
    // If every row in the list is currently visible/measured, return the exact total height.
    if self.visible_spans.len() == rows && self.visible_spans.first().is_some_and(|s| s.0 == 0) {
      let sum_h: f32 = self.visible_spans.iter().map(|s| s.2).sum();
      return self.cfg.padding_start
        + self.cfg.padding_end
        + sum_h
        + rows.saturating_sub(1) as f32 * spacing;
    }
    self.cfg.padding_start
      + self.cfg.padding_end
      + rows as f32 * self.estimated_extent.max(1.0)
      + rows.saturating_sub(1) as f32 * spacing
  }

  pub fn max_scroll_extent(&self) -> f32 {
    (self.estimated_content_extent() - self.viewport_extent).max(0.0)
  }

  /// Derives a smooth pixel offset for `Scrollbar` and `ScrollController::offset()`.
  pub fn derived_offset(&self) -> f32 {
    if let Some(cs) = self.cross_slide {
      return cs.from_offset + (cs.to_offset - cs.from_offset) * cs.progress;
    }
    let rows = self.cfg.row_count();
    if rows == 0 {
      return 0.0;
    }
    let max_off = self.max_scroll_extent();
    if let Some(fixed) = self.cfg.fixed_extent {
      let stride = fixed.max(1.0) + self.cfg.spacing.max(0.0);
      let raw = self.cfg.padding_start + self.anchor_row as f32 * stride - self.anchor_offset;
      return if self.overscroll.abs() > 0.01 { raw } else { raw.clamp(0.0, max_off) };
    }
    if max_off <= 0.01 {
      return -self.overscroll;
    }
    if self.at_top && self.anchor_row == 0 {
      return (self.cfg.padding_start - self.anchor_offset).max(-96.0);
    }
    if self.at_bottom && self.overscroll <= 0.0 {
      return max_off - self.overscroll;
    }
    let stride = self.avg_stride();
    let raw = self.cfg.padding_start + self.anchor_row as f32 * stride - self.anchor_offset;
    raw.clamp(0.0, max_off)
  }

  /// Estimates the viewport-local Y of `row` for `alignment` using its cached/estimated height.
  fn estimated_aligned_y(&self, row: usize, alignment: ScrollAlignment) -> f32 {
    let h = self.row_height(row);
    let vp = self.viewport_extent;
    match alignment {
      ScrollAlignment::Nearest => self
        .visible_spans
        .iter()
        .find(|s| s.0 == row)
        .map_or(if row < self.anchor_row { 0.0 } else { vp - h }, |&(_, top, mh)| {
          resolve_nearest_y(top, mh, vp)
        }),
      other => aligned_y_for(other, h, vp),
    }
  }

  /// Estimates the pixel offset for `item_index` with `alignment` (exact for fixed extent).
  pub fn estimate_item_offset(&self, item_index: usize, alignment: ScrollAlignment) -> Option<f32> {
    if item_index >= self.cfg.item_count {
      return None;
    }
    let row = item_index / self.cfg.cols();
    let max_off = self.max_scroll_extent();
    let stride = self.avg_stride();
    let h = self.row_height(row);
    let item_start = self.cfg.padding_start + row as f32 * stride;
    let cur = self.derived_offset();
    let vp = self.viewport_extent;
    let raw = match alignment {
      ScrollAlignment::Start => item_start,
      ScrollAlignment::Center => item_start - (vp - h) * 0.5,
      ScrollAlignment::End => item_start + h - vp,
      ScrollAlignment::Fraction(f) => item_start - (vp - h) * f.clamp(0.0, 1.0),
      ScrollAlignment::Nearest => {
        let item_end = item_start + h;
        if h >= vp {
          if item_start <= cur && item_end >= cur + vp { cur } else { item_start }
        } else if item_start >= cur && item_end <= cur + vp {
          cur
        } else if item_start < cur {
          item_start
        } else {
          item_end - vp
        }
      }
    };
    Some(raw.clamp(0.0, max_off))
  }

  /// Computes the minimal visible row window `(first_row, end_row)` covering `0..viewport_h` plus
  /// `overscan` rows on each side around `(anchor_row, anchor_y)`.
  pub fn compute_window(
    &self,
    anchor_row: usize,
    anchor_y: f32,
    viewport_h: f32,
  ) -> (usize, usize) {
    let rows = self.cfg.row_count();
    if rows == 0 {
      return (0, 0);
    }
    let anchor = anchor_row.min(rows - 1);
    let overscan = self.cfg.overscan;
    let spacing = self.cfg.spacing.max(0.0);
    let vp = viewport_h.max(1.0);

    // First walk downward to check whether we're near the bottom boundary (so a jump to the
    // last item automatically loads enough rows above it to fill the viewport).
    let mut end = (anchor + 1).min(rows);
    let mut bot_y = anchor_y + self.row_height(anchor);
    let mut extra_below = 0usize;
    while end < rows && (bot_y < vp || extra_below < overscan) {
      let row_top = bot_y + spacing;
      if row_top >= vp {
        extra_below += 1;
      }
      bot_y = row_top + self.row_height(end);
      end += 1;
    }

    let mut eff_anchor_y = anchor_y;
    if end == rows && bot_y + self.cfg.padding_end < vp {
      eff_anchor_y += vp - (bot_y + self.cfg.padding_end);
    }

    let mut first = anchor;
    let mut top_y = eff_anchor_y;
    let mut extra_above = 0usize;
    while first > 0 && (top_y > 0.0 || extra_above < overscan) {
      let row_bottom = top_y - spacing;
      if row_bottom <= 0.0 {
        extra_above += 1;
      }
      first -= 1;
      top_y = row_bottom - self.row_height(first);
    }

    // Symmetrically, if anchored near row 0, make sure enough rows below row 0 are included.
    if first == 0 && top_y > self.cfg.padding_start {
      let shift = top_y - self.cfg.padding_start;
      let mut adj_bot = bot_y - shift;
      while end < rows && (adj_bot < vp || extra_below < overscan) {
        let row_top = adj_bot + spacing;
        if row_top >= vp {
          extra_below += 1;
        }
        adj_bot = row_top + self.row_height(end);
        end += 1;
      }
    }

    (first, end)
  }

  /// Projects `row`'s viewport-local `(top_y, height)` relative to the current anchor without
  /// touching distant rows (only checks `visible_spans` or within 64 rows of `anchor_row`).
  fn project_row_top(&self, row: usize) -> Option<(f32, f32)> {
    // Use exact laid-out spans if they still match the current anchor.
    if let Some(&(_, a_top, _)) = self.visible_spans.iter().find(|s| s.0 == self.anchor_row)
      && (a_top - self.anchor_offset).abs() < 0.5
    {
      return self.visible_spans.iter().find(|s| s.0 == row).map(|&(_, top, h)| (top, h));
    }
    if row.abs_diff(self.anchor_row) > 64 {
      return None;
    }
    let mut y = self.anchor_offset;
    if row >= self.anchor_row {
      for r in self.anchor_row..row {
        y += self.row_stride(r);
      }
    } else {
      for r in (row..self.anchor_row).rev() {
        y -= self.row_stride(r);
      }
    }
    Some((y, self.row_height(row)))
  }

  /// Directly anchors the viewport to `item_index`, mounting only the target visible window.
  pub fn jump_to_index(&mut self, item_index: usize, alignment: ScrollAlignment) -> bool {
    if item_index >= self.cfg.item_count {
      return false;
    }
    let target_row = item_index / self.cfg.cols();
    self.cross_slide = None;
    self.delta_anim = None;
    self.overscroll = 0.0;

    let effective_align = if alignment == ScrollAlignment::Nearest {
      if let Some((top, h)) = self.project_row_top(target_row) {
        let next_y = resolve_nearest_y(top, h, self.viewport_extent);
        if (next_y - top).abs() < 0.25 {
          return true;
        }
        if next_y <= 0.01 { ScrollAlignment::Start } else { ScrollAlignment::End }
      } else if target_row < self.anchor_row {
        ScrollAlignment::Start
      } else {
        ScrollAlignment::End
      }
    } else {
      alignment
    };

    let est_y = self.estimated_aligned_y(target_row, effective_align);
    self.anchor_row = target_row;
    self.anchor_offset = est_y;
    self.pending_align = Some((target_row, effective_align));
    let win = self.compute_window(target_row, est_y, self.viewport_extent);
    self.set_window_spec(win, None);
    self.bump_revision();
    true
  }

  /// Animates to `item_index` without ever rendering intermediate off-screen items.
  /// - If `item_index` is already mounted/measured, smoothly scrolls the exact pixel delta.
  /// - If `item_index` is far away, performs a direct two-window cross-slide from the current
  ///   visible window straight to the target window.
  ///
  /// Returns `(ok, started_animation)`.
  pub fn animate_to_index(
    &mut self,
    item_index: usize,
    alignment: ScrollAlignment,
    duration_ms: f32,
    curve: Curve,
  ) -> (bool, bool) {
    if item_index >= self.cfg.item_count {
      return (false, false);
    }
    if duration_ms <= 0.0 || !crate::anim::is_enabled() {
      return (self.jump_to_index(item_index, alignment), false);
    }

    let target_row = item_index / self.cfg.cols();

    // Case 1: target is already laid out in the active window -> smooth relative pixel scroll.
    if self.cross_slide.is_none()
      && let Some(&(_, top, h)) = self.visible_spans.iter().find(|s| s.0 == target_row)
    {
      let desired_y = match alignment {
        ScrollAlignment::Start => 0.0,
        ScrollAlignment::Center => (self.viewport_extent - h) * 0.5,
        ScrollAlignment::End => self.viewport_extent - h,
        ScrollAlignment::Fraction(f) => (self.viewport_extent - h) * f.clamp(0.0, 1.0),
        ScrollAlignment::Nearest => resolve_nearest_y(top, h, self.viewport_extent),
      };
      let delta = top - desired_y;
      if delta.abs() < 0.25 {
        self.delta_anim = None;
        return (true, false);
      }
      self.delta_anim = Some(DeltaAnim {
        total_delta: delta,
        applied: 0.0,
        start: Instant::now(),
        duration_ms,
        curve,
      });
      self.pending_align = None;
      return (true, true);
    }

    // Case 2: distant target -> direct two-window cross-slide (zero intermediate items!).
    let from_offset = self.derived_offset();
    let effective_align = if alignment == ScrollAlignment::Nearest {
      if target_row < self.anchor_row { ScrollAlignment::Start } else { ScrollAlignment::End }
    } else {
      alignment
    };
    let to_offset = self.estimate_item_offset(item_index, effective_align).unwrap_or(from_offset);
    let est_y = self.estimated_aligned_y(target_row, effective_align);
    let direction = if target_row >= self.anchor_row { 1.0 } else { -1.0 };
    self.start_cross_slide(
      target_row,
      est_y,
      Some((target_row, effective_align)),
      direction,
      from_offset,
      to_offset,
      duration_ms,
      curve,
    );
    (true, true)
  }

  #[allow(clippy::too_many_arguments)]
  fn start_cross_slide(
    &mut self,
    target_row: usize,
    target_y: f32,
    pending_align: Option<(usize, ScrollAlignment)>,
    direction: f32,
    from_offset: f32,
    to_offset: f32,
    duration_ms: f32,
    curve: Curve,
  ) {
    let old_window = self.window_signal.peek().active_window;
    let old_anchor = (self.anchor_row, self.anchor_offset);
    self.delta_anim = None;
    self.overscroll = 0.0;
    // Flip slot so the outgoing window keeps its mounted key without rebuilding.
    self.active_slot ^= 1;
    self.anchor_row = target_row;
    self.anchor_offset = target_y;
    self.pending_align = pending_align;
    let new_win = self.compute_window(target_row, target_y, self.viewport_extent);
    self.cross_slide = Some(CrossSlide {
      old_window,
      old_anchor,
      direction,
      start: Instant::now(),
      duration_ms,
      curve,
      progress: 0.0,
      from_offset,
      to_offset,
    });
    self.set_window_spec(new_win, Some(old_window));
    self.bump_revision();
  }

  /// Directly maps a pixel scroll offset (e.g. `Scrollbar` drag or `scroll_offset` prop) to an
  /// anchor row and sub-offset without touching intermediate items.
  pub fn jump_to_pixel(&mut self, px: f32) {
    self.cross_slide = None;
    self.delta_anim = None;
    self.pending_align = None;
    self.overscroll = 0.0;

    let rows = self.cfg.row_count();
    if rows == 0 {
      return;
    }
    let max_off = self.max_scroll_extent();
    let clamped = if self.has_viewport { px.clamp(0.0, max_off) } else { px.max(0.0) };

    if let Some(fixed) = self.cfg.fixed_extent {
      let stride = fixed.max(1.0) + self.cfg.spacing.max(0.0);
      let raw_row = ((clamped - self.cfg.padding_start) / stride).floor().max(0.0) as usize;
      let row = raw_row.min(rows - 1);
      let anchor_y = self.cfg.padding_start + row as f32 * stride - clamped;
      self.anchor_row = row;
      self.anchor_offset = anchor_y;
      let win = self.compute_window(row, anchor_y, self.viewport_extent);
      self.set_window_spec(win, None);
      self.bump_revision();
    } else {
      let frac = if max_off > 0.01 { (clamped / max_off).clamp(0.0, 1.0) } else { 0.0 };
      let target_row = ((frac * rows.saturating_sub(1) as f32).round() as usize).min(rows - 1);
      let align = ScrollAlignment::Fraction(frac);
      let est_y = self.estimated_aligned_y(target_row, align);
      self.anchor_row = target_row;
      self.anchor_offset = est_y;
      self.pending_align = Some((target_row, align));
      let win = self.compute_window(target_row, est_y, self.viewport_extent);
      self.set_window_spec(win, None);
      self.bump_revision();
    }
  }

  /// Animates to a pixel offset (short distance -> smooth delta; far -> direct cross-slide).
  pub fn animate_to_pixel(&mut self, px: f32, duration_ms: f32, curve: Curve) -> bool {
    let rows = self.cfg.row_count();
    if rows == 0 {
      return false;
    }
    let max_off = self.max_scroll_extent();
    let target = if self.has_viewport { px.clamp(0.0, max_off) } else { px.max(0.0) };
    let cur = self.derived_offset();
    let delta = target - cur;
    if duration_ms <= 0.0 || !crate::anim::is_enabled() || delta.abs() < 0.25 {
      self.jump_to_pixel(target);
      return false;
    }

    if delta.abs() <= self.viewport_extent * 2.0 {
      self.cross_slide = None;
      self.pending_align = None;
      self.delta_anim = Some(DeltaAnim {
        total_delta: delta,
        applied: 0.0,
        start: Instant::now(),
        duration_ms,
        curve,
      });
      return true;
    }

    // Far pixel jump: convert directly to target anchor and cross-slide without intermediates.
    let stride = self.avg_stride();
    let frac = if max_off > 0.01 { (target / max_off).clamp(0.0, 1.0) } else { 0.0 };
    let (target_row, anchor_y, pending) = if let Some(fixed) = self.cfg.fixed_extent {
      let s = fixed.max(1.0) + self.cfg.spacing.max(0.0);
      let r =
        (((target - self.cfg.padding_start) / stride).floor().max(0.0) as usize).min(rows - 1);
      (r, self.cfg.padding_start + r as f32 * s - target, None)
    } else {
      let r = ((frac * rows.saturating_sub(1) as f32).round() as usize).min(rows - 1);
      let a = ScrollAlignment::Fraction(frac);
      (r, self.estimated_aligned_y(r, a), Some((r, a)))
    };
    let direction = if target >= cur { 1.0 } else { -1.0 };
    self.start_cross_slide(
      target_row,
      anchor_y,
      pending,
      direction,
      cur,
      target,
      duration_ms,
      curve,
    );
    true
  }

  /// Cancels any active animation; if a cross-slide was <50% complete, restores the outgoing anchor
  /// so user wheel/touch immediately continues from what they were looking at.
  pub fn cancel_animation(&mut self) {
    self.delta_anim = None;
    self.pending_align = None;
    if let Some(cs) = self.cross_slide.take() {
      if cs.progress < 0.5 {
        self.active_slot ^= 1;
        self.anchor_row = cs.old_anchor.0;
        self.anchor_offset = cs.old_anchor.1;
        self.set_window_spec(cs.old_window, None);
      } else {
        let cur_win = self.window_signal.peek().active_window;
        self.set_window_spec(cur_win, None);
      }
      self.bump_revision();
    }
  }
}

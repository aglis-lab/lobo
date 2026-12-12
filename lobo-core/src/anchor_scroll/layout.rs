//! Scrolling, physics ticking, and real-height slice layout for [`AnchorState`].

use web_time::Instant;

use super::{AnchorState, CrossSlide, MAX_HEIGHT_CACHE, SliceLayoutResult};
use crate::scroll::ScrollAlignment;

impl AnchorState {
  /// Scrolls by `delta_y` (positive = scroll down / move content upward).
  /// Returns `true` if the scroll position changed.
  pub fn scroll_by(&mut self, delta_y: f32, allow_overscroll: bool, max_overscroll: f32) -> bool {
    let rows = self.cfg.row_count();
    if rows == 0 || delta_y.abs() < 0.001 {
      return false;
    }
    let prev_row = self.anchor_row;
    let prev_off = self.anchor_offset;

    // When scrolling down while already at bottom (or up while at top), clamp immediately if
    // overscroll is disallowed (mouse wheel).
    if !allow_overscroll {
      if delta_y < 0.0
        && self.at_top
        && self.anchor_row == 0
        && self.anchor_offset >= self.cfg.padding_start - 0.01
      {
        return false;
      }
      if delta_y > 0.0 && self.at_bottom {
        return false;
      }
    }

    self.anchor_offset -= delta_y;
    self.normalize_anchor();

    // Clamp at top boundary.
    if self.anchor_row == 0 {
      let max_y = if allow_overscroll {
        self.cfg.padding_start + max_overscroll
      } else {
        self.cfg.padding_start
      };
      if self.anchor_offset > max_y {
        self.anchor_offset = max_y;
      }
      self.overscroll = (self.anchor_offset - self.cfg.padding_start).max(0.0);
      self.at_top = self.anchor_offset >= self.cfg.padding_start - 0.5;
    } else {
      self.at_top = false;
      if self.overscroll > 0.0 {
        self.overscroll = 0.0;
      }
    }

    // Clamp at bottom boundary when the last row is in `visible_spans`.
    if let Some(&(last_row, last_top, last_h)) = self.visible_spans.last()
      && last_row + 1 == rows
    {
      // Estimate how much content shifted relative to `visible_spans`.
      let shift = self
        .visible_spans
        .iter()
        .find(|s| s.0 == self.anchor_row)
        .map_or(-delta_y, |&(_, old_top, _)| self.anchor_offset - old_top);
      let projected_bottom = last_top + shift + last_h + self.cfg.padding_end;
      let min_bottom =
        if allow_overscroll { self.viewport_extent - max_overscroll } else { self.viewport_extent };
      if projected_bottom < min_bottom {
        let fix = min_bottom - projected_bottom;
        self.anchor_offset += fix;
        self.normalize_anchor();
        if self.anchor_row == 0 && self.anchor_offset > self.cfg.padding_start && !allow_overscroll
        {
          self.anchor_offset = self.cfg.padding_start;
        }
      }
      let final_bottom = projected_bottom.max(min_bottom);
      if final_bottom < self.viewport_extent {
        self.overscroll = final_bottom - self.viewport_extent;
        self.at_bottom = true;
      } else {
        if self.overscroll < 0.0 {
          self.overscroll = 0.0;
        }
        self.at_bottom = final_bottom <= self.viewport_extent + 0.5;
      }
    }

    let moved = self.anchor_row != prev_row || (self.anchor_offset - prev_off).abs() > 0.01;
    if moved {
      // Only rebuild `window_signal` immediately if anchor escaped the mounted window.
      let cur_win = self.window_signal.peek().active_window;
      if self.anchor_row < cur_win.0 || self.anchor_row >= cur_win.1 {
        let win = self.compute_window(self.anchor_row, self.anchor_offset, self.viewport_extent);
        self.set_window_spec(win, None);
      }
      self.bump_revision();
    }
    moved
  }

  fn normalize_anchor(&mut self) {
    let rows = self.cfg.row_count();
    if rows == 0 {
      return;
    }
    while self.anchor_row + 1 < rows {
      let stride = self.row_stride(self.anchor_row);
      if self.anchor_offset + stride <= 0.0 {
        self.anchor_offset += stride;
        self.anchor_row += 1;
      } else {
        break;
      }
    }
    while self.anchor_row > 0 && self.anchor_offset > 0.0 {
      self.anchor_row -= 1;
      self.anchor_offset -= self.row_stride(self.anchor_row);
    }
  }

  /// Advances `CrossSlide` or `DeltaAnim`. Returns `Some(still_active)` if a programmatic
  /// animation was active, or `None` if caller should proceed to fling/bounce physics.
  pub fn tick_programmatic(&mut self) -> Option<bool> {
    if let Some(mut cs) = self.cross_slide {
      let elapsed_ms = cs.start.elapsed().as_secs_f32() * 1000.0;
      let t =
        if cs.duration_ms > 0.0 { (elapsed_ms / cs.duration_ms).clamp(0.0, 1.0) } else { 1.0 };
      if !crate::anim::is_enabled() || t >= 1.0 {
        self.cross_slide = None;
        let cur_win = self.window_signal.peek().active_window;
        self.set_window_spec(cur_win, None);
        self.bump_revision();
        return Some(false);
      }
      cs.progress = cs.curve.apply(t);
      self.cross_slide = Some(cs);
      self.bump_revision();
      return Some(true);
    }

    if let Some(mut da) = self.delta_anim {
      let elapsed_ms = da.start.elapsed().as_secs_f32() * 1000.0;
      let t =
        if da.duration_ms > 0.0 { (elapsed_ms / da.duration_ms).clamp(0.0, 1.0) } else { 1.0 };
      let target_applied = if !crate::anim::is_enabled() || t >= 1.0 {
        da.total_delta
      } else {
        da.total_delta * da.curve.apply(t)
      };
      let step = target_applied - da.applied;
      da.applied = target_applied;
      let done = !crate::anim::is_enabled() || t >= 1.0;
      self.delta_anim = if done { None } else { Some(da) };
      if step.abs() > 0.001 {
        self.scroll_by(step, false, 0.0);
      }
      return Some(!done);
    }

    None
  }

  /// Advances programmatic animations, momentum fling, or overscroll bounce for this anchor.
  /// Returns `(still_active, derived_offset)`.
  pub fn tick_physics(
    &mut self,
    velocity: &mut f32,
    last_tick: &mut Option<Instant>,
    stop_velocity: f32,
    fling_decel: f32,
    bounce_stiffness: f32,
    max_overscroll: f32,
  ) -> (bool, f32) {
    if let Some(active) = self.tick_programmatic() {
      return (active, self.derived_offset());
    }
    let overscrolled = self.overscroll.abs() > 0.5;
    if velocity.abs() < stop_velocity && !overscrolled {
      *velocity = 0.0;
      *last_tick = None;
      if self.overscroll.abs() > 0.01 {
        let rem = self.overscroll;
        self.scroll_by(rem, false, 0.0);
        self.overscroll = 0.0;
      }
      return (false, self.derived_offset());
    }
    let now = Instant::now();
    let dt = last_tick
      .map_or(1.0 / 60.0, |prev| now.duration_since(prev).as_secs_f32().clamp(0.001, 0.05));
    *last_tick = Some(now);
    if overscrolled {
      let step = self.overscroll * (1.0 - (-bounce_stiffness * dt).exp());
      *velocity *= (-fling_decel * 3.0 * dt).exp();
      if (self.overscroll - step).abs() < 0.5 {
        let rem = self.overscroll;
        self.scroll_by(rem, false, 0.0);
        self.overscroll = 0.0;
        *velocity = 0.0;
      } else {
        self.scroll_by(step, true, max_overscroll);
      }
    } else {
      let delta = *velocity * dt;
      *velocity *= (-fling_decel * dt).exp();
      self.scroll_by(delta, true, max_overscroll);
      if self.overscroll.abs() > 0.5 {
        *velocity *= 0.25;
      }
      if velocity.abs() < stop_velocity {
        *velocity = 0.0;
      }
    }
    let active = velocity.abs() >= stop_velocity || self.overscroll.abs() > 0.5;
    if !active {
      *last_tick = None;
    }
    (active, self.derived_offset())
  }

  pub fn has_programmatic_anim(&self) -> bool {
    self.cross_slide.is_some() || self.delta_anim.is_some()
  }

  /// Lays out a slice's rows using their real measured heights, resolves `pending_align`, applies
  /// exact boundary clamping, caches measured heights, and updates `window_signal` with hysteresis.
  pub fn layout_slice(
    &mut self,
    first_row: usize,
    measured_heights: &[f32],
    viewport_h: f32,
    is_outgoing: bool,
    allow_overscroll: bool,
  ) -> SliceLayoutResult {
    let vp = viewport_h.max(1.0);
    let len = measured_heights.len();
    let end_row = first_row + len;
    let rows = self.cfg.row_count();
    let spacing = self.cfg.spacing.max(0.0);

    if len == 0 {
      if !is_outgoing {
        self.viewport_extent = vp;
        self.has_viewport = true;
        self.visible_spans.clear();
      }
      return SliceLayoutResult {
        row_ys: Vec::new(),
        reported_offset: self.derived_offset(),
        reported_content: self.estimated_content_extent(),
      };
    }

    // Outgoing cross-slide layer: lay out around its frozen `old_anchor`, shifted off-screen.
    if is_outgoing {
      let (old_row, old_y) = self.cross_slide.map_or((first_row, 0.0), |cs| cs.old_anchor);
      let shift = self.cross_slide.map_or(0.0, |cs| -cs.direction * cs.progress * vp);
      let row_ys =
        place_rows_from_anchor(first_row, measured_heights, spacing, old_row, old_y, shift);
      return SliceLayoutResult {
        row_ys,
        reported_offset: self.derived_offset(),
        reported_content: self.estimated_content_extent(),
      };
    }

    self.viewport_extent = vp;
    self.has_viewport = true;

    // 1. Cache real measured heights for variable-height lists and refine running average.
    if self.cfg.fixed_extent.is_none() {
      for (i, &h) in measured_heights.iter().enumerate() {
        let row = first_row + i;
        let h = h.max(1.0);
        match self.heights.insert(row, h) {
          Some(prev) => {
            self.measured_sum += f64::from(h) - f64::from(prev);
          }
          None => {
            self.measured_sum += f64::from(h);
            self.measured_count += 1;
          }
        }
      }
      if self.measured_count > 0 {
        self.estimated_extent = (self.measured_sum / self.measured_count as f64) as f32;
      }
      if self.heights.len() > MAX_HEIGHT_CACHE {
        let anchor = self.anchor_row;
        self.heights.retain(|&r, _| r.abs_diff(anchor) <= MAX_HEIGHT_CACHE / 2);
      }
    }

    // 2. Resolve pending alignment using the target row's REAL measured height!
    if let Some((target_row, align)) = self.pending_align
      && target_row >= first_row
      && target_row < end_row
    {
      self.pending_align = None;
      let h = measured_heights[target_row - first_row].max(1.0);
      let aligned_y =
        match align {
          ScrollAlignment::Nearest => self.visible_spans.iter().find(|s| s.0 == target_row).map_or(
            if target_row < self.anchor_row { 0.0 } else { vp - h },
            |&(_, prev_top, _)| resolve_nearest_y(prev_top, h, vp),
          ),
          other => aligned_y_for(other, h, vp),
        };
      self.anchor_row = target_row;
      self.anchor_offset = aligned_y;
    }

    let anchor_row = self.anchor_row.clamp(first_row, end_row - 1);
    let anchor_y = self.anchor_offset;
    let mut row_ys =
      place_rows_from_anchor(first_row, measured_heights, spacing, anchor_row, anchor_y, 0.0);

    // 3. Exact boundary clamping against real measured top/bottom edges.
    self.at_top = false;
    self.at_bottom = false;
    self.overscroll = 0.0;

    if end_row == rows {
      let bottom = row_ys[len - 1] + measured_heights[len - 1] + self.cfg.padding_end;
      if bottom < vp {
        if !allow_overscroll {
          let mut shift = vp - bottom;
          if first_row == 0 {
            let max_shift = (self.cfg.padding_start - row_ys[0]).max(0.0);
            shift = shift.min(max_shift);
          }
          if shift.abs() > 0.01 {
            for y in &mut row_ys {
              *y += shift;
            }
          }
        } else {
          self.overscroll = bottom - vp;
        }
      }
      let final_bottom = row_ys[len - 1] + measured_heights[len - 1] + self.cfg.padding_end;
      if final_bottom <= vp + 0.5 {
        self.at_bottom = true;
      }
    }

    if first_row == 0 {
      if row_ys[0] > self.cfg.padding_start {
        if !allow_overscroll {
          let shift = self.cfg.padding_start - row_ys[0];
          for y in &mut row_ys {
            *y += shift;
          }
        } else {
          self.overscroll = row_ys[0] - self.cfg.padding_start;
        }
      }
      if row_ys[0] >= self.cfg.padding_start - 0.5 {
        self.at_top = true;
      }
    }

    // 4. Re-anchor to the first visible row so positions stay rock-solid across future mounts.
    let first_vis = (0..len).find(|&i| row_ys[i] + measured_heights[i] > 0.0).unwrap_or(len - 1);
    self.anchor_row = first_row + first_vis;
    self.anchor_offset = row_ys[first_vis];

    // Update visible_spans with unshifted viewport-local positions.
    self.visible_spans.clear();
    self.visible_spans.reserve(len);
    for i in 0..len {
      self.visible_spans.push((first_row + i, row_ys[i], measured_heights[i]));
    }

    // Keep CrossSlide's target offset synced with our refined estimate.
    if let Some(cs) = &mut self.cross_slide
      && self.cfg.fixed_extent.is_none()
    {
      let saved_cs = *cs;
      self.cross_slide = None;
      let refined_to = self.derived_offset();
      self.cross_slide = Some(CrossSlide { to_offset: refined_to, ..saved_cs });
    }

    // 5. Check window coverage & trim hysteresis so viewport stays 100% filled and O(visible).
    let overscan = self.cfg.overscan;
    let above = (0..len).take_while(|&i| row_ys[i] + measured_heights[i] <= 0.0).count();
    let below = (0..len).rev().take_while(|&i| row_ys[i] >= vp).count();
    let need_top = first_row > 0 && (row_ys[0] > 0.0 || above < overscan);
    let need_bot =
      end_row < rows && (row_ys[len - 1] + measured_heights[len - 1] < vp || below < overscan);
    let trim_limit = overscan * 2 + 3;
    let too_many = above > trim_limit || below > trim_limit;

    if need_top || need_bot || too_many {
      let (mut new_first, mut new_end) =
        self.compute_window(self.anchor_row, self.anchor_offset, vp);
      // Guarantee monotonic expansion whenever an edge is still visibly uncovered.
      if first_row > 0 && row_ys[0] > 0.0 && new_first >= first_row {
        new_first = first_row.saturating_sub(overscan.max(2));
      }
      if end_row < rows && row_ys[len - 1] + measured_heights[len - 1] < vp && new_end <= end_row {
        new_end = (end_row + overscan.max(2)).min(rows);
      }
      if (new_first, new_end) != (first_row, end_row) {
        self.set_window_spec((new_first, new_end), self.cross_slide.map(|cs| cs.old_window));
      }
    }

    // 6. Apply incoming CrossSlide visual offset (after recording unshifted visible_spans).
    if let Some(cs) = self.cross_slide {
      let shift = cs.direction * (1.0 - cs.progress) * vp;
      for y in &mut row_ys {
        *y += shift;
      }
    }

    SliceLayoutResult {
      row_ys,
      reported_offset: self.derived_offset(),
      reported_content: self.estimated_content_extent(),
    }
  }
}

fn place_rows_from_anchor(
  first_row: usize,
  heights: &[f32],
  spacing: f32,
  anchor_row: usize,
  anchor_y: f32,
  extra_shift: f32,
) -> Vec<f32> {
  let len = heights.len();
  let mut ys = vec![0.0f32; len];
  let anchor_local = anchor_row.saturating_sub(first_row).min(len - 1);
  ys[anchor_local] = anchor_y;
  for i in (0..anchor_local).rev() {
    ys[i] = ys[i + 1] - spacing - heights[i];
  }
  for i in (anchor_local + 1)..len {
    ys[i] = ys[i - 1] + heights[i - 1] + spacing;
  }
  if extra_shift.abs() > 0.001 {
    for y in &mut ys {
      *y += extra_shift;
    }
  }
  ys
}

pub(super) fn aligned_y_for(alignment: ScrollAlignment, height: f32, viewport: f32) -> f32 {
  match alignment {
    ScrollAlignment::Start | ScrollAlignment::Nearest => 0.0,
    ScrollAlignment::Center => (viewport - height) * 0.5,
    ScrollAlignment::End => viewport - height,
    ScrollAlignment::Fraction(f) => (viewport - height) * f.clamp(0.0, 1.0),
  }
}

pub(super) fn resolve_nearest_y(top: f32, height: f32, viewport: f32) -> f32 {
  if height >= viewport {
    if top <= 0.0 && top + height >= viewport { top } else { 0.0 }
  } else if top >= 0.0 && top + height <= viewport {
    top
  } else if top < 0.0 {
    0.0
  } else {
    viewport - height
  }
}

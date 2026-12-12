//! Index-anchored virtualized scrolling containers (`ListViewBuilder`, `GridView`) that only
//! mount, measure, lay out, and paint items inside the visible viewport plus an overscan margin.
//!
//! Both fixed-height (`item_extent: 48.0`) and arbitrary variable-height (omit `item_extent`)
//! rows are supported. Jumping or animating to distant indices (`jump_to_index`,
//! `animate_to_index`) renders only the visible window around the target — never intermediate
//! items.

use std::rc::Rc;

use anymap3::AnyMap;

use crate::anchor_scroll::AnchorConfig;
use crate::anim::ValueBuilder;
use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Offset, Rect, Size};
use crate::scroll::ScrollController;
use crate::{Axis, Context, Element, NodeCx, Padding, PointerEvent, Widget};

#[derive(Clone)]
struct VirtualScrollScope {
  controller: ScrollController,
}

#[derive(Default)]
struct VirtualScrollState {
  scope: Option<VirtualScrollScope>,
  region_id: Option<u64>,
}

// ---------------------------------------------------------------------------
// ListViewBuilder (Tier 2 lazy index-anchored virtualized list)
// ---------------------------------------------------------------------------

/// A virtualized vertically scrolling list (Flutter's `ListView.builder`).
///
/// Only items intersecting the visible viewport (plus `overscan` rows on each side) are
/// constructed, mounted, laid out, and painted, keeping large lists (10k–100k+ rows) O(visible).
///
/// Supports both uniform rows (`item_extent: 48.0`) and arbitrary variable-height rows (omit
/// `item_extent`, optionally providing `estimated_item_extent` for initial scrollbar sizing).
/// Programmatic `ScrollController::jump_to_index` and `animate_to_index` anchor directly to the
/// target index without measuring or rendering skipped items.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct ListViewBuilder {
  /// Total number of logical rows in the list.
  pub item_count: usize,
  /// Optional fixed logical height per row. Omit for variable-height rows measured on demand.
  #[widget(optional)]
  pub item_extent: Option<f32>,
  /// Optional initial average row height estimate for variable-height lists (defaults to `48.0`).
  #[widget(optional)]
  pub estimated_item_extent: Option<f32>,
  /// Builder called only for currently visible row indices (`0..item_count`).
  pub item_builder: ValueBuilder<usize>,
  #[widget(optional)]
  pub padding: Padding,
  #[widget(optional)]
  pub spacing: f32,
  /// Extra rows mounted above and below the viewport (defaults to `3`).
  #[widget(optional)]
  pub overscan: Option<usize>,
  /// External scroll offset override (in logical pixels). Unset: managed internally or via `controller`.
  #[widget(optional)]
  pub scroll_offset: Option<f32>,
  /// Optional shared scroll controller (e.g. for attaching a [`crate::Scrollbar`]).
  #[widget(optional)]
  pub controller: Option<ScrollController>,
}

impl ListViewBuilder {
  fn anchor_config(&self) -> AnchorConfig {
    AnchorConfig {
      item_count: self.item_count,
      cross_axis_count: 1,
      fixed_extent: self.item_extent.map(|h| h.max(1.0)),
      estimated_extent: self.estimated_item_extent.map(|h| h.max(1.0)),
      padding_start: self.padding.top,
      padding_end: self.padding.bottom,
      spacing: self.spacing.max(0.0),
      overscan: self.overscan.unwrap_or(3),
    }
  }
}

impl Element for ListViewBuilder {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<VirtualScrollState>();
    let scope = state
      .borrow_mut()
      .scope
      .get_or_insert_with(|| VirtualScrollScope {
        controller: self.controller.clone().unwrap_or_default(),
      })
      .clone();
    let scope = if let Some(ext) = &self.controller {
      VirtualScrollScope { controller: ext.clone() }
    } else {
      scope
    };
    let mut map = AnyMap::new();
    map.insert(Rc::new(scope));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(VirtualListBody { list: self.clone() }))
  }
}

struct VirtualListBody {
  list: ListViewBuilder,
}

impl Element for VirtualListBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let scope = context.read::<VirtualScrollScope>();
    // Subscribe ONLY to `WindowSpec` so sub-item scrolling does not re-run `item_builder`.
    let spec = scope.controller.sync_anchor(self.list.anchor_config(), self.list.scroll_offset);
    let mut slices = Vec::with_capacity(if spec.outgoing_window.is_some() { 2 } else { 1 });

    if let Some((out_first, out_end)) = spec.outgoing_window {
      let mut items = Vec::with_capacity(out_end.saturating_sub(out_first));
      for idx in out_first..out_end {
        items.push(self.list.item_builder.call(idx).with_key(idx));
      }
      slices.push(
        Widget::from(VirtualListSlice {
          list: self.list.clone(),
          controller: scope.controller.clone(),
          first_row: out_first,
          is_outgoing: true,
          items,
        })
        .with_key((spec.active_slot ^ 1) as usize),
      );
    }

    let (first, end) = spec.active_window;
    let mut items = Vec::with_capacity(end.saturating_sub(first));
    for idx in first..end {
      items.push(self.list.item_builder.call(idx).with_key(idx));
    }
    slices.push(
      Widget::from(VirtualListSlice {
        list: self.list.clone(),
        controller: scope.controller.clone(),
        first_row: first,
        is_outgoing: false,
        items,
      })
      .with_key(spec.active_slot as usize),
    );

    Some(Widget::from(VirtualListHost {
      list: self.list.clone(),
      controller: scope.controller.clone(),
      slices,
    }))
  }
}

struct VirtualListHost {
  list: ListViewBuilder,
  controller: ScrollController,
  slices: Vec<Widget>,
}

impl Element for VirtualListHost {
  fn children(&self) -> Vec<Widget> {
    self.slices.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let width = if constraints.has_bounded_width() { constraints.max_width } else { 400.0 };
    let est_content = self.controller.content_extent();
    let size = constraints.constrain(Size::new(
      width,
      if constraints.has_bounded_height() { constraints.max_height } else { est_content },
    ));
    let tight = Constraints::tight(size);
    // Lay out active slice last or first — `size.height` is passed directly to both slices.
    for i in (0..cx.child_count()).rev() {
      cx.layout_child(i, tight);
      cx.place_child(i, Offset::ZERO);
    }
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let state = cx.state::<VirtualScrollState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    if self.list.scroll_offset.is_none() {
      if self.controller.is_animating() {
        cx.request_repaint();
      }
      let ctrl = self.controller.clone();
      cx.register_pointer(
        id,
        Rc::new(move |ev: &PointerEvent, _r: Rect| ctrl.handle_pointer(ev, Axis::Vertical)),
      );
    }
    cx.paint_clipped(rect, |cx| cx.paint_children());
  }

  fn is_relayout_boundary(&self, constraints: Constraints) -> bool {
    constraints.has_bounded_width() && constraints.has_bounded_height()
  }
}

struct VirtualListSlice {
  list: ListViewBuilder,
  controller: ScrollController,
  first_row: usize,
  is_outgoing: bool,
  items: Vec<Widget>,
}

impl Element for VirtualListSlice {
  fn children(&self) -> Vec<Widget> {
    self.items.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.biggest();
    let child_w = (size.width - self.list.padding.horizontal()).max(0.0);
    let max_h = self.list.item_extent.map_or(f32::INFINITY, |h| h.max(1.0));
    let child_c =
      Constraints { min_width: 0.0, max_width: child_w, min_height: 0.0, max_height: max_h };

    let count = cx.child_count();
    let mut heights = Vec::with_capacity(count);
    for i in 0..count {
      let measured = cx.layout_child(i, child_c);
      let h = self.list.item_extent.map_or(measured.height.max(1.0), |fixed| fixed.max(1.0));
      heights.push(h);
    }

    let ys =
      self.controller.layout_anchor_slice(self.first_row, &heights, size.height, self.is_outgoing);
    for (i, &y) in ys.iter().enumerate() {
      cx.place_child(i, Offset::new(self.list.padding.left, y));
    }
    size
  }

  fn is_relayout_boundary(&self, constraints: Constraints) -> bool {
    constraints.has_bounded_width() && constraints.has_bounded_height()
  }
}

// ---------------------------------------------------------------------------
// GridView (Tier 2 lazy index-anchored virtualized multi-column grid)
// ---------------------------------------------------------------------------

/// A virtualized multi-column scrollable grid (Flutter's `GridView.builder`).
///
/// Only rows intersecting the visible viewport (plus `overscan`) are built, laid out, and painted.
/// Supports both uniform cell height (`item_extent: 50.0`) and variable row height (omit
/// `item_extent`; each row takes the tallest measured cell in that row).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct GridView {
  /// Total number of logical cells in the grid.
  pub item_count: usize,
  /// Number of columns per row (clamped to `>= 1`).
  pub cross_axis_count: usize,
  /// Optional fixed logical height of each cell/row. Omit for variable row heights.
  #[widget(optional)]
  pub item_extent: Option<f32>,
  /// Optional initial row height estimate for variable-height grids (defaults to `48.0`).
  #[widget(optional)]
  pub estimated_item_extent: Option<f32>,
  /// Builder called only for currently visible cell indices (`0..item_count`).
  pub item_builder: ValueBuilder<usize>,
  #[widget(optional)]
  pub padding: Padding,
  /// Vertical gap between rows.
  #[widget(optional)]
  pub main_axis_spacing: f32,
  /// Horizontal gap between columns.
  #[widget(optional)]
  pub cross_axis_spacing: f32,
  /// Extra rows mounted above and below the viewport (defaults to `2`).
  #[widget(optional)]
  pub overscan: Option<usize>,
  /// Optional shared scroll controller (e.g. for attaching a [`crate::Scrollbar`]).
  #[widget(optional)]
  pub controller: Option<ScrollController>,
}

impl GridView {
  fn cols(&self) -> usize {
    self.cross_axis_count.max(1)
  }

  fn anchor_config(&self) -> AnchorConfig {
    AnchorConfig {
      item_count: self.item_count,
      cross_axis_count: self.cols(),
      fixed_extent: self.item_extent.map(|h| h.max(1.0)),
      estimated_extent: self.estimated_item_extent.map(|h| h.max(1.0)),
      padding_start: self.padding.top,
      padding_end: self.padding.bottom,
      spacing: self.main_axis_spacing.max(0.0),
      overscan: self.overscan.unwrap_or(2),
    }
  }
}

impl Element for GridView {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<VirtualScrollState>();
    let scope = state
      .borrow_mut()
      .scope
      .get_or_insert_with(|| VirtualScrollScope {
        controller: self.controller.clone().unwrap_or_default(),
      })
      .clone();
    let scope = if let Some(ext) = &self.controller {
      VirtualScrollScope { controller: ext.clone() }
    } else {
      scope
    };
    let mut map = AnyMap::new();
    map.insert(Rc::new(scope));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(VirtualGridBody { grid: self.clone() }))
  }
}

struct VirtualGridBody {
  grid: GridView,
}

impl Element for VirtualGridBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let scope = context.read::<VirtualScrollScope>();
    let spec = scope.controller.sync_anchor(self.grid.anchor_config(), None);
    let cols = self.grid.cols();
    let mut slices = Vec::with_capacity(if spec.outgoing_window.is_some() { 2 } else { 1 });

    if let Some((out_first_row, out_end_row)) = spec.outgoing_window {
      let first_idx = out_first_row * cols;
      let end_idx = (out_end_row * cols).min(self.grid.item_count);
      let mut items = Vec::with_capacity(end_idx.saturating_sub(first_idx));
      for idx in first_idx..end_idx {
        items.push(self.grid.item_builder.call(idx).with_key(idx));
      }
      slices.push(
        Widget::from(VirtualGridSlice {
          grid: self.grid.clone(),
          controller: scope.controller.clone(),
          first_row: out_first_row,
          row_count: out_end_row.saturating_sub(out_first_row),
          is_outgoing: true,
          items,
        })
        .with_key((spec.active_slot ^ 1) as usize),
      );
    }

    let (first_row, end_row) = spec.active_window;
    let first_idx = first_row * cols;
    let end_idx = (end_row * cols).min(self.grid.item_count);
    let mut items = Vec::with_capacity(end_idx.saturating_sub(first_idx));
    for idx in first_idx..end_idx {
      items.push(self.grid.item_builder.call(idx).with_key(idx));
    }
    slices.push(
      Widget::from(VirtualGridSlice {
        grid: self.grid.clone(),
        controller: scope.controller.clone(),
        first_row,
        row_count: end_row.saturating_sub(first_row),
        is_outgoing: false,
        items,
      })
      .with_key(spec.active_slot as usize),
    );

    Some(Widget::from(VirtualGridHost { controller: scope.controller.clone(), slices }))
  }
}

struct VirtualGridHost {
  controller: ScrollController,
  slices: Vec<Widget>,
}

impl Element for VirtualGridHost {
  fn children(&self) -> Vec<Widget> {
    self.slices.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let width = if constraints.has_bounded_width() { constraints.max_width } else { 400.0 };
    let est_content = self.controller.content_extent();
    let size = constraints.constrain(Size::new(
      width,
      if constraints.has_bounded_height() { constraints.max_height } else { est_content },
    ));
    let tight = Constraints::tight(size);
    for i in (0..cx.child_count()).rev() {
      cx.layout_child(i, tight);
      cx.place_child(i, Offset::ZERO);
    }
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let state = cx.state::<VirtualScrollState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    if self.controller.is_animating() {
      cx.request_repaint();
    }
    let ctrl = self.controller.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| ctrl.handle_pointer(ev, Axis::Vertical)),
    );
    cx.paint_clipped(rect, |cx| cx.paint_children());
  }

  fn is_relayout_boundary(&self, constraints: Constraints) -> bool {
    constraints.has_bounded_width() && constraints.has_bounded_height()
  }
}

struct VirtualGridSlice {
  grid: GridView,
  controller: ScrollController,
  first_row: usize,
  row_count: usize,
  is_outgoing: bool,
  items: Vec<Widget>,
}

impl Element for VirtualGridSlice {
  fn children(&self) -> Vec<Widget> {
    self.items.clone()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let size = constraints.biggest();
    let cols = self.grid.cols();
    let gap_x = self.grid.cross_axis_spacing.max(0.0);
    let inner_w = (size.width - self.grid.padding.horizontal()).max(0.0);
    let cell_w = ((inner_w - gap_x * cols.saturating_sub(1) as f32) / cols as f32).max(1.0);
    let child_c = match self.grid.item_extent {
      Some(h) => Constraints::tight(Size::new(cell_w, h.max(1.0))),
      None => Constraints {
        min_width: cell_w,
        max_width: cell_w,
        min_height: 0.0,
        max_height: f32::INFINITY,
      },
    };

    let mut row_heights = vec![self.grid.item_extent.map_or(1.0, |h| h.max(1.0)); self.row_count];
    for i in 0..cx.child_count() {
      let measured = cx.layout_child(i, child_c);
      let row_local = i / cols;
      if row_local < row_heights.len() && self.grid.item_extent.is_none() {
        row_heights[row_local] = row_heights[row_local].max(measured.height.max(1.0));
      }
    }

    let row_ys = self.controller.layout_anchor_slice(
      self.first_row,
      &row_heights,
      size.height,
      self.is_outgoing,
    );
    for i in 0..cx.child_count() {
      let row_local = i / cols;
      let col = i % cols;
      let x = self.grid.padding.left + col as f32 * (cell_w + gap_x);
      let y = row_ys.get(row_local).copied().unwrap_or(0.0);
      cx.place_child(i, Offset::new(x, y));
    }
    size
  }

  fn is_relayout_boundary(&self, constraints: Constraints) -> bool {
    constraints.has_bounded_width() && constraints.has_bounded_height()
  }
}

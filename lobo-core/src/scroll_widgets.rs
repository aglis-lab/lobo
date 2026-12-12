//! Scrollable container and scrollbar widgets ([`SingleChildScrollView`], [`Scrollbar`]).

use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Offset, Rect, Renderer, Size};
use crate::scroll::ScrollController;
use crate::{Axis, Element, Padding, PointerEvent, Widget};

#[derive(Default)]
struct SingleScrollState {
  controller: Option<ScrollController>,
  region_id: Option<u64>,
}

/// Scrolls a single child vertically or horizontally with wheel, touch drag, momentum fling,
/// and overscroll bounce (Flutter's `SingleChildScrollView`).
#[derive(Widget)]
#[non_exhaustive]
pub struct SingleChildScrollView {
  /// Scroll direction (`Axis::Vertical` by default).
  #[widget(optional)]
  pub scroll_direction: Axis,
  #[widget(optional)]
  pub padding: Padding,
  #[widget(optional)]
  pub controller: Option<ScrollController>,
  pub child: Widget,
}

impl Element for SingleChildScrollView {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let state = cx.state::<SingleScrollState>();
    let ctrl = self.controller.clone().unwrap_or_else(|| {
      state.borrow_mut().controller.get_or_insert_with(ScrollController::new).clone()
    });

    let inner = constraints.deflate(self.padding);
    let child_c = match self.scroll_direction {
      Axis::Vertical => Constraints {
        min_width: 0.0,
        max_width: inner.max_width,
        min_height: 0.0,
        max_height: f32::INFINITY,
      },
      Axis::Horizontal => Constraints {
        min_width: 0.0,
        max_width: f32::INFINITY,
        min_height: 0.0,
        max_height: inner.max_height,
      },
    };
    let child_size = cx.layout_child(0, child_c);
    let content_w = child_size.width + self.padding.horizontal();
    let content_h = child_size.height + self.padding.vertical();
    let size = constraints.constrain(Size::new(
      if constraints.has_bounded_width() { constraints.max_width } else { content_w },
      if constraints.has_bounded_height() { constraints.max_height } else { content_h },
    ));
    let offset = match self.scroll_direction {
      Axis::Vertical => ctrl.update_metrics(size.height, content_h),
      Axis::Horizontal => ctrl.update_metrics(size.width, content_w),
    };
    let pos = match self.scroll_direction {
      Axis::Vertical => Offset::new(self.padding.left, self.padding.top - offset),
      Axis::Horizontal => Offset::new(self.padding.left - offset, self.padding.top),
    };
    cx.place_child(0, pos);
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let state = cx.state::<SingleScrollState>();
    let (id, ctrl) = {
      let mut st = state.borrow_mut();
      let id = *st.region_id.get_or_insert_with(crate::pointer::alloc_region_id);
      let ctrl = self
        .controller
        .clone()
        .unwrap_or_else(|| st.controller.get_or_insert_with(ScrollController::new).clone());
      (id, ctrl)
    };
    if ctrl.is_animating() {
      cx.request_repaint();
    }
    let axis = self.scroll_direction;
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _rect: Rect| ctrl.handle_pointer(ev, axis)),
    );
    cx.paint_clipped(rect, |cx| cx.paint_children());
  }

  fn is_relayout_boundary(&self, constraints: Constraints) -> bool {
    constraints.has_bounded_width() && constraints.has_bounded_height()
  }
}

#[derive(Default)]
struct ScrollbarState {
  region_id: Option<u64>,
  dragging: bool,
  drag_start_y: f32,
  drag_start_offset: f32,
}

/// Renders a draggable themed scrollbar overlay driven by a [`ScrollController`].
#[derive(Widget)]
#[non_exhaustive]
pub struct Scrollbar {
  pub controller: ScrollController,
  /// Always paint the thumb even when not hovered (default `true`).
  #[widget(optional)]
  pub thumb_visibility: Option<bool>,
  /// Track thickness in logical px (default `8.0`).
  #[widget(optional)]
  pub thickness: f32,
  pub child: Widget,
}

impl Element for Scrollbar {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.paint_children();

    let offset = self.controller.offset();
    let max_off = self.controller.max_scroll_extent();
    let viewport = self.controller.viewport_extent();
    let content = self.controller.content_extent();
    if max_off <= 0.5 || viewport <= 1.0 || content <= viewport {
      return;
    }

    let rect = cx.rect();
    let thickness = if self.thickness > 0.0 { self.thickness } else { 8.0 };
    let margin = 3.0;
    let track_h = (rect.height - margin * 2.0).max(16.0);
    let thumb_h = ((viewport / content) * track_h).clamp(24.0, track_h);
    let travel = (track_h - thumb_h).max(1.0);
    let frac = (offset / max_off).clamp(0.0, 1.0);
    let thumb_y = rect.y + margin + frac * travel;
    let thumb_rect = Rect::new(rect.right() - thickness - margin, thumb_y, thickness, thumb_h);

    let state = cx.state::<ScrollbarState>();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let dragging = state.borrow().dragging;

    let ctrl = self.controller.clone();
    let st_cb = state.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| {
        if let Some(pos) = ev.is_primary_down() {
          if pos.x >= thumb_rect.x - 6.0 && pos.x <= rect.right() {
            let mut st = st_cb.borrow_mut();
            st.dragging = true;
            st.drag_start_y = pos.y;
            st.drag_start_offset = ctrl.peek_offset();
            if !thumb_rect.contains(pos) {
              let f = ((pos.y - rect.y - margin - thumb_h * 0.5) / travel).clamp(0.0, 1.0);
              let next = f * max_off;
              ctrl.jump_to(next);
              st.drag_start_y = pos.y;
              st.drag_start_offset = next;
            }
            return true;
          }
          return false;
        }
        if let Some(pos) = ev.is_move() {
          let st = st_cb.borrow();
          if st.dragging {
            let dy = pos.y - st.drag_start_y;
            let next = (st.drag_start_offset + (dy / travel) * max_off).clamp(0.0, max_off);
            drop(st);
            ctrl.jump_to(next);
            return true;
          }
        }
        if ev.is_primary_up().is_some() || matches!(ev, PointerEvent::TouchCancel { .. }) {
          return std::mem::replace(&mut st_cb.borrow_mut().dragging, false);
        }
        false
      }),
    );

    if self.thumb_visibility.unwrap_or(true) || dragging {
      let s = cx.theme().color_scheme;
      let alpha = if dragging { 0.72 } else { 0.42 };
      cx.renderer.fill_rect(thumb_rect, s.on_surface_variant.with_opacity(alpha), thickness * 0.5);
    }
  }
}

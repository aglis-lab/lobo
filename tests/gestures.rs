use std::cell::RefCell;
use std::rc::Rc;

use lobo::*;

struct Null;

impl Renderer for Null {
  fn size(&self) -> Size {
    Size::new(400.0, 300.0)
  }
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    Size::new(text.chars().count() as f32 * paint.size * 0.5, paint.size)
  }
  fn clear(&mut self, _: Color) {}
  fn fill_rect(&mut self, _: Rect, _: Color, _: f32) {}
  fn stroke_rect(&mut self, _: Rect, _: Border, _: f32) {}
  fn draw_line(&mut self, _: Offset, _: Offset, _: Color, _: f32) {}
  fn fill_circle(&mut self, _: Offset, _: f32, _: Color) {}
  fn stroke_circle(&mut self, _: Offset, _: f32, _: Border) {}
  fn fill_polygon(&mut self, _: &[Offset], _: Color) {}
  fn fill_path(&mut self, _: &str, _: Offset, _: f32, _: Color) {}
  fn stroke_path(&mut self, _: &str, _: Offset, _: f32, _: Border) {}
  fn draw_text(&mut self, _: Offset, _: &str, _: &TextPaint) {}
  fn push_clip(&mut self, _: Rect) {}
  fn pop_clip(&mut self) {}
}

#[test]
fn gesture_detector_reports_drag_deltas_while_pressed_and_scrolls_over_it() {
  clear_pointer_state();
  let drags = Rc::new(RefCell::new(Vec::new()));
  let scrolls = Rc::new(RefCell::new(Vec::new()));
  let (d, s) = (drags.clone(), scrolls.clone());
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: GestureDetector {
      on_drag: move |delta: Offset| d.borrow_mut().push(delta),
      on_scroll: move |dy: f32| s.borrow_mut().push(dy),
      child: SizedBox { width: 100.0, height: 100.0 },
    },
  });
  let node = Node::mount(app, Context::default());
  node.present(&mut Scene::new(), &mut Null);

  let at = |x: f32, y: f32| Offset::new(x, y);
  let primary = PointerButton::Primary;
  dispatch_pointer(PointerEvent::Move(at(10.0, 10.0))); // hover only
  dispatch_pointer(PointerEvent::Down { pos: at(10.0, 10.0), button: primary });
  dispatch_pointer(PointerEvent::Move(at(15.0, 13.0)));
  dispatch_pointer(PointerEvent::Move(at(200.0, 13.0))); // outside: still dragging
  dispatch_pointer(PointerEvent::Up { pos: at(200.0, 13.0), button: primary });
  dispatch_pointer(PointerEvent::Move(at(30.0, 30.0))); // released
  dispatch_pointer(PointerEvent::Scroll { pos: at(50.0, 50.0), delta_x: 0.0, delta_y: 36.0 });
  dispatch_pointer(PointerEvent::Scroll { pos: at(300.0, 200.0), delta_x: 0.0, delta_y: 12.0 }); // outside

  assert_eq!(*drags.borrow(), vec![at(5.0, 3.0), at(185.0, 0.0)]);
  assert_eq!(*scrolls.borrow(), vec![36.0]);
}

#[test]
fn gesture_detector_reports_a_double_tap_for_two_close_quick_taps() {
  clear_pointer_state();
  let (taps, doubles) = (Rc::new(RefCell::new(0)), Rc::new(RefCell::new(0)));
  let (t, d) = (taps.clone(), doubles.clone());
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: GestureDetector {
      on_tap: move || *t.borrow_mut() += 1,
      on_double_tap: move || *d.borrow_mut() += 1,
      child: SizedBox { width: 100.0, height: 100.0 },
    },
  });
  let node = Node::mount(app, Context::default());
  node.present(&mut Scene::new(), &mut Null);
  let tap = |x: f32| {
    let (pos, button) = (Offset::new(x, 10.0), PointerButton::Primary);
    dispatch_pointer(PointerEvent::Down { pos, button });
    dispatch_pointer(PointerEvent::Up { pos, button });
  };
  tap(10.0);
  tap(12.0); // double
  tap(14.0); // a third tap starts over
  tap(40.0); // too far from the third
  assert_eq!((*taps.borrow(), *doubles.borrow()), (4, 1));
}

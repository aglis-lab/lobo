//! Editor widgets: `ColorPicker` / `ColorWell`, and `TextField` icons in compact fields.

use std::cell::RefCell;
use std::rc::Rc;

use lobo::*;

/// Records where icon glyphs (the icon font) are drawn: `(origin, size)`.
#[derive(Default)]
struct Spy {
  icons: Rc<RefCell<Vec<(Offset, f32)>>>,
  externals: Vec<(ExternalImage, Rect)>,
}

impl Renderer for Spy {
  fn size(&self) -> Size {
    Size::new(400.0, 300.0)
  }
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    Size::new(text.chars().count() as f32 * paint.size * 0.6, paint.size)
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
  fn draw_text(&mut self, origin: Offset, _: &str, paint: &TextPaint) {
    if paint.family == Some(ICON_FONT_FAMILY) {
      self.icons.borrow_mut().push((origin, paint.size));
    }
  }
  fn draw_external(&mut self, image: &ExternalImage, rect: Rect, _: ImageFit) {
    self.externals.push((*image, rect));
  }
  fn push_clip(&mut self, _: Rect) {}
  fn pop_clip(&mut self) {}
}

fn at(x: f32, y: f32) -> Offset {
  Offset::new(x, y)
}

fn frame(root: &Rc<Node>, scene: &mut Scene, spy: &mut Spy) {
  root.update();
  root.present(scene, spy);
}

#[test]
fn text_field_icons_are_centred_in_a_compact_field() {
  clear_pointer_state();
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: SizedBox {
      width: 200.0,
      height: 24.0,
      child: TextField {
        controller: Signal::new(String::new()),
        prefix_icon: Some(Icons::SEARCH),
        suffix_icon: Some(Icons::CLOSE),
      },
    },
  });
  let root = Node::mount(app, Context::default());
  let mut spy = Spy::default();
  frame(&root, &mut Scene::new(), &mut spy);
  let icons = spy.icons.borrow();
  assert_eq!(icons.len(), 2);
  for &(origin, size) in icons.iter() {
    assert!(size <= 18.0, "shrunk to fit: {size}");
    assert!((origin.y + size / 2.0 - 12.0).abs() < 0.5, "centred: {origin:?} {size}");
  }
}

#[test]
fn color_picker_drags_set_saturation_value_hue_and_alpha() {
  clear_pointer_state();
  let value = Signal::new(Color::RED);
  let app =
    ui!(Align { alignment: Alignment::TOP_LEFT, child: ColorPicker { value: value.clone() } });
  let root = Node::mount(app, Context::default());
  let (mut scene, mut spy) = (Scene::new(), Spy::default());
  frame(&root, &mut scene, &mut spy);
  let drag = |from: Offset, to: Offset| {
    dispatch_pointer(PointerEvent::Down { pos: from, button: PointerButton::Primary });
    dispatch_pointer(PointerEvent::Move(to));
    dispatch_pointer(PointerEvent::Up { pos: to, button: PointerButton::Primary });
  };
  // Square is 200 x 120 at the top: bottom-left is black, and stays black past the edge.
  drag(at(100.0, 60.0), at(-50.0, 500.0));
  assert_eq!(value.peek(), Color::BLACK);
  // Top-right is the full hue; the hue bar (y 128..140) at a third is green.
  drag(at(199.0, 0.0), at(400.0, -50.0));
  drag(at(200.0 / 3.0, 134.0), at(200.0 / 3.0, 134.0));
  assert_eq!(value.peek(), Color::rgb(0, 255, 0));
  // Alpha bar (y 148..160) at the middle.
  drag(at(100.0, 154.0), at(100.0, 154.0));
  assert_eq!(value.peek().a, 128);
  frame(&root, &mut scene, &mut spy);
}

#[test]
fn color_well_opens_a_picker_that_edits_its_value() {
  clear_pointer_state();
  let value = Signal::new(Color::BLUE);
  let app =
    ui!(Align { alignment: Alignment::TOP_LEFT, child: ColorWell { value: value.clone() } });
  let root = Node::mount(app, Context::default());
  let (mut scene, mut spy) = (Scene::new(), Spy::default());
  frame(&root, &mut scene, &mut spy);
  let click = |pos: Offset| {
    dispatch_pointer(PointerEvent::Down { pos, button: PointerButton::Primary });
    dispatch_pointer(PointerEvent::Up { pos, button: PointerButton::Primary });
  };
  click(at(10.0, 10.0));
  frame(&root, &mut scene, &mut spy);
  // The popup sits below the 20 px swatch: near its square's bottom-left corner is black.
  click(at(14.0, 20.0 + 4.0 + 4.0 + 8.0 + 119.0));
  let c = value.peek();
  assert!(c.r < 8 && c.g < 8 && c.b < 8, "{c:?} was blue");
}

#[test]
fn external_view_draws_the_app_texture_again_for_each_new_frame() {
  clear_pointer_state();
  let image = Signal::new(ExternalImage::new(320, 180));
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: SizedBox { width: 160.0, height: 90.0, child: ExternalView { image: image.clone() } },
  });
  let root = Node::mount(app, Context::default());
  let (mut scene, mut spy) = (Scene::new(), Spy::default());
  frame(&root, &mut scene, &mut spy);
  frame(&root, &mut scene, &mut spy);
  assert_eq!(spy.externals.len(), 1, "nothing new: no redraw");
  assert_eq!(spy.externals[0].1.size(), Size::new(160.0, 90.0));
  image.set(image.peek().next_frame(320, 180));
  frame(&root, &mut scene, &mut spy);
  assert_eq!(spy.externals.len(), 2);
  assert_eq!(spy.externals[1].0.generation, 1);
}

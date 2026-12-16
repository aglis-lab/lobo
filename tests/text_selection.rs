//! `SelectionArea`: browser-like selection across `Text` widgets.

use std::cell::Cell;
use std::rc::Rc;

use lobo::{
  Column, Context, CrossAxisAlignment, EventKey, FilledButton, GestureDetector, Modifiers, Node,
  Offset, PointerButton, PointerEvent, Rect, Renderer, Row, Scene, SelectionArea, Size, SizedBox,
  Text, TextPaint, TextStyle, clear_pointer_state, clipboard_read, clipboard_write, dispatch_event,
  dispatch_pointer, focus, global_events, keys, reset_clipboard, ui,
};

/// 6 px per character and 16 px per line at size 10.
struct MeasureStub;

impl Renderer for MeasureStub {
  fn size(&self) -> Size {
    Size::new(400.0, 300.0)
  }
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    Size::new(text.chars().count() as f32 * paint.size * 0.6, paint.size * 1.6)
  }
  fn clear(&mut self, _: lobo::Color) {}
  fn fill_rect(&mut self, _: Rect, _: lobo::Color, _: f32) {}
  fn stroke_rect(&mut self, _: Rect, _: lobo::Border, _: f32) {}
  fn draw_line(&mut self, _: Offset, _: Offset, _: lobo::Color, _: f32) {}
  fn fill_circle(&mut self, _: Offset, _: f32, _: lobo::Color) {}
  fn stroke_circle(&mut self, _: Offset, _: f32, _: lobo::Border) {}
  fn fill_polygon(&mut self, _: &[Offset], _: lobo::Color) {}
  fn fill_path(&mut self, _: &str, _: Offset, _: f32, _: lobo::Color) {}
  fn stroke_path(&mut self, _: &str, _: Offset, _: f32, _: lobo::Border) {}
  fn draw_text(&mut self, _: Offset, _: &str, _: &TextPaint) {}
  fn push_clip(&mut self, _: Rect) {}
  fn pop_clip(&mut self) {}
}

fn frame(root: &Rc<Node>, scene: &mut Scene) {
  root.update();
  let _ = root.present(scene, &mut MeasureStub);
}

fn down(x: f32, y: f32) {
  dispatch_pointer(PointerEvent::Down { pos: Offset::new(x, y), button: PointerButton::Primary });
}
fn drag(x: f32, y: f32) {
  dispatch_pointer(PointerEvent::Move(Offset::new(x, y)));
}
fn up(x: f32, y: f32) {
  dispatch_pointer(PointerEvent::Up { pos: Offset::new(x, y), button: PointerButton::Primary });
}
fn copied() -> Option<String> {
  clipboard_write("");
  dispatch_event(&EventKey::with_modifiers('c', Modifiers::META));
  clipboard_read().filter(|s| !s.is_empty())
}

#[test]
fn drag_double_click_select_all_and_copy_across_texts() {
  global_events.clear();
  clear_pointer_state();
  reset_clipboard();
  let taps = Rc::new(Cell::new(0));
  let presses = Rc::new(Cell::new(0));
  let (t, p) = (taps.clone(), presses.clone());
  let small = TextStyle { size: 10.0, ..Default::default() };

  // Rows of 16 px: "alpha beta" + "gamma" at x 70 | a tappable "delta epsilon" |
  // a cut "a long…" | a button.
  let root = Node::mount(
    ui!(SelectionArea {
      child: Column {
        cross_axis_alignment: CrossAxisAlignment::Start,
        children: [
          Row {
            children: [
              Text { text: "alpha beta", style: small.clone() },
              SizedBox { width: 10.0 },
              Text { text: "gamma", style: small.clone() },
            ],
          },
          GestureDetector {
            on_tap: move || t.set(t.get() + 1),
            child: Text { text: "delta epsilon", style: small.clone() },
          },
          SizedBox {
            width: 60.0,
            child: Text { text: "a long name that is cut", style: small.clone(), max_lines: 1 },
          },
          FilledButton { on_pressed: move || p.set(p.get() + 1), child: Text { text: "Go" } },
        ],
      },
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  frame(&root, &mut scene);

  // A drag from the start of "alpha" into the tappable row, past "delta".
  down(1.0, 8.0);
  drag(20.0, 10.0);
  drag(30.0, 24.0);
  up(30.0, 24.0);
  frame(&root, &mut scene);
  assert_eq!(copied().as_deref(), Some("alpha beta\tgamma\ndelta"));
  assert_eq!(taps.get(), 0);

  // A drag that starts on the tappable row selects instead of tapping.
  down(1.0, 24.0);
  drag(30.0, 24.0);
  up(30.0, 24.0);
  frame(&root, &mut scene);
  assert_eq!(copied().as_deref(), Some("delta"));
  assert_eq!(taps.get(), 0);

  // A click on it still taps.
  down(40.0, 24.0);
  up(40.0, 24.0);
  frame(&root, &mut scene);
  assert_eq!(taps.get(), 1);

  // Double click: the word.
  for _ in 0..2 {
    down(80.0, 8.0);
    up(80.0, 8.0);
  }
  frame(&root, &mut scene);
  assert_eq!(copied().as_deref(), Some("gamma"));

  // Select all copies the cut text in full.
  dispatch_event(&EventKey::with_modifiers('a', Modifiers::META));
  frame(&root, &mut scene);
  assert_eq!(
    copied().as_deref(),
    Some("alpha beta\tgamma\ndelta epsilon\na long name that is cut\nGo")
  );

  // Escape clears it; a click in empty space leaves nothing selected either.
  dispatch_event(&EventKey::new(keys::ESCAPE));
  frame(&root, &mut scene);
  assert_eq!(copied(), None);

  // The button keeps its press.
  dispatch_event(&EventKey::new(keys::TAB));
  frame(&root, &mut scene);
  let button = focus::current_rect().expect("the button is focusable");
  let c = button.center();
  down(c.x, c.y);
  up(c.x, c.y);
  frame(&root, &mut scene);
  assert_eq!(presses.get(), 1);
}

#[test]
fn text_outside_an_area_or_in_a_disabled_one_is_not_selectable() {
  global_events.clear();
  clear_pointer_state();
  reset_clipboard();
  let root = Node::mount(
    ui!(Column {
      children: [SelectionArea { disabled: true, child: Text { text: "nothing here" } }],
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  down(2.0, 5.0);
  drag(40.0, 5.0);
  up(40.0, 5.0);
  dispatch_event(&EventKey::with_modifiers('a', Modifiers::META));
  assert_eq!(copied(), None);
}

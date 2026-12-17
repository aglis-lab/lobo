//! Game-editor input: secondary / middle button capture, horizontal scroll, physical keys and
//! raw motion under pointer lock (`RawInputListener`), and `Shortcuts`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lobo::*;

struct Stub;

impl Renderer for Stub {
  fn size(&self) -> Size {
    Size::new(400.0, 300.0)
  }
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    Size::new(text.chars().count() as f32 * paint.size * 0.6, paint.size * 1.25)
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

fn at(x: f32, y: f32) -> Offset {
  Offset::new(x, y)
}

fn frame(root: &Rc<Node>, scene: &mut Scene) {
  root.update();
  root.present(scene, &mut Stub);
}

fn reset() {
  global_events.clear();
  clear_pointer_state();
  clear_raw_input_state();
}

fn click(pos: Offset) {
  dispatch_pointer(PointerEvent::Down { pos, button: PointerButton::Primary });
  dispatch_pointer(PointerEvent::Up { pos, button: PointerButton::Primary });
}

fn key(code: &'static str, key: Option<char>, pressed: bool) -> RawInput {
  RawInput::Key(KeyInput { code, key, pressed, repeat: false, modifiers: Modifiers::NONE })
}

#[test]
fn secondary_and_middle_presses_capture_the_pointer_until_release() {
  reset();
  let seen = Rc::new(RefCell::new(Vec::<String>::new()));
  let s = seen.clone();
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: PointerListener {
      on_event: move |ev: &PointerEvent, _: Rect| {
        s.borrow_mut().push(format!("{ev:?}").split([' ', '(']).next().unwrap().to_string());
        true
      },
      child: SizedBox { width: 50.0, height: 50.0 },
    },
  });
  let root = Node::mount(app, Context::default());
  frame(&root, &mut Scene::new());
  for button in [PointerButton::Secondary, PointerButton::Middle] {
    seen.borrow_mut().clear();
    assert!(dispatch_pointer(PointerEvent::Down { pos: at(5.0, 5.0), button }));
    assert!(dispatch_pointer(PointerEvent::Move(at(300.0, 200.0))), "captured outside");
    dispatch_pointer(PointerEvent::Leave);
    assert!(dispatch_pointer(PointerEvent::Up { pos: at(300.0, 200.0), button }));
    assert!(!dispatch_pointer(PointerEvent::Move(at(310.0, 200.0))), "released");
    assert_eq!(*seen.borrow(), ["Down", "Move", "Up"]);
  }
}

#[test]
fn horizontal_scroll_views_take_delta_x_and_vertical_ones_ignore_it() {
  reset();
  let (row, column) = (ScrollController::new(), ScrollController::new());
  let app = ui!(Column {
    children: [
      SizedBox {
        width: 200.0,
        height: 50.0,
        child: SingleChildScrollView {
          scroll_direction: Axis::Horizontal,
          controller: Some(row.clone()),
          child: SizedBox { width: 1000.0, height: 50.0 },
        },
      },
      SizedBox {
        width: 200.0,
        height: 50.0,
        child: SingleChildScrollView {
          controller: Some(column.clone()),
          child: SizedBox { width: 200.0, height: 1000.0 },
        },
      },
    ],
  });
  let root = Node::mount(app, Context::default());
  frame(&root, &mut Scene::new());
  let scroll = |y: f32, delta_x: f32, delta_y: f32| {
    dispatch_pointer(PointerEvent::Scroll { pos: at(10.0, y), delta_x, delta_y })
  };
  assert!(scroll(10.0, 40.0, 0.0));
  assert!(!scroll(60.0, 40.0, 0.0), "a vertical view leaves sideways scrolls alone");
  assert!(scroll(10.0, 0.0, 10.0), "a plain wheel still scrolls a horizontal view");
  assert_eq!((row.peek_offset(), column.peek_offset()), (50.0, 0.0));
}

#[test]
fn raw_keys_go_to_the_focused_listener_and_motion_only_under_pointer_lock() {
  reset();
  let got = Rc::new(RefCell::new(Vec::<RawInput>::new()));
  let g = got.clone();
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: RawInputListener {
      focus_id: "game-view".to_string(),
      on_input: move |input: &RawInput| {
        g.borrow_mut().push(*input);
        true
      },
      child: SizedBox { width: 100.0, height: 100.0 },
    },
  });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  let motion = RawInput::MouseMotion { dx: 3.0, dy: -2.0 };

  assert!(!dispatch_raw_input(&key("KeyW", Some('w'), true)), "not focused yet");
  click(at(10.0, 10.0));
  frame(&root, &mut scene);
  assert!(dispatch_raw_input(&key("KeyW", Some('w'), true)));
  assert!(dispatch_raw_input(&key("KeyW", Some('w'), false)));
  assert!(!dispatch_raw_input(&motion), "no motion without the lock");

  set_pointer_lock(Some("game-view"));
  assert!(dispatch_raw_input(&motion));
  assert!(dispatch_raw_input(&key("Escape", Some(keys::ESCAPE), true)), "Escape unlocks");
  assert_eq!(pointer_lock(), None);
  assert!(!dispatch_raw_input(&motion));
  assert_eq!(got.borrow().len(), 3, "W down, W up, one motion; Escape never reached it");

  set_pointer_lock(Some("gone"));
  assert!(!dispatch_raw_input(&motion));
  assert_eq!(pointer_lock(), None, "a lock nobody holds is released");
}

#[test]
fn plain_key_shortcuts_step_aside_while_typing_and_primary_ones_do_not() {
  reset();
  let (framed, saved) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
  let (f, s) = (framed.clone(), saved.clone());
  let text = Signal::new(String::new());
  let app = ui!(Shortcuts {
    bindings: vec![
      Shortcut::key('f', move || f.set(f.get() + 1)),
      Shortcut::primary('s', move || s.set(s.get() + 1)),
    ],
    child: Column {
      children: [SizedBox {
        width: 200.0,
        height: 40.0,
        child: TextField { controller: text.clone() }
      },],
    },
  });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);

  dispatch_event(&EventKey::new('f'));
  dispatch_event(&EventKey::with_modifiers('S', Modifiers { shift: true, ..Modifiers::NONE }));
  assert_eq!((framed.get(), saved.get()), (1, 0), "Shift+S is not Cmd+S");

  click(at(20.0, 20.0));
  frame(&root, &mut scene);
  assert!(current_ime_request().is_some_and(|r| r.enabled), "the field has the focus");
  dispatch_event(&EventKey::new('f'));
  dispatch_event(&EventKey::with_modifiers('s', Modifiers::META));
  assert_eq!((framed.get(), saved.get()), (1, 1));
  assert_eq!(text.peek(), "f", "the field typed the f");
}

#[test]
fn context_menu_opens_at_the_right_click_and_closes_on_choice_or_outside_press() {
  reset();
  let chosen = Rc::new(RefCell::new(Vec::<String>::new()));
  let c = chosen.clone();
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: ContextMenu {
      items: vec![PopupMenuItem { value: "delete".into(), label: "Delete".into(), icon: None }],
      on_selected: move |v: String| c.borrow_mut().push(v),
      child: SizedBox { width: 200.0, height: 100.0 },
    },
  });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  let right_click = |pos| {
    dispatch_pointer(PointerEvent::Down { pos, button: PointerButton::Secondary });
    dispatch_pointer(PointerEvent::Up { pos, button: PointerButton::Secondary });
  };

  right_click(at(150.0, 60.0));
  frame(&root, &mut scene);
  click(at(250.0, 280.0)); // outside the menu
  frame(&root, &mut scene);
  click(at(170.0, 75.0)); // where the item was: the menu is closed
  frame(&root, &mut scene);
  assert!(chosen.borrow().is_empty());

  right_click(at(150.0, 60.0));
  frame(&root, &mut scene);
  click(at(170.0, 75.0)); // the item, just below and right of the pointer
  frame(&root, &mut scene);
  assert_eq!(*chosen.borrow(), ["delete"]);
}

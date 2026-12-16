//! `Dialog` and `AlertDialog`: one scrim, sizing, scrolling content, and closing by an
//! outside tap or Escape (inside `show_dialog` and on their own).

use std::cell::RefCell;
use std::rc::Rc;

use lobo::{
  AlertDialog, App, Callback, Color, Column, Context, Dialog, EventKey, FilledButton, Node, Offset,
  Overlay, PointerButton, PointerEvent, Positioned, Rect, Renderer, Scene, Size, SizedBox, Stack,
  StackFit, Text, WindowAction, WindowTitleBar, clear_pointer_state, dispatch_event,
  dispatch_pointer, global_events, keys, show_dialog, take_window_action, ui,
};

/// Measures text roughly and records every filled rectangle.
struct Rec {
  size: Size,
  fills: Rc<RefCell<Vec<(Rect, Color, f32)>>>,
}

impl Renderer for Rec {
  fn size(&self) -> Size {
    self.size
  }
  fn measure_text(&self, text: &str, paint: &lobo::TextPaint) -> Size {
    let cw = (paint.size * 0.6).max(6.0);
    Size::new(text.chars().count() as f32 * cw, (paint.size * 1.25).max(16.0))
  }
  fn clear(&mut self, _: Color) {}
  fn fill_rect(&mut self, r: Rect, c: Color, radius: f32) {
    self.fills.borrow_mut().push((r, c, radius));
  }
  fn stroke_rect(&mut self, _: Rect, _: lobo::Border, _: f32) {}
  fn draw_line(&mut self, _: Offset, _: Offset, _: Color, _: f32) {}
  fn fill_circle(&mut self, _: Offset, _: f32, _: Color) {}
  fn stroke_circle(&mut self, _: Offset, _: f32, _: lobo::Border) {}
  fn fill_polygon(&mut self, _: &[Offset], _: Color) {}
  fn fill_path(&mut self, _: &str, _: Offset, _: f32, _: Color) {}
  fn stroke_path(&mut self, _: &str, _: Offset, _: f32, _: lobo::Border) {}
  fn draw_text(&mut self, _: Offset, _: &str, _: &lobo::TextPaint) {}
  fn push_clip(&mut self, _: Rect) {}
  fn pop_clip(&mut self) {}
}

struct CaptureCx(Rc<RefCell<Option<Context>>>, lobo::Widget);
impl lobo::Element for CaptureCx {
  fn build(&self, cx: &Context) -> Option<lobo::Widget> {
    *self.0.borrow_mut() = Some(cx.clone());
    Some(self.1.clone())
  }
}

struct Harness {
  root: Rc<Node>,
  scene: Scene,
  rec: Rec,
  cx: Rc<RefCell<Option<Context>>>,
  /// What the first frame filled.
  first: Vec<(Rect, Color, f32)>,
}

impl Harness {
  fn new(w: f32, h: f32, home: lobo::Widget) -> Harness {
    global_events.clear();
    clear_pointer_state();
    let cx = Rc::new(RefCell::new(None));
    let root = Node::mount(
      ui!(App { home: lobo::Widget::from(CaptureCx(cx.clone(), home)) }),
      Context::default(),
    );
    let mut h = Harness {
      root,
      scene: Scene::new(),
      rec: Rec { size: Size::new(w, h), fills: Rc::default() },
      cx,
      first: Vec::new(),
    };
    h.first = h.frame();
    h
  }

  /// Draws a frame; returns what was filled.
  fn frame(&mut self) -> Vec<(Rect, Color, f32)> {
    self.rec.fills.borrow_mut().clear();
    self.root.update();
    let _ = self.root.present(&mut self.scene, &mut self.rec);
    self.rec.fills.borrow().clone()
  }

  fn cx(&self) -> Context {
    self.cx.borrow().clone().unwrap()
  }

  fn click(&mut self, x: f32, y: f32) {
    let pos = Offset::new(x, y);
    dispatch_pointer(PointerEvent::Down { pos, button: PointerButton::Primary });
    dispatch_pointer(PointerEvent::Up { pos, button: PointerButton::Primary });
    self.frame();
  }

  fn open(&self) -> bool {
    !Overlay::of(&self.cx()).unwrap().is_empty()
  }
}

/// Translucent fills over the whole viewport: scrims.
fn scrims(fills: &[(Rect, Color, f32)], size: Size) -> usize {
  fills
    .iter()
    .filter(|(r, c, _)| r.width >= size.width && r.height >= size.height && c.a > 0 && c.a < 255)
    .count()
}

/// The dialog surface: the 28 px rounded fill.
fn panel(fills: &[(Rect, Color, f32)]) -> Rect {
  fills.iter().rev().find(|(_, c, radius)| *radius == 28.0 && c.a == 255).expect("a dialog panel").0
}

#[test]
fn a_dialog_in_show_dialog_has_one_scrim_stays_open_inside_and_closes_outside_or_on_escape() {
  let size = Size::new(640.0, 480.0);
  let mut h = Harness::new(size.width, size.height, ui!(Text { text: "behind" }));
  let cx = h.cx();
  let open = || {
    show_dialog(&cx, true, |_close: Callback| {
      ui!(Dialog { width: 300.0, child: SizedBox { height: 100.0 } })
    })
    .unwrap()
  };
  let _ = open();
  let fills = h.frame();
  assert!(h.open());
  assert_eq!(scrims(&fills, size), 1, "show_dialog's barrier is the only scrim");
  let p = panel(&fills);
  assert_eq!((p.width, p.height), (300.0, 148.0), "300 wide, child + 24 px padding");
  assert_eq!((p.x, p.y), (170.0, 166.0), "centered");

  h.click(320.0, 240.0);
  assert!(h.open(), "a tap on the dialog keeps it open");
  h.click(10.0, 10.0);
  assert!(!h.open(), "a tap outside closes it");

  let _ = open();
  h.frame();
  dispatch_event(&EventKey::new(keys::ESCAPE));
  h.frame();
  assert!(!h.open(), "Escape closes it");
}

#[test]
fn alert_dialog_content_taller_than_the_window_scrolls_inside_the_margin() {
  let size = Size::new(640.0, 300.0);
  let mut h = Harness::new(size.width, size.height, ui!(Text { text: "behind" }));
  let lines: Vec<lobo::Widget> = (0..40).map(|i| ui!(Text { text: format!("line {i}") })).collect();
  let _ = show_dialog(&h.cx(), true, move |close: Callback| {
    ui!(AlertDialog {
      title: Text { text: "Long" },
      content: Column { children: lines.clone() },
      actions: [lobo::TextButton { on_pressed: move || close.call(), child: Text { text: "OK" } }],
    })
  });
  let p = panel(&h.frame());
  assert!(p.height <= size.height - 48.0, "panel {p:?} fits the window minus the margin");
  assert!(p.y >= 24.0);
  assert_eq!(p.width, 560.0, "default width: as wide as fits, at most 560");
}

#[test]
fn a_dialog_on_its_own_draws_its_scrim_and_calls_on_dismiss() {
  let size = Size::new(640.0, 480.0);
  let dismissed = Rc::new(std::cell::Cell::new(0));
  let d = dismissed.clone();
  let mut h = Harness::new(
    size.width,
    size.height,
    ui!(Stack {
      fit: StackFit::Expand,
      children: [
        Text { text: "behind" },
        Dialog {
          width: 200.0,
          max_height: 120.0,
          on_dismiss: move || d.set(d.get() + 1),
          child: SizedBox { height: 400.0 },
        },
      ],
    }),
  );
  let fills = h.first.clone();
  assert_eq!(scrims(&fills, size), 1, "on its own it draws its scrim");
  let p = panel(&fills);
  assert_eq!((p.width, p.height), (200.0, 120.0), "capped by max_height");
  h.click(320.0, 240.0);
  assert_eq!(dismissed.get(), 0, "a tap on the dialog does not dismiss");
  h.click(5.0, 5.0);
  assert_eq!(dismissed.get(), 1, "a tap outside does");
  dispatch_event(&EventKey::new(keys::ESCAPE));
  assert_eq!(dismissed.get(), 2, "so does Escape");
}

#[test]
fn buttons_in_a_dialog_work_and_buttons_behind_it_do_not() {
  let size = Size::new(640.0, 480.0);
  let behind = Rc::new(std::cell::Cell::new(0));
  let inside = Rc::new(std::cell::Cell::new(0));
  let b = behind.clone();
  // A big button behind where the dialog will be.
  let mut h = Harness::new(
    size.width,
    size.height,
    ui!(Stack {
      fit: StackFit::Expand,
      children: [Positioned {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        child: FilledButton {
          on_pressed: move || b.set(b.get() + 1),
          child: Text { text: "behind" }
        },
      }],
    }),
  );
  h.click(320.0, 240.0);
  assert_eq!(behind.get(), 1, "the button works with no dialog");

  let i = inside.clone();
  let _ = show_dialog(&h.cx(), false, move |_close: Callback| {
    let i = i.clone();
    ui!(Dialog {
      width: 300.0,
      child: Column {
        children: [
          SizedBox { height: 60.0 },
          FilledButton { on_pressed: move || i.set(i.get() + 1), child: Text { text: "inside" } },
        ],
      },
    })
  });
  h.frame();
  // The button: 24 px inside the dialog's left edge, 60 px below its top padding.
  h.click(240.0, 127.0);
  assert_eq!(inside.get(), 1, "a button in the dialog gets its click");
  h.click(450.0, 200.0);
  h.click(10.0, 10.0);
  assert_eq!(behind.get(), 1, "nothing behind the dialog is pressed, in or out of the panel");
  assert!(h.open(), "not dismissible: still open");
}

#[test]
fn a_title_bar_drags_and_zooms_the_window_but_its_buttons_get_their_clicks() {
  let clicks = Rc::new(std::cell::Cell::new(0));
  let c = clicks.clone();
  let mut h = Harness::new(
    640.0,
    480.0,
    ui!(Column {
      children: [WindowTitleBar {
        height: 36.0,
        child: lobo::Row {
          children: [FilledButton {
            on_pressed: move || c.set(c.get() + 1),
            child: Text { text: "Go" }
          }],
        },
      }],
    }),
  );
  let _ = take_window_action();
  h.click(12.0, 18.0);
  assert_eq!(clicks.get(), 1);
  assert_eq!(take_window_action(), WindowAction::default(), "a button press moves nothing");
  h.click(400.0, 18.0);
  assert_eq!(take_window_action(), WindowAction { drag: true, zoom: false });
  h.click(400.0, 18.0);
  assert_eq!(take_window_action(), WindowAction { drag: false, zoom: true }, "double-click zooms");
  h.click(400.0, 300.0);
  assert_eq!(take_window_action(), WindowAction::default(), "below the bar is not the bar");
}

#[test]
fn a_title_bar_built_before_the_window_exists_makes_room_once_it_does() {
  let mut h = Harness::new(
    640.0,
    480.0,
    ui!(App {
      title_bar: lobo::TitleBarStyle::Transparent,
      home: WindowTitleBar {
        height: 30.0,
        child: lobo::Row {
          children: [FilledButton { on_pressed: || {}, child: Text { text: "Go" } }],
        },
      },
    }),
  );
  let button_x = |fills: &[(Rect, Color, f32)]| {
    fills
      .iter()
      .find(|(r, c, radius)| *radius > 0.0 && c.a == 255 && r.width < 200.0)
      .map(|f| f.0.x)
  };
  let before = button_x(&h.first).expect("the button");
  assert_eq!(before, 0.0);
  // The host creates the window after the first build.
  lobo::set_title_bar_hosted(true);
  let after = button_x(&h.frame());
  lobo::set_title_bar_hosted(false);
  let room = if cfg!(target_os = "macos") { 78.0 } else { 0.0 };
  assert_eq!(after.unwrap_or(before), room, "the bar rebuilt with room for the window buttons");
}

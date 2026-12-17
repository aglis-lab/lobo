use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use lobo::anim::Curve;
use lobo::{
  AppBar, Column, Container, Context, Element, EventKey, FilledButton, Form, FormController,
  GridView, ImeEvent, ListView, ListViewBuilder, MediaQuery, MediaQueryData, Modifiers, Node,
  Offset, Padding, PointerButton, PointerEvent, PointerId, Rect, Renderer, SafeArea, Scaffold,
  Scene, ScrollAlignment, ScrollController, Scrollbar, Signal, SingleChildScrollView, Size,
  SizedBox, Text, TextField, TextFieldVariant, TextInputType, TextPaint, Widget,
  clear_pointer_state, clipboard_read, current_ime_request, dispatch_event, dispatch_ime,
  dispatch_pointer, focus, global_events, keys, reset_clipboard, set_host_media_query, ui,
};

struct MeasureStub(Size);

impl Renderer for MeasureStub {
  fn size(&self) -> Size {
    self.0
  }
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    let char_w = (paint.size * 0.6).max(6.0);
    Size::new(text.chars().count() as f32 * char_w, (paint.size * 1.25).max(16.0))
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

fn present_once(root: &Rc<Node>, scene: &mut Scene, backend: &mut MeasureStub) {
  root.update();
  let _ = root.present(scene, backend);
}

#[test]
fn textfield_caret_selection_clipboard_multiline_and_ime() {
  global_events.clear();
  clear_pointer_state();
  reset_clipboard();

  let ctrl = Signal::new(String::from("hello world"));
  let submitted = Rc::new(Cell::new(0usize));
  let sub_clone = submitted.clone();
  let root = Node::mount(
    ui!(TextField {
      controller: ctrl.clone(),
      max_lines: 4,
      min_lines: 3,
      input_type: TextInputType::Multiline,
      on_submitted: move |_: String| sub_clone.set(sub_clone.get() + 1),
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(400.0, 200.0));
  present_once(&root, &mut scene, &mut backend);

  // Click to focus & verify IME request is reported.
  assert!(dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(300.0, 20.0),
    button: PointerButton::Primary,
  }));
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(300.0, 20.0),
    button: PointerButton::Primary,
  });
  present_once(&root, &mut scene, &mut backend);
  let ime = current_ime_request().expect("focused TextField must expose IME request");
  assert!(ime.enabled);
  assert_eq!(ime.input_type, TextInputType::Multiline);

  // Select word "world" with Alt+Shift+Left, copy, paste at start.
  dispatch_event(&EventKey::with_modifiers(
    keys::LEFT,
    Modifiers { alt: true, shift: true, ..Modifiers::NONE },
  ));
  dispatch_event(&EventKey::with_modifiers('c', Modifiers::META));
  assert_eq!(clipboard_read().as_deref(), Some("world"));

  dispatch_event(&EventKey::new(keys::HOME));
  dispatch_event(&EventKey::with_modifiers('v', Modifiers::META));
  assert_eq!(ctrl.peek(), "worldhello world");

  // Enter inserts newline in multi-line field (doesn't submit).
  dispatch_event(&EventKey::new(keys::END));
  dispatch_event(&EventKey::new(keys::ENTER));
  assert_eq!(ctrl.peek(), "worldhello world\n");
  assert_eq!(submitted.get(), 0);

  // IME preedit + commit inserts composed CJK text cleanly.
  assert!(dispatch_ime(ImeEvent::Preedit("にほん".into(), Some((0, 9)))));
  present_once(&root, &mut scene, &mut backend);
  assert!(dispatch_ime(ImeEvent::Commit("日本".into())));
  assert_eq!(ctrl.peek(), "worldhello world\n日本");

  // Ctrl/Cmd+Enter submits multi-line field.
  dispatch_event(&EventKey::with_modifiers(keys::ENTER, Modifiers::META));
  assert_eq!(submitted.get(), 1);
}

#[test]
fn form_validation_runs_field_validators_and_resets() {
  global_events.clear();
  clear_pointer_state();

  let form = FormController::new();
  let email = Signal::new(String::new());
  let root = Node::mount(
    ui!(Form {
      controller: form.clone(),
      child: TextField {
        controller: email.clone(),
        label: "Email",
        validator: |v: &str| {
          if v.contains('@') { None } else { Some("Valid email required".to_string()) }
        },
      },
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(320.0, 120.0));
  present_once(&root, &mut scene, &mut backend);

  assert!(!form.validate(), "empty email should fail validation");
  present_once(&root, &mut scene, &mut backend);

  email.set("dev@example.org".into());
  assert!(form.validate(), "valid email should pass validation");
  form.reset();
}

#[test]
fn touch_tap_activates_button_while_touch_drag_scrolls_listview_without_clicking() {
  global_events.clear();
  clear_pointer_state();

  let clicks = Rc::new(Cell::new(0usize));
  let scroll_ctrl = ScrollController::new();
  let mut items = Vec::new();
  for i in 0..20 {
    let c = clicks.clone();
    items.push(ui!(FilledButton {
      on_pressed: move || c.set(c.get() + 1),
      child: Text { text: format!("Row {i}") },
    }));
  }

  let root = Node::mount(
    ui!(Scrollbar {
      controller: scroll_ctrl.clone(),
      child: ListView { controller: scroll_ctrl.clone(), spacing: 8.0, children: items },
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(300.0, 200.0));
  present_once(&root, &mut scene, &mut backend);

  // 1. Short touch tap (< 8dp) on first button activates it.
  let finger = PointerId(1);
  dispatch_pointer(PointerEvent::TouchDown { id: finger, pos: Offset::new(40.0, 20.0) });
  dispatch_pointer(PointerEvent::TouchMove { id: finger, pos: Offset::new(40.0, 22.0) });
  dispatch_pointer(PointerEvent::TouchUp { id: finger, pos: Offset::new(40.0, 22.0) });
  assert_eq!(clicks.get(), 1, "short touch tap should click the button");
  assert!(scroll_ctrl.peek_offset().abs() < 0.1);

  // 2. Vertical drag (> 8dp touch slop) starting on the same button scrolls instead of clicking.
  let finger2 = PointerId(2);
  dispatch_pointer(PointerEvent::TouchDown { id: finger2, pos: Offset::new(40.0, 120.0) });
  dispatch_pointer(PointerEvent::TouchMove { id: finger2, pos: Offset::new(40.0, 60.0) });
  dispatch_pointer(PointerEvent::TouchUp { id: finger2, pos: Offset::new(40.0, 60.0) });
  present_once(&root, &mut scene, &mut backend);
  assert_eq!(clicks.get(), 1, "drag past touch slop must cancel button activation");
  assert!(
    scroll_ctrl.peek_offset() > 30.0,
    "touch drag should scroll ListView (got {})",
    scroll_ctrl.peek_offset()
  );

  // 3. Scrollbar thumb drag updates scroll offset.
  let before = scroll_ctrl.peek_offset();
  dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(294.0, 150.0),
    button: PointerButton::Primary,
  });
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(294.0, 150.0),
    button: PointerButton::Primary,
  });
  assert!(
    (scroll_ctrl.peek_offset() - before).abs() > 1.0,
    "clicking scrollbar track should jump offset"
  );
}

#[test]
fn single_child_scroll_view_scrolls_tall_content() {
  global_events.clear();
  clear_pointer_state();

  let ctrl = ScrollController::new();
  let root = Node::mount(
    ui!(SingleChildScrollView {
      controller: ctrl.clone(),
      child: SizedBox { height: 1000.0, width: 200.0 },
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(200.0, 200.0));
  present_once(&root, &mut scene, &mut backend);

  assert_eq!(ctrl.max_scroll_extent(), 800.0);
  assert!(dispatch_pointer(PointerEvent::Scroll {
    pos: Offset::new(50.0, 50.0),
    delta_x: 0.0,
    delta_y: 120.0
  }));
  assert_eq!(ctrl.peek_offset(), 120.0);
}

#[test]
fn safe_area_and_scaffold_respect_media_query_insets_and_keyboard() {
  global_events.clear();
  clear_pointer_state();
  set_host_media_query(MediaQueryData {
    size: Size::new(390.0, 844.0),
    device_pixel_ratio: 3.0,
    padding: Padding { left: 0.0, top: 47.0, right: 0.0, bottom: 34.0 },
    view_insets: Padding { left: 0.0, top: 0.0, right: 0.0, bottom: 300.0 },
    dark_mode: false,
    accessible_navigation: false,
    disable_animations: false,
  });

  // 1. SafeArea insets its child by top=47, bottom=34.
  struct Probe {
    out: Rc<Cell<Rect>>,
  }
  impl Element for Probe {
    fn paint(&self, cx: &mut lobo::PaintCx) {
      self.out.set(cx.rect());
    }
  }
  let safe_rect = Rc::new(Cell::new(Rect::ZERO));
  let root = Node::mount(
    ui!(SafeArea { child: Widget::from(Probe { out: safe_rect.clone() }) }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(390.0, 844.0));
  present_once(&root, &mut scene, &mut backend);
  assert_eq!(safe_rect.get().y, 47.0);
  assert!((safe_rect.get().height - (844.0 - 47.0 - 34.0)).abs() < 0.5);

  // 2. Scaffold offsets AppBar below safe top and shrinks body above keyboard view_insets.bottom.
  let body_rect = Rc::new(Cell::new(Rect::ZERO));
  let scaffold = Node::mount(
    ui!(Scaffold {
      app_bar: AppBar { title: Text { text: "Mobile" } },
      body: Widget::from(Probe { out: body_rect.clone() }),
    }),
    Context::default(),
  );
  let mut scene2 = Scene::new();
  present_once(&scaffold, &mut scene2, &mut backend);
  assert_eq!(body_rect.get().y, 47.0 + 64.0, "AppBar should sit below top safe area");
  assert!(
    (body_rect.get().bottom() - (844.0 - 300.0)).abs() < 0.5,
    "Body bottom should avoid soft keyboard inset (got {})",
    body_rect.get().bottom()
  );

  // 3. Explicit MediaQuery scope overrides host values for its subtree.
  let observed_dpr = Rc::new(Cell::new(0.0f32));
  let dpr_clone = observed_dpr.clone();
  struct MqReader(Rc<Cell<f32>>);
  impl Element for MqReader {
    fn build(&self, context: &Context) -> Option<Widget> {
      self.0.set(MediaQuery::of(context).device_pixel_ratio);
      Some(ui!(Column { children: [Container {}] }))
    }
  }
  let mq_override = MediaQueryData { device_pixel_ratio: 2.5, ..MediaQueryData::default() };
  let _mq_root = Node::mount(
    ui!(MediaQuery { data: mq_override, child: Widget::from(MqReader(dpr_clone)) }),
    Context::default(),
  );
  assert_eq!(observed_dpr.get(), 2.5);

  // Clean up host MediaQuery for other tests.
  set_host_media_query(MediaQueryData::default());
  let _ = focus::current_rect();
}

#[test]
fn listview_builder_100k_jump_to_index_alignments_and_deferred_target() {
  global_events.clear();
  clear_pointer_state();

  let ctrl = ScrollController::new();
  // Queue a jump before the widget is mounted or laid out.
  assert!(ctrl.jump_to_index(50_000, ScrollAlignment::Start));
  assert_eq!(ctrl.item_offset(50_000, ScrollAlignment::Start), None);

  let built: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
  let built_cb = built.clone();
  let root = Node::mount(
    ui!(ListViewBuilder {
      controller: ctrl.clone(),
      item_count: 100_000usize,
      item_extent: 40.0,
      spacing: 10.0,
      padding: Padding::symmetric(0.0, 20.0),
      item_builder: move |idx| {
        built_cb.borrow_mut().push(idx);
        ui!(Text { text: format!("Item {idx}") })
      },
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(320.0, 200.0));

  // First frame lays out, computes metrics, and resolves the queued pending_index target.
  present_once(&root, &mut scene, &mut backend);
  let stride = 50.0;
  let expected_50k = 20.0 + 50_000.0 * stride;
  assert!((ctrl.peek_offset() - expected_50k).abs() < 0.5);

  // Next frame rebuilds the virtual window around index 50,000 without touching all 100k items.
  built.borrow_mut().clear();
  present_once(&root, &mut scene, &mut backend);
  assert!(built.borrow().contains(&50_000), "target item 50,000 must be built");
  assert!(
    built.borrow().len() < 30,
    "virtualized build should stay small, got {}",
    built.borrow().len()
  );

  // Center, End, Fraction alignments on index 10,000.
  let top_10k = 20.0 + 10_000.0 * stride;
  assert!(ctrl.jump_to_index(10_000, ScrollAlignment::Center));
  assert!((ctrl.peek_offset() - (top_10k - (200.0 - 40.0) * 0.5)).abs() < 0.5);

  assert!(ctrl.jump_to_index(10_000, ScrollAlignment::End));
  assert!((ctrl.peek_offset() - (top_10k + 40.0 - 200.0)).abs() < 0.5);

  assert!(ctrl.jump_to_index(10_000, ScrollAlignment::Fraction(0.25)));
  let at_quarter = ctrl.peek_offset();
  assert!((at_quarter - (top_10k - (200.0 - 40.0) * 0.25)).abs() < 0.5);

  // Nearest: already fully visible item 10,001 is a no-op.
  assert!(ctrl.jump_to_index(10_001, ScrollAlignment::Nearest));
  assert!((ctrl.peek_offset() - at_quarter).abs() < 0.5);

  // Nearest: item below viewport scrolls just enough so its bottom hits viewport bottom.
  assert!(ctrl.jump_to_index(10_010, ScrollAlignment::Nearest));
  let end_10010 = 20.0 + 10_010.0 * stride + 40.0 - 200.0;
  assert!((ctrl.peek_offset() - end_10010).abs() < 0.5);

  // Nearest: item above viewport scrolls just enough so its top hits viewport top.
  assert!(ctrl.jump_to_index(9_990, ScrollAlignment::Nearest));
  let start_9990 = 20.0 + 9_990.0 * stride;
  assert!((ctrl.peek_offset() - start_9990).abs() < 0.5);

  // Clamping at boundaries and out-of-bounds rejection.
  assert!(ctrl.jump_to_index(0, ScrollAlignment::End));
  assert_eq!(ctrl.peek_offset(), 0.0);
  assert!(ctrl.jump_to_index(99_999, ScrollAlignment::Start));
  assert!((ctrl.peek_offset() - ctrl.max_scroll_extent()).abs() < 0.5);
  assert!(!ctrl.jump_to_index(100_000, ScrollAlignment::Start));
  assert_eq!(ctrl.item_offset(100_000, ScrollAlignment::Start), None);
}

#[test]
fn gridview_and_variable_height_listview_jump_to_index() {
  global_events.clear();
  clear_pointer_state();

  // 1. Multi-column GridView (4 columns): item 102 is on row 25 (102 / 4).
  let grid_ctrl = ScrollController::new();
  let grid_built: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
  let grid_cb = grid_built.clone();
  let grid_root = Node::mount(
    ui!(GridView {
      controller: grid_ctrl.clone(),
      item_count: 1_000usize,
      cross_axis_count: 4usize,
      item_extent: 50.0,
      main_axis_spacing: 10.0,
      padding: Padding::all(12.0),
      item_builder: move |idx| {
        grid_cb.borrow_mut().push(idx);
        ui!(Text { text: format!("Cell {idx}") })
      },
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(400.0, 200.0));
  present_once(&grid_root, &mut scene, &mut backend);

  assert!(grid_ctrl.jump_to_index(102, ScrollAlignment::Start));
  let row25_top = 12.0 + 25.0 * 60.0;
  assert!((grid_ctrl.peek_offset() - row25_top).abs() < 0.5);

  grid_built.borrow_mut().clear();
  present_once(&grid_root, &mut scene, &mut backend);
  assert!(grid_built.borrow().contains(&102));
  assert!(grid_built.borrow().len() < 60);

  assert!(grid_ctrl.jump_to_index(102, ScrollAlignment::Center));
  assert!((grid_ctrl.peek_offset() - (row25_top - (200.0 - 50.0) * 0.5)).abs() < 0.5);
  assert!(!grid_ctrl.jump_to_index(1_000, ScrollAlignment::Start));

  // 2. Variable-height ListView (including a tall item taller than the 200px viewport).
  let heights = [30.0, 80.0, 40.0, 120.0, 50.0, 260.0, 40.0, 60.0, 90.0, 70.0];
  let list_ctrl = ScrollController::new();
  let children: Vec<Widget> =
    heights.iter().map(|&h| ui!(SizedBox { width: 280.0, height: h })).collect();
  let list_root = Node::mount(
    ui!(ListView {
      controller: list_ctrl.clone(),
      padding: Padding::all(8.0),
      spacing: 10.0,
      children,
    }),
    Context::default(),
  );
  let mut list_scene = Scene::new();
  let mut list_backend = MeasureStub(Size::new(300.0, 200.0));
  present_once(&list_root, &mut list_scene, &mut list_backend);

  // Prefix tops: idx 0=8, 1=48, 2=138, 3=188, 4=318, 5=378 (h=260), 6=648...
  assert!(list_ctrl.jump_to_index(3, ScrollAlignment::Start));
  assert!((list_ctrl.peek_offset() - 188.0).abs() < 0.5);

  assert!(list_ctrl.jump_to_index(3, ScrollAlignment::End));
  assert!((list_ctrl.peek_offset() - (188.0 + 120.0 - 200.0)).abs() < 0.5);

  // Tall item (idx 5, h=260 > viewport=200) with Nearest aligns its top cleanly.
  assert!(list_ctrl.jump_to_index(5, ScrollAlignment::Nearest));
  assert!((list_ctrl.peek_offset() - 378.0).abs() < 0.5);
  assert!(!list_ctrl.jump_to_index(heights.len(), ScrollAlignment::Start));
}

#[test]
fn scroll_controller_animate_to_and_animate_to_index_progress_settle_and_cancel() {
  global_events.clear();
  clear_pointer_state();
  lobo::anim::set_enabled(true);

  let ctrl = ScrollController::new();
  let root = Node::mount(
    ui!(ListViewBuilder {
      controller: ctrl.clone(),
      item_count: 500usize,
      item_extent: 40.0,
      item_builder: |idx| ui!(Text { text: format!("Row {idx}") }),
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(300.0, 200.0));
  present_once(&root, &mut scene, &mut backend);

  // 1. Animated scroll to index 100 (offset 4000.0) over 40ms progresses and settles cleanly.
  assert!(ctrl.animate_to_index(100, ScrollAlignment::Start, 40.0, Curve::Linear));
  assert!(ctrl.is_animating());

  std::thread::sleep(Duration::from_millis(15));
  present_once(&root, &mut scene, &mut backend);
  let mid = ctrl.peek_offset();
  assert!(mid > 100.0 && mid < 4000.0, "expected mid-animation offset, got {mid}");

  std::thread::sleep(Duration::from_millis(45));
  present_once(&root, &mut scene, &mut backend);
  assert!((ctrl.peek_offset() - 4000.0).abs() < 0.5, "should settle at 4000.0");
  assert!(!ctrl.is_animating());

  // 2. User wheel scroll cancels an in-flight programmatic animation.
  ctrl.animate_to(0.0, 200.0, Curve::EaseOut);
  assert!(ctrl.is_animating());
  assert!(dispatch_pointer(PointerEvent::Scroll {
    pos: Offset::new(100.0, 100.0),
    delta_x: 0.0,
    delta_y: 50.0
  }));
  assert!(!ctrl.is_animating(), "user scroll must cancel programmatic scroll animation");
  let after_wheel = ctrl.peek_offset();
  assert!((after_wheel - 4050.0).abs() < 0.5);
  std::thread::sleep(Duration::from_millis(20));
  present_once(&root, &mut scene, &mut backend);
  assert!((ctrl.peek_offset() - after_wheel).abs() < 0.5);

  // 3. Animations disabled snaps immediately without scheduling frames.
  lobo::anim::set_enabled(false);
  assert!(ctrl.animate_to_index(10, ScrollAlignment::Start, 250.0, Curve::FastOutSlowIn));
  assert!(!ctrl.is_animating());
  assert!((ctrl.peek_offset() - 400.0).abs() < 0.5);
  lobo::anim::set_enabled(true);
}

#[test]
fn variable_height_100k_listview_builder_only_renders_needed_items() {
  global_events.clear();
  clear_pointer_state();
  lobo::anim::set_enabled(true);

  fn row_height(idx: usize) -> f32 {
    24.0 + ((idx * 37) % 180) as f32
  }

  struct SizedProbe {
    idx: usize,
    height: f32,
    rects: Rc<RefCell<std::collections::HashMap<usize, Rect>>>,
  }
  impl Element for SizedProbe {
    fn layout(&self, _cx: &mut lobo::LayoutCx, constraints: lobo::Constraints) -> Size {
      constraints.constrain(Size::new(constraints.max_width, self.height))
    }
    fn paint(&self, cx: &mut lobo::PaintCx) {
      self.rects.borrow_mut().insert(self.idx, cx.rect());
    }
  }

  let ctrl = ScrollController::new();
  let built: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
  let rects: Rc<RefCell<std::collections::HashMap<usize, Rect>>> =
    Rc::new(RefCell::new(std::collections::HashMap::new()));
  let built_cb = built.clone();
  let rects_cb = rects.clone();

  let root = Node::mount(
    ui!(ListViewBuilder {
      controller: ctrl.clone(),
      item_count: 100_000usize,
      spacing: 8.0,
      overscan: 2usize,
      item_builder: move |idx| {
        built_cb.borrow_mut().push(idx);
        Widget::from(SizedProbe { idx, height: row_height(idx), rects: rects_cb.clone() })
      },
    }),
    Context::default(),
  );

  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(360.0, 240.0));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);

  // 1. Initial mount renders only visible prefix around index 0 at real variable heights.
  assert!(
    built.borrow().iter().all(|&i| i < 30),
    "initial mount built distant rows: {:?}",
    *built.borrow()
  );
  let r0 = rects.borrow()[&0];
  let r1 = rects.borrow()[&1];
  assert!((r0.y - 0.0).abs() < 0.5);
  assert!((r0.height - row_height(0)).abs() < 0.5);
  assert!((r1.y - (r0.height + 8.0)).abs() < 0.5);
  assert!((r1.height - row_height(1)).abs() < 0.5);

  // 2. Jump directly from 0 -> 1000 (Start): NEVER build intermediate items 30..980.
  built.borrow_mut().clear();
  rects.borrow_mut().clear();
  assert!(ctrl.jump_to_index(1000, ScrollAlignment::Start));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);

  assert!(
    built.borrow().iter().all(|&i| (980..=1020).contains(&i)),
    "jump 0->1000 must only build around 1000, built: {:?}",
    *built.borrow()
  );
  let r1000 = rects.borrow()[&1000];
  let r1001 = rects.borrow()[&1001];
  assert!((r1000.y - 0.0).abs() < 0.5, "Start alignment y={}", r1000.y);
  assert!((r1000.height - row_height(1000)).abs() < 0.5);
  assert!((r1001.y - (r1000.bottom() + 8.0)).abs() < 0.5);

  // 3. Center and End alignments use item 1000's REAL measured height.
  built.borrow_mut().clear();
  rects.borrow_mut().clear();
  assert!(ctrl.jump_to_index(1000, ScrollAlignment::Center));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  let r1000_c = rects.borrow()[&1000];
  let expected_center_y = (240.0 - row_height(1000)) * 0.5;
  assert!(
    (r1000_c.y - expected_center_y).abs() < 0.5,
    "Center alignment expected y={expected_center_y}, got {}",
    r1000_c.y
  );

  rects.borrow_mut().clear();
  assert!(ctrl.jump_to_index(1000, ScrollAlignment::End));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  let r1000_e = rects.borrow()[&1000];
  assert!(
    (r1000_e.bottom() - 240.0).abs() < 0.5,
    "End alignment expected bottom=240.0, got {}",
    r1000_e.bottom()
  );

  // 4. Sub-item wheel scroll repositions children with ZERO `item_builder` rebuilds.
  assert!(ctrl.jump_to_index(1000, ScrollAlignment::Start));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  built.borrow_mut().clear();
  rects.borrow_mut().clear();
  assert!(dispatch_pointer(PointerEvent::Scroll {
    pos: Offset::new(100.0, 100.0),
    delta_x: 0.0,
    delta_y: 10.0
  }));
  present_once(&root, &mut scene, &mut backend);
  assert!(
    built.borrow().is_empty(),
    "sub-item scroll must not re-run item_builder: {:?}",
    *built.borrow()
  );
  assert!((rects.borrow()[&1000].y - (-10.0)).abs() < 0.5);

  // 5. Scrolling UP into previously unmeasured variable-height items keeps item 1000 anchored.
  assert!(dispatch_pointer(PointerEvent::Scroll {
    pos: Offset::new(100.0, 100.0),
    delta_x: 0.0,
    delta_y: -30.0
  }));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  assert!(
    (rects.borrow()[&1000].y - 20.0).abs() < 0.5,
    "scrolling up past unmeasured rows must not jump item 1000 (got y={})",
    rects.borrow()[&1000].y
  );

  // 6. Distant `animate_to_index(1000 -> 50_000)` cross-slides with ZERO intermediate items built!
  built.borrow_mut().clear();
  rects.borrow_mut().clear();
  assert!(ctrl.animate_to_index(50_000, ScrollAlignment::Center, 40.0, Curve::Linear));
  assert!(ctrl.is_animating());
  for _ in 0..4 {
    std::thread::sleep(Duration::from_millis(16));
    present_once(&root, &mut scene, &mut backend);
  }
  assert!(!ctrl.is_animating());
  assert!(
    built.borrow().iter().all(|&i| !(1030..49_970).contains(&i)),
    "distant animate_to_index must NEVER build intermediate rows, built: {:?}",
    *built.borrow()
  );
  let r50k = rects.borrow()[&50_000];
  let expected_50k_y = (240.0 - row_height(50_000)) * 0.5;
  assert!(
    (r50k.y - expected_50k_y).abs() < 0.5,
    "settled 50k Center expected y={expected_50k_y}, got {}",
    r50k.y
  );

  // 7. Jump to the very last item (99,999) clamps cleanly to bottom with zero blank gap.
  built.borrow_mut().clear();
  rects.borrow_mut().clear();
  assert!(ctrl.jump_to_index(99_999, ScrollAlignment::Start));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  assert!(built.borrow().iter().all(|&i| i >= 99_970));
  let r_last = rects.borrow()[&99_999];
  assert!((r_last.bottom() - 240.0).abs() < 0.5, "last row should clamp to viewport bottom");

  // 8. In-view `animate_to_index` scrolls smoothly over real measured heights without cross-slide.
  assert!(ctrl.jump_to_index(1000, ScrollAlignment::Start));
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  built.borrow_mut().clear();
  rects.borrow_mut().clear();
  assert!(ctrl.animate_to_index(1001, ScrollAlignment::Start, 35.0, Curve::Linear));
  assert!(ctrl.is_animating());
  for _ in 0..4 {
    std::thread::sleep(Duration::from_millis(14));
    present_once(&root, &mut scene, &mut backend);
  }
  assert!(!ctrl.is_animating());
  assert!(
    (rects.borrow()[&1001].y - 0.0).abs() < 0.5,
    "in-view animate_to_index(1001, Start) should settle at y=0, got {}",
    rects.borrow()[&1001].y
  );

  // 9. Variable-height GridView measures each row by its tallest cell and skips intermediates.
  let grid_ctrl = ScrollController::new();
  let grid_built: Rc<RefCell<Vec<usize>>> = Rc::new(RefCell::new(Vec::new()));
  let grid_rects: Rc<RefCell<std::collections::HashMap<usize, Rect>>> =
    Rc::new(RefCell::new(std::collections::HashMap::new()));
  let gb_cb = grid_built.clone();
  let gr_cb = grid_rects.clone();
  let grid_root = Node::mount(
    ui!(GridView {
      controller: grid_ctrl.clone(),
      item_count: 9_000usize,
      cross_axis_count: 3usize,
      main_axis_spacing: 6.0,
      overscan: 1usize,
      item_builder: move |idx| {
        gb_cb.borrow_mut().push(idx);
        let h = 30.0 + ((idx % 3) as f32) * 25.0; // col 0=30, col 1=55, col 2=80 -> row height 80
        Widget::from(SizedProbe { idx, height: h, rects: gr_cb.clone() })
      },
    }),
    Context::default(),
  );
  let mut g_scene = Scene::new();
  let mut g_backend = MeasureStub(Size::new(300.0, 200.0));
  present_once(&grid_root, &mut g_scene, &mut g_backend);
  grid_built.borrow_mut().clear();
  grid_rects.borrow_mut().clear();

  // Jump straight to cell 3001 (row 1000): cells 3000..3002 share row 1000 (tallest = 80px).
  assert!(grid_ctrl.jump_to_index(3001, ScrollAlignment::Start));
  present_once(&grid_root, &mut g_scene, &mut g_backend);
  present_once(&grid_root, &mut g_scene, &mut g_backend);
  assert!(grid_built.borrow().iter().all(|&i| (2950..=3050).contains(&i)));
  assert!((grid_rects.borrow()[&3001].y - 0.0).abs() < 0.5);
  assert!((grid_rects.borrow()[&3003].y - 86.0).abs() < 0.5, "next row should sit at 80 + 6 = 86");
}

#[test]
fn clipped_overscan_rows_never_steal_clicks_from_toolbar_jump_and_animate_buttons() {
  global_events.clear();
  clear_pointer_state();
  lobo::anim::set_enabled(true);

  let ctrl = ScrollController::new();
  let row_taps = Rc::new(Cell::new(0usize));
  let jump_1k_rect = Rc::new(Cell::new(Rect::ZERO));
  let anim_50k_rect = Rc::new(Cell::new(Rect::ZERO));
  let jump_0_rect = Rc::new(Cell::new(Rect::ZERO));

  struct RectSpy {
    out: Rc<Cell<Rect>>,
    child: Widget,
  }
  impl Element for RectSpy {
    fn children(&self) -> Vec<Widget> {
      vec![self.child.clone()]
    }
    fn layout(&self, cx: &mut lobo::LayoutCx, c: lobo::Constraints) -> Size {
      cx.layout_stacked(c)
    }
    fn paint(&self, cx: &mut lobo::PaintCx) {
      self.out.set(cx.rect());
      cx.paint_children();
    }
  }

  let c1 = ctrl.clone();
  let c2 = ctrl.clone();
  let c3 = ctrl.clone();
  let taps_cb = row_taps.clone();

  let root = Node::mount(
    ui!(Column {
      children: [
        lobo::Row {
          spacing: 8.0,
          children: [
            Widget::from(RectSpy {
              out: jump_1k_rect.clone(),
              child: ui!(FilledButton {
                on_pressed: move || {
                  c1.jump_to_index(1000, ScrollAlignment::Start);
                },
                child: Text { text: "Jump 1k" },
              }),
            }),
            Widget::from(RectSpy {
              out: anim_50k_rect.clone(),
              child: ui!(FilledButton {
                on_pressed: move || {
                  c2.animate_to_index(50_000, ScrollAlignment::Start, 35.0, Curve::Linear);
                },
                child: Text { text: "Anim 50k" },
              }),
            }),
            Widget::from(RectSpy {
              out: jump_0_rect.clone(),
              child: ui!(FilledButton {
                on_pressed: move || {
                  c3.jump_to_index(0, ScrollAlignment::Start);
                },
                child: Text { text: "Jump 0" },
              }),
            }),
          ],
        },
        lobo::Expanded {
          child: ListViewBuilder {
            controller: ctrl.clone(),
            item_count: 100_000usize,
            overscan: 3usize,
            item_builder: move |_idx| {
              let t = taps_cb.clone();
              ui!(lobo::GestureDetector {
                on_tap: move || t.set(t.get() + 1),
                child: SizedBox { width: 400.0, height: 180.0 },
              })
            },
          },
        },
      ],
    }),
    Context::default(),
  );

  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(500.0, 400.0));
  present_once(&root, &mut scene, &mut backend);

  let click = |r: Rect| {
    let p = Offset::new(r.x + r.width * 0.5, r.y + r.height * 0.5);
    dispatch_pointer(PointerEvent::Down { pos: p, button: PointerButton::Primary });
    dispatch_pointer(PointerEvent::Up { pos: p, button: PointerButton::Primary });
  };

  // 1. Click "Jump 1k" -> overscan rows 997..999 now sit clipped above the list, behind toolbar.
  click(jump_1k_rect.get());
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  assert_eq!(ctrl.anchor_index(), 1000);
  assert_eq!(row_taps.get(), 0);

  // 2. Click "Anim 50k" right over where clipped overscan row 999 sits -> button must still work!
  click(anim_50k_rect.get());
  assert!(ctrl.is_animating(), "Anim 50k button must not be blocked by clipped overscan rows");
  assert_eq!(row_taps.get(), 0, "clipped overscan row must not receive clicks");
  for _ in 0..4 {
    std::thread::sleep(Duration::from_millis(14));
    present_once(&root, &mut scene, &mut backend);
  }
  assert!(!ctrl.is_animating());
  assert_eq!(ctrl.anchor_index(), 50_000);

  // 3. Click "Jump 0" right over clipped overscan rows 49,997..49,999 -> jumps straight back to 0.
  click(jump_0_rect.get());
  present_once(&root, &mut scene, &mut backend);
  present_once(&root, &mut scene, &mut backend);
  assert_eq!(ctrl.anchor_index(), 0);
  assert_eq!(row_taps.get(), 0);

  // 4. Clicking a visible row inside the list viewport still triggers its GestureDetector.
  click(Rect::new(20.0, 120.0, 100.0, 40.0));
  assert_eq!(row_taps.get(), 1);
}

#[test]
fn read_only_plain_textfield_is_selectable_text_sized_to_its_lines() {
  global_events.clear();
  clear_pointer_state();
  reset_clipboard();

  let ctrl = Signal::new(String::from("aaaa bbbb cccc"));
  let root = Node::mount(
    ui!(Column {
      children: [SizedBox {
        width: 50.0,
        child: TextField {
          controller: ctrl.clone(),
          variant: TextFieldVariant::Plain,
          read_only: true,
          font_size: 10.0,
          input_type: TextInputType::Multiline,
          max_lines: 100,
        },
      }],
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  // The stub measures 6 px per character and 16 px per line at size 10.
  let mut backend = MeasureStub(Size::new(400.0, 200.0));
  present_once(&root, &mut scene, &mut backend);

  assert!(dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(5.0, 5.0),
    button: PointerButton::Primary,
  }));
  dispatch_pointer(PointerEvent::Up { pos: Offset::new(5.0, 5.0), button: PointerButton::Primary });
  present_once(&root, &mut scene, &mut backend);
  // Three wrapped lines of 16 px, no box padding.
  let rect = focus::current_rect().expect("the field takes focus on click");
  assert_eq!((rect.width, rect.height), (50.0, 48.0));

  // Typing, pasting, cutting and Enter change nothing; select all + copy works.
  dispatch_event(&EventKey::new('x'));
  dispatch_event(&EventKey::new(keys::ENTER));
  dispatch_event(&EventKey::new(keys::BACKSPACE));
  dispatch_event(&EventKey::with_modifiers('a', Modifiers::META));
  dispatch_event(&EventKey::with_modifiers('x', Modifiers::META));
  dispatch_event(&EventKey::with_modifiers('v', Modifiers::META));
  dispatch_ime(ImeEvent::Commit("typed".into()));
  assert_eq!(ctrl.peek(), "aaaa bbbb cccc");
  assert_eq!(clipboard_read().as_deref(), Some("aaaa bbbb cccc"), "Cmd+X copies only");
  dispatch_event(&EventKey::with_modifiers('c', Modifiers::META));
  assert_eq!(clipboard_read().as_deref(), Some("aaaa bbbb cccc"));

  // Mouse: drag across the first line ("aaaa", 6 px per character) and copy just that.
  dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(0.5, 8.0),
    button: PointerButton::Primary,
  });
  dispatch_pointer(PointerEvent::Move(Offset::new(24.0, 8.0)));
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(24.0, 8.0),
    button: PointerButton::Primary,
  });
  present_once(&root, &mut scene, &mut backend);
  dispatch_event(&EventKey::with_modifiers('c', Modifiers::META));
  assert_eq!(clipboard_read().as_deref(), Some("aaaa"));
}

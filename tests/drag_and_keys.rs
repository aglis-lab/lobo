//! Framework pieces docking builds on: drag sessions with typed payloads and drop-target
//! callbacks (F1, F2), the drag ghost (F3), non-primary buttons (F4), drag cursors (F5),
//! global keys (F6) and layout-only invalidation (F8).

use std::cell::{Cell, RefCell};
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

fn at(x: f32, y: f32) -> Offset {
  Offset::new(x, y)
}

fn frame(root: &Rc<Node>, scene: &mut Scene) {
  root.update();
  root.present(scene, &mut Null);
}

#[derive(Clone, Debug, PartialEq)]
struct Tab(u32);

#[test]
fn drop_targets_see_enter_move_leave_and_drop_of_typed_payloads() {
  clear_pointer_state();
  let log = Rc::new(RefCell::new(Vec::<String>::new()));
  let target = |name: &'static str, accepts_tabs: bool| {
    let (l1, l2, l3, l4) = (log.clone(), log.clone(), log.clone(), log.clone());
    ui!(DragTarget {
      can_accept: move |d: &DragData| accepts_tabs == d.get::<Tab>().is_some(),
      on_enter: move |_: DragData| l1.borrow_mut().push(format!("{name} enter")),
      on_move: move |d: DragData| l2.borrow_mut().push(format!("{name} move {}", d.position().x)),
      on_leave: move || l3.borrow_mut().push(format!("{name} leave")),
      on_drop: move |d: DragData| {
        l4.borrow_mut().push(format!("{name} drop {:?}", d.get::<Tab>()));
      },
      child: SizedBox { width: 100.0, height: 100.0 },
    })
  };
  let app = ui!(Row {
    cross_axis_alignment: CrossAxisAlignment::Start,
    children: [target("a", true), target("b", true), target("strings", false)],
  });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);

  drag::start(Rc::new(Tab(7)), at(10.0, 10.0), None);
  assert!(drag::is_active());
  assert_eq!(current_cursor_icon(), CursorIcon::Grabbing);
  drag::update(at(20.0, 10.0));
  drag::update(at(150.0, 10.0));
  drag::update(at(250.0, 10.0)); // refused: not a string
  drag::set_cursor(CursorIcon::NotAllowed);
  assert_eq!(current_cursor_icon(), CursorIcon::NotAllowed);
  assert!(drag::finish(at(160.0, 10.0)));
  assert!(!drag::is_active());
  assert_eq!(
    *log.borrow(),
    [
      "a enter",
      "a move 10",
      "a move 20",
      "a leave",
      "b enter",
      "b move 150",
      "b leave",
      "b enter",
      "b move 160",
      "b drop Some(Tab(7))",
    ]
  );
  assert_ne!(current_cursor_icon(), CursorIcon::NotAllowed);
  assert!(!drag::finish(at(10.0, 10.0)), "no session");
}

#[test]
fn escape_and_pointer_leave_cancel_a_drag() {
  clear_pointer_state();
  let left = Rc::new(Cell::new(0));
  let dropped = Rc::new(Cell::new(false));
  let (l, d) = (left.clone(), dropped.clone());
  let app = ui!(DragTarget {
    on_leave: move || l.set(l.get() + 1),
    on_drop: move |_: DragData| d.set(true),
    child: SizedBox { width: 100.0, height: 100.0 },
  });
  let root = Node::mount(app, Context::default());
  frame(&root, &mut Scene::new());

  drag::start(Rc::new(Tab(1)), at(10.0, 10.0), None);
  assert_eq!(dispatch_event(&EventKey::new(keys::ESCAPE)), EventResult::Handled);
  assert!(!drag::is_active());
  drag::start(Rc::new(Tab(1)), at(10.0, 10.0), None);
  dispatch_pointer(PointerEvent::Leave);
  assert!(!drag::is_active());
  assert!(!drag::finish(at(10.0, 10.0)));
  assert_eq!(left.get(), 2);
  assert!(!dropped.get());
}

#[test]
fn draggable_starts_past_the_threshold_and_shows_a_ghost_in_the_overlay() {
  clear_pointer_state();
  let started = Rc::new(Cell::new(false));
  let s = started.clone();
  let app = ui!(App {
    home: Align {
      alignment: Alignment::TOP_LEFT,
      child: Draggable {
        data: "card",
        feedback: Text { text: "ghost" },
        on_drag_started: move || s.set(true),
        child: SizedBox { width: 50.0, height: 50.0 },
      },
    },
  });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  dispatch_pointer(PointerEvent::Down { pos: at(10.0, 10.0), button: PointerButton::Primary });
  dispatch_pointer(PointerEvent::Move(at(12.0, 11.0)));
  assert!(!started.get() && !drag::is_active(), "below the threshold");
  dispatch_pointer(PointerEvent::Move(at(30.0, 40.0)));
  assert!(started.get() && drag::is_active());
  frame(&root, &mut scene);
  let mut tree = String::new();
  root.debug_tree(0, &mut tree);
  assert!(tree.contains("DragGhost\n") && tree.contains("Text"), "{tree}");
  dispatch_pointer(PointerEvent::Up { pos: at(30.0, 40.0), button: PointerButton::Primary });
  assert!(!drag::is_active());
}

#[test]
fn middle_and_secondary_presses_reach_pointer_listeners() {
  clear_pointer_state();
  let seen = Rc::new(RefCell::new(Vec::new()));
  let s = seen.clone();
  let app = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: PointerListener {
      on_event: move |ev: &PointerEvent, _: Rect| match ev {
        PointerEvent::Down { button, .. } | PointerEvent::Up { button, .. } => {
          s.borrow_mut().push(*button);
          true
        }
        _ => false,
      },
      child: SizedBox { width: 50.0, height: 50.0 },
    },
  });
  let root = Node::mount(app, Context::default());
  frame(&root, &mut Scene::new());
  for button in [PointerButton::Middle, PointerButton::Secondary] {
    assert!(dispatch_pointer(PointerEvent::Down { pos: at(5.0, 5.0), button }));
    assert!(dispatch_pointer(PointerEvent::Up { pos: at(5.0, 5.0), button }));
  }
  assert!(!dispatch_pointer(PointerEvent::Down {
    pos: at(80.0, 5.0),
    button: PointerButton::Middle
  }));
  use PointerButton::*;
  assert_eq!(*seen.borrow(), [Middle, Middle, Secondary, Secondary]);
}

#[test]
fn ctrl_tab_goes_to_listeners_instead_of_moving_the_focus() {
  global_events.clear();
  let got = Rc::new(Cell::new(false));
  let g = got.clone();
  let app = ui!(InputEvent {
    event: move |e: &EventKey| {
      if e.key == keys::TAB && e.modifiers.ctrl {
        g.set(true);
        e.handle();
      }
    },
    child: SizedBox {},
  });
  let root = Node::mount(app, Context::default());
  frame(&root, &mut Scene::new());
  dispatch_event(&EventKey::with_modifiers(keys::TAB, Modifiers::CTRL));
  assert!(got.get());
  global_events.clear();
}

// ---------------------------------------------------------------------------
// Global keys (F6)
// ---------------------------------------------------------------------------

/// Counts how many times its node was mounted; its state survives only on the same node.
#[derive(Widget)]
struct Stateful {
  mounts: Rc<Cell<u32>>,
}

#[derive(Default)]
struct Visits(u32);

impl Element for Stateful {
  fn attach(&self, cx: &NodeCx) {
    let visits = cx.state::<Visits>();
    let mut v = visits.borrow_mut();
    if v.0 == 0 {
      self.mounts.set(self.mounts.get() + 1);
    }
    v.0 += 1;
  }
}

#[derive(Widget)]
struct Mover {
  left: Signal<bool>,
  shown: Signal<bool>,
  mounts: Rc<Cell<u32>>,
  global: bool,
}

impl Element for Mover {
  fn build(&self, _: &Context) -> Option<Widget> {
    let item = Widget::from(Stateful { mounts: self.mounts.clone() });
    let item = if self.global { item.with_global_key("item") } else { item.with_key("item") };
    let (mut a, mut b) = (vec![ui!(SizedBox {})], vec![ui!(SizedBox {}), ui!(SizedBox {})]);
    if self.shown.get() {
      if self.left.get() { a.push(item) } else { b.insert(0, item) }
    }
    Some(ui!(Row {
      children: [Column { children: a }, Container { child: Column { children: b } }]
    }))
  }
}

#[test]
fn a_global_key_moves_its_node_to_the_new_parent_with_its_state() {
  for global in [true, false] {
    let (left, shown, mounts) = (Signal::new(true), Signal::new(true), Rc::new(Cell::new(0)));
    let app =
      ui!(Mover { left: left.clone(), shown: shown.clone(), mounts: mounts.clone(), global });
    let root = Node::mount(app, Context::default());
    let mut scene = Scene::new();
    frame(&root, &mut scene);
    left.set(false);
    frame(&root, &mut scene);
    left.set(true);
    frame(&root, &mut scene);
    // With a global key the one node moves back and forth; a sibling key can't follow it.
    assert_eq!(mounts.get(), if global { 1 } else { 3 }, "global: {global}");
    shown.set(false);
    frame(&root, &mut scene);
    shown.set(true);
    frame(&root, &mut scene);
    assert_eq!(mounts.get(), if global { 2 } else { 4 }, "removed for a whole pass: unmounted");
  }
}

#[derive(Widget)]
struct Rewrap {
  in_row: Signal<bool>,
  mounts: Rc<Cell<u32>>,
}

impl Element for Rewrap {
  fn build(&self, _: &Context) -> Option<Widget> {
    let item = Widget::from(Stateful { mounts: self.mounts.clone() }).with_global_key("item");
    Some(if self.in_row.get() {
      ui!(Row { children: [item] })
    } else {
      ui!(Column { children: [SizedBox {}, Column { children: [item] }] })
    })
  }
}

#[test]
fn a_global_key_survives_its_old_ancestors_being_unmounted() {
  let (in_row, mounts) = (Signal::new(false), Rc::new(Cell::new(0)));
  let root =
    Node::mount(ui!(Rewrap { in_row: in_row.clone(), mounts: mounts.clone() }), Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  in_row.set(true); // the whole Column subtree holding the item goes
  frame(&root, &mut scene);
  in_row.set(false);
  frame(&root, &mut scene);
  assert_eq!(mounts.get(), 1);
}

// ---------------------------------------------------------------------------
// Layout-only invalidation (F8)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Probe {
  relayout: Option<Relayout>,
}

#[derive(Widget)]
struct Sized {
  width: Rc<Cell<f32>>,
  builds: Rc<Cell<u32>>,
  layouts: Rc<Cell<u32>>,
  handle: Rc<RefCell<Option<Relayout>>>,
}

impl Element for Sized {
  fn attach(&self, cx: &NodeCx) {
    cx.state::<Probe>().borrow_mut().relayout = Some(cx.relayout());
    *self.handle.borrow_mut() = Some(cx.relayout());
  }

  fn children(&self) -> Vec<Widget> {
    self.builds.set(self.builds.get() + 1);
    vec![ui!(SizedBox {})]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    self.layouts.set(self.layouts.get() + 1);
    let w = self.width.get();
    cx.layout_child(0, Constraints::tight(Size::new(w, 10.0)));
    constraints.biggest()
  }

  fn is_relayout_boundary(&self, _: Constraints) -> bool {
    true
  }
}

#[test]
fn relayout_runs_layout_again_without_a_rebuild() {
  let (width, builds, layouts) =
    (Rc::new(Cell::new(10.0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
  let handle = Rc::new(RefCell::new(None));
  let app = ui!(Sized {
    width: width.clone(),
    builds: builds.clone(),
    layouts: layouts.clone(),
    handle: handle.clone()
  });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  assert_eq!((builds.get(), layouts.get()), (1, 1));
  frame(&root, &mut scene);
  assert_eq!(layouts.get(), 1, "clean: no layout");
  width.set(30.0);
  handle.borrow().as_ref().unwrap().mark();
  frame(&root, &mut scene);
  assert_eq!((builds.get(), layouts.get()), (1, 2));
}

// ---------------------------------------------------------------------------
// A custom widget from the public pieces: `PaintCx::listen_pointer` with a cursor, and
// `NodeCx::relayout` to resize without rebuilding.
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ResizerState {
  width: f32,
  drag_from: Option<(f32, f32)>,
  relayout: Option<Relayout>,
}

/// A box whose right edge can be dragged.
#[derive(Widget)]
struct Resizer {
  child: Widget,
  builds: Rc<Cell<u32>>,
}

impl Element for Resizer {
  fn attach(&self, cx: &NodeCx) {
    let state = cx.state::<ResizerState>();
    let mut st = state.borrow_mut();
    st.relayout = Some(cx.relayout());
    if st.width == 0.0 {
      st.width = 100.0;
    }
  }

  fn children(&self) -> Vec<Widget> {
    self.builds.set(self.builds.get() + 1);
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let w = cx.state::<ResizerState>().borrow().width;
    cx.layout_child(0, Constraints::tight(Size::new(w, 50.0)));
    constraints.biggest()
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.paint_children();
    let state = cx.state::<ResizerState>();
    let w = state.borrow().width;
    let r = cx.rect();
    let band = Rect::new(r.x + w - 2.0, r.y, 4.0, 50.0);
    cx.listen_pointer(
      0,
      band,
      Some(CursorIcon::ResizeEw),
      Rc::new(move |ev: &PointerEvent, _| {
        let mut st = state.borrow_mut();
        if let Some(p) = ev.is_primary_down() {
          st.drag_from = Some((p.x, st.width));
        } else if let (Some(p), Some((x0, w0))) = (ev.is_move(), st.drag_from) {
          st.width = (w0 + p.x - x0).max(20.0);
          st.relayout.as_ref().unwrap().mark();
        } else if ev.is_primary_up().is_some() {
          st.drag_from = None;
        } else {
          return false;
        }
        true
      }),
    );
  }

  fn is_relayout_boundary(&self, _: Constraints) -> bool {
    true
  }
}

#[test]
fn a_custom_widget_can_listen_to_pointer_regions_and_relayout_itself() {
  clear_pointer_state();
  let builds = Rc::new(Cell::new(0));
  let root = Node::mount(
    ui!(Resizer { child: ui!(SizedBox {}), builds: builds.clone() }),
    Context::default(),
  );
  let mut scene = Scene::new();
  frame(&root, &mut scene);
  dispatch_pointer(PointerEvent::Move(at(100.0, 10.0)));
  assert_eq!(current_cursor_icon(), CursorIcon::ResizeEw, "the band's cursor");
  dispatch_pointer(PointerEvent::Down { pos: at(100.0, 10.0), button: PointerButton::Primary });
  dispatch_pointer(PointerEvent::Move(at(160.0, 10.0)));
  frame(&root, &mut scene);
  dispatch_pointer(PointerEvent::Up { pos: at(160.0, 10.0), button: PointerButton::Primary });
  frame(&root, &mut scene);
  assert_eq!(builds.get(), 1, "resized by relayout alone");
  dispatch_pointer(PointerEvent::Move(at(161.0, 10.0)));
  assert_eq!(current_cursor_icon(), CursorIcon::ResizeEw, "the band moved with the edge");
}

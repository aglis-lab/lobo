//! Several windows on one UI thread (F7): each engine keeps its own input state, a drag
//! can go from one window to another, and `SecondaryWindow` asks the host for a window.
#![cfg(feature = "cpu")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lobo::*;

fn engine(widget: Widget) -> Engine {
  new_engine(widget, Size::new(300.0, 200.0), 1.0, || {}).expect("engine")
}

fn tick(e: &mut Engine) {
  e.tick(RenderTimings::default());
}

fn tap_target(taps: &Rc<Cell<u32>>) -> Widget {
  let t = taps.clone();
  ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: GestureDetector {
      on_tap: move || t.set(t.get() + 1),
      child: SizedBox { width: 100.0, height: 100.0 },
    },
  })
}

#[test]
fn each_window_hit_tests_and_listens_on_its_own() {
  let (a_taps, b_taps) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
  let mut a = engine(tap_target(&a_taps));
  let keys_b = Rc::new(Cell::new(0));
  let k = keys_b.clone();
  let b_tree =
    ui!(InputEvent { event: move |_: &EventKey| k.set(k.get() + 1), child: tap_target(&b_taps) });
  let mut b = engine(b_tree);
  tick(&mut a);
  tick(&mut b);

  let at = Offset::new(10.0, 10.0);
  for e in [
    PointerEvent::Down { pos: at, button: PointerButton::Primary },
    PointerEvent::Up { pos: at, button: PointerButton::Primary },
  ] {
    a.dispatch_pointer(e);
  }
  assert_eq!((a_taps.get(), b_taps.get()), (1, 0), "only the window under the pointer");
  a.dispatch_key(&EventKey::new('x'));
  assert_eq!(keys_b.get(), 0, "keys go to the focused window's listeners");
  b.dispatch_key(&EventKey::new('x'));
  assert_eq!(keys_b.get(), 1);
  for e in [
    PointerEvent::Down { pos: at, button: PointerButton::Primary },
    PointerEvent::Up { pos: at, button: PointerButton::Primary },
  ] {
    b.dispatch_pointer(e);
  }
  assert_eq!((a_taps.get(), b_taps.get()), (1, 1));
  drop(b);
  // The other window still works after one is closed.
  tick(&mut a);
  for e in [
    PointerEvent::Down { pos: at, button: PointerButton::Primary },
    PointerEvent::Up { pos: at, button: PointerButton::Primary },
  ] {
    a.dispatch_pointer(e);
  }
  assert_eq!(a_taps.get(), 2);
}

#[test]
fn a_drag_started_in_one_window_drops_in_another() {
  let source = ui!(Align {
    alignment: Alignment::TOP_LEFT,
    child: Draggable { data: "asset", child: SizedBox { width: 50.0, height: 50.0 } },
  });
  let dropped = Rc::new(RefCell::new(Vec::new()));
  let d = dropped.clone();
  let target = ui!(DragTarget {
    on_accept: move |s: String| d.borrow_mut().push(s),
    child: SizedBox { width: 300.0, height: 200.0 },
  });
  let (mut a, mut b) = (engine(source), engine(target));
  tick(&mut a);
  tick(&mut b);

  a.dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(10.0, 10.0),
    button: PointerButton::Primary,
  });
  a.dispatch_pointer(PointerEvent::Move(Offset::new(40.0, 40.0)));
  // The pointer left window A (still pressed) and is over window B.
  a.dispatch_pointer(PointerEvent::Leave);
  a.dispatch_pointer(PointerEvent::Move(Offset::new(400.0, 50.0)));
  assert!(b.drag_over(Offset::new(100.0, 50.0)));
  assert!(b.drag_drop(Offset::new(100.0, 50.0)));
  a.dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(400.0, 50.0),
    button: PointerButton::Primary,
  });
  assert_eq!(*dropped.borrow(), ["asset"], "dropped once, in window B");
  assert!(!b.drag_over(Offset::new(100.0, 50.0)), "the drag is over");
}

#[test]
fn secondary_windows_are_requested_while_mounted() {
  let open = Signal::new(true);
  #[derive(Widget)]
  struct Host {
    open: Signal<bool>,
  }
  impl Element for Host {
    fn build(&self, _: &Context) -> Option<Widget> {
      let rect = Rect::new(100.0, 80.0, 400.0, 300.0);
      Some(if self.open.get() {
        ui!(SecondaryWindow { id: 7, title: "Tools", rect, child: Text { text: "tools" } })
      } else {
        ui!(SizedBox {})
      })
    }
  }
  let mut a = engine(ui!(Host { open: open.clone() }));
  tick(&mut a);
  let (v1, windows) = window_requests();
  assert_eq!(windows.len(), 1);
  assert_eq!((windows[0].id, windows[0].title.as_str(), windows[0].rect.x), (7, "Tools", 100.0));
  open.set(false);
  tick(&mut a);
  let (v2, windows) = window_requests();
  assert!(windows.is_empty() && v2 > v1);
}

// ---------------------------------------------------------------------------
// Docking with OS windows (D6)
// ---------------------------------------------------------------------------

mod dock {
  use super::*;
  use lobo::dock::*;

  fn p(s: &str) -> PanelId {
    PanelId::from(s)
  }

  fn controller() -> DockController {
    let mut r = PanelRegistry::new();
    for kind in ["hierarchy", "scene", "inspector"] {
      r = r.panel(PanelDef::new(kind, kind, |_| ui!(SizedBox {})).min_size(Size::new(80.0, 60.0)));
    }
    let mut l = DockLayout::new();
    let (h, s, i) = (l.tabs(["hierarchy"]), l.tabs(["scene"]), l.tabs(["inspector"]));
    let root = l.split(
      Axis::Horizontal,
      [(h, ChildSize::Pixels(200.0)), (s, ChildSize::Fraction(1.0)), (i, ChildSize::Pixels(300.0))],
    );
    l.set_area("main", root);
    DockController::new(Signal::new(l), r)
  }

  fn main_engine(dock: &DockController) -> Engine {
    let e = new_engine(
      ui!(DockArea { controller: dock.clone(), area: "main" }),
      Size::new(1000.0, 600.0),
      1.0,
      || {},
    );
    e.expect("engine")
  }

  #[test]
  fn a_panel_floated_in_a_window_drags_back_onto_the_main_window() {
    set_multi_window_supported(true);
    let dock = controller();
    let mut main = main_engine(&dock);
    tick(&mut main);
    assert!(dock.float_in_window(&p("scene"), DockRect::new(1100.0, 100.0, 400.0, 300.0)));
    tick(&mut main);
    let (_, requests) = window_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].title.as_str(), requests[0].rect.x), ("scene", 1100.0));
    let tree = dock.layout().peek().areas["main"].clone();
    assert!(matches!(tree.floating[0].host, FloatHost::OsWindow { .. }));
    assert!(!main.debug_tree().contains("FloatingFrame"), "not drawn in the main window");

    // The host opens the window with its own engine.
    let window = new_engine(requests[0].child.clone(), Size::new(400.0, 300.0), 1.0, || {});
    let mut window = window.expect("window engine");
    window.set_window_origin(Offset::new(1100.0, 100.0));
    tick(&mut window);
    assert!(window.debug_tree().contains("DockTabs"));

    // Moving the window moves the floating panel.
    (requests[0].on_change.clone().unwrap()).call(Rect::new(1200.0, 150.0, 400.0, 300.0));
    assert_eq!(dock.layout().peek().areas["main"].floating[0].rect.x, 1200.0);

    // Drag its tab out of the window, onto the main window's inspector (the host turns the
    // window's pointer position into the main window's).
    let primary = PointerButton::Primary;
    window.dispatch_pointer(PointerEvent::Down { pos: Offset::new(15.0, 14.0), button: primary });
    window.dispatch_pointer(PointerEvent::Move(Offset::new(30.0, 30.0)));
    tick(&mut window);
    window.dispatch_pointer(PointerEvent::Leave);
    window.dispatch_pointer(PointerEvent::Move(Offset::new(-250.0, 200.0)));
    // The inspector now fills x 201..1000: its centre adds the scene as a tab.
    assert!(main.drag_over(Offset::new(600.0, 300.0)));
    assert!(main.drag_drop(Offset::new(600.0, 300.0)));
    window.dispatch_pointer(PointerEvent::Up { pos: Offset::new(-250.0, 200.0), button: primary });
    let layout = dock.layout().peek();
    let loc = layout.find(&p("scene")).unwrap();
    assert_eq!(loc.floating, None, "docked again");
    assert_eq!(layout.find(&p("inspector")).unwrap().node, loc.node);
    tick(&mut main);
    assert!(window_requests().1.is_empty(), "the window goes");
    set_multi_window_supported(false);
  }

  #[test]
  fn closing_the_window_redocks_and_without_windows_it_floats_inside() {
    set_multi_window_supported(true);
    let dock = controller();
    let mut main = main_engine(&dock);
    dock.float_in_window(&p("scene"), DockRect::new(1100.0, 100.0, 400.0, 300.0));
    tick(&mut main);
    let (_, requests) = window_requests();
    (requests[0].on_close.clone().unwrap()).call();
    tick(&mut main);
    assert_eq!(dock.layout().peek().find(&p("scene")).unwrap().floating, None);
    assert!(window_requests().1.is_empty());

    // On a host without windows (web, mobile) the same layout shows an in-window frame.
    set_multi_window_supported(false);
    dock.float_in_window(&p("scene"), DockRect::new(100.0, 100.0, 400.0, 300.0));
    tick(&mut main);
    assert!(window_requests().1.is_empty());
    assert!(main.debug_tree().contains("FloatingFrame"));
  }
}

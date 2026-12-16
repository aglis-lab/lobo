//! Headless `DockArea` tests: pointer and key sequences in, layouts out (docs/docking.md §12).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use lobo::dock::*;
use lobo::*;

struct Null;

impl Renderer for Null {
  fn size(&self) -> Size {
    Size::new(1000.0, 600.0)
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

/// Counts builds and fresh mounts of each panel's content.
#[derive(Default)]
struct Counts {
  builds: RefCell<HashMap<String, u32>>,
  mounts: RefCell<HashMap<String, u32>>,
}

impl Counts {
  fn builds(&self, p: &str) -> u32 {
    self.builds.borrow().get(p).copied().unwrap_or(0)
  }
  fn mounts(&self, p: &str) -> u32 {
    self.mounts.borrow().get(p).copied().unwrap_or(0)
  }
}

#[derive(Widget)]
struct Content {
  name: String,
  counts: Rc<Counts>,
}

#[derive(Default)]
struct Mounted(bool);

impl Element for Content {
  fn attach(&self, cx: &NodeCx) {
    let state = cx.state::<Mounted>();
    if !std::mem::replace(&mut state.borrow_mut().0, true) {
      *self.counts.mounts.borrow_mut().entry(self.name.clone()).or_default() += 1;
    }
  }

  fn build(&self, _: &Context) -> Option<Widget> {
    *self.counts.builds.borrow_mut().entry(self.name.clone()).or_default() += 1;
    Some(ui!(SizedBox {}))
  }
}

fn p(s: &str) -> PanelId {
  PanelId::from(s)
}

fn registry(counts: &Rc<Counts>) -> PanelRegistry {
  let mut r = PanelRegistry::new();
  for kind in ["hierarchy", "scene", "game", "assets", "console", "inspector"] {
    let counts = counts.clone();
    let def = PanelDef::new(kind, kind, move |cx| {
      ui!(Content { name: cx.id.to_string(), counts: counts.clone() })
    })
    .min_size(Size::new(100.0, 60.0));
    let def = if kind == "inspector" { def.multi_instance(true).closable(false) } else { def };
    r = r.panel(def);
  }
  r
}

/// `H[Px(240) hierarchy, Fr V[.7 scene|game, .3 assets|console], Px(300) inspector]`.
fn editor() -> DockLayout {
  let mut l = DockLayout::new();
  let left = l.tabs(["hierarchy"]);
  let top = l.tabs(["scene", "game"]);
  let bottom = l.tabs(["assets", "console"]);
  let center =
    l.split(Axis::Vertical, [(top, ChildSize::Fraction(0.7)), (bottom, ChildSize::Fraction(0.3))]);
  let right = l.tabs(["inspector"]);
  let root = l.split(
    Axis::Horizontal,
    [
      (left, ChildSize::Pixels(240.0)),
      (center, ChildSize::Fraction(1.0)),
      (right, ChildSize::Pixels(300.0)),
    ],
  );
  l.set_area("main", root);
  l
}

struct Harness {
  root: Rc<Node>,
  scene: Scene,
  dock: DockController,
  counts: Rc<Counts>,
}

impl Harness {
  /// The editor layout in an area starting at `x` (the window is 1000×600).
  fn new(x: f32) -> Self {
    clear_pointer_state();
    global_events.clear();
    let counts = Rc::new(Counts::default());
    let layout = editor();
    let dock =
      DockController::new(Signal::new(layout.clone()), registry(&counts)).preset("Default", layout);
    let app = ui!(Row {
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: [
        SizedBox { width: x },
        Expanded { child: DockArea { controller: dock.clone(), area: "main" } }
      ],
    });
    let root = Node::mount(app, Context::default());
    let mut h = Harness { root, scene: Scene::new(), dock, counts };
    h.frame();
    h
  }

  fn frame(&mut self) {
    for _ in 0..3 {
      self.root.update();
      self.root.present(&mut self.scene, &mut Null);
    }
  }

  fn layout(&self) -> DockLayout {
    self.dock.layout().peek()
  }

  fn group(&self, panel: &str) -> Vec<String> {
    let l = self.layout();
    match l.node(l.find(&p(panel)).unwrap().node) {
      Some(DockNode::Tabs { panels, .. }) => panels.iter().map(|p| p.to_string()).collect(),
      _ => unreachable!(),
    }
  }

  fn shown(&self, panel: &str) -> String {
    let l = self.layout();
    match l.node(l.find(&p(panel)).unwrap().node) {
      Some(DockNode::Tabs { panels, active, .. }) => panels[*active].to_string(),
      _ => unreachable!(),
    }
  }

  fn pointer(&mut self, e: PointerEvent) {
    dispatch_pointer(e);
    self.frame();
  }

  fn press(&mut self, x: f32, y: f32) {
    self.pointer(PointerEvent::Down { pos: Offset::new(x, y), button: PointerButton::Primary });
  }

  fn move_to(&mut self, x: f32, y: f32) {
    self.pointer(PointerEvent::Move(Offset::new(x, y)));
  }

  fn release(&mut self, x: f32, y: f32) {
    self.pointer(PointerEvent::Up { pos: Offset::new(x, y), button: PointerButton::Primary });
  }

  fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
    self.press(from.0, from.1);
    self.move_to(from.0 + 10.0, from.1 + 10.0);
    self.move_to(to.0, to.1);
    self.release(to.0, to.1);
  }

  fn key(&mut self, key: char, modifiers: Modifiers) {
    dispatch_event(&EventKey::with_modifiers(key, modifiers));
    self.frame();
  }
}

// Geometry (window 1000×600, 1 px splitters): hierarchy x 0..240, centre x 241..699,
// inspector x 700..1000; scene|game y 0..419, assets|console y 420..600; tab strips 28 px.
// "scene" (active, with ×) spans x 241..~310 and "game" x ~310..355.
const GAME_TAB: (f32, f32) = (330.0, 14.0);

#[test]
fn only_the_shown_tab_of_each_group_is_built() {
  let h = Harness::new(0.0);
  for shown in ["hierarchy", "scene", "assets", "inspector"] {
    assert_eq!(h.counts.builds(shown), 1, "{shown}");
  }
  assert_eq!(h.counts.builds("game"), 0);
  assert_eq!(h.counts.builds("console"), 0);
  let mut tree = String::new();
  h.root.debug_tree(0, &mut tree);
  assert_eq!(tree.matches("DockTabs").count(), 4, "{tree}");
  assert_eq!(tree.matches("DockSplit").count(), 2);
}

#[test]
fn clicking_a_tab_shows_it_and_dragging_it_never_builds_it_in_the_source() {
  let mut h = Harness::new(0.0);
  h.press(GAME_TAB.0, GAME_TAB.1);
  h.release(GAME_TAB.0, GAME_TAB.1);
  assert_eq!(h.shown("scene"), "game");
  assert_eq!(h.dock.focused(), Some(p("game")));

  let mut h = Harness::new(0.0);
  h.drag(GAME_TAB, (850.0, 300.0)); // inspector's centre: add as a tab
  assert_eq!(h.group("game"), ["inspector", "game"]);
  assert_eq!(h.shown("inspector"), "game");
  assert_eq!(h.shown("scene"), "scene", "the source keeps its shown tab");
  assert_eq!(h.counts.builds("game"), 1, "built once, in its new group");
}

#[test]
fn dropping_on_a_side_zone_splits_and_the_preview_follows_the_pointer() {
  let mut h = Harness::new(0.0);
  h.press(GAME_TAB.0, GAME_TAB.1);
  h.move_to(GAME_TAB.0 + 10.0, GAME_TAB.1 + 10.0);
  h.move_to(960.0, 300.0); // inspector's right zone (outside the area's 24 px edge band)
  assert!(drag::is_active());
  assert_eq!(current_cursor_icon(), CursorIcon::Grabbing);
  h.release(960.0, 300.0);
  let DockNode::Split { children, sizes, .. } = &h.layout().areas["main"].root else { panic!() };
  assert_eq!(children.len(), 4, "a sibling in the root split");
  assert_eq!(children[3].panels(), [&p("game")]);
  assert_eq!(sizes[2], ChildSize::Pixels(150.0));
  assert_eq!(sizes[3], ChildSize::Pixels(150.0));
}

#[test]
fn reordering_inside_the_tab_strip() {
  let mut h = Harness::new(0.0);
  h.drag(GAME_TAB, (243.0, 14.0)); // before "scene"
  assert_eq!(h.group("scene"), ["game", "scene"]);
}

#[test]
fn escape_cancels_a_drag_without_changing_the_layout() {
  let mut h = Harness::new(0.0);
  let before = h.layout();
  h.press(GAME_TAB.0, GAME_TAB.1);
  h.move_to(850.0, 300.0);
  assert!(drag::is_active());
  h.key(keys::ESCAPE, Modifiers::NONE);
  assert!(!drag::is_active());
  h.move_to(860.0, 300.0);
  h.release(860.0, 300.0);
  assert_eq!(h.layout(), before);
  assert_eq!(h.shown("scene"), "scene", "a cancelled drag is not a click");
}

#[test]
fn dropping_outside_every_area_floats_the_panel_and_its_frame_redocks() {
  let mut h = Harness::new(100.0); // the area starts at x = 100
  h.drag((GAME_TAB.0 + 100.0, GAME_TAB.1), (50.0, 300.0));
  let tree = h.layout().areas["main"].clone();
  assert_eq!(tree.floating.len(), 1);
  assert_eq!(tree.floating[0].node.panels(), [&p("game")]);
  let rect = tree.floating[0].rect;
  assert_eq!((rect.x, rect.y), (50.0 - 100.0 - 40.0, 300.0 - 12.0));

  // The frame is clamped into the area at x = 0 (canvas 100). Its title bar is 24 px.
  let frame = tree.floating[0].node.id().unwrap();
  let title = (200.0, rect.y + 10.0);
  // Moving it by the title bar only moves it...
  h.drag(title, (300.0, rect.y + 60.0));
  let moved = h.layout().areas["main"].floating[0].rect;
  assert_eq!(moved.y, rect.y + 50.0);
  assert!(h.layout().node(frame).is_some());
  // ...until it is dropped on a group's docking cross: then its panels re-dock.
  let t = (300.0, moved.y + 10.0);
  h.drag(t, (848.0, 314.0)); // the centre box over the inspector (canvas x 698..998)
  assert!(h.layout().areas["main"].floating.is_empty());
  assert_eq!(h.group("game"), ["inspector", "game"]);
}

#[test]
fn dragging_a_splitter_resizes_without_rebuilding_panels() {
  let mut h = Harness::new(0.0);
  let builds: u32 =
    ["hierarchy", "scene", "assets", "inspector"].iter().map(|k| h.counts.builds(k)).sum();
  h.press(240.5, 300.0); // the splitter after the hierarchy
  for x in [250.0, 270.0, 300.0] {
    h.move_to(x, 300.0);
  }
  let after: u32 =
    ["hierarchy", "scene", "assets", "inspector"].iter().map(|k| h.counts.builds(k)).sum();
  assert_eq!(after, builds, "no panel rebuilds during the drag");
  assert_eq!(h.layout(), editor().clone_with_sizes(&h.layout()), "layout untouched while dragging");
  h.release(300.0, 300.0);
  let DockNode::Split { sizes, .. } = &h.layout().areas["main"].root else { panic!() };
  assert_eq!(sizes[0], ChildSize::Pixels(299.5));
  // A double click resets it to its size in the default preset.
  h.press(299.5 + 0.5, 300.0);
  h.release(300.0, 300.0);
  h.press(300.0, 300.0);
  h.release(300.0, 300.0);
  let DockNode::Split { sizes, .. } = &h.layout().areas["main"].root else { panic!() };
  assert_eq!(sizes[0], ChildSize::Pixels(240.0));
}

trait SameAs {
  fn clone_with_sizes(&self, other: &DockLayout) -> DockLayout;
}

impl SameAs for DockLayout {
  /// `other` itself: the editor layout before any change (only the ids matter).
  fn clone_with_sizes(&self, other: &DockLayout) -> DockLayout {
    let mut l = self.clone();
    l.next_node_id = other.next_node_id;
    l
  }
}

#[test]
fn a_drop_that_leaves_halves_below_their_minimum_is_refused() {
  let mut h = Harness::new(0.0);
  // A 150 px hierarchy can't be split in two 100 px wide halves.
  let root = h.layout().areas["main"].root.id().unwrap();
  let sizes = vec![ChildSize::Pixels(150.0), ChildSize::Fraction(1.0), ChildSize::Pixels(300.0)];
  h.dock.set_sizes(root, sizes);
  h.frame();
  let before = h.layout();
  let game = (GAME_TAB.0 - 90.0, GAME_TAB.1); // the centre moved left by 90 px
  h.press(game.0, game.1);
  h.move_to(game.0 + 10.0, game.1 + 10.0);
  h.move_to(140.0, 300.0); // the hierarchy's right zone
  assert_eq!(current_cursor_icon(), CursorIcon::NotAllowed);
  h.release(140.0, 300.0);
  assert_eq!(h.layout(), before);
}

#[test]
fn middle_click_closes_and_the_close_button_respects_closable() {
  let mut h = Harness::new(0.0);
  h.pointer(PointerEvent::Down {
    pos: Offset::new(GAME_TAB.0, GAME_TAB.1),
    button: PointerButton::Middle,
  });
  assert!(h.layout().find(&p("game")).is_none());
  assert!(!h.dock.close(&p("inspector")), "not closable");
  // Reopening puts it back next to a panel with the same default location.
  h.dock.open("game");
  h.frame();
  assert!(h.layout().find(&p("game")).is_some());
  assert_eq!(h.dock.open_new("inspector"), p("inspector#2"));
  assert_eq!(h.dock.open_new("game"), p("game"), "not multi-instance");
}

#[test]
fn moving_a_panel_keeps_its_state() {
  let mut h = Harness::new(0.0);
  assert_eq!(h.counts.mounts("scene"), 1);
  // Scene goes from the centre group to the inspector's group: a new parent.
  h.drag((260.0, 14.0), (850.0, 300.0));
  assert_eq!(h.group("scene"), ["inspector", "scene"]);
  assert_eq!(h.counts.mounts("scene"), 1, "the content node moved, it was not mounted again");
}

#[test]
fn keyboard_shortcuts_maximize_and_cycle_tabs_of_the_focused_group() {
  let mut h = Harness::new(0.0);
  h.dock.focus("scene");
  h.frame();
  h.key(' ', Modifiers::SHIFT);
  assert_eq!(h.layout().areas["main"].maximized, Some(p("scene")));
  let mut tree = String::new();
  h.root.debug_tree(0, &mut tree);
  assert_eq!(tree.matches("DockTabs").count(), 1, "only the maximized group shows");
  h.key(' ', Modifiers::SHIFT);
  assert_eq!(h.layout().areas["main"].maximized, None);

  h.key(keys::TAB, Modifiers::CTRL);
  assert_eq!(h.shown("scene"), "game");
  assert_eq!(h.dock.focused(), Some(p("game")));
  h.key(keys::BACK_TAB, Modifiers { ctrl: true, shift: true, ..Modifiers::NONE });
  assert_eq!(h.shown("scene"), "scene");
  h.key(keys::PAGE_DOWN, Modifiers::CTRL);
  assert_eq!(h.dock.focused(), Some(p("assets")));
}

#[test]
fn double_clicking_a_tab_toggles_maximize() {
  let mut h = Harness::new(0.0);
  for _ in 0..2 {
    h.press(260.0, 14.0);
    h.release(260.0, 14.0);
  }
  assert_eq!(h.layout().areas["main"].maximized, Some(p("scene")));
}

#[test]
fn the_tab_menu_moves_a_panel_with_the_keyboard() {
  let mut h = Harness::new(0.0);
  h.pointer(PointerEvent::Down {
    pos: Offset::new(GAME_TAB.0, GAME_TAB.1),
    button: PointerButton::Secondary,
  });
  let mut tree = String::new();
  h.root.debug_tree(0, &mut tree);
  assert!(tree.contains("MenuItemButton"), "menu open: {tree}");
  // The menu's first item has the focus; walk down to "Move to…" (Float, Maximize, Move to…
  // after Close and Close All in Group).
  let items = ["Close", "Close Others", "Close All in Group", "Float", "Maximize", "Move to…"];
  for _ in 0..items.iter().position(|i| *i == "Move to…").unwrap() {
    h.key(keys::TAB, Modifiers::NONE);
  }
  h.key(keys::ENTER, Modifiers::NONE);
  // The first target is the first other group in tree order: the hierarchy's.
  h.key(keys::ENTER, Modifiers::NONE);
  assert_eq!(h.group("game"), ["hierarchy", "game"]);
}

#[test]
fn layout_changes_reach_on_layout_changed_and_survive_a_reload() {
  let counts = Rc::new(Counts::default());
  let saved = Rc::new(RefCell::new(String::new()));
  let s = saved.clone();
  let dock = DockController::new(Signal::new(editor()), registry(&counts))
    .on_layout_changed(move |l| *s.borrow_mut() = l.to_json());
  dock.close(&p("console"));
  // No timer outside a runtime: saved at once.
  let reloaded = DockLayout::from_json(&saved.borrow(), |id| registry(&counts).knows(id)).unwrap();
  assert_eq!(reloaded, dock.layout().peek());

  let flushed = Rc::new(Cell::new(0));
  let f = flushed.clone();
  let dock = DockController::new(Signal::new(editor()), registry(&counts))
    .on_layout_changed(move |_| f.set(f.get() + 1));
  dock.activate(&p("game"));
  dock.flush();
  drop(dock);
  assert_eq!(flushed.get(), 1, "nothing left to flush on drop");
}

#[test]
fn presets_load_and_unknown_panels_are_dropped() {
  let counts = Rc::new(Counts::default());
  let mut tall = DockLayout::new();
  let t = tall.tabs(["scene", "plugin-panel"]);
  tall.set_area("main", t);
  let dock = DockController::new(Signal::new(editor()), registry(&counts))
    .preset("Default", editor())
    .preset("Tall", tall);
  assert_eq!(dock.presets(), ["Default", "Tall"]);
  assert!(dock.load_preset("Tall"));
  assert_eq!(dock.layout().peek().panels().count(), 1);
  dock.reset_layout();
  assert_eq!(dock.layout().peek().panels().count(), 6);
  assert!(!dock.load_preset("missing"));
}

#[test]
fn tabs_splitters_panels_and_frames_have_accessibility_roles() {
  let mut h = Harness::new(0.0);
  h.dock.move_panel(
    &p("console"),
    DropTarget::Float { area: "main".into(), rect: DockRect::new(300.0, 100.0, 300.0, 200.0) },
  );
  h.frame();
  let tree = current_accessibility_tree(Size::new(1000.0, 600.0));
  let with = |role: AccessibilityRole| tree.nodes.iter().filter(move |n| n.data.role == role);
  assert_eq!(with(AccessibilityRole::TabList).count(), 5);
  assert_eq!(with(AccessibilityRole::TabPanel).count(), 5);
  let selected: Vec<_> = with(AccessibilityRole::Tab)
    .filter(|n| n.data.selected)
    .map(|n| n.data.label.clone().unwrap())
    .collect();
  assert!(
    selected.contains(&"scene".to_string()) && !selected.contains(&"game".to_string()),
    "{selected:?}"
  );
  let separators: Vec<_> =
    with(AccessibilityRole::Separator).map(|n| n.data.value.clone().unwrap()).collect();
  assert_eq!(separators.len(), 3, "{separators:?}");
  assert!(separators.iter().all(|v| v.ends_with('%')));
  assert_eq!(
    with(AccessibilityRole::Dialog).filter(|n| n.data.label.as_deref() == Some("console")).count(),
    1
  );
}

#[test]
fn a_focused_splitter_moves_with_the_arrow_keys() {
  let mut h = Harness::new(0.0);
  h.press(240.5, 300.0); // focuses the splitter after the hierarchy
  h.release(240.5, 300.0);
  h.key(keys::RIGHT, Modifiers::NONE);
  h.key(keys::RIGHT, Modifiers::NONE);
  let DockNode::Split { sizes, .. } = &h.layout().areas["main"].root else { panic!() };
  assert_eq!(sizes[0], ChildSize::Pixels(260.0));
  h.key(keys::LEFT, Modifiers::NONE);
  let DockNode::Split { sizes, .. } = &h.layout().areas["main"].root else { panic!() };
  assert_eq!(sizes[0], ChildSize::Pixels(250.0));
}

#[test]
fn a_text_field_keeps_its_contents_after_a_move() {
  clear_pointer_state();
  // The field's text lives in a signal its panel makes when it is built (not hoisted):
  // it survives only if the panel's content is moved, never rebuilt.
  let made: Rc<RefCell<Vec<Signal<String>>>> = Rc::default();
  let m = made.clone();
  let registry = PanelRegistry::new()
    .panel(PanelDef::new("notes", "Notes", move |_| {
      let text = Signal::new(String::new());
      m.borrow_mut().push(text.clone());
      ui!(TextField { controller: text })
    }))
    .panel(PanelDef::new("other", "Other", |_| ui!(SizedBox {})));
  let mut l = DockLayout::new();
  let (a, b) = (l.tabs(["notes"]), l.tabs(["other"]));
  let root =
    l.split(Axis::Horizontal, [(a, ChildSize::Fraction(0.5)), (b, ChildSize::Fraction(0.5))]);
  l.set_area("main", root);
  let dock = DockController::new(Signal::new(l), registry);
  let app = ui!(DockArea { controller: dock.clone(), area: "main" });
  let root = Node::mount(app, Context::default());
  let mut scene = Scene::new();
  let mut frame = || {
    for _ in 0..3 {
      root.update();
      root.present(&mut scene, &mut Null);
    }
  };
  frame();
  made.borrow()[0].set("hello".to_string());
  frame();
  let other = dock.layout().peek().find(&p("other")).unwrap().node;
  assert!(dock.move_panel(&p("notes"), DropTarget::Split { node: other, side: Side::Bottom }));
  frame();
  assert_eq!(made.borrow().len(), 1, "the panel was not built again");
  let tree = current_accessibility_tree(Size::new(1000.0, 600.0));
  let field = tree.nodes.iter().find(|n| n.data.role == AccessibilityRole::TextField).unwrap();
  assert_eq!(field.data.value.as_deref(), Some("hello"));
}

/// Filters | Traces | Trace above (Span | Logs), as in a trace viewer.
fn viewer() -> DockLayout {
  let mut l = DockLayout::new();
  let [filters, traces, trace, span, logs] =
    ["hierarchy", "scene", "game", "assets", "console"].map(|k| l.tabs([k]));
  let bottom =
    l.split(Axis::Horizontal, [(span, ChildSize::Pixels(340.0)), (logs, ChildSize::Fraction(1.0))]);
  let right = l
    .split(Axis::Vertical, [(trace, ChildSize::Fraction(1.0)), (bottom, ChildSize::Pixels(300.0))]);
  let root = l.split(
    Axis::Horizontal,
    [
      (filters, ChildSize::Pixels(270.0)),
      (traces, ChildSize::Pixels(380.0)),
      (right, ChildSize::Fraction(1.0)),
    ],
  );
  l.set_area("main", root);
  l
}

/// The panels side by side with `panel`, and their sizes, in its parent split.
fn siblings(l: &DockLayout, panel: &str) -> Vec<(Vec<String>, ChildSize)> {
  fn walk(node: &DockNode, group: NodeId) -> Option<Vec<(Vec<String>, ChildSize)>> {
    let DockNode::Split { children, sizes, .. } = node else { return None };
    if children.iter().any(|c| c.id() == Some(group)) {
      return Some(
        children
          .iter()
          .zip(sizes)
          .map(|(c, s)| (c.panels().iter().map(|p| p.kind.clone()).collect(), *s))
          .collect(),
      );
    }
    children.iter().find_map(|c| walk(c, group))
  }
  let group = l.find(&p(panel)).expect("open").node;
  walk(&l.tree("main").unwrap().root, group).unwrap_or_default()
}

#[test]
fn a_closed_panel_is_restored_where_and_as_big_as_the_default_layout_has_it() {
  let counts = Rc::new(Counts::default());
  let dock =
    DockController::new(Signal::new(viewer()), registry(&counts)).preset("Default", viewer());
  let kinds = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();

  // Back beside its neighbour, at its own size; the neighbour fills the rest again.
  dock.close(&p("assets"));
  dock.restore("assets");
  assert_eq!(
    siblings(&dock.layout().peek(), "assets"),
    [
      (kinds(&["assets"]), ChildSize::Pixels(340.0)),
      (kinds(&["console"]), ChildSize::Fraction(1.0))
    ]
  );
  assert_eq!(
    siblings(&dock.layout().peek(), "game").iter().map(|(_, s)| *s).collect::<Vec<_>>(),
    [ChildSize::Fraction(1.0), ChildSize::Pixels(300.0)],
    "the bottom row keeps its height"
  );

  // An open panel is only shown.
  let before = dock.layout().peek();
  dock.restore("scene");
  assert_eq!(dock.layout().peek(), before);

  // From nothing: the first comes back filling the area, the next beside it.
  for k in ["hierarchy", "scene", "game", "assets", "console"] {
    dock.close(&p(k));
  }
  assert_eq!(dock.layout().peek().panels().count(), 0);
  dock.restore("hierarchy");
  dock.restore("scene");
  assert_eq!(
    siblings(&dock.layout().peek(), "scene"),
    [
      (kinds(&["hierarchy"]), ChildSize::Fraction(1.0)),
      (kinds(&["scene"]), ChildSize::Pixels(380.0))
    ]
  );
  for k in ["game", "assets", "console"] {
    dock.restore(k);
  }
  assert_eq!(dock.layout().peek().panels().count(), 5, "all back");
  let l = dock.layout().peek();
  assert_eq!(siblings(&l, "assets").len(), 2, "span and logs side by side");
  assert!(siblings(&l, "assets").iter().any(|(k, _)| k == &kinds(&["console"])));

  // Logs alone closed: Span had the bottom row to itself; it gets its own width back.
  dock.reset_layout();
  dock.close(&p("console"));
  dock.restore("console");
  assert_eq!(
    siblings(&dock.layout().peek(), "console"),
    [
      (kinds(&["assets"]), ChildSize::Pixels(340.0)),
      (kinds(&["console"]), ChildSize::Fraction(1.0))
    ]
  );
}

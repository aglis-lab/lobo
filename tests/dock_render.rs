//! Docking rendered on the CPU rasterizer: the default layout, the drop preview of each
//! zone, a floating frame and a maximized panel (docs/docking.md §12, golden images).
#![cfg(feature = "embedded-cpu")]

use std::rc::Rc;

use lobo::dock::*;
use lobo::*;
use lobo_renderer_cpu::PixmapRenderer;

const RED: Color = Color::rgb(220, 0, 0);
const GREEN: Color = Color::rgb(0, 200, 0);
const BLUE: Color = Color::rgb(0, 0, 220);

fn theme() -> DockTheme {
  DockTheme {
    tab_height: 28.0,
    title_height: 24.0,
    tab_bar: Color::rgb(30, 30, 30),
    tab_active: Color::rgb(50, 50, 50),
    text: Color::rgb(150, 150, 150),
    text_active: Color::WHITE,
    accent: Color::rgb(255, 0, 255),
    panel: Color::rgb(40, 40, 40),
    splitter: Color::rgb(90, 90, 90),
    drop_preview: Color::rgba(255, 0, 255, 128),
  }
}

struct View {
  root: Rc<Node>,
  scene: Scene,
  canvas: PixmapRenderer,
  dock: DockController,
}

impl View {
  /// `H[Px(200) hierarchy, Fr scene, Px(200) inspector]` on an 800×500 canvas: hierarchy x
  /// 0..200, scene x 201..599, inspector x 600..800, contents below 28 px tab strips.
  fn new() -> Self {
    clear_pointer_state();
    let solid = |c: Color| move |_: &PanelCx| ui!(Container { color: c });
    let registry = PanelRegistry::new()
      .panel(PanelDef::new("hierarchy", "Hierarchy", solid(RED)))
      .panel(PanelDef::new("scene", "Scene", solid(GREEN)))
      .panel(PanelDef::new("inspector", "Inspector", solid(BLUE)));
    let mut l = DockLayout::new();
    let (h, s, i) = (l.tabs(["hierarchy"]), l.tabs(["scene"]), l.tabs(["inspector"]));
    let root = l.split(
      Axis::Horizontal,
      [(h, ChildSize::Pixels(200.0)), (s, ChildSize::Fraction(1.0)), (i, ChildSize::Pixels(200.0))],
    );
    l.set_area("main", root);
    let dock = DockController::new(Signal::new(l), registry);
    let app = ui!(DockArea { controller: dock.clone(), area: "main", theme: theme() });
    let root = Node::mount(app, Context::default());
    let mut v = View { root, scene: Scene::new(), canvas: PixmapRenderer::new(800, 500), dock };
    v.frame();
    v
  }

  fn frame(&mut self) {
    for _ in 0..3 {
      self.root.update();
      self.root.present(&mut self.scene, &mut self.canvas);
    }
  }

  fn px(&self, x: u16, y: u16) -> [u8; 4] {
    self.canvas.pixel(x, y)
  }

  fn is(&self, x: u16, y: u16, c: Color) -> bool {
    let p = self.px(x, y);
    p[0].abs_diff(c.r) < 8 && p[1].abs_diff(c.g) < 8 && p[2].abs_diff(c.b) < 8
  }

  /// Whether the drop preview (translucent magenta) tints the pixel.
  fn tinted(&self, x: u16, y: u16) -> bool {
    let p = self.px(x, y);
    p[0] > 90 && p[2] > 90
  }

  fn pointer(&mut self, e: PointerEvent) {
    dispatch_pointer(e);
    self.frame();
  }
}

#[test]
fn default_layout_renders_each_panel_in_its_group() {
  let v = View::new();
  assert!(v.is(100, 250, RED));
  assert!(v.is(400, 250, GREEN));
  assert!(v.is(700, 250, BLUE));
  assert!(
    v.is(400, 5, Color::rgb(30, 30, 30)),
    "the tab bar behind the scene's tab: {:?}",
    v.px(400, 5)
  );
  assert!(!v.is(200, 250, RED) && !v.is(200, 250, GREEN), "a splitter line between groups");
}

#[test]
fn the_drop_preview_shows_where_each_zone_puts_the_panel() {
  // (pointer, a point inside the preview, a point outside it)
  let zones = [
    ("left", (220.0, 264.0), (250, 264), (550, 264)),
    ("right", (580.0, 264.0), (550, 264), (250, 264)),
    ("top", (400.0, 40.0), (400, 100), (400, 450)),
    ("bottom", (400.0, 460.0), (400, 450), (400, 100)),
    ("centre", (400.0, 264.0), (300, 450), (100, 264)),
  ];
  for (name, at, inside, outside) in zones {
    let mut v = View::new();
    v.pointer(PointerEvent::Down { pos: Offset::new(620.0, 14.0), button: PointerButton::Primary });
    v.pointer(PointerEvent::Move(Offset::new(630.0, 30.0)));
    v.pointer(PointerEvent::Move(Offset::new(at.0, at.1)));
    assert!(v.tinted(inside.0, inside.1), "{name}: {:?} not tinted", inside);
    assert!(!v.tinted(outside.0, outside.1), "{name}: {:?} tinted", outside);
    dispatch_event(&EventKey::new(keys::ESCAPE));
    v.frame();
    assert!(!v.tinted(inside.0, inside.1), "{name}: the preview goes when the drag ends");
    v.pointer(PointerEvent::Up { pos: Offset::new(at.0, at.1), button: PointerButton::Primary });
  }
}

#[test]
fn a_floating_frame_and_a_maximized_panel() {
  let mut v = View::new();
  let rect = DockRect::new(300.0, 150.0, 200.0, 150.0);
  v.dock.move_panel(&PanelId::from("hierarchy"), DropTarget::Float { area: "main".into(), rect });
  v.frame();
  // Title bar 24 px, tab strip 28 px, then the content, above the scene.
  assert!(v.is(400, 250, RED), "{:?}", v.px(400, 250));
  assert!(v.is(400, 120, GREEN), "the scene took the hierarchy's place");
  assert!(v.is(100, 250, GREEN));

  v.dock.toggle_maximize(&PanelId::from("inspector"));
  v.frame();
  assert!(v.is(100, 250, BLUE) && v.is(400, 450, BLUE), "the inspector fills the area");
}

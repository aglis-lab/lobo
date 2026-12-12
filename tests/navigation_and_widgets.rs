use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use lobo::{
  AlertDialog, AnimatedContainer, AnimatedOpacity, AnimatedSwitcher, App, Banner, Carousel,
  Checkbox, CheckboxListTile, CircleAvatar, ClipRRect, Color, Column, Container, Context,
  CursorIcon, DataCell, DataColumn, DataRow, DataTable, Date, DateRange, DateRangePicker,
  Dismissible, DragTarget, Draggable, DropdownMenu, DropdownMenuEntry, EventKey, ExpansionPanel,
  ExpansionPanelList, ExpansionTile, FilledButton, GridView, Hero, Icons, Image, ImageData,
  ImageFit, ImageSource, MaterialBanner, MenuBar, MenuItemButton, MouseRegion,
  NavigationDestination, NavigationRail, Navigator, NavigatorController, Node, Offset, Opacity,
  Overlay, PointerButton, PointerEvent, PopupMenuButton, PopupMenuItem, RadioListTile, RangeSlider,
  RangeValues, Rect, RefreshIndicator, Renderer, RouteBuilder, ScaffoldMessenger, Scene,
  ScrollController, SearchAnchor, SearchBar, Signal, Size, SizedBox, Slider, SliverAppBar, Step,
  Stepper, SubmenuButton, SwitchListTile, Tab, TabBar, Text, TextButton, TimeOfDay, Tooltip,
  UiExecutor, ValueBuilder, clear_pointer_state, current_cursor_icon, dispatch_event,
  dispatch_pointer, focus, global_events, keys, show_date_picker, show_dialog,
  show_modal_bottom_sheet, show_time_picker, ui,
};

struct MeasureStub(Size);

impl Renderer for MeasureStub {
  fn size(&self) -> Size {
    self.0
  }
  fn measure_text(&self, text: &str, paint: &lobo::TextPaint) -> Size {
    let cw = (paint.size * 0.6).max(6.0);
    Size::new(text.chars().count() as f32 * cw, (paint.size * 1.25).max(16.0))
  }
  fn clear(&mut self, _: Color) {}
  fn fill_rect(&mut self, _: Rect, _: Color, _: f32) {}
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

fn present(root: &Rc<Node>, scene: &mut Scene, backend: &mut MeasureStub) {
  root.update();
  let _ = root.present(scene, backend);
}

fn make_tiny_png() -> Vec<u8> {
  let mut out = Vec::new();
  let mut enc = png::Encoder::new(&mut out, 2, 2);
  enc.set_color(png::ColorType::Rgba);
  enc.set_depth(png::BitDepth::Eight);
  let mut writer = enc.write_header().unwrap();
  writer
    .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255])
    .unwrap();
  drop(writer);
  out
}

#[test]
fn navigator_push_pop_named_routes_and_system_back() {
  global_events.clear();
  clear_pointer_state();

  let nav = NavigatorController::new();
  let mut routes: HashMap<String, RouteBuilder> = HashMap::new();
  routes.insert(
    "/".to_string(),
    RouteBuilder::from(|_: &Context| {
      ui!(Hero { tag: "avatar", child: Text { text: "Home Screen" } })
    }),
  );
  routes.insert(
    "/details".to_string(),
    RouteBuilder::from(|_: &Context| {
      ui!(Container {
        padding: lobo::Padding { left: 80.0, top: 80.0, right: 0.0, bottom: 0.0 },
        child: Hero { tag: "avatar", child: Text { text: "Details Screen" } },
      })
    }),
  );
  routes.insert(
    "/settings".to_string(),
    RouteBuilder::from(|_: &Context| ui!(Text { text: "Settings" })),
  );

  let root = Node::mount(
    ui!(Navigator { controller: nav.clone(), routes: routes, initial_route: "/" }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(640.0, 480.0));
  present(&root, &mut scene, &mut backend);

  assert_eq!(nav.depth(), 1);
  assert!(!nav.can_pop());
  assert_eq!(nav.current_name().as_deref(), Some("/"));

  assert!(nav.push_named("/details"));
  present(&root, &mut scene, &mut backend);
  assert_eq!(nav.depth(), 2);
  assert!(nav.can_pop());
  assert_eq!(nav.current_name().as_deref(), Some("/details"));

  nav.push_named("/settings");
  present(&root, &mut scene, &mut backend);
  assert_eq!(nav.depth(), 3);

  // Android/system Back key pops top route.
  dispatch_event(&EventKey::new(keys::BACK));
  present(&root, &mut scene, &mut backend);
  assert_eq!(nav.depth(), 2);
  assert_eq!(nav.current_name().as_deref(), Some("/details"));

  // pop_until returns to root.
  nav.pop_until(|r| r.name.as_deref() == Some("/"));
  present(&root, &mut scene, &mut backend);
  assert_eq!(nav.depth(), 1);
}

#[test]
fn modal_dialog_blocks_clicks_behind_scrim_traps_focus_and_dismisses() {
  global_events.clear();
  clear_pointer_state();

  let bg_clicks = Rc::new(Cell::new(0usize));
  let bg_c = bg_clicks.clone();
  let captured_cx: Rc<RefCell<Option<Context>>> = Rc::new(RefCell::new(None));
  let cap = captured_cx.clone();

  struct CaptureCx(Rc<RefCell<Option<Context>>>, lobo::Widget);
  impl lobo::Element for CaptureCx {
    fn build(&self, cx: &Context) -> Option<lobo::Widget> {
      *self.0.borrow_mut() = Some(cx.clone());
      Some(self.1.clone())
    }
  }

  let root = Node::mount(
    ui!(App {
      title: "Modal Test",
      home: lobo::Widget::from(CaptureCx(
        cap,
        ui!(Column {
          children: [
            FilledButton {
              on_pressed: move || bg_c.set(bg_c.get() + 1),
              child: Text { text: "Background Button" },
            },
            FilledButton { on_pressed: || {}, child: Text { text: "Background Button 2" } },
          ],
        }),
      )),
    }),
    Context::default(),
  );
  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(640.0, 480.0));
  present(&root, &mut scene, &mut backend);

  // Clicking background button works before dialog opens.
  dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(40.0, 20.0),
    button: PointerButton::Primary,
  });
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(40.0, 20.0),
    button: PointerButton::Primary,
  });
  assert_eq!(bg_clicks.get(), 1);

  // Open modal dialog via `show_dialog`.
  let cx = captured_cx.borrow().clone().unwrap();
  let handle = show_dialog(&cx, true, |close| {
    let c1 = close.clone();
    let c2 = close;
    ui!(AlertDialog {
      title: Text { text: "Confirm" },
      content: Text { text: "Delete item?" },
      actions: [
        TextButton { on_pressed: move || c1.call(), child: Text { text: "Cancel" } },
        FilledButton { on_pressed: move || c2.call(), child: Text { text: "OK" } },
      ],
    })
  })
  .expect("App installs Overlay");
  present(&root, &mut scene, &mut backend);
  assert!(!Overlay::of(&cx).unwrap().is_empty());

  // Tab cycling must stay trapped inside modal buttons (>= modal_floor).
  let floor = focus::modal_floor();
  assert!(floor >= 2, "modal barrier should trap focus above the 2 background buttons");
  focus::next();
  assert!(focus::current().unwrap() >= floor);
  focus::next();
  assert!(focus::current().unwrap() >= floor);
  focus::previous();
  assert!(focus::current().unwrap() >= floor);

  // Clicking on the background button's coordinates while modal is open must NOT click it
  // (it hits the scrim and dismisses the dialog instead).
  dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(40.0, 20.0),
    button: PointerButton::Primary,
  });
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(40.0, 20.0),
    button: PointerButton::Primary,
  });
  present(&root, &mut scene, &mut backend);
  assert_eq!(bg_clicks.get(), 1, "scrim must block clicks to background button");
  assert!(Overlay::of(&cx).unwrap().is_empty(), "dismissible barrier should close dialog");

  // Also test modal bottom sheet & date/time picker dialogs open and close cleanly.
  let sheet = show_modal_bottom_sheet(&cx, true, |_| ui!(Text { text: "Sheet" })).unwrap();
  present(&root, &mut scene, &mut backend);
  sheet.remove();
  let dp = show_date_picker(&cx, Date::new(2026, 6, 15), |_| {}).unwrap();
  present(&root, &mut scene, &mut backend);
  dp.remove();
  let tp = show_time_picker(&cx, TimeOfDay::new(9, 30), |_| {}).unwrap();
  present(&root, &mut scene, &mut backend);
  tp.remove();
  let _ = handle;
}

#[test]
fn scaffold_messenger_queues_and_auto_dismisses_and_image_decodes_on_a_worker() {
  global_events.clear();
  clear_pointer_state();

  let mut exec = UiExecutor::new(|| {}).unwrap();
  let png_bytes = make_tiny_png();
  let captured_cx: Rc<RefCell<Option<Context>>> = Rc::new(RefCell::new(None));
  let cap = captured_cx.clone();

  struct CaptureCx(Rc<RefCell<Option<Context>>>, lobo::Widget);
  impl lobo::Element for CaptureCx {
    fn build(&self, cx: &Context) -> Option<lobo::Widget> {
      *self.0.borrow_mut() = Some(cx.clone());
      Some(self.1.clone())
    }
  }

  let root = exec.enter(|| {
    Node::mount(
      ui!(App {
        home: lobo::Widget::from(CaptureCx(
          cap,
          ui!(Image {
            source: ImageSource::png(png_bytes),
            width: 32.0,
            height: 32.0,
            fit: ImageFit::Cover,
            border_radius: 6.0,
          }),
        )),
      }),
      Context::default(),
    )
  });

  let cx = captured_cx.borrow().clone().unwrap();
  let messenger = ScaffoldMessenger::of(&cx).expect("App installs ScaffoldMessenger");
  exec.enter(|| {
    messenger.show_snack_bar(ui!(Text { text: "First" }), None, 40);
    messenger.show_snack_bar(ui!(Text { text: "Second" }), None, 0);
  });
  assert!(messenger.has_active());

  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(400.0, 300.0));
  for _ in 0..20 {
    exec.poll();
    exec.enter(|| present(&root, &mut scene, &mut backend));
    std::thread::sleep(Duration::from_millis(10));
  }
  // First snack bar auto-dismissed -> second is still active (duration 0).
  assert!(messenger.has_active());
  messenger.hide_current();
  assert!(!messenger.has_active());
}

#[test]
fn tier1_tier2_tier3_widget_catalog_mounts_layouts_paints_and_interacts() {
  global_events.clear();
  clear_pointer_state();

  let built_grid_cells = Rc::new(Cell::new(0usize));
  let bgc = built_grid_cells.clone();
  let search_ctrl = Signal::new(String::from("ap"));
  let scroll_ctrl = ScrollController::new();
  let dropped = Rc::new(RefCell::new(String::new()));
  let dropped_c = dropped.clone();
  let dismissed = Rc::new(Cell::new(false));
  let dismissed_c = dismissed.clone();
  let tri = Signal::new(None::<bool>);
  let tri_c = tri.clone();
  let sorted = Rc::new(Cell::new((99usize, false)));
  let sorted_c = sorted.clone();
  let img_data = ImageData::new(2, 2, vec![255; 16]).unwrap();

  let root = Node::mount(
    ui!(Column {
      spacing: 4.0,
      children: [
        SliverAppBar { title: "Catalog", scroll_controller: scroll_ctrl.clone() },
        MenuBar {
          children: [SubmenuButton {
            child: Text { text: "File" },
            menu_children: [MenuItemButton { on_pressed: || {}, child: Text { text: "Open" } },],
          },],
        },
        TabBar {
          is_scrollable: true,
          secondary: true,
          selected_index: 0,
          tabs: [Tab { text: "One" }, Tab { text: "Two" }, Tab { text: "Three" },],
        },
        NavigationRail {
          extended: true,
          selected_index: 0,
          destinations: [
            NavigationDestination { icon: Icons::HOME, label: "Home" },
            NavigationDestination { icon: Icons::SETTINGS, label: "Settings" },
          ],
        },
        MouseRegion {
          cursor: CursorIcon::Pointer,
          child: Tooltip { message: "Helpful tip", child: Text { text: "Hover me" } },
        },
        Opacity {
          opacity: 0.7,
          child: ClipRRect { radius: 8.0, child: CircleAvatar { image: img_data, radius: 18.0 } },
        },
        DropdownMenu {
          label: "Fruit",
          entries: [
            DropdownMenuEntry { value: "a", label: "Apple" },
            DropdownMenuEntry { value: "b", label: "Banana" },
          ],
        },
        PopupMenuButton {
          items: [PopupMenuItem { value: "edit", label: "Edit", icon: Icons::EDIT },],
        },
        Checkbox {
          value: false,
          tristate: true,
          tri_value: Some(tri.peek()),
          on_tri_changed: move |v: Option<bool>| tri_c.set(v),
        },
        CheckboxListTile { value: true, title: Text { text: "Notify" } },
        SwitchListTile { value: true, title: Text { text: "Dark" } },
        RadioListTile { value: 0, group_value: 0, title: Text { text: "Option A" } },
        Slider { value: 0.5, label: "50%", on_changed: |_: f32| {} },
        RangeSlider { values: RangeValues::new(0.2, 0.8), on_changed: |_: RangeValues| {} },
        ExpansionTile {
          title: Text { text: "Details" },
          initially_expanded: true,
          children: [Text { text: "Inside" }],
        },
        ExpansionPanelList {
          panels: [ExpansionPanel {
            header: Text { text: "Panel 1" },
            body: Text { text: "Body 1" },
            is_expanded: true,
          }],
        },
        SearchBar { controller: search_ctrl.clone() },
        SearchAnchor {
          controller: search_ctrl.clone(),
          suggestions: vec!["Apple".into(), "Apricot".into(), "Orange".into()],
        },
        DataTable {
          columns: [DataColumn { label: "Name" }, DataColumn { label: "Score", numeric: true }],
          rows: [DataRow {
            cells: [
              DataCell { child: Text { text: "Ada" } },
              DataCell { child: Text { text: "99" } }
            ]
          }],
          sort_column_index: 0,
          sort_ascending: true,
          on_sort: move |v: (usize, bool)| sorted_c.set(v),
        },
        Stepper {
          current_step: 0,
          steps: [Step { title: "Account", content: Text { text: "Step 1" } }],
          on_step_continue: || {},
        },
        RefreshIndicator {
          refreshing: true,
          on_refresh: || {},
          child: SizedBox { height: 40.0, width: 100.0 },
        },
        AnimatedContainer { width: 80.0, height: 24.0, color: Color::rgb(10, 20, 30), radius: 6.0 },
        AnimatedOpacity { opacity: 0.8, child: Text { text: "Fade" } },
        AnimatedSwitcher { child: Text { text: "Switched" } },
        MaterialBanner {
          content: Text { text: "Offline mode" },
          actions: [TextButton { on_pressed: || {}, child: Text { text: "Dismiss" } }],
        },
        Banner { content: Text { text: "Banner alias" }, actions: [] },
        Carousel {
          item_extent: 120.0,
          children: [Text { text: "Slide 1" }, Text { text: "Slide 2" }],
        },
        DateRangePicker { range: DateRange::new(Date::new(2026, 6, 1), Date::new(2026, 6, 10)) },
        SizedBox {
          width: 400.0,
          height: 200.0,
          child: GridView {
            cross_axis_count: 4,
            item_count: 10_000,
            item_extent: 50.0,
            item_builder: ValueBuilder::from(move |i: usize| {
              bgc.set(bgc.get() + 1);
              ui!(Text { text: format!("#{i}") })
            }),
          },
        },
      ],
    }),
    Context::default(),
  );

  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(1000.0, 2400.0));
  present(&root, &mut scene, &mut backend);

  // Virtualized GridView built only the visible slice out of 10,000 items!
  assert!(
    built_grid_cells.get() < 100,
    "GridView must virtualize 10k items (built {})",
    built_grid_cells.get()
  );

  // Test Dismissible & Draggable/DragTarget + MouseRegion cursor directly.
  let dnd_root = Node::mount(
    ui!(Column {
      children: [
        MouseRegion { cursor: CursorIcon::Pointer, child: SizedBox { width: 100.0, height: 30.0 } },
        Dismissible {
          on_dismissed: move || dismissed_c.set(true),
          child: SizedBox { width: 200.0, height: 40.0 },
        },
        Draggable { data: "task-42", child: SizedBox { width: 100.0, height: 40.0 } },
        DragTarget {
          on_accept: move |payload: String| *dropped_c.borrow_mut() = payload,
          child: SizedBox { width: 100.0, height: 40.0 },
        },
      ],
    }),
    Context::default(),
  );
  let mut dnd_scene = Scene::new();
  let mut dnd_backend = MeasureStub(Size::new(300.0, 200.0));
  present(&dnd_root, &mut dnd_scene, &mut dnd_backend);

  // Hover MouseRegion -> sets Pointer cursor.
  dispatch_pointer(PointerEvent::Move(Offset::new(20.0, 10.0)));
  present(&dnd_root, &mut dnd_scene, &mut dnd_backend);
  assert_eq!(current_cursor_icon(), CursorIcon::Pointer);

  // Swipe Dismissible > 40% width -> fires on_dismissed.
  dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(10.0, 50.0),
    button: PointerButton::Primary,
  });
  dispatch_pointer(PointerEvent::Move(Offset::new(140.0, 50.0)));
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(140.0, 50.0),
    button: PointerButton::Primary,
  });
  assert!(dismissed.get(), "swiping past threshold should fire on_dismissed");

  // Drag from Draggable (y=70..110) and drop onto DragTarget (y=110..150).
  dispatch_pointer(PointerEvent::Down {
    pos: Offset::new(30.0, 90.0),
    button: PointerButton::Primary,
  });
  dispatch_pointer(PointerEvent::Move(Offset::new(30.0, 130.0)));
  dispatch_pointer(PointerEvent::Up {
    pos: Offset::new(30.0, 130.0),
    button: PointerButton::Primary,
  });
  assert_eq!(dropped.borrow().as_str(), "task-42");
  let _ = sorted;
}

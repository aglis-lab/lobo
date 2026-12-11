//! The INSPECTOR panel: the selected object's header and its collapsible components.
//! Transform fields scrub with a horizontal drag, like Unity's.

use std::rc::Rc;

use lobo::*;

use crate::hierarchy::{ITEMS, index_of, is_within};
use crate::icons::icon;
use crate::{
  ACCENT, BG, BORDER, DIM, EditorState, FIELD, LINE, MUTED, PANEL, SURFACE, TEXT, bold, clipped,
  dropdown, num, tap, txt, vgap,
};

const LIGHT_PROBES: [&str; 3] = ["Off", "Blend Probes", "Use Proxy Volume"];
const CAST_SHADOWS: [&str; 4] = ["Off", "On", "Two Sided", "Shadows Only"];
/// Components "Add Component" can add.
const ADDABLE: [&str; 4] = ["Audio Source", "Animator", "Light", "Particle System"];
/// Fixed sections, in order; their open flags come first in `InspectorState::open`.
const SECTIONS: [&str; 5] =
  ["Transform", "Mesh Renderer", "Box Collider", "Rigidbody", "Script (PlayerController)"];

#[derive(Clone)]
pub struct InspectorState {
  /// Open flags: the fixed `SECTIONS`, then one per `ADDABLE` component.
  pub open: Vec<Signal<bool>>,
  pub light_probes: Signal<usize>,
  pub cast_shadows: Signal<usize>,
  pub receive_shadows: Signal<bool>,
  pub is_trigger: Signal<bool>,
  pub use_gravity: Signal<bool>,
  pub kinematic: Signal<bool>,
  pub move_speed: Signal<f32>,
  pub jump_force: Signal<String>,
  /// Indices into `ADDABLE`, in the order they were added.
  pub added: Signal<Vec<usize>>,
}

impl InspectorState {
  pub fn new() -> Self {
    let open = [true, true, false, false, true, true, true, true, true];
    InspectorState {
      open: open.iter().map(|o| Signal::new(*o)).collect(),
      light_probes: Signal::new(1),
      cast_shadows: Signal::new(1),
      receive_shadows: Signal::new(true),
      is_trigger: Signal::new(false),
      use_gravity: Signal::new(true),
      kinematic: Signal::new(false),
      move_speed: Signal::new(5.0),
      jump_force: Signal::new("8.5".to_string()),
      added: Signal::new(Vec::new()),
    }
  }
}

#[derive(Widget)]
pub struct Inspector {
  pub state: EditorState,
}

impl Element for Inspector {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let open = &s.inspector.open;
    let body = |f: fn(&EditorState) -> Widget| {
      let s = s.clone();
      move || f(&s)
    };
    let mut kids = vec![ui!(Header { state: s.clone() })];
    let bodies: [fn(&EditorState) -> Widget; 5] =
      [transform_body, mesh_body, collider_body, rigidbody_body, script_body];
    for (i, f) in bodies.into_iter().enumerate() {
      kids.push(ui!(Section { title: SECTIONS[i], open: open[i].clone(), body: body(f) }));
    }
    kids.push(ui!(Added { state: s.clone() }));
    kids.push(vgap(18.0));
    kids.push(ui!(AddComponent { state: s.clone() }));
    kids.push(vgap(18.0));
    Some(ui!(Container { color: SURFACE, child: ListView { children: kids } }))
  }
}

/// Icon, active checkbox, name, tag and layer of the selected object.
#[derive(Widget)]
struct Header {
  state: EditorState,
}

impl Element for Header {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let i = s.selected.get();
    let name = ITEMS[i].name.replace(' ', "_");
    let tag = if is_within(i, index_of("Player")) { "Player" } else { "Untagged" };
    let active = s.tree.active.clone();
    let enabled = checkbox(active.get()[i], move |on| {
      let mut all = active.peek();
      all[i] = on;
      active.set(all);
    });
    let badge = ui!(Container {
      width: 32.0,
      height: 32.0,
      radius: 5.0,
      color: FIELD,
      alignment: Alignment::CENTER,
      child: icon(Icons::LAYERS, 18.0, ACCENT),
    });
    let title = ui!(Row {
      spacing: 8.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [enabled, bold(name, 14.5, TEXT)],
    });
    let tags = ui!(Row {
      spacing: 6.0,
      main_axis_size: MainAxisSize::Min,
      children: [chip(format!("Tag: {tag}")), chip("Layer: Default".to_string())],
    });
    Some(ui!(Container {
      padding: Padding { left: 6.0, right: 8.0, top: 8.0, bottom: 8.0 },
      child: Row {
        spacing: 10.0,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          badge,
          Column { spacing: 4.0, main_axis_size: MainAxisSize::Min, children: [title, tags] },
        ],
      },
    }))
  }
}

fn chip(text: String) -> Widget {
  ui!(Container {
    padding: Padding::symmetric(5.0, 1.0),
    radius: 3.0,
    color: FIELD,
    child: txt(text, 12.0, MUTED),
  })
}

fn checkbox(value: bool, on_changed: impl Fn(bool) + 'static) -> Widget {
  ui!(SizedBox { width: 18.0, height: 18.0, child: Checkbox { value, on_changed } })
}

/// A checkbox showing and setting `sig`.
fn check(sig: &Signal<bool>) -> Widget {
  let set = sig.clone();
  checkbox(sig.get(), move |v| set.set(v))
}

/// A collapsible component: a header that toggles `open`, then `body` while open.
#[derive(Widget)]
struct Section {
  title: String,
  open: Signal<bool>,
  body: Rc<dyn Fn() -> Widget>,
}

impl Element for Section {
  fn build(&self, _: &Context) -> Option<Widget> {
    let open = self.open.get();
    let sig = self.open.clone();
    let chevron = if open { Icons::EXPAND_MORE } else { Icons::CHEVRON_RIGHT };
    let header = ui!(GestureDetector {
      on_tap: move || sig.set(!sig.peek()),
      child: Container {
        height: 25.0,
        color: PANEL,
        padding: Padding { left: 6.0 },
        alignment: Alignment::CENTER_LEFT,
        child: Row {
          spacing: 6.0,
          cross_axis_alignment: CrossAxisAlignment::Center,
          children: [icon(chevron, 12.0, MUTED), bold(self.title.clone(), 13.0, TEXT)],
        },
      },
    });
    let mut kids = vec![ui!(Container { height: 1.0, color: BG }), header];
    if open {
      let body = (self.body)();
      kids.push(ui!(Container {
        padding: Padding { left: 6.0, right: 8.0, top: 7.0, bottom: 8.0 },
        child: body,
      }));
    }
    Some(ui!(Column {
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: kids,
    }))
  }
}

/// A label column of `width` and the value filling the rest.
fn prop(label: &str, width: f32, value: Widget) -> Widget {
  ui!(Row {
    cross_axis_alignment: CrossAxisAlignment::Center,
    children: [SizedBox { width, child: clipped(label, 12.5, MUTED) }, Expanded { child: value },],
  })
}

fn rows(children: Vec<Widget>) -> Widget {
  ui!(Column {
    spacing: 4.0,
    main_axis_size: MainAxisSize::Min,
    cross_axis_alignment: CrossAxisAlignment::Stretch,
    children,
  })
}

/// A grey value box (dropdowns, read-only values).
fn value_box(child: Widget) -> Widget {
  ui!(Container {
    height: 21.0,
    radius: 3.0,
    color: FIELD,
    padding: Padding::symmetric(8.0, 0.0),
    alignment: Alignment::CENTER_LEFT,
    child,
  })
}

/// One X/Y/Z number. With `on_drag`, dragging sideways changes it.
fn axis_field(axis: usize, value: f32, on_drag: Option<ValueChanged<Offset>>) -> Widget {
  let body = ui!(Container {
    height: 21.0,
    radius: 3.0,
    color: FIELD,
    padding: Padding::symmetric(6.0, 0.0),
    alignment: Alignment::CENTER_LEFT,
    child: Row {
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [bold(["X", "Y", "Z"][axis], 12.0, DIM), Spacer {}, txt(num(value), 12.5, TEXT)],
    },
  });
  match on_drag {
    Some(on_drag) => ui!(GestureDetector { on_drag, child: body }),
    None => body,
  }
}

fn vec3(label: &str, fields: [Widget; 3]) -> Widget {
  let [x, y, z] = fields;
  prop(
    label,
    64.0,
    ui!(Row {
      spacing: 4.0,
      children: [Expanded { child: x }, Expanded { child: y }, Expanded { child: z }],
    }),
  )
}

fn transform_body(s: &EditorState) -> Widget {
  let selected = s.selected.get();
  let t = s.transforms.get()[selected];
  // (label, values, change per dragged pixel)
  let parts = [("Position", t.pos, 0.05), ("Rotation", t.rot, 1.0), ("Scale", t.scale, 0.01)];
  let lines = parts.iter().enumerate().map(|(part, (label, values, step))| {
    let fields = [0, 1, 2].map(|axis| {
      let transforms = s.transforms.clone();
      let step = *step;
      let on_drag = ValueChanged::from(move |d: Offset| {
        let mut all = transforms.peek();
        let t = &mut all[selected];
        let v = match part {
          0 => &mut t.pos[axis],
          1 => &mut t.rot[axis],
          _ => &mut t.scale[axis],
        };
        *v = ((*v + d.x * step) / step).round() * step;
        transforms.set(all);
      });
      axis_field(axis, values[axis], Some(on_drag))
    });
    vec3(label, fields)
  });
  rows(lines.collect())
}

fn dropdown_value(label: &str) -> Widget {
  value_box(ui!(Row {
    cross_axis_alignment: CrossAxisAlignment::Center,
    children: [txt(label, 12.5, TEXT), Spacer {}, icon(Icons::EXPAND_MORE, 14.0, TEXT)],
  }))
}

fn choice(
  s: &EditorState,
  id: &'static str,
  options: &[&'static str],
  sig: &Signal<usize>,
) -> Widget {
  let set = sig.clone();
  dropdown(s, id, dropdown_value(options[sig.get()]), options, move |i| set.set(i))
}

fn mesh_body(s: &EditorState) -> Widget {
  let ins = &s.inspector;
  let swatch =
    ui!(Container { width: 18.0, height: 18.0, radius: 9.0, color: Color::hex(0xFF7819) });
  let material = ui!(Container {
    height: 28.0,
    radius: 4.0,
    color: FIELD,
    padding: Padding::symmetric(6.0, 0.0),
    alignment: Alignment::CENTER_LEFT,
    child: Row {
      spacing: 10.0,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [swatch, txt("Mat_Character_PBR", 12.5, TEXT)],
    },
  });
  rows(vec![
    prop("Light Probes", 96.0, choice(s, "probes", &LIGHT_PROBES, &ins.light_probes)),
    prop("Cast Shadows", 96.0, choice(s, "shadows", &CAST_SHADOWS, &ins.cast_shadows)),
    prop("Receive Shadows", 96.0, row_start(check(&ins.receive_shadows))),
    ui!(Container { height: 1.0, color: LINE, margin: Padding::symmetric(0.0, 4.0) }),
    txt("Materials", 12.0, DIM),
    material,
  ])
}

/// `child` at the start of the available width.
fn row_start(child: Widget) -> Widget {
  ui!(Row { children: [child] })
}

fn collider_body(s: &EditorState) -> Widget {
  let ins = &s.inspector;
  rows(vec![
    prop("Is Trigger", 96.0, row_start(check(&ins.is_trigger))),
    vec3("Center", [0, 1, 2].map(|a| axis_field(a, 0.0, None))),
    vec3("Size", [0, 1, 2].map(|a| axis_field(a, 1.0, None))),
  ])
}

fn rigidbody_body(s: &EditorState) -> Widget {
  let ins = &s.inspector;
  rows(vec![
    prop("Mass", 96.0, value_box(txt("1", 12.5, TEXT))),
    prop("Use Gravity", 96.0, row_start(check(&ins.use_gravity))),
    prop("Is Kinematic", 96.0, row_start(check(&ins.kinematic))),
  ])
}

fn script_body(s: &EditorState) -> Widget {
  let ins = &s.inspector;
  let speed = ins.move_speed.get();
  let set_speed = ins.move_speed.clone();
  let script = ui!(Container {
    height: 26.0,
    radius: 4.0,
    border: Border::new(BORDER, 1.0),
    padding: Padding::symmetric(8.0, 0.0),
    alignment: Alignment::CENTER_LEFT,
    child: txt("PlayerController.cs", 12.5, MUTED),
  });
  let slider = ui!(Row {
    spacing: 6.0,
    cross_axis_alignment: CrossAxisAlignment::Center,
    children: [
      Expanded {
        child: SizedBox {
          height: 24.0,
          child: Slider {
            value: speed,
            min: 0.0,
            max: 10.0,
            on_changed: move |v: f32| set_speed.set((v * 10.0).round() / 10.0),
          },
        },
      },
      Container {
        width: 40.0,
        height: 22.0,
        radius: 3.0,
        color: FIELD,
        alignment: Alignment::CENTER,
        child: txt(num(speed), 12.5, TEXT),
      },
    ],
  });
  let jump = ui!(SizedBox {
    height: 24.0,
    child: TextField { controller: ins.jump_force.clone(), variant: TextFieldVariant::Filled },
  });
  rows(vec![
    script,
    prop("Move Speed", 96.0, slider),
    prop("Jump Force", 96.0, jump),
    ui!(Container { height: 1.0, color: LINE, margin: Padding::symmetric(0.0, 4.0) }),
    bold("Events", 12.0, DIM),
    prop("On Jump", 96.0, value_box(txt("List is Empty", 12.5, MUTED))),
  ])
}

/// Components added with "Add Component".
#[derive(Widget)]
struct Added {
  state: EditorState,
}

impl Element for Added {
  fn build(&self, _: &Context) -> Option<Widget> {
    let open = &self.state.inspector.open;
    let sections = self.state.inspector.added.get().into_iter().map(|i| {
      let body = || txt("No editable properties in this demo.", 12.5, DIM);
      ui!(Section { title: ADDABLE[i], open: open[SECTIONS.len() + i].clone(), body })
    });
    Some(ui!(Column {
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: sections,
    }))
  }
}

#[derive(Widget)]
struct AddComponent {
  state: EditorState,
}

impl Element for AddComponent {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = self.state.clone();
    let button = ui!(Container {
      width: 160.0,
      height: 28.0,
      radius: 4.0,
      color: FIELD,
      border: Border::new(Color::hex(0x4A4A4A), 1.0),
      alignment: Alignment::CENTER,
      child: txt("Add Component", 13.5, TEXT),
    });
    Some(ui!(Center { child: tap(button, move || s.toggle_menu("add")) }))
  }
}

/// The "Add Component" picker, shown over the whole window while `menu` is "add".
#[derive(Widget)]
pub struct AddComponentDialog {
  pub state: EditorState,
}

impl Element for AddComponentDialog {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    if s.menu.get() != Some("add") {
      return Some(ui!(SizedBox {}));
    }
    let about =
      ["Plays an audio clip", "Drives animation states", "Lights the scene", "Emits particles"];
    let choices = ADDABLE.iter().enumerate().map(|(i, name)| {
      let (ins, status, menu) = (s.inspector.clone(), s.status.clone(), s.menu.clone());
      let row = ui!(Container {
        height: 32.0,
        radius: 4.0,
        color: FIELD,
        padding: Padding::symmetric(10.0, 0.0),
        alignment: Alignment::CENTER_LEFT,
        child: Row {
          spacing: 10.0,
          cross_axis_alignment: CrossAxisAlignment::Center,
          children: [
            icon(Icons::ADD, 14.0, ACCENT),
            txt(*name, 13.0, TEXT),
            Spacer {},
            txt(about[i], 12.0, DIM)
          ],
        },
      });
      tap(row, move || {
        let mut added = ins.added.peek();
        if !added.contains(&i) {
          added.push(i);
          ins.added.set(added);
        }
        ins.open[SECTIONS.len() + i].set(true);
        status.set(format!("Added {name}"));
        menu.set(None);
      })
    });
    let close = s.menu.clone();
    Some(ui!(AlertDialog {
      title: bold("Add Component", 16.0, TEXT),
      content: Column { spacing: 6.0, main_axis_size: MainAxisSize::Min, children: choices },
      actions: [TextButton { on_pressed: move || close.set(None), child: Text { text: "Cancel" } }],
    }))
  }
}

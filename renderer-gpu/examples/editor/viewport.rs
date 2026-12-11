//! The scene viewport: the 3D view (its own subtree, so orbiting re-records only it) with
//! floating tool strips and the camera label on top.

use lobo::*;

use crate::chrome::ToolGroup;
use crate::hierarchy::{index_of, is_active, is_within};
use crate::icons::icon;
use crate::scene::{Camera, Object, ScenePainter, Shape};
use crate::{
  ACCENT, BG, BORDER, EditorState, FIELD, MUTED, TEXT, bold, chip_button, dropdown, icon_button,
  say, tap, txt, vsep,
};

/// Seconds of play the spin animation covers before it stops.
const PLAY_SECONDS: f32 = 3600.0;

#[derive(Clone)]
pub struct ViewState {
  pub camera: Signal<Camera>,
  /// Pivot (false) or Center (true) handle position.
  pub center: Signal<bool>,
  /// Global (false) or Local (true) gizmo axes.
  pub local: Signal<bool>,
  pub grid: Signal<bool>,
  pub gizmos: Signal<bool>,
  pub lit: Signal<bool>,
  /// Orthographic "2D" projection.
  pub ortho: Signal<bool>,
  /// Index into `DISPLAYS`.
  pub display: Signal<usize>,
}

const DISPLAYS: [&str; 2] = ["Display 1", "Display 2"];

impl ViewState {
  pub fn new() -> Self {
    ViewState {
      camera: Signal::new(Camera::default()),
      center: Signal::new(false),
      local: Signal::new(false),
      grid: Signal::new(true),
      gizmos: Signal::new(true),
      lit: Signal::new(true),
      ortho: Signal::new(false),
      display: Signal::new(0),
    }
  }
}

/// The meshes drawn in the viewport: (hierarchy item, shape, colour).
const MESHES: [(&str, Shape, u32); 3] = [
  ("Character Mesh", Shape::Cube, 0x5A5A68),
  ("Crate", Shape::Cube, 0x6E5F50),
  ("Barrel", Shape::Cylinder, 0x4F5D6E),
];

#[derive(Widget)]
pub struct Viewport {
  pub state: EditorState,
}

impl Element for Viewport {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    Some(ui!(Stack {
      fit: StackFit::Expand,
      children: [
        Scene3D { state: s.clone() },
        Positioned { left: 10.0, top: 10.0, child: LeftStrip { state: s.clone() } },
        Positioned { right: 10.0, top: 10.0, child: RightStrip { state: s.clone() } },
        Positioned { left: 12.0, bottom: 12.0, child: CameraLabel { state: s.clone() } },
      ],
    }))
  }
}

/// The 3D view. Reads the camera, scene and tool signals; playing animates the spin
/// with an `AnimatedValue` (linear seconds of play time).
#[derive(Widget)]
struct Scene3D {
  state: EditorState,
}

impl Element for Scene3D {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let v = &s.view;
    let playing = s.playing.get();
    let selected = s.selected.get();
    let transforms = s.transforms.get();
    let stepped = s.steps.get() as f32 / 30.0;
    // Move Speed (0..10) sets the spin rate while playing.
    let degrees_per_second = s.inspector.move_speed.get() * 9.0;
    let active = s.tree.active.get();
    let player = index_of("Player");
    // Meshes whose object (and parents) are active.
    let objects: Vec<(usize, Object)> = MESHES
      .iter()
      .map(|&(name, shape, hex)| (index_of(name), shape, hex))
      .filter(|&(i, _, _)| is_active(&active, i))
      .map(|(i, shape, hex)| (i, Object { shape, t: transforms[i], color: Color::hex(hex) }))
      .collect();
    // Selecting a mesh, or the Player that owns the character, selects it in the view.
    let picked = objects
      .iter()
      .position(|(i, _)| *i == selected || (selected == player && is_within(*i, player)));
    let character = objects.iter().position(|(i, _)| *i == index_of("Character Mesh"));
    // In Pivot mode a selected Player's gizmo sits on its own pivot, not the mesh centre.
    let pivot = (selected == player && !v.center.get()).then(|| transforms[player].pos);
    let base = ScenePainter {
      camera: v.camera.get(),
      ortho: v.ortho.get(),
      objects: objects.into_iter().map(|(_, o)| o).collect(),
      selected: picked,
      pivot,
      tool: s.tool.get(),
      local: v.local.get(),
      grid: v.grid.get(),
      gizmos: v.gizmos.get(),
      lit: v.lit.get(),
    };
    let base = std::rc::Rc::new(base);
    let (orbit, zoom) = (v.camera.clone(), v.camera.clone());
    Some(ui!(AnimatedValue {
      target: if playing { PLAY_SECONDS } else { 0.0 },
      duration_ms: if playing { PLAY_SECONDS * 1000.0 } else { 1.0 },
      curve: Curve::Linear,
      builder: move |seconds: f32| {
        // Only the character spins.
        let mut objects = base.objects.clone();
        if let Some(c) = character {
          objects[c].t.rot[1] += (seconds + stepped) * degrees_per_second;
        }
        let painter = ScenePainter { objects, ..*base };
        let (orbit, zoom) = (orbit.clone(), zoom.clone());
        ui!(GestureDetector {
          on_drag: move |d: Offset| orbit.set(orbit.peek().orbit(d)),
          on_scroll: move |dy: f32| zoom.set(zoom.peek().zoom(dy)),
          child: CustomPaint { painter },
        })
      },
    }))
  }
}

fn strip(child: Widget) -> Widget {
  ui!(Container {
    padding: Padding::symmetric(6.0, 4.0),
    radius: 8.0,
    color: Color::hex(0x1A1A1B).with_opacity(0.92),
    border: Border::new(BORDER, 1.0),
    child: child,
  })
}

/// Tools, Pivot/Center, Global/Local and the grid toggle.
#[derive(Widget)]
struct LeftStrip {
  state: EditorState,
}

impl Element for LeftStrip {
  fn build(&self, _: &Context) -> Option<Widget> {
    let v = &self.state.view;
    let (center, local, grid) = (v.center.clone(), v.local.clone(), v.grid.clone());
    let pivot = chip_button(None, if v.center.get() { "Center" } else { "Pivot" }, FIELD, false);
    let space = chip_button(None, if v.local.get() { "Local" } else { "Global" }, FIELD, false);
    let grid_on = v.grid.get();
    Some(strip(ui!(Row {
      spacing: 4.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [
        ToolGroup { state: self.state.clone(), compact: true },
        vsep(22.0),
        tap(pivot, move || center.set(!center.peek())),
        tap(space, move || local.set(!local.peek())),
        vsep(22.0),
        icon_button(Icons::GRID, if grid_on { MUTED } else { BORDER }, false, move || {
          grid.set(!grid.peek())
        }),
      ],
    })))
  }
}

/// Display, 2D, lighting, more and the gizmo toggle.
#[derive(Widget)]
struct RightStrip {
  state: EditorState,
}

impl Element for RightStrip {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let v = &s.view;
    let (ortho, lit, gizmos) = (v.ortho.clone(), v.lit.clone(), v.gizmos.clone());
    let (ortho_on, lit_on, gizmos_on) = (v.ortho.get(), v.lit.get(), v.gizmos.get());
    let label = ui!(Row {
      spacing: 6.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [
        icon(Icons::MONITOR, 15.0, MUTED),
        txt(DISPLAYS[v.display.get()], 14.0, TEXT),
        icon(Icons::EXPAND_MORE, 12.0, MUTED),
      ],
    });
    let pick = v.display.clone();
    let display = dropdown(s, "display", label, &DISPLAYS, move |i| pick.set(i));
    let two_d = ui!(Container {
      padding: Padding::symmetric(6.0, 3.0),
      child: bold("2D", 13.0, if ortho_on { ACCENT } else { MUTED }),
    });
    let gizmo_btn = chip_button(None, "Gizmos", if gizmos_on { FIELD } else { BG }, false);
    Some(strip(ui!(Row {
      spacing: 4.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [
        Container { padding: Padding::symmetric(4.0, 0.0), child: display },
        vsep(22.0),
        tap(two_d, move || ortho.set(!ortho.peek())),
        icon_button(Icons::SUN, if lit_on { MUTED } else { BORDER }, false, move || {
          lit.set(!lit.peek())
        }),
        icon_button(
          Icons::MORE_HORIZ,
          MUTED,
          false,
          say(s, "Drag the view to orbit, scroll to zoom")
        ),
        tap(gizmo_btn, move || gizmos.set(!gizmos.peek())),
      ],
    })))
  }
}

#[derive(Widget)]
struct CameraLabel {
  state: EditorState,
}

impl Element for CameraLabel {
  fn build(&self, _: &Context) -> Option<Widget> {
    let ortho = self.state.view.ortho.get();
    let (mode, detail) =
      if ortho { ("Orthographic", "Size: 5") } else { ("Perspective", "FOV: 60°") };
    Some(ui!(Container {
      padding: Padding::symmetric(8.0, 4.0),
      radius: 4.0,
      color: Color::hex(0x19191A).with_opacity(0.92),
      border: Border::new(BORDER, 1.0),
      child: Row {
        spacing: 8.0,
        main_axis_size: MainAxisSize::Min,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          icon(Icons::CAMERA, 12.0, MUTED),
          txt(mode, 12.0, MUTED),
          txt("|", 12.0, BORDER),
          txt(detail, 12.0, MUTED),
        ],
      },
    }))
  }
}

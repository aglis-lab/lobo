//! A game-engine editor built with lobo on the `wgpu` backend: menu bar, toolbar, scene
//! hierarchy, a software-3D viewport, asset browser and inspector, all driven by signals.
//!
//! `cargo run -p renderer-gpu --release --example editor` opens a window;
//! `... --example editor -- --png out.png` renders one frame headlessly on the GPU.

mod assets;
mod chrome;
mod hierarchy;
mod icons;
mod inspector;
mod scene;
mod viewport;

use lobo::*;
use lobo_renderer_gpu::GpuRenderer;

// Palette (sampled from the design).
pub const BG: Color = Color::hex(0x1A1A1A);
pub const PANEL: Color = Color::hex(0x252526);
pub const SURFACE: Color = Color::hex(0x1E1E1E);
pub const FIELD: Color = Color::hex(0x2A2A2A);
pub const LINE: Color = Color::hex(0x2A2A2A);
pub const BORDER: Color = Color::hex(0x3A3A3A);
pub const TEXT: Color = Color::hex(0xD1D5DC);
pub const MUTED: Color = Color::hex(0x99A1AF);
pub const DIM: Color = Color::hex(0x6A7282);
pub const ACCENT: Color = Color::hex(0x50A2FF);
pub const SELECTED: Color = Color::hex(0x375E8B);
pub const CHECK: Color = Color::hex(0x155DFC);
pub const AMBER: Color = Color::hex(0xFE9A00);
pub const STATUS: Color = Color::hex(0x007ACC);

/// The active transform tool (toolbar and viewport strip).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
  Select,
  Move,
  Rotate,
  Scale,
}

/// Position, rotation (degrees) and scale of a scene object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
  pub pos: [f32; 3],
  pub rot: [f32; 3],
  pub scale: [f32; 3],
}

/// All editor state. Each panel reads only the signals it shows, so a change rebuilds
/// (and re-records) just that panel.
#[derive(Clone)]
pub struct EditorState {
  /// Index into `hierarchy::ITEMS`.
  pub selected: Signal<usize>,
  /// One transform per hierarchy item.
  pub transforms: Signal<Vec<Transform>>,
  pub tool: Signal<Tool>,
  pub playing: Signal<bool>,
  /// Frames advanced with the Step button.
  pub steps: Signal<u32>,
  pub status: Signal<String>,
  /// Id of the open dropdown or menu, if any.
  pub menu: Signal<Option<&'static str>>,
  pub tree: hierarchy::TreeState,
  pub view: viewport::ViewState,
  pub inspector: inspector::InspectorState,
  pub assets: assets::AssetState,
}

impl EditorState {
  fn new() -> Self {
    EditorState {
      selected: Signal::new(hierarchy::index_of("Character Mesh")),
      transforms: Signal::new(hierarchy::initial_transforms()),
      tool: Signal::new(Tool::Select),
      playing: Signal::new(false),
      steps: Signal::new(0),
      status: Signal::new("Ready".to_string()),
      menu: Signal::new(None),
      tree: hierarchy::TreeState::new(),
      view: viewport::ViewState::new(),
      inspector: inspector::InspectorState::new(),
      assets: assets::AssetState::new(),
    }
  }

  /// Toggles the menu `id` open or closed (closing any other).
  pub fn toggle_menu(&self, id: &'static str) {
    let next = if self.menu.peek() == Some(id) { None } else { Some(id) };
    self.menu.set(next);
  }
}

// ---------------------------------------------------------------------------
// Small building blocks shared by the panels
// ---------------------------------------------------------------------------

pub fn txt(text: impl Into<String>, size: f32, color: Color) -> Widget {
  ui!(Text { text: text.into(), style: TextStyle { size, color } })
}

pub fn bold(text: impl Into<String>, size: f32, color: Color) -> Widget {
  ui!(Text { text: text.into(), style: TextStyle { size, color, bold: true } })
}

/// One line of text cut with `…` when it does not fit.
pub fn clipped(text: impl Into<String>, size: f32, color: Color) -> Widget {
  ui!(Text { text: text.into(), max_lines: 1, style: TextStyle { size, color } })
}

pub fn gap(width: f32) -> Widget {
  ui!(SizedBox { width })
}

pub fn vgap(height: f32) -> Widget {
  ui!(SizedBox { height })
}

/// A full-width 1 px rule.
pub fn hline() -> Widget {
  ui!(Container { height: 1.0, color: LINE })
}

/// A short vertical separator for toolbars.
pub fn vsep(height: f32) -> Widget {
  ui!(Container { width: 1.0, height, color: BORDER, margin: Padding::symmetric(6.0, 0.0) })
}

/// `child`, calling `on_tap` when clicked.
pub fn tap(child: Widget, on_tap: impl Fn() + 'static) -> Widget {
  ui!(GestureDetector { on_tap, child })
}

/// A square icon button face; `active` gives it the selection background.
pub fn icon_box(ico: IconData, color: Color, active: bool) -> Widget {
  let color = if active { Color::WHITE } else { color };
  ui!(Container {
    width: 28.0,
    height: 26.0,
    radius: 4.0,
    color: active.then_some(SELECTED),
    alignment: Alignment::CENTER,
    child: icons::icon(ico, 16.0, color),
  })
}

pub fn icon_button(
  ico: IconData,
  color: Color,
  active: bool,
  on_tap: impl Fn() + 'static,
) -> Widget {
  tap(icon_box(ico, color, active), on_tap)
}

/// A compact dropdown-looking button: optional icon, label and a chevron.
pub fn chip_button(lead: Option<IconData>, label: &str, bg: Color, border: bool) -> Widget {
  let mut kids = Vec::new();
  if let Some(ico) = lead {
    kids.push(icons::icon(ico, 14.0, MUTED));
  }
  kids.push(txt(label, 12.5, TEXT));
  kids.push(icons::icon(Icons::EXPAND_MORE, 12.0, MUTED));
  ui!(Container {
    height: 24.0,
    radius: 4.0,
    color: bg,
    border: border.then_some(Border::new(BORDER, 1.0)),
    padding: Padding::symmetric(8.0, 0.0),
    alignment: Alignment::CENTER_LEFT,
    child: Row {
      spacing: 6.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: kids,
    },
  })
}

/// A callback showing `msg` in the status bar.
pub fn say(state: &EditorState, msg: &'static str) -> impl Fn() + 'static {
  let status = state.status.clone();
  move || status.set(msg.to_string())
}

/// A dropdown whose options only report themselves in the status bar as `prefix` + option.
pub fn status_dropdown(
  state: &EditorState,
  id: &'static str,
  anchor: Widget,
  prefix: &'static str,
  options: &'static [&'static str],
) -> Widget {
  let status = state.status.clone();
  dropdown(state, id, anchor, options, move |i| status.set(format!("{prefix}{}", options[i])))
}

/// `anchor` opening a dropdown of `options` while `state.menu` is `id`; picking one
/// closes it and calls `on_pick` with the option's index. Reads `state.menu`, so the
/// calling widget rebuilds when a menu opens or closes.
pub fn dropdown(
  state: &EditorState,
  id: &'static str,
  anchor: Widget,
  options: &[&'static str],
  on_pick: impl Fn(usize) + 'static,
) -> Widget {
  let on_pick = std::rc::Rc::new(on_pick);
  let items = options.iter().enumerate().map(|(i, label)| {
    let (menu, pick) = (state.menu.clone(), on_pick.clone());
    ui!(MenuItemButton {
      child: Text { text: *label },
      on_pressed: move || {
        menu.set(None);
        pick(i);
      },
    })
  });
  let s = state.clone();
  ui!(MenuAnchor {
    open: state.menu.get() == Some(id),
    menu_children: items,
    child: GestureDetector { on_tap: move || s.toggle_menu(id), child: anchor },
  })
}

/// Formats a number like an inspector field: `1`, `1.2`, `-0.25`.
pub fn num(v: f32) -> String {
  let s = format!("{v:.2}");
  let s = s.trim_end_matches('0').trim_end_matches('.');
  if s == "-0" { "0".to_string() } else { s.to_string() }
}

fn editor_theme() -> ThemeData {
  let mut t = ThemeData::dark();
  let s = &mut t.color_scheme;
  s.primary = CHECK;
  s.on_primary = Color::WHITE;
  s.secondary = Color::hex(0x3B82F6);
  s.secondary_container = Color::hex(0x3A3F4B);
  s.surface = SURFACE;
  s.on_surface = TEXT;
  s.on_surface_variant = Color::hex(0x5B6472);
  s.surface_container = FIELD;
  s.outline = BORDER;
  s.outline_variant = BORDER;
  t.text_theme.body_medium.size = 13.0;
  t
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

#[derive(Widget)]
struct Editor {
  state: EditorState,
}

impl Element for Editor {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let centre = ui!(Column {
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: [
        Expanded { child: viewport::Viewport { state: s.clone() } },
        hline(),
        SizedBox { height: 206.0, child: assets::AssetBrowser { state: s.clone() } },
      ],
    });
    let main = ui!(Row {
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: [
        SizedBox { width: 280.0, child: hierarchy::Hierarchy { state: s.clone() } },
        Expanded { child: centre },
        Container { width: 4.0, color: BG },
        SizedBox { width: 316.0, child: inspector::Inspector { state: s.clone() } },
      ],
    });
    let window = ui!(Column {
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: [
        chrome::MenuBar { state: s.clone() },
        hline(),
        chrome::Toolbar { state: s.clone() },
        hline(),
        Expanded { child: main },
        chrome::StatusBar { state: s.clone() },
      ],
    });
    Some(ui!(App {
      title: "GameEngine Editor",
      theme_mode: ThemeMode::Dark,
      dark_theme: editor_theme(),
      home: DefaultTextStyle {
        style: TextStyle { size: 13.0, color: TEXT },
        child: Stack {
          fit: StackFit::Expand,
          children: [
            Container { color: BG, child: window },
            inspector::AddComponentDialog { state: s.clone() },
          ],
        },
      },
    }))
  }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  let state = EditorState::new();
  let mut args = std::env::args().skip(1);
  if args.next().as_deref() == Some("--png") {
    let out = args.next().unwrap_or_else(|| "editor.png".to_string());
    let png = render_png(ui!(Editor { state }), 1280, 800)?;
    std::fs::write(&out, png)?;
    println!("rendered 1280x800 editor to {out}");
    return Ok(());
  }
  run_app(ui!(Editor { state }))
}

/// Renders `widget` once on a headless GPU canvas and encodes it as PNG.
fn render_png(
  widget: Widget,
  width: u32,
  height: u32,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
  let mut gpu = GpuRenderer::headless(width as f32, height as f32, 1.0)?;
  let root = Node::mount(widget, Context::default());
  root.present(&mut Scene::new(), &mut gpu);
  let mut png = Vec::new();
  let mut encoder = png::Encoder::new(&mut png, width, height);
  encoder.set_color(png::ColorType::Rgba);
  encoder.set_depth(png::BitDepth::Eight);
  encoder.write_header()?.write_image_data(&gpu.read_rgba8())?;
  Ok(png)
}

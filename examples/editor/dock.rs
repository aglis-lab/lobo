//! The editor's dockable panels and layouts (`lobo::dock`).
//!
//! **Panel state is hoisted.** Every panel reads `EditorState`, which the editor owns, not
//! the panel's widgets: the camera, the tree's expansion and search, the inspector's open
//! sections, the play clock. Moving a panel to another group or a floating frame keeps
//! even its widget state (the dock gives each panel a global key), and closing or hiding
//! it behind another tab drops only its widgets: shown again, it reconnects to the same
//! state, so a playing scene keeps playing whatever happens to its tab.

use lobo::dock::{
  ChildSize, DefaultLocation, DockController, DockLayout, DockTheme, PanelDef, PanelRegistry,
};
use lobo::*;

use crate::{
  ACCENT, BG, BORDER, EditorState, MUTED, PANEL, TEXT, assets, hierarchy, inspector, txt, viewport,
};

/// Layout presets, in the toolbar's order; the first is the default.
pub const PRESETS: [&str; 5] = ["Default", "2 by 3", "4 Split", "Tall", "Wide"];

/// Where the layout is saved between runs.
fn layout_path() -> std::path::PathBuf {
  std::env::temp_dir().join("lobo-editor-layout.json")
}

/// The editor's dock: its panels, presets and the saved layout (when `restore`), saved
/// again whenever it changes.
pub fn controller(state: &EditorState, restore: bool) -> DockController {
  let registry = registry(state);
  let saved = restore
    .then(|| std::fs::read_to_string(layout_path()).ok())
    .flatten()
    .and_then(|json| DockLayout::from_json(&json, |id| registry.knows(id)).ok())
    .filter(|l| l.panels().count() > 0);
  let layout = saved.unwrap_or_else(|| preset(PRESETS[0]));
  let mut dock = DockController::new(Signal::new(layout), registry);
  for name in PRESETS {
    dock = dock.preset(name, preset(name));
  }
  if restore {
    dock = dock.on_layout_changed(|l| {
      if let Err(e) = std::fs::write(layout_path(), l.to_json()) {
        log::warn!("could not save the layout: {e}");
      }
    });
  }
  dock
}

fn registry(state: &EditorState) -> PanelRegistry {
  let s = state.clone();
  let hierarchy = PanelDef::new("hierarchy", "Hierarchy", move |_| {
    ui!(hierarchy::Hierarchy { state: s.clone() })
  });
  let s = state.clone();
  let scene =
    PanelDef::new("scene", "Scene", move |_| ui!(viewport::Viewport { state: s.clone() }));
  let s = state.clone();
  let assets =
    PanelDef::new("assets", "Project", move |_| ui!(assets::AssetBrowser { state: s.clone() }));
  let s = state.clone();
  let console = PanelDef::new("console", "Console", move |_| ui!(Console { state: s.clone() }));
  let s = state.clone();
  let inspector = PanelDef::new("inspector", "Inspector", move |_| {
    ui!(inspector::Inspector { state: s.clone() })
  });
  PanelRegistry::new()
    .panel(
      hierarchy
        .icon(Icons::LAYERS)
        .min_size(Size::new(200.0, 120.0))
        .default_location(DefaultLocation::Left),
    )
    .panel(scene.icon(Icons::BOX).min_size(Size::new(320.0, 200.0)).closable(false))
    .panel(
      assets
        .icon(Icons::FOLDER)
        .min_size(Size::new(420.0, 120.0))
        .default_location(DefaultLocation::Bottom),
    )
    .panel(
      console
        .icon(Icons::LIST)
        .min_size(Size::new(200.0, 80.0))
        .default_location(DefaultLocation::Bottom),
    )
    .panel(
      inspector
        .icon(Icons::SETTINGS)
        .min_size(Size::new(280.0, 160.0))
        .default_location(DefaultLocation::Right),
    )
}

/// The layout preset `name`.
pub fn preset(name: &str) -> DockLayout {
  use ChildSize::{Fraction as Fr, Pixels as Px};
  let mut l = DockLayout::new();
  let (h, v) = (Axis::Horizontal, Axis::Vertical);
  let hierarchy = l.tabs(["hierarchy"]);
  let scene = l.tabs(["scene"]);
  let bottom = l.tabs(["assets", "console"]);
  let inspector = l.tabs(["inspector"]);
  let root = match name {
    "Tall" => {
      let left = l.split(v, [(hierarchy, Fr(0.5)), (bottom, Fr(0.5))]);
      l.split(h, [(left, Px(320.0)), (scene, Fr(1.0)), (inspector, Px(316.0))])
    }
    "Wide" => {
      let top = l.split(h, [(hierarchy, Px(280.0)), (scene, Fr(1.0)), (inspector, Px(316.0))]);
      l.split(v, [(top, Fr(1.0)), (bottom, Px(206.0))])
    }
    "2 by 3" => {
      let left = l.split(v, [(scene, Fr(0.6)), (bottom, Fr(0.4))]);
      l.split(h, [(left, Fr(1.0)), (hierarchy, Px(260.0)), (inspector, Px(316.0))])
    }
    "4 Split" => {
      let left = l.split(v, [(scene, Fr(0.6)), (bottom, Fr(0.4))]);
      let right = l.split(v, [(hierarchy, Fr(0.5)), (inspector, Fr(0.5))]);
      l.split(h, [(left, Fr(0.6)), (right, Fr(0.4))])
    }
    _ => {
      let center = l.split(v, [(scene, Fr(1.0)), (bottom, Px(206.0))]);
      l.split(h, [(hierarchy, Px(280.0)), (center, Fr(1.0)), (inspector, Px(316.0))])
    }
  };
  l.set_area("main", root);
  l
}

pub fn theme() -> DockTheme {
  DockTheme {
    tab_height: 28.0,
    title_height: 24.0,
    tab_bar: BG,
    tab_active: PANEL,
    text: MUTED,
    text_active: TEXT,
    accent: ACCENT,
    panel: PANEL,
    splitter: BORDER,
    drop_preview: Color::rgba(ACCENT.r, ACCENT.g, ACCENT.b, 60),
  }
}

/// The console: the editor's messages. Its log is the hoisted status signal, so it shows
/// the same lines wherever it is docked.
#[derive(Widget)]
struct Console {
  state: EditorState,
}

impl Element for Console {
  fn build(&self, _: &Context) -> Option<Widget> {
    let status = self.state.status.get();
    let playing = self.state.playing.get();
    let lines = [
      "[info] Loaded scene Main.unity".to_string(),
      "[info] Drag a tab to dock it; drop it outside the panels to float it".to_string(),
      format!("[info] {}", if playing { "Playing" } else { "Stopped" }),
      format!("[status] {status}"),
    ];
    Some(ui!(Container {
      padding: Padding::all(10.0),
      child: Column { spacing: 4.0, children: lines.into_iter().map(|t| txt(t, 12.5, MUTED)) },
    }))
  }
}

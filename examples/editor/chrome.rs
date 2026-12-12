//! Window chrome: the menu bar, the toolbar (tools, play controls) and the status bar.

use lobo::dock::DockController;
use lobo::*;

use crate::dock::PRESETS;
use crate::icons::icon;
use crate::{
  ACCENT, BORDER, DIM, EditorState, MUTED, PANEL, SELECTED, STATUS, TEXT, Tool, bold, chip_button,
  dropdown, gap, icon_button, say, status_dropdown, tap, txt, vsep,
};

/// Menu bar menus: (name, status prefix, items).
const MENUS: [(&str, &str, &[&str]); 6] = [
  ("File", "File › ", &["New Scene", "Open Scene...", "Save", "Build Settings..."]),
  ("Edit", "Edit › ", &["Undo", "Redo", "Select All", "Preferences..."]),
  ("GameObject", "GameObject › ", &["Create Empty", "3D Object", "Light", "Camera"]),
  ("Component", "Component › ", &["Mesh", "Physics", "Audio", "Rendering"]),
  ("Window", "Window › ", &WINDOW),
  ("Help", "Help › ", &["About GameEngine", "Manual", "Check for Updates"]),
];

const LAYERS: [&str; 4] = ["Everything", "Default", "UI", "Water"];

/// The Window menu: open (or show) a panel, or reset the layout.
const WINDOW: [&str; 6] = ["Scene", "Hierarchy", "Inspector", "Project", "Console", "Reset Layout"];
const WINDOW_PANELS: [&str; 5] = ["scene", "hierarchy", "inspector", "assets", "console"];

#[derive(Widget)]
pub struct MenuBar {
  pub state: EditorState,
  pub dock: DockController,
}

impl Element for MenuBar {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let mut kids = vec![
      icon(Icons::MENU, 18.0, MUTED),
      gap(14.0),
      txt("GameEngine Editor", 15.0, TEXT),
      gap(14.0),
    ];
    for (name, prefix, items) in MENUS {
      let open = s.menu.get() == Some(name);
      let label = ui!(Container {
        padding: Padding::symmetric(7.5, 3.0),
        radius: 4.0,
        color: open.then_some(PANEL),
        child: txt(name, 14.5, if open { TEXT } else { MUTED }),
      });
      if name == "Window" {
        let dock = self.dock.clone();
        kids.push(dropdown(s, name, label, items, move |i| match WINDOW_PANELS.get(i) {
          Some(kind) => dock.focus(*kind),
          None => dock.reset_layout(),
        }));
      } else {
        kids.push(status_dropdown(s, name, label, prefix, items));
      }
    }
    kids.push(ui!(Spacer {}));
    kids.push(icon_button(Icons::FILE, MUTED, false, say(s, "Release notes: GameEngine 2024.1")));
    kids.push(icon_button(Icons::SETTINGS, MUTED, false, say(s, "Editor settings")));
    kids.push(icon_button(
      Icons::HELP,
      MUTED,
      false,
      say(s, "Drag the view to orbit, scroll to zoom"),
    ));
    Some(ui!(Container {
      height: 31.0,
      padding: Padding { left: 12.0, right: 8.0 },
      alignment: Alignment::CENTER_LEFT,
      child: Row { cross_axis_alignment: CrossAxisAlignment::Center, children: kids },
    }))
  }
}

#[derive(Widget)]
pub struct Toolbar {
  pub state: EditorState,
  pub dock: DockController,
}

impl Element for Toolbar {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let left = ui!(Row {
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [
        icon_button(Icons::FOLDER_OPEN, MUTED, false, say(s, "Open Scene: Main.unity")),
        icon_button(Icons::SAVE, MUTED, false, say(s, "Saved Main.unity")),
        vsep(22.0),
        icon_button(Icons::UNDO, DIM, false, say(s, "Nothing to undo")),
        icon_button(Icons::REDO, DIM, false, say(s, "Nothing to redo")),
        vsep(22.0),
        ToolGroup { state: s.clone(), compact: false },
      ],
    });
    let layers = chip_button(Some(Icons::LAYERS), "Layers", PANEL, true);
    let layers = status_dropdown(s, "layers", layers, "Visible layers: ", &LAYERS);
    let layout = chip_button(Some(Icons::MONITOR), "Layout", PANEL, true);
    let (dock, status) = (self.dock.clone(), s.status.clone());
    let layout = dropdown(s, "layout", layout, &PRESETS, move |i| {
      dock.load_preset(PRESETS[i]);
      status.set(format!("Layout: {}", PRESETS[i]));
    });
    let right = ui!(Row {
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      spacing: 6.0,
      children: [
        layers,
        layout,
        Stack {
          children: [
            icon_button(Icons::WIFI, MUTED, false, say(s, "Connected to Cloud Build")),
            Positioned {
              right: 6.0,
              top: 4.0,
              child: Container {
                width: 5.0,
                height: 5.0,
                radius: 2.5,
                color: Color::hex(0x22C55E)
              },
            },
          ],
        },
        icon_button(Icons::SETTINGS, MUTED, false, say(s, "Project settings")),
      ],
    });
    Some(ui!(Container {
      height: 39.0,
      padding: Padding { left: 6.0, right: 6.0 },
      child: Stack {
        fit: StackFit::Expand,
        children: [
          Align { alignment: Alignment::CENTER_LEFT, child: left },
          Align { alignment: Alignment::CENTER_RIGHT, child: right },
          Center { child: PlayGroup { state: s.clone() } },
        ],
      },
    }))
  }
}

/// Select / move / rotate / scale. The toolbar version highlights the active tool's
/// background; the `compact` viewport version colours its icon.
#[derive(Widget)]
pub struct ToolGroup {
  pub state: EditorState,
  pub compact: bool,
}

impl Element for ToolGroup {
  fn build(&self, _: &Context) -> Option<Widget> {
    let active = self.state.tool.get();
    let tools = [
      (Tool::Select, Icons::POINTER),
      (Tool::Move, Icons::MOVE),
      (Tool::Rotate, Icons::ROTATE),
      (Tool::Scale, Icons::SCALE),
    ];
    let buttons = tools.map(|(tool, ico)| {
      let sig = self.state.tool.clone();
      let on = active == tool;
      if self.compact {
        icon_button(ico, if on { ACCENT } else { MUTED }, false, move || sig.set(tool))
      } else {
        icon_button(ico, MUTED, on, move || sig.set(tool))
      }
    });
    let row = ui!(Row {
      spacing: 2.0,
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: buttons,
    });
    if self.compact {
      return Some(row);
    }
    Some(ui!(Container {
      padding: Padding::all(2.0),
      radius: 6.0,
      color: PANEL,
      border: Border::new(BORDER, 1.0),
      child: row,
    }))
  }
}

/// Play / Stop / Step. Playing spins the scene (see `scene`); Stop resets it.
#[derive(Widget)]
struct PlayGroup {
  state: EditorState,
}

impl Element for PlayGroup {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let playing = s.playing.get();
    let (play, stop, step) = (s.clone(), s.clone(), s.clone());
    let play_btn = ui!(Container {
      width: 40.0,
      height: 26.0,
      radius: 4.0,
      color: playing.then_some(SELECTED),
      alignment: Alignment::CENTER,
      child: icon(Icons::PLAY_ARROW, 16.0, if playing { Color::WHITE } else { MUTED }),
    });
    let stop_btn = ui!(Container {
      width: 40.0,
      height: 26.0,
      alignment: Alignment::CENTER,
      child: icon(Icons::STOP, 16.0, MUTED),
    });
    let step_btn = ui!(Container {
      height: 26.0,
      padding: Padding::symmetric(10.0, 0.0),
      alignment: Alignment::CENTER,
      child: bold("Step", 12.5, MUTED),
    });
    Some(ui!(Container {
      padding: Padding::all(2.0),
      radius: 6.0,
      color: PANEL,
      border: Border::new(BORDER, 1.0),
      child: Row {
        main_axis_size: MainAxisSize::Min,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          tap(play_btn, move || {
            let now = !play.playing.peek();
            play.playing.set(now);
            play.status.set(if now { "Playing" } else { "Ready" }.to_string());
          }),
          tap(stop_btn, move || {
            stop.playing.set(false);
            stop.steps.set(0);
            stop.status.set("Ready".to_string());
          }),
          vsep(18.0),
          tap(step_btn, move || {
            if !step.playing.peek() {
              let n = step.steps.peek() + 1;
              step.steps.set(n);
              step.status.set(format!("Stepped to frame {n}"));
            }
          }),
        ],
      },
    }))
  }
}

#[derive(Widget)]
pub struct StatusBar {
  pub state: EditorState,
}

impl Element for StatusBar {
  fn build(&self, _: &Context) -> Option<Widget> {
    let status = self.state.status.get();
    let white = Color::WHITE;
    Some(ui!(Container {
      height: 20.0,
      color: STATUS,
      padding: Padding::symmetric(10.0, 0.0),
      alignment: Alignment::CENTER_LEFT,
      child: Row {
        spacing: 24.0,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          txt(status, 12.5, white),
          Spacer {},
          txt("GameEngine 2024.1.0f1", 12.5, white),
          txt("Build: Development", 12.5, white),
          txt("Platform: PC, Mac & Linux Standalone", 12.5, white),
        ],
      },
    }))
  }
}

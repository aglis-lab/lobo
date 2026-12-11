//! The asset browser: favourites and folders on the left, the current place's contents as
//! a grid or a list, a search box and a footer.

use lobo::*;

use crate::hierarchy::search_field;
use crate::icons::{FOLDER_FLAP, icon};
use crate::{
  AMBER, BG, BORDER, DIM, EditorState, FIELD, MUTED, PANEL, SELECTED, SURFACE, TEXT, bold, clipped,
  dropdown, gap, hline, icon_box, icon_button, status_dropdown, tap, txt, vsep,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AssetKind {
  Folder,
  Scene,
  Texture,
  Model,
  Script,
  Material,
  Prefab,
  Audio,
}

impl AssetKind {
  /// Icon, icon colour, and the type name in singular and plural.
  fn look(self) -> (IconData, Color, &'static str, &'static str) {
    match self {
      AssetKind::Folder => (Icons::FOLDER_OPEN, AMBER, "Folder", "Folders"),
      AssetKind::Scene => (Icons::BOX, Color::hex(0xA1A1AA), "Scene", "Scenes"),
      AssetKind::Texture => (Icons::IMAGE, Color::hex(0x4ADE80), "Texture", "Textures"),
      AssetKind::Model => (Icons::BOX, Color::hex(0x60A5FA), "Model", "Models"),
      AssetKind::Script => (Icons::FILE, Color::hex(0xA78BFA), "C# Script", "Scripts"),
      AssetKind::Material => (Icons::CIRCLE, Color::hex(0xFF7819), "Material", "Materials"),
      AssetKind::Prefab => (Icons::BOX, Color::hex(0x50A2FF), "Prefab", "Prefabs"),
      AssetKind::Audio => (Icons::MUSIC, Color::hex(0xF472B6), "Audio Clip", "Audio"),
    }
  }
}

/// Sub-folders of `Assets`, in display order.
const FOLDERS: [&str; 16] = [
  "Textures",
  "Models",
  "Scripts",
  "Materials",
  "Prefabs",
  "Scenes",
  "Audio",
  "Shaders",
  "Animations",
  "Fonts",
  "Plugins",
  "Resources",
  "Settings",
  "UI",
  "Editor",
  "StreamingAssets",
];

/// Files: (name, kind, folder name).
const FILES: [(&str, AssetKind, &str); 21] = [
  ("Ground_Albedo.png", AssetKind::Texture, "Textures"),
  ("Ground_Normal.png", AssetKind::Texture, "Textures"),
  ("Crate_Albedo.png", AssetKind::Texture, "Textures"),
  ("Character.fbx", AssetKind::Model, "Models"),
  ("Crate.fbx", AssetKind::Model, "Models"),
  ("Barrel.fbx", AssetKind::Model, "Models"),
  ("PlayerController.cs", AssetKind::Script, "Scripts"),
  ("CameraRig.cs", AssetKind::Script, "Scripts"),
  ("Spawner.cs", AssetKind::Script, "Scripts"),
  ("Mat_Character_PBR.mat", AssetKind::Material, "Materials"),
  ("Mat_Ground.mat", AssetKind::Material, "Materials"),
  ("Mat_Props.mat", AssetKind::Material, "Materials"),
  ("Player.prefab", AssetKind::Prefab, "Prefabs"),
  ("Crate.prefab", AssetKind::Prefab, "Prefabs"),
  ("Barrel.prefab", AssetKind::Prefab, "Prefabs"),
  ("Main.unity", AssetKind::Scene, "Scenes"),
  ("Sandbox.unity", AssetKind::Scene, "Scenes"),
  ("Footsteps.wav", AssetKind::Audio, "Audio"),
  ("Ambience.ogg", AssetKind::Audio, "Audio"),
  ("Toon.shader", AssetKind::Script, "Shaders"),
  ("Idle.anim", AssetKind::Model, "Animations"),
];

const FAVORITES: [(&str, AssetKind); 3] = [
  ("All Materials", AssetKind::Material),
  ("All Models", AssetKind::Model),
  ("All Prefabs", AssetKind::Prefab),
];

/// Types the filter button offers.
const FILTERS: [AssetKind; 6] = [
  AssetKind::Texture,
  AssetKind::Model,
  AssetKind::Script,
  AssetKind::Material,
  AssetKind::Prefab,
  AssetKind::Audio,
];

/// What the "+" button offers.
const NEW: [&str; 4] = ["Folder", "C# Script", "Material", "Scene"];

/// What the browser shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
  /// `Assets` itself.
  Root,
  /// A sub-folder (index into `FOLDERS`).
  Folder(usize),
  /// Every asset of one type (favourites and the filter button).
  Kind(AssetKind),
}

impl Place {
  fn title(self) -> (&'static str, &'static str) {
    match self {
      Place::Root => ("Assets", "All"),
      Place::Folder(i) => ("Assets", FOLDERS[i]),
      Place::Kind(kind) => ("Type", kind.look().3),
    }
  }
}

/// The entries in `place` whose name contains `query`.
pub fn contents(place: Place, query: &str) -> Vec<(&'static str, AssetKind)> {
  let all: Vec<(&'static str, AssetKind)> = match place {
    Place::Root => FOLDERS.iter().map(|f| (*f, AssetKind::Folder)).collect(),
    Place::Folder(i) => FILES.iter().filter(|f| f.2 == FOLDERS[i]).map(|f| (f.0, f.1)).collect(),
    Place::Kind(kind) => FILES.iter().filter(|f| f.1 == kind).map(|f| (f.0, f.1)).collect(),
  };
  let query = query.trim().to_lowercase();
  all.into_iter().filter(|(name, _)| name.to_lowercase().contains(&query)).collect()
}

#[derive(Clone)]
pub struct AssetState {
  pub place: Signal<Place>,
  pub search: Signal<String>,
  /// Grid (true) or list view.
  pub grid: Signal<bool>,
  pub selected: Signal<Option<&'static str>>,
}

impl AssetState {
  pub fn new() -> Self {
    AssetState {
      place: Signal::new(Place::Root),
      search: Signal::new(String::new()),
      grid: Signal::new(true),
      selected: Signal::new(None),
    }
  }

  fn go(&self, place: Place) {
    self.place.set(place);
    self.selected.set(None);
  }
}

#[derive(Widget)]
pub struct AssetBrowser {
  pub state: EditorState,
}

impl Element for AssetBrowser {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    Some(ui!(Column {
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: [
        Bar { state: s.clone() },
        hline(),
        Expanded {
          child: Row {
            cross_axis_alignment: CrossAxisAlignment::Stretch,
            children: [
              SizedBox { width: 190.0, child: Sidebar { state: s.clone() } },
              Container { width: 1.0, color: BORDER },
              Expanded { child: Content { state: s.clone() } },
            ],
          },
        },
        Footer { state: s.clone() },
      ],
    }))
  }
}

/// Breadcrumb, search, grid/list toggle and filter.
#[derive(Widget)]
struct Bar {
  state: EditorState,
}

impl Element for Bar {
  fn build(&self, _: &Context) -> Option<Widget> {
    let a = &self.state.assets;
    let (root, here) = a.place.get().title();
    let grid = a.grid.get();
    let (home, to_grid, to_list) = (a.clone(), a.grid.clone(), a.grid.clone());
    let create = icon_box(Icons::ADD, TEXT, false);
    let create =
      status_dropdown(&self.state, "new-asset", create, "Create (not in this demo): ", &NEW);
    let filter = {
      let a = a.clone();
      let names = FILTERS.map(|k| k.look().3);
      dropdown(&self.state, "filter", icon_box(Icons::FILTER, MUTED, false), &names, move |i| {
        a.go(Place::Kind(FILTERS[i]))
      })
    };
    let toggle = ui!(Container {
      padding: Padding::all(2.0),
      radius: 5.0,
      border: Border::new(BORDER, 1.0),
      child: Row {
        main_axis_size: MainAxisSize::Min,
        children: [
          icon_button(Icons::GRID, MUTED, grid, move || to_grid.set(true)),
          icon_button(Icons::LIST, MUTED, !grid, move || to_list.set(false)),
        ],
      },
    });
    Some(ui!(Container {
      height: 34.0,
      color: PANEL,
      padding: Padding::symmetric(6.0, 0.0),
      alignment: Alignment::CENTER_LEFT,
      child: Row {
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          create,
          vsep(20.0),
          tap(txt(root, 13.5, MUTED), move || home.go(Place::Root)),
          icon(Icons::CHEVRON_RIGHT, 12.0, MUTED),
          bold(here, 13.5, TEXT),
          gap(12.0),
          SizedBox { width: 220.0, child: search_field(a.search.clone()) },
          Spacer {},
          toggle,
          gap(6.0),
          filter,
        ],
      },
    }))
  }
}

#[derive(Widget)]
struct Sidebar {
  state: EditorState,
}

impl Element for Sidebar {
  fn build(&self, _: &Context) -> Option<Widget> {
    let a = &self.state.assets;
    let place = a.place.get();
    let heading = |text: &str| {
      ui!(Container {
        padding: Padding { left: 10.0, top: 8.0, bottom: 4.0 },
        child: bold(text, 11.5, DIM),
      })
    };
    let entry = |to: Place, ico: IconData, label: &'static str, indent: f32| {
      let a = a.clone();
      let on = place == to;
      let body = ui!(Container {
        height: 26.0,
        radius: 4.0,
        margin: Padding::symmetric(4.0, 0.0),
        color: on.then_some(FIELD),
        padding: Padding { left: 8.0 + indent },
        alignment: Alignment::CENTER_LEFT,
        child: Row {
          spacing: 8.0,
          main_axis_size: MainAxisSize::Min,
          cross_axis_alignment: CrossAxisAlignment::Center,
          children: [icon(ico, 14.0, AMBER), txt(label, 13.0, TEXT)],
        },
      });
      tap(body, move || a.go(to))
    };
    let mut kids = vec![heading("FAVORITES")];
    for (label, kind) in FAVORITES {
      kids.push(entry(Place::Kind(kind), Icons::STAR_BORDER, label, 0.0));
    }
    kids.push(ui!(Container { height: 1.0, color: BORDER, margin: Padding { top: 6.0 } }));
    kids.push(heading("FOLDERS"));
    kids.push(entry(Place::Root, Icons::FOLDER_OPEN, "Assets", 0.0));
    for (i, name) in FOLDERS.iter().enumerate() {
      kids.push(entry(Place::Folder(i), Icons::FOLDER, name, 16.0));
    }
    Some(ui!(Container { color: BG, child: ListView { spacing: 1.0, children: kids } }))
  }
}

/// The current place's entries; clicking selects, clicking a selected folder opens it.
#[derive(Widget)]
struct Content {
  state: EditorState,
}

impl Element for Content {
  fn build(&self, _: &Context) -> Option<Widget> {
    let a = &self.state.assets;
    let items = contents(a.place.get(), &a.search.get());
    let selected = a.selected.get();
    let grid = a.grid.get();
    if items.is_empty() {
      return Some(ui!(Container {
        color: SURFACE,
        alignment: Alignment::CENTER,
        child: txt("No assets here", 12.5, DIM),
      }));
    }
    let cells = items.into_iter().map(|(name, kind)| {
      let on = selected == Some(name);
      let a = a.clone();
      let pick = move || match (kind, on) {
        (AssetKind::Folder, true) => {
          let i = FOLDERS.iter().position(|f| *f == name).unwrap_or(0);
          a.go(Place::Folder(i));
        }
        _ => a.selected.set(Some(name)),
      };
      let cell = if grid { tile(name, kind, on) } else { list_row(name, kind, on) };
      tap(cell, pick)
    });
    let body = if grid {
      ui!(Wrap { spacing: 10.0, run_spacing: 10.0, children: cells })
    } else {
      ui!(Column { main_axis_size: MainAxisSize::Min, children: cells })
    };
    Some(ui!(Container {
      color: SURFACE,
      child: ListView { padding: Padding::all(10.0), children: [body] },
    }))
  }
}

fn tile(name: &'static str, kind: AssetKind, on: bool) -> Widget {
  let (ico, color, _, _) = kind.look();
  let glyph = icon(ico, 28.0, color);
  // Folders get a translucent front flap: a custom path icon under the Lucide outline.
  let glyph = match kind {
    AssetKind::Folder => {
      ui!(Stack { children: [icon(FOLDER_FLAP, 28.0, color.with_opacity(0.3)), glyph] })
    }
    _ => glyph,
  };
  ui!(Column {
    spacing: 5.0,
    main_axis_size: MainAxisSize::Min,
    cross_axis_alignment: CrossAxisAlignment::Center,
    children: [
      Container {
        width: 48.0,
        height: 48.0,
        radius: 6.0,
        color: if on { SELECTED } else { PANEL },
        alignment: Alignment::CENTER,
        child: glyph,
      },
      SizedBox {
        width: 78.0,
        child: Center { child: clipped(name, 12.0, if on { TEXT } else { MUTED }) }
      },
    ],
  })
}

fn list_row(name: &'static str, kind: AssetKind, on: bool) -> Widget {
  let (ico, color, label, _) = kind.look();
  ui!(Container {
    height: 24.0,
    radius: 3.0,
    color: on.then_some(SELECTED),
    padding: Padding::symmetric(8.0, 0.0),
    alignment: Alignment::CENTER_LEFT,
    child: Row {
      spacing: 8.0,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [icon(ico, 14.0, color), txt(name, 12.5, TEXT), Spacer {}, txt(label, 12.0, DIM)],
    },
  })
}

/// Item count, selection and the import progress bar.
#[derive(Widget)]
struct Footer {
  state: EditorState,
}

impl Element for Footer {
  fn build(&self, _: &Context) -> Option<Widget> {
    let a = &self.state.assets;
    let count = contents(a.place.get(), &a.search.get()).len();
    let selected = a.selected.get().unwrap_or("None");
    Some(ui!(Container {
      height: 22.0,
      color: PANEL,
      padding: Padding::symmetric(10.0, 0.0),
      alignment: Alignment::CENTER_LEFT,
      child: Row {
        spacing: 20.0,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          txt(format!("{count} items"), 12.0, DIM),
          txt(format!("Selected: {selected}"), 12.0, DIM),
          Spacer {},
          Stack {
            children: [
              Container {
                width: 150.0,
                height: 7.0,
                radius: 3.5,
                color: SURFACE,
                border: Border::new(BORDER, 1.0),
              },
              Container { width: 100.0, height: 7.0, radius: 3.5, color: Color::hex(0x1E4FB8) },
            ],
          },
        ],
      },
    }))
  }
}

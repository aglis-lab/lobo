//! The HIERARCHY panel: the scene tree, collapsible and searchable.

use lobo::*;

use crate::icons::icon;
use crate::{
  ACCENT, BG, DIM, EditorState, MUTED, PANEL, SELECTED, TEXT, Transform, bold, gap, hline,
  icon_box, icon_button, status_dropdown, tap, txt,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
  Camera,
  Light,
  Group,
  Mesh,
  Empty,
  Prefab,
}

impl Kind {
  pub fn icon(self) -> IconData {
    match self {
      Kind::Camera => Icons::CAMERA,
      Kind::Light => Icons::LIGHTBULB,
      Kind::Group => Icons::LAYERS,
      Kind::Mesh | Kind::Prefab => Icons::BOX,
      Kind::Empty => Icons::CIRCLE,
    }
  }
}

pub struct Item {
  pub name: &'static str,
  pub depth: usize,
  pub kind: Kind,
}

const fn item(name: &'static str, depth: usize, kind: Kind) -> Item {
  Item { name, depth, kind }
}

/// The scene tree in display order; an item's children follow it with a larger depth.
pub const ITEMS: [Item; 18] = [
  item("Main Camera", 0, Kind::Camera),
  item("Directional Light", 0, Kind::Light),
  item("Environment", 0, Kind::Group),
  item("Ground Plane", 1, Kind::Mesh),
  item("Sky Sphere", 1, Kind::Mesh),
  item("Ambient Light", 1, Kind::Light),
  item("Post Processing", 1, Kind::Empty),
  item("Player", 0, Kind::Prefab),
  item("Character Mesh", 1, Kind::Mesh),
  item("Collision Box", 1, Kind::Mesh),
  item("Camera Rig", 1, Kind::Empty),
  item("Level Geometry", 0, Kind::Group),
  item("Building_01", 1, Kind::Mesh),
  item("Building_02", 1, Kind::Mesh),
  item("Terrain", 1, Kind::Mesh),
  item("Props", 1, Kind::Group),
  item("Barrel", 2, Kind::Mesh),
  item("Crate", 2, Kind::Mesh),
];

const CREATE: [&str; 4] = ["Empty", "Cube", "Sphere", "Light"];

pub fn index_of(name: &str) -> usize {
  ITEMS.iter().position(|it| it.name == name).unwrap_or(0)
}

pub fn has_children(i: usize) -> bool {
  ITEMS.get(i + 1).is_some_and(|next| next.depth > ITEMS[i].depth)
}

/// Whether item `i` is `ancestor` or inside it.
pub fn is_within(i: usize, ancestor: usize) -> bool {
  i >= ancestor && ITEMS[ancestor..=i].iter().skip(1).all(|it| it.depth > ITEMS[ancestor].depth)
}

/// Whether item `i` and every parent of it are active.
pub fn is_active(active: &[bool], i: usize) -> bool {
  (0..=i).filter(|&j| is_within(i, j)).all(|j| active[j])
}

/// The rows to show: a search lists every match; otherwise collapsed groups hide their
/// children.
pub fn visible_rows(expanded: &[bool], query: &str) -> Vec<usize> {
  let query = query.trim().to_lowercase();
  if !query.is_empty() {
    return (0..ITEMS.len()).filter(|&i| ITEMS[i].name.to_lowercase().contains(&query)).collect();
  }
  let mut rows = Vec::new();
  let mut collapsed_at: Option<usize> = None;
  for (i, it) in ITEMS.iter().enumerate() {
    match collapsed_at {
      Some(depth) if it.depth > depth => continue,
      _ => collapsed_at = None,
    }
    rows.push(i);
    if has_children(i) && !expanded[i] {
      collapsed_at = Some(it.depth);
    }
  }
  rows
}

pub fn initial_transforms() -> Vec<Transform> {
  let t = |pos, rot, scale| Transform { pos, rot, scale };
  ITEMS
    .iter()
    .map(|it| match it.name {
      "Main Camera" => t([0.0, 3.0, 4.0], [15.0, 0.0, 0.0], [1.0; 3]),
      "Directional Light" => t([0.0, 8.0, 0.0], [50.0, -30.0, 0.0], [1.0; 3]),
      "Player" => t([0.0, 0.0, -5.0], [0.0; 3], [1.0; 3]),
      "Character Mesh" => t([0.0, 1.2, -5.0], [0.0, 90.0, 0.0], [1.0; 3]),
      "Crate" => t([1.6, 0.4, -7.0], [0.0, 25.0, 0.0], [0.8; 3]),
      "Barrel" => t([-2.6, 0.5, -5.8], [0.0; 3], [0.7, 1.0, 0.7]),
      "Building_01" => t([-8.0, 3.0, -16.0], [0.0; 3], [4.0, 6.0, 4.0]),
      "Building_02" => t([9.0, 2.5, -18.0], [0.0; 3], [5.0, 5.0, 4.0]),
      _ => t([0.0; 3], [0.0; 3], [1.0; 3]),
    })
    .collect()
}

/// Tree expansion, the objects' active flags and the search query.
#[derive(Clone)]
pub struct TreeState {
  pub expanded: Signal<Vec<bool>>,
  /// The inspector's checkbox; an inactive object hides its children too.
  pub active: Signal<Vec<bool>>,
  pub search: Signal<String>,
}

impl TreeState {
  pub fn new() -> Self {
    TreeState {
      expanded: Signal::new(vec![true; ITEMS.len()]),
      active: Signal::new(vec![true; ITEMS.len()]),
      search: Signal::new(String::new()),
    }
  }
}

/// A search box: a `TextField` with a magnifier prefix icon.
pub fn search_field(controller: Signal<String>) -> Widget {
  ui!(SizedBox {
    height: 24.0,
    child: TextField { controller, hint: "Search...", prefix_icon: Icons::SEARCH },
  })
}

#[derive(Widget)]
pub struct Hierarchy {
  pub state: EditorState,
}

impl Element for Hierarchy {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let plus = icon_box(Icons::ADD, MUTED, false);
    let create = status_dropdown(s, "create", plus, "Create (not in this demo): ", &CREATE);
    let expanded = s.tree.expanded.clone();
    let header = ui!(Container {
      height: 31.0,
      color: PANEL,
      padding: Padding { left: 8.0, right: 4.0 },
      alignment: Alignment::CENTER_LEFT,
      child: Row {
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          bold("HIERARCHY", 12.0, MUTED),
          Spacer {},
          create,
          icon_button(Icons::MORE_VERT, MUTED, false, move || {
            // Collapse everything, or expand it all again.
            let all_open = expanded.peek().iter().all(|e| *e);
            expanded.set(vec![!all_open; ITEMS.len()]);
          }),
        ],
      },
    });
    Some(ui!(Column {
      cross_axis_alignment: CrossAxisAlignment::Stretch,
      children: [
        header,
        hline(),
        Container {
          color: PANEL,
          padding: Padding::symmetric(4.0, 5.0),
          child: search_field(s.tree.search.clone()),
        },
        hline(),
        Expanded { child: Container { color: BG, child: TreeList { state: s.clone() } } },
      ],
    }))
  }
}

#[derive(Widget)]
struct TreeList {
  state: EditorState,
}

impl Element for TreeList {
  fn build(&self, _: &Context) -> Option<Widget> {
    let s = &self.state;
    let expanded = s.tree.expanded.get();
    let active = s.tree.active.get();
    let selected = s.selected.get();
    let query = s.tree.search.get();
    // Search results are a flat list.
    let flat = !query.trim().is_empty();
    let rows = visible_rows(&expanded, &query);
    let children = rows.into_iter().map(|i| {
      let look =
        Look { expanded: expanded[i], selected: i == selected, active: is_active(&active, i) };
      row(s, i, look, flat)
    });
    Some(ui!(ListView { padding: Padding { top: 4.0, bottom: 4.0 }, children }))
  }
}

/// How a tree row is drawn.
struct Look {
  expanded: bool,
  selected: bool,
  active: bool,
}

fn row(s: &EditorState, i: usize, look: Look, flat: bool) -> Widget {
  let it = &ITEMS[i];
  let prefab = it.kind == Kind::Prefab;
  let (fg, icon_fg) = match (look.selected, look.active, prefab) {
    (true, _, _) => (Color::WHITE, Color::WHITE),
    (false, false, _) => (DIM, DIM),
    (false, true, true) => (ACCENT, ACCENT),
    (false, true, false) => (TEXT, MUTED),
  };
  let (expanded, selected) = (look.expanded, look.selected);
  let chevron = if has_children(i) && !flat {
    let exp = s.tree.expanded.clone();
    let ico = if expanded { Icons::EXPAND_MORE } else { Icons::CHEVRON_RIGHT };
    tap(icon(ico, 12.0, MUTED), move || {
      let mut next = exp.peek();
      next[i] = !next[i];
      exp.set(next);
    })
  } else {
    gap(12.0)
  };
  let sel = s.selected.clone();
  let depth = if flat { 0.0 } else { it.depth as f32 };
  let (kind_icon, label) = (icon(it.kind.icon(), 14.0, icon_fg), txt(it.name, 13.0, fg));
  let body = ui!(Container {
    height: 24.0,
    color: selected.then_some(SELECTED),
    padding: Padding { left: 6.0 + 12.0 * depth },
    alignment: Alignment::CENTER_LEFT,
    child: Row {
      main_axis_size: MainAxisSize::Min,
      cross_axis_alignment: CrossAxisAlignment::Center,
      children: [chevron, gap(3.0), kind_icon, gap(6.0), label],
    },
  });
  tap(body, move || sel.set(i))
}

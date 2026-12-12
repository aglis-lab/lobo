//! Dockable panels with `lobo::dock`: drag a tab onto another group (or a side of one) to
//! dock it, drop it outside the panels to float it, drag the splitters, double-click a tab
//! to maximize it, right-click a tab for its menu.
//!
//! `cargo run --example dock_demo`

use lobo::dock::{ChildSize, DockArea, DockController, DockLayout, PanelDef, PanelRegistry};
use lobo::*;

const FILES: [&str; 3] = ["main.rs", "lib.rs", "Cargo.toml"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
  // Panel state lives outside the panels, so a panel keeps it wherever it is docked.
  let notes = Signal::new("Drag my tab somewhere else: the text stays.".to_string());

  let registry = PanelRegistry::new()
    .panel(PanelDef::new("files", "Files", |_| {
      let rows = FILES.map(|f| ui!(Text { text: f }));
      ui!(ListView { children: rows })
    }))
    .panel(PanelDef::new("notes", "Notes", move |_| ui!(TextField { controller: notes.clone() })))
    .panel(PanelDef::new("log", "Log", |_| ui!(Text { text: "[info] Ready" })));

  // Files on the left, notes on the right, the log below.
  let mut layout = DockLayout::new();
  let (files, notes, log) = (layout.tabs(["files"]), layout.tabs(["notes"]), layout.tabs(["log"]));
  let top = layout.split(
    Axis::Horizontal,
    [(files, ChildSize::Pixels(200.0)), (notes, ChildSize::Fraction(1.0))],
  );
  let root = layout
    .split(Axis::Vertical, [(top, ChildSize::Fraction(1.0)), (log, ChildSize::Pixels(120.0))]);
  layout.set_area("main", root);

  let dock = DockController::new(Signal::new(layout), registry);
  run_app(ui!(App {
    title: "Dock demo",
    theme_mode: ThemeMode::Dark,
    home: DockArea { controller: dock, area: "main" },
  }))
}

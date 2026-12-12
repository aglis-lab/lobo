//! Dockable panels for Lobo apps (docs/docking.md): panels users drag by their tab and
//! drop into a [`DockArea`] as a tab or a split, resizable splits, floating panels,
//! maximize, and layouts that are plain data saved as JSON.
//!
//! ```
//! # extern crate lobo_core as lobo;
//! use lobo::{Axis, Signal, Text, ui};
//! use lobo::dock::{ChildSize, DockArea, DockController, DockLayout, PanelDef, PanelRegistry};
//!
//! let registry = PanelRegistry::new()
//!   .panel(PanelDef::new("files", "Files", |_| ui!(Text { text: "files" })))
//!   .panel(PanelDef::new("editor", "Editor", |_| ui!(Text { text: "editor" })));
//! let mut layout = DockLayout::new();
//! let (files, editor) = (layout.tabs(["files"]), layout.tabs(["editor"]));
//! let root = layout.split(Axis::Horizontal, [(files, ChildSize::Pixels(240.0)), (editor, ChildSize::Fraction(1.0))]);
//! layout.set_area("main", root);
//!
//! let dock = DockController::new(Signal::new(layout.clone()), registry).preset("Default", layout);
//! let _area = ui!(DockArea { controller: dock, area: "main" });
//! ```

mod area;
mod controller;
mod drop;
mod floating;
mod persist;
mod registry;
mod split;
mod tabs;
mod theme;
mod tree;

pub use area::{DockArea, PanelFilter};
pub use controller::DockController;
pub use registry::{DefaultLocation, PanelCx, PanelDef, PanelRegistry};
pub use theme::DockTheme;
pub use tree::{
  AreaId, ChildSize, DockLayout, DockNode, DockRect, DockTree, DropTarget, FloatHost,
  FloatingPanel, LAYOUT_VERSION, Location, NodeId, PanelId, Side,
};

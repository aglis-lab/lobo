//! Panels: what each kind is called, how it is built and where it opens.

use std::rc::Rc;

use crate::{IconData, Signal, Size, Widget};

use crate::dock::tree::PanelId;

/// Where [`DockController::open`](crate::dock::DockController::open) puts a panel that is not in
/// the layout: next to an open panel with the same location, else at that edge of the
/// main area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DefaultLocation {
  Left,
  Right,
  Bottom,
  #[default]
  Center,
  Float,
}

/// One kind of panel.
#[derive(Clone)]
pub struct PanelDef {
  pub kind: String,
  pub title: String,
  pub icon: Option<IconData>,
  /// Builds the panel's content each time it is shown.
  pub build: Rc<dyn Fn(&PanelCx) -> Widget>,
  pub closable: bool,
  /// Whether more instances (`"inspector#2"`) may be open at once.
  pub multi_instance: bool,
  /// Splitters, drops and floating resizes keep the panel at least this big.
  pub min_size: Size,
  pub default_location: DefaultLocation,
}

impl PanelDef {
  pub fn new(
    kind: impl Into<String>,
    title: impl Into<String>,
    build: impl Fn(&PanelCx) -> Widget + 'static,
  ) -> Self {
    PanelDef {
      kind: kind.into(),
      title: title.into(),
      icon: None,
      build: Rc::new(build),
      closable: true,
      multi_instance: false,
      min_size: Size::new(120.0, 80.0),
      default_location: DefaultLocation::Center,
    }
  }

  pub fn icon(mut self, icon: IconData) -> Self {
    self.icon = Some(icon);
    self
  }

  pub fn closable(mut self, closable: bool) -> Self {
    self.closable = closable;
    self
  }

  pub fn multi_instance(mut self, multi: bool) -> Self {
    self.multi_instance = multi;
    self
  }

  pub fn min_size(mut self, size: Size) -> Self {
    self.min_size = size;
    self
  }

  pub fn default_location(mut self, location: DefaultLocation) -> Self {
    self.default_location = location;
    self
  }
}

/// What a panel's builder gets.
pub struct PanelCx {
  /// The panel, with its instance number.
  pub id: PanelId,
  pub(crate) focused: Signal<Option<PanelId>>,
  pub(crate) size: Signal<Size>,
}

impl PanelCx {
  /// Whether this panel was the last one clicked or keyboard-focused. Reading it rebuilds
  /// the panel when that changes.
  pub fn focused(&self) -> bool {
    self.focused.with(|f| f.as_ref() == Some(&self.id))
  }

  /// The panel's content size from the last layout. Reading it rebuilds the panel when
  /// that changes.
  pub fn size(&self) -> Size {
    self.size.get()
  }
}

/// The panel kinds an app has, by kind.
#[derive(Clone, Default)]
pub struct PanelRegistry {
  defs: Vec<PanelDef>,
}

impl PanelRegistry {
  pub fn new() -> Self {
    PanelRegistry::default()
  }

  /// Adds (or replaces) the panel kind `def.kind`.
  pub fn panel(mut self, def: PanelDef) -> Self {
    self.defs.retain(|d| d.kind != def.kind);
    self.defs.push(def);
    self
  }

  pub fn get(&self, kind: &str) -> Option<&PanelDef> {
    self.defs.iter().find(|d| d.kind == kind)
  }

  /// Every panel kind, in the order added (e.g. for a "Window" menu).
  pub fn defs(&self) -> &[PanelDef] {
    &self.defs
  }

  /// Whether `id` names a registered kind, with an instance it allows.
  pub fn knows(&self, id: &PanelId) -> bool {
    self.get(&id.kind).is_some_and(|d| id.instance == 1 || d.multi_instance)
  }

  /// The panel's minimum size (zero for an unknown kind).
  pub(crate) fn min_size(&self, id: &PanelId) -> Size {
    self.get(&id.kind).map_or(Size::ZERO, |d| d.min_size)
  }
}

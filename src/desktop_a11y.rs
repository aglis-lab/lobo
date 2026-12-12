//! Desktop accessibility bridge consuming incremental [`lobo::AccessibilityUpdate`]s from
//! [`lobo::EngineTick`].
//!
//! Maintains the synchronized platform semantic tree mirror, exposes a pluggable sink for
//! OS-specific assistive APIs (macOS `NSAccessibility`, Windows UIA, Linux AT-SPI / AccessKit),
//! and logs live-region announcements.

use std::collections::HashMap;

use lobo::{AccessibilityTree, AccessibilityUpdate, LiveRegion, SemanticsId, SemanticsNode};

/// Pluggable sink invoked whenever the semantic tree changes on a desktop host.
pub type AccessibilitySink = Box<dyn FnMut(&AccessibilityUpdate, &AccessibilityTree)>;

/// Synchronized desktop accessibility adapter owned by `WindowHost`.
pub struct DesktopAccessibilityAdapter {
  root: SemanticsId,
  focus: Option<SemanticsId>,
  nodes: HashMap<SemanticsId, SemanticsNode>,
  sink: Option<AccessibilitySink>,
}

impl Default for DesktopAccessibilityAdapter {
  fn default() -> Self {
    Self::new()
  }
}

impl DesktopAccessibilityAdapter {
  pub fn new() -> Self {
    DesktopAccessibilityAdapter {
      root: SemanticsId(0),
      focus: None,
      nodes: HashMap::new(),
      sink: None,
    }
  }

  /// Installs a platform sink (e.g. AccessKit / UIA / AT-SPI / NSAccessibility forwarder).
  pub fn with_sink(mut self, sink: AccessibilitySink) -> Self {
    self.sink = Some(sink);
    self
  }

  /// Applies an incremental [`AccessibilityUpdate`] emitted by [`lobo::Engine::tick`].
  pub fn apply_update(&mut self, update: &AccessibilityUpdate) {
    self.root = update.root;
    self.focus = update.focus;
    for removed in &update.removed {
      self.nodes.remove(removed);
    }
    for node in &update.updated {
      if node.data.live_region != LiveRegion::None
        && let Some(label) = &node.data.label
      {
        log::debug!("a11y live region ({:?}): {}", node.data.live_region, label);
      }
      self.nodes.insert(node.id, node.clone());
    }
    if self.sink.is_some() {
      let snapshot = self.snapshot();
      if let Some(sink) = &mut self.sink {
        sink(update, &snapshot);
      }
    }
  }

  /// Returns the currently focused semantic node, if any.
  pub fn focused_node(&self) -> Option<&SemanticsNode> {
    self.focus.and_then(|id| self.nodes.get(&id))
  }

  /// Returns a complete [`AccessibilityTree`] snapshot of the mirrored state.
  pub fn snapshot(&self) -> AccessibilityTree {
    let mut nodes: Vec<SemanticsNode> = self.nodes.values().cloned().collect();
    nodes.sort_by_key(|n| n.id.0);
    AccessibilityTree { root: self.root, focus: self.focus, nodes }
  }
}

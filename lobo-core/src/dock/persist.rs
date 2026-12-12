//! Saving and loading layouts as JSON.

use anyhow::{Context as _, bail};
use serde_json::Value;

use crate::dock::tree::{DockLayout, DockNode, LAYOUT_VERSION, PanelId};

impl DockLayout {
  /// The layout as pretty-printed JSON.
  pub fn to_json(&self) -> String {
    serde_json::to_string_pretty(self).expect("a layout always serializes")
  }

  /// Reads a layout saved with [`DockLayout::to_json`], migrating older versions. Panels
  /// `keep` refuses (e.g. kinds no longer registered) are dropped; the rest survives.
  pub fn from_json(json: &str, keep: impl Fn(&PanelId) -> bool) -> anyhow::Result<DockLayout> {
    let value: Value = serde_json::from_str(json).context("layout is not valid JSON")?;
    let mut layout: DockLayout =
      serde_json::from_value(migrate(value)?).context("layout has an unknown shape")?;
    layout.retain_panels(keep);
    Ok(layout)
  }

  /// Removes every panel `keep` refuses, then normalizes.
  pub fn retain_panels(&mut self, keep: impl Fn(&PanelId) -> bool) {
    fn retain(node: &mut DockNode, keep: &dyn Fn(&PanelId) -> bool) {
      match node {
        DockNode::Tabs { panels, active, .. } => {
          let shown = panels.get(*active).cloned();
          panels.retain(|p| keep(p));
          *active = shown.and_then(|s| panels.iter().position(|p| *p == s)).unwrap_or(0);
        }
        DockNode::Split { children, .. } => children.iter_mut().for_each(|c| retain(c, keep)),
        DockNode::Empty => {}
      }
    }
    for tree in self.areas.values_mut() {
      retain(&mut tree.root, &keep);
      tree.floating.iter_mut().for_each(|f| retain(&mut f.node, &keep));
    }
    self.normalize();
  }
}

/// Brings a saved layout up to [`LAYOUT_VERSION`]. Version 1 is the first format, so
/// there is nothing to convert yet; newer versions than this build knows are refused.
fn migrate(value: Value) -> anyhow::Result<Value> {
  let version = value.get("version").and_then(Value::as_u64).context("layout has no version")?;
  if version > u64::from(LAYOUT_VERSION) {
    bail!("layout version {version} is newer than this build supports ({LAYOUT_VERSION})");
  }
  Ok(value)
}

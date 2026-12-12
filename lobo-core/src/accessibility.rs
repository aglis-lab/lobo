//! Cross-platform semantic accessibility tree (`Semantics`, `SemanticsNode`, `AccessibilityTree`,
//! incremental `AccessibilityUpdate`, and assistive action dispatch).
//!
//! Widgets register semantic metadata during `paint` (replayed automatically on cached display
//! lists via `WalkEvent::Semantics`), and [`crate::Engine`] emits incremental
//! [`AccessibilityUpdate`]s on every [`crate::EngineTick`] for Desktop (NSAccessibility / UIA /
//! AT-SPI), Web (ARIA Shadow DOM), iOS (`UIAccessibilityElement`), and Android
//! (`AccessibilityNodeProvider`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Rect, Size};
use crate::signal::wake;
use crate::{Callback, Element, Widget};

/// Stable identifier for one node in the [`AccessibilityTree`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SemanticsId(pub u64);

/// Platform-neutral semantic role mapped to ARIA / NSAccessibility / UIA / AT-SPI / UIKit / Android.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AccessibilityRole {
  Window,
  #[default]
  Generic,
  Text,
  Heading,
  Button,
  TextField,
  Checkbox,
  Radio,
  Switch,
  Slider,
  Tab,
  /// A row of `Tab`s.
  TabList,
  /// The content shown for the selected `Tab`.
  TabPanel,
  /// A divider between two panes; its value is the position (e.g. a percentage).
  Separator,
  ListItem,
  Dialog,
  Image,
  Navigation,
  Link,
  ProgressBar,
}

impl AccessibilityRole {
  /// Standard WAI-ARIA role attribute string for Web accessibility mirroring.
  pub const fn aria_role(self) -> &'static str {
    match self {
      AccessibilityRole::Window => "application",
      AccessibilityRole::Generic => "group",
      AccessibilityRole::Text => "text",
      AccessibilityRole::Heading => "heading",
      AccessibilityRole::Button => "button",
      AccessibilityRole::TextField => "textbox",
      AccessibilityRole::Checkbox => "checkbox",
      AccessibilityRole::Radio => "radio",
      AccessibilityRole::Switch => "switch",
      AccessibilityRole::Slider => "slider",
      AccessibilityRole::Tab => "tab",
      AccessibilityRole::TabList => "tablist",
      AccessibilityRole::TabPanel => "tabpanel",
      AccessibilityRole::Separator => "separator",
      AccessibilityRole::ListItem => "listitem",
      AccessibilityRole::Dialog => "dialog",
      AccessibilityRole::Image => "img",
      AccessibilityRole::Navigation => "navigation",
      AccessibilityRole::Link => "link",
      AccessibilityRole::ProgressBar => "progressbar",
    }
  }
}

/// Live-region announcement politeness for dynamic alerts, snack bars, and dialogs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LiveRegion {
  #[default]
  None,
  Polite,
  Assertive,
}

/// Supported assistive action capability advertised by a [`SemanticsNode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccessibilityActionKind {
  Click,
  Focus,
  Increment,
  Decrement,
  SetText,
  ScrollUp,
  ScrollDown,
  Dismiss,
}

/// Assistive action invoked by a screen reader or platform accessibility bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessibilityAction {
  Click,
  Focus,
  Increment,
  Decrement,
  SetText(String),
  ScrollUp,
  ScrollDown,
  Dismiss,
}

/// Semantic properties describing a widget for assistive technologies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SemanticsData {
  pub role: AccessibilityRole,
  pub label: Option<String>,
  pub value: Option<String>,
  pub hint: Option<String>,
  /// `Some(true)` checked/on, `Some(false)` unchecked/off, `None` not toggleable (or mixed).
  pub checked: Option<bool>,
  /// `true` for tristate indeterminate checkboxes (`aria-checked="mixed"`).
  pub mixed: bool,
  pub selected: bool,
  pub disabled: bool,
  pub focused: bool,
  pub live_region: LiveRegion,
  pub actions: Vec<AccessibilityActionKind>,
}

/// One positioned node in an [`AccessibilityTree`].
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticsNode {
  pub id: SemanticsId,
  pub x: f32,
  pub y: f32,
  pub width: f32,
  pub height: f32,
  pub data: SemanticsData,
  pub children: Vec<SemanticsId>,
}

impl SemanticsNode {
  pub fn bounds(&self) -> Rect {
    Rect::new(self.x, self.y, self.width, self.height)
  }

  fn to_json_value(&self) -> serde_json::Value {
    let actions: Vec<String> = self.data.actions.iter().map(|a| format!("{a:?}")).collect();
    let children: Vec<u64> = self.children.iter().map(|c| c.0).collect();
    serde_json::json!({
      "id": self.id.0,
      "x": self.x,
      "y": self.y,
      "width": self.width,
      "height": self.height,
      "data": {
        "role": format!("{:?}", self.data.role),
        "label": self.data.label,
        "value": self.data.value,
        "hint": self.data.hint,
        "checked": self.data.checked,
        "mixed": self.data.mixed,
        "selected": self.data.selected,
        "disabled": self.data.disabled,
        "focused": self.data.focused,
        "live_region": format!("{:?}", self.data.live_region),
        "actions": actions,
      },
      "children": children,
    })
  }
}

/// Complete semantic tree snapshot produced after painting a frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessibilityTree {
  pub root: SemanticsId,
  pub focus: Option<SemanticsId>,
  pub nodes: Vec<SemanticsNode>,
}

impl AccessibilityTree {
  /// Computes an incremental delta from `previous` to `self`.
  pub fn diff(&self, previous: &AccessibilityTree) -> AccessibilityUpdate {
    let prev_map: HashMap<SemanticsId, &SemanticsNode> =
      previous.nodes.iter().map(|n| (n.id, n)).collect();
    let cur_map: HashMap<SemanticsId, &SemanticsNode> =
      self.nodes.iter().map(|n| (n.id, n)).collect();

    let mut updated = Vec::new();
    for node in &self.nodes {
      if prev_map.get(&node.id).is_none_or(|old| *old != node) {
        updated.push(node.clone());
      }
    }
    let mut removed = Vec::new();
    for old in &previous.nodes {
      if !cur_map.contains_key(&old.id) {
        removed.push(old.id);
      }
    }
    let focus_changed = self.focus != previous.focus;
    AccessibilityUpdate { root: self.root, focus: self.focus, focus_changed, updated, removed }
  }

  /// Serializes this tree to JSON for platform accessibility bridges (FFI / AccessKit / Web).
  pub fn to_json(&self) -> String {
    let nodes: Vec<serde_json::Value> =
      self.nodes.iter().map(SemanticsNode::to_json_value).collect();
    serde_json::json!({
      "root": self.root.0,
      "focus": self.focus.map(|f| f.0),
      "nodes": nodes,
    })
    .to_string()
  }
}

/// Incremental accessibility update emitted on [`crate::EngineTick`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessibilityUpdate {
  pub root: SemanticsId,
  pub focus: Option<SemanticsId>,
  pub focus_changed: bool,
  pub updated: Vec<SemanticsNode>,
  pub removed: Vec<SemanticsId>,
}

impl AccessibilityUpdate {
  pub fn is_empty(&self) -> bool {
    self.updated.is_empty() && self.removed.is_empty() && !self.focus_changed
  }

  pub fn to_json(&self) -> String {
    let updated: Vec<serde_json::Value> =
      self.updated.iter().map(SemanticsNode::to_json_value).collect();
    let removed: Vec<u64> = self.removed.iter().map(|r| r.0).collect();
    serde_json::json!({
      "root": self.root.0,
      "focus": self.focus.map(|f| f.0),
      "focus_changed": self.focus_changed,
      "updated": updated,
      "removed": removed,
    })
    .to_string()
  }
}

pub(crate) type SemanticsActionHandler = Rc<dyn Fn(&AccessibilityAction) -> bool>;

#[derive(Clone)]
pub(crate) struct RegisteredSemantics {
  pub(crate) id: SemanticsId,
  pub(crate) rect: Rect,
  pub(crate) data: SemanticsData,
  pub(crate) handler: Option<SemanticsActionHandler>,
}

#[derive(Default)]
pub(crate) struct A11yFrameState {
  nodes: Vec<RegisteredSemantics>,
  handlers: HashMap<SemanticsId, SemanticsActionHandler>,
}

thread_local! {
  static A11Y_STATE: RefCell<A11yFrameState> = RefCell::new(A11yFrameState::default());
}

/// Exchanges this window's semantics with `other` (see `window`).
pub(crate) fn swap_window_state(other: &mut A11yFrameState) {
  A11Y_STATE.with(|s| std::mem::swap(&mut *s.borrow_mut(), other));
}

pub(crate) fn begin_frame() {
  A11Y_STATE.with(|s| {
    let mut st = s.borrow_mut();
    st.nodes.clear();
    st.handlers.clear();
  });
}

pub(crate) fn register(entry: RegisteredSemantics) {
  A11Y_STATE.with(|s| {
    let mut st = s.borrow_mut();
    if let Some(h) = entry.handler.clone() {
      st.handlers.insert(entry.id, h);
    }
    st.nodes.push(entry);
  });
}

/// Builds a snapshot of the [`AccessibilityTree`] from the last painted frame.
pub fn current_accessibility_tree(viewport: Size) -> AccessibilityTree {
  A11Y_STATE.with(|s| {
    let st = s.borrow();
    let root_id = SemanticsId(0);
    let mut child_ids = Vec::with_capacity(st.nodes.len());
    let mut focus = None;
    let mut nodes = Vec::with_capacity(st.nodes.len() + 1);
    for reg in &st.nodes {
      child_ids.push(reg.id);
      if reg.data.focused {
        focus = Some(reg.id);
      }
    }
    nodes.push(SemanticsNode {
      id: root_id,
      x: 0.0,
      y: 0.0,
      width: viewport.width,
      height: viewport.height,
      data: SemanticsData { role: AccessibilityRole::Window, ..Default::default() },
      children: child_ids,
    });
    for reg in &st.nodes {
      nodes.push(SemanticsNode {
        id: reg.id,
        x: reg.rect.x,
        y: reg.rect.y,
        width: reg.rect.width,
        height: reg.rect.height,
        data: reg.data.clone(),
        children: Vec::new(),
      });
    }
    AccessibilityTree { root: root_id, focus, nodes }
  })
}

/// Dispatches an [`AccessibilityAction`] to the semantic node with `id`.
pub fn dispatch_accessibility_action(id: SemanticsId, action: AccessibilityAction) -> bool {
  let handler = A11Y_STATE.with(|s| s.borrow().handlers.get(&id).cloned());
  if let Some(cb) = handler
    && cb(&action)
  {
    wake();
    return true;
  }
  false
}

/// Clears accessibility state (useful in tests).
pub fn clear_accessibility_state() {
  A11Y_STATE.with(|s| *s.borrow_mut() = A11yFrameState::default());
}

// ---------------------------------------------------------------------------
// Semantics widget
// ---------------------------------------------------------------------------

/// Annotates `child` with explicit accessibility metadata (Flutter's `Semantics`).
#[derive(Widget)]
#[non_exhaustive]
pub struct Semantics {
  #[widget(optional)]
  pub role: AccessibilityRole,
  #[widget(optional)]
  pub label: Option<String>,
  #[widget(optional)]
  pub value: Option<String>,
  #[widget(optional)]
  pub hint: Option<String>,
  #[widget(optional)]
  pub checked: Option<bool>,
  #[widget(optional)]
  pub selected: bool,
  #[widget(optional)]
  pub disabled: bool,
  #[widget(optional)]
  pub live_region: LiveRegion,
  #[widget(optional)]
  pub on_tap: Option<Callback>,
  pub child: Widget,
}

impl Element for Semantics {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let mut actions = Vec::new();
    let handler: Option<SemanticsActionHandler> = if let Some(cb) = self.on_tap.clone() {
      actions.push(AccessibilityActionKind::Click);
      Some(Rc::new(move |act: &AccessibilityAction| {
        if matches!(act, AccessibilityAction::Click) {
          cb.call();
          true
        } else {
          false
        }
      }))
    } else {
      None
    };
    cx.register_semantics(
      SemanticsData {
        role: self.role,
        label: self.label.clone(),
        value: self.value.clone(),
        hint: self.hint.clone(),
        checked: self.checked,
        mixed: false,
        selected: self.selected,
        disabled: self.disabled,
        focused: cx.is_focused(),
        live_region: self.live_region,
        actions,
      },
      handler,
    );
    cx.paint_children();
  }
}

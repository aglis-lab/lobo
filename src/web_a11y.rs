//! Web ARIA Shadow DOM mirror (`wasm32-unknown-unknown`).
//!
//! Creates a visually hidden, screen-reader-navigable Shadow DOM overlay aligned with the
//! `<canvas>` bounds so VoiceOver, NVDA, JAWS, TalkBack, and ChromeVox can read roles, labels,
//! states, live regions, and trigger click actions on canvas-rendered Lobo widgets.

#![cfg(target_arch = "wasm32")]

use std::collections::HashMap;
use std::rc::Rc;

use lobo::{AccessibilityAction, AccessibilityUpdate, LiveRegion, SemanticsId, SemanticsNode};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{Document, Element, HtmlElement, ShadowRoot, ShadowRootInit, ShadowRootMode};

/// Mirrors Lobo's semantic tree into an Open Shadow DOM layer of ARIA elements.
pub struct WebAriaMirror {
  document: Document,
  shadow: ShadowRoot,
  elements: HashMap<SemanticsId, Element>,
  on_action: Rc<dyn Fn(SemanticsId, AccessibilityAction)>,
}

impl WebAriaMirror {
  /// Mounts the Shadow DOM accessibility mirror inside `document.body()`.
  pub fn mount(
    document: &Document,
    on_action: impl Fn(SemanticsId, AccessibilityAction) + 'static,
  ) -> Result<Self, JsValue> {
    let host: HtmlElement = document.create_element("div")?.dyn_into()?;
    let _ = host.set_attribute("data-lobo-a11y", "true");
    let style = host.style();
    let _ = style.set_property("position", "fixed");
    let _ = style.set_property("inset", "0");
    let _ = style.set_property("pointer-events", "none");
    let _ = style.set_property("overflow", "hidden");
    let _ = style.set_property("z-index", "1");

    let init = ShadowRootInit::new(ShadowRootMode::Open);
    let shadow = host.attach_shadow(&init)?;
    if let Some(body) = document.body() {
      body.append_child(&host)?;
    }

    Ok(WebAriaMirror {
      document: document.clone(),
      shadow,
      elements: HashMap::new(),
      on_action: Rc::new(on_action),
    })
  }

  /// Applies an incremental [`AccessibilityUpdate`] to the Shadow DOM mirror.
  pub fn apply_update(&mut self, update: &AccessibilityUpdate) {
    for id in &update.removed {
      if let Some(el) = self.elements.remove(id) {
        el.remove();
      }
    }
    for node in &update.updated {
      if node.id == update.root {
        continue;
      }
      self.upsert_node(node);
    }
    if update.focus_changed
      && let Some(fid) = update.focus
      && let Some(el) = self.elements.get(&fid)
      && let Ok(html) = el.clone().dyn_into::<HtmlElement>()
    {
      let _ = html.focus();
    }
  }

  fn upsert_node(&mut self, node: &SemanticsNode) {
    let el = if let Some(existing) = self.elements.get(&node.id) {
      existing.clone()
    } else {
      let Ok(created) = self.document.create_element("div") else { return };
      let id = node.id;
      let cb_action = self.on_action.clone();
      let click_cb = Closure::<dyn FnMut()>::new(move || {
        cb_action(id, AccessibilityAction::Click);
      });
      let _ = created.add_event_listener_with_callback("click", click_cb.as_ref().unchecked_ref());
      click_cb.forget();
      let _ = self.shadow.append_child(&created);
      self.elements.insert(id, created.clone());
      created
    };

    let _ = el.set_attribute("role", node.data.role.aria_role());
    if let Some(label) = &node.data.label {
      let _ = el.set_attribute("aria-label", label);
    } else {
      let _ = el.remove_attribute("aria-label");
    }
    if let Some(val) = &node.data.value {
      let _ = el.set_attribute("aria-valuetext", val);
    } else {
      let _ = el.remove_attribute("aria-valuetext");
    }
    if node.data.mixed {
      let _ = el.set_attribute("aria-checked", "mixed");
    } else if let Some(checked) = node.data.checked {
      let _ = el.set_attribute("aria-checked", if checked { "true" } else { "false" });
    } else {
      let _ = el.remove_attribute("aria-checked");
    }
    if node.data.selected {
      let _ = el.set_attribute("aria-selected", "true");
    } else {
      let _ = el.remove_attribute("aria-selected");
    }
    if node.data.disabled {
      let _ = el.set_attribute("aria-disabled", "true");
    } else {
      let _ = el.remove_attribute("aria-disabled");
    }
    match node.data.live_region {
      LiveRegion::None => {
        let _ = el.remove_attribute("aria-live");
      }
      LiveRegion::Polite => {
        let _ = el.set_attribute("aria-live", "polite");
      }
      LiveRegion::Assertive => {
        let _ = el.set_attribute("aria-live", "assertive");
      }
    }
    let _ = el.set_attribute("tabindex", if node.data.actions.is_empty() { "-1" } else { "0" });
    if let Ok(html) = el.dyn_into::<HtmlElement>() {
      let style = html.style();
      let _ = style.set_property("position", "absolute");
      let _ = style.set_property("left", &format!("{}px", node.x));
      let _ = style.set_property("top", &format!("{}px", node.y));
      let _ = style.set_property("width", &format!("{}px", node.width.max(1.0)));
      let _ = style.set_property("height", &format!("{}px", node.height.max(1.0)));
      let _ = style.set_property("opacity", "0");
      let _ = style.set_property("pointer-events", "none");
    }
  }
}

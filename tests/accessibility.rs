use std::cell::Cell;
use std::rc::Rc;

use lobo::{
  AccessibilityAction, AccessibilityRole, Checkbox, Column, Context, FilledButton, LiveRegion,
  Node, Offset, Rect, Renderer, Scene, Semantics, Signal, Size, Slider, Switch, Text, TextField,
  TextPaint, clear_accessibility_state, clear_pointer_state, current_accessibility_tree,
  dispatch_accessibility_action, global_events, ui,
};

struct MeasureStub(Size);

impl Renderer for MeasureStub {
  fn size(&self) -> Size {
    self.0
  }
  fn measure_text(&self, text: &str, paint: &TextPaint) -> Size {
    Size::new(text.chars().count() as f32 * (paint.size * 0.6).max(6.0), 18.0)
  }
  fn clear(&mut self, _: lobo::Color) {}
  fn fill_rect(&mut self, _: Rect, _: lobo::Color, _: f32) {}
  fn stroke_rect(&mut self, _: Rect, _: lobo::Border, _: f32) {}
  fn draw_line(&mut self, _: Offset, _: Offset, _: lobo::Color, _: f32) {}
  fn fill_circle(&mut self, _: Offset, _: f32, _: lobo::Color) {}
  fn stroke_circle(&mut self, _: Offset, _: f32, _: lobo::Border) {}
  fn fill_polygon(&mut self, _: &[Offset], _: lobo::Color) {}
  fn fill_path(&mut self, _: &str, _: Offset, _: f32, _: lobo::Color) {}
  fn stroke_path(&mut self, _: &str, _: Offset, _: f32, _: lobo::Border) {}
  fn draw_text(&mut self, _: Offset, _: &str, _: &TextPaint) {}
  fn push_clip(&mut self, _: Rect) {}
  fn pop_clip(&mut self) {}
}

#[test]
fn semantic_tree_collects_roles_survives_caching_diffs_incrementally_and_dispatches_actions() {
  global_events.clear();
  clear_pointer_state();
  clear_accessibility_state();

  let clicks = Rc::new(Cell::new(0usize));
  let clicks_c = clicks.clone();
  let checked = Signal::new(false);
  let checked_c = checked.clone();
  let sw = Signal::new(false);
  let sw_c = sw.clone();
  let slider_val = Signal::new(0.5f32);
  let slider_c = slider_val.clone();
  let name = Signal::new(String::from("Ada"));
  let name_c = name.clone();

  let checked_read = checked.clone();
  let sw_read = sw.clone();
  let slider_read = slider_val.clone();
  let root = Node::mount(
    ui!(lobo::SignalBuilder {
      builder: move |_| {
        let cc = clicks_c.clone();
        let ch = checked_c.clone();
        let sc = sw_c.clone();
        let sl = slider_c.clone();
        Some(ui!(Column {
          spacing: 8.0,
          children: [
            Semantics {
              role: AccessibilityRole::Heading,
              label: "Settings",
              live_region: LiveRegion::Polite,
              child: Text { text: "Settings" },
            },
            FilledButton { on_pressed: move || cc.set(cc.get() + 1), child: Text { text: "Save" } },
            Checkbox { value: checked_read.get(), on_changed: move |v: bool| ch.set(v) },
            Switch { value: sw_read.get(), on_changed: move |v: bool| sc.set(v) },
            Slider { value: slider_read.get(), divisions: 10, on_changed: move |v: f32| sl.set(v) },
            TextField { controller: name_c.clone(), label: "Username" },
          ],
        }))
      },
    }),
    Context::default(),
  );

  let mut scene = Scene::new();
  let mut backend = MeasureStub(Size::new(500.0, 600.0));
  root.update();
  let _ = root.present(&mut scene, &mut backend);

  let tree1 = current_accessibility_tree(backend.size());
  assert!(tree1.nodes.iter().any(
    |n| n.data.role == AccessibilityRole::Heading && n.data.label.as_deref() == Some("Settings")
  ));
  let btn_id = tree1.nodes.iter().find(|n| n.data.role == AccessibilityRole::Button).unwrap().id;
  let cb_id = tree1.nodes.iter().find(|n| n.data.role == AccessibilityRole::Checkbox).unwrap().id;
  let sw_id = tree1.nodes.iter().find(|n| n.data.role == AccessibilityRole::Switch).unwrap().id;
  let slider_id = tree1.nodes.iter().find(|n| n.data.role == AccessibilityRole::Slider).unwrap().id;
  let tf_id = tree1.nodes.iter().find(|n| n.data.role == AccessibilityRole::TextField).unwrap().id;

  // Present again with zero changes (cached display lists!): semantic tree must remain identical
  // and incremental diff must be empty!
  let _ = root.present(&mut scene, &mut backend);
  let tree_cached = current_accessibility_tree(backend.size());
  assert!(tree_cached.diff(&tree1).is_empty(), "cached frame must preserve exact semantic tree");

  // Dispatch screen-reader actions directly by SemanticsId!
  assert!(dispatch_accessibility_action(btn_id, AccessibilityAction::Click));
  assert_eq!(clicks.get(), 1);

  assert!(dispatch_accessibility_action(cb_id, AccessibilityAction::Click));
  assert!(checked.peek());

  assert!(dispatch_accessibility_action(sw_id, AccessibilityAction::Click));
  assert!(sw.peek());

  assert!(dispatch_accessibility_action(slider_id, AccessibilityAction::Increment));
  assert!(slider_val.peek() > 0.55);

  assert!(dispatch_accessibility_action(tf_id, AccessibilityAction::SetText("Grace".to_string())));
  assert_eq!(name.peek(), "Grace");

  // Re-present and verify incremental diff picks up the updated states & JSON exports cleanly.
  root.update();
  let _ = root.present(&mut scene, &mut backend);
  let tree2 = current_accessibility_tree(backend.size());
  let diff = tree2.diff(&tree1);
  assert!(!diff.is_empty());
  assert!(diff.updated.iter().any(|n| n.id == cb_id && n.data.checked == Some(true)));
  assert!(diff.updated.iter().any(|n| n.id == tf_id && n.data.value.as_deref() == Some("Grace")));
  let json = tree2.to_json();
  assert!(json.contains("\"Settings\""));
  assert!(json.contains("\"Grace\""));
}

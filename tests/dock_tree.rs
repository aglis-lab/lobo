//! D1: layout operations, `normalize` invariants, persistence and random move sequences.

use std::collections::HashSet;

use lobo::Axis;
use lobo::dock::*;

fn p(s: &str) -> PanelId {
  PanelId::from(s)
}

/// Checks every invariant of docs/docking.md §4.1.
fn check(l: &DockLayout) {
  fn node(n: &DockNode, root: bool, ids: &mut HashSet<NodeId>, panels: &mut HashSet<PanelId>) {
    if let Some(id) = n.id() {
      assert!(ids.insert(id), "node id {id:?} used twice");
    }
    match n {
      DockNode::Empty => assert!(root, "Empty below the root"),
      DockNode::Tabs { panels: ps, active, .. } => {
        assert!(!ps.is_empty(), "empty tab group");
        assert!(*active < ps.len(), "active out of range");
        for p in ps {
          assert!(panels.insert(p.clone()), "panel {p} twice");
        }
      }
      DockNode::Split { axis, children, sizes, .. } => {
        assert!(children.len() >= 2, "split with {} children", children.len());
        assert_eq!(children.len(), sizes.len());
        let fractions: Vec<f32> = sizes
          .iter()
          .filter_map(|s| if let ChildSize::Fraction(f) = s { Some(*f) } else { None })
          .collect();
        assert!(!fractions.is_empty(), "split without a fraction child");
        assert!((fractions.iter().sum::<f32>() - 1.0).abs() < 1e-4, "fractions {fractions:?}");
        for (c, s) in children.iter().zip(sizes) {
          if let (DockNode::Split { axis: a, .. }, ChildSize::Fraction(_)) = (c, s) {
            assert_ne!(a, axis, "same-axis fraction split not flattened");
          }
          node(c, false, ids, panels);
        }
      }
    }
  }
  let (mut ids, mut panels) = (HashSet::new(), HashSet::new());
  for t in l.areas.values() {
    node(&t.root, true, &mut ids, &mut panels);
    for f in &t.floating {
      assert_ne!(f.node, DockNode::Empty);
      node(&f.node, false, &mut ids, &mut panels);
    }
    if let Some(m) = &t.maximized {
      let loc = l.find(m).expect("maximized panel missing");
      let tree = &l.areas[&loc.area];
      assert!(std::ptr::eq(tree, t), "maximized panel in another area");
      let group = l.node(loc.node).unwrap();
      assert!(matches!(group, DockNode::Tabs { active, .. } if *active == loc.index));
    }
  }
  assert!(ids.iter().all(|id| id.0 < l.next_node_id));
}

/// `H[Px(240) hierarchy, Fr(1) V[Fr .7 scene|game, Fr .3 assets|console], Px(300) inspector]`.
fn editor() -> DockLayout {
  let mut l = DockLayout::new();
  let left = l.tabs(["hierarchy"]);
  let top = l.tabs(["scene", "game"]);
  let bottom = l.tabs(["assets", "console"]);
  let center =
    l.split(Axis::Vertical, [(top, ChildSize::Fraction(0.7)), (bottom, ChildSize::Fraction(0.3))]);
  let right = l.tabs(["inspector"]);
  let root = l.split(
    Axis::Horizontal,
    [
      (left, ChildSize::Pixels(240.0)),
      (center, ChildSize::Fraction(1.0)),
      (right, ChildSize::Pixels(300.0)),
    ],
  );
  l.set_area("main", root);
  check(&l);
  l
}

fn group(l: &DockLayout, panel: &str) -> Vec<String> {
  let loc = l.find(&p(panel)).unwrap();
  match l.node(loc.node).unwrap() {
    DockNode::Tabs { panels, .. } => panels.iter().map(|p| p.to_string()).collect(),
    _ => unreachable!(),
  }
}

fn active(l: &DockLayout, panel: &str) -> String {
  let loc = l.find(&p(panel)).unwrap();
  match l.node(loc.node).unwrap() {
    DockNode::Tabs { panels, active, .. } => panels[*active].to_string(),
    _ => unreachable!(),
  }
}

#[test]
fn panel_ids_parse_and_print() {
  assert_eq!(p("inspector"), PanelId::new("inspector", 1));
  assert_eq!(p("inspector#2"), PanelId::new("inspector", 2));
  assert_eq!(p("inspector#2").to_string(), "inspector#2");
  assert_eq!(p("inspector#0"), PanelId::new("inspector#0", 1));
  assert_eq!(p("a#b").kind, "a#b");
}

#[test]
fn moving_the_only_panel_of_a_group_collapses_the_source() {
  let mut l = editor();
  let hierarchy = l.find(&p("hierarchy")).unwrap().node;
  let scene_group = l.find(&p("scene")).unwrap().node;
  // The neighbour of the collapsing group: ids stay valid through the move.
  assert!(l.move_panel(&p("hierarchy"), DropTarget::Tab { node: scene_group, index: None }));
  check(&l);
  assert_eq!(group(&l, "hierarchy"), ["scene", "game", "hierarchy"]);
  assert_eq!(active(&l, "scene"), "hierarchy", "moved panel is shown");
  assert!(l.node(hierarchy).is_none());
  let DockNode::Split { children, sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(children.len(), 2);
  assert_eq!(sizes[1], ChildSize::Pixels(300.0));
}

#[test]
fn reordering_tabs_counts_the_index_before_the_move() {
  let mut l = editor();
  let g = l.find(&p("scene")).unwrap().node;
  assert!(!l.move_panel(&p("scene"), DropTarget::Tab { node: g, index: Some(0) }), "same place");
  assert!(!l.move_panel(&p("scene"), DropTarget::Tab { node: g, index: Some(1) }), "same place");
  assert!(!l.move_panel(&p("game"), DropTarget::Tab { node: g, index: None }), "already last");
  assert!(l.move_panel(&p("scene"), DropTarget::Tab { node: g, index: Some(2) }));
  assert_eq!(group(&l, "scene"), ["game", "scene"]);
  assert!(l.move_panel(&p("scene"), DropTarget::Tab { node: g, index: Some(0) }));
  assert_eq!(group(&l, "scene"), ["scene", "game"]);
  check(&l);
}

#[test]
fn the_source_group_keeps_its_shown_tab() {
  let mut l = editor();
  l.activate(&p("game"));
  let inspector = l.find(&p("inspector")).unwrap().node;
  assert!(l.move_panel(&p("scene"), DropTarget::Tab { node: inspector, index: None }));
  assert_eq!(active(&l, "game"), "game");
  l.activate(&p("console"));
  assert!(l.move_panel(&p("console"), DropTarget::Tab { node: inspector, index: None }));
  assert_eq!(active(&l, "assets"), "assets", "next tab shown when the shown one leaves");
  check(&l);
}

#[test]
fn split_beside_a_node_in_a_same_axis_split_becomes_a_sibling_with_half_its_size() {
  let mut l = editor();
  let inspector = l.find(&p("inspector")).unwrap().node;
  assert!(l.move_panel(&p("console"), DropTarget::Split { node: inspector, side: Side::Left }));
  check(&l);
  let DockNode::Split { children, sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(children.len(), 4);
  assert_eq!(sizes[2], ChildSize::Pixels(150.0));
  assert_eq!(sizes[3], ChildSize::Pixels(150.0));
  assert_eq!(children[2].panels(), [&p("console")]);
}

#[test]
fn split_across_the_parent_axis_wraps_the_target() {
  let mut l = editor();
  let inspector = l.find(&p("inspector")).unwrap().node;
  assert!(l.move_panel(&p("console"), DropTarget::Split { node: inspector, side: Side::Bottom }));
  check(&l);
  let DockNode::Split { children, sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(sizes[2], ChildSize::Pixels(300.0), "the wrapper takes the target's slot");
  let DockNode::Split { axis, children: inner, sizes: inner_sizes, .. } = &children[2] else {
    panic!()
  };
  assert_eq!(*axis, Axis::Vertical);
  assert_eq!(inner[0].id(), Some(inspector), "target keeps its id");
  assert_eq!(inner_sizes, &[ChildSize::Fraction(0.5), ChildSize::Fraction(0.5)]);
}

#[test]
fn splitting_the_own_group_of_a_lone_panel_is_a_no_op() {
  let mut l = editor();
  let before = l.clone();
  let own = l.find(&p("inspector")).unwrap().node;
  assert!(!l.move_panel(&p("inspector"), DropTarget::Split { node: own, side: Side::Left }));
  let scene = l.find(&p("scene")).unwrap().node;
  assert!(l.move_panel(&p("scene"), DropTarget::Split { node: scene, side: Side::Top }));
  assert_eq!(before.areas.len(), l.areas.len());
  check(&l);
}

#[test]
fn area_edges_split_the_whole_area_and_flatten() {
  let mut l = editor();
  assert!(
    l.move_panel(&p("console"), DropTarget::AreaEdge { area: "main".into(), side: Side::Right })
  );
  check(&l);
  let DockNode::Split { axis, children, sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(*axis, Axis::Horizontal);
  assert_eq!(children.len(), 4, "same-axis root flattened into the new split");
  assert_eq!(children[3].panels(), [&p("console")]);
  assert_eq!(sizes[3], ChildSize::Fraction(0.25));
  assert_eq!(sizes[1], ChildSize::Fraction(0.75));

  assert!(
    l.move_panel(&p("console"), DropTarget::AreaEdge { area: "main".into(), side: Side::Top })
  );
  check(&l);
  let DockNode::Split { axis, sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(*axis, Axis::Vertical);
  assert_eq!(sizes, &[ChildSize::Fraction(0.25), ChildSize::Fraction(0.75)]);
}

#[test]
fn fill_float_and_redock_a_floating_sub_tree() {
  let mut l = editor();
  l.set_area("side", DockNode::Empty);
  let rect = DockRect::new(10.0, 20.0, 300.0, 200.0);
  assert!(l.move_panel(&p("console"), DropTarget::Float { area: "main".into(), rect }));
  assert!(l.move_panel(&p("assets"), DropTarget::Fill { area: "side".into() }));
  assert!(!l.move_panel(&p("scene"), DropTarget::Fill { area: "side".into() }), "not empty");
  check(&l);
  let float = &l.areas["main"].floating[0];
  assert_eq!(float.rect, rect);
  let float_group = float.node.id().unwrap();
  assert!(l.move_panel(&p("game"), DropTarget::Split { node: float_group, side: Side::Right }));
  check(&l);
  let float_root = l.areas["main"].floating[0].node.id().unwrap();
  assert_eq!(l.find(&p("game")).unwrap().floating, Some(0));

  let inspector = l.find(&p("inspector")).unwrap().node;
  assert!(
    !l.move_node(float_root, DropTarget::Split { node: float_group, side: Side::Left }),
    "into itself"
  );
  assert!(l.move_node(float_root, DropTarget::Tab { node: inspector, index: None }));
  check(&l);
  assert!(l.areas["main"].floating.is_empty());
  assert_eq!(group(&l, "inspector"), ["inspector", "console", "game"]);
  assert_eq!(active(&l, "inspector"), "console");
}

#[test]
fn move_node_to_float_raises_and_moves_a_floating_panel() {
  let mut l = editor();
  let r = |x| DockRect::new(x, 0.0, 100.0, 100.0);
  l.move_panel(&p("console"), DropTarget::Float { area: "main".into(), rect: r(0.0) });
  l.move_panel(&p("assets"), DropTarget::Float { area: "main".into(), rect: r(50.0) });
  let back = l.areas["main"].floating[0].node.id().unwrap();
  assert!(l.move_node(back, DropTarget::Float { area: "main".into(), rect: r(70.0) }));
  check(&l);
  let floating = &l.areas["main"].floating;
  assert_eq!(floating[1].node.id(), Some(back), "brought to front");
  assert_eq!(floating[1].rect, r(70.0));
  // A docked sub-tree can float too.
  let center = l.node_area(l.find(&p("scene")).unwrap().node).unwrap();
  assert_eq!(center.1, None);
}

#[test]
fn maximize_toggles_and_clears_on_move_or_close() {
  let mut l = editor();
  l.toggle_maximize(&p("game"));
  assert_eq!(l.areas["main"].maximized, Some(p("game")));
  assert_eq!(active(&l, "scene"), "game");
  check(&l);
  l.toggle_maximize(&p("game"));
  assert_eq!(l.areas["main"].maximized, None);
  l.toggle_maximize(&p("game"));
  l.activate(&p("scene"));
  assert_eq!(l.areas["main"].maximized, None, "no longer shown");
  l.toggle_maximize(&p("game"));
  let inspector = l.find(&p("inspector")).unwrap().node;
  l.move_panel(&p("game"), DropTarget::Tab { node: inspector, index: None });
  assert_eq!(l.areas["main"].maximized, None);
  l.toggle_maximize(&p("game"));
  l.remove_panel(&p("game"));
  assert_eq!(l.areas["main"].maximized, None);
  check(&l);
}

#[test]
fn normalize_unwraps_flattens_dedupes_and_renormalizes() {
  let mut l = DockLayout::new();
  let a = l.tabs(["a"]);
  let b = l.tabs(["b", "a"]);
  let c = l.tabs(Vec::<&str>::new());
  let inner =
    l.split(Axis::Horizontal, [(b, ChildSize::Fraction(3.0)), (c, ChildSize::Fraction(1.0))]);
  let inner_id = inner.id();
  let root =
    l.split(Axis::Horizontal, [(a, ChildSize::Fraction(1.0)), (inner, ChildSize::Fraction(1.0))]);
  l.set_area("main", root);
  check(&l);
  // The empty group goes, the one-child inner split unwraps to `b`, which keeps its id.
  let DockNode::Split { children, sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(children.len(), 2);
  assert_ne!(children[1].id(), inner_id);
  assert_eq!(children[1].panels(), [&p("b")], "duplicate `a` dropped");
  assert_eq!(sizes, &[ChildSize::Fraction(0.5), ChildSize::Fraction(0.5)]);

  // Fraction drift from repeated edits is rescaled.
  let id = l.areas["main"].root.id().unwrap();
  l.set_sizes(id, vec![ChildSize::Fraction(0.3000001), ChildSize::Fraction(0.7000003)]);
  check(&l);
  // Pixel-only splits get a fraction child.
  l.set_sizes(id, vec![ChildSize::Pixels(10.0), ChildSize::Pixels(20.0)]);
  let DockNode::Split { sizes, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(sizes, &[ChildSize::Pixels(10.0), ChildSize::Fraction(1.0)]);
}

#[test]
fn a_pixel_sized_same_axis_child_split_keeps_its_structure() {
  let mut l = DockLayout::new();
  let (a, b, c) = (l.tabs(["a"]), l.tabs(["b"]), l.tabs(["c"]));
  let inner =
    l.split(Axis::Horizontal, [(b, ChildSize::Fraction(0.5)), (c, ChildSize::Fraction(0.5))]);
  let root =
    l.split(Axis::Horizontal, [(a, ChildSize::Fraction(1.0)), (inner, ChildSize::Pixels(200.0))]);
  l.set_area("main", root);
  let DockNode::Split { children, .. } = &l.areas["main"].root else { panic!() };
  assert_eq!(children.len(), 2);
  check(&l);
}

#[test]
fn normalize_repairs_duplicate_node_ids_and_the_id_counter() {
  let json = r#"{"version":1,"next_node_id":1,"areas":{"main":{"root":{"Split":{"id":7,
    "axis":"horizontal","children":[{"Tabs":{"id":7,"panels":["a"],"active":5}},
    {"Tabs":{"id":3,"panels":["b"],"active":0}}],"sizes":[{"Fraction":1.0},{"Fraction":1.0}]}}}}}"#;
  let l = DockLayout::from_json(json, |_| true).unwrap();
  check(&l);
}

#[test]
fn json_round_trips_and_prunes_unknown_panels() {
  let mut l = editor();
  l.move_panel(
    &p("console"),
    DropTarget::Float { area: "main".into(), rect: DockRect::new(1.0, 2.0, 3.0, 4.0) },
  );
  l.toggle_maximize(&p("game"));
  let json = l.to_json();
  assert_eq!(DockLayout::from_json(&json, |_| true).unwrap(), l);
  assert!(json.contains("\"inspector\"") && json.contains("\"horizontal\""));

  // A removed plugin's panel disappears; the rest survives.
  let pruned = DockLayout::from_json(&json, |id| id.kind != "hierarchy").unwrap();
  check(&pruned);
  assert!(pruned.find(&p("hierarchy")).is_none());
  assert_eq!(pruned.panels().count(), 5);

  let newer = json.replacen("\"version\": 1", "\"version\": 99", 1);
  assert!(DockLayout::from_json(&newer, |_| true).is_err());
  assert!(DockLayout::from_json("{", |_| true).is_err());
}

#[test]
fn insert_refuses_duplicates_and_missing_targets() {
  let mut l = editor();
  let g = l.find(&p("scene")).unwrap().node;
  assert!(!l.insert(p("scene"), DropTarget::Tab { node: g, index: None }));
  assert!(!l.insert(p("x"), DropTarget::Tab { node: NodeId(999), index: None }));
  assert!(l.insert(p("inspector#2"), DropTarget::Tab { node: g, index: Some(0) }));
  assert_eq!(group(&l, "scene"), ["inspector#2", "scene", "game"]);
  check(&l);
}

// ---------------------------------------------------------------------------
// Property test: random operations keep every invariant and every panel.
// ---------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
  fn next(&mut self) -> u64 {
    self.0 ^= self.0 << 13;
    self.0 ^= self.0 >> 7;
    self.0 ^= self.0 << 17;
    self.0
  }

  fn below(&mut self, n: usize) -> usize {
    (self.next() % n as u64) as usize
  }
}

fn all_node_ids(l: &DockLayout) -> Vec<NodeId> {
  let mut ids = Vec::new();
  fn walk(n: &DockNode, ids: &mut Vec<NodeId>) {
    ids.extend(n.id());
    if let DockNode::Split { children, .. } = n {
      children.iter().for_each(|c| walk(c, ids));
    }
  }
  for t in l.areas.values() {
    walk(&t.root, &mut ids);
    t.floating.iter().for_each(|f| walk(&f.node, &mut ids));
  }
  ids
}

fn random_target(l: &DockLayout, rng: &mut Rng) -> DropTarget {
  let areas: Vec<AreaId> = l.areas.keys().cloned().collect();
  let area = areas[rng.below(areas.len())].clone();
  let ids = all_node_ids(l);
  let side = [Side::Left, Side::Right, Side::Top, Side::Bottom][rng.below(4)];
  match (rng.below(6), ids.is_empty()) {
    (0 | 1, false) => {
      let node = ids[rng.below(ids.len())];
      let index = (rng.below(2) == 0).then(|| rng.below(4));
      DropTarget::Tab { node, index }
    }
    (2 | 3, false) => DropTarget::Split { node: ids[rng.below(ids.len())], side },
    (4, _) => DropTarget::AreaEdge { area, side },
    _ if l.areas[&area].root == DockNode::Empty => DropTarget::Fill { area },
    _ => DropTarget::Float { area, rect: DockRect::new(0.0, 0.0, 100.0, 80.0) },
  }
}

#[test]
fn random_move_sequences_keep_invariants_and_never_lose_a_panel() {
  for seed in 1..=60u64 {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut l = editor();
    l.set_area("strip", DockNode::Empty);
    let mut open: HashSet<PanelId> = l.panels().cloned().collect();
    let all: Vec<PanelId> = open.iter().cloned().collect();
    for step in 0..120 {
      let op = rng.below(10);
      let before = l.clone();
      match op {
        0..=4 => {
          let panels: Vec<PanelId> = l.panels().cloned().collect();
          if panels.is_empty() {
            continue;
          }
          let panel = &panels[rng.below(panels.len())];
          let target = random_target(&l, &mut rng);
          if !l.move_panel(panel, target.clone()) {
            assert_eq!(l, before, "seed {seed} step {step}: refused move changed the layout");
          }
        }
        5 | 6 => {
          let ids = all_node_ids(&l);
          if ids.is_empty() {
            continue;
          }
          let node = ids[rng.below(ids.len())];
          let target = random_target(&l, &mut rng);
          if !l.move_node(node, target) {
            assert_eq!(l, before, "seed {seed} step {step}: refused node move changed the layout");
          }
        }
        7 => {
          let panels: Vec<PanelId> = l.panels().cloned().collect();
          if let Some(panel) = panels.get(rng.below(panels.len().max(1))) {
            assert!(l.remove_panel(panel));
            open.remove(panel);
          }
        }
        8 => {
          let closed: Vec<&PanelId> = all.iter().filter(|p| !open.contains(p)).collect();
          if let Some(panel) = closed.first() {
            let target = random_target(&l, &mut rng);
            if l.insert((*panel).clone(), target) {
              open.insert((*panel).clone());
            }
          }
        }
        _ => {
          let panels: Vec<PanelId> = l.panels().cloned().collect();
          if let Some(panel) = panels.get(rng.below(panels.len().max(1))) {
            l.toggle_maximize(panel);
          }
        }
      }
      check(&l);
      let now: HashSet<PanelId> = l.panels().cloned().collect();
      assert_eq!(now, open, "seed {seed} step {step}: panels lost or duplicated");
      assert_eq!(now.len(), l.panels().count());
      assert_eq!(DockLayout::from_json(&l.to_json(), |_| true).unwrap(), l);
    }
  }
}

#[test]
fn os_window_floats_keep_their_screen_rect_through_json() {
  let mut l = editor();
  let rect = DockRect::new(10.0, 20.0, 300.0, 200.0);
  l.move_panel(&p("console"), DropTarget::Float { area: "main".into(), rect });
  let root = l.areas["main"].floating[0].node.id().unwrap();
  let screen = DockRect::new(2100.0, 140.0, 640.0, 480.0);
  assert!(l.set_float(root, screen, FloatHost::OsWindow { monitor_hint: Some(1) }));
  assert!(!l.set_float(NodeId(999), screen, FloatHost::InWindow));
  let back = DockLayout::from_json(&l.to_json(), |_| true).unwrap();
  assert_eq!(back, l);
  assert_eq!(back.areas["main"].floating[0].host, FloatHost::OsWindow { monitor_hint: Some(1) });
  assert_eq!(back.areas["main"].floating[0].rect, screen);
}

#[test]
fn is_visible_is_the_shown_tab_unless_another_panel_is_maximized() {
  let mut l = DockLayout::new();
  let left = l.tabs(["scene", "game"]);
  let right = l.tabs(["inspector"]);
  let root = l
    .split(Axis::Horizontal, [(left, ChildSize::Fraction(0.7)), (right, ChildSize::Fraction(0.3))]);
  l.set_area("main", root);
  let shown = |l: &DockLayout| ["scene", "game", "inspector"].map(|n| l.is_visible(&p(n)));
  assert_eq!(shown(&l), [true, false, true]);
  l.activate(&p("game"));
  assert_eq!(shown(&l), [false, true, true]);
  l.toggle_maximize(&p("inspector"));
  assert_eq!(shown(&l), [false, false, true]);
  assert!(!l.is_visible(&p("missing")));
}

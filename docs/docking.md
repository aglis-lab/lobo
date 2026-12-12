# Design: Dockable Panels (`DockArea` + `Panel`)

Status: **Implemented (D1–D6)**: primitives in `lobo-core`, docking in `lobo::dock` (`lobo-core/src/dock/`); see §15 for where the code
differs from this design · Owner: TBD · Last updated: 2026-12-12
Related: [game-editor-viewport.md](game-editor-viewport.md) §6.4

### Decisions

| Topic | Decision |
|---|---|
| Split model | **N-ary splits**: a split can have any number of children. Each child is sized as a fraction of the free space or as a fixed pixel size (VS Code style, §4) |
| Node identity | Nodes have **stable `NodeId`s**. Operations and drop targets refer to ids, not index paths, so they stay valid while the tree is restructured (§4.2) |
| Layout ownership | **One `Signal<DockLayout>` per app** holds every area, and **one `DockController`** owns it. Cross-area moves are a single atomic change (§4, §7.6) |
| Panel placement | Each panel is in **exactly one place** across all areas. Mirrored views are separate panel instances (`inspector#2`) |
| Inactive tabs | **Torn down**: only the active tab of each group is built. State that must survive lives outside the tree (§8) |
| Floating panels | **In-window floating** first (milestone D4). The data model is ready for **OS windows** (milestone D6). OS windows load as in-window on web/mobile (§7.5) |
| State preservation | **Hoisting** state out of the widget tree, then **`GlobalKey` reparenting**, both in milestone D5 (§8) |

## 1. Goals

Give Lobo apps, the game editor first, an IDE-style docking system:

- **Panels** (Hierarchy, Inspector, Scene, Game, Assets, Console, ...) that users can **drag** by
  their tab.
- **Panel parents** (`DockArea`) that **accept** dropped panels as a new tab or as a split.
- Resizable splits, tab groups, in-window floating panels, maximize, close/reopen.
- A layout that is **plain data**, saved and restored as JSON, with presets ("Default", "Tall",
  "2-by-3").
- Live viewport panels keep running while they are moved.

### Non-goals (before D6)

- Separate OS windows for floating panels. The runner currently creates a single window, so this
  is milestone D6, after the editor MVP. The data model already supports it (§7.5).
- Docking on touch/mobile. The design does not prevent it, but the first milestones target mouse
  and keyboard.
- Arbitrary free-form layouts (overlapping panels other than floating ones).

---

## 2. Prior art

| System | Model | Worth copying |
|---|---|---|
| Dear ImGui docking | Dock nodes as a binary split tree; tabs; floating windows; drop "cross" overlay | 5-zone drop overlay, tab tear-off |
| `egui_dock` | `Tree<Tab>` of split/leaf nodes; serializable; app supplies a `TabViewer` | Data/view split: the tree stores ids, the app builds the content |
| Unity editor | Dock areas with tabs, splits, maximize (`Shift+Space`), saved layouts | Layout presets, maximize toggle, panel context menu |
| VS Code | Editor groups (n-ary splits), drag tabs to edges, sash dragging, fixed-width sidebars | N-ary splits, pixel-sized sidebars, double-click sash to reset |
| Flutter | (no built-in docking) `Draggable`/`DragTarget`, `GlobalKey` reparenting | Typed drag payloads, hover feedback, state-preserving reparent |

---

## 3. Concepts

```text
┌──────────────────────────── DockArea ("main") ─────────────────────────────┐
│ ┌ Tabs ─────────┐┃┌ Tabs ───────────────────────────┐┃┌ Tabs ────────────┐ │
│ │[Hierarchy]    │┃│[Scene][Game]                    │┃│[Inspector]       │ │
│ │               │┃│                                 │┃│                  │ │
│ │               │┃│          active panel           │┃│                  │ │
│ │               │┃│                                 │┃│                  │ │
│ │               │┃┝━━━━━━━━━━━━━ splitter ━━━━━━━━━━━┥┃│                  │ │
│ │               │┃│[Assets][Console]                │┃│                  │ │
│ └───────────────┘┃└─────────────────────────────────┘┃└──────────────────┘ │
└────────────────────────────────────────────────────────────────────────────┘
   Split(H, [Px(240), Fr(1.0), Px(300)])   ┃ = splitter
   center = Split(V, [Fr(0.7), Fr(0.3)])
```

| Term | Meaning |
|---|---|
| **Panel** | A registered piece of UI with a kind, title, icon, and builder. The unit users drag |
| **PanelId** | Panel kind plus instance number. Serialized as `"inspector"` (instance 1) or `"inspector#2"` |
| **PanelRegistry** | Panel kind → panel definition. Builds panel content on demand |
| **DockLayout** | Pure data for the whole app: one `DockTree` per area, plus the node id counter |
| **DockTree** | Pure data for one area: root node, floating panels, maximized panel |
| **DockArea** | The **panel parent** widget. Renders one area of the layout and accepts drops |
| **DockController** | Owns the `Signal<DockLayout>` and the registry, and applies every change |
| **Tabs node** | Leaf of the tree: an ordered list of panels plus the active one |
| **Split node** | N-ary split along an axis, with one size per child |
| **Splitter** | Draggable divider between two neighbouring children of a split |
| **Drop zone** | Region under the pointer during a drag that decides where the panel lands |

---

## 4. Data model

The layout stores **only ids and numbers**, no widgets or closures, so it is cheap to clone,
diff, serialize, and test. `tree.rs` has no UI dependencies: it uses its own small serializable
geometry types instead of `renderer::geometry::{Rect, Size}`, which don't implement `serde`.

```rust
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockLayout {
  pub version: u32,                      // layout format version, for migrations
  pub areas: BTreeMap<AreaId, DockTree>, // e.g. "main", "bottom-strip"
  pub next_node_id: u64,                 // allocator for NodeId
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockTree {
  pub root: DockNode,
  pub floating: Vec<FloatingPanel>, // floating panels of this area, back-to-front
  pub maximized: Option<PanelId>,   // panel temporarily filling the whole area
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DockNode {
  Split { id: NodeId, axis: Axis, children: Vec<DockNode>, sizes: Vec<ChildSize> },
  Tabs { id: NodeId, panels: Vec<PanelId>, active: usize },
  Empty, // only allowed as the root of an area
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChildSize {
  /// Share of the space left after pixel-sized siblings. Fractions in a split sum to 1.0.
  Fraction(f32),
  /// Fixed size in logical px. Keeps its size when the area resizes (sidebars, consoles).
  Pixels(f32),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FloatingPanel {
  pub node: DockNode,  // a Tabs node or a whole sub-tree; floating windows can hold splits too
  pub rect: DockRect,  // InWindow: logical px relative to the DockArea; OsWindow: screen position + size
  pub host: FloatHost, // only InWindow is created before D6
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockRect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 } // converts to/from geometry::Rect

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FloatHost {
  InWindow,
  /// Separate OS window (D6). Loaded as InWindow on platforms without multi-window support.
  OsWindow { monitor_hint: Option<u32> },
}

/// Serialized as "kind" (instance 1) or "kind#N".
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct PanelId { pub kind: SharedStr, pub instance: u32 }

pub enum DropTarget {
  /// Add as a tab to the Tabs node `node`, at `index` (None = end).
  Tab { node: NodeId, index: Option<usize> },
  /// Split next to `node` (docked or floating), putting the panel on `side`.
  Split { node: NodeId, side: Side },
  /// Split the whole area (outer edge zones).
  AreaEdge { area: AreaId, side: Side },
  /// Area is empty: the panel becomes its only Tabs node.
  Fill { area: AreaId },
  /// Create a floating panel in `area` at `rect`.
  Float { area: AreaId, rect: DockRect },
}
```

Ids are unique across the whole `DockLayout`, floating nodes included, so a `NodeId` alone
locates a node.

### 4.1 Invariants (enforced by `normalize()`)

1. `Split.children.len() >= 2` and `sizes.len() == children.len()`.
2. Each split has at least one `Fraction` child, and its fractions sum to 1.0. `normalize`
   rescales them, so float drift from repeated edits never builds up.
3. A `Fraction`-sized child split never has the same axis as its parent. It is flattened into the
   parent (`H[a, H[b, c]]` → `H[a, b, c]`, fractions scaled). A `Pixels`-sized child split keeps
   its structure, because flattening it would lose its fixed size.
4. `Tabs.panels` is non-empty and `active < panels.len()`. An empty `Tabs` is removed.
5. A split left with one child is replaced by that child. The surviving node keeps its `NodeId`.
6. Each `PanelId` appears **at most once** in the whole `DockLayout`, across all areas and
   floating panels.
7. `maximized`, if set, refers to a panel in the same area, and that panel is the active tab of
   its group.
8. Every `NodeId` is unique and less than `next_node_id`.

### 4.2 Operations (pure functions, unit-tested)

```rust
impl DockLayout {
  pub fn find(&self, panel: &PanelId) -> Option<Location>;  // area + node id (+ floating index)
  pub fn remove_panel(&mut self, panel: &PanelId) -> bool;
  pub fn insert(&mut self, panel: PanelId, target: DropTarget);
  pub fn move_panel(&mut self, panel: &PanelId, target: DropTarget) -> bool; // false = no-op
  pub fn move_node(&mut self, node: NodeId, target: DropTarget) -> bool;     // re-dock a floating sub-tree
  pub fn set_sizes(&mut self, split: NodeId, sizes: Vec<ChildSize>);
  pub fn activate(&mut self, panel: &PanelId);
  pub fn toggle_maximize(&mut self, panel: &PanelId);        // also activates the panel
  pub fn panels(&self) -> impl Iterator<Item = &PanelId>;
  pub fn normalize(&mut self);
}
```

**Moves resolve targets by id, then normalize once.** `move_panel` does three things:

1. Checks the no-op cases (§7.2) and returns `false` if one applies.
2. Takes the panel out of its group **without normalizing**. An emptied `Tabs` node stays in place
   for now, so every `NodeId` in `target` still exists.
3. Inserts at the target, then runs `normalize()` once.

A naive "remove, normalize, insert" would be wrong. Removing a panel can delete its group,
unwrap a one-child split, or flatten same-axis splits. Any of those shifts index paths, so a
target computed before the move could land in the wrong node. Stable ids and a single normalize
pass avoid this. The property tests (§12) cover moves between neighbouring groups.

`move_node` does the same for a whole sub-tree, for example a floating window holding a split:

- **Tab target:** the sub-tree's panels are appended to the target group, in tree order.
- **Split or edge target:** the sub-tree is inserted as a new child.

Every UI interaction becomes one of these operations on the `Signal<DockLayout>`. A move between
areas is a single signal update, so undo for layout changes is just keeping previous layout
values.

### 4.3 Persistence

- JSON via `serde` (already a `lobo-core` dependency). It has a `version` field and migration
  functions for older layouts.
- **Unknown panel kinds** (e.g. a plugin was removed) are dropped on load; the rest of the layout
  survives. Instances such as `inspector#2` are resolved through their kind (`inspector`), and
  dropped if the kind is not `multi_instance`.
- **Registered panels missing from the layout** are not auto-added. They can be reopened from a
  "Window" menu (`DockController::open(panel)` puts the panel at its `default_location`).
- Floating rects that fall outside the area on load are clamped back inside it.
- Presets are just named `DockLayout` values. "Reset layout" loads the default preset.

---

## 5. Panel API

```rust
pub struct PanelDef {
  pub kind: SharedStr,
  pub title: SharedStr,
  pub icon: Option<IconData>,
  pub build: Rc<dyn Fn(&PanelCx) -> Widget>,
  pub closable: bool,                    // default true
  pub multi_instance: bool,              // "inspector#2" allowed
  pub min_size: Size,                    // enforced by splitters, drop zones, and floating resize
  pub default_location: DefaultLocation, // where `open()` puts it: Left | Right | Bottom | Center | Float
}

pub struct PanelCx {
  pub id: PanelId,                       // includes the instance number
  pub focused: bool,                     // keyboard focus is inside this panel
  pub size: Size,                        // current content size
}

let registry = PanelRegistry::new()
  .panel(PanelDef::new("hierarchy", "Hierarchy", |cx| ui!(Hierarchy { .. })).icon(Icons::LIST))
  .panel(PanelDef::new("scene", "Scene", |cx| ui!(ScenePanel { source: scene_source.clone() })))
  .panel(PanelDef::new("console", "Console", |cx| ui!(Console {})).default_location(DefaultLocation::Bottom));

let dock = DockController::new(Signal::new(layout), registry);
```

Panel content is ordinary Lobo widgets. Panels never touch the layout directly. To open, close,
or focus other panels they use the `DockController`, which every `DockArea` provides through
the context:

```rust
let dock = cx.read::<DockController>();
dock.open("console");                   // or activate if already open
let id = dock.open_new("inspector");    // multi-instance: allocates the lowest free instance, e.g. inspector#2
dock.close(&id);
dock.focus("scene");
```

---

## 6. Widgets

| Widget | Role |
|---|---|
| `DockArea { controller, area: AreaId, accepts?, theme? }` | Panel parent. Lays out one area of the layout, hosts the drop overlay and floating layer, provides `DockController` |
| `DockSplit` (internal) | Lays out children by `ChildSize` along an axis; inserts `DockSplitter`s between them |
| `DockSplitter` (internal) | 4 px hit area (1 px visual); drag updates sizes; `ResizeEw`/`ResizeNs` cursor; double-click resets the neighbours (§7.3) |
| `DockTabs` (internal) | Tab strip + active panel content; overflow scroll and a "▾" list when tabs don't fit |
| `DockTab` (internal) | Title, icon, close button (on hover/active), drag handle, context menu |
| `DropOverlay` (internal) | Paints zone indicators and the translucent preview rectangle during a drag |
| `FloatingFrame` (internal) | Title bar (drag to move/redock), resize edges, shadow; lives in the area's top layer |

Options:

- `DockArea::accepts: Fn(&PanelId) -> bool`: lets an area refuse some panels (e.g. a narrow
  toolbar dock).
- `DockController::on_layout_changed: Fn(&DockLayout)`: debounced (≈500 ms) for autosave. A
  pending change is **flushed immediately** on app shutdown and when the controller is dropped,
  so the last edit is never lost.
- `DockTheme`: tab height, colours, splitter colour/hover colour, drop preview colour. Defaults to
  `ThemeData`.

---

## 7. Interactions

### 7.1 Dragging a tab

1. **Press** on a tab: the tab is shown pressed, but nothing else changes yet. If the pointer is
   released before moving **4 px**, the tab activates. Activating on release means dragging an
   inactive tab never builds its content in the source group.
2. **Drag starts** once the pointer moves 4 px or more. A `PanelDrag { panel, source_area }`
   session begins. A ghost tab (title + icon, 60% opacity) follows the cursor through the
   `Overlay`. The source tab stays in place but is dimmed.
3. **Hit testing** follows the precedence in §7.2: floating frames, then tab strips, then area
   edges, then node zones.
4. **Release**: `dock.move_panel(panel, target)`. The moved panel becomes the active tab of its
   new group; the source group keeps its current active tab. **Esc** or losing the pointer cancels
   with no change.
5. **Refused panels** (`accepts` returns false, or the zone violates `min_size`): no preview and a
   `NotAllowed` cursor.

### 7.2 Drop zones

**Precedence**, checked from top to bottom. The first match wins:

| # | Region | Result |
|---|---|---|
| 1 | Floating frames, front to back | Zones of the floating sub-tree (same rules as rows 2 and 4) |
| 2 | A tab strip | `Tab { node, index }`, with an insertion caret showing the index (also how tabs are reordered) |
| 3 | The area's outer 24 px band | `AreaEdge { side }` |
| 4 | The content of a `Tabs` node | Five zones (below) |
| 5 | An area whose root is `Empty` | One zone covering the area: `Fill` |
| 6 | Outside every area | `Float` at the cursor, in the source area |

Five zones for a hovered `Tabs` node with content rect `R`:

```text
┌──────┬─────────────┬──────┐
│      │    TOP      │      │
├──────┼─────────────┼──────┤
│ LEFT │   CENTER    │RIGHT │   CENTER = add as tab
│      │             │      │   edges  = split, new node gets half of R
├──────┼─────────────┼──────┤
│      │   BOTTOM    │      │   edge bands = 25% of R
└──────┴─────────────┴──────┘
```

- The corner cells go to whichever edge the pointer is closer to.
- The new node takes half of `R`. If the target's parent split has the same axis, the panel
  becomes a sibling in that split (invariant 3), and gets half of the target's old size, in the
  same `ChildSize` kind as the target.
- A split zone is **refused** if either half would be smaller than its panels' `min_size`.
- The preview shows the **exact rect** the panel will occupy after the drop.

**No-op drops.** These hide the preview and `move_panel` returns `false`:

- Center or tab strip of the panel's own group, at its current index.
- Any edge of the panel's own group when that group holds only this panel.

### 7.3 Splitters

- Dragging resizes the two neighbouring children, clamped by each side's `min_size`. Other
  children keep their sizes. A `Pixels` child changes its pixel size; a `Fraction` child changes
  its fraction.
- The pointer stays captured during the drag, so moving fast over a viewport doesn't lose it.
  This uses the existing primary-button capture in `pointer.rs`.
- Double-click resets the two neighbours. `Fraction` children are equalized; a `Pixels` child goes
  back to its size in the default preset.
- Only layout runs during a splitter drag; panel contents are not rebuilt (§9).

**Area resize.** `Pixels` children keep their size and `Fraction` children share the rest. If the
area is too small for every child's `min_size`, sizes are shrunk in this order:

1. `Fraction` children shrink down to their minimum.
2. `Pixels` children shrink, from the last child backwards, down to their minimum.
3. Anything that still doesn't fit is clipped at the area's edge (no scrolling).

The stored sizes are not changed, so the layout comes back when the area grows again.

### 7.4 Tabs and panels

`Mod` means `Cmd` on macOS and `Ctrl` elsewhere. `Ctrl+Tab` stays `Ctrl` on every platform,
because `Cmd+Tab` is the macOS app switcher.

| Action | Result |
|---|---|
| Click tab (press + release without drag) | Activate |
| Middle-click tab / close button | Close (if `closable`) |
| Double-click tab, or `Shift+Space` with the panel focused | Toggle maximize. `Shift+Space` is ignored while a text input inside the panel has focus |
| Right-click tab | Menu: Close, Close Others, Close All in Group, Float, Maximize, Move to…, Reset Layout |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Cycle tabs in the focused group |
| `Mod+PageUp` / `Mod+PageDown` | Previous/next tab group |

- "Close Others" and "Close All in Group" skip panels that aren't `closable`.
- Moving or closing the maximized panel clears `maximized`.
- Middle-click and right-click need non-primary buttons delivered to pointer regions (F4).

### 7.5 Floating panels

**In-window (`FloatHost::InWindow`, milestone D4)**

- Drag the title bar to move. Dragging it over a dock zone **re-docks** the whole floating sub-tree
  (`move_node`, same zone logic as tabs).
- The title bar shows the active panel's title. A floating sub-tree with several groups also shows
  its own tab strips, so single panels can still be dragged out of it.
- Resize from the edges and corners (`ResizeNwse` etc.), clamped to `min_size` and the area bounds.
- Clicking a floating frame brings it to the front.
- If the area shrinks, floating frames are clamped back inside it.

**OS windows (`FloatHost::OsWindow`, milestone D6)**

Why this order: in-window floating works on every target (desktop, web, mobile) and needs no runner
changes. OS windows matter mainly for multi-monitor editor setups (e.g. Game view on a second
screen), which can come after the editor MVP.

- Dragging a tab **outside the main window** (or "Float in New Window" from the context menu)
  creates an OS window. The window hosts a `DockArea` that renders that floating sub-tree from the
  same `DockLayout`, so there is still one signal and one controller.
- Dropping a tab from an OS window back onto the main window's zones re-docks it.
- Closing the OS window returns its panels to their `default_location`. Panels that aren't
  `closable` are always re-docked, even if the app chooses to close the others instead.
- Window positions are saved with the layout; if the monitor is gone on load, the window is
  placed on the primary monitor.
- Viewport panels in OS windows work unchanged: their texture is drawn by that window's surface on
  the same shared wgpu device.
- On web/mobile, or when multi-window is unavailable, `OsWindow` entries load as `InWindow`.

### 7.6 Multiple dock areas

- An app can have several `DockArea`s (e.g. the main area and a bottom tool strip). Each one renders
  one `AreaId` of the shared `DockLayout`.
- The drag session is global, so panels move between areas. Because all areas live in one
  `Signal<DockLayout>`, a cross-area move is one atomic update: one undo step, one autosave, and
  invariant 6 ("each panel once") is checked in one place.

---

## 8. Panel state and live viewports

**Problem.** Lobo keeps widget state (`cx.state`, scroll offsets, text field contents) in tree
nodes, matched by position and by sibling key (`with_key`). When a panel moves to a **different
parent**, it gets a fresh node and its state would reset. A viewport would also lose its engine
connection.

**Approach 1: hoist state out of the tree (D5, documented pattern).**

- Each panel's important state lives in models or signals owned outside the dock, keyed by
  `PanelId` (e.g. `HierarchyState`, the Scene panel's `Arc<dyn ViewportSource>`). The panel builder
  receives them. Moving the panel rebuilds its widgets but reconnects to the same state.
- Viewport panels: the `ViewportSource` is created once per panel id and outlives the widget.
  Moving the panel only causes a **resize**.
- When a viewport's tab becomes inactive, the widget is torn down and the source is told it has no
  visible viewport. The engine can then stop rendering that camera; game simulation keeps running.
  Reactivating the tab rebuilds the widget and resumes rendering.

**Approach 2: `GlobalKey` reparenting (D5, framework feature F6).**

- Add Flutter-style global keys: a node with a `GlobalKey` that disappears from one parent and
  appears under another in the same rebuild is **moved**, not recreated, keeping all its state.
- `DockArea` gives every panel `GlobalKey(panel_id)`. This makes hoisting optional for simple
  panels. It does not help inactive tabs, which are still torn down.

**Inactive tabs are torn down.** Only the active tab of each group is built. This keeps memory and
rebuild costs proportional to what is visible, and forces state that matters to live outside the
tree, which docking moves need anyway. Panels with expensive setup should cache it in hoisted
state (e.g. the hierarchy's expanded-node set, the console's log buffer).

---

## 9. Performance

- Every panel is a **relayout boundary** (`is_relayout_boundary`), so dragging a splitter re-lays
  out panel roots at their new sizes without rebuilding their contents.
- The layout signal changes only on drop, close, open, or splitter release. **During a drag, the
  layout is untouched**: hover state lives in the drag session, and only `DropOverlay` repaints.
- During a splitter drag, the live sizes live in a cell that is **read only by
  `DockSplit::layout`**, never during build. Each pointer move marks that split's layout dirty
  without triggering a rebuild. Lobo has no public layout-only invalidation today (only `Repaint`),
  so this needs F8. On release, the sizes are committed to the layout in one change, which also
  keeps undo and autosave to one entry per drag.
- Ghost and preview are painted in an overlay layer, so the panels underneath keep their cached
  display lists.

---

## 10. Accessibility

| Element | Role / behaviour |
|---|---|
| Tab strip | `tablist`; tabs are `tab` with selected state; the panel content is `tabpanel` |
| Splitter | `separator` (focusable) with a value (percentage of the split); arrow keys resize in 10 px steps |
| Floating frame | `dialog`-like group with the panel title as its label |
| Drag and drop | Keyboard alternative: tab context menu → "Move to…" (lists groups and edges) |

---

## 11. Framework changes needed in Lobo

Today `Draggable`/`DragTarget` ([widgets_extra.rs](../lobo-core/src/widgets_extra.rs)) start a drag
on pointer down, carry a `String`, have no hover feedback, and deliver only the final drop to the
topmost target rect. Pointer regions ([pointer.rs](../lobo-core/src/pointer.rs)) already capture
the primary button while it is held, but receive no other buttons. Docking needs:

| # | Change | Where |
|---|---|---|
| F1 | **Drag session v2**: typed payload (`Rc<dyn Any>`), start threshold, `cancel()` (Esc / pointer lost), current position, source id | `lobo-core` (replaces the thread-local `DRAG_SESSION`) |
| F2 | **Drop target v2**: `on_enter / on_move(pos) / on_leave / on_drop(pos)`, plus `can_accept(&payload)`. Keep the existing `DragTarget` API as a thin wrapper | `lobo-core` |
| F3 | **Drag ghost** rendered through `Overlay` following the pointer | `lobo-core` |
| F4 | **Pointer routing for all buttons**: deliver `Middle`/`Secondary` presses to regions (today `handle_down` returns early for them). Primary-button capture already exists and is reused for splitters and floating resize | `lobo-core` pointer routing |
| F5 | Cursor overrides during drags (`Grabbing`, `NotAllowed`, resize cursors). `CursorIcon` already has these; only the override during a drag is new | `lobo-core` |
| F6 | **`GlobalKey`** reparenting (§8, approach 2) | `lobo-core` tree reconciliation |
| F7 | **Multi-window runner**: several winit windows, one surface each on the shared GPU device, one `Engine` tree or sub-tree per window, cross-window drag sessions | `lobo` runner + render thread (D6) |
| F8 | **Layout-only invalidation**: a public handle (like `Repaint`) that marks a node's layout dirty without rebuilding | `lobo-core` tree |

F1–F5 benefit every drag-and-drop use (asset browser → scene, list reordering), not just docking.

### Crate layout

Generic primitives (F1–F8) go into `lobo-core`, public, so any widget can use them (asset
drag-and-drop, list reordering, a second window). Docking itself is an ordinary widget library next to the
other widgets in `lobo-core`, as the **`dock`** module (`lobo::dock` for apps):

```text
lobo-core/src/dock/
  mod.rs        // re-exports
  tree.rs       // DockLayout, DockTree, DockNode, DropTarget, operations, normalize (no UI deps)
  registry.rs   // PanelDef, PanelRegistry, PanelCx
  controller.rs // DockController (open/close/focus, autosave, cross-area moves)
  area.rs       // DockArea widget
  split.rs      // sizing + DockSplit + splitters
  tabs.rs       // DockTabs + DockTab + context menu
  drop.rs       // zone hit-testing + DropOverlay
  floating.rs   // FloatingFrame
  persist.rs    // serde, versioning, presets
  theme.rs      // DockTheme
```

---

## 12. Testing

| Level | What |
|---|---|
| Tree unit tests | Every operation; `normalize` invariants; JSON round-trip; migration of old versions; unknown-panel and unknown-instance pruning; fraction drift renormalized |
| Property tests | Random sequences of `move_panel`/`move_node`/`close`/`open` across areas keep every invariant and never lose or duplicate a panel. Includes moves between neighbouring groups, where the source group collapses |
| Zone hit-testing | Pointer positions → expected `DropTarget`, including precedence, no-op cases, and `min_size` refusals (pure function of rects + position) |
| Sizing | `ChildSize` resolution on area resize, including the shrink order when space runs out |
| Headless widget tests | Simulated pointer sequences (press, move past threshold, release) on a `DockArea`; assert the resulting layout. Click without drag activates; drag of an inactive tab doesn't build it in the source |
| Golden images | `render_png` snapshots of default layout, drag preview per zone, floating frame, maximized panel |
| Perf | Splitter drag on the editor example: zero panel rebuilds, layout-only frames |

---

## 13. Milestones

| Milestone | Scope | Exit criteria |
|---|---|---|
| **D1 Tree** | `tree.rs` + `persist.rs` with full tests | Property tests pass; layouts round-trip |
| **D2 Static docking** | `DockArea`, splits with draggable splitters, tab strips (click/close button), registry, `DockController`, F8 | `examples/editor` uses `DockArea` for its current fixed layout; splitter drag has no panel rebuilds |
| **D3 Drag & drop** | F1–F3, F5, tab dragging, reordering, 5-zone + area-edge drops, preview, cancel | Any panel can be moved to any zone; Esc cancels |
| **D4 Floating & polish** | In-window floating frames, maximize, F4 (middle-click close, context menu), keyboard shortcuts, presets, autosave, accessibility | Layout survives restart; keyboard-only "Move to…" works |
| **D5 State preservation** | Hoisting pattern documented in the editor example; F6 `GlobalKey` | Moving the Scene panel keeps the viewport source running (frame counter continues); a text field keeps its contents after a move |
| **D6 OS-window floating** | F7 multi-window runner; `FloatHost::OsWindow`; drag a tab outside the main window; cross-window drops; window positions persisted | Game panel floated to a second monitor keeps rendering; layout with OS windows survives restart; web build loads it as in-window floating |

D1 has no framework dependencies and can start immediately. D2 needs only F8: splitters reuse the
existing primary-button capture and `CursorIcon` resize cursors. D3 needs F1–F3 and F5. D6 is
scheduled after the editor MVP.

---

## 14. Open questions

1. Should layout changes go into the editor's undo stack, or only have "Reset layout"? *(Not wired
   yet: every change is one signal update, so an undo stack only needs to keep previous values.)*
2. When an OS window is closed, should its panels re-dock to their default location (proposed) or
   close? Panels that aren't `closable` are re-docked either way. *(Implemented as proposed:
   `DockController::redock`.)*
3. Should `Pixels` sizes scale with the UI scale factor when a layout is loaded on a different
   display, or stay in logical px (proposed)? *(Logical px, as proposed.)*

---

## 15. Implementation notes

Where things live:

| Piece | Where |
|---|---|
| Data model, operations, `normalize`, persistence (D1) | `lobo-core/src/dock/tree.rs`, `persist.rs`; tests in `tests/dock_tree.rs` (incl. random move sequences) |
| Sizing, splitters (§7.3) | `lobo-core/src/dock/split.rs` (`resolve_sizes`, `drag_sizes`, `reset_sizes`, `DockSplit`) |
| Zones, hit-testing, exact previews (§7.2) | `lobo-core/src/dock/drop.rs` (pure functions over the layout and the area rect) |
| `DockArea`, tabs, floating frames, controller | `lobo-core/src/dock/area.rs`, `tabs.rs`, `floating.rs`, `controller.rs`, `registry.rs`, `theme.rs` |
| F1–F3, F5: drag session, drop targets, ghost, drag cursor | `lobo-core/src/drag.rs` (`drag::start/update/finish/cancel`, `DragTarget` v2, `DragGhost` in `Overlay`) |
| F4: all buttons to regions; `PointerListener`; region cursors | `lobo-core/src/pointer.rs`, `PaintCx::listen_pointer` |
| F6: `Widget::with_global_key` | `lobo-core/src/tree.rs` (nodes move between parents within one update pass) |
| F7: several windows | `lobo-core/src/window.rs` (per-engine window state, `SecondaryWindow`), `src/secondary.rs` + `src/runner.rs` |
| F8: `NodeCx::relayout()` → `Relayout::mark()` | `lobo-core/src/tree.rs` |
| Editor | `examples/editor/dock.rs` (panels, presets, saved layout in the temp dir) |

Differences from the design above:

- **`PanelCx`** has `focused()` and `size()` methods backed by signals, instead of plain fields, so
  only a panel that reads them rebuilds when they change (a splitter drag must not rebuild panels).
- **Moving a floating frame** only re-docks over a group's *docking cross* (five small boxes in
  the middle of the group, drawn by the overlay) or a tab strip, not over the full five zones or
  the area edges: those cover every group, so a frame could otherwise never just be moved. This
  is how Dear ImGui does it.
- **Refused splits** are checked on the target's current rect before the move (either half
  smaller than its panels' `min_size`), since resolved sizes are already raised to the minimum.
- **Tabs**: the close button is shown on the active tab only (middle-click closes any tab).
  A focused tab takes Enter/Space (show), Delete (close) and `m` (open its menu) for keyboard use;
  "Move to…" lists every other group and each area edge.
- **Autosave** waits ~500 ms on native targets (tokio timer); without a timer (web, tests) it
  saves at once. The editor also calls `DockController::flush` after `run_app` returns.
- **OS windows (D6)**: each window has its own `Engine` and render thread (its own GPU device),
  not one shared device; panels that share GPU textures between windows need that later.
  A window is identified by its floating panel's root node, so docking a panel *as a split* onto
  the root of a floating window re-opens that window at the same place. A drag that leaves a
  window keeps going while the button is held; the runner hands it to the window under the
  pointer (`Engine::drag_over` / `drag_drop`).
- **Golden images** are pixel-region checks on the CPU rasterizer (`tests/dock_render.rs`), the
  convention of the other render tests, rather than stored PNG files.

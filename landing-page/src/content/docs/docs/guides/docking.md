---
title: Drag and drop, docking
description: Typed drag and drop, pointer listeners, IDE-style dockable panels, and multiple windows.
---

## Drag and drop

`Draggable` is a ready-made drag source that carries a string. `DragTarget` receives drops:

```rust
fn board() -> Widget {
  ui!(Row {
    spacing: 24.0,
    children: [
      Draggable {
        data: "todo-1",
        feedback: Text { text: "Moving todo-1" },
        child: Text { text: "Drag me" },
      },
      DragTarget {
        can_accept: |d: &DragData| d.get::<String>().is_some(),
        on_drop: |d: DragData| {
          if let Some(id) = d.get::<String>() {
            log::info!("dropped {id}");
          }
        },
        child: SizedBox { width: 160.0, height: 80.0, child: Text { text: "Drop here" } },
      },
    ],
  })
}
```

`feedback` is the ghost shown under the pointer. `DragTarget` also has `on_enter`, `on_move`
(with `d.position()`) and `on_leave` for hover feedback.

Payloads are not limited to strings. Start a drag from your own widget with
`lobo::drag::start(Rc::new(value), position, ghost)` and any `'static` type comes out of
`d.get::<T>()` on the target. `lobo::drag::{update, finish, cancel}` drive the rest of the
drag, and Escape cancels it.

## Pointer events

- `GestureDetector { on_tap, on_hover, on_drag, on_scroll, child }` covers the common gestures.
- `PointerListener { on_event, cursor, child }` receives every pointer event for every button
  over its child. A handled primary press captures the pointer until release.
- `MouseRegion { cursor, on_enter, on_exit, on_hover, child }` changes the cursor and reports hover.

## Dockable panels

`lobo::dock` gives you an IDE-style layout: panels in tab groups, resizable splits, drag a tab to
dock it next to or inside another group, float it, maximize it, or move it to its own OS window.
The layout is plain data you can save as JSON.

```rust
use lobo::dock::{ChildSize, DockArea, DockController, DockLayout, PanelDef, PanelRegistry};
use lobo::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
  // Panel state lives outside the panels, so it survives moving a panel around.
  let notes = Signal::new(String::from("Drag my tab somewhere else."));

  let registry = PanelRegistry::new()
    .panel(PanelDef::new("files", "Files", |_| ui!(Text { text: "main.rs" })))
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
  run_app(ui!(App { title: "Dock demo", home: DockArea { controller: dock, area: "main" } }))
}
```

| Piece | Role |
| --- | --- |
| `PanelRegistry` / `PanelDef` | Each panel kind: id, title and a builder for its content |
| `DockLayout` | Pure data: the split tree per area, floating panels, the maximized panel |
| `DockController` | Owns the `Signal<DockLayout>` and applies every change |
| `DockArea` | The widget that shows one area and accepts drops |

Only the active tab of each group is built, so keep state that must survive outside the panel
(in a signal or a provider, as `notes` above).

Run `cargo run --example dock_demo` in the repository to try it. The full design is in
[`docs/docking.md`](https://github.com/aglis-lab/lobo/blob/main/docs/docking.md).

## Multiple windows

`SecondaryWindow { id, title, rect, child, on_change, on_close }` opens another OS window on
desktop while it is mounted. `multi_window_supported()` tells you whether the host can; on the
web and mobile, docking shows floating panels inside the main window instead.

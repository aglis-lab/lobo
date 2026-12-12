---
title: Layout
description: Rows, columns, stacks, flex, grids and how constraints flow through the tree.
---

Lobo uses Flutter's layout model: **constraints go down, sizes go up, the parent sets the
position.** Each widget receives minimum and maximum sizes from its parent, picks a size inside
them, and positions its children. Units are logical pixels, with the origin at the top left.

## Rows and columns

`Row` lays children out horizontally, `Column` vertically.

```rust
fn toolbar() -> Widget {
  ui!(Row {
    spacing: 8.0,
    cross_axis_alignment: CrossAxisAlignment::Center,
    children: [
      Icon { icon: Icons::MENU },
      Expanded { child: Text { text: "Title" } },
      IconButton { icon: Icons::SEARCH, on_pressed: || {} },
    ],
  })
}
```

| Field | Meaning |
| --- | --- |
| `spacing` | Gap between children |
| `main_axis_alignment` | `Start`, `End`, `Center`, `SpaceBetween`, `SpaceAround`, `SpaceEvenly` |
| `cross_axis_alignment` | `Start`, `End`, `Center`, `Stretch` |
| `main_axis_size` | `Max` (fill the space, the default) or `Min` (shrink to the children) |

`Expanded { child }` takes the remaining space, shared by `flex`. `Flexible` may be smaller
than its share. `Spacer` is an empty `Expanded`.

## Boxes and spacing

| Widget | Use |
| --- | --- |
| `Container` | Padding, margin, background `color`, `border`, corner `radius`, fixed `width`/`height`, `alignment` |
| `SizedBox` | A fixed width and/or height, or an empty gap |
| `Center`, `Align` | Position one child inside the available space |
| `SafeArea` | Inset the child away from notches, status bars and the home indicator |

`Padding` is plain data: `Padding::all(16.0)`, `Padding::symmetric(16.0, 8.0)`, or
`Padding { left: 8.0, top: 4.0 }` with the other sides at zero.

## Stacking

`Stack` paints children on top of each other. `Positioned` pins a child to the stack's edges:

```rust
fn badge_on_avatar() -> Widget {
  ui!(Stack {
    children: [
      Container { width: 48.0, height: 48.0, radius: 24.0, color: Color::hex(0xE4E4E7) },
      Positioned {
        right: 0.0,
        top: 0.0,
        child: Container { width: 12.0, height: 12.0, radius: 6.0, color: Color::hex(0xDC2626) },
      },
    ],
  })
}
```

## Wrapping and grids

- `Wrap` flows children onto new lines, with `spacing` and `run_spacing`.
- `Grid` is a CSS-style grid (backed by Taffy):

```rust
fn grid() -> Widget {
  ui!(Grid {
    columns: 3,
    gap: 12.0,
    children: [Text { text: "a" }, Text { text: "b" }, Text { text: "c" }, Text { text: "d" }],
  })
}
```

For long or large collections, use the virtualized `ListViewBuilder` and `GridView` instead
(see [Lists and scrolling](/docs/guides/lists/)).

## Relayout boundaries

When a widget rebuilds, Lobo re-runs layout only up to the nearest **relayout boundary**: a
widget whose size does not depend on its children. `SizedBox`, `ListView`, `ListViewBuilder`,
`GridView`, `AppBar` and `Scaffold` are boundaries, so a change deep inside a list item does not
lay out the whole window again.

If you build a widget that resizes interactively (a splitter, a resize handle), use
`NodeCx::relayout()` to get a `Relayout` handle that re-runs that node's layout without
rebuilding it.

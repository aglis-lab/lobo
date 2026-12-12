---
title: Lists and scrolling
description: Scrollable lists, virtualized lists and grids for 100k+ items, and controlling scroll position.
---

## Short lists

For a handful of items, `ListView` takes its children directly:

```rust
ui!(ListView { children: [Text { text: "One" }, Text { text: "Two" }, Text { text: "Three" }] })
```

`SingleChildScrollView` scrolls any single child, such as a long form.

## Long lists

`ListViewBuilder` builds only the rows you can see (plus a few either side), so it stays fast
with 100,000 rows:

```rust
fn big_list() -> Widget {
  ui!(ListViewBuilder {
    item_count: 100_000,
    item_extent: 48.0,
    item_builder: |i: usize| ui!(ListTile { title: Text { text: format!("Row {i}") } }),
  })
}
```

- Set `item_extent` when every row has the same height. That is the fastest case.
- Leave it out for rows of different heights. Rows are measured as they appear;
  `estimated_item_extent` helps size the scrollbar before then.
- `spacing`, `padding` and `overscan` (extra rows built off screen) are optional.

`GridView` does the same for grids, with `cross_axis_count` columns:

```rust
ui!(GridView {
  item_count: 10_000,
  cross_axis_count: 4,
  item_extent: 120.0,
  main_axis_spacing: 8.0,
  cross_axis_spacing: 8.0,
  item_builder: |i: usize| ui!(Card { child: Text { text: format!("{i}") } }),
})
```

## Controlling the scroll position

Pass a `ScrollController` to read or change the position:

```rust
fn jump_list() -> Widget {
  let controller = ScrollController::new();
  let jump = controller.clone();
  ui!(Column {
    children: [
      TextButton {
        on_pressed: move || {
          jump.animate_to_index(5_000, ScrollAlignment::Center, 400.0, Curve::EaseInOut);
        },
        child: Text { text: "Go to row 5000" },
      },
      Expanded {
        child: ListViewBuilder {
          controller: controller,
          item_count: 10_000,
          item_builder: |i: usize| ui!(Text { text: format!("Row {i}") }),
        },
      },
    ],
  })
}
```

| Method | Does |
| --- | --- |
| `jump_to(offset)` / `animate_to(offset, ms, curve)` | Scroll to a pixel offset |
| `jump_to_index(i, alignment)` / `animate_to_index(i, alignment, ms, curve)` | Scroll to an item; only the target's neighbourhood is built, not the rows in between |
| `offset()`, `max_scroll_extent()`, `viewport_extent()` | Read the position (`offset()` subscribes) |

`ScrollAlignment` is `Start`, `Center` or `End`.

## Touch and scroll physics

Touch scrolling has momentum (fling) and an overscroll bounce. A small movement threshold tells
a tap from a scroll, so buttons inside a list don't fire when you meant to scroll. Mouse wheels
and trackpads scroll directly.

Add a `Scrollbar` around a scroll view to show a draggable scrollbar, and a `RefreshIndicator`
for pull-to-refresh.

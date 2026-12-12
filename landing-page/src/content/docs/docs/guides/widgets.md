---
title: Widgets and ui!
description: Define widgets with derive(Widget), build trees with ui!, and write primitives that lay out and paint themselves.
---

Everything on screen is a widget. A widget is a plain Rust struct; its fields are its
properties. There are two kinds:

- **Composite widgets** implement `build` and return other widgets. Most of your app is these.
- **Primitive widgets** return `None` from `build` and implement `layout` and `paint`
  themselves. `Text`, `Row` and `CustomPaint` are primitives.

## Defining a widget

```rust
use lobo::*;

#[derive(Widget)]
struct Greeting {
  name: String,
  #[widget(optional)]
  excited: bool,
}

impl Element for Greeting {
  fn build(&self, _cx: &Context) -> Option<Widget> {
    let mark = if self.excited { "!" } else { "." };
    Some(ui!(Text { text: format!("Hello, {}{mark}", self.name) }))
  }
}
```

- Fields are **required** unless marked `#[widget(optional)]`. An optional field you leave
  out uses `Default::default()`.
- Put `#[widget(optional)]` on the struct to make every field optional.
- Setters convert for you: a `String` field takes `"text"`, an `Option<T>` field takes a `T`, a
  `Vec<Widget>` field takes `[a, b]`, and a callback field takes a closure.

## Building trees with `ui!`

```rust
fn greetings(done: bool) -> Widget {
  ui!(Column {
    spacing: 8.0,
    children: [
      Greeting { name: "Ada" },
      Greeting { name: "Linus", excited: true },
      if done { Text { text: "Done" } } else { Spinner {} },
    ],
  })
}
```

Inside `ui!`:

| You write | It means |
| --- | --- |
| `Name { ... }` | A nested widget (or a plain-data builder like `Padding { left: 8.0 }`) |
| `[a, b, ...]` | A list; each item is a widget or an expression |
| `if` / `match` / `{ ... }` | Each branch is a value, so branches can build different widgets |
| anything else | An ordinary Rust expression |

`ui!` treats any `UpperCaseName { ... }` as a widget. To pass a plain struct value, build it in
a `let` first (or wrap it in parentheses):

```rust
let painter = Dot { color: Color::hex(0xF97316) };
ui!(CustomPaint { painter: painter, size: Size::new(24.0, 24.0) })
```

Closures are plain Rust; call `ui!` again inside them.

The whole `ui!(...)` expression is a `Widget`, so `build` returns `Some(ui!(...))`.

## Keys

When a list of children changes order, give each child a key so its state follows it:

```rust
let rows = items.iter().map(|item| ui!(ListTile { title: Text { text: item.name.clone() } })
  .with_key(item.id));
```

`with_global_key(key)` keeps a widget's node, state and focus even when a rebuild moves it to a
different parent.

## Reading context

`build` gets a `&Context`. Use it to read values provided above you:

- `ThemeData::of(cx)`: the current theme.
- `MediaQuery::of(cx)`: screen size, safe-area padding, dark mode.
- `cx.read::<T>()`: a value from the nearest `Provider` of `T` (see
  [State and signals](/docs/guides/state/)).
- `Navigator::of(cx)`, `Overlay::of(cx)`, `ScaffoldMessenger::of(cx)`.

## Custom painting

For one-off drawing, implement `CustomPainter` and wrap it in `CustomPaint`:

```rust
struct Dot {
  color: Color,
}

impl CustomPainter for Dot {
  fn paint(&self, canvas: &mut Recorder<'_>, rect: Rect, _theme: &ThemeData) {
    canvas.fill_circle(rect.center(), rect.width.min(rect.height) / 2.0, self.color);
  }

  fn should_repaint(&self, old: &Self) -> bool {
    self.color != old.color
  }
}
```

The canvas has rectangles, lines, circles, polygons, SVG paths, text, images, clips and
opacity layers (see [Rendering](/docs/architecture/rendering/)).

## Primitive widgets

To control layout and painting yourself, return `None` from `build` and override the other
`Element` methods:

| Method | Purpose |
| --- | --- |
| `children()` | The child widgets the framework should mount |
| `layout(cx, constraints)` | Size yourself within `constraints` and place children |
| `paint(cx)` | Draw, and call `cx.paint_children()` where children should appear |
| `attach(cx)` / `dispose(cx)` | Run when the widget is put on a node and when the node is removed |

Read the built-in widgets in `lobo-core/src/basic.rs` and `widget.rs` for complete examples.

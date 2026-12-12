---
title: Theming
description: Light and dark themes, the color scheme, the type scale and custom fonts.
---

## Light, dark and system

`App` takes a light theme, a dark theme and a mode:

```rust
run_app(ui!(App {
  theme: ThemeData::light(),
  dark_theme: ThemeData::dark(),
  theme_mode: ThemeMode::System, // or Light / Dark
  home: Home {},
}))
```

With `ThemeMode::System`, the app follows the OS (or browser) setting and switches live when it
changes.

## The default look

The built-in themes use the **shadcn/ui Zinc** palette: near-black and white surfaces,
neutral greys, a monochrome primary color and red for errors. Both themes are checked for WCAG
2.1 AA contrast (4.5:1 for text).

The widget set and type scale follow Material 3, so the result is Material components with
shadcn colors: for example, buttons and inputs use small corner radii and outlined cards,
while sheets and drawers keep their Material shapes.

## Changing colors

`ThemeData` has a `color_scheme` (Material 3 color roles) and a `text_theme`. Start from a
built-in theme and change what you need:

```rust
fn brand_theme() -> ThemeData {
  let mut theme = ThemeData::light();
  theme.color_scheme.primary = Color::hex(0x2563EB);
  theme.color_scheme.on_primary = Color::hex(0xFFFFFF);
  theme
}
```

The main color roles:

| Role | Used for |
| --- | --- |
| `primary` / `on_primary` | Filled buttons, selected controls, focus |
| `primary_container`, `secondary_container` | Tonal buttons, selected chips, navigation indicators |
| `surface` / `on_surface` | Backgrounds and default text |
| `surface_container_*` | Cards, menus, sheets, from lowest to highest |
| `on_surface_variant` | Secondary text and icons |
| `outline`, `outline_variant` | Borders and dividers |
| `error` / `on_error` | Errors and destructive actions |
| `inverse_surface` | Snack bars and tooltips |

## Using the theme in your widgets

```rust
#[derive(Widget)]
struct Swatch {}

impl Element for Swatch {
  fn build(&self, cx: &Context) -> Option<Widget> {
    let theme = ThemeData::of(cx);
    Some(ui!(Container {
      color: theme.color_scheme.primary_container,
      padding: Padding::all(16.0),
      child: Text { text: "Primary container", style: theme.text_theme.title_medium.clone() },
    }))
  }
}
```

Reading `ThemeData::of(cx)` in `build` means the widget rebuilds when the theme changes.

## Text styles

`TextTheme` is the Material 3 type scale: `display_*`, `headline_*`, `title_*`, `body_*` and
`label_*`, each in large, medium and small. A `TextStyle` only sets what you give it and
inherits the rest:

```rust
ui!(Text { text: "Title", style: TextStyle { bold: true, size: 20.0 } })
```

## A different theme for part of the app

Wrap a subtree in `Theme { data, child }` to give it its own theme.

## Fonts

Lobo bundles a small sans-serif fallback font (Lobo Sans) and a Lucide icon subset, so text and
icons render even where no system fonts exist (browsers, CI containers). Add your own fonts with
`App::fonts`:

```rust
use std::sync::Arc;

let inter: Arc<[u8]> = Arc::from(&include_bytes!("../assets/Inter.ttf")[..]);
run_app(ui!(App { fonts: vec![inter], home: Home {} }))
```

Fonts registered here are used for both measuring text on the UI thread and drawing it on the
render thread.

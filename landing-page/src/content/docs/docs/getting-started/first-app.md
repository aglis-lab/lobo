---
title: Your first app
description: Build a counter with a widget, a signal and a button, then grow it into a small app.
---

This page builds a counter step by step. It covers the three ideas you use everywhere in Lobo:
widgets, `ui!` and signals.

## 1. A widget

A widget is a struct with `#[derive(Widget)]`. Composite widgets implement `Element::build`
and return the widgets they are made of.

```rust
use lobo::*;

#[derive(Widget)]
struct Counter {
  count: Signal<i32>,
}

impl Element for Counter {
  fn build(&self, _cx: &Context) -> Option<Widget> {
    let inc = self.count.clone();
    Some(ui!(Container {
      padding: Padding::all(24.0),
      child: Column {
        spacing: 12.0,
        children: [
          Text { text: format!("Count: {}", self.count.get()) },
          FilledButton {
            on_pressed: move || inc.set(inc.peek() + 1),
            child: Text { text: "Increment" },
          },
        ],
      },
    }))
  }
}
```

- `ui!(Name { field: value, ... })` builds a widget. Nested `Name { ... }` values are widgets
  too, and `[a, b]` is a list of children.
- `self.count.get()` reads the signal **and subscribes this widget** to it.
- `inc.peek()` reads without subscribing. Use it in event handlers.
- `inc.set(...)` stores a new value. If it changed, every widget that read it rebuilds.

## 2. The app

`App` is the root. It installs the theme, overlays (for dialogs and menus) and snack bars.
`run_app` opens the window and runs until it is closed.

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
  run_app(ui!(App {
    title: "Counter",
    theme: ThemeData::light(),
    dark_theme: ThemeData::dark(),
    theme_mode: ThemeMode::System,
    home: Counter { count: Signal::new(0) },
  }))
}
```

`ThemeMode::System` follows the OS light or dark setting and switches live.

## 3. A real screen

Wrap the content in a `Scaffold` to get an app bar, a body and a floating action button:

```rust
#[derive(Widget)]
struct Home {
  count: Signal<i32>,
}

impl Element for Home {
  fn build(&self, _cx: &Context) -> Option<Widget> {
    let inc = self.count.clone();
    Some(ui!(Scaffold {
      app_bar: AppBar { title: Text { text: "Counter" } },
      body: Center { child: Text { text: format!("{}", self.count.get()) } },
      floating_action_button: FloatingActionButton {
        on_pressed: move || inc.set(inc.peek() + 1),
        child: Icon { icon: Icons::ADD },
      },
    }))
  }
}
```

## Debugging tools

In debug builds, press **F3** for the performance overlay (UI thread and render thread times)
and **F4** to flash the regions that were redrawn. Both are compiled out of release builds.

## Where to go next

- [Widgets and `ui!`](/docs/guides/widgets/): custom widgets, optional fields, conditionals.
- [State and signals](/docs/guides/state/): sharing state with `Provider`.
- [Async and background work](/docs/guides/async/): loading data without freezing the UI.

---
title: Navigation and overlays
description: Route stacks with Navigator, dialogs, bottom sheets, snack bars, menus and shared-element transitions.
---

`App` installs everything on this page for you: an `Overlay` for floating layers and a
`ScaffoldMessenger` for snack bars. You only add a `Navigator` when you have more than one
screen.

## Routes

`Navigator` keeps a stack of screens. Register named routes and push them from anywhere below:

```rust
use std::collections::HashMap;

fn routes() -> Widget {
  let mut routes: HashMap<String, RouteBuilder> = HashMap::new();
  routes.insert(
    "/".into(),
    RouteBuilder::from(|cx: &Context| {
      let nav = Navigator::of(cx).expect("inside a Navigator");
      ui!(FilledButton {
        on_pressed: move || {
          nav.push_named("/settings");
        },
        child: Text { text: "Open settings" },
      })
    }),
  );
  routes.insert("/settings".into(), RouteBuilder::from(|_: &Context| ui!(Text { text: "Settings" })));
  ui!(Navigator { routes: routes, initial_route: "/" })
}
```

`NavigatorController` (from `Navigator::of(cx)`, or pass your own `controller`) has:

| Method | Does |
| --- | --- |
| `push(name, builder)` | Push a screen built by a closure; `name` is optional |
| `push_named(name)` | Push a registered route; returns `false` if it does not exist |
| `push_replacement(name, builder)` | Replace the top screen |
| `pop()` / `maybe_pop()` | Go back one screen |
| `pop_until(predicate)` | Go back until a route matches |
| `can_pop()`, `depth()`, `current_name()` | Inspect the stack |

The system **Back** action (Android back button, `Escape`) closes the top modal first and then
pops the navigator.

### Shared-element transitions

Wrap the same element on two screens in a `Hero` with the same `tag`. When the second screen
is pushed, the element animates from its old position to its new one:

```rust
ui!(Hero { tag: "avatar", child: CircleAvatar { child: Text { text: "AL" } } })
```

## Dialogs

`show_dialog` puts a dialog above everything, with a scrim that blocks clicks, keyboard focus
trapped inside, and dismissal on Escape, Back or an outside tap (when `barrier_dismissible` is
`true`). The builder receives a callback that closes the dialog:

```rust
fn confirm(cx: &Context) {
  show_dialog(cx, true, |close: Callback| {
    let ok = close.clone();
    ui!(AlertDialog {
      title: Text { text: "Delete file?" },
      content: Text { text: "This cannot be undone." },
      actions: [
        TextButton { on_pressed: move || close.call(), child: Text { text: "Cancel" } },
        FilledButton { on_pressed: move || ok.call(), child: Text { text: "Delete" } },
      ],
    })
  });
}
```

`show_modal_bottom_sheet(cx, show_drag_handle, builder)` works the same way for bottom sheets.
`show_date_picker` and `show_time_picker` open the picker dialogs.

## Snack bars

```rust
fn saved(cx: &Context) {
  if let Some(messenger) = ScaffoldMessenger::of(cx) {
    messenger.show_snack_bar(ui!(Text { text: "Saved" }), None, 3000);
  }
}
```

Snack bars queue up and dismiss themselves after the given milliseconds. Pass a
`SnackBarAction` to add a button.

## Menus and tooltips

`MenuAnchor`, `DropdownMenu`, `PopupMenuButton` and `MenuBar` open in the overlay, close on an
outside tap or Escape, and support keyboard navigation. `Tooltip` shows on hover, long press or
focus. See the [widget catalog](/docs/widgets/catalog/).

## Your own floating layers

For anything else that floats, insert an entry into the overlay directly:

```rust
let overlay = Overlay::of(cx).expect("inside an App");
let handle = overlay.insert(|| ui!(Text { text: "Floating" }));
// later
handle.remove();
```

Wrap it in a `ModalBarrier` if it should block the content behind it.

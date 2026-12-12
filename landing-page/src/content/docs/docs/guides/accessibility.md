---
title: Accessibility
description: The semantic tree, how it reaches each platform's screen reader, and how to annotate your own widgets.
---

Lobo keeps a semantic tree next to the widget tree. Each node has a role, a label, a value,
states (checked, selected, disabled), its bounds and the actions a screen reader can perform.
Changes are sent as small incremental updates.

## Built-in widgets

You get accessibility for free with the built-in widgets. `Text`, the buttons, `TextField`,
`Checkbox`, `Radio`, `Switch`, `Slider`, `TabBar`, `NavigationBar`, `NavigationRail`,
`NavigationDrawer`, `AlertDialog` and `Image` publish their roles, labels, values and actions
automatically. Dialogs announce themselves through an assertive live region.

## Platform bridges

| Platform | Bridge |
| --- | --- |
| Desktop | `DesktopAccessibilityAdapter` connected to the window |
| Web | A hidden ARIA tree in a Shadow DOM next to the canvas |
| iOS | `UIAccessibility` elements through `LoboView.swift` |
| Android | An `AccessibilityNodeProvider` through `LoboView.kt` |

## Annotating custom widgets

Wrap custom UI in `Semantics` to describe it:

```rust
fn rating() -> Widget {
  ui!(Semantics {
    role: AccessibilityRole::Slider,
    label: "Rating",
    value: "4 of 5",
    child: Text { text: "★★★★☆" },
  })
}
```

| Field | Purpose |
| --- | --- |
| `role` | What it is (`Button`, `Slider`, `Checkbox`, `Image`, ...) |
| `label`, `value`, `hint` | What the screen reader says |
| `checked`, `selected`, `disabled` | State |
| `live_region` | Announce changes politely or assertively |
| `on_tap` | The action performed when the user activates it |

## Keyboard and focus

All interactive widgets are reachable with Tab and Shift+Tab, show a focus ring, and respond to
Enter and Space. Modal dialogs, sheets and drawers trap focus inside until they close.

## Motion and contrast

- `MediaQuery::of(cx).disable_animations` follows the platform's reduce-motion setting, and
  `accessible_navigation` reports when a screen reader or switch control is active.
- The default themes meet WCAG 2.1 AA contrast for text.

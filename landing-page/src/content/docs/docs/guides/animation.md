---
title: Animation
description: Implicit animations, value and spring animations, easing curves, and the primitives underneath.
---

Animations in Lobo are declarative: you say what the value should be now, and the widget
animates to it. When nothing is moving, no frames are drawn and the CPU stays idle.

## Implicit animations

These widgets animate whenever one of their fields changes:

| Widget | Animates |
| --- | --- |
| `AnimatedContainer` | `width`, `height`, `color`, `radius` |
| `AnimatedOpacity` | `opacity` |
| `AnimatedSwitcher` | Fades in the new `child` when the child's widget type or key changes |

```rust
fn details(open: bool) -> Widget {
  ui!(AnimatedContainer {
    width: if open { 240.0 } else { 120.0 },
    height: 48.0,
    radius: 8.0,
    duration_ms: 250.0,
    curve: Curve::EaseOut,
    child: AnimatedOpacity {
      opacity: if open { 1.0 } else { 0.4 },
      duration_ms: 250.0,
      child: Text { text: "Details" },
    },
  })
}
```

## Animating any value

`AnimatedValue` animates a number towards `target` and calls `builder` with the current value
on every frame:

```rust
fn bar(open: bool) -> Widget {
  ui!(AnimatedValue {
    target: if open { 1.0 } else { 0.0 },
    duration_ms: 300.0,
    curve: Curve::EaseInOut,
    builder: |t: f32| ui!(Container { width: 40.0 + 200.0 * t, height: 8.0, radius: 4.0 }),
  })
}
```

Set `repeat: true` to loop.

`AnimatedSpring` does the same with spring physics instead of a fixed duration. Tune it with
`stiffness` and `damping`; values can overshoot the target before settling:

```rust
fn puck(x: f32) -> Widget {
  ui!(AnimatedSpring {
    target: x,
    builder: |pos: f32| ui!(Opacity { opacity: pos.clamp(0.0, 1.0), child: Text { text: "Hi" } }),
  })
}
```

## Curves

`Curve::Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `FastOutSlowIn` (the default), or your own
`Curve::CubicBezier(x1, y1, x2, y2)`.

## Primitives

The widgets above are built from small types in `lobo::anim` you can use directly, for example
in a `CustomPainter`:

| Type | What it is |
| --- | --- |
| `Tween<T>` | Interpolates between two `Lerp` values (`f32`, `f64`, `(f32, f32)`) with a curve; use `lerp_color` for colors |
| `AnimatedF32` | A value that moves towards a target over a duration |
| `Spring` | A damped spring you `advance` towards a target |
| `LoopingPhase` | A repeating 0..1 phase for spinners and pulses |

When something is still moving, call `lobo::anim::request_frame()` to get another frame.

## Reduced motion

`MediaQuery::of(cx).disable_animations` reflects the platform's reduce-motion setting.
`lobo::anim::set_enabled(false)` turns animations off on the current thread, which is also
useful for snapshot tests.

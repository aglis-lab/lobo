---
title: Desktop
description: Run Lobo apps on macOS, Linux and Windows, choose a renderer, and use desktop-only features.
---

On desktop, `run_app` opens a window with [winit](https://github.com/rust-windowing/winit),
runs your widgets on the main thread and renders on a dedicated `lobo-render` thread.

```rust
use lobo::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
  run_app(ui!(App {
    title: "My app",
    window_size: Size::new(1024.0, 768.0),
    home: Home {},
  }))
}
```

## Renderers

| Feature | Renderer | Presents with |
| --- | --- | --- |
| `cpu` (default) | `vello_cpu` | `IOSurface` + `CALayer` on macOS (from the render thread), `softbuffer` on Linux and Windows |
| `gpu` | `wgpu` (Metal, Vulkan, DX12) | A `wgpu` surface |

With both features enabled, Lobo uses the GPU and falls back to the CPU renderer if no adapter
is available. Setup errors are returned from `run_app` rather than panicking.

## Window features

| `App` field | Does |
| --- | --- |
| `title` | Window title; updates when it changes |
| `window_size` | Initial size in logical pixels (default 1280 × 720) |
| `on_close_requested` | Return `false` to keep the window open (unsaved changes) |
| `max_fps` | Cap the frame rate; `0` (default) follows the monitor |
| `fonts` | Extra font files |
| `perf_monitor`, `show_damage` | Debug overlays, compiled out of release builds |

Widgets set the mouse cursor with `CursorIcon` (through `MouseRegion`, `PointerListener` or
`set_cursor_icon`). `ThemeMode::System` follows the OS appearance live.

## More than one window

`SecondaryWindow` opens another OS window while it is mounted, sharing the same UI thread and
state. Docked panels can be torn off into their own windows this way. See
[Drag and drop, docking](/docs/guides/docking/).

## Debugging

In debug builds:

- **F3** toggles the performance overlay, with UI thread and render thread times shown
  separately.
- **F4** flashes the regions redrawn each frame, so you can spot unnecessary repaints.

Set `RUST_LOG=trace` with `env_logger` to see framework logs.

## Headless rendering

With the `embedded-cpu` feature, `lobo::render_png(widget, width, height)` renders a widget tree
to PNG bytes without a window. Useful for snapshot tests and generating images in CI.

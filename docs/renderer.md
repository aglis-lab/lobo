# Renderer

How Lobo draws, and how the drawing pipeline is split into crates.

`lobo-renderer` (`renderer/`) owns the `Renderer` trait, geometry, paint & image types, display
lists, `Recorder`, retained `Scene`, compact binary `Frame` codec, bundled fonts (`ICON_FONT` and
`DEFAULT_TEXT_FONT`), and optional shared `ParleyTextShaper` / `MeasureRenderer`.

- `lobo-renderer-cpu` (`renderer-cpu/`) implements `PixmapRenderer` backed by `vello_cpu` + `parley`.
- `lobo-renderer-gpu` (`renderer-gpu/`) implements `GpuRenderer` backed by `wgpu` + `parley` + `swash`.
- `lobo` (root crate) re-exports `lobo-core`, drives `lobo_core::Engine` on the UI thread, and owns the dedicated off-UI
  `RenderThread` (or Web Worker `OffscreenCanvas`), with automatic GPU→CPU fallback when both
  `gpu` and `cpu` features are enabled.

## Model

Widgets never touch a graphics device. They draw through `&mut dyn Renderer` (`lobo-renderer`,
re-exported by `lobo`):

```text
UI Thread:     widget tree ─▶ layout (ParleyMeasurer) ─▶ Recorder ─▶ Scene ─▶ owned Frame
                                                                                    │ (bounded latest-wins mailbox / postMessage)
Render Thread:                                                           draw_batch ▼
                                                                   GpuRenderer / PixmapRenderer ─▶ Present
```

- **Units**: logical pixels (`1 px = 1 dp`), origin top-left. Default window size is `HD_720` (1280×720).
- **Fonts**: Every backend and `ParleyMeasurer` loads `ICON_FONT` (Lucide subset, ~26 KB) and
  `DEFAULT_TEXT_FONT` (`Lobo Sans`, MIT-licensed geometric sans fallback, ~14 KB), so text never
  renders blank in browsers (`wasm32`) or headless CI containers without OS fonts. Custom fonts
  added via `App::fonts` are synced to both the UI shaper and the render thread.
- **Primitives** (`Renderer` trait):
  - `size`, `measure_text`, `clear`
  - `fill_rect`, `stroke_rect`, `draw_line`, `fill_circle`, `stroke_circle`
  - `fill_polygon`, `fill_path`, `stroke_path`
  - `draw_text`, `draw_image` (`ImageData`, `ImageFit::{Contain, Cover, Fill, ScaleDown, None}`)
  - `push_clip`, `push_clip_rrect`, `pop_clip`
  - `push_opacity`, `pop_opacity`
  - `snap_rect`, `draw_batch`

## Crate Boundaries

```text
lobo (winit, RenderThread, Web, Android, C ABI FFI; re-exports lobo-core)
  ├── lobo-core (widgets, signals, layout, Engine)
  │     ├── lobo-renderer
  │     ├── lobo-anim
  │     └── lobo-macros
  ├── lobo-renderer-cpu ──▶ lobo-renderer
  └── lobo-renderer-gpu ──▶ lobo-renderer
```

- `lobo-core` never depends on `lobo-renderer-cpu`, `lobo-renderer-gpu`, or `winit`.
- `lobo-renderer-cpu` and `lobo-renderer-gpu` depend only on `lobo-renderer` (no cyclic dev-deps).

## Backend Notes

- **CPU (`lobo-renderer-cpu`)**: `vello_cpu::RenderContext` renders vector shapes, rounded clips,
  opacity layers, cached premultiplied `ImageData` pixmaps, and `parley` glyph runs into a retained
  `Pixmap`. On macOS, `MacPresenter` presents via `IOSurface` + `CALayer` directly from the render
  thread; on Linux/Windows, `RenderThread` hands off a rendered `CpuBlitBuffer` for fast main-thread
  `softbuffer` presentation. Multithreading on `vello_cpu` is enabled on native targets and disabled
  on `wasm32`.
- **GPU (`lobo-renderer-gpu`)**: Batched triangle list on `wgpu` targeting `Limits::downlevel_defaults()`
  on native and `Limits::downlevel_webgl2_defaults()` on `wasm32` (WebGPU + WebGL2). Supports SDF
  rounded rects/circles/capsules, anti-aliased polygon fringes, rounded-rect clipping in the fragment
  shader, opacity multiplication, cached per-image GPU textures, clamped-scale rasterization for
  oversized SVG paths, monochrome `R8` glyph atlas, and an `Rgba8Unorm` color emoji glyph atlas via
  `swash`, plus async `GpuRenderer::for_window_async` / `headless_async` initialization.

# Renderer

How Lobo draws, and how the drawing code is split into crates.

The `renderer` crate holds the `Renderer` trait, geometry, paint types, display lists, `Recorder`,
and `Scene`. `renderer-cpu` implements a software `PixmapRenderer` backed by `vello_cpu`.
`renderer-gpu` implements `GpuRenderer` on `wgpu`. Lobo's `cpu` feature (default) runs the window
on `vello_cpu`; the `gpu` feature runs it on `wgpu` instead (`App::render_png` stays CPU).

## Model

Widgets never touch a device. They draw through the `Renderer` trait (`renderer/src/lib.rs`,
re-exported by `lobo` via `src/render/mod.rs`):

```
widget tree ──layout──▶ rects ──paint──▶ Recorder ──▶ Scene ──draw_batch──▶ backend (pixels, GPU)
```

- **Units**: logical pixels, origin top-left. 1 px = 1 Material dp. The default canvas is
  `HD_720` (1280x720).
- **Geometry**: `Offset`, `Size`, `Rect` (`translate`, `deflate(left, top, right, bottom)`,
  `inflate`, `intersect`, `intersects`, `union`, `round_out`, `center_rect`, ...).
- **Paint**: `Color` (sRGB, straight alpha, `over()` for source-over), `TextPaint`, `Border`,
  `BoxPaint` (fill + border + radius + elevation), `ToggleColors`, `TrackColors`, `IconData`.
  `TextPaint::family` picks a font registered with the backend (`None` is the system UI font).
- **Icons**: `IconData` is either `Font(char)`, a glyph of the bundled icon font, or
  `Path { d, size, stroke }`, SVG path data on a `size`-unit grid, filled or stroked.
  `ICON_FONT` ([Lucide](https://lucide.dev), ISC, subset to lobo's `Icons`, ~26 KB) is
  registered by every backend. `Icons::*` (`src/material/icons.rs`) and the font are generated
  by `scripts/gen_icons.py`, which also prints a path icon for any other Lucide icon.
  `draw_icon` draws font icons as text and path icons with `fill_path` / `stroke_path`.

### Primitives (a backend must implement)

| Method | Meaning |
|---|---|
| `size` | canvas size in logical px |
| `measure_text` | one-line size of a string; layout depends on it |
| `clear` | fill the whole canvas, ignoring the clip |
| `fill_rect`, `stroke_rect` | rounded rect fill / inside outline |
| `draw_line`, `fill_circle`, `stroke_circle` | basic shapes |
| `fill_polygon` | convex polygon through the given points (3D viewports, arrow heads) |
| `fill_path`, `stroke_path` | SVG path data, scaled then moved to `origin`; strokes have round caps and joins (icons, vector shapes) |
| `draw_text` | one line, top-left at `origin` |
| `push_clip`, `pop_clip` | nested clip rects (intersected) |

`snap_rect` is optional: it returns the rect a backend will actually cover on its device grid
(identity for pixel backends). `draw_batch` is optional: it draws a clipped damaged frame batch
and defaults to replaying each `DrawCmd` through the primitives.

### Widget-level helpers (`src/render/mod.rs`)

`draw_shadow`, `draw_box`, `draw_icon`, `draw_checkbox`, `draw_radio`, `draw_switch`,
`draw_slider`, `draw_linear_progress`, `draw_circular_progress`, `draw_focus`, `draw_caret`.

They are free functions in `lobo::render` built from the `Renderer` primitives, because a backend
never sees them once drawing is batched through `Recorder` and `Scene`.

### Writing a backend

1. Implement the primitives.
2. Make `measure_text` agree with `draw_text`, or layout and painting will disagree.
3. Honour the clip stack in every draw call (and `draw_batch` if overridden).

## Crate layout

Three crates, in one workspace, each depending only on the one above:

```
renderer          the trait, geometry, paint types.        no heavy deps
 ├─ renderer-cpu   software backends                        depends on renderer
 └─ renderer-gpu   GPU backend                              depends on renderer
```

| Crate | Contents | Dependencies |
|---|---|---|
| `renderer` | `Renderer`, `Offset/Size/Rect`, `Color`, `TextPaint`, `BoxPaint`, `DrawCmd`, `Recorder`, `Scene` | none |
| `renderer-cpu` | `PixmapRenderer` (RGBA buffer via `vello_cpu` + `parley` text shaping/layout with system fonts); interactive `winit` + `softbuffer` gallery example (`--png` for headless export) | `renderer`, `vello_cpu`, `parley` |
| `renderer-gpu` | `GpuRenderer` (`wgpu`): SDF shapes, `parley` + `swash` glyph atlas (paths too, via `zeno`), window surface or headless; `editor` example | `renderer`, `wgpu`, `parley`, `swash` |
| `lobo` | widgets, layout, state, retained tree; re-exports `renderer` | `renderer` only |

Why this split:

- `lobo` and the widgets depend on the trait alone, so users never compile `wgpu` or
  `vello_cpu` unless they pick that backend.
- The base crate contains no backend, which keeps the trait honest.
- Adding a backend never changes `renderer` or `lobo`.

### Why not an `engine` crate with three submodules

Cargo has no nested crates; "submodules" would be plain modules in one crate, and then
features are the only way to keep `wgpu` optional. That works, but it ties the trait's version
to every backend's dependencies. If an umbrella name is wanted, add a thin `engine` facade
that re-exports the three crates behind features instead of owning the code:

```toml
# engine/Cargo.toml
[features]
default = ["cpu"]
cpu = ["dep:renderer-cpu"]
gpu = ["dep:renderer-gpu"]
```

A `crates/` directory can group the members (`crates/renderer`, `crates/renderer-cpu`,
`crates/renderer-gpu`) without changing any of the above.

### Backend notes

**CPU pixmap (`vello_cpu`)**: `RenderContext::new(w, h)` records `fill_rect`, `stroke_rect`,
`fill_path`, `push_clip_rect`/`pop_clip`, `glyph_run`, then `render()` into a pixmap. Our
primitives map directly. `fill_circle` and rounded rects become paths; `draw_shadow` can use
`fill_blurred_rounded_rect`. Text needs a font stack (the crate's `text` feature) and gives real
glyph metrics for `measure_text`.

**GPU (`wgpu`)**: one triangle list per batch, drawn in order in a single draw call. Each vertex
carries its kind (rounded-rect fill or stroke, line capsule, solid polygon, glyph), shape
parameters and the current clip rect; the fragment shader turns the signed distance into coverage
and multiplies by the clip, so nested clips never split the draw. Like the CPU backend, the
canvas is a persistent texture: `draw_batch` scissors to the damage, erases it, and redraws only
that. Text is laid out with `parley` exactly as on the CPU, rasterized by `swash` into an `R8`
atlas, and drawn as pixel-aligned quads. Paths go through the same atlas: `zeno` (swash's
rasterizer) turns SVG path data into a coverage mask, cached by path, scale and stroke. `present`
copies the canvas to the window, then composites overlays (the perf HUD) from offscreen canvases
on the same device. Vello (GPU) is the alternative if large or animated vector paths are wanted
later.

Both pixel backends use the default widget-level methods unchanged. Colour is straight-alpha
sRGB at the trait boundary; convert to premultiplied inside the backend if it needs to.

## Migration status

1. **Done**: Moved geometry, paint types, and `Renderer` into `renderer`, with `lobo` re-exporting
   them (`pub use renderer::*`). `Border` no longer derives `Widget`, and `Rect::deflate` takes
   four floats (`left, top, right, bottom`).
2. **Done**: `lobo` points at `renderer` and runs retained rendering via `Node::present`.
3. **Done (CPU)**: Added `renderer-cpu` (`PixmapRenderer` with HiDPI scale support),
   `renderer-cpu/examples/gallery.rs` (interactive `winit` + `softbuffer` GUI window, or
   `--png [path]` for headless PNG output), and render/retained tests
   (`renderer-cpu/tests/{render,retained}.rs`).
4. **Done (GPU)**: `renderer-gpu` (`GpuRenderer`), lobo's `gpu` feature (window runner in
   `src/app/runner/gpu.rs`), tests in `renderer-gpu/tests/render.rs`, and the
   `renderer-gpu/examples/editor` game-editor example.

## Known gaps

- No text wrapping or multi-line text in the trait (`measure_text` is one line).
- No images or gradients. Paths take SVG path data only (no builder API); `renderer` parses it
  with `kurbo` for bounds.
- No transforms; layout supplies final positions.
- GPU: polygon edges are not anti-aliased; the debug damage flash (`F4`) is CPU-only; colour
  glyphs (emoji) are not drawn. Paths are rasterized on the CPU into the glyph atlas and cached,
  which suits icons; a path larger than the atlas is skipped, and paths that change every frame
  cost a re-rasterization each time.
- Indeterminate progress is a still frame; nothing animates.

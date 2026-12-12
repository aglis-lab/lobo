---
title: Rendering
description: The Renderer trait, the retained Scene and Frame, and the CPU and GPU backends.
---

Widgets never touch a graphics device. They draw through `&mut dyn Renderer`, and the result is
recorded, diffed and sent to a backend on another thread.

## The `Renderer` trait

Units are logical pixels (`1 px = 1 dp`), with the origin at the top left.

| Group | Methods |
| --- | --- |
| Basics | `size`, `measure_text`, `clear` |
| Shapes | `fill_rect` (with corner radius), `stroke_rect`, `draw_line`, `fill_circle`, `stroke_circle` |
| Paths | `fill_polygon`, `fill_path`, `stroke_path` (SVG path data) |
| Text and images | `draw_text`, `draw_image` with `ImageFit::{Contain, Cover, Fill, ScaleDown, None}` |
| Clipping | `push_clip`, `push_clip_rrect`, `pop_clip` |
| Layers | `push_opacity`, `pop_opacity` |

The `CustomPainter` canvas (`Recorder`) implements the same trait.

## Retained scene and frames

- Each node keeps the **display list** it recorded last time and re-records only when it is
  invalidated.
- The **`Scene`** collects the layers and, on every frame, works out which ones changed, were
  removed or moved, and computes the damaged rectangle.
- A **`Frame`** is an owned, `Send` value: size, scale, damage rectangle, the draw commands and a
  sequence number. It can be encoded to a compact binary form for posting to a Web Worker.

Draw commands: `Clear`, `FillRect`, `StrokeRect`, `Line`, `FillCircle`, `StrokeCircle`,
`Polygon`, `FillPath`, `StrokePath`, `Text`, `Image`, `PushClip`, `PushClipRRect`, `PopClip`,
`PushOpacity`, `PopOpacity`.

## Fonts and text

Text is shaped with [parley](https://github.com/linebender/parley). The UI thread measures text
with the same shaper the backends draw with, so layout matches the pixels exactly. Every
backend loads two bundled fonts: a Lucide icon subset (about 26 KB) and Lobo Sans, an
MIT-licensed fallback (about 14 KB), so text never renders blank where no system fonts exist.
Fonts added with `App::fonts` reach both threads.

## CPU backend (`lobo-renderer-cpu`)

Built on [vello_cpu](https://github.com/linebender/vello). It draws shapes, rounded clips,
opacity layers, cached images and glyph runs into a retained pixmap, redrawing only the damaged
region. On macOS the render thread presents directly through `IOSurface` and `CALayer`; on Linux
and Windows the pixels are handed to `softbuffer`. It uses several threads on native targets and
one on the web.

## GPU backend (`lobo-renderer-gpu`)

Built on [wgpu](https://wgpu.rs). Shapes are drawn as signed-distance-field quads (rounded
rectangles, circles, capsules), polygons get anti-aliased edges, rounded clips are applied in
the fragment shader, and text comes from a monochrome glyph atlas plus a color atlas for emoji.
It targets `downlevel_defaults` on native and `downlevel_webgl2_defaults` on the web (WebGPU,
with WebGL2 fallback).

## Choosing a backend

The CPU backend is the default: it works everywhere, starts instantly and handles typical app
UIs well. Pick the GPU backend for large windows, heavy animation or when you are already using
`wgpu`. Enabling both gives you the GPU with a CPU fallback.

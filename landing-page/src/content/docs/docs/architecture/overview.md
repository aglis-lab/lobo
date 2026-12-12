---
title: Architecture overview
description: The threads Lobo runs on, how a frame flows from a signal change to pixels, and how the crates divide the work.
---

Lobo is built around one rule: **never block the UI thread.** Input, state and layout happen on
the UI thread. Drawing happens on a render thread. Heavy work happens on a worker pool.

## Threads

```text
                ┌───────────────── UI thread ─────────────────┐
input, IME ───▶ │ signals → build → layout → record → Frame   │ ──▶ latest-wins mailbox
                └──────────────────────────────▲───────────────┘            │
                                               │ results                    ▼
                ┌──── worker pool ─────────────┴┐        ┌──── render thread ────┐
                │ worker::run / run_async       │        │ raster → present      │
                └───────────────────────────────┘        └───────────────────────┘
```

- **UI thread.** Runs the `Engine`: handles input, IME, resize and accessibility actions, polls
  UI tasks, rebuilds widgets whose signals changed, lays out what is dirty, records changed
  display lists into the retained `Scene`, and produces a `Frame` plus an accessibility update.
- **Render thread.** Owns the renderer (CPU or GPU) and the OS surface. It takes the newest
  `Frame` from a one-slot mailbox: if it is busy, a newer frame replaces the waiting one, so a
  slow raster never delays input or layout. On the web this is a Web Worker with an
  `OffscreenCanvas`.
- **Worker pool.** A multi-threaded Tokio runtime for `worker::run` and `worker::run_async`
  work, and the driver for timers and sockets awaited by UI tasks. Results are `Send` values
  handed back to the UI thread, which wakes up to apply them.

## From a signal change to pixels

1. **Rebuild.** `Signal::set` marks the nodes that read it as dirty. Only those rebuild.
   Rebuilt children are matched to existing nodes by type, position and key, so their state is
   kept.
2. **Layout.** Layout runs from the nearest relayout boundary down, not from the root.
3. **Record.** A node re-records its display list only if it changed (signal, size, style,
   focus, hover, press). Unchanged nodes replay their cached lists.
4. **Diff.** The `Scene` compares layers with the previous frame and computes the smallest
   damaged rectangle. Commands outside it are dropped.
5. **Present.** The `Frame` (size, scale, damage, commands) goes to the render thread, which
   draws only the damaged region and presents.

When nothing changes, no frames are produced and the app idles at 0% CPU. Animations request
frames only while they move.

## Crates

```text
lobo                 public crate: runners for desktop, web, Android, C ABI
 ├── lobo-core       widgets, signals, layout, focus, Engine (no window, no GPU)
 │    ├── lobo-renderer   Renderer trait, Scene, Frame, text shaping
 │    └── lobo-macros     ui!, derive(Widget), derive(Model)
 ├── lobo-renderer-cpu    vello_cpu   ──▶ lobo-renderer
 └── lobo-renderer-gpu    wgpu        ──▶ lobo-renderer
```

`lobo-core` never depends on a window library or a renderer backend. That boundary is what
lets the same widget code run headless in tests, in a desktop window, in a browser worker, or
inside a native mobile view.

## Embedding the engine

`Engine` is the host-facing API in `lobo-core`. A host feeds it input and a viewport, calls
`tick()`, and gets back a frame to render. The desktop runner, the web host and the mobile C ABI
are all thin hosts around it, and you can write your own (a game engine, a plugin host) the
same way.

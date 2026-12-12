# Retained rendering

Status: **implemented** across `lobo-renderer`, `lobo-core`, `lobo-renderer-cpu`, `lobo-renderer-gpu`,
and `lobo` (including off-UI-thread `RenderThread` and relayout boundaries).
See [renderer.md](renderer.md) for the `Renderer` trait and backend architecture.

## How a Frame Flows

1. **Dirty-only rebuilds**: `Signal` changes mark only reading `Node`s dirty; unchanged subtrees are skipped.
2. **Relayout boundaries**: Fixed-constraint widgets (`SizedBox`, `ListView`, `ListViewBuilder`,
   `GridView`, `AppBar`, `Scaffold`) stop layout invalidation from walking up to the root, running
   subtree-only relayout when descendants rebuild.
3. **Retained display lists**: `Node::walk_paint` re-records a node's `DisplayList` only when
   invalidated (dirty signal, rect/style/focus/hover/press change, or `Repaint::mark`). Unchanged
   nodes replay cached `WalkEvent`s (focus targets, pointer regions, IME targets, hover cursors,
   modal barriers, drop targets, and semantic accessibility nodes) without re-recording commands.
4. **Damage diffing & owned `Frame`**: `Scene::build_frame(size, scale)` diffs changed, removed,
   and unlinked layers to compute the minimal damaged `Rect`, prunes commands outside `damage`,
   and emits an owned, `Send` `Frame { size, scale, damage, cmds, seq }` (plus optional compact
   binary encoding via `Frame::encode_bytes` / `Frame::decode_bytes` for Web Worker transfer).
5. **Off-UI-thread raster & present**: `lobo` submits `Frame` into a bounded 1-slot latest-wins
   mailbox on `RenderThread`. The render thread calls `backend.draw_batch(frame.damage, &frame.cmds)`,
   presents, and reports `RenderTimings` back to the UI thread's `PerfOverlay` (splitting UI ms vs.
   Render ms).

## Supported `DrawCmd` Primitives

`Clear`, `FillRect`, `StrokeRect`, `Line`, `FillCircle`, `StrokeCircle`, `Polygon`, `FillPath`,
`StrokePath`, `Text`, `Image`, `PushClip`, `PushClipRRect`, `PopClip`, `PushOpacity`, `PopOpacity`.

---
name: lobo-project
description: >-
  Project map and working rules for the lobo repository: crate layout, how the
  declarative tree, signals, layout and rendering fit together, commands to
  build and test, code style, and where the design docs are. Use at the start of
  any task in this repo, before touching widgets, the tree, signals, layout, the
  renderer crates or docs.
metadata:
  author: project-maintainers
  category: Engineering
  version: "2.0.0"
---

# Lobo project guide

Lobo is a Rust, Flutter-style UI library: declarative widgets, signals for state, a retained
tree, Material 3 widgets, off-UI-thread rendering & background work, and cross-platform support
(Desktop, Web, iOS, Android). Read this first, then `keep-it-simple` before designing anything,
and `review` when asked to review a diff, doc or plan.

## Status (check it, it moves)

- `lobo-core` is strictly declarative (depends only on `lobo-renderer`, `lobo-anim`, `lobo-macros` —
  no windowing or pixel backend deps) and exposes the host-driven `Engine`.
- `lobo` (root crate) is the main public package: re-exports `lobo-core` plus the cross-platform
  runner (`winit` shell + dedicated `lobo-render` thread with GPU→CPU fallback, Web `<canvas>` +
  `OffscreenCanvas` worker + ARIA Shadow DOM, standalone Android `GameActivity`, and C ABI FFI in
  `include/lobo.h`, `mobile/ios/LoboView.swift`, `mobile/android/LoboView.kt`).
- `lobo-renderer` holds `Renderer`, geometry, paint/image types, `DrawCmd`, `Recorder`, `Scene`,
  binary `Frame` codec, bundled Lucide + `Lobo Sans` fonts, and shared `ParleyTextShaper`.
- `lobo-renderer-cpu` (`vello_cpu`) and `lobo-renderer-gpu` (`wgpu`) depend only on `lobo-renderer`.
- Confirm with `git log`, `git status` and the docs before assuming any of the above.

## Map

| Path | What |
| --- | --- |
| `src/` | Top-level `lobo` public crate: re-exports `lobo-core` + desktop `runner` (+ `secondary` windows), `RenderThread`, `present`, `clipboard`, `desktop_a11y`, `web` + `web_a11y`, `android`, `ffi` |
| `lobo-core/src/` | Pure headless core: `engine`, `executor`, `widget`, `basic`, `scroll`, `scroll_widgets`, `anchor_scroll/`, `virtual_list`, `image`, `widgets_extra`, `drag`, `window`, `dock/` (dockable panels, docs/docking.md), `navigator`, `overlay`, `media_query`, `accessibility`, `text_edit`, `clipboard`, `theme`, `tree`, `signal`, `layout`, `material/` |
| `examples/`, `tests/` | Runnable GUI & headless examples (`gallery`, `editor`, `variable_list`, `bench_*`) and full-stack integration tests |
| `lobo-macros/` | `ui!`, `#[derive(Widget)]`, `#[derive(Model)]` |
| `anim/` | `lobo-anim`: curves, tweens, springs, looping phases |
| `renderer/` | `lobo-renderer`: `Renderer`, `DrawCmd`, `Recorder`, `Scene`, `Frame` binary codec, `ParleyTextShaper` |
| `renderer-cpu/` | `lobo-renderer-cpu`: `PixmapRenderer` (`vello_cpu`) |
| `renderer-gpu/` | `lobo-renderer-gpu`: `GpuRenderer` (`wgpu`, SDF shapes, color emoji + mono glyph atlas, image quads) |
| `include/`, `mobile/` | C header `lobo.h`, iOS `LoboView.swift`, Android `LoboView.kt` |
| `docs/` | `guide.md`, `renderer.md`, `retained-rendering.md`, `material-widgets.md`, `web.md`, `tickets.md`, `production-readiness.md` |

## Commands

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p lobo --all-features --all-targets -- -D warnings
cargo test --workspace
cargo test -p lobo --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

## Style

- `rustfmt.toml` rules: 2-space indent, `max_width = 100`, `use_small_heuristics = "Max"`.
- Edition 2024. `pub(crate)` by default; widen only for a real consumer.
- **File size (Rust).** Each `.rs` file stays under 1,000 lines (`wc -l`, blank lines + comments included); inline `#[cfg(test)] mod tests` stays under 500 lines; test files stay under 1,000 lines.

## Rules for AI work here

- Keep `lobo-core` strictly declarative: no backend names, windowing, or pixel buffers in it.
- Never publish or commit unless asked. Never put personal data or emails in files.
- Licence is MIT (`LICENSE`); all manifests say `license = "MIT"`.
- Update relevant `docs/` in the same change when architecture or status changes.

# Bug: Unbounded-in-Practice Image Cache Memory Spike on Live / Resizing `ImageData`

Reported while running Aurora Editor on Lobo (`lobo-renderer-cpu`, macOS Apple M4).
Rapidly resizing the window (or streaming updated viewport frames) causes RSS to climb from
**~190 MB (idle)** to **~490 MB** before dropping back after idle trim or cache eviction.

Last updated: 2026-12-17

## Root causes in Lobo

### 1. Count-based 128-image cache retains dead streaming/viewport frames (~150–300 MB)

- **Files:**
  - `renderer-cpu/src/pixmap.rs` (`MAX_CACHED_IMAGES = 128`, `cached_image_pixmap`, lines 20 & 853–898)
  - `renderer-gpu/src/gpu.rs` (`MAX_CACHED_IMAGES = 128`, `ensure_image_cached`, lines 15 & 286–336)
  - `renderer/src/paint.rs` (`ImageData::new`, `NEXT_IMAGE_ID`)
- **What happens:**
  - Each live viewport frame creates a new `ImageData` with a fresh monotonic `id` (`ImageData::new`).
  - `PixmapRenderer::images` (and `GpuRenderer::images`) inserts every `image.id` as a full premultiplied `Arc<Pixmap>` (or `wgpu::Texture`) and only clears the map once `cache.len() >= 128`.
  - At `960×600` RGBA8 (~2.3 MB/frame) to `1280×720` RGBA8 (~3.7 MB/frame), **128 cached frames hold 295–470 MB** of dead frames before a single eviction occurs.
  - Neither `PixmapRenderer::resize_with_scale` (`renderer-cpu/src/pixmap.rs:116`) nor `CpuState::trim_idle` (`src/render_thread.rs:749`) clears or trims `self.images`.

### 2. Retina backing canvas + double-buffered `IOSurface` churn on resize (~40–60 MB transient)

- **Files:**
  - `renderer-cpu/src/pixmap.rs` (`resize_with_scale`, lines 116–137; `release_canvas`, lines 349–361)
  - `src/present.rs` (`MacPresenter`, `IoSurface::new_bgra`)
  - `src/render_thread.rs` (`CpuState::trim_idle`, lines 749–763)
- **What happens:**
  - At 2× HiDPI (`1360×840` logical = `2720×1680` physical), a single RGBA8/BGRA8 buffer is **~18 MB**.
  - During rapid resize, `PixmapRenderer::canvas` (~18 MB) + `vello_cpu::RenderContext` internal buffers + `MacPresenter` front/back `IOSurface`s (~36 MB) are active simultaneously.
  - This portion **is** reclaimed cleanly once idle via `trim_idle()` (`madvise(MADV_FREE_REUSABLE)` + dropping the spare `IOSurface`), which explains why idle memory settles back near ~190 MB once the cache clears.

## Status: fixed (2026-12-17)

| Fix | Done as |
| :--- | :--- |
| 1. Mutable-slot `ImageData` | `ImageData` has a `generation`; `image.next_frame(w, h, rgba)` keeps the `id` and bumps it, so backends replace the cached copy in place. Aurora Editor's viewport (`editor/src/engine_host.rs`) now sends `next_frame`s: **1 cached frame per viewport** instead of up to 128. |
| 2. Byte-budgeted LRU | `lobo_renderer::ImageCache<T>` is shared by `renderer-cpu` and `renderer-gpu`: a 64 MB budget (`IMAGE_CACHE_BUDGET_BYTES`), least-recently-used eviction, and it always keeps the newest image. `CpuState::trim_idle` drops it (`PixmapRenderer::release_images`). |
| 3. Zero-copy `DrawCmd::External` | Done: see [game-editor-gaps.md](game-editor-gaps.md) #1. |

Tested by `renderer/src/paint.rs` (200 streamed frames hold 1 entry, LRU eviction) and the frame
codec round trip. The RSS acceptance numbers below have not been re-measured yet.

## Repro

1. Render a live `ImageData` updated via `ImageData::new` into a `CustomPaint` or `Image` widget (e.g., Aurora Editor's `Scene` viewport at ~`816×552`–`1280×720`).
2. Drag-resize the window continuously for 2–3 seconds (generating 40–120 unique `ImageData` frames).
3. Observe Activity Monitor / `phys_footprint`: climbs ~+300 MB (190 MB → 490 MB).

## Proposed fixes

| Fix | Scope | Impact |
| :--- | :--- | :--- |
| **1. Support uncached / mutable-slot `ImageData`** | `renderer/src/paint.rs`, `renderer-cpu/src/pixmap.rs`, `renderer-gpu/src/gpu.rs` | Add an opt-in streaming/ephemeral mode (e.g. `id == 0` bypasses cache, or a stable slot `id` + `generation` that replaces the previous `Pixmap`/`wgpu::Texture` in place). Live viewports hold **1 frame (~2–4 MB)** instead of 128 (~300–470 MB). |
| **2. Byte-budgeted LRU for `images` cache** | `renderer-cpu/src/pixmap.rs`, `renderer-gpu/src/gpu.rs` | Replace the flat `128`-entry cliff with a byte cap (e.g. 32–64 MB) and evict least-recently-used entries. Also drop unused image entries during `trim_idle()`. |
| **3. Zero-copy `DrawCmd::External`** | `renderer/`, `renderer-gpu/`, `src/render_thread.rs` | Long-term fix tracked in [game-editor-gaps.md](game-editor-gaps.md): composite engine `wgpu::Texture`s directly with zero CPU `ImageData` allocations. |

## Acceptance criteria

- Rapidly resizing Aurora Editor or orbiting the viewport for 10+ seconds keeps Lobo's `images` cache under **16 MB** (1 frame per active viewport, not 128).
- Peak memory during rapid resize stays within **+40–60 MB** of idle instead of **+300 MB**.

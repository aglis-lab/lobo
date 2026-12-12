# Production readiness

**Verdict: not ready for production yet.** Lobo is a working alpha. The core (signals, retained
tree, layout, recording, `Send` display lists, CPU and GPU backends) is solid and tested on macOS.
But shipping real apps is blocked by the two architecture requirements below, plus text/touch
input, navigation/overlays, accessibility, web and mobile support, and CI/release setup. Use it
for demos, internal tools, and experiments; don't ship end-user apps on it yet.

**Target**: one codebase for desktop (macOS, Linux, Windows), web (`wasm32`), and mobile (iOS,
Android; standalone and embedded in a native app). Two architecture requirements hold on every
platform:

- **Work off the UI thread.** Heavy CPU/IO work runs on background threads; only `Send` results
  come back, applied to `Signal`s on the UI thread. Signals stay thread-local.
- **Rendering off the UI thread.** Raster and present run on a dedicated render thread, so a slow
  frame never blocks input, build, or layout.

The verdict flips when every blocker below is fixed.

Assessed 2026-12-12 at `cf0bd32` (`feat: add gpu renderer`).

## What was checked

| Check | Result |
|---|---|
| `cargo test --workspace` | 93 passed, 0 failed, 9 ignored across 23 suites (all 9 ignored are `ignore` doctests, including a stale `use widgets::` in `src/context.rs:6`). `cargo test -p lobo --no-default-features --features gpu` also passes. |
| `cargo clippy --workspace --all-targets` | 0 errors, 14 unique warnings: 9 `collapsible_if` in `lobo-macros`, 2 `type_complexity` (`src/provider.rs:30`, `src/widget.rs:109`), 1 `needless_return` (`examples/basic.rs:54`), and 2 manifest `unused_dependencies` (`rand` used by examples; `softbuffer` used on non-macOS `src/app/runner/cpu.rs:12`). |
| `cargo fmt --check` | Fails on 10 files (`renderer-cpu/examples/bench_{build,paint}.rs`, `renderer-cpu/src/font.rs`, `renderer-cpu/tests/render.rs`, `src/material/{actions,selection,text_field}.rs`, `src/{perf,present,taffy_layout}.rs`). |
| `cargo doc --workspace --no-deps` | Builds with 1 bare-URL warning (`src/material/mod.rs:2`). |
| File size rule (< 1,000 lines; inline tests < 500) | `src/material/selection.rs` is 1,143 lines (over limit). All inline `#[cfg(test)]` blocks are under 500 lines. |
| CI | None (no `.github/`). |
| Releases | No git tags; all crates at `0.1.0`. |

## What is ready

- **State and tree**: `Signal`, `Observer`, keyed reconcile, rebuild only dirty nodes
  (`tests/reconcile.rs`, `tests/retained.rs`), `Provider` scoping, and `Latest`/`Ticket`/`Slot`
  task helpers (currently wired only in the legacy stdin runner `lobo::run` and unit tests).
- **Retained rendering**: `Recorder` → `Scene` → `draw_batch` with damage; `DrawCmd` is already
  `Send` value data (`Arc<str>`, `Arc<[Offset]>`), which is what a render thread needs; pixel-exact
  partial-vs-full redraw tests in `renderer-cpu/tests/retained.rs`.
- **Two desktop backends**: `vello_cpu` (default `cpu` feature) and `wgpu` (`gpu` feature,
  targeting `Limits::downlevel_defaults()`).
- **Desktop pointer & keyboard input**: keyboard focus (Tab order), mouse click, hover, wheel
  scroll, `GestureDetector`.
- **Animation**: `AnimatedValue`, `AnimatedSpring`, `Tween`, `Curve`, `LoopingPhase`
  (indeterminate progress indicators and `Spinner` animate).
- **Layout**: Flutter-style flex, `Stack`/`Positioned`, `Wrap`, eager `ListView`, and taffy-backed
  `Grid` / `TaffyBox`.
- **Material catalog**: 28 of 28 entries exist; indeterminate progress now animates and
  `TextField` has `helper_text` and Cmd/Ctrl+A select-all (the `14 done / 14 partial` tally in
  [material-widgets.md](material-widgets.md) is stale).

## Blockers

### Architecture (all platforms)

Everything else builds on these three, so they come first.

1. **No async runtime in `run_app`, and no work off the UI thread.**
   `src/app/runner.rs:38-50` runs `winit::EventLoop` with no Tokio runtime or `LocalSet` (and
   doesn't wire `lobo::exit()` from `src/context.rs:331`). Calling `.run_async()`, `spawn`,
   `Slot::restart`, or `.run_latest()` from any windowed app panics in `tokio::task::spawn_local`
   (`src/task.rs:108`). And every task runs on the UI thread today. Needed:
   - A UI-thread executor driven by the event loop (native: Tokio current-thread runtime +
     `LocalSet`, woken by the existing redraw waker; web: `wasm-bindgen-futures`).
   - One function that runs work off the UI thread on every platform (native: a Tokio
     multi-thread runtime; web: a Web Worker pool). Its result is `Send`, is applied to `Signal`s
     back on the UI thread, and is cancelled with the owner's `TaskGroup` when its `Provider`
     unmounts.
2. **Rendering blocks the UI thread.**
   `src/app/runner.rs:270-286` runs `update → layout → paint → Scene::present → draw_batch →
   present` synchronously on the main thread. Moving raster and present to a render thread needs:
   - **Text measurement on the UI thread.** Layout measures text through `&mut dyn Renderer`
     (`src/tree.rs:421-426`), so the UI thread can't lay out frame `N+1` while the backend draws
     frame `N`. Both backends shape with `parley` (`renderer-cpu/src/font.rs`,
     `renderer-gpu/src/text.rs`); the UI thread needs its own shaper with the same font set
     (registered fonts go to both), so measured and drawn text match.
   - **Owned frame data.** `Scene::present` (`renderer/src/scene.rs:84`) calls `draw_batch`
     directly (`:178`). Split it so the UI thread produces owned `Send` frame data (size, scale,
     damage, commands) and sends it over a bounded (1–2 frame, latest-wins) channel for
     backpressure.
   - **The render thread owns the backend and surface.** Resize, scale change, and surface
     teardown (`suspended` on mobile) reach it as messages, so a surface is never used after the
     OS destroys it. The perf HUD (`src/perf.rs`) splits into UI vs. render timings.
   - **Per-platform presentation.** `winit` keeps the event loop on the main thread (required on
     macOS/iOS), so the UI thread is the main thread and the render thread is a second one.
     `wgpu` can present from it; check `MacPresenter` (`src/present.rs`, `CALayer` contents) and
     `softbuffer` off the main thread. On web the render thread is a Web Worker drawing to an
     `OffscreenCanvas` (see blocker 13).
3. **Host-driven / embeddable engine seam.**
   `src/app/runner.rs:38-50` owns `winit::EventLoop` end-to-end. Separating a host-driven engine
   (mount tree, feed input/resize/insets, tick, produce frame data for the render thread) from
   `winit` is required for embedding inside existing mobile apps, cleaner web integration, and
   restoring the documented crate boundary (`lobo` currently depends on `renderer-cpu`,
   `renderer-gpu`, `winit`, `softbuffer`, `raw-window-handle`, and `objc2` directly in
   `Cargo.toml:28-32,39`).

### Core features (all platforms)

4. **Text input is minimal.**
   `TextField` supports `helper_text` and Cmd/Ctrl+A select-all, but has no cursor movement, range
   selection, clipboard, multi-line, or IME (`src/app/runner.rs` handles no `WindowEvent::Ime` and
   never calls `set_ime_allowed`). Non-Latin input cannot be typed. Web and mobile also need a
   soft-keyboard bridge (blockers 14, 17).
5. **No accessibility.**
   No screen reader support on any platform: `accesskit` on desktop, semantic shadow DOM on web,
   `UIAccessibility` on iOS, `AccessibilityNodeProvider` on Android.
6. **No routes or overlays.**
   No `Navigator`, `showDialog`, or `showModalBottomSheet`. Dialogs and sheets appear while a field
   is set, modals don't trap focus, and scrims don't block pointer clicks behind them.
7. **Panics on setup failures & missing GPU→CPU fallback.**
   Window, `softbuffer`, `MacPresenter`, `wgpu` device, and Tokio runtime creation use
   `.expect(...)` (`src/app/runner.rs:144`, `src/app/runner/cpu.rs:45,57,59`,
   `src/app/runner/gpu.rs:23`, `src/context.rs:413`). `run_app` (`src/app.rs:193,232`) already
   returns `Result`, while stdin `lobo::run` (`src/context.rs:409`) returns `()`. Setup errors
   should propagate cleanly; falling back from GPU to CPU also requires compiling both `cpu` and
   `gpu` surfaces in `src/app/runner.rs:28-36` (currently `mod cpu` is compiled out whenever
   `feature = "gpu"` is enabled) and returning an error when `cpu` is disabled.
8. **Desktop window/platform gaps & `renderer-gpu` limits.**
   Window size is hardcoded to 1280×720 (`src/app/runner.rs:143`), title updates aren't applied
   after `resumed`, there are no cursor icons (`window.set_cursor`), no `ThemeMode::System` /
   `WindowEvent::ThemeChanged`, and no close-confirmation hook. Both backends already have
   `register_font` (`renderer-cpu/src/pixmap.rs:52`, `renderer-gpu/src/gpu.rs:186`); `App` /
   `run_app` just don't pass app fonts through to them. `renderer-gpu` also lacks color emoji
   glyphs, skips SVG paths larger than the glyph atlas, and draws un-antialiased polygons (see
   [renderer.md](renderer.md)).
9. **Can't publish to crates.io as is.**
   Internal deps are `path`-only (no `version`), manifests lack `description` / `repository`,
   generic names (`anim`, `renderer`, `renderer-cpu`, `renderer-gpu`) should be `lobo-*` prefixed,
   and `renderer-{cpu,gpu}` have cyclic `dev-dependencies` back to `lobo` to resolve before
   publishing.
10. **No CI.**
    Tests, clippy, and fmt run only on one machine (macOS). Linux, Windows, web, and mobile are
    untested; `src/present.rs` is macOS-only and `src/app/runner/cpu.rs`'s
    `not(target_os = "macos")` code is never type-checked on macOS.
11. **Stale and inaccurate docs.**
    - `docs/material-widgets.md`: still claims no backend, no pointer input, and no animation,
      talks about the terminal, and has a stale done/partial tally.
    - `docs/retained-rendering.md`: still says `renderer-gpu` is empty/next (`:4,275-276`), cites
      deleted `src/term.rs` (`:280`), and says `lobo` never names backends (`:18-41`).
    - `docs/renderer.md`: still says `renderer` has no deps (uses `kurbo`, `:77`), `lobo` depends
      on `renderer` only (`:80`), and nothing animates (`:154`).
    - `README.md`: claims a multithreaded `wgpu` UI runtime (`:6-10`) that doesn't exist yet
      (blockers 1–2), and has no install or usage example.
    - `.claude/skills/lobo-project/SKILL.md`: still cites a 5×7 glyph renderer (`:27`), deleted
      `src/term.rs` (`:45`), and "no backend exists" (`:96`).

### Web (`wasm32-unknown-unknown`)

12. **Native-only async, threads, and clock.**
    - `Cargo.toml:25` enables `tokio = { features = ["full"] }` (does not compile on `wasm32`),
      `src/task.rs:108` hardcodes `tokio::task::spawn_local`, and `src/context.rs:410-445` spawns
      an OS thread reading `stdin`. Gate native Tokio behind target cfgs.
    - Background work and the render worker need wasm threads (`atomics`, shared memory), which
      browsers only allow on pages served with COOP/COEP headers. **Open decision**: require
      those headers, or support pages without them by posting serialized frames to a worker that
      runs its own wasm instance (or by rendering on the main thread there).
    - `std::time::Instant::now()` panics at runtime on `wasm32-unknown-unknown` (`anim/src/lib.rs`,
      `renderer/src/scene.rs`, `src/tree.rs`, `src/perf.rs`, `src/app/runner.rs`,
      `src/app/runner/cpu.rs`). Replace with `web-time`.
13. **Blocking GPU init, render worker, and web event loop.**
    - `renderer-gpu/src/gpu.rs:49,66,414` block on `pollster::block_on` for `request_adapter` /
      `request_device`, which are JS Promises in the browser; initialize asynchronously inside the
      render worker and enable `wgpu`'s `webgpu`/`webgl` features (plus
      `downlevel_webgl2_defaults()` for WebGL2).
    - The `<canvas>` must be transferred to the render worker as an `OffscreenCanvas`.
    - `renderer-cpu/Cargo.toml:10` enables `vello_cpu`'s `multithreading` feature
      unconditionally; gate it per target (it needs the same shared memory as above).
    - `src/app/runner.rs:39-47` needs web `winit` setup (`spawn_app`, canvas mount, CSS container
      `ResizeObserver` + `devicePixelRatio`).
14. **Browser fonts, input, and bundle size.**
    - `renderer-cpu/src/font.rs:48` and `renderer-gpu/src/text.rs:100` rely on OS font discovery
      and bundle only `ICON_FONT`, so text renders blank in browsers until a default text font is
      bundled or passed through `App` to the existing `register_font` (blocker 8).
    - Canvas apps need a hidden `<input>` DOM bridge for IME, mobile soft keyboards, and async
      Clipboard API access, plus `wasm-opt` / feature isolation to control `.wasm` binary size.

### Mobile (iOS & Android — standalone and embedded)

15. **Mobile lifecycle (`suspended` / `resumed`) and entry points.**
    - `src/app/runner.rs:138-149` ignores repeat `resumed` events and never implements `suspended`.
      On Android, backgrounding destroys `ANativeWindow`; the render thread must drop its
      `Surface` on `suspended` and recreate it on `resumed` (blocker 2) while `Node`/`Signal` state
      stays intact and animation ticks pause.
    - Standalone Android requires `winit`'s `android-game-activity` / `android-native-activity`
      feature and `android_main(AndroidApp)`. Embedding inside an existing native iOS/Android app
      (`UIView`/`MTKView`, `SurfaceView`/`TextureView`) requires the host-driven engine seam
      (blocker 3) plus a C / UniFFI / Swift / JNI bridge.
16. **Mobile backend, touch input, and scrolling.**
    - Mobile targets `renderer-gpu` (`wgpu` over Metal / Vulkan / GLES); the CPU path presents
      through `softbuffer` (`src/app/runner/cpu.rs:11-64`) or AppKit-only `src/present.rs:164`.
    - `src/app/runner.rs` handles mouse events only (no `WindowEvent::Touch`);
      `src/pointer.rs:23-39` is single-pointer mouse-only (no touch IDs, cancel, multi-touch, or
      tap-vs-scroll disambiguation); `ListView` (`src/basic.rs:629`) only scrolls on mouse wheel,
      focus, or `scroll_offset` — finger drag, momentum fling, and overscroll don't exist yet.
17. **Safe areas, soft keyboard, system navigation, and packaging.**
    - `Scaffold` (`src/material/navigation.rs:709-758`) draws edge-to-edge from `(0, 0)`, placing
      bars behind notches, status bars, and home indicators (needs `SafeArea` / `MediaQuery`).
    - Needs OS soft-keyboard activation, keyboard type hints, keyboard-height insets, Android back
      gesture integration with `Navigator`, mobile font fallbacks (currently `"DejaVu Sans"` in
      `font.rs:26` / `text.rs:31`), and iOS/Android cross-compile packaging (`.xcframework`,
      `cdylib` / `cargo-ndk`).

## Should fix (quality)

- Run `cargo fmt`, fix the 12 clippy code warnings and 1 rustdoc bare-URL warning, move `rand` to
  `[dev-dependencies]`, move `softbuffer` to
  `[target.'cfg(not(any(target_os = "macos", target_os = "ios", target_os = "android")))'.dependencies]`
  (it has a web canvas backend, so keep it for `wasm32`), and move `raw-window-handle` under
  macOS-only.
- Split `src/material/selection.rs` (1,143 lines; chips, menu, pickers are natural seams).
- Un-ignore and fix the 9 doctests so `cargo test` catches doc-example rot.
- Generic widgets use indices (`Radio`, `SegmentedButton`, navigation), because
  `#[derive(Widget)]` doesn't support generics. Fine for now; a known API wart.
- Full-tree layout on every relayout and eager `ListView` (`src/basic.rs:547-614`): add a real
  large-list benchmark (`examples/stress.rs` only renders up to 10 rows to test async concurrency),
  then add relayout boundaries and virtualized scrolling.
- Audit contrast and semantic token roles of the shadcn/ui Neutral/Zinc theme
  (`src/theme.rs:143-213`).
- No public API docs site (`cargo doc` builds, but there is no published guide).

## Ready-made widgets to add

Ordered by how often a real app needs them.

### Tier 1: needed by most apps

| Widget | Why | Built from |
|---|---|---|
| `Image` | No way to show a bitmap today. | New `Renderer` primitive (`draw_image` + texture/handle cache) in both backends; decode off the UI thread (blocker 1). |
| `SafeArea` / `MediaQuery` | Essential on mobile (notches, status bar, keyboard insets) and responsive layouts. | Host viewport + insets context. |
| `Scrollbar` / `SingleChildScrollView` | `ListView` scrolls but shows no bar; long forms need a plain scroll view. | `ListView` scroll state, pointer drag, `fill_rect`. |
| `Tooltip` | Hover / long-press hints for icon buttons and non-focusable widgets. | `register_pointer` (not `is_hovered` alone, which is focusable-only), overlay path, hover timer. |
| `DropdownMenu` / `PopupMenuButton` | Most-asked missing part of the Menu entry. | `MenuAnchor` + `MenuItemButton` + outside-tap dismiss. |
| `Opacity`, `ClipRRect` | Fades and rounded images; needed by animations. | New `Renderer` primitives (`push_clip_rrect`, layer/opacity) in both backends. |
| `Form` + validation, `error_text` on `TextField` | Every sign-in or settings screen (`helper_text` already exists). | `TextField`, `Signal`. |
| `CheckboxListTile`, `SwitchListTile`, `RadioListTile` | Settings screens; today you compose them by hand. | `ListTile` + the control. |

### Tier 2: common

| Widget | Built from |
|---|---|
| `GridView` (lazy grid of cards) | Virtualized viewport + `Grid` / `Wrap` |
| `ExpansionTile` / `ExpansionPanelList` | `ListTile` + `AnimatedValue` for height |
| `SearchBar` / `SearchAnchor` | `TextField` + `MenuAnchor` |
| `RangeSlider`, slider value label | `Slider` |
| `DataTable` | `Grid` + `Text` + sort callbacks |
| `Stepper` | `Column`, `Divider`, buttons |
| `RefreshIndicator` | Touch/drag scroll physics + `CircularProgressIndicator` |
| `AnimatedContainer`, `AnimatedOpacity`, `AnimatedSwitcher` | `AnimatedValue` + `Container` / `Opacity` |
| `Avatar` (`CircleAvatar`) | `ClipRRect` / circle clip + `Text` or `Image` |

### Tier 3: completes the Material catalog

`showDatePicker` / `showTimePicker` dialogs (needs routes first), `DateRangePicker`,
`MenuBar` / `SubmenuButton`, `SliverAppBar` (medium / large app bars), scrollable and secondary
`TabBar`, `NavigationRail` extended mode, tristate `Checkbox`, `Carousel`, `Banner`,
`Dismissible` (swipe to delete), `Draggable` / `DragTarget`, `Hero`.

### Not widgets, but they unlock several of the above

- **UI-thread executor + off-thread work** (native Tokio, web Web Workers) **+ `web-time`**:
  unlocks async in `run_app`, off-thread compute and image decode, hover/snackbar timers, and web.
- **Render thread + host-driven engine** (UI-side text shaping, owned frame data): unlocks
  non-blocking frames, embedded mobile, web, and clean crate boundaries.
- **Touch / multi-pointer gestures & scroll physics**: unlocks mobile scrolling,
  `RefreshIndicator`, `Dismissible`, `Draggable`.
- **`Navigator` / overlay API**: unlocks dialogs, `show*` pickers, tooltips, dropdowns, and
  Android back navigation.
- **Text editing core** (cursor, range selection, clipboard, IME, soft-keyboard bridge): unlocks
  `TextField`, `SearchBar`, `Form`.
- **New `Renderer` primitives** (`draw_image`, `push_clip_rrect`, layer/opacity): unlock `Image`,
  `Avatar`, `Carousel`, `ClipRRect`, `Opacity`.
- **Virtualized viewport (`ListView.builder` / slivers)**: unlocks large lists and lazy `GridView`.

## Suggested order

1. **Hygiene & CI**: run `cargo fmt`, fix clippy + manifest target cfgs (`rand`, `softbuffer`,
   `raw-window-handle`), split `selection.rs`, update stale docs, add CI (`fmt`, `clippy`, `test`
   on macOS + Linux + Windows). Add `cargo check` for `wasm32-unknown-unknown`,
   `aarch64-apple-ios`, and `aarch64-linux-android` as soon as each compiles, so the architecture
   work in steps 2–3 can't regress them.
2. **Runtime & concurrency**: UI-thread executor and `lobo::exit()` in `run_app`, off-thread work
   (native thread pool first, with the web worker pool in the design), `web-time`, setup errors
   instead of `.expect`, GPU→CPU fallback. Settle the COOP/COEP decision (blocker 12) here.
3. **Render thread & engine seam**: UI-side text shaping, owned frame data, render thread with a
   bounded latest-wins channel and surface lifecycle messages, host-driven engine decoupled from
   `winit`.
4. **Input & layout**: text editing core + IME + clipboard, touch/drag scroll physics,
   `SafeArea` / `MediaQuery`, then `Form` and `TextField::error_text`.
5. **Navigation & overlays**: `Navigator` / overlay API (with modal focus trapping + scrim click
   blocking + Android back), then `Tooltip`, `DropdownMenu`, `show*` dialogs.
6. **Rendering primitives & core widgets**: `draw_image` + `Image`, `push_clip_rrect` / layer
   opacity (`ClipRRect`, `Opacity`), virtualized scrolling (`ListView.builder`, `GridView`),
   `Scrollbar`, and passing app fonts from `App` to `register_font`.
7. **Web & mobile targets**: web (async `wgpu` init in the render worker, `OffscreenCanvas`,
   bundled default font, DOM input bridge); mobile (`suspended`/`resumed` surface lifecycle,
   standalone `android_main`, embedded host FFI bridge, packaging).
8. **Accessibility**: desktop (`accesskit`), web (shadow DOM), and mobile
   (`UIAccessibility` / `AccessibilityNodeProvider`).
9. **Release**: finalize crate boundaries, rename internal crates to `lobo-*`, resolve dev-dep
   cycles, add manifest metadata, tag `0.1.0`, publish.

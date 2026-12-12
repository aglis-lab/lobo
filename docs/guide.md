# Lobo Guide

A practical guide to building apps with Lobo across desktop, web, and mobile.

## Architecture

Lobo keeps a strict separation between the headless declarative core (`lobo-core`) and platform shells/backends (`lobo`, `lobo-renderer-cpu`, `lobo-renderer-gpu`). End-user apps depend directly on `lobo` (which re-exports all of `lobo-core`):

```text
lobo (public crate: re-exports lobo-core + winit / RenderThread / Web / Android / C ABI FFI)
  ├── lobo-core (Engine, widgets, signals, layout, focus, navigation, accessibility)
  │     ├── lobo-renderer (Renderer trait, Scene, Frame, ParleyTextShaper)
  │     └── lobo-macros (ui!, #[derive(Widget)], #[derive(Model)])
  ├── lobo-renderer-cpu (vello_cpu)   ──▶ lobo-renderer
  └── lobo-renderer-gpu (wgpu)        ──▶ lobo-renderer
```

- **UI Thread**: Runs `Engine` — processes input/IME/resize/accessibility actions, polls UI-thread async tasks (`UiExecutor`), rebuilds dirty `Signal` readers, lays out dirty relayout boundaries using `ParleyMeasurer`, records changed display lists into `Scene`, emits an owned `Send` `Frame` and incremental `AccessibilityUpdate`.
- **Render Thread**: Owns the concrete `GpuRenderer` / `PixmapRenderer` and OS surface (`IOSurface`/`CALayer`, `wgpu::Surface`, `softbuffer`, or Web Worker `OffscreenCanvas`). Receives `Frame`s over a bounded latest-wins mailbox so a slow raster pass never blocks UI input or layout.
- **Worker Pool**: Tokio's multi-thread runtime. It drives timers and sockets awaited by UI-thread tasks (so plain async I/O needs no worker), and runs heavy CPU or blocking work via `lobo::worker::run(|| ...)` or `lobo::worker::run_async(fut)`, delivering `Send` results back to UI-thread `Signal`s and waking the event loop automatically.

## Reactive State & Concurrency

- `Signal<T>` is thread-local and cheap to clone. Reading with `.get()` inside `build`/`layout`/`paint` subscribes the current `Node`; `.peek()` reads without subscribing; `.set(v)` notifies subscribers only when `v` changed.
- `Provider` scopes shared state to a subtree and owns a `TaskGroup`: any task spawned inside that subtree (including `worker::run` work, `Slot::restart`, and `RunLatest`) is cancelled automatically when the `Provider` unmounts.

## Navigation, Overlays & Forms

- `App` automatically installs `Theme`, `Overlay`, and `ScaffoldMessenger`.
- Use `Navigator` + `NavigatorController` (`push`, `push_named`, `push_replacement`, `pop`, `pop_until`) for multi-screen routing with built-in Android/system `Back` dispatch and `Hero` shared-element transitions.
- Use `show_dialog`, `show_modal_bottom_sheet`, `show_date_picker`, and `show_time_picker` for modal workflows with click-blocking `ModalBarrier` scrims, modal Tab focus trapping, and Escape/Back/outside-tap dismissal.
- Use `Form` + `FormController` with `TextField { validator: ..., error_text: ... }` for validated forms.
- Use `ListViewBuilder` and `GridView` for index-anchored virtualized 10k–100k+ lists and grids (both fixed `item_extent` and dynamic variable-height rows when `item_extent` is omitted), with `ScrollController` (`jump_to_index`, `animate_to_index`, `animate_to`, `ScrollAlignment`) rendering only the visible window around the target without intermediate items.

## Docking & Building Custom Widgets

- `lobo::dock` gives IDE-style dockable panels: register panels in a `PanelRegistry`, describe the arrangement as a `DockLayout`, and show it with `DockArea { controller: DockController::new(..), area: "main" }`. Users drag tabs to dock, split, float and maximize them; the layout is plain data saved as JSON. See [docking.md](docking.md) and `examples/dock_demo.rs`.
- The pieces docking is built from are public, for your own widgets:
  - `lobo::drag::{start, update, finish, cancel, current, is_active, set_cursor}` run a drag with any payload (`Rc<dyn Any>`) and a ghost; `DragTarget { can_accept, on_enter, on_move, on_leave, on_drop }` receives it (`DragData::get::<T>()`, `position()`); `Draggable` is the ready-made source.
  - `PointerListener { on_event, cursor }` gets every pointer event of every button over its child (a handled primary press captures the pointer); a primitive widget can listen over any sub-rect with `PaintCx::listen_pointer(slot, rect, cursor, handler)`.
  - `NodeCx::relayout()` gives a `Relayout` handle that re-runs a node's layout without rebuilding it (e.g. while a splitter or resize handle is dragged).
  - `Widget::with_global_key(key)` keeps a widget's node, state and focus when a rebuild moves it to another parent.
  - `SecondaryWindow { id, title, rect, child, on_change, on_close }` opens another OS window on desktop while it is mounted (`multi_window_supported()` tells whether the host can).

## Running on Every Platform

### Desktop (macOS, Linux, Windows)

```bash
# Default CPU backend (vello_cpu)
cargo run --example gallery
cargo run --release --example variable_list

# GPU backend (wgpu) with automatic fallback when both features are enabled
cargo run --no-default-features --features gpu --example editor
```

Press `F3` in debug builds to toggle the live performance HUD (splitting UI vs. Render thread timings) and `F4` to highlight partial-redraw damage rectangles.

### Web (`wasm32-unknown-unknown`)

Use `lobo::run_web` or `lobo::run_web_with_options` (with optional `render_worker_url` for `OffscreenCanvas` worker rendering; no COOP/COEP headers required):

```bash
./scripts/build_web.sh lobo
```

See [docs/web.md](web.md) for deployment details.

### Mobile (iOS & Android)

- **Embedded native views**: Register your root widget factory with `lobo::ffi::register_app_factory`, include [`include/lobo.h`](../include/lobo.h), and mount [`mobile/ios/LoboView.swift`](../mobile/ios/LoboView.swift) on iOS or [`mobile/android/LoboView.kt`](../mobile/android/LoboView.kt) on Android.
- **Standalone Android**: Enable `lobo/android` (`GameActivity`) and call `lobo::run_android(app, root_widget)` from `android_main`.
- Package artifacts with `./scripts/build_ios.sh` (`.xcframework`) and `./scripts/build_android.sh` (`cargo-ndk` `jniLibs`).

## Accessibility

Core widgets (`Text`, buttons, `TextField`, `Checkbox`, `Radio`, `Switch`, `Slider`, `TabBar`, `NavigationBar`/`Rail`/`Drawer`, `AlertDialog`, `Image`) automatically publish semantic roles, labels, values, bounds, states, and screen-reader actions. Wrap custom widgets in `Semantics { role, label, value, hint, on_tap, child }` to annotate bespoke UI.

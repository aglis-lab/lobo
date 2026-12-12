# Production readiness

**Verdict: ready to publish v0.1.0.** All 17 blockers, quality items, and Tier 1–3 ready-made
widget requirements are implemented. They are verified by tests on desktop and by compile checks
for web (`wasm32`), iOS, and Android. See [Not yet verified](#not-yet-verified) for what that
does not cover.

**Target**: one codebase for desktop (macOS, Linux, Windows), web (`wasm32-unknown-unknown`), and
mobile (iOS, Android; standalone and embedded in a native app), enforcing both core invariants:

- **Work off the UI thread.** Heavy CPU/blocking work runs via `lobo::worker::run` /
  `lobo::worker::run_async` on Tokio's multi-thread pool, delivering `Send` results back to UI-thread `Signal`s with automatic
  `Provider` unmount cancellation.
- **Rendering off the UI thread.** Raster and present run on the dedicated `lobo-render` thread
  (desktop) or a Web Render Worker driving `OffscreenCanvas` via zero-copy binary `Frame` transfer
  (web, no COOP/COEP required).

## Crates

Six crates, all publishable:

| Crate | Path | Role |
|---|---|---|
| `lobo` | `src/` | Public entry: re-exports `lobo-core`, desktop runner, render thread, web host, Android, C ABI FFI |
| `lobo-core` | `lobo-core/src/` | Declarative widget tree, signals, layout, Material 3 widgets, animations, accessibility, `Engine` |
| `lobo-macros` | `lobo-macros/src/` | `ui!`, `#[derive(Widget)]`, `#[derive(Model)]` |
| `lobo-renderer` | `renderer/src/` | `Renderer` trait, `Scene`, `Frame` codec, `ParleyTextShaper` |
| `lobo-renderer-cpu` | `renderer-cpu/src/` | CPU rasterizer |
| `lobo-renderer-gpu` | `renderer-gpu/src/` | wgpu renderer |

## Verified checks

Re-verified 2026-12-12 on macOS (aarch64), after folding `lobo-anim` into `lobo-core`.

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | Pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass (0 warnings) |
| `cargo clippy -p lobo-ui --all-features --all-targets -- -D warnings` | Pass (0 warnings) |
| `cargo test --workspace` | Pass (183 passed, 0 failed, 0 ignored) |
| `cargo test -p lobo-ui --all-features` | Pass (150 passed: CPU render, CPU retained, GPU render, engine & render thread, windows) |
| `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` | Pass (all 6 crates) |
| `cargo check --target wasm32-unknown-unknown -p lobo` (CPU, and `--no-default-features --features gpu`) | Pass |
| `cargo check --target aarch64-apple-ios -p lobo-ui --all-features` | Pass |
| `cargo check --target aarch64-linux-android -p lobo-ui --no-default-features --features embedded-cpu` | Pass |
| File size rule (`< 1,000` lines per `.rs`; inline tests `< 500`) | Pass (largest: `renderer-cpu/src/pixmap.rs`, 959 lines) |
| `todo!` / `unimplemented!` / `TODO` / `FIXME` in library code | None |
| CI (`.github/workflows/ci.yml`) | Multi-OS desktop (macOS/Linux/Windows) + Web (`wasm32`) + Mobile (iOS/Android) + packaging check |
| Packaging (`cargo package --list --allow-dirty`) | Pass for all 6 crates |

## Not yet verified

- **Web and mobile run.** iOS, Android, and `wasm32` are compile-checked only. Touch, IME, soft
  keyboard, accessibility, and suspend/resume have not been exercised on a device or in a browser
  as part of this check.
- **Real windows and drivers.** Tests run headless; screen readers, GPU drivers other than the
  developer's, and Linux/Windows desktops are covered by CI builds, not manual runs.
- **Outside use.** Nothing is published to crates.io yet and the API has not been used by an app
  outside this repository.

Before calling it production-ready for shipping apps: run `examples/gallery.rs` in a browser
(`scripts/build_web.sh`) and on at least one iOS and one Android device (`scripts/build_ios.sh`,
`scripts/build_android.sh`).

## Blocker resolution summary

Paths are relative to the repository root.

| # | Blocker | Status | Implementation |
|---|---|---|---|
| 1 | Async runtime & work off UI thread | **Done** | `lobo-core/src/executor.rs` (`UiExecutor`), `lobo-core/src/worker.rs` (`worker::run`, `worker::run_async`), `web-time`, wasm32 `wasm-bindgen-futures` + cooperative abort, `lobo::exit()` wired in `Engine` |
| 2 | Off-UI-thread render thread | **Done** | Shared `ParleyTextShaper`/`MeasureRenderer` in `renderer/src/text_shaper.rs`, owned `Send` `Frame`, bounded 1-slot latest-wins `RenderThread` in `src/render_thread.rs`, split UI/Render `PerfOverlay`, thread-safe `MacPresenter` (`src/present.rs`) |
| 3 | Host-driven / embeddable `Engine` & crate boundary | **Done** | `lobo-core/src/engine.rs` (`Engine`, `EngineTick`, `ViewportMeasurer`); windowing and backends live in the `lobo` crate, `lobo-core` stays strictly declarative |
| 4 | Full text input, clipboard, multi-line & IME | **Done** | `lobo-core/src/text_edit.rs`, `lobo-core/src/clipboard.rs`, `src/clipboard.rs`, `lobo-core/src/material/text_field.rs`, `lobo-core/src/material/form.rs`, `WindowEvent::Ime` + `set_ime_allowed` + `set_ime_cursor_area` |
| 5 | Cross-platform accessibility | **Done** | `lobo-core/src/accessibility.rs` (`Semantics`, `AccessibilityTree`, incremental `AccessibilityUpdate`, actions), automatic widget annotations, `DesktopAccessibilityAdapter` (`src/desktop_a11y.rs`), Web ARIA Shadow DOM (`src/web_a11y.rs`), iOS `UIAccessibility` & Android `AccessibilityNodeProvider` via FFI |
| 6 | Routes, overlays & modal focus trapping | **Done** | `lobo-core/src/navigator.rs` (`Navigator`, named routes, system Back, `Hero`), `lobo-core/src/overlay.rs` (`Overlay`, `ModalBarrier`, `show_dialog`, `show_modal_bottom_sheet`, `ScaffoldMessenger`), modal focus trapping in `lobo-core/src/layout.rs` |
| 7 | Error propagation & GPU→CPU fallback | **Done** | No setup `.expect` panics; `lobo::run` returns `io::Result<()>`; `RenderThread` compiles both GPU and CPU when both features are enabled and falls back cleanly |
| 8 | Desktop gaps & GPU renderer limits | **Done** | Dynamic window title, `CursorIcon`, `ThemeMode::System`, `App::on_close_requested`, `App::window_size`, `App::fonts`, `draw_image`, `push_clip_rrect`, `push_opacity`, color emoji atlas, clamped-scale large SVG paths, AA polygon fringes |
| 9 | Crate naming & publish metadata | **Done** | Crates `lobo`, `lobo-core`, `lobo-macros`, `lobo-renderer`, `lobo-renderer-cpu`, `lobo-renderer-gpu` (`lobo-anim` was folded into `lobo-core::anim`); MIT license, repo, keywords, categories, path+version deps, zero cyclic dev-deps |
| 10 | CI & verification hygiene | **Done** | Zero clippy/rustdoc/fmt issues, 0 ignored doctests, split `lobo-core/src/material/selection.rs`, WCAG AA contrast-audited themes in `lobo-core/src/theme.rs`, full multi-platform `.github/workflows/ci.yml` |
| 11 | Documentation | **Done** | `README.md`, `docs/guide.md`, `docs/material-widgets.md`, `docs/renderer.md`, `docs/retained-rendering.md`, `docs/web.md`, `docs/docking.md`, `docs/production-readiness.md`, `scripts/loc.py` |
| 12 | Web (`wasm32`) compilation & fonts | **Done** | Bundled MIT `Lobo Sans` fallback font (`DEFAULT_TEXT_FONT`, `renderer/src`), `web-time`, `vello_cpu` non-wasm multithreading gate, `wgpu` WebGPU+WebGL2 async init |
| 13 | Web canvas host & render worker | **Done** | `src/web.rs` (`ResizeObserver`, `devicePixelRatio`, `prefers-color-scheme`, `OffscreenCanvas` Render Worker with zero-copy binary `Frame` codec, main-thread fallback, no COOP/COEP) |
| 14 | Web input, IME, clipboard & bundle profile | **Done** | Hidden `<input>` IME/soft-keyboard bridge, `navigator.clipboard`, `[profile.wasm-release]`, `scripts/build_web.sh` |
| 15 | Mobile lifecycle, targets & packaging | **Done** | Synchronous `Suspend`/`Resume` surface teardown, `src/android.rs` (`GameActivity`), `src/ffi.rs` + `include/lobo.h`, `mobile/ios/LoboView.swift`, `mobile/android/LoboView.kt`, `scripts/build_{ios,android}.sh` |
| 16 | Touch input & scroll physics | **Done** | Multi-pointer `PointerId`/`PointerKind`/`Touch*` events, 8dp tap-vs-scroll slop disambiguation, `ScrollController` momentum fling & overscroll bounce across `ListView`, `ListViewBuilder`, `SingleChildScrollView`, `GridView` |
| 17 | Mobile insets, soft keyboard & system Back | **Done** | `MediaQuery`, `SafeArea`, `Scaffold` safe-area & `view_insets` keyboard avoidance, `TextInputType`, `Engine::dispatch_back()` wired to `ModalBarrier` and `Navigator` |

## Ready-made widgets & scale

- **Virtualization & relayout boundaries**: `ListViewBuilder` and `GridView` build/layout/paint only the visible window for 10k–100k+ items (`examples/bench_list.rs`, `tests/retained.rs`, `tests/navigation_and_widgets.rs`), and relayout boundaries skip sibling layout.
- **Tier 1, Tier 2, and Tier 3 widget catalogs**: All widgets implemented and tested (`Image`, `Form`, `Scrollbar`, `SingleChildScrollView`, `MouseRegion`, `Tooltip`, `DropdownMenu`, `PopupMenuButton`, `Opacity`, `ClipRRect`, `CheckboxListTile`/`SwitchListTile`/`RadioListTile`, `GridView`, `ExpansionTile`, `ExpansionPanelList`, `SearchBar`, `SearchAnchor`, `RangeSlider`, `DataTable`, `Stepper`, `RefreshIndicator`, `AnimatedContainer`/`AnimatedOpacity`/`AnimatedSwitcher`, `CircleAvatar`/`Avatar`, `DateRangePicker`, `show_date_picker`/`show_time_picker`, `MenuBar`/`SubmenuButton`, `SliverAppBar`, scrollable/secondary `TabBar`, extended `NavigationRail`, tristate `Checkbox`, `Carousel`, `MaterialBanner`/`Banner`, `Dismissible`, `Draggable`/`DragTarget`, `Hero`).
- **Drag and drop & docking**: typed drag sessions with enter/move/leave/drop targets, a ghost and drag cursors (`lobo::drag`), `PointerListener`, `Widget::with_global_key` reparenting, layout-only `Relayout`, several windows per UI thread (`SecondaryWindow`), and `lobo::dock` (dockable panels: splits, tabs, drag-to-dock, floating frames and OS windows, saved layouts; [docking.md](docking.md)).

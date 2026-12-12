# Production readiness

**Verdict: production-ready (v0.1.0 pre-publish).** All 17 blockers, quality items, and Tier 1–3
ready-made widget requirements have been implemented and verified across desktop, web (`wasm32`),
iOS, and Android cross-targets.

**Target**: one codebase for desktop (macOS, Linux, Windows), web (`wasm32-unknown-unknown`), and
mobile (iOS, Android; standalone and embedded in a native app), enforcing both core invariants:

- **Work off the UI thread.** Heavy CPU/IO runs via `lobo::off_thread` / `lobo::off_thread_async`
  on Tokio's multi-thread pool, delivering `Send` results back to UI-thread `Signal`s with automatic
  `Provider` unmount cancellation.
- **Rendering off the UI thread.** Raster and present run on the dedicated `lobo-render` thread
  (desktop) or a Web Render Worker driving `OffscreenCanvas` via zero-copy binary `Frame` transfer
  (web, no COOP/COEP required).

Re-verified 2026-12-12 after completing all 9 execution phases.

## Verified Checks

| Check | Result |
|---|---|
| `cargo fmt --all -- --check` | Pass (0 diffs) |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass (0 errors, 0 warnings) |
| `cargo clippy -p lobo-app --all-features --all-targets -- -D warnings` | Pass (0 errors, 0 warnings) |
| `cargo clippy -p lobo-app --no-default-features --features gpu --all-targets -- -D warnings` | Pass (0 errors, 0 warnings) |
| `cargo test --workspace` | Pass (0 failed, 0 ignored — all unit, integration, and doctests run) |
| `cargo test -p lobo-app --all-features` | Pass (CPU render, CPU retained, GPU render, engine & render thread, FFI lifecycle) |
| `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` | Pass (0 warnings across all 7 crates) |
| `cargo check --target wasm32-unknown-unknown -p lobo-app` (CPU & GPU) | Pass (0 errors, 0 warnings) |
| `cargo check --target aarch64-apple-ios -p lobo-app --all-features` | Pass (0 errors, 0 warnings) |
| `cargo check --target aarch64-linux-android -p lobo-app --no-default-features --features embedded-cpu` | Pass (0 errors, 0 warnings) |
| File size rule (`< 1,000` lines per `.rs`; inline tests `< 500`) | Pass (largest file: `src/material/navigation.rs` at ~940 lines) |
| CI (`.github/workflows/ci.yml`) | Multi-OS desktop (macOS/Linux/Windows) + Web (`wasm32`) + Mobile (iOS/Android) + packaging check |
| Packaging (`cargo package --list --allow-dirty`) | Pass across all 7 `lobo-*` crates (ready to tag & publish when requested) |

## Blocker Resolution Summary

| # | Blocker | Status | Implementation |
|---|---|---|---|
| 1 | Async runtime in `run_app` & work off UI thread | **Done** | `src/executor.rs` (`UiExecutor`, `off_thread`, `off_thread_async`), `web-time`, wasm32 `wasm-bindgen-futures` + cooperative abort, `lobo::exit()` wired in `Engine` |
| 2 | Off-UI-thread render thread | **Done** | Shared `ParleyTextShaper`/`MeasureRenderer` in `lobo-renderer`, owned `Send` `Frame`, bounded 1-slot latest-wins `RenderThread` in `lobo-app/src/render_thread.rs`, split UI/Render `PerfOverlay`, thread-safe `MacPresenter` |
| 3 | Host-driven / embeddable `Engine` & crate boundary | **Done** | `src/engine.rs` (`Engine`, `EngineTick`, `ViewportMeasurer`), windowing & backends extracted into `lobo-app`, `lobo` strictly declarative |
| 4 | Full text input, clipboard, multi-line & IME | **Done** | `src/text_edit.rs`, `src/clipboard.rs`, `lobo-app/src/clipboard.rs`, `src/material/text_field.rs`, `src/material/form.rs`, `WindowEvent::Ime` + `set_ime_allowed` + `set_ime_cursor_area` |
| 5 | Cross-platform accessibility | **Done** | `src/accessibility.rs` (`Semantics`, `AccessibilityTree`, incremental `AccessibilityUpdate`, actions), automatic widget annotations, `DesktopAccessibilityAdapter`, Web ARIA Shadow DOM (`web_a11y.rs`), iOS `UIAccessibility` & Android `AccessibilityNodeProvider` via FFI |
| 6 | Routes, overlays & modal focus trapping | **Done** | `src/navigator.rs` (`Navigator`, named routes, system Back, `Hero`), `src/overlay.rs` (`Overlay`, `ModalBarrier`, `show_dialog`, `show_modal_bottom_sheet`, `ScaffoldMessenger`), modal focus trapping in `src/layout.rs` |
| 7 | Error propagation & GPU→CPU fallback | **Done** | No setup `.expect` panics; `lobo::run` returns `io::Result<()>`; `RenderThread` compiles both GPU and CPU when both features enabled and falls back cleanly |
| 8 | Desktop gaps & GPU renderer limits | **Done** | Dynamic window title, `CursorIcon`, `ThemeMode::System`, `App::on_close_requested`, `App::window_size`, `App::fonts`, `draw_image`, `push_clip_rrect`, `push_opacity`, color emoji atlas, clamped-scale large SVG paths, AA polygon fringes |
| 9 | Crate renaming & publish metadata | **Done** | Renamed `lobo-anim`, `lobo-renderer`, `lobo-renderer-cpu`, `lobo-renderer-gpu`, `lobo-macros`, `lobo`, `lobo-app`; MIT license, repo, keywords, categories, path+version deps, zero cyclic dev-deps |
| 10 | CI & verification hygiene | **Done** | Zero clippy/rustdoc/fmt issues, 0 ignored doctests, split `selection.rs`, WCAG AA contrast test in `src/theme.rs`, full multi-platform `.github/workflows/ci.yml` |
| 11 | Documentation | **Done** | Updated `README.md`, `docs/guide.md`, `docs/material-widgets.md`, `docs/renderer.md`, `docs/retained-rendering.md`, `docs/web.md`, `docs/production-readiness.md`, `scripts/loc.py` |
| 12 | Web (`wasm32`) compilation & fonts | **Done** | Bundled MIT `Lobo Sans` fallback font (`DEFAULT_TEXT_FONT`), `web-time`, `vello_cpu` non-wasm multithreading gate, `wgpu` WebGPU+WebGL2 async init |
| 13 | Web canvas host & render worker | **Done** | `lobo-app/src/web.rs` (`ResizeObserver`, `devicePixelRatio`, `prefers-color-scheme`, `OffscreenCanvas` Render Worker with zero-copy binary `Frame` codec, main-thread fallback, no COOP/COEP) |
| 14 | Web input, IME, clipboard & bundle profile | **Done** | Hidden `<input>` IME/soft-keyboard bridge, `navigator.clipboard`, `[profile.wasm-release]`, `scripts/build_web.sh` |
| 15 | Mobile lifecycle, targets & packaging | **Done** | Synchronous `Suspend`/`Resume` surface teardown, `lobo-app/src/android.rs` (`GameActivity`), `lobo-app/src/ffi.rs` + `include/lobo.h`, `mobile/ios/LoboView.swift`, `mobile/android/LoboView.kt`, `scripts/build_{ios,android}.sh` |
| 16 | Touch input & scroll physics | **Done** | Multi-pointer `PointerId`/`PointerKind`/`Touch*` events, 8dp tap-vs-scroll slop disambiguation, `ScrollController` momentum fling & overscroll bounce across `ListView`, `ListViewBuilder`, `SingleChildScrollView`, `GridView` |
| 17 | Mobile insets, soft keyboard & system Back | **Done** | `MediaQuery`, `SafeArea`, `Scaffold` safe-area & `view_insets` keyboard avoidance, `TextInputType`, `Engine::dispatch_back()` wired to `ModalBarrier` and `Navigator` |

## Ready-Made Widgets & Scale

- **Virtualization & relayout boundaries**: `ListViewBuilder` and `GridView` build/layout/paint only the visible window for 10k–100k+ items (`lobo-app/examples/bench_list.rs`, `tests/retained.rs`, `tests/navigation_and_widgets.rs`), and relayout boundaries skip sibling layout.
- **Tier 1, Tier 2, and Tier 3 widget catalogs**: All widgets implemented and tested (`Image`, `Form`, `Scrollbar`, `SingleChildScrollView`, `MouseRegion`, `Tooltip`, `DropdownMenu`, `PopupMenuButton`, `Opacity`, `ClipRRect`, `CheckboxListTile`/`SwitchListTile`/`RadioListTile`, `GridView`, `ExpansionTile`, `ExpansionPanelList`, `SearchBar`, `SearchAnchor`, `RangeSlider`, `DataTable`, `Stepper`, `RefreshIndicator`, `AnimatedContainer`/`AnimatedOpacity`/`AnimatedSwitcher`, `CircleAvatar`/`Avatar`, `DateRangePicker`, `show_date_picker`/`show_time_picker`, `MenuBar`/`SubmenuButton`, `SliverAppBar`, scrollable/secondary `TabBar`, extended `NavigationRail`, tristate `Checkbox`, `Carousel`, `MaterialBanner`/`Banner`, `Dismissible`, `Draggable`/`DragTarget`, `Hero`).
- **Drag and drop & docking**: typed drag sessions with enter/move/leave/drop targets, a ghost and drag cursors (`lobo::drag`), `PointerListener`, `Widget::with_global_key` reparenting, layout-only `Relayout`, several windows per UI thread (`SecondaryWindow`), and `lobo::dock` (dockable panels: splits, tabs, drag-to-dock, floating frames and OS windows, saved layouts; [docking.md](docking.md)).

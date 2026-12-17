# Lobo Missing Features for Game Editors

Concrete gaps surfaced while building the **Aurora Editor** (`editor/`) on top of Lobo.
Complements [game-editor-viewport.md](game-editor-viewport.md) with observed workarounds, exact
Lobo locations, and prioritized implementation notes.

Last updated: 2026-12-17

## Summary

| Priority | Feature | Current state in Lobo | Current Aurora Editor workaround |
| :--- | :--- | :--- | :--- |
| **P0** | Zero-copy shared GPU viewport (`wgpu 31` + `DrawCmd::External`) | `renderer-gpu` pins `wgpu = "30"` and creates its own device; no external texture draw command | Aurora renders on its own `wgpu 31` device, reads RGBA8 back to CPU, and blits via `ImageData` |
| **P0** | Game-grade keyboard & mouse input (key-up, scancodes, raw motion, pointer lock) | `runner.rs` handles `ElementState::Pressed` only; no `DeviceEvent::MouseMotion` or `CursorGrabMode` | Play mode displays the Game camera but cannot drive WASD/mouse-look inside the `Game` dock |
| **P0** | Pointer capture for Secondary & Middle mouse buttons | Only `PointerButton::Primary` captures the pointer (`pointer.rs`) | RMB orbit and MMB pan stop receiving `Move`/`Up` if the pointer leaves the viewport rect |
| **P1** | 2D scroll deltas (`delta_x`, `delta_y`) | `PointerEvent::Scroll` carries `delta_y` only | No horizontal trackpad pan in viewport or horizontal scrolling in wide panels |
| **P1** | Scoped / global keyboard shortcuts | No shortcut registry or focus-aware dispatch (e.g. skip while `TextField` focused) | Toolbar buttons only (`Undo`, `Redo`, `Select/Move/Rotate/Scale`, `Focus`, `Play`) |
| **P1** | Pointer-anchored context menus | `MenuAnchor` opens only relative to a child widget on tap | No right-click menus in Hierarchy or Content Browser |
| **P1** | Panel visibility / active-tab query on `DockController` | No `is_visible(panel_id)` API on `DockController` | Engine tracks a coarse `game_active` flag instead of skipping hidden tabs exactly |
| **P2** | Double-click detection | `PointerEvent` has no click count or double-tap/double-click callback | Single-click opens folders in Content Browser; Hierarchy uses an explicit focus icon button |
| **P2** | Color picker & compact `TextField` prefix icon alignment | No color picker widget; `TextField` `prefix_icon` misaligns under 32 px height | Color fields are read-only swatches; search bars wrap `TextFieldVariant::Plain` in a custom `Container` |
| **P2** | Native file/folder dialogs | Not exposed by runner | Project path is passed via CLI argument |

## Status: implemented in Lobo (2026-12-17)

All ten gaps are closed on the Lobo side. Aurora Editor still uses its old workarounds until it
adopts these APIs.

| # | Feature | Lobo API | Tested by |
| :--- | :--- | :--- | :--- |
| 1 | Shared device + zero-copy viewport | `lobo-renderer-gpu` on `wgpu = "31"`; `share_gpu(SharedGpu { instance, adapter, device, queue })` before the window opens; `set_external_texture(id, texture)` / `remove_external_texture(id)` (any thread); `ExternalImage::new(w, h)` / `.next_frame(w, h)`; `DrawCmd::External`; `ExternalView { image: Signal<ExternalImage>, fit }` widget | `renderer-gpu/src/shared.rs` (real GPU), `tests/editor_widgets.rs` |
| 2 | Key down/up, scancodes, raw motion, pointer lock | `RawInputListener { focus_id, on_input, child }` gets `RawInput::Key(KeyInput { code: "KeyW", key, pressed, repeat, modifiers })` while focused (a press focuses it), and `RawInput::MouseMotion { dx, dy }` while it holds the lock; `set_pointer_lock(Some(id))` / `None`; Escape and window blur always release it; `EngineTick::pointer_locked`, `Engine::dispatch_raw` | `tests/game_input.rs` |
| 3 | Secondary / middle capture | a region that handles a secondary or middle `Down` gets `Move` and that button's `Up` until release, even outside the window | `tests/game_input.rs` |
| 4 | `delta_x` | `PointerEvent::Scroll { pos, delta_x, delta_y }`; horizontal scroll views take `delta_x` (plain wheels still scroll them) | `tests/game_input.rs` |
| 5 | Shortcuts | `Shortcuts { bindings: vec![Shortcut::key('f', ..), Shortcut::primary('s', ..).shift()], child }`: plain-key shortcuts step aside while a text field is focused, Cmd/Ctrl ones run unless the focused widget used the key | `tests/game_input.rs` |
| 6 | Context menus | `ContextMenu { items: Vec<PopupMenuItem>, on_selected, child }` opens at the right-click; `MenuAnchor { position: Some(offset) }`; any press outside closes a menu | `tests/game_input.rs` |
| 7 | Visible panels | `DockController::is_visible(panel)` (reactive), `visible_panels()`, `DockLayout::is_visible` | `tests/dock_tree.rs` |
| 8 | Double click | `GestureDetector { on_double_tap }`, `DOUBLE_TAP_TIMEOUT` (350 ms), `DOUBLE_TAP_SLOP` (4 px) | `tests/gestures.rs` |
| 9 | Color picker, compact icons | `ColorPicker { value: Signal<Color> }`, `ColorWell { value }` (swatch + popup), `hsv_to_rgb` / `rgb_to_hsv`; `TextField` icons are centred and shrink to fit 22–28 px fields | `tests/editor_widgets.rs` |
| 10 | Native dialogs | `lobo::pick_folder(title).await`, `lobo::pick_file(title, &[("Scenes", &["json5"])]).await` (`rfd`: `NSOpenPanel`, `IFileOpenDialog`, XDG portal) | build only (dialogs are interactive) |

Limits worth knowing:

- External textures draw only on the GPU backend. The CPU backend (and so a GPU→CPU fallback)
  draws nothing there. Textures must be on the shared device, have `TEXTURE_BINDING` usage, and
  hold sRGB-encoded colors with premultiplied alpha. An `*Srgb` format must list its non-sRGB
  twin in `view_formats`.
- A new engine frame costs one repaint of the `ExternalView` leaf (no rebuild of anything else).
  There is no separate render-thread wake path; the UI tick drives the redraw.
- Raw keys reach secondary windows too. Pointer lock and raw mouse motion work in the main window
  only. The web and mobile hosts send no raw keys yet.
- `KeyInput::code` uses winit's `KeyCode` names, which match W3C `KeyboardEvent.code` (`KeyW`,
  `ShiftLeft`, `Space`, `ArrowUp`).

---

## P0 — Viewport & Real-Time Input

### 1. Shared `wgpu::Device` on wgpu 31 & `DrawCmd::External`

- **Files:** `renderer-gpu/Cargo.toml`, `renderer-gpu/src/gpu.rs`, `renderer/src/cmd.rs`, `src/render_thread.rs`
- **Problem:**
  1. `lobo-renderer-gpu` depends on `wgpu = "30"`, while Aurora Engine uses `wgpu = "31"`. Both can coexist in one binary only with separate devices and CPU readback.
  2. `GpuRenderer::for_window` creates its own `wgpu::Device`/`Queue` internally and does not expose them or accept an external device.
  3. `Renderer` has no `DrawCmd::External { id, rect, fit }` or `ControlMsg::ExternalUpdated(id)` wake-up path, so each engine frame currently allocates a new `ImageData` and triggers a widget repaint.
- **Needed:**
  - Bump `lobo-renderer-gpu` to `wgpu = "31"`.
  - Allow constructing `GpuRenderer` with a shared `(Instance, Adapter, Device, Queue)` (or expose Lobo's device/queue to the app).
  - Add `DrawCmd::External`, `ExternalTextureRegistry`, and a `ViewportView` widget that composites the engine's texture ring on the render thread with **0 widget rebuilds per engine frame**.

### 2. Game-Grade Keyboard, Raw Mouse Motion & Pointer Lock

- **Files:** `src/runner.rs`, `lobo-core/src/widget.rs`, `lobo-core/src/pointer.rs`
- **Problem:**
  - `WindowEvent::KeyboardInput` in `src/runner.rs` matches `ElementState::Pressed` only and converts to logical keys (`EventKey`), dropping key-up events and physical scancodes (`KeyCode`).
  - `DeviceEvent::MouseMotion` is not forwarded, and `Window::set_cursor_grab` / `set_cursor_visible` are not exposed.
- **Needed:**
  - Forward `KeyDown` and `KeyUp` with physical scancode, logical key, repeat flag, and modifiers to focused viewport widgets.
  - Forward raw relative mouse deltas (`DeviceEvent::MouseMotion`) when a viewport holds pointer lock.
  - Expose pointer lock/confine + cursor visibility requests with a hardcoded escape shortcut (e.g. `Shift+F1` or `Esc`) so lock can never trap the user.

### 3. Pointer Capture for Secondary & Middle Mouse Buttons

- **File:** `lobo-core/src/pointer.rs` (`handle_down`, `handle_up`, `deliver_other_button`)
- **Problem:** `handle_down` short-circuits any `button != PointerButton::Primary` to `deliver_other_button`, which never sets `captured_region`. Dragging with Right (orbit/fly-cam) or Middle (pan) mouse buttons loses `Move` and `Up` events as soon as the cursor crosses outside the viewport panel.
- **Needed:** Track captured region per active `PointerButton` (or allow `PointerListener` to capture on any handled `Down` button) and deliver `Move` + matching `Up` until release even outside the window.

---

## P1 — Editor Interaction & Docking

### 4. Horizontal Scroll (`delta_x`)

- **Files:** `lobo-core/src/pointer.rs` (`PointerEvent::Scroll`), `src/runner.rs` (`WindowEvent::MouseWheel`)
- **Problem:** `MouseScrollDelta::LineDelta(x, y)` and `PixelDelta(p)` discard `x`.
- **Needed:** Carry `delta_x: f32` alongside `delta_y: f32` in `PointerEvent::Scroll` (default `0.0` for callers that only need vertical scroll).

### 5. Scoped / Global Keyboard Shortcuts

- **Files:** `lobo-core/src/layout.rs` (focus), `src/runner.rs`
- **Problem:** No declarative shortcut binding layer that respects text-input focus.
- **Needed:** A `Shortcuts` wrapper or window-level shortcut map distinguishing:
  - Always-active shortcuts (`Cmd/Ctrl+Z`, `Cmd/Ctrl+Shift+Z`, `Cmd/Ctrl+S`), and
  - Non-text shortcuts (`Q/W/E/R` tools, `F` focus selected, `Delete` despawn) that automatically yield when a `TextField` has focus.

### 6. Pointer-Anchored Context Menus

- **File:** `lobo-core/src/material/menu.rs`, `lobo-core/src/overlay.rs`
- **Problem:** `MenuAnchor` only positions menus beneath an anchor widget on primary tap.
- **Needed:** `show_context_menu(pos: Offset, items: Vec<Widget>)` (or right-click trigger on `MenuAnchor` at pointer position) using the existing `Overlay` + modal barrier, closing on outside click or `Esc`.

### 7. Panel Visibility / Active-Tab Query on `DockController`

- **File:** `lobo-core/src/dock/controller.rs`, `lobo-core/src/dock/tree.rs`
- **Problem:** An editor with docked `Scene` and `Game` viewports needs to know which panels are currently active/visible (e.g. both visible in a side-by-side split vs `Game` hidden behind the `Scene` tab) so the engine does not render hidden cameras.
- **Needed:** `DockController::is_visible(&self, panel_id: &str) -> bool` (reactive via the layout signal) and/or `visible_panels(&self) -> Vec<String>`.

---

## P2 — Editor Widgets & Desktop Polish

### 8. Double-Click Detection

- **File:** `lobo-core/src/pointer.rs` (`GestureDetector`, `PointerEvent`)
- **Needed:** `click_count: u8` on `PointerEvent::Down` (or `on_double_tap` on `GestureDetector`) using standard OS interval/distance thresholds (~350 ms, <= 4 px) for focusing entities in Hierarchy and opening folders/scenes in the Content Browser.

### 9. Color Picker & Compact `TextField` Layout

- **Files:** `lobo-core/src/material/pickers.rs`, `lobo-core/src/material/text_field.rs`
- **Needed:**
  - Compact HSV/RGB + alpha `ColorPicker` popover for editing materials, lights, fog, and sky colors.
  - Fix vertical centering of `prefix_icon` / `suffix_icon` in `TextField` when height is constrained to compact editor sizes (22–28 px).

### 10. Native File / Folder Dialogs

- **Files:** `src/` (platform desktop runner)
- **Needed:** Async `pick_folder()` / `pick_file(filters)` backed by `NSOpenPanel` (macOS), `IFileOpenDialog` (Windows), and XDG Desktop Portal (Linux) so an editor Hub can open or create projects without CLI arguments.

---

## Suggested Implementation Order

1. **Input foundation (P0 #3 + P1 #4 + P0 #2):** multi-button pointer capture, `delta_x` scroll, and key-up/scancode/raw-motion/pointer-lock — immediately unlocks real WASD + mouse-look Play mode inside the `Game` dock and RMB fly-cam in `Scene`.
2. **Zero-copy viewport (P0 #1 + P1 #7):** bump `lobo-renderer-gpu` to `wgpu 31`, add shared device + `DrawCmd::External` + `DockController::is_visible` — eliminates CPU readback and delivers 60+ FPS Scene/Game viewports with zero UI rebuilds.
3. **Editor ergonomics (P1 #5–#6 + P2 #8–#10):** shortcuts, context menus, double-click, color picker, and native project picker.

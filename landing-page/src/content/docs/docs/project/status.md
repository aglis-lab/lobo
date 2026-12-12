---
title: Status
description: What is done, what is verified, and what is not verified yet.
---

Lobo is at **v0.1.0**, ready to publish but not yet on crates.io. This page summarizes the
[production readiness audit](https://github.com/aglis-lab/lobo/blob/main/docs/production-readiness.md)
in the repository.

## Verified on every change

| Check | Result |
| --- | --- |
| `cargo fmt`, `cargo clippy -D warnings` | Clean |
| `cargo test --workspace` and `cargo test -p lobo --all-features` | Passing (unit, integration and doc tests, none ignored) |
| `cargo doc` with warnings as errors | Clean |
| Web (`wasm32`), CPU and GPU | Builds |
| iOS (`aarch64-apple-ios`) and Android (`aarch64-linux-android`) | Builds |
| CI | macOS, Linux and Windows desktop, web, iOS and Android, packaging |

## Done

- Background work and rendering off the UI thread, on every platform.
- A host-driven `Engine` with no windowing or backend dependencies.
- Text input with selection, clipboard, multi-line editing and IME.
- Accessibility on desktop, web, iOS and Android.
- Navigation, overlays, dialogs and modal focus trapping.
- Touch input with fling and overscroll physics; safe areas and keyboard avoidance on mobile.
- GPU and CPU renderers with automatic fallback.
- All 28 Material catalog entries plus virtualized lists and grids, drag and drop, docking and
  multiple windows.

## Not verified yet

- **Web and mobile at runtime.** They are compile-checked in CI, but not yet exercised in
  browsers and on a range of physical devices.
- **Other machines.** Tests run headless; screen readers and GPU drivers beyond the developer's
  own setup have not been tested by hand.
- **Outside use.** No app outside the repository uses Lobo yet, so the API may still change
  before 1.0.

If you try Lobo on a browser or device, [open an issue](https://github.com/aglis-lab/lobo/issues)
with what you found.

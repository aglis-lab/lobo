---
title: iOS and Android
description: Embed Lobo in a native iOS or Android app, or run it as a standalone Android activity.
---

There are two ways to ship Lobo on mobile:

- **Embedded:** a native app (Swift or Kotlin) shows a `LoboView` that runs your Rust UI. You
  keep full access to the platform for everything else.
- **Standalone Android:** the whole app is Rust, started from a `GameActivity`.

:::note
iOS and Android builds are checked in CI on every change. They have not yet been verified on a
range of physical devices; please report what you find.
:::

## Embedded views

Your Rust crate registers a function that builds the root widget. The native view calls into
Lobo through a small C ABI (`include/lobo.h`).

```rust title="src/lib.rs"
use lobo::*;

fn root() -> Widget {
  ui!(App { home: Home {} })
}

#[unsafe(no_mangle)]
pub extern "C" fn my_app_init() {
  lobo::ffi::register_app_factory(root);
}
```

Call `my_app_init()` once at startup, before creating a `LoboView`. Use the `embedded-cpu`
feature for these builds.

### iOS

1. Add `crate-type = ["staticlib"]` to your crate.
2. Run `./scripts/build_ios.sh my_app` to build for device and simulator and package
   `Lobo.xcframework` with the header.
3. Add the framework and [`mobile/ios/LoboView.swift`](https://github.com/aglis-lab/lobo/blob/main/mobile/ios/LoboView.swift)
   to your Xcode project and place a `LoboView` in your view hierarchy.

`LoboView` handles safe areas (notch, Dynamic Island, home indicator), the soft keyboard and
its insets, multi-touch, dark mode, suspend and resume, `UIPasteboard`, and `UIAccessibility`.

### Android

1. Add `crate-type = ["cdylib"]` to your crate.
2. Run `./scripts/build_android.sh my_app` (needs [`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk))
   to build `arm64-v8a` and `x86_64` libraries into `jniLibs`.
3. Add [`mobile/android/LoboView.kt`](https://github.com/aglis-lab/lobo/blob/main/mobile/android/LoboView.kt)
   to your app and put a `LoboView` in your layout.

`LoboView` handles window insets (status bar, cutout, navigation bar, keyboard), multi-touch,
the soft keyboard and IME through an `InputConnection`, predictive Back, `ClipboardManager`, and
an `AccessibilityNodeProvider`.

## Standalone Android

Enable the `android` feature (with `cpu` or `gpu`), add
[`android-activity`](https://crates.io/crates/android-activity) with its `game-activity`
feature, and define `android_main`:

```rust title="src/lib.rs"
use lobo::*;

#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
  lobo::run_android(app, ui!(App { home: Home {} })).expect("run");
}
```

The surface is torn down and recreated on suspend and resume, and rendering runs off the UI
thread as on desktop.

## Mobile-friendly widgets

- `SafeArea` and `Scaffold` keep content clear of system bars; `Scaffold` also moves content up
  when the soft keyboard opens (`resize_to_avoid_bottom_inset`).
- `MediaQuery::of(cx)` gives the screen size, `padding` (safe area) and `view_insets` (keyboard).
- `TextField { input_type: TextInputType::Email, .. }` picks the right keyboard.
- Lists fling and bounce, and taps are told apart from scrolls.
- The system Back action closes dialogs and sheets first, then pops the `Navigator`.

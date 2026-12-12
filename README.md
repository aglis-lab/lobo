# Lobo

Lobo is a Flutter-inspired declarative Rust UI framework targeting desktop (macOS, Linux, Windows), web (`wasm32-unknown-unknown`), and mobile (iOS, Android — standalone and embedded).

## Highlights

- **Declarative widgets & `ui!` macro**: Flutter-style widget trees (`#[derive(Widget)]`, `ui!`), keyed reconciliation, and Material 3 components across Actions, Communication, Containment, Navigation, Selection, Text Inputs, Forms, Pickers, DataTable, Stepper, and virtualized lists/grids.
- **Fine-grained reactive state**: Single-threaded, thread-local `Signal<T>` and `Observer` tracking rebuild only the nodes that read changed values, with relayout boundaries (`SizedBox`, `ListView`, `ListViewBuilder`, `GridView`, `AppBar`, `Scaffold`) avoiding full-tree layout.
- **Off-UI-thread work & rendering**:
  - Async I/O is awaited directly in UI-thread tasks; heavy CPU or blocking work runs on a worker pool via `lobo::worker::run` / `lobo::worker::run_async`, returning `Send` values back to UI-thread `Signal`s and cancelling automatically when the owning `Provider` unmounts.
  - Rendering runs off the UI thread on a dedicated `lobo-render` thread (desktop) or Web Render Worker (`OffscreenCanvas`, zero COOP/COEP headers required) driven by owned, `Send` binary-encodable `Frame` batches from a retained `Scene`.
- **Two rendering backends**: `lobo-renderer-cpu` (`vello_cpu` + `parley`) and `lobo-renderer-gpu` (`wgpu` SDF shapes, color emoji + monochrome glyph atlases, image quads, rounded clips, opacity layers, automatic GPU→CPU fallback).
- **Full input & accessibility**: Cursor navigation, range selection, clipboard, multi-line `TextField`, IME preedit/commit, multi-touch with tap-vs-scroll disambiguation, fling & overscroll bounce physics, `MediaQuery` / `SafeArea`, `Navigator` / `Overlay` / modal focus trapping, and a cross-platform semantic accessibility tree (Desktop adapter, Web ARIA Shadow DOM, iOS `UIAccessibility`, Android `AccessibilityNodeProvider`).

## Workspace Crates

| Crate | Purpose |
|---|---|
| `lobo` | Main public entry crate: re-exports `lobo-core` plus desktop `run_app` + render thread, Web canvas/worker host, Android `GameActivity` runner, headless `render_png`, and C ABI FFI (`include/lobo.h`) |
| `lobo-core` | Strictly declarative headless widget tree, signals, layout, focus, input, navigation, overlays, Material 3 widgets, animations (curves, tweens, springs), accessibility tree, and host-driven `Engine` (zero windowing or backend deps) |
| `lobo-macros` | `ui!`, `#[derive(Widget)]`, `#[derive(Model)]` |
| `lobo-renderer` | `Renderer` trait, geometry, paint/image types, `Recorder`, retained `Scene`, binary `Frame` codec, bundled fonts, shared `ParleyTextShaper` |
| `lobo-renderer-cpu` | `PixmapRenderer` (`vello_cpu` + `parley`) |
| `lobo-renderer-gpu` | `GpuRenderer` (`wgpu` + `parley` + `swash` + WebGPU/WebGL2) |

## Quick Start

```rust
use lobo::{
  App, Column, Container, Context, Element, FilledButton, Padding, Signal, Text, ThemeData,
  ThemeMode, Widget, run_app, ui,
};

#[derive(Widget)]
struct Counter {
  count: Signal<i32>,
}

impl Element for Counter {
  fn build(&self, _cx: &Context) -> Option<Widget> {
    let inc = self.count.clone();
    Some(ui!(Container {
      padding: Padding::all(24.0),
      child: Column {
        spacing: 12.0,
        children: [
          Text { text: format!("Count: {}", self.count.get()) },
          FilledButton {
            on_pressed: move || inc.set(inc.peek() + 1),
            child: Text { text: "Increment" },
          },
        ],
      },
    }))
  }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  let count = Signal::new(0);
  run_app(ui!(App {
    title: "Counter",
    theme: ThemeData::light(),
    dark_theme: ThemeData::dark(),
    theme_mode: ThemeMode::System,
    home: Counter { count },
  }))
}
```

## Documentation

- [Getting Started & Architecture Guide](docs/guide.md)
- [Material Widget Catalog](docs/material-widgets.md)
- [Renderer Architecture](docs/renderer.md)
- [Retained Rendering](docs/retained-rendering.md)
- [Web Target & OffscreenCanvas Worker](docs/web.md)
- [Production Readiness Audit](docs/production-readiness.md)

## Building & Testing

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p lobo-ui --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

## License

[MIT](LICENSE).

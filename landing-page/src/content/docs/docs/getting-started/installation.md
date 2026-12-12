---
title: Installation
description: Add Lobo to a Rust project and pick a renderer.
---

## Requirements

- Rust stable with **edition 2024** support (Rust 1.85 or newer).
- For the web: the `wasm32-unknown-unknown` target and `wasm-bindgen-cli`.
- For mobile: the iOS or Android targets, Xcode or the Android NDK (see
  [iOS and Android](/docs/platforms/mobile/)).

## Add the dependency

Lobo is not on crates.io yet, so depend on the Git repository:

```toml title="Cargo.toml"
[dependencies]
lobo = { git = "https://github.com/aglis-lab/lobo" }
```

Pin a commit with `rev = "..."` if you want reproducible builds.

Some examples in these docs also use `anyhow` (task results) and `log` (logging). Add
`anyhow = "1"` and `log = "0.4"` to your dependencies if you copy them.

## Choose a renderer

The renderer is picked with Cargo features. The default is the CPU renderer.

| Feature | What it enables |
| --- | --- |
| `cpu` (default) | Desktop window with the CPU renderer (`vello_cpu`) |
| `gpu` | Desktop and web window with the GPU renderer (`wgpu`: Metal, Vulkan, DX12, WebGPU, WebGL2) |
| `embedded-cpu` | The CPU renderer without a window, for headless PNG export and for embedding in iOS/Android views |
| `android` | The standalone Android `GameActivity` entry point |

To use the GPU renderer only:

```toml title="Cargo.toml"
[dependencies]
lobo = { git = "https://github.com/aglis-lab/lobo", default-features = false, features = ["gpu"] }
```

Enable both `cpu` and `gpu` to run on the GPU and fall back to the CPU renderer when no
adapter is available.

## Check it works

Create `src/main.rs`:

```rust
use lobo::*;

fn main() -> Result<(), Box<dyn std::error::Error>> {
  run_app(ui!(App {
    title: "Hello",
    home: Scaffold { body: Center { child: Text { text: "Hello, Lobo" } } },
  }))
}
```

Then run it:

```sh
cargo run
```

A window opens with the text in the middle. Next, [build a real app](/docs/getting-started/first-app/).

## Try the examples

The repository has runnable examples:

```sh
git clone https://github.com/aglis-lab/lobo
cd lobo
cargo run --example gallery      # every widget, light and dark
cargo run --example dock_demo    # dockable panels
cargo run --release --example variable_list
cargo run --no-default-features --features gpu --example editor
```

---
title: Web
description: Run Lobo in the browser on a canvas, render in a worker, and deploy to any static host.
---

Lobo compiles to `wasm32-unknown-unknown` and draws into a `<canvas>`. It does **not** need
COOP/COEP headers, so it works on any static host, inside iframes, and next to third-party
scripts.

## Entry point

Make your app crate a `cdylib` and start it from a `wasm-bindgen` entry point:

```toml title="Cargo.toml"
[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
lobo = { git = "https://github.com/aglis-lab/lobo", default-features = false, features = ["gpu"] }
wasm-bindgen = "0.2"
```

```rust title="src/lib.rs"
use lobo::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
  run_web(ui!(App { title: "My app", home: Home {} }))
}
```

`run_web` creates a full-page canvas. To use your own canvas or render in a worker, call
`run_web_with_options` with `WebAppOptions { canvas_id, render_worker_url }`.

The CPU renderer (`cpu` feature) also compiles for the web if you prefer it to `wgpu`.

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli
./scripts/build_web.sh my_app        # from the Lobo repository, or copy the script
```

The script builds with the size-optimized `wasm-release` profile (LTO, `opt-level = "z"`), runs
`wasm-bindgen --target web`, runs `wasm-opt -Oz` if it is installed, and prints the gzipped
size. Serve the output folder with any static file server.

## How it runs

1. **The browser main thread** runs your widgets, signals, layout and text shaping. It also keeps
   a hidden `<input>` for the soft keyboard and IME, bridges `navigator.clipboard`, and keeps an
   ARIA tree in a Shadow DOM for screen readers.
2. **A render worker** owns the canvas. Lobo transfers it with
   `transferControlToOffscreen()`, and each frame is posted to the worker as compact binary
   data. If the worker is busy, a newer frame replaces the pending one instead of queueing up.
   Inside the worker, `wgpu` uses WebGPU and falls back to WebGL2.
3. **No worker support?** Lobo renders on the main thread's canvas instead. Nothing changes in
   your code.

It follows `prefers-color-scheme` for `ThemeMode::System`, handles `devicePixelRatio` and
resizes with a `ResizeObserver`.

## Background work without threads

Without COOP/COEP there is no `SharedArrayBuffer`, so there are no shared-memory threads.
`worker::run` still works: it yields to the browser event loop and runs the work on the main
thread after. Keep very heavy work short, or move it into a dedicated Web Worker of your own.

If you control your headers and enable COOP/COEP, you can build with wasm threads without
changing any widget code.

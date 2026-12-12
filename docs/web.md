# Web architecture (COOP/COEP decision)

**Decision: Lobo does not require COOP/COEP headers.**

Browsers allow WebAssembly shared memory (`SharedArrayBuffer`, `atomics`) only on
cross-origin-isolated pages (`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp`). Requiring those headers breaks embedding
Lobo inside third-party pages, iframes, OAuth popups, and standard static hosts that cannot
set custom response headers.

## How web concurrency and rendering work without COOP/COEP

1. **UI thread (browser main thread)**:
   - Runs the widget tree, signals, layout, UI-side `parley` text shaping, accessibility ARIA
     shadow DOM sync, and hidden `<input>` IME / Clipboard DOM bridge.
   - Async UI tasks run via `wasm-bindgen-futures::spawn_local` with cooperative `TaskGroup`
     cancellation on `Provider` unmount.
2. **Render worker (`OffscreenCanvas`)**:
   - The `<canvas>` is transferred to a dedicated Web Worker via
     `HTMLCanvasElement::transferControlToOffscreen()`.
   - Each dirty frame is serialized as owned `Frame` data and posted to the worker via
     `postMessage` (bounded latest-wins queue: if the worker is busy, newer frames replace
     the pending slot instead of building a backlog).
   - Inside the worker, `wgpu` initializes asynchronously (`webgpu` with `webgl` WebGL2
     fallback using `Limits::downlevel_webgl2_defaults()`).
   - If the host browser does not support `OffscreenCanvas` transfer, `lobo` falls back
     transparently to rendering on the main thread's canvas.
3. **Background work (`off_thread`)**:
   - Without COOP/COEP, `lobo::off_thread` yields between turns on the browser event loop (and
     dedicated worker jobs can communicate over structured-clone message channels).
   - Apps deployed with COOP/COEP headers can optionally enable `wasm` threads in their build
     flags without changing any Lobo widget code.
4. **CPU backend (`vello_cpu`)**:
   - `vello_cpu`'s `multithreading` feature is gated to `#[cfg(not(target_arch = "wasm32"))]`
     so the CPU backend compiles cleanly on standard single-threaded `wasm32-unknown-unknown`.

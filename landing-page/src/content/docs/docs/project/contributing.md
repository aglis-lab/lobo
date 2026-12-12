---
title: Contributing
description: Build, test and change Lobo and this website.
---

Lobo is MIT licensed and developed on [GitHub](https://github.com/aglis-lab/lobo).

## Build and test

```sh
git clone https://github.com/aglis-lab/lobo
cd lobo
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p lobo --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

## Code style

- `rustfmt.toml`: 2-space indent, `max_width = 100`.
- Edition 2024. Items are `pub(crate)` unless an app or another crate needs them.
- Each `.rs` file stays under 1,000 lines; inline test modules under 500.
- `lobo-core` stays declarative: no window library, backend names or pixel buffers in it.
- Prefer the smallest change that works, with a test that proves it: plain functions over new
  layers, and a small spy `Renderer` over mocks.

## Design documents

Longer design notes live in [`docs/`](https://github.com/aglis-lab/lobo/tree/main/docs) in the
repository: the renderer, retained rendering, the web architecture, docking and the production
readiness audit. Update them in the same change when the architecture moves.

## This website

The site lives in [`landing-page/`](https://github.com/aglis-lab/lobo/tree/main/landing-page).
It is an [Astro](https://astro.build) site with [Starlight](https://starlight.astro.build) for the
docs, deployed to Cloudflare.

```sh
cd landing-page
bun install
bun run dev       # http://localhost:4321
bun run build     # static output in dist/
```

Docs pages are Markdown files in `landing-page/src/content/docs/docs/`. Every page has an
**Edit page** link at the bottom.

# Lobo website

The landing page and docs for Lobo, served at <https://lobo.kinetistack.com>. Built with
[Astro](https://astro.build) and [Starlight](https://starlight.astro.build), deployed to
Cloudflare as static assets.

## Layout

| Path | What |
| --- | --- |
| `src/pages/index.astro` | Landing page at `/` |
| `src/content/docs/docs/` | Docs pages, served under `/docs/` |
| `astro.config.mjs` | Site config and the docs sidebar (add new pages here) |
| `src/styles/starlight.css` | Docs theme (shadcn Zinc palette, orange accent) |
| `src/assets/shots/` | Screenshots on the landing page, rendered by Lobo's CPU backend |
| `public/_headers` | Cloudflare cache headers for built assets |
| `wrangler.jsonc` | Cloudflare deploy config, including the custom domain |

## Commands

Run these from `landing-page/` with [Bun](https://bun.sh):

| Command | What it does |
| --- | --- |
| `bun install` | Install dependencies |
| `bun run dev` | Start the dev server at `localhost:4321` |
| `bun run build` | Build the site into `dist/` |
| `bun run preview` | Serve the built site locally |
| `bun run deploy` | Build and deploy to Cloudflare (run `bunx wrangler login` first) |

The custom domain in `wrangler.jsonc` must be a zone on the Cloudflare account you deploy from.

## Code samples

The Rust samples in the docs are written against the current crate but are not compiled in
CI. When you change a public API, check the pages that use it: copy each sample into a
temporary file under `examples/` in the repository root, add any missing context (for example
a `Home` widget), and run `cargo check --example <name>`.

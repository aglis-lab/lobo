---
title: Async and background work
description: Run async tasks on the UI thread, move heavy work to a worker, and cancel it automatically.
---

Lobo has two places code can run besides your `build` methods:

- **UI-thread tasks**: `async` code that touches signals and widgets. Started with `spawn`,
  `.run_async()`, `RunLatest` or a `Slot`. Async I/O (HTTP, timers, async files) is awaited
  right here: the UI thread is idle while it waits.
- **Workers**: CPU-heavy or blocking work, sent to a worker thread with `worker::run` from
  inside a UI task. The result comes back to the UI thread.

You do not need to start a runtime: `run_app` sets both up.

## Loading data

```rust
use std::rc::Rc;

#[derive(Default)]
struct TodoStore {
  items: Signal<Vec<String>>,
  loading: Signal<bool>,
}

impl TodoStore {
  async fn load(self: Rc<Self>) -> anyhow::Result<()> {
    self.loading.set(true);
    // Runs on a worker thread; the result comes back on the UI thread.
    let items = worker::run(|| vec!["Write docs".to_string(), "Ship v0.1".to_string()]).await?;
    self.items.set(items);
    self.loading.set(false);
    Ok(())
  }
}
```

Start it from an event handler:

```rust
let store = cx.read::<TodoStore>();
ui!(FilledButton {
  on_pressed: move || spawn(store.clone().load()),
  child: Text { text: "Reload" },
})
```

`self: Rc<Self>` lets the future own the store, so it can outlive the handler.

## When to use a worker

| Work | Where |
| --- | --- |
| Async I/O: HTTP, timers, async files | `.await` it in the UI task. No worker needed |
| CPU work and blocking calls: parsing, image decoding, sync file reads | `worker::run(|| ...)` |
| A `Send` future that does heavy work between its `.await`s | `worker::run_async(fut)` |

Fetch on the UI thread, then send only the heavy step to a worker:

```rust
let bytes = fetch(url).await?;                              // UI thread, idle while waiting
let rows = worker::run(move || parse_rows(&bytes)).await?; // worker thread
self.rows.set(rows);                                        // back on the UI thread
```

Both functions return `anyhow::Result<T>`, and the value must be `Send`. Signals are not
`Send`, so do the work on the worker and `set` signals after the `await`.

## Starting tasks

| API | Behaviour |
| --- | --- |
| `spawn(fut)` | Run a fallible task (`anyhow::Result<()>`) on the UI thread. An error or panic is logged and added to the `errors()` signal |
| `fut.run_async()` | Run any future on the UI thread; returns a handle you can `.await` for its output |
| `fut.run_latest()` | Start this task and cancel the previous one of the same `async fn` |
| `fut.run_latest_by(key)` | Latest-wins per key, e.g. one search per tab |
| `Slot::restart(fut)` | Latest-wins in a slot you hold; `cancel()` stops it |

Latest-wins is what you want for search-as-you-type: an old, slow response can never overwrite
a newer one.

```rust
use std::rc::Rc;

#[derive(Default)]
struct SearchStore {
  query: Signal<String>,
  results: Signal<Vec<String>>,
}

// Stand-in for a real HTTP call.
async fn fetch_results(query: String) -> Vec<String> {
  vec![format!("{query} 1"), format!("{query} 2")]
}

impl SearchStore {
  async fn search(self: Rc<Self>, query: String) -> anyhow::Result<()> {
    let results = fetch_results(query).await; // I/O: awaited on the UI thread
    self.results.set(results);
    Ok(())
  }
}

fn search_box(cx: &Context) -> Widget {
  let store = cx.read::<SearchStore>();
  ui!(TextField {
    controller: store.query.clone(),
    label: "Search",
    on_changed: move |text: String| store.clone().search(text).run_latest(),
  })
}
```

`search_box` must sit under a `Provider { create: |_| SearchStore::default(), ... }` so
`cx.read` can find the store.

## Cancellation

Every task started inside a `Provider`'s subtree belongs to that provider. When the provider
unmounts (the user navigates away, a tab closes), its tasks are cancelled and any running
worker job is aborted, so results never land in state that no longer exists.

A cancelled task stops at its next `.await`. For work that must finish anyway, such as saving
on exit, start it inside `detached(|| ...)`: tasks started there have no owner and run to the
end.

## On the web

The browser main thread is the UI thread. Without COOP/COEP headers there are no shared-memory
threads, so `worker::run` runs the work on the main thread after yielding once to the browser
event loop. Your code stays the same, but very long work still blocks the page, so split it
into chunks. See [Web](/docs/platforms/web/).

---
title: State and signals
description: Signal, Provider, SignalBuilder and Model, and how Lobo decides what to rebuild.
---

## Signals

A `Signal<T>` holds a value and remembers who read it.

```rust
let count = Signal::new(0);

count.get();      // read and subscribe the current widget
count.peek();     // read without subscribing
count.set(5);     // store; subscribers rebuild only if the value changed
count.with(|v| v + 1);      // borrow instead of clone, and subscribe
count.peek_with(|v| v + 1); // borrow without subscribing
```

Rules of thumb:

- Read with **`get`** inside `build` (or `layout`/`paint`) when the output depends on the value.
- Read with **`peek`** inside event handlers and async code.
- `Signal` is cheap to clone: clones share the same value. Clone it into closures.
- Signals live on the UI thread. To get data from a worker thread, use
  [`worker::run`](/docs/guides/async/) and `set` the result.

Only the widgets that read a signal rebuild when it changes. Their parents and siblings do not.

## Rebuilding a small part

To make only part of a widget depend on a signal, read it inside a `SignalBuilder`:

```rust
ui!(Column {
  children: [
    Text { text: "Title" },
    SignalBuilder {
      builder: move |_cx: &Context| Some(ui!(Text { text: format!("Count: {}", count.get()) })),
    },
  ],
})
```

Now changing `count` rebuilds the `SignalBuilder` and not the `Column`.

## Sharing state with `Provider`

`Provider` makes a value available to everything below it. Read it with `cx.read::<T>()`.

```rust
#[derive(Default)]
struct TodoStore {
  items: Signal<Vec<String>>,
  loading: Signal<bool>,
}

#[derive(Widget)]
struct TodoList {}

impl Element for TodoList {
  fn build(&self, cx: &Context) -> Option<Widget> {
    let store = cx.read::<TodoStore>(); // Rc<TodoStore>
    if store.loading.get() {
      return Some(ui!(CircularProgressIndicator {}));
    }
    let rows = store.items.get().into_iter().map(|t| ui!(ListTile { title: Text { text: t } }));
    Some(ui!(ListView { children: rows }))
  }
}

fn todo_app() -> Widget {
  ui!(Provider { create: |_| TodoStore::default(), child: TodoList {} })
}
```

- `create` runs once, when the provider mounts. The value lives as long as the provider's node.
- To start over with a fresh value, give the provider a new key (`.with_key(...)`).
- `cx.try_read::<T>()` returns `None` instead of panicking when there is no provider.
- A provider also owns the async tasks started below it, and cancels them when it unmounts
  (see [Async](/docs/guides/async/)).

Signals inside the provided value are where the reactivity comes from; the store itself is
just a struct.

## Models

`#[derive(Model)]` adds JSON helpers to a data struct, for saving state or talking to an API:

```rust
#[derive(Model, Clone, Debug, PartialEq)]
struct User {
  id: u32,
  name: String,
}

fn roundtrip() -> anyhow::Result<()> {
  let user = User { id: 1, name: "Ada".into() };
  let json = user.to_json();          // serde_json::Value
  assert_eq!(User::from_json(&json)?, user);
  Ok(())
}
```

It also implements `serde::Serialize` and `Deserialize`, so models can contain other models.
Every field type must be serializable.

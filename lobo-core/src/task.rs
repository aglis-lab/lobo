//! Async work started from event handlers. Failures are reported, not dropped.
//!
//! # Ownership
//!
//! Every task (`spawn`, `run_async`, `Slot::restart`, `run_latest`) belongs to the
//! nearest `Provider` above the place it was started from: the widget whose event
//! handler, `build` or `attach` started it, the `Provider`'s own `create`, or, for a
//! task started inside another task, the same owner as that task. When the owning
//! `Provider` is unmounted, its tasks are aborted at their next `.await`, so they
//! can't write into a store nobody shows any more. A task with no `Provider` above
//! it (or started inside `detached`) runs to the end, as before.

use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::Signal;

#[cfg(not(target_arch = "wasm32"))]
use tokio::task::{AbortHandle as PlatformAbortHandle, JoinHandle as PlatformJoinHandle};

#[cfg(target_arch = "wasm32")]
mod web_task {
  use std::cell::Cell;
  use std::future::Future;
  use std::pin::Pin;
  use std::rc::Rc;
  use std::task::{Context, Poll};

  #[derive(Clone)]
  pub(super) struct PlatformAbortHandle {
    aborted: Rc<Cell<bool>>,
    finished: Rc<Cell<bool>>,
  }

  impl PlatformAbortHandle {
    pub(super) fn abort(&self) {
      self.aborted.set(true);
    }

    pub(super) fn is_finished(&self) -> bool {
      self.finished.get() || self.aborted.get()
    }
  }

  /// Minimal handle returned on `wasm32` where `wasm_bindgen_futures::spawn_local`
  /// drives futures directly on the browser microtask queue.
  pub struct WebTaskHandle<T> {
    abort: PlatformAbortHandle,
    _marker: std::marker::PhantomData<T>,
  }

  impl<T> WebTaskHandle<T> {
    pub fn abort(&self) {
      self.abort.abort();
    }

    pub fn is_finished(&self) -> bool {
      self.abort.is_finished()
    }
  }

  struct OwnedWebFuture<F> {
    future: Pin<Box<F>>,
    owner: Option<super::TaskGroup>,
    aborted: Rc<Cell<bool>>,
    finished: Rc<Cell<bool>>,
  }

  impl<F: Future> Future for OwnedWebFuture<F> {
    type Output = Option<F::Output>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
      if self.aborted.get() {
        self.finished.set(true);
        return Poll::Ready(None);
      }
      let owner = self.owner.clone();
      let res = super::with_owner(owner, || self.future.as_mut().poll(cx));
      match res {
        Poll::Ready(out) => {
          self.finished.set(true);
          Poll::Ready(Some(out))
        }
        Poll::Pending => Poll::Pending,
      }
    }
  }

  pub(super) fn spawn_local_with_owner<F>(
    owner: Option<super::TaskGroup>,
    task: F,
    on_done: impl FnOnce(Option<F::Output>) + 'static,
  ) -> (PlatformAbortHandle, WebTaskHandle<F::Output>)
  where
    F: Future + 'static,
  {
    let aborted = Rc::new(Cell::new(false));
    let finished = Rc::new(Cell::new(false));
    let abort = PlatformAbortHandle { aborted: aborted.clone(), finished: finished.clone() };
    let wrapped = OwnedWebFuture { future: Box::pin(task), owner, aborted, finished };
    wasm_bindgen_futures::spawn_local(async move {
      let out = wrapped.await;
      on_done(out);
    });
    let handle = WebTaskHandle { abort: abort.clone(), _marker: std::marker::PhantomData };
    (abort, handle)
  }
}

#[cfg(target_arch = "wasm32")]
use web_task::PlatformAbortHandle;
#[cfg(target_arch = "wasm32")]
pub use web_task::WebTaskHandle;

/// Join/abort handle returned by [`RunAsync::run_async`](crate::RunAsync::run_async).
#[cfg(not(target_arch = "wasm32"))]
pub type TaskHandle<T> = PlatformJoinHandle<T>;
/// Handle returned by [`RunAsync::run_async`](crate::RunAsync::run_async) on `wasm32`.
#[cfg(target_arch = "wasm32")]
pub type TaskHandle<T> = WebTaskHandle<T>;

thread_local! {
  static ERRORS: Signal<Vec<String>> = Signal::new(Vec::new());
}

/// The tasks owned by one `Provider`; aborted together when it is unmounted.
#[derive(Clone, Default)]
pub(crate) struct TaskGroup(Rc<RefCell<GroupInner>>);

#[derive(Default)]
struct GroupInner {
  handles: Vec<PlatformAbortHandle>,
  /// Set once aborted: a task started afterwards (by code still running) is aborted at once.
  closed: bool,
}

impl TaskGroup {
  fn add(&self, handle: PlatformAbortHandle) {
    let mut inner = self.0.borrow_mut();
    if inner.closed {
      drop(inner);
      handle.abort();
      return;
    }
    inner.handles.retain(|h| !h.is_finished());
    inner.handles.push(handle);
  }

  /// Aborts every task of the group, and every task started in it from now on.
  pub(crate) fn abort_all(&self) {
    let handles = {
      let mut inner = self.0.borrow_mut();
      inner.closed = true;
      std::mem::take(&mut inner.handles)
    };
    for handle in handles {
      handle.abort();
    }
  }
}

thread_local! {
  /// Owner for tasks started now on the UI thread (set while an event handler,
  /// `build` or `attach` runs). `None`: not set, look at the current task instead.
  static OWNER: RefCell<Option<Option<TaskGroup>>> = const { RefCell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
tokio::task_local! {
  /// Owner of the running task, inherited by the tasks it starts.
  static TASK_OWNER: Option<TaskGroup>;
}

/// Runs `f` with `owner` as the owner of the tasks it starts.
pub(crate) fn with_owner<R>(owner: Option<TaskGroup>, f: impl FnOnce() -> R) -> R {
  let previous = OWNER.with(|o| o.replace(Some(owner)));
  let out = f();
  OWNER.with(|o| *o.borrow_mut() = previous);
  out
}

/// Runs `f` so that the tasks it starts have no owner: they run to the end even if
/// the widget or `Provider` that started them goes away (e.g. saving on exit).
///
/// ```
/// # extern crate lobo_core as lobo;
/// use std::rc::Rc;
/// use lobo::{RunAsync, Signal, detached};
///
/// struct Store { saved: Signal<bool> }
/// impl Store {
///   async fn save(self: Rc<Self>) { self.saved.set(true); }
/// }
///
/// let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
/// let local = tokio::task::LocalSet::new();
/// let store = Rc::new(Store { saved: Signal::new(false) });
/// rt.block_on(local.run_until(async {
///   let h = detached(|| store.clone().save().run_async());
///   h.await.unwrap();
/// }));
/// assert!(store.saved.peek());
/// ```
pub fn detached<R>(f: impl FnOnce() -> R) -> R {
  with_owner(None, f)
}

fn current_owner() -> Option<TaskGroup> {
  match OWNER.with(|o| o.borrow().clone()) {
    Some(owner) => owner,
    #[cfg(not(target_arch = "wasm32"))]
    None => TASK_OWNER.try_with(Clone::clone).ok().flatten(),
    #[cfg(target_arch = "wasm32")]
    None => None,
  }
}

/// `spawn_local`, owned by the current owner (see the module docs).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn spawn_owned<F>(task: F) -> TaskHandle<F::Output>
where
  F: Future + 'static,
  F::Output: 'static,
{
  let owner = current_owner();
  let handle = tokio::task::spawn_local(TASK_OWNER.scope(owner.clone(), task));
  if let Some(owner) = owner {
    owner.add(handle.abort_handle());
  }
  handle
}

/// Spawns a UI-thread future on `wasm32`, owned by the current owner.
#[cfg(target_arch = "wasm32")]
pub(crate) fn spawn_owned<F>(task: F) -> TaskHandle<F::Output>
where
  F: Future + 'static,
  F::Output: 'static,
{
  let owner = current_owner();
  let (abort, handle) = web_task::spawn_local_with_owner(owner.clone(), task, |_| {});
  if let Some(owner) = owner {
    owner.add(abort);
  }
  handle
}

/// Every error reported by `spawn` and `Slot::restart`, as a signal.
/// Read it in `build` like any other signal.
pub fn errors() -> Signal<Vec<String>> {
  ERRORS.with(|e| e.clone())
}

/// Runs a fallible task on the UI thread. An `Err` or a panic is logged and
/// added to `errors()`, instead of being silently dropped.
pub fn spawn(task: impl Future<Output = anyhow::Result<()>> + 'static) {
  let _ = spawn_watched(task);
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_watched(task: impl Future<Output = anyhow::Result<()>> + 'static) -> PlatformAbortHandle {
  let handle = spawn_owned(task);
  let abort = handle.abort_handle();
  watch(handle);
  abort
}

#[cfg(target_arch = "wasm32")]
fn spawn_watched(task: impl Future<Output = anyhow::Result<()>> + 'static) -> PlatformAbortHandle {
  let owner = current_owner();
  let (abort, _handle) = web_task::spawn_local_with_owner(owner.clone(), task, |res| {
    if let Some(Err(e)) = res {
      let msg = format!("{e:#}");
      log::error!("{msg}");
      push_error(&errors(), msg);
    }
  });
  if let Some(owner) = owner {
    owner.add(abort.clone());
  }
  abort
}

/// Holds the task currently running for one kind of request.
/// `restart` aborts that task and starts the new one. An aborted task stops at
/// its next `.await`, so it never writes its stale result.
#[derive(Clone, Default)]
pub struct Slot(Rc<RefCell<Option<PlatformAbortHandle>>>);

impl Slot {
  pub fn restart(&self, task: impl Future<Output = anyhow::Result<()>> + 'static) {
    // Take the old handle out first so the borrow ends before `abort`.
    let previous = self.0.borrow_mut().take();
    if let Some(previous) = previous {
      previous.abort();
    }
    let abort = spawn_watched(task);
    *self.0.borrow_mut() = Some(abort);
  }

  /// Cancels any currently running task in this slot.
  pub fn cancel(&self) {
    if let Some(previous) = self.0.borrow_mut().take() {
      previous.abort();
    }
  }
}

thread_local! {
  // One running task per (future type, optional key).
  static LATEST: RefCell<HashMap<(TypeId, Option<u64>), PlatformAbortHandle>> =
    RefCell::new(HashMap::new());
}

/// Latest-wins for async work, with no `Slot` to declare.
///
/// Starting a future aborts the previous one of the same type, so an old response
/// never reaches its writes. Every `async fn` has its own future type, so
/// `select_user(..)` and `toggle_currency(..)` already queue separately.
/// Use `run_latest_by` to split one function into several queues (one per key).
///
/// ```
/// # extern crate lobo_core as lobo;
/// use std::rc::Rc;
/// use lobo::{RunLatest, Signal};
///
/// struct Store { user: Signal<u32> }
/// impl Store {
///   async fn select_user(self: Rc<Self>, id: u32) -> anyhow::Result<()> {
///     self.user.set(id);
///     Ok(())
///   }
/// }
///
/// let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
/// let local = tokio::task::LocalSet::new();
/// let store = Rc::new(Store { user: Signal::new(0) });
/// rt.block_on(local.run_until(async {
///   store.clone().select_user(1).run_latest();
///   store.clone().select_user(2).run_latest_by(2u32);
///   tokio::task::yield_now().await;
/// }));
/// assert_eq!(store.user.peek(), 2);
/// ```
pub trait RunLatest: Future<Output = anyhow::Result<()>> + Sized + 'static {
  fn run_latest(self) {
    start_latest::<Self>(self, None);
  }

  fn run_latest_by(self, key: impl Hash) {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    start_latest::<Self>(self, Some(hasher.finish()));
  }
}

impl<F: Future<Output = anyhow::Result<()>> + 'static> RunLatest for F {}

fn start_latest<F: Future<Output = anyhow::Result<()>> + 'static>(task: F, key: Option<u64>) {
  let abort = spawn_watched(task);
  // The borrow ends with this statement, before `abort` runs.
  let previous = LATEST.with(|m| m.borrow_mut().insert((TypeId::of::<F>(), key), abort));
  if let Some(previous) = previous {
    previous.abort();
  }
}

/// Reports the outcome of a spawned task. A task cancelled by `Slot::restart`
/// or by its owner's unmount is expected, so it is not reported.
#[cfg(not(target_arch = "wasm32"))]
fn watch(handle: PlatformJoinHandle<anyhow::Result<()>>) {
  tokio::task::spawn_local(async move {
    let errors = errors();
    match handle.await {
      Ok(Ok(())) => {}
      Ok(Err(e)) => {
        let msg = format!("{e:#}");
        log::error!("{msg}");
        push_error(&errors, msg);
      }
      Err(join) if join.is_cancelled() => {}
      Err(join) => {
        let msg = format!("task panicked: {join}");
        log::error!("{msg}");
        push_error(&errors, msg);
      }
    }
  });
}

/// Latest-wins guard. `start` hands out a ticket; only the newest one is current,
/// so a slow older request can't overwrite a newer result.
#[derive(Clone, Default)]
pub struct Latest(Rc<Cell<u64>>);

#[derive(Clone)]
pub struct Ticket {
  latest: Rc<Cell<u64>>,
  id: u64,
}

impl Latest {
  pub fn start(&self) -> Ticket {
    let id = self.0.get() + 1;
    self.0.set(id);
    Ticket { latest: self.0.clone(), id }
  }
}

impl Ticket {
  pub fn is_current(&self) -> bool {
    self.latest.get() == self.id
  }
}

fn push_error(errors: &Signal<Vec<String>>, msg: String) {
  let mut list = errors.get();
  list.push(msg);
  errors.set(list);
}

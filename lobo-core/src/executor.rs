//! Platform-independent UI-thread executor and background off-thread execution pool.
//!
//! - **Native**: a shared multi-thread Tokio runtime supplies background worker threads,
//!   timers, and IO drivers, while each UI thread owns a `LocalSet` for `!Send` UI tasks
//!   that touch `Signal`s directly. Polling `UiExecutor` never blocks the OS event loop
//!   and wakes the host whenever any timer, IO future, or `off_thread` task completes.
//! - **Web (`wasm32`)**: UI tasks run on the browser microtask queue via
//!   `wasm-bindgen-futures`, and `off_thread` yields / dispatches to a worker when configured.

#[cfg(not(target_arch = "wasm32"))]
mod native {
  use std::future::Future;
  use std::pin::Pin;
  use std::sync::{Arc, OnceLock};
  use std::task::{Context, Wake, Waker};

  use tokio::runtime::{Builder, Runtime};
  use tokio::task::LocalSet;

  static BG_RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();

  /// Returns the process-wide background multi-thread Tokio runtime.
  pub(crate) fn background_runtime() -> Result<&'static Runtime, String> {
    BG_RUNTIME
      .get_or_init(|| {
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4));
        Builder::new_multi_thread()
          .worker_threads(workers)
          .max_blocking_threads(8)
          .enable_all()
          .thread_name("lobo-worker")
          .build()
          .map_err(|e| format!("failed to create background Tokio runtime: {e}"))
      })
      .as_ref()
      .map_err(Clone::clone)
  }

  struct CallbackWake {
    cb: Arc<dyn Fn() + Send + Sync>,
  }

  impl Wake for CallbackWake {
    fn wake(self: Arc<Self>) {
      (self.cb)();
    }

    fn wake_by_ref(self: &Arc<Self>) {
      (self.cb)();
    }
  }

  /// UI-thread async executor driven by a host event loop (such as `winit` or an embedded host).
  pub struct UiExecutor {
    bg: &'static Runtime,
    local: Pin<Box<LocalSet>>,
    waker: Waker,
  }

  impl UiExecutor {
    /// Creates a UI executor that calls `wake` from any thread whenever a UI task becomes ready.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
      let bg = background_runtime()?;
      let waker = Waker::from(Arc::new(CallbackWake { cb: Arc::new(wake) }));
      Ok(UiExecutor { bg, local: Box::pin(LocalSet::new()), waker })
    }

    /// Runs `f` with the UI-thread async context entered so `spawn`, `run_async`,
    /// `Slot::restart`, and `run_latest` can be called synchronously.
    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
      let _rt = self.bg.enter();
      let _local = self.local.enter();
      f()
    }

    /// Polls all ready UI-thread tasks once without blocking.
    ///
    /// Registers the host wake callback whenever any local task remains pending, so timers,
    /// IO events, and `off_thread` completions automatically wake the host event loop.
    pub fn poll(&mut self) {
      let _rt = self.bg.enter();
      let mut cx = Context::from_waker(&self.waker);
      let _ = Future::poll(self.local.as_mut(), &mut cx);
    }
  }

  /// Aborts a background Tokio `JoinHandle` if the awaiting UI task is dropped (cancelled).
  struct AbortOnDrop<T>(Option<tokio::task::JoinHandle<T>>);

  impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
      if let Some(handle) = self.0.take() {
        handle.abort();
      }
    }
  }

  /// Runs CPU-bound or blocking `work` off the UI thread on the background worker pool
  /// and resolves its `Send` result back on the UI thread.
  ///
  /// If the awaiting UI task is cancelled (e.g. its owning `Provider` unmounts), the
  /// background handle is aborted and its result is discarded.
  pub async fn off_thread<F, T>(work: F) -> anyhow::Result<T>
  where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
  {
    let bg = background_runtime().map_err(anyhow::Error::msg)?;
    let mut guard = AbortOnDrop(Some(bg.spawn_blocking(work)));
    let handle = guard.0.as_mut().expect("handle present");
    let res = handle.await.map_err(|e| anyhow::anyhow!("off_thread task failed: {e}"))?;
    guard.0 = None;
    Ok(res)
  }

  /// Runs a `Send` async future off the UI thread on the background multi-thread runtime
  /// and resolves its result back on the UI thread.
  ///
  /// Dropping the returned future aborts the background task.
  pub async fn off_thread_async<F, T>(fut: F) -> anyhow::Result<T>
  where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
  {
    let bg = background_runtime().map_err(anyhow::Error::msg)?;
    let mut guard = AbortOnDrop(Some(bg.spawn(fut)));
    let handle = guard.0.as_mut().expect("handle present");
    let res = handle.await.map_err(|e| anyhow::anyhow!("off_thread_async task failed: {e}"))?;
    guard.0 = None;
    Ok(res)
  }
}

#[cfg(target_arch = "wasm32")]
mod web {
  use std::future::Future;
  use std::pin::Pin;
  use std::task::{Context, Poll};

  /// UI-thread async executor stub on `wasm32` (tasks run on the browser microtask queue).
  pub struct UiExecutor;

  impl UiExecutor {
    pub fn new(_wake: impl Fn() + Send + Sync + 'static) -> Result<Self, String> {
      Ok(UiExecutor)
    }

    pub fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
      f()
    }

    pub fn poll(&mut self) {}
  }

  /// Yields once to the browser event loop so the UI stays responsive between chunks.
  struct YieldOnce(bool);

  impl Future for YieldOnce {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
      if self.0 {
        Poll::Ready(())
      } else {
        self.0 = true;
        cx.waker().wake_by_ref();
        Poll::Pending
      }
    }
  }

  /// Runs `work` off the synchronous UI turn on `wasm32` (yielding to the browser event loop;
  /// when running with COOP/COEP + Web Workers, apps may also post jobs to a worker pool).
  pub async fn off_thread<F, T>(work: F) -> anyhow::Result<T>
  where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
  {
    YieldOnce(false).await;
    Ok(work())
  }

  /// Runs a `Send` async future on `wasm32` without blocking the current UI turn.
  pub async fn off_thread_async<F, T>(fut: F) -> anyhow::Result<T>
  where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
  {
    YieldOnce(false).await;
    Ok(fut.await)
  }
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::{UiExecutor, off_thread, off_thread_async};
#[cfg(target_arch = "wasm32")]
pub use web::{UiExecutor, off_thread, off_thread_async};

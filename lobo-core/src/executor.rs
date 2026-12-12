//! Platform-independent UI-thread executor and the background runtime behind [`crate::worker`].
//!
//! - **Native**: a shared multi-thread Tokio runtime supplies background worker threads,
//!   timers, and IO drivers, while each UI thread owns a `LocalSet` for `!Send` UI tasks
//!   that touch `Signal`s directly. Polling `UiExecutor` never blocks the OS event loop
//!   and wakes the host whenever any timer, IO future, or [`crate::worker`] task completes.
//! - **Web (`wasm32`)**: UI tasks run on the browser microtask queue via
//!   `wasm-bindgen-futures`; [`crate::worker`] work runs on the main thread.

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
    /// IO events, and `worker` completions automatically wake the host event loop.
    pub fn poll(&mut self) {
      let _rt = self.bg.enter();
      let mut cx = Context::from_waker(&self.waker);
      let _ = Future::poll(self.local.as_mut(), &mut cx);
    }
  }
}

#[cfg(target_arch = "wasm32")]
mod web {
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
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::UiExecutor;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use native::background_runtime;
#[cfg(target_arch = "wasm32")]
pub use web::UiExecutor;

//! Run work on the background worker pool and get its result back on the UI thread.
//!
//! Async I/O (HTTP, timers, async files) does not need a worker: `.await` it directly in a UI
//! task, which stays idle while it waits. Use [`run`] for CPU-heavy or blocking work, and
//! [`run_async`] for a future that does heavy work between its `.await`s.
//!
//! - **Native**: work runs on the process-wide multi-thread Tokio runtime (`lobo-worker`
//!   threads). If the awaiting UI task is cancelled (its `Provider` unmounts), the work is
//!   aborted and its result discarded.
//! - **Web (`wasm32`)**: there are no worker threads; the work runs on the main thread after
//!   yielding once to the browser event loop.

use std::future::Future;

/// Runs CPU-heavy or blocking `work` on a worker thread and returns its `Send` result to the
/// awaiting UI task.
///
/// ```ignore
/// let rows = lobo::worker::run(move || parse_rows(&bytes)).await?;
/// ```
pub async fn run<F, T>(work: F) -> anyhow::Result<T>
where
  F: FnOnce() -> T + Send + 'static,
  T: Send + 'static,
{
  #[cfg(not(target_arch = "wasm32"))]
  {
    let bg = crate::executor::background_runtime().map_err(anyhow::Error::msg)?;
    join(bg.spawn_blocking(work)).await
  }
  #[cfg(target_arch = "wasm32")]
  {
    YieldOnce(false).await;
    Ok(work())
  }
}

/// Runs a `Send` future on the worker runtime and returns its result to the awaiting UI task.
///
/// Plain async I/O does not need this; `.await` it in the UI task instead.
pub async fn run_async<F, T>(fut: F) -> anyhow::Result<T>
where
  F: Future<Output = T> + Send + 'static,
  T: Send + 'static,
{
  #[cfg(not(target_arch = "wasm32"))]
  {
    let bg = crate::executor::background_runtime().map_err(anyhow::Error::msg)?;
    join(bg.spawn(fut)).await
  }
  #[cfg(target_arch = "wasm32")]
  {
    YieldOnce(false).await;
    Ok(fut.await)
  }
}

/// Awaits a background task, aborting it if the awaiting UI task is dropped (cancelled).
#[cfg(not(target_arch = "wasm32"))]
async fn join<T>(handle: tokio::task::JoinHandle<T>) -> anyhow::Result<T> {
  struct AbortOnDrop<T>(Option<tokio::task::JoinHandle<T>>);

  impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
      if let Some(handle) = self.0.take() {
        handle.abort();
      }
    }
  }

  let mut guard = AbortOnDrop(Some(handle));
  let handle = guard.0.as_mut().expect("handle present");
  let res = handle.await.map_err(|e| anyhow::anyhow!("worker task failed: {e}"))?;
  guard.0 = None;
  Ok(res)
}

/// Yields once to the browser event loop so the UI stays responsive before the work runs.
#[cfg(target_arch = "wasm32")]
struct YieldOnce(bool);

#[cfg(target_arch = "wasm32")]
impl Future for YieldOnce {
  type Output = ();
  fn poll(
    mut self: std::pin::Pin<&mut Self>,
    cx: &mut std::task::Context<'_>,
  ) -> std::task::Poll<()> {
    if self.0 {
      std::task::Poll::Ready(())
    } else {
      self.0 = true;
      cx.waker().wake_by_ref();
      std::task::Poll::Pending
    }
  }
}

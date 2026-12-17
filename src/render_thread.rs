//! Dedicated off-UI-thread render worker with a bounded latest-wins frame mailbox.
//!
//! The UI thread produces owned [`Frame`]s and submits them without blocking; if the render
//! thread is still busy rasterizing frame `N`, submitting frame `N+2` replaces unconsumed
//! frame `N+1` in-place (latest-wins backpressure). Surface lifecycle changes (`Resize`,
//! `Suspend`, `Resume`, `RegisterFont`, `Shutdown`) travel over the same control queue,
//! and `Suspend` waits until the render thread has dropped the OS surface.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use web_time::Instant;

#[cfg(feature = "gpu")]
use lobo::Offset;
#[cfg(any(feature = "gpu", all(feature = "cpu", debug_assertions)))]
use lobo::PERF_OVERLAY_SIZE;
#[cfg(all(feature = "cpu", debug_assertions))]
use lobo::Rect;
use lobo::Renderer;
use lobo::{Frame, RenderTimings};

#[cfg(all(feature = "cpu", target_os = "macos"))]
use crate::present::MacPresenter;

/// Off-thread rendered `XRGB8` image ready to blit to `softbuffer` on non-macOS CPU targets.
#[cfg(all(feature = "cpu", not(target_os = "macos")))]
pub struct CpuBlitBuffer {
  pub width: u32,
  pub height: u32,
  pub pixels: Vec<u32>,
}

type InitAck = Arc<(Mutex<Option<Result<(), String>>>, Condvar)>;

/// Surface target handed to the render thread when creating or resuming a window.
pub struct SurfaceInit(SurfaceInitKind);

enum SurfaceInitKind {
  /// Window target (`Arc<winit::window::Window>` + optional main-thread-attached macOS presenter).
  Window {
    window: Arc<winit::window::Window>,
    logical_width: f32,
    logical_height: f32,
    scale: f32,
    /// The GPU renderer, built on the main thread: on macOS winit only hands out the
    /// window handle (which wgpu needs for its surface) there.
    #[cfg(feature = "gpu")]
    gpu: Result<Box<lobo_renderer_gpu::GpuRenderer>, String>,
    #[cfg(all(feature = "cpu", target_os = "macos"))]
    mac_presenter: Option<MacPresenter>,
  },
  /// Headless target (for tests and offscreen rendering without a window).
  #[cfg(feature = "cpu")]
  HeadlessCpu { logical_width: f32, logical_height: f32, scale: f32 },
}

impl SurfaceInit {
  /// Builds a window surface init on the main thread: the GPU renderer when the `gpu`
  /// feature is on, else (or when that fails) the macOS `CALayer` presenter for the CPU path.
  pub(crate) fn for_window(
    window: Arc<winit::window::Window>,
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  ) -> Result<Self, String> {
    #[cfg(feature = "gpu")]
    let gpu = lobo_renderer_gpu::GpuRenderer::for_window(
      window.clone(),
      logical_width,
      logical_height,
      scale,
    )
    .map(Box::new)
    .map_err(|e| e.to_string());
    // The presenter replaces the view's layer, so attach it only when the GPU did not take it.
    #[cfg(all(feature = "cpu", target_os = "macos"))]
    let mac_presenter = {
      #[cfg(feature = "gpu")]
      let need = gpu.is_err();
      #[cfg(not(feature = "gpu"))]
      let need = true;
      if need { Some(MacPresenter::new(&window)?) } else { None }
    };
    Ok(SurfaceInit(SurfaceInitKind::Window {
      window,
      logical_width,
      logical_height,
      scale,
      #[cfg(feature = "gpu")]
      gpu,
      #[cfg(all(feature = "cpu", target_os = "macos"))]
      mac_presenter,
    }))
  }

  /// Builds a headless CPU render-thread target for offscreen / integration tests.
  #[cfg(feature = "cpu")]
  pub fn headless_cpu(logical_width: f32, logical_height: f32, scale: f32) -> Self {
    SurfaceInit(SurfaceInitKind::HeadlessCpu { logical_width, logical_height, scale })
  }
}

enum ControlMsg {
  Resize {
    logical_width: f32,
    logical_height: f32,
    scale: f32,
  },
  RegisterFont(Arc<[u8]>),
  #[cfg(debug_assertions)]
  SetDamageFlash(bool),
  Suspend(Arc<(Mutex<bool>, Condvar)>),
  Resume(Box<SurfaceInit>, InitAck),
  Shutdown,
}

#[derive(Default)]
struct Mailbox {
  control: VecDeque<ControlMsg>,
  /// Bounded 1-slot latest-wins frame slot (writing replaces any unconsumed older frame).
  latest_frame: Option<Frame>,
  /// Latest perf HUD overlay state: `(show_overlay, optional_frame)`.
  latest_overlay: Option<(bool, Option<Frame>)>,
  /// Number of stale frames dropped by latest-wins overwrite (useful for telemetry/tests).
  dropped_frames: u64,
}

/// Callback invoked by the render thread when a frame needs host-side presentation
/// (e.g. non-macOS `softbuffer` blit or retry after an occluded surface).
pub type RenderNotify = Arc<dyn Fn() + Send + Sync>;

/// Handle to the dedicated render thread, owned by the UI/host shell.
pub struct RenderThread {
  shared: Arc<(Mutex<Mailbox>, Condvar)>,
  timings: Arc<Mutex<RenderTimings>>,
  #[cfg(all(feature = "cpu", not(target_os = "macos")))]
  cpu_blit: Arc<Mutex<Option<CpuBlitBuffer>>>,
  join: Option<JoinHandle<()>>,
  /// The host's own handle on the window, released only after the render thread has been
  /// joined. On macOS the last `winit::Window` must be dropped on the main thread (winit
  /// does it with a synchronous dispatch to it); if the render thread held the last one, it
  /// would wait for the main thread, which is waiting in `join`, and the app would hang on
  /// quit.
  window: Option<Arc<winit::window::Window>>,
}

impl RenderThread {
  /// Spawns the render thread and initializes its backend/surface synchronously so setup
  /// errors propagate cleanly to the caller instead of panicking on a background thread.
  pub fn spawn(
    init: SurfaceInit,
    notify_host: RenderNotify,
  ) -> Result<Self, Box<dyn std::error::Error>> {
    let window = match &init.0 {
      SurfaceInitKind::Window { window, .. } => Some(Arc::clone(window)),
      #[cfg(feature = "cpu")]
      SurfaceInitKind::HeadlessCpu { .. } => None,
    };
    let shared = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
    let timings = Arc::new(Mutex::new(RenderTimings::default()));
    #[cfg(all(feature = "cpu", not(target_os = "macos")))]
    let cpu_blit: Arc<Mutex<Option<CpuBlitBuffer>>> = Arc::new(Mutex::new(None));

    let ready: InitAck = Arc::new((Mutex::new(None), Condvar::new()));

    let t_shared = Arc::clone(&shared);
    let t_timings = Arc::clone(&timings);
    let t_ready = Arc::clone(&ready);
    #[cfg(all(feature = "cpu", not(target_os = "macos")))]
    let t_blit = Arc::clone(&cpu_blit);

    let join = std::thread::Builder::new().name("lobo-render".into()).spawn(move || {
      let mut backend = match RenderBackend::create(init) {
        Ok(b) => {
          signal_result(&t_ready, Ok(()));
          Some(b)
        }
        Err(err) => {
          signal_result(&t_ready, Err(err));
          return;
        }
      };

      let mut show_overlay = false;
      #[cfg(all(feature = "cpu", debug_assertions))]
      let mut damage_flash_enabled = false;
      let mut present_needed = false;
      let mut idle_trim_at: Option<Instant> = None;

      loop {
        let (ctrl, frame, overlay, timed_out_idle) = {
          let (lock, cv) = &*t_shared;
          let mut mb = lock.lock().expect("render mailbox lock");
          let mut timed_out = false;
          loop {
            let has_work = !mb.control.is_empty()
              || mb.latest_frame.is_some()
              || mb.latest_overlay.is_some()
              || present_needed;
            if has_work {
              break;
            }
            if let Some(deadline) = idle_trim_at {
              let remaining = deadline.saturating_duration_since(Instant::now());
              if remaining.is_zero() {
                timed_out = true;
                break;
              }
              let (next_mb, res) =
                cv.wait_timeout(mb, remaining).expect("render mailbox wait_timeout");
              mb = next_mb;
              if res.timed_out() {
                timed_out = true;
                break;
              }
            } else {
              mb = cv.wait(mb).expect("render mailbox condvar");
            }
          }
          (mb.control.pop_front(), mb.latest_frame.take(), mb.latest_overlay.take(), timed_out)
        };

        if timed_out_idle
          && ctrl.is_none()
          && frame.is_none()
          && overlay.is_none()
          && !present_needed
        {
          idle_trim_at = None;
          if !show_overlay && let Some(b) = &mut backend {
            b.trim_idle();
          }
          continue;
        }

        if let Some(msg) = ctrl {
          match msg {
            ControlMsg::Shutdown => break,
            ControlMsg::Resize { logical_width, logical_height, scale } => {
              if let Some(b) = &mut backend {
                b.resize(logical_width, logical_height, scale);
              }
            }
            ControlMsg::RegisterFont(data) => {
              if let Some(b) = &mut backend {
                b.register_font(data.to_vec());
              }
            }
            #[cfg(debug_assertions)]
            ControlMsg::SetDamageFlash(on) => {
              #[cfg(feature = "cpu")]
              {
                damage_flash_enabled = on;
              }
              #[cfg(not(feature = "cpu"))]
              let _ = on;
              present_needed = true;
            }
            ControlMsg::Suspend(ack) => {
              // Drop the OS surface BEFORE acknowledging so the OS can safely destroy it.
              backend = None;
              present_needed = false;
              idle_trim_at = None;
              let (lock, cv) = &*ack;
              *lock.lock().expect("suspend ack lock") = true;
              cv.notify_all();
            }
            ControlMsg::Resume(new_init, ack) => match RenderBackend::create(*new_init) {
              Ok(b) => {
                backend = Some(b);
                present_needed = true;
                idle_trim_at = None;
                signal_result(&ack, Ok(()));
              }
              Err(err) => {
                signal_result(&ack, Err(err));
              }
            },
          }
        }

        if let Some((show, ov_frame)) = overlay {
          let vis_changed = show_overlay != show;
          show_overlay = show;
          if let (Some(b), Some(f)) = (&mut backend, ov_frame) {
            b.draw_overlay(&f);
            present_needed = true;
          } else if vis_changed {
            present_needed = true;
          }
        }

        let mut raster_ms = 0.0f32;
        let mut frame_seq = 0u64;
        if let (Some(b), Some(f)) = (&mut backend, frame) {
          let t0 = Instant::now();
          b.resize(f.size.width, f.size.height, f.scale);
          b.draw_main(&f);
          #[cfg(all(feature = "cpu", debug_assertions))]
          b.record_damage(f.damage, damage_flash_enabled);
          raster_ms = t0.elapsed().as_secs_f32() * 1000.0;
          frame_seq = f.seq;
          present_needed = true;
        }

        if present_needed && let Some(b) = &mut backend {
          let t_present = Instant::now();
          #[cfg(all(feature = "cpu", not(target_os = "macos")))]
          let (presented, keep_flashing) = b.present(
            show_overlay,
            #[cfg(debug_assertions)]
            damage_flash_enabled,
            &t_blit,
            &notify_host,
          );
          #[cfg(not(all(feature = "cpu", not(target_os = "macos"))))]
          let (presented, keep_flashing) = b.present(
            show_overlay,
            #[cfg(all(feature = "cpu", debug_assertions))]
            damage_flash_enabled,
          );
          let present_ms = t_present.elapsed().as_secs_f32() * 1000.0;
          if let Ok(mut tm) = t_timings.lock() {
            if frame_seq > 0 {
              tm.raster_ms = raster_ms;
              tm.seq = frame_seq;
            }
            tm.present_ms = present_ms;
          }
          present_needed = !presented || keep_flashing;
          idle_trim_at = if !present_needed && !show_overlay {
            Some(Instant::now() + Duration::from_secs(2))
          } else {
            None
          };
          if !presented || keep_flashing {
            notify_host();
            // Yield briefly before retrying an occluded swapchain or animating damage flash.
            std::thread::sleep(std::time::Duration::from_millis(8));
          }
        }
      }
    })?;

    let (lock, cv) = &*ready;
    let mut guard = lock.lock().expect("render init lock");
    while guard.is_none() {
      guard = cv.wait(guard).expect("render init wait");
    }
    match guard.take().expect("render init result") {
      Ok(()) => Ok(RenderThread {
        shared,
        timings,
        #[cfg(all(feature = "cpu", not(target_os = "macos")))]
        cpu_blit,
        join: Some(join),
        window,
      }),
      Err(err) => {
        let _ = join.join();
        Err(err.into())
      }
    }
  }

  /// Submits an owned [`Frame`] to the render thread without blocking (latest-wins).
  pub fn submit_frame(&self, frame: Frame) {
    let (lock, cv) = &*self.shared;
    let mut mb = lock.lock().expect("render mailbox lock");
    if mb.latest_frame.replace(frame).is_some() {
      mb.dropped_frames += 1;
    }
    cv.notify_one();
  }

  /// Submits the debug perf overlay visibility and optional [`Frame`].
  pub fn submit_overlay(&self, show: bool, frame: Option<Frame>) {
    let (lock, cv) = &*self.shared;
    let mut mb = lock.lock().expect("render mailbox lock");
    mb.latest_overlay = Some((show, frame));
    cv.notify_one();
  }

  /// Sends a resize + scale change to the render thread.
  pub fn resize(&self, logical_width: f32, logical_height: f32, scale: f32) {
    let (lock, cv) = &*self.shared;
    let mut mb = lock.lock().expect("render mailbox lock");
    mb.control.push_back(ControlMsg::Resize { logical_width, logical_height, scale });
    cv.notify_one();
  }

  /// Registers a custom font with the render thread's backend.
  pub fn register_font(&self, data: Arc<[u8]>) {
    let (lock, cv) = &*self.shared;
    let mut mb = lock.lock().expect("render mailbox lock");
    mb.control.push_back(ControlMsg::RegisterFont(data));
    cv.notify_one();
  }

  /// Toggles the debug damage-flash overlay on the render thread.
  #[cfg(debug_assertions)]
  pub fn set_damage_flash(&self, enabled: bool) {
    let (lock, cv) = &*self.shared;
    let mut mb = lock.lock().expect("render mailbox lock");
    mb.control.push_back(ControlMsg::SetDamageFlash(enabled));
    cv.notify_one();
  }

  /// Synchronously drops the render thread's surface (e.g. on mobile `suspended`) so the OS
  /// never destroys a native surface that is still in use.
  pub fn suspend(&self) {
    let ack = Arc::new((Mutex::new(false), Condvar::new()));
    {
      let (lock, cv) = &*self.shared;
      let mut mb = lock.lock().expect("render mailbox lock");
      mb.latest_frame = None;
      mb.control.push_back(ControlMsg::Suspend(Arc::clone(&ack)));
      cv.notify_one();
    }
    let (lock, cv) = &*ack;
    let mut done = lock.lock().expect("suspend wait lock");
    while !*done {
      done = cv.wait(done).expect("suspend wait condvar");
    }
  }

  /// Synchronously recreates the render thread's surface after `suspend`.
  pub fn resume(&self, init: SurfaceInit) -> Result<(), String> {
    let ack = Arc::new((Mutex::new(None), Condvar::new()));
    {
      let (lock, cv) = &*self.shared;
      let mut mb = lock.lock().expect("render mailbox lock");
      mb.control.push_back(ControlMsg::Resume(Box::new(init), Arc::clone(&ack)));
      cv.notify_one();
    }
    let (lock, cv) = &*ack;
    let mut res = lock.lock().expect("resume wait lock");
    while res.is_none() {
      res = cv.wait(res).expect("resume wait condvar");
    }
    res.take().expect("resume result")
  }

  /// Returns the latest render-thread timings (`raster_ms`, `present_ms`, `seq`).
  pub fn latest_timings(&self) -> RenderTimings {
    self.timings.lock().map(|t| *t).unwrap_or_default()
  }

  /// Returns how many stale intermediate frames were dropped via latest-wins backpressure.
  pub fn dropped_frames(&self) -> u64 {
    self.shared.0.lock().map(|m| m.dropped_frames).unwrap_or(0)
  }

  /// Takes the latest CPU-rasterized XRGB8 buffer for `softbuffer` presentation (non-macOS CPU).
  #[cfg(all(feature = "cpu", not(target_os = "macos")))]
  pub fn take_cpu_blit(&self) -> Option<CpuBlitBuffer> {
    self.cpu_blit.lock().ok().and_then(|mut slot| slot.take())
  }
}

impl Drop for RenderThread {
  fn drop(&mut self) {
    {
      let (lock, cv) = &*self.shared;
      if let Ok(mut mb) = lock.lock() {
        mb.control.push_back(ControlMsg::Shutdown);
        cv.notify_all();
      }
    }
    if let Some(join) = self.join.take() {
      let _ = join.join();
    }
    // Now the render thread has dropped its handles: this one is the last, on this thread.
    drop(self.window.take());
  }
}

fn signal_result(ready: &InitAck, res: Result<(), String>) {
  let (lock, cv) = &**ready;
  *lock.lock().expect("signal result lock") = Some(res);
  cv.notify_all();
}

// ---------------------------------------------------------------------------
// RenderBackend (owned strictly by the render thread)
// ---------------------------------------------------------------------------

enum RenderBackend {
  #[cfg(feature = "gpu")]
  Gpu(Box<GpuState>),
  #[cfg(feature = "cpu")]
  Cpu(Box<CpuState>),
}

#[cfg(feature = "gpu")]
struct GpuState {
  renderer: lobo_renderer_gpu::GpuRenderer,
  #[cfg(debug_assertions)]
  perf_renderer: lobo_renderer_gpu::GpuRenderer,
}

#[cfg(feature = "cpu")]
struct CpuState {
  renderer: lobo_renderer_cpu::PixmapRenderer,
  #[cfg(debug_assertions)]
  perf_renderer: lobo_renderer_cpu::PixmapRenderer,
  #[cfg(debug_assertions)]
  damage_flashes: Vec<(Rect, Instant)>,
  #[cfg(target_os = "macos")]
  presenter: Option<MacPresenter>,
}

impl RenderBackend {
  fn create(init: SurfaceInit) -> Result<Self, String> {
    match init.0 {
      SurfaceInitKind::Window {
        window,
        logical_width,
        logical_height,
        scale,
        #[cfg(feature = "gpu")]
        gpu,
        #[cfg(all(feature = "cpu", target_os = "macos"))]
        mac_presenter,
      } => {
        #[cfg(feature = "gpu")]
        {
          let _ = window;
          // Without `cpu` there is no fallback that needs the size.
          #[cfg(not(feature = "cpu"))]
          let _ = (logical_width, logical_height, scale);
          match gpu {
            Ok(renderer) => {
              #[cfg(debug_assertions)]
              let perf_renderer =
                renderer.overlay(PERF_OVERLAY_SIZE.width, PERF_OVERLAY_SIZE.height);
              Ok(RenderBackend::Gpu(Box::new(GpuState {
                renderer: *renderer,
                #[cfg(debug_assertions)]
                perf_renderer,
              })))
            }
            Err(gpu_err) => {
              #[cfg(feature = "cpu")]
              {
                log::warn!("GPU init failed ({gpu_err}); falling back to CPU renderer");
                Ok(RenderBackend::Cpu(Box::new(CpuState::new(
                  logical_width,
                  logical_height,
                  scale,
                  #[cfg(target_os = "macos")]
                  mac_presenter,
                ))))
              }
              #[cfg(not(feature = "cpu"))]
              Err(format!("GPU surface initialization failed: {gpu_err}"))
            }
          }
        }
        #[cfg(all(feature = "cpu", not(feature = "gpu")))]
        {
          let _ = window;
          Ok(RenderBackend::Cpu(Box::new(CpuState::new(
            logical_width,
            logical_height,
            scale,
            #[cfg(target_os = "macos")]
            mac_presenter,
          ))))
        }
      }
      #[cfg(feature = "cpu")]
      SurfaceInitKind::HeadlessCpu { logical_width, logical_height, scale } => {
        Ok(RenderBackend::Cpu(Box::new(CpuState::new(
          logical_width,
          logical_height,
          scale,
          #[cfg(target_os = "macos")]
          None,
        ))))
      }
    }
  }

  fn resize(&mut self, logical_width: f32, logical_height: f32, scale: f32) {
    match self {
      #[cfg(feature = "gpu")]
      RenderBackend::Gpu(g) => {
        g.renderer.resize_with_scale(logical_width, logical_height, scale);
        #[cfg(debug_assertions)]
        g.perf_renderer.resize_with_scale(PERF_OVERLAY_SIZE.width, PERF_OVERLAY_SIZE.height, scale);
      }
      #[cfg(feature = "cpu")]
      RenderBackend::Cpu(c) => {
        c.renderer.resize_with_scale(logical_width, logical_height, scale);
        #[cfg(debug_assertions)]
        c.perf_renderer.resize_with_scale(PERF_OVERLAY_SIZE.width, PERF_OVERLAY_SIZE.height, scale);
      }
    }
  }

  fn register_font(&mut self, data: Vec<u8>) {
    match self {
      #[cfg(feature = "gpu")]
      RenderBackend::Gpu(g) => g.renderer.register_font(data),
      #[cfg(feature = "cpu")]
      RenderBackend::Cpu(c) => c.renderer.register_font(data),
    }
  }

  fn draw_main(&mut self, frame: &Frame) {
    match self {
      #[cfg(feature = "gpu")]
      RenderBackend::Gpu(g) => g.renderer.draw_batch(frame.damage, &frame.cmds),
      #[cfg(feature = "cpu")]
      RenderBackend::Cpu(c) => c.draw_main(frame),
    }
  }

  fn draw_overlay(&mut self, frame: &Frame) {
    #[cfg(debug_assertions)]
    match self {
      #[cfg(feature = "gpu")]
      RenderBackend::Gpu(g) => g.perf_renderer.draw_batch(frame.damage, &frame.cmds),
      #[cfg(feature = "cpu")]
      RenderBackend::Cpu(c) => c.perf_renderer.draw_batch(frame.damage, &frame.cmds),
    }
    #[cfg(not(debug_assertions))]
    let _ = frame;
  }

  #[cfg(all(feature = "cpu", debug_assertions))]
  #[allow(irrefutable_let_patterns)]
  fn record_damage(&mut self, damage: Rect, enabled: bool) {
    if let RenderBackend::Cpu(c) = self {
      if enabled {
        if c.damage_flashes.len() >= 16 {
          c.damage_flashes.remove(0);
        }
        c.damage_flashes.push((damage, Instant::now()));
      } else {
        c.damage_flashes.clear();
      }
    }
  }

  fn trim_idle(&mut self) {
    match self {
      #[cfg(feature = "gpu")]
      RenderBackend::Gpu(_) => {}
      #[cfg(feature = "cpu")]
      RenderBackend::Cpu(c) => c.trim_idle(),
    }
  }

  fn present(
    &mut self,
    show_overlay: bool,
    #[cfg(all(feature = "cpu", debug_assertions))] damage_flash: bool,
    #[cfg(all(feature = "cpu", not(target_os = "macos")))] blit_slot: &Arc<
      Mutex<Option<CpuBlitBuffer>>,
    >,
    #[cfg(all(feature = "cpu", not(target_os = "macos")))] notify_host: &RenderNotify,
  ) -> (bool, bool) {
    match self {
      #[cfg(feature = "gpu")]
      RenderBackend::Gpu(g) => {
        #[cfg(debug_assertions)]
        if show_overlay {
          let x = (g.renderer.size().width - PERF_OVERLAY_SIZE.width - 16.0).max(0.0);
          return (g.renderer.present(&[(&g.perf_renderer, Offset::new(x, 72.0))]), false);
        }
        #[cfg(not(debug_assertions))]
        let _ = show_overlay;
        (g.renderer.present(&[]), false)
      }
      #[cfg(feature = "cpu")]
      RenderBackend::Cpu(c) => {
        #[cfg(target_os = "macos")]
        {
          let keep = c.present_macos(
            show_overlay,
            #[cfg(debug_assertions)]
            damage_flash,
          );
          (true, keep)
        }
        #[cfg(not(target_os = "macos"))]
        {
          let (buf, keep) = c.build_xrgb8(
            show_overlay,
            #[cfg(debug_assertions)]
            damage_flash,
          );
          if let Ok(mut slot) = blit_slot.lock() {
            *slot = Some(buf);
          }
          notify_host();
          (true, keep)
        }
      }
    }
  }
}

#[cfg(feature = "cpu")]
impl CpuState {
  #[cfg(debug_assertions)]
  const DAMAGE_FLASH_DURATION: Duration = Duration::from_millis(400);

  fn new(
    logical_width: f32,
    logical_height: f32,
    scale: f32,
    #[cfg(target_os = "macos")] presenter: Option<MacPresenter>,
  ) -> Self {
    let renderer =
      lobo_renderer_cpu::PixmapRenderer::with_scale(logical_width, logical_height, scale);
    #[cfg(debug_assertions)]
    let perf_renderer = renderer.new_overlay(PERF_OVERLAY_SIZE.width, PERF_OVERLAY_SIZE.height);
    CpuState {
      renderer,
      #[cfg(debug_assertions)]
      perf_renderer,
      #[cfg(debug_assertions)]
      damage_flashes: Vec::new(),
      #[cfg(target_os = "macos")]
      presenter,
    }
  }

  fn draw_main(&mut self, frame: &Frame) {
    #[cfg(target_os = "macos")]
    if self.renderer.is_canvas_released()
      && !self.renderer.is_full_damage(frame.damage)
      && let Some(presenter) = &self.presenter
    {
      let w = usize::from(self.renderer.width());
      let h = usize::from(self.renderer.height());
      let renderer = &mut self.renderer;
      let _ = presenter.read_front_bgra8(w, h, |src, stride| {
        renderer.restore_canvas_from_bgra8(src, stride);
      });
    }
    self.renderer.draw_batch(frame.damage, &frame.cmds);
  }

  fn trim_idle(&mut self) {
    self.renderer.release_images();
    #[cfg(target_os = "macos")]
    if let Some(presenter) = &mut self.presenter {
      let w = usize::from(self.renderer.width());
      let h = usize::from(self.renderer.height());
      #[cfg(debug_assertions)]
      let clean = self.damage_flashes.is_empty();
      #[cfg(not(debug_assertions))]
      let clean = true;
      if clean && presenter.has_front(w, h) {
        self.renderer.release_canvas();
      }
      presenter.trim_idle();
    }
  }

  #[cfg(target_os = "macos")]
  fn present_macos(
    &mut self,
    show_overlay: bool,
    #[cfg(debug_assertions)] damage_flash: bool,
  ) -> bool {
    let Some(presenter) = &mut self.presenter else {
      return false;
    };
    let dst_w = usize::from(self.renderer.width());
    let dst_h = usize::from(self.renderer.height());
    let scale = self.renderer.scale();
    // If canvas was released while idle and an overlay/damage toggle arrives without a new main
    // frame (e.g. pressing F3 to enable the perf HUD), rehydrate from the clean front IOSurface.
    if self.renderer.is_canvas_released() {
      if !show_overlay {
        return false;
      }
      let renderer = &mut self.renderer;
      if !presenter.read_front_bgra8(dst_w, dst_h, |src, stride| {
        renderer.restore_canvas_from_bgra8(src, stride);
      }) {
        return false;
      }
    }
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut keep_flashing = false;
    presenter.present_bgra8(dst_w, dst_h, f64::from(scale), |buf, stride| {
      self.renderer.copy_bgra8_to(buf, stride);
      #[cfg(debug_assertions)]
      {
        if damage_flash && !self.damage_flashes.is_empty() {
          let now = Instant::now();
          self.damage_flashes.retain(|(_, t)| now.duration_since(*t) < Self::DAMAGE_FLASH_DURATION);
          for &(rect, started) in &self.damage_flashes {
            let frac = 1.0
              - (now.duration_since(started).as_secs_f32()
                / Self::DAMAGE_FLASH_DURATION.as_secs_f32())
              .clamp(0.0, 1.0);
            draw_damage_flash_bgra8(buf, dst_w, dst_h, stride, rect, scale, frac);
          }
          keep_flashing = !self.damage_flashes.is_empty();
        } else {
          self.damage_flashes.clear();
        }
        if show_overlay {
          let ox = dst_w.saturating_sub(
            usize::from(self.perf_renderer.width()) + (16.0 * scale).round() as usize,
          );
          let oy = (72.0 * scale).round() as usize;
          self.perf_renderer.blit_overlay_to_bgra8(buf, dst_w, dst_h, stride, ox, oy);
        }
      }
      #[cfg(not(debug_assertions))]
      let _ = show_overlay;
    });
    keep_flashing
  }

  #[cfg(not(target_os = "macos"))]
  fn build_xrgb8(
    &mut self,
    show_overlay: bool,
    #[cfg(debug_assertions)] damage_flash: bool,
  ) -> (CpuBlitBuffer, bool) {
    let dst_w = usize::from(self.renderer.width());
    let dst_h = usize::from(self.renderer.height());
    let mut pixels = vec![0u32; dst_w * dst_h];
    self.renderer.copy_to_xrgb8(&mut pixels);
    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut keep_flashing = false;
    #[cfg(debug_assertions)]
    {
      let scale = self.renderer.scale();
      if damage_flash && !self.damage_flashes.is_empty() {
        let now = Instant::now();
        self.damage_flashes.retain(|(_, t)| now.duration_since(*t) < Self::DAMAGE_FLASH_DURATION);
        for &(rect, started) in &self.damage_flashes {
          let frac = 1.0
            - (now.duration_since(started).as_secs_f32()
              / Self::DAMAGE_FLASH_DURATION.as_secs_f32())
            .clamp(0.0, 1.0);
          draw_damage_flash_xrgb8(&mut pixels, dst_w, dst_h, rect, scale, frac);
        }
        keep_flashing = !self.damage_flashes.is_empty();
      } else {
        self.damage_flashes.clear();
      }
      if show_overlay {
        let ox = dst_w.saturating_sub(
          usize::from(self.perf_renderer.width()) + (16.0 * scale).round() as usize,
        );
        let oy = (72.0 * scale).round() as usize;
        self.perf_renderer.blit_overlay_to_xrgb8(&mut pixels, dst_w, dst_h, ox, oy);
      }
    }
    #[cfg(not(debug_assertions))]
    let _ = show_overlay;
    (CpuBlitBuffer { width: dst_w as u32, height: dst_h as u32, pixels }, keep_flashing)
  }
}

#[cfg(all(feature = "cpu", debug_assertions, target_os = "macos"))]
fn draw_damage_flash_bgra8(
  dst: &mut [u8],
  dst_w: usize,
  dst_h: usize,
  dst_stride: usize,
  rect: Rect,
  scale: f32,
  alpha_scale: f32,
) {
  let x0 = ((rect.x * scale).floor() as isize).clamp(0, dst_w as isize) as usize;
  let y0 = ((rect.y * scale).floor() as isize).clamp(0, dst_h as isize) as usize;
  let x1 = ((rect.right() * scale).ceil() as isize).clamp(0, dst_w as isize) as usize;
  let y1 = ((rect.bottom() * scale).ceil() as isize).clamp(0, dst_h as isize) as usize;
  if x1 <= x0 || y1 <= y0 {
    return;
  }
  let border = (2.0 * scale).round().max(1.0) as usize;
  let fill_a = (36.0 * alpha_scale).round() as u16;
  let border_a = (220.0 * alpha_scale).round() as u16;
  let (sr, sg, sb) = (244u16, 63u16, 94u16);
  for y in y0..y1 {
    let on_v_edge = y < y0 + border || y + border >= y1;
    let row_start = y * dst_stride + x0 * 4;
    let row_end = row_start + (x1 - x0) * 4;
    if row_end > dst.len() {
      break;
    }
    let row = &mut dst[row_start..row_end];
    for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
      let abs_x = x0 + x;
      let on_edge = on_v_edge || abs_x < x0 + border || abs_x + border >= x1;
      let a = if on_edge { border_a } else { fill_a };
      if a == 0 {
        continue;
      }
      let inv = 255 - a;
      px[0] = ((sb * a + u16::from(px[0]) * inv) / 255) as u8;
      px[1] = ((sg * a + u16::from(px[1]) * inv) / 255) as u8;
      px[2] = ((sr * a + u16::from(px[2]) * inv) / 255) as u8;
      px[3] = 255;
    }
  }
}

#[cfg(all(feature = "cpu", debug_assertions, not(target_os = "macos")))]
fn draw_damage_flash_xrgb8(
  dst: &mut [u32],
  dst_w: usize,
  dst_h: usize,
  rect: Rect,
  scale: f32,
  alpha_scale: f32,
) {
  let x0 = ((rect.x * scale).floor() as isize).clamp(0, dst_w as isize) as usize;
  let y0 = ((rect.y * scale).floor() as isize).clamp(0, dst_h as isize) as usize;
  let x1 = ((rect.right() * scale).ceil() as isize).clamp(0, dst_w as isize) as usize;
  let y1 = ((rect.bottom() * scale).ceil() as isize).clamp(0, dst_h as isize) as usize;
  if x1 <= x0 || y1 <= y0 {
    return;
  }
  let border = (2.0 * scale).round().max(1.0) as usize;
  let fill_a = (36.0 * alpha_scale).round() as u32;
  let border_a = (220.0 * alpha_scale).round() as u32;
  let (sr, sg, sb) = (244u32, 63u32, 94u32);
  for y in y0..y1 {
    let on_v_edge = y < y0 + border || y + border >= y1;
    let row = &mut dst[y * dst_w..(y + 1) * dst_w];
    for (x, px) in row[x0..x1].iter_mut().enumerate() {
      let abs_x = x0 + x;
      let on_edge = on_v_edge || abs_x < x0 + border || abs_x + border >= x1;
      let a = if on_edge { border_a } else { fill_a };
      if a == 0 {
        continue;
      }
      let inv = 255 - a;
      let bg = *px;
      let dr = (bg >> 16) & 0xFF;
      let dg = (bg >> 8) & 0xFF;
      let db = bg & 0xFF;
      let r = (sr * a + dr * inv) / 255;
      let g = (sg * a + dg * inv) / 255;
      let b = (sb * a + db * inv) / 255;
      *px = (r << 16) | (g << 8) | b;
    }
  }
}

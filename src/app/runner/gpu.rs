//! GPU window surface: a `GpuRenderer` drawing into the window through `wgpu`, with the perf
//! HUD as an overlay canvas on the same device. Damage flashes (`F4`) are CPU-only.

use std::sync::Arc;

use renderer_gpu::GpuRenderer;
use winit::window::Window;

use crate::Rect;
#[cfg(debug_assertions)]
use crate::{Offset, PERF_OVERLAY_SIZE, Renderer};

pub(super) struct Surface {
  pub(super) renderer: GpuRenderer,
  #[cfg(debug_assertions)]
  pub(super) perf_renderer: GpuRenderer,
}

impl Surface {
  /// Creates the renderer at the default window size; `sync_size` fits it to the window.
  pub(super) fn new(window: &Arc<Window>) -> Self {
    let renderer =
      GpuRenderer::for_window(window.clone(), 1280.0, 720.0, 1.0).expect("wgpu renderer");
    Surface {
      #[cfg(debug_assertions)]
      perf_renderer: renderer.overlay(PERF_OVERLAY_SIZE.width, PERF_OVERLAY_SIZE.height),
      renderer,
    }
  }

  /// The canvas persists between frames, so only new damage needs a present.
  pub(super) fn track_damage(&mut self, _damage: Option<Rect>) -> bool {
    false
  }

  /// Returns `false` when the window took no frame; the runner retries next frame.
  pub(super) fn present(&mut self, window: &Window, show_overlay: bool) -> bool {
    window.pre_present_notify();
    #[cfg(debug_assertions)]
    if show_overlay {
      // Same spot as the CPU HUD: 16 px from the right edge, 72 px from the top.
      let x = (self.renderer.size().width - PERF_OVERLAY_SIZE.width - 16.0).max(0.0);
      return self.renderer.present(&[(&self.perf_renderer, Offset::new(x, 72.0))]);
    }
    #[cfg(not(debug_assertions))]
    let _ = show_overlay;
    self.renderer.present(&[])
  }
}

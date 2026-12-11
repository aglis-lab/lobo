//! CPU window surface: `PixmapRenderer` frames copied to an `IOSurface` layer on macOS
//! (`MacPresenter`) or a `softbuffer` surface elsewhere, plus the debug damage flashes.

#[cfg(not(target_os = "macos"))]
use std::num::NonZeroU32;
use std::sync::Arc;
#[cfg(debug_assertions)]
use std::time::{Duration, Instant};

use renderer_cpu::PixmapRenderer;
#[cfg(not(target_os = "macos"))]
use softbuffer::{Context as SbContext, Surface as SbSurface};
use winit::window::Window;

#[cfg(debug_assertions)]
use crate::PERF_OVERLAY_SIZE;
use crate::Rect;
#[cfg(debug_assertions)]
use crate::app::is_show_damage_enabled;
#[cfg(target_os = "macos")]
use crate::present::MacPresenter;

pub(super) struct Surface {
  pub(super) renderer: PixmapRenderer,
  #[cfg(debug_assertions)]
  pub(super) perf_renderer: PixmapRenderer,
  #[cfg(debug_assertions)]
  damage_flashes: Vec<(Rect, Instant)>,
  #[cfg(target_os = "macos")]
  presenter: MacPresenter,
  #[cfg(not(target_os = "macos"))]
  _sb_context: SbContext<Arc<Window>>,
  #[cfg(not(target_os = "macos"))]
  surface: SbSurface<Arc<Window>, Arc<Window>>,
  #[cfg(not(target_os = "macos"))]
  surface_size: Option<(u32, u32)>,
}

impl Surface {
  #[cfg(debug_assertions)]
  const DAMAGE_FLASH_DURATION: Duration = Duration::from_millis(400);

  pub(super) fn new(window: &Arc<Window>) -> Self {
    #[cfg(not(target_os = "macos"))]
    let sb_context = SbContext::new(window.clone()).expect("softbuffer context");
    Surface {
      renderer: PixmapRenderer::hd720(),
      #[cfg(debug_assertions)]
      perf_renderer: PixmapRenderer::with_scale(
        PERF_OVERLAY_SIZE.width,
        PERF_OVERLAY_SIZE.height,
        1.0,
      ),
      #[cfg(debug_assertions)]
      damage_flashes: Vec::new(),
      #[cfg(target_os = "macos")]
      presenter: MacPresenter::new(window).expect("macOS CALayer presenter"),
      #[cfg(not(target_os = "macos"))]
      surface: SbSurface::new(&sb_context, window.clone()).expect("softbuffer surface"),
      #[cfg(not(target_os = "macos"))]
      _sb_context: sb_context,
      #[cfg(not(target_os = "macos"))]
      surface_size: None,
    }
  }

  /// Records this frame's `damage` for the debug damage flashes (`F4`). Returns whether the
  /// window must be presented even without new damage: flashes still fading out, or a
  /// `softbuffer` resize that has not happened yet.
  pub(super) fn track_damage(&mut self, damage: Option<Rect>) -> bool {
    #[cfg(debug_assertions)]
    let flashing = if is_show_damage_enabled() {
      if let Some(rect) = damage {
        if self.damage_flashes.len() >= 16 {
          self.damage_flashes.remove(0);
        }
        self.damage_flashes.push((rect, Instant::now()));
      }
      !self.damage_flashes.is_empty()
    } else {
      self.damage_flashes.clear();
      false
    };
    #[cfg(not(debug_assertions))]
    let flashing = {
      let _ = damage;
      false
    };
    #[cfg(target_os = "macos")]
    let stale = false;
    #[cfg(not(target_os = "macos"))]
    let stale = self.surface_size
      != Some((u32::from(self.renderer.width()), u32::from(self.renderer.height())));
    flashing || stale
  }

  /// Always `true`: the CPU presenters never refuse a frame.
  #[cfg(target_os = "macos")]
  pub(super) fn present(&mut self, window: &Window, show_overlay: bool) -> bool {
    let dst_w = usize::from(self.renderer.width());
    let dst_h = usize::from(self.renderer.height());
    let scale = self.renderer.scale();
    window.pre_present_notify();
    self.presenter.present_bgra8(dst_w, dst_h, f64::from(scale), |buf, stride| {
      self.renderer.copy_bgra8_to(buf, stride);
      #[cfg(debug_assertions)]
      {
        if is_show_damage_enabled() && !self.damage_flashes.is_empty() {
          let now = Instant::now();
          self.damage_flashes.retain(|(_, t)| now.duration_since(*t) < Self::DAMAGE_FLASH_DURATION);
          for &(rect, started) in &self.damage_flashes {
            let frac = 1.0
              - (now.duration_since(started).as_secs_f32()
                / Self::DAMAGE_FLASH_DURATION.as_secs_f32())
              .clamp(0.0, 1.0);
            draw_damage_flash_bgra8(buf, dst_w, dst_h, stride, rect, scale, frac);
          }
          if !self.damage_flashes.is_empty() {
            crate::anim::request_frame();
          }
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
    true
  }

  #[cfg(not(target_os = "macos"))]
  pub(super) fn present(&mut self, window: &Window, show_overlay: bool) -> bool {
    let w = NonZeroU32::new(u32::from(self.renderer.width()));
    let h = NonZeroU32::new(u32::from(self.renderer.height()));
    let (Some(w), Some(h)) = (w, h) else { return true };
    let target = (w.get(), h.get());
    if self.surface_size != Some(target) {
      if let Err(err) = self.surface.resize(w, h) {
        eprintln!("softbuffer resize failed: {err}");
        return true;
      }
      self.surface_size = Some(target);
    }
    match self.surface.buffer_mut() {
      Ok(mut buffer) => {
        self.renderer.copy_to_xrgb8(&mut buffer);
        #[cfg(debug_assertions)]
        {
          let dst_w = w.get() as usize;
          let dst_h = h.get() as usize;
          let scale = self.renderer.scale();
          if is_show_damage_enabled() && !self.damage_flashes.is_empty() {
            let now = Instant::now();
            self
              .damage_flashes
              .retain(|(_, t)| now.duration_since(*t) < Self::DAMAGE_FLASH_DURATION);
            for &(rect, started) in &self.damage_flashes {
              let frac = 1.0
                - (now.duration_since(started).as_secs_f32()
                  / Self::DAMAGE_FLASH_DURATION.as_secs_f32())
                .clamp(0.0, 1.0);
              draw_damage_flash_xrgb8(&mut buffer, dst_w, dst_h, rect, scale, frac);
            }
            if !self.damage_flashes.is_empty() {
              crate::anim::request_frame();
            }
          }
          if show_overlay {
            let ox = dst_w.saturating_sub(
              usize::from(self.perf_renderer.width()) + (16.0 * scale).round() as usize,
            );
            let oy = (72.0 * scale).round() as usize;
            self.perf_renderer.blit_overlay_to_xrgb8(&mut buffer, dst_w, dst_h, ox, oy);
          }
        }
        #[cfg(not(debug_assertions))]
        let _ = show_overlay;
        window.pre_present_notify();
        if let Err(err) = buffer.present() {
          eprintln!("softbuffer present failed: {err}");
        }
      }
      Err(err) => eprintln!("softbuffer buffer_mut failed: {err}"),
    }
    true
  }
}

#[cfg(all(debug_assertions, target_os = "macos"))]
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

#[cfg(all(debug_assertions, not(target_os = "macos")))]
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
  // Vibrant rose/magenta highlight (#F43F5E) so redrawn regions stand out on light & dark themes.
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

//! Desktop window runner: the `winit` event loop, input dispatch and frame pacing.
//!
//! The backend that draws and presents the window is picked by cargo feature: `gpu` uses
//! `gpu::Surface` (`wgpu`), otherwise `cpu` uses `cpu::Surface` (`vello_cpu` + a CPU
//! presenter). Both expose the same fields and methods, so this file is shared.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use super::{current_app_title, current_max_fps};
#[cfg(debug_assertions)]
use super::{toggle_perf_monitor_override, toggle_show_damage_override};
#[cfg(debug_assertions)]
use crate::PERF_OVERLAY_SIZE;
use crate::{
  Context, EventKey, Modifiers, Node, Offset, PerfLayer, PointerButton, PointerEvent, Scene,
  Widget, dispatch_event, dispatch_pointer, keys, set_redraw_waker,
};

#[cfg(all(feature = "cpu", not(feature = "gpu")))]
mod cpu;
#[cfg(feature = "gpu")]
mod gpu;

#[cfg(all(feature = "cpu", not(feature = "gpu")))]
use cpu::Surface;
#[cfg(feature = "gpu")]
use gpu::Surface;

pub(super) fn run(widget: Widget) -> Result<(), Box<dyn std::error::Error>> {
  let event_loop = EventLoop::<()>::with_user_event().build()?;
  let proxy = event_loop.create_proxy();
  set_redraw_waker(Some(Rc::new(move || {
    let _ = proxy.send_event(());
  })));

  let root = Node::mount(widget, Context::default());
  let mut host = WindowHost::new(root);
  event_loop.run_app(&mut host)?;
  set_redraw_waker(None);
  Ok(())
}

struct WindowHost {
  window: Option<Arc<Window>>,
  /// Created with the window in `resumed`; redraws before that are ignored.
  surface: Option<Surface>,
  scene: Scene,
  root: Rc<Node>,
  perf: PerfLayer,
  #[cfg(debug_assertions)]
  next_perf_tick: Instant,
  next_anim_tick: Option<Instant>,
  last_frame_at: Option<Instant>,
  pending_redraw: bool,
  last_present_ms: f32,
  cursor_pos: Offset,
  modifiers: ModifiersState,
  needs_present: bool,
}

impl WindowHost {
  #[cfg(debug_assertions)]
  const PERF_REFRESH_INTERVAL: Duration = Duration::from_millis(100);

  fn new(root: Rc<Node>) -> Self {
    WindowHost {
      window: None,
      surface: None,
      scene: Scene::new(),
      root,
      perf: PerfLayer::new(),
      #[cfg(debug_assertions)]
      next_perf_tick: Instant::now() + Self::PERF_REFRESH_INTERVAL,
      next_anim_tick: None,
      last_frame_at: None,
      pending_redraw: false,
      last_present_ms: 0.0,
      cursor_pos: Offset::ZERO,
      modifiers: ModifiersState::empty(),
      needs_present: true,
    }
  }

  /// HiDPI scale the canvas was last sized for (pointer positions are converted with it).
  fn scale(&self) -> f32 {
    self.surface.as_ref().map_or(1.0, |s| s.renderer.scale())
  }

  fn sync_size(&mut self) {
    let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else { return };
    let phys = window.inner_size();
    if phys.width == 0 || phys.height == 0 {
      return;
    }
    let scale = window.scale_factor() as f32;
    let logical_w = (phys.width as f32 / scale).max(1.0);
    let logical_h = (phys.height as f32 / scale).max(1.0);
    if surface.renderer.resize_with_scale(logical_w, logical_h, scale) {
      self.scene.invalidate();
      self.needs_present = true;
    }
    #[cfg(debug_assertions)]
    if surface.perf_renderer.resize_with_scale(
      PERF_OVERLAY_SIZE.width,
      PERF_OVERLAY_SIZE.height,
      scale,
    ) {
      self.perf.invalidate();
    }
  }

  fn frame_interval(&self) -> Duration {
    if let Some(fps) = current_max_fps() {
      return Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 240)));
    }
    let mhz = self
      .window
      .as_ref()
      .and_then(|w| w.current_monitor())
      .and_then(|m| m.refresh_rate_millihertz())
      .unwrap_or(60_000)
      .clamp(30_000, 240_000);
    Duration::from_secs_f64(1000.0 / f64::from(mhz))
  }
}

impl ApplicationHandler<()> for WindowHost {
  fn resumed(&mut self, event_loop: &ActiveEventLoop) {
    if self.window.is_some() {
      return;
    }
    let attrs = Window::default_attributes()
      .with_title(current_app_title())
      .with_inner_size(LogicalSize::new(1280.0, 720.0));
    let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
    self.surface = Some(Surface::new(&window));
    self.window = Some(window.clone());
    self.sync_size();
    window.request_redraw();
  }

  fn user_event(&mut self, _event_loop: &ActiveEventLoop, _: ()) {
    if let Some(window) = &self.window {
      window.request_redraw();
    }
  }

  fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
    match event {
      WindowEvent::CloseRequested => event_loop.exit(),
      WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      }
      WindowEvent::ModifiersChanged(mods) => {
        self.modifiers = mods.state();
      }
      WindowEvent::CursorMoved { position, .. } => {
        let scale = self.scale();
        let pos = Offset::new(position.x as f32 / scale, position.y as f32 / scale);
        self.cursor_pos = pos;
        if dispatch_pointer(PointerEvent::Move(pos)) {
          self.root.update();
          if let Some(window) = &self.window {
            window.request_redraw();
          }
        }
      }
      WindowEvent::CursorLeft { .. } => {
        if dispatch_pointer(PointerEvent::Leave) {
          self.root.update();
          if let Some(window) = &self.window {
            window.request_redraw();
          }
        }
      }
      WindowEvent::MouseInput { state, button, .. } => {
        let btn = match button {
          MouseButton::Left => PointerButton::Primary,
          MouseButton::Right => PointerButton::Secondary,
          MouseButton::Middle => PointerButton::Middle,
          _ => return,
        };
        let ev = match state {
          ElementState::Pressed => PointerEvent::Down { pos: self.cursor_pos, button: btn },
          ElementState::Released => PointerEvent::Up { pos: self.cursor_pos, button: btn },
        };
        if dispatch_pointer(ev) {
          self.root.update();
          if let Some(window) = &self.window {
            window.request_redraw();
          }
        }
      }
      WindowEvent::MouseWheel { delta, .. } => {
        let scale = self.scale();
        let delta_y = match delta {
          MouseScrollDelta::LineDelta(_, y) => -y * 36.0,
          MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / scale,
        };
        if dispatch_pointer(PointerEvent::Scroll { pos: self.cursor_pos, delta_y }) {
          self.root.update();
          if let Some(window) = &self.window {
            window.request_redraw();
          }
        }
      }
      WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
        if is_quit(&event, self.modifiers) {
          event_loop.exit();
          return;
        }
        #[cfg(debug_assertions)]
        if matches!(event.logical_key, Key::Named(NamedKey::F3)) {
          toggle_perf_monitor_override();
          self.needs_present = true;
          if let Some(window) = &self.window {
            window.request_redraw();
          }
          return;
        }
        #[cfg(debug_assertions)]
        if matches!(event.logical_key, Key::Named(NamedKey::F4)) {
          // The surface drops its damage flashes on the next frame once this turns off.
          toggle_show_damage_override();
          self.needs_present = true;
          if let Some(window) = &self.window {
            window.request_redraw();
          }
          return;
        }
        if let Some(key) = map_winit_key(&event, self.modifiers) {
          dispatch_event(&key);
          self.root.update();
          if let Some(window) = &self.window {
            window.request_redraw();
          }
        }
      }
      WindowEvent::RedrawRequested => {
        if let Some(fps) = current_max_fps()
          && let Some(last) = self.last_frame_at
        {
          let min_interval = Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 240)));
          if last.elapsed() < min_interval {
            self.pending_redraw = true;
            return;
          }
        }
        let frame_start = Instant::now();
        self.last_frame_at = Some(frame_start);
        self.pending_redraw = false;

        self.sync_size();
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else { return };
        let t_update = Instant::now();
        self.root.update();
        let update_ms = t_update.elapsed().as_secs_f32() * 1000.0;

        let dmg =
          self.perf.present_app(&self.root, &mut self.scene, &mut surface.renderer, update_ms);
        let surface_wants_present = surface.track_damage(dmg);
        if dmg.is_some() || self.needs_present || surface_wants_present {
          #[cfg(debug_assertions)]
          let show_overlay =
            self.perf.render_overlay(self.last_present_ms, &mut surface.perf_renderer);
          #[cfg(not(debug_assertions))]
          let show_overlay = false;

          let t_present = Instant::now();
          let presented = surface.present(window, show_overlay);
          self.last_present_ms = t_present.elapsed().as_secs_f32() * 1000.0;
          // A refused frame (macOS: window not shown yet) is retried next frame interval.
          self.needs_present = !presented;
          self.pending_redraw |= !presented;
        }
        if crate::anim::take_frame_request() {
          self.next_anim_tick = Some(frame_start + self.frame_interval());
        }
      }
      _ => {}
    }
  }

  fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
    let now = Instant::now();
    let mut earliest_wake: Option<Instant> = None;

    if self.pending_redraw
      && let Some(last) = self.last_frame_at
    {
      let wake = last + self.frame_interval();
      if now >= wake {
        self.pending_redraw = false;
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      } else {
        earliest_wake = Some(wake);
      }
    }

    if let Some(anim_tick) = self.next_anim_tick {
      if now >= anim_tick {
        self.next_anim_tick = None;
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      } else {
        earliest_wake = Some(match earliest_wake {
          Some(t) => t.min(anim_tick),
          None => anim_tick,
        });
      }
    }

    #[cfg(debug_assertions)]
    {
      if self.perf.is_enabled() {
        if now >= self.next_perf_tick {
          self.next_perf_tick = now + Self::PERF_REFRESH_INTERVAL;
          if let Some(surface) = &mut self.surface
            && self.perf.refresh_live(&mut surface.perf_renderer)
            && self.next_anim_tick.is_none()
          {
            self.needs_present = true;
            if let Some(window) = &self.window {
              window.request_redraw();
            }
          }
        }
        earliest_wake = Some(match earliest_wake {
          Some(t) => t.min(self.next_perf_tick),
          None => self.next_perf_tick,
        });
      }
    }

    if let Some(wake) = earliest_wake {
      event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
    } else {
      event_loop.set_control_flow(ControlFlow::Wait);
    }
  }
}

fn is_quit(event: &KeyEvent, mods: ModifiersState) -> bool {
  let Key::Character(ref s) = event.logical_key else { return false };
  let ch = s.chars().next();
  (mods.super_key() && matches!(ch, Some('q' | 'Q')))
    || (mods.control_key() && matches!(ch, Some('c' | 'C' | 'q' | 'Q')))
}

fn map_winit_key(event: &KeyEvent, mods: ModifiersState) -> Option<EventKey> {
  let m = Modifiers {
    ctrl: mods.control_key(),
    alt: mods.alt_key(),
    shift: mods.shift_key(),
    meta: mods.super_key(),
  };
  let ch = match &event.logical_key {
    Key::Named(NamedKey::Tab) => {
      return Some(EventKey::with_modifiers(
        if mods.shift_key() { keys::BACK_TAB } else { keys::TAB },
        Modifiers { shift: false, ..m },
      ));
    }
    Key::Named(NamedKey::Enter) => keys::ENTER,
    Key::Named(NamedKey::Escape) => keys::ESCAPE,
    Key::Named(NamedKey::Backspace) => keys::BACKSPACE,
    Key::Named(NamedKey::Delete) => keys::DELETE,
    Key::Named(NamedKey::ArrowUp) => keys::UP,
    Key::Named(NamedKey::ArrowDown) => keys::DOWN,
    Key::Named(NamedKey::ArrowLeft) => keys::LEFT,
    Key::Named(NamedKey::ArrowRight) => keys::RIGHT,
    Key::Named(NamedKey::Space) => ' ',
    Key::Character(s) => {
      let c = s.chars().next()?;
      if c.is_control() {
        return None;
      }
      c
    }
    _ => return None,
  };
  Some(EventKey::with_modifiers(ch, m))
}

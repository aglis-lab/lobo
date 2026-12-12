//! Native desktop & mobile `winit` shell driving [`lobo::Engine`] on the UI thread and
//! [`RenderThread`] on a dedicated render thread.

#[cfg(all(
  feature = "cpu",
  not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;
use web_time::Instant;

use lobo::{
  CursorIcon, Engine, EventKey, HD_720, ImeEvent, ImeRequest, Modifiers, Offset, PointerButton,
  PointerEvent, PointerId, Size, Widget, current_app_title, current_window_size, keys,
};
#[cfg(debug_assertions)]
use lobo::{is_show_damage_enabled, toggle_perf_monitor_override, toggle_show_damage_override};
#[cfg(all(
  feature = "cpu",
  not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
use softbuffer::{Context as SbContext, Surface as SbSurface};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{
  ElementState, Ime as WinitIme, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon as WinitCursor, Theme as WinitTheme, Window, WindowId};

use crate::desktop_a11y::DesktopAccessibilityAdapter;
use crate::render_thread::{RenderThread, SurfaceInit};

#[derive(Clone, Copy, Debug)]
pub(crate) enum UserEvent {
  WakeUi,
  RenderReady,
}

pub(crate) fn run(widget: Widget) -> Result<(), Box<dyn std::error::Error>> {
  let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
  run_with_event_loop(event_loop, widget)
}

pub(crate) fn run_with_event_loop(
  event_loop: EventLoop<UserEvent>,
  widget: Widget,
) -> Result<(), Box<dyn std::error::Error>> {
  crate::clipboard::install_platform_clipboard();
  let proxy = event_loop.create_proxy();
  let wake_proxy = proxy.clone();
  let initial_size = current_window_size().unwrap_or(HD_720);

  let engine = crate::new_engine(widget, initial_size, 1.0, move || {
    let _ = wake_proxy.send_event(UserEvent::WakeUi);
  })?;

  let mut host = WindowHost::new(engine, proxy);
  let run_res = event_loop.run_app(&mut host);
  if let Some(err) = host.setup_error.take() {
    return Err(err);
  }
  run_res?;
  Ok(())
}

struct WindowHost {
  engine: Engine,
  proxy: EventLoopProxy<UserEvent>,
  window: Option<Arc<Window>>,
  render_thread: Option<RenderThread>,
  #[cfg(all(
    feature = "cpu",
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
  ))]
  sb: Option<(SbContext<Arc<Window>>, SbSurface<Arc<Window>, Arc<Window>>, Option<(u32, u32)>)>,
  setup_error: Option<Box<dyn std::error::Error>>,
  #[cfg(debug_assertions)]
  next_perf_tick: Instant,
  next_anim_tick: Option<Instant>,
  last_frame_at: Option<Instant>,
  pending_redraw: bool,
  cursor_pos: Offset,
  modifiers: ModifiersState,
  last_title: String,
  last_cursor: CursorIcon,
  last_ime: Option<ImeRequest>,
  last_show_overlay: bool,
  a11y: DesktopAccessibilityAdapter,
}

impl WindowHost {
  #[cfg(debug_assertions)]
  const PERF_REFRESH_INTERVAL: Duration = Duration::from_millis(1000);

  fn new(engine: Engine, proxy: EventLoopProxy<UserEvent>) -> Self {
    WindowHost {
      engine,
      proxy,
      window: None,
      render_thread: None,
      #[cfg(all(
        feature = "cpu",
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
      ))]
      sb: None,
      setup_error: None,
      #[cfg(debug_assertions)]
      next_perf_tick: Instant::now() + Self::PERF_REFRESH_INTERVAL,
      next_anim_tick: None,
      last_frame_at: None,
      pending_redraw: false,
      cursor_pos: Offset::ZERO,
      modifiers: ModifiersState::empty(),
      last_title: String::new(),
      last_cursor: CursorIcon::Default,
      last_ime: None,
      last_show_overlay: false,
      a11y: DesktopAccessibilityAdapter::new(),
    }
  }

  fn build_surface_init(&self, window: &Arc<Window>) -> Result<SurfaceInit, String> {
    let phys = window.inner_size();
    let scale = (window.scale_factor() as f32).max(0.25);
    let logical_width = (phys.width as f32 / scale).max(1.0);
    let logical_height = (phys.height as f32 / scale).max(1.0);
    SurfaceInit::for_window(Arc::clone(window), logical_width, logical_height, scale)
  }

  fn sync_size(&mut self) {
    let Some(window) = &self.window else { return };
    let phys = window.inner_size();
    if phys.width == 0 || phys.height == 0 {
      return;
    }
    let scale = (window.scale_factor() as f32).max(0.25);
    let size =
      Size::new((phys.width as f32 / scale).max(1.0), (phys.height as f32 / scale).max(1.0));
    if self.engine.resize(size, scale)
      && let Some(rt) = &self.render_thread
    {
      rt.resize(size.width, size.height, scale);
    }
  }

  fn frame_interval(&self, max_fps: Option<u32>) -> Duration {
    if let Some(fps) = max_fps {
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

  #[cfg(all(
    feature = "cpu",
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
  ))]
  fn present_softbuffer(&mut self) {
    let (Some(window), Some(rt)) = (&self.window, &self.render_thread) else { return };
    let Some(frame) = rt.take_cpu_blit() else { return };
    let (Some(w), Some(h)) = (NonZeroU32::new(frame.width), NonZeroU32::new(frame.height)) else {
      return;
    };
    if self.sb.is_none() {
      let Ok(ctx) = SbContext::new(window.clone()) else { return };
      let Ok(surface) = SbSurface::new(&ctx, window.clone()) else { return };
      self.sb = Some((ctx, surface, None));
    }
    let Some((_, surface, size_slot)) = &mut self.sb else { return };
    let target = (w.get(), h.get());
    if *size_slot != Some(target) {
      if surface.resize(w, h).is_err() {
        return;
      }
      *size_slot = Some(target);
    }
    if let Ok(mut buffer) = surface.buffer_mut() {
      let n = buffer.len().min(frame.pixels.len());
      buffer[..n].copy_from_slice(&frame.pixels[..n]);
      window.pre_present_notify();
      let _ = buffer.present();
    }
  }
}

impl ApplicationHandler<UserEvent> for WindowHost {
  fn resumed(&mut self, event_loop: &ActiveEventLoop) {
    // Repeat `resumed` after mobile `suspended`: recreate surface, keep widget/signal state.
    if let Some(window) = self.window.clone() {
      if self.engine.is_suspended() {
        let init = match self.build_surface_init(&window) {
          Ok(i) => i,
          Err(err) => {
            self.setup_error = Some(err.into());
            event_loop.exit();
            return;
          }
        };
        if let Some(rt) = &self.render_thread
          && let Err(err) = rt.resume(init)
        {
          self.setup_error = Some(err.into());
          event_loop.exit();
          return;
        }
        self.engine.resume();
        window.request_redraw();
      }
      return;
    }

    let initial_size = current_window_size().unwrap_or(HD_720);
    let title = current_app_title();
    let attrs = Window::default_attributes().with_title(title.clone()).with_inner_size(
      LogicalSize::new(f64::from(initial_size.width), f64::from(initial_size.height)),
    );
    let window = match event_loop.create_window(attrs) {
      Ok(w) => Arc::new(w),
      Err(err) => {
        self.setup_error = Some(Box::new(err));
        event_loop.exit();
        return;
      }
    };
    if let Some(theme) = window.theme() {
      self.engine.set_system_dark_mode(theme == WinitTheme::Dark);
    }
    let init = match self.build_surface_init(&window) {
      Ok(i) => i,
      Err(err) => {
        self.setup_error = Some(err.into());
        event_loop.exit();
        return;
      }
    };
    let notify_proxy = self.proxy.clone();
    let render_thread = match RenderThread::spawn(
      init,
      Arc::new(move || {
        let _ = notify_proxy.send_event(UserEvent::RenderReady);
      }),
    ) {
      Ok(rt) => rt,
      Err(err) => {
        self.setup_error = Some(err);
        event_loop.exit();
        return;
      }
    };
    // Forward any fonts already registered during initial mount.
    let (_, initial_fonts) = lobo::registered_app_fonts();
    for font in initial_fonts {
      render_thread.register_font(font);
    }

    self.last_title = title;
    self.render_thread = Some(render_thread);
    self.window = Some(window.clone());
    self.sync_size();
    window.request_redraw();
  }

  fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
    self.engine.suspend();
    if let Some(rt) = &self.render_thread {
      rt.suspend();
    }
    #[cfg(all(
      feature = "cpu",
      not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
      self.sb = None;
    }
  }

  fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
    match event {
      UserEvent::WakeUi => {
        if self.engine.poll_async() {
          event_loop.exit();
          return;
        }
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      }
      UserEvent::RenderReady => {
        #[cfg(all(
          feature = "cpu",
          not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        self.present_softbuffer();
      }
    }
  }

  fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
    match event {
      WindowEvent::CloseRequested => {
        if self.engine.request_close() {
          event_loop.exit();
        }
      }
      WindowEvent::ThemeChanged(theme) => {
        self.engine.set_system_dark_mode(theme == WinitTheme::Dark);
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      }
      WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      }
      WindowEvent::ModifiersChanged(mods) => {
        self.modifiers = mods.state();
      }
      WindowEvent::CursorMoved { position, .. } => {
        let pos = self.engine.physical_to_logical(position.x as f32, position.y as f32);
        self.cursor_pos = pos;
        if self.engine.dispatch_pointer(PointerEvent::Move(pos))
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
      }
      WindowEvent::CursorLeft { .. } => {
        if self.engine.dispatch_pointer(PointerEvent::Leave)
          && let Some(window) = &self.window
        {
          window.request_redraw();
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
        if self.engine.dispatch_pointer(ev)
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
      }
      WindowEvent::MouseWheel { delta, .. } => {
        let scale = self.engine.scale();
        let delta_y = match delta {
          MouseScrollDelta::LineDelta(_, y) => -y * 36.0,
          MouseScrollDelta::PixelDelta(p) => -(p.y as f32) / scale,
        };
        if self.engine.dispatch_pointer(PointerEvent::Scroll { pos: self.cursor_pos, delta_y })
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
      }
      WindowEvent::Touch(touch) => {
        let id = PointerId(touch.id);
        let pos = self.engine.physical_to_logical(touch.location.x as f32, touch.location.y as f32);
        let ev = match touch.phase {
          TouchPhase::Started => PointerEvent::TouchDown { id, pos },
          TouchPhase::Moved => PointerEvent::TouchMove { id, pos },
          TouchPhase::Ended => PointerEvent::TouchUp { id, pos },
          TouchPhase::Cancelled => PointerEvent::TouchCancel { id },
        };
        if self.engine.dispatch_pointer(ev)
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
      }
      WindowEvent::Ime(ime) => {
        let ev = match ime {
          WinitIme::Enabled => ImeEvent::Enabled,
          WinitIme::Preedit(s, range) => ImeEvent::Preedit(s, range),
          WinitIme::Commit(s) => ImeEvent::Commit(s),
          WinitIme::Disabled => ImeEvent::Disabled,
        };
        if self.engine.dispatch_ime(ev)
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
      }
      WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
        if is_quit(&event, self.modifiers) {
          if self.engine.request_close() {
            event_loop.exit();
          }
          return;
        }
        #[cfg(debug_assertions)]
        if matches!(event.logical_key, Key::Named(NamedKey::F3)) {
          toggle_perf_monitor_override();
          self.engine.invalidate();
          if let Some(window) = &self.window {
            window.request_redraw();
          }
          return;
        }
        #[cfg(debug_assertions)]
        if matches!(event.logical_key, Key::Named(NamedKey::F4)) {
          toggle_show_damage_override();
          if let Some(rt) = &self.render_thread {
            rt.set_damage_flash(is_show_damage_enabled());
          }
          if let Some(window) = &self.window {
            window.request_redraw();
          }
          return;
        }
        if let Some(key) = map_winit_key(&event, self.modifiers) {
          self.engine.dispatch_key(&key);
          if let Some(window) = &self.window {
            window.request_redraw();
          }
        }
      }
      WindowEvent::RedrawRequested => {
        if self.engine.is_suspended() {
          return;
        }
        if let Some(fps) = lobo::current_max_fps()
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
        let timings = self.render_thread.as_ref().map_or_default(RenderThread::latest_timings);
        let tick = self.engine.tick(timings);
        if tick.exit_requested {
          event_loop.exit();
          return;
        }
        if let Some(a11y_update) = &tick.accessibility {
          self.a11y.apply_update(a11y_update);
        }
        if let Some(window) = &self.window {
          if tick.title != self.last_title {
            window.set_title(&tick.title);
            self.last_title = tick.title;
          }
          if tick.cursor != self.last_cursor {
            window.set_cursor(map_cursor_icon(tick.cursor));
            self.last_cursor = tick.cursor;
          }
          if tick.ime != self.last_ime {
            let allowed = tick.ime.is_some_and(|r| r.enabled);
            let prev_allowed = self.last_ime.is_some_and(|r| r.enabled);
            if allowed != prev_allowed {
              window.set_ime_allowed(allowed);
            }
            if let Some(req) = tick.ime
              && req.enabled
            {
              window.set_ime_cursor_area(
                LogicalPosition::new(f64::from(req.cursor_rect.x), f64::from(req.cursor_rect.y)),
                LogicalSize::new(
                  f64::from(req.cursor_rect.width.max(1.0)),
                  f64::from(req.cursor_rect.height.max(1.0)),
                ),
              );
            }
            self.last_ime = tick.ime;
          }
        }
        if let Some(rt) = &self.render_thread {
          for font in tick.new_fonts {
            rt.register_font(font);
          }
          if tick.overlay_frame.is_some() || tick.show_overlay != self.last_show_overlay {
            self.last_show_overlay = tick.show_overlay;
            rt.submit_overlay(tick.show_overlay, tick.overlay_frame);
          }
          if let Some(frame) = tick.frame {
            rt.submit_frame(frame);
          }
        }
        if tick.request_next_frame {
          self.next_anim_tick = Some(frame_start + self.frame_interval(tick.max_fps));
        }
      }
      _ => {}
    }
  }

  fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
    if self.engine.poll_async() {
      event_loop.exit();
      return;
    }
    if self.engine.is_suspended() {
      event_loop.set_control_flow(ControlFlow::Wait);
      return;
    }

    let now = Instant::now();
    let mut earliest_wake: Option<Instant> = None;

    if self.pending_redraw
      && let Some(last) = self.last_frame_at
    {
      let wake = last + self.frame_interval(lobo::current_max_fps());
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
      if self.engine.is_perf_enabled() {
        if now >= self.next_perf_tick {
          self.next_perf_tick = now + Self::PERF_REFRESH_INTERVAL;
          if let Some(ov) = self.engine.refresh_perf_live()
            && let Some(rt) = &self.render_thread
          {
            rt.submit_overlay(true, Some(ov));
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

fn map_cursor_icon(cursor: CursorIcon) -> WinitCursor {
  match cursor {
    CursorIcon::Default => WinitCursor::Default,
    CursorIcon::Pointer => WinitCursor::Pointer,
    CursorIcon::Text => WinitCursor::Text,
    CursorIcon::Grab => WinitCursor::Grab,
    CursorIcon::Grabbing => WinitCursor::Grabbing,
    CursorIcon::Move => WinitCursor::Move,
    CursorIcon::NotAllowed => WinitCursor::NotAllowed,
    CursorIcon::Crosshair => WinitCursor::Crosshair,
    CursorIcon::ResizeNs => WinitCursor::NsResize,
    CursorIcon::ResizeEw => WinitCursor::EwResize,
    CursorIcon::ResizeNwse => WinitCursor::NwseResize,
    CursorIcon::ResizeNesw => WinitCursor::NeswResize,
    CursorIcon::Wait => WinitCursor::Wait,
    CursorIcon::Progress => WinitCursor::Progress,
  }
}

fn is_quit(event: &KeyEvent, mods: ModifiersState) -> bool {
  let Key::Character(ref s) = event.logical_key else { return false };
  let ch = s.chars().next();
  (mods.super_key() && matches!(ch, Some('q' | 'Q')))
    || (mods.control_key() && matches!(ch, Some('q' | 'Q')))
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
    Key::Named(NamedKey::Home) => keys::HOME,
    Key::Named(NamedKey::End) => keys::END,
    Key::Named(NamedKey::PageUp) => keys::PAGE_UP,
    Key::Named(NamedKey::PageDown) => keys::PAGE_DOWN,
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

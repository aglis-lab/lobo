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
  CursorIcon, Engine, EventKey, HD_720, ImeEvent, ImeRequest, KeyInput, Modifiers, Offset,
  PointerButton, PointerEvent, PointerId, RawInput, Size, Widget, current_app_title,
  current_window_size, keys,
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
  DeviceEvent, DeviceId, ElementState, Ime as WinitIme, KeyEvent, MouseButton, MouseScrollDelta,
  TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{
  CursorGrabMode, CursorIcon as WinitCursor, Theme as WinitTheme, Window, WindowId,
};

use crate::desktop_a11y::DesktopAccessibilityAdapter;
use crate::render_thread::{RenderThread, SurfaceInit};
use crate::secondary::Secondary;

/// A softbuffer surface for a window, made on its first CPU frame.
#[cfg(all(
  feature = "cpu",
  not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
pub(crate) type Softbuffer =
  Option<(SbContext<Arc<Window>>, SbSurface<Arc<Window>, Arc<Window>>, Option<(u32, u32)>)>;

/// Which window: the main one or a secondary one (by index).
#[derive(Clone, Copy, PartialEq)]
enum Win {
  Main,
  Secondary(usize),
}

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
  lobo::set_multi_window_supported(true);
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
  sb: Softbuffer,
  setup_error: Option<Box<dyn std::error::Error>>,
  /// Windows opened for `lobo::SecondaryWindow`s, and the requests version they match.
  secondary: Vec<Secondary>,
  windows_version: u64,
  /// Where the main window's content starts on the screen, logical px.
  main_origin: Offset,
  #[cfg(debug_assertions)]
  next_perf_tick: Instant,
  next_anim_tick: Option<Instant>,
  last_frame_at: Option<Instant>,
  pending_redraw: bool,
  cursor_pos: Offset,
  modifiers: ModifiersState,
  last_title: String,
  last_cursor: CursorIcon,
  pointer_locked: bool,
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
      secondary: Vec::new(),
      windows_version: 0,
      main_origin: Offset::ZERO,
      #[cfg(debug_assertions)]
      next_perf_tick: Instant::now() + Self::PERF_REFRESH_INTERVAL,
      next_anim_tick: None,
      last_frame_at: None,
      pending_redraw: false,
      cursor_pos: Offset::ZERO,
      modifiers: ModifiersState::empty(),
      last_title: String::new(),
      last_cursor: CursorIcon::Default,
      pointer_locked: false,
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

  fn sync_main_origin(&mut self) {
    let Some(window) = &self.window else { return };
    if let Ok(p) = window.inner_position() {
      let p = p.to_logical::<f32>(window.scale_factor());
      self.main_origin = Offset::new(p.x, p.y);
      self.engine.set_window_origin(self.main_origin);
    }
  }

  /// Opens and closes secondary windows to match the app's `SecondaryWindow`s.
  fn sync_windows(&mut self, event_loop: &ActiveEventLoop) {
    let (version, requests) = lobo::window_requests();
    if version == self.windows_version {
      return;
    }
    self.windows_version = version;
    self.secondary.retain(|s| requests.iter().any(|r| r.id == s.id));
    for request in &requests {
      match self.secondary.iter_mut().find(|s| s.id == request.id) {
        Some(s) => s.update(request),
        None => match Secondary::open(event_loop, request, &self.proxy) {
          Ok(s) => self.secondary.push(s),
          Err(err) => log::warn!("could not open window \"{}\": {err}", request.title),
        },
      }
    }
  }

  fn engine_mut(&mut self, w: Win) -> &mut Engine {
    match w {
      Win::Main => &mut self.engine,
      Win::Secondary(i) => &mut self.secondary[i].engine,
    }
  }

  fn origin(&self, w: Win) -> Offset {
    match w {
      Win::Main => self.main_origin,
      Win::Secondary(i) => self.secondary[i].origin,
    }
  }

  /// Runs the Window menu entries chosen since last time, then shows the entries the app
  /// set (macOS; nothing elsewhere).
  fn sync_window_menu(&mut self) {
    #[cfg(target_os = "macos")]
    {
      let chosen = crate::mac_menu::take_chosen();
      for i in &chosen {
        lobo::select_window_menu_item(*i);
      }
      if !chosen.is_empty()
        && let Some(window) = &self.window
      {
        window.request_redraw();
      }
      if let Some(entries) = lobo::take_window_menu() {
        crate::mac_menu::update(&entries);
      }
    }
  }

  fn request_redraw(&self, w: Win) {
    match w {
      Win::Main => {
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      }
      Win::Secondary(i) => self.secondary[i].window.request_redraw(),
    }
  }

  /// The window other than `from` under `pos` (in `from`'s coordinates) while a drag runs,
  /// and `pos` in that window.
  fn drag_window(&self, from: Win, pos: Offset) -> Option<(Win, Offset)> {
    if !lobo::drag::is_active() {
      return None;
    }
    let o = self.origin(from);
    let screen = Offset::new(o.x + pos.x, o.y + pos.y);
    let all = std::iter::once(Win::Main).chain((0..self.secondary.len()).map(Win::Secondary));
    all.filter(|w| *w != from).find_map(|w| {
      let (o, size) = match w {
        Win::Main => (self.main_origin, self.engine.size()),
        Win::Secondary(i) => (self.secondary[i].origin, self.secondary[i].engine.size()),
      };
      let local = Offset::new(screen.x - o.x, screen.y - o.y);
      let inside =
        local.x >= 0.0 && local.y >= 0.0 && local.x < size.width && local.y < size.height;
      inside.then_some((w, local))
    })
  }

  /// Hands a drag from `from` to the window under the pointer: moves over it, or drops on
  /// it before `from` sees the release.
  fn route_drag(&mut self, from: Win, pos: Offset, drop: bool) {
    let Some((w, local)) = self.drag_window(from, pos) else { return };
    let engine = self.engine_mut(w);
    if drop {
      engine.drag_drop(local)
    } else {
      engine.drag_over(local)
    };
    self.request_redraw(w);
  }

  fn secondary_event(&mut self, i: usize, event: WindowEvent) {
    let pos = match &event {
      WindowEvent::CursorMoved { position, .. } => {
        Some(self.secondary[i].engine.physical_to_logical(position.x as f32, position.y as f32))
      }
      _ => None,
    };
    let released = matches!(
      event,
      WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. }
    );
    if released {
      let at = self.secondary[i].cursor_pos;
      self.route_drag(Win::Secondary(i), at, true);
    }
    if self.secondary[i].handle(&event, self.modifiers) {
      self.secondary[i].window.request_redraw();
    }
    if let Some(pos) = pos {
      self.route_drag(Win::Secondary(i), pos, false);
    }
  }
}

/// Copies the render thread's latest CPU frame to the window through softbuffer.
#[cfg(all(
  feature = "cpu",
  not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
pub(crate) fn present_softbuffer(window: &Arc<Window>, rt: &RenderThread, sb: &mut Softbuffer) {
  let Some(frame) = rt.take_cpu_blit() else { return };
  let (Some(w), Some(h)) = (NonZeroU32::new(frame.width), NonZeroU32::new(frame.height)) else {
    return;
  };
  if sb.is_none() {
    let Ok(ctx) = SbContext::new(window.clone()) else { return };
    let Ok(surface) = SbSurface::new(&ctx, window.clone()) else { return };
    *sb = Some((ctx, surface, None));
  }
  let Some((_, surface, size_slot)) = sb else { return };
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
    #[allow(unused_mut)]
    let mut attrs = Window::default_attributes().with_title(title.clone()).with_inner_size(
      LogicalSize::new(f64::from(initial_size.width), f64::from(initial_size.height)),
    );
    #[cfg(target_os = "macos")]
    if lobo::current_title_bar_style() == lobo::TitleBarStyle::Transparent {
      use winit::platform::macos::WindowAttributesExtMacOS;
      attrs = attrs
        .with_titlebar_transparent(true)
        .with_fullsize_content_view(true)
        .with_title_hidden(true);
      lobo::set_title_bar_hosted(true);
    }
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

    #[cfg(target_os = "macos")]
    {
      let proxy = self.proxy.clone();
      crate::mac_menu::install(move || {
        let _ = proxy.send_event(UserEvent::WakeUi);
      });
    }
    self.last_title = title;
    self.render_thread = Some(render_thread);
    self.window = Some(window.clone());
    self.sync_main_origin();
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
        self.sync_window_menu();
        if self.engine.poll_async() {
          event_loop.exit();
          return;
        }
        if let Some(window) = &self.window {
          window.request_redraw();
        }
        for s in &mut self.secondary {
          s.engine.poll_async();
          s.window.request_redraw();
        }
      }
      UserEvent::RenderReady => {
        #[cfg(all(
          feature = "cpu",
          not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
          if let (Some(window), Some(rt)) = (&self.window, &self.render_thread) {
            present_softbuffer(window, rt, &mut self.sb);
          }
          self.secondary.iter_mut().for_each(Secondary::present_softbuffer);
        }
      }
    }
  }

  fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
    if let Some(i) = self.secondary.iter().position(|s| s.window.id() == id) {
      self.secondary_event(i, event);
      return;
    }
    match event {
      WindowEvent::Moved(_) => self.sync_main_origin(),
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
          // Full screen hides the macOS window buttons: title bars stop leaving room.
          lobo::set_window_fullscreen(window.fullscreen().is_some());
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
        self.route_drag(Win::Main, pos, false);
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
        if state == ElementState::Released && btn == PointerButton::Primary {
          self.route_drag(Win::Main, self.cursor_pos, true);
        }
        if self.engine.dispatch_pointer(ev)
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
        // A press on a `WindowTitleBar`: move or zoom the window. Both must happen while
        // the press is being handled (macOS drags with the current mouse event).
        let req = lobo::take_window_action();
        if let Some(window) = self.window.clone() {
          if req.zoom {
            window.set_maximized(!window.is_maximized());
          }
          if req.drag && state == ElementState::Pressed {
            let _ = window.drag_window();
            // The system tracks the drag and keeps its release; end the press here.
            self.engine.dispatch_pointer(PointerEvent::Up { pos: self.cursor_pos, button: btn });
            window.request_redraw();
          }
        }
      }
      WindowEvent::MouseWheel { delta, .. } => {
        let (delta_x, delta_y) = scroll_deltas(delta, self.engine.scale());
        let pos = self.cursor_pos;
        if self.engine.dispatch_pointer(PointerEvent::Scroll { pos, delta_x, delta_y })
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
      WindowEvent::Focused(false) if self.pointer_locked => {
        self.engine.release_pointer_lock();
        if let Some(window) = &self.window {
          window.request_redraw();
        }
      }
      WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
        if self.engine.dispatch_raw(&map_raw_key(&event, self.modifiers))
          && let Some(window) = &self.window
        {
          window.request_redraw();
        }
      }
      WindowEvent::KeyboardInput { event, .. } => {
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
        let used = self.engine.dispatch_raw(&map_raw_key(&event, self.modifiers));
        if !used && let Some(key) = map_winit_key(&event, self.modifiers) {
          self.engine.dispatch_key(&key);
        }
        if let Some(window) = &self.window {
          window.request_redraw();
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
          if tick.pointer_locked != self.pointer_locked {
            self.pointer_locked = tick.pointer_locked;
            set_pointer_lock(window, tick.pointer_locked);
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

  fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
    if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
      && self.pointer_locked
      && self.engine.dispatch_raw(&RawInput::MouseMotion { dx: dx as f32, dy: dy as f32 })
      && let Some(window) = &self.window
    {
      window.request_redraw();
    }
  }

  fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
    self.sync_window_menu();
    if self.engine.poll_async() {
      event_loop.exit();
      return;
    }
    self.sync_windows(event_loop);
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

pub(crate) fn map_cursor_icon(cursor: CursorIcon) -> WinitCursor {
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

pub(crate) fn map_winit_key(event: &KeyEvent, mods: ModifiersState) -> Option<EventKey> {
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

/// A wheel / trackpad delta in logical pixels, positive = scroll right / down (36 px a line).
pub(crate) fn scroll_deltas(delta: MouseScrollDelta, scale: f32) -> (f32, f32) {
  match delta {
    MouseScrollDelta::LineDelta(x, y) => (-x * 36.0, -y * 36.0),
    MouseScrollDelta::PixelDelta(p) => (-(p.x as f32) / scale, -(p.y as f32) / scale),
  }
}

/// A key press or release as a [`RawInput::Key`], with its W3C `code` name.
pub(crate) fn map_raw_key(event: &KeyEvent, mods: ModifiersState) -> RawInput {
  let typed = map_winit_key(event, mods);
  RawInput::Key(KeyInput {
    code: key_code_name(event.physical_key),
    key: typed.as_ref().map(|k| k.key),
    pressed: event.state == ElementState::Pressed,
    repeat: event.repeat,
    modifiers: typed.map_or(Modifiers::NONE, |k| k.modifiers),
  })
}

/// winit's `KeyCode` names are the W3C `KeyboardEvent.code` names (`KeyW`, `ShiftLeft`).
/// Each distinct name is leaked once (a keyboard has a few hundred), so it can be `'static`.
fn key_code_name(key: PhysicalKey) -> &'static str {
  thread_local! {
    static NAMES: std::cell::RefCell<std::collections::HashMap<PhysicalKey, &'static str>> =
      Default::default();
  }
  NAMES.with(|names| {
    *names.borrow_mut().entry(key).or_insert_with(|| match key {
      PhysicalKey::Code(code) => Box::leak(format!("{code:?}").into_boxed_str()),
      PhysicalKey::Unidentified(_) => "Unidentified",
    })
  })
}

/// Hides and holds the cursor in place (or confines it where locking is unsupported).
fn set_pointer_lock(window: &Window, locked: bool) {
  if locked {
    let _ = window
      .set_cursor_grab(CursorGrabMode::Locked)
      .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
  } else {
    let _ = window.set_cursor_grab(CursorGrabMode::None);
  }
  window.set_cursor_visible(!locked);
}

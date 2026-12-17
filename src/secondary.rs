//! Extra OS windows next to the main one (`lobo::SecondaryWindow`): each runs its request's
//! widget in its own [`Engine`] on the UI thread and renders on its own render thread.

use std::sync::Arc;

use lobo::{
  Callback, CursorIcon, Engine, ImeEvent, Offset, PointerButton, PointerEvent, PointerId, Rect,
  RenderTimings, Size, ValueChanged, WindowRequest,
};
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime as WinitIme, MouseButton, TouchPhase, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::Window;

use crate::render_thread::{RenderThread, SurfaceInit};
use crate::runner::{UserEvent, map_cursor_icon, map_raw_key, map_winit_key, scroll_deltas};

pub(crate) struct Secondary {
  /// The request's id.
  pub id: u64,
  pub window: Arc<Window>,
  pub engine: Engine,
  render_thread: RenderThread,
  /// Where the window's content starts on the screen, logical px.
  pub origin: Offset,
  pub cursor_pos: Offset,
  last_cursor: CursorIcon,
  last_title: String,
  on_change: Option<ValueChanged<Rect>>,
  on_close: Option<Callback>,
  #[cfg(all(
    feature = "cpu",
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
  ))]
  pub sb: crate::runner::Softbuffer,
}

impl Secondary {
  /// Opens the window of `request`, on the monitor it was on, else on the primary one.
  pub fn open(
    event_loop: &ActiveEventLoop,
    request: &WindowRequest,
    proxy: &EventLoopProxy<UserEvent>,
  ) -> Result<Secondary, String> {
    let r = request.rect;
    let on_a_monitor = event_loop.available_monitors().any(|m| {
      let scale = m.scale_factor();
      let p = m.position().to_logical::<f64>(scale);
      let s = m.size().to_logical::<f64>(scale);
      let (x, y) = (f64::from(r.x), f64::from(r.y));
      x >= p.x && y >= p.y && x < p.x + s.width && y < p.y + s.height
    });
    let position = if on_a_monitor {
      LogicalPosition::new(f64::from(r.x), f64::from(r.y))
    } else {
      let primary = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next());
      let p = primary
        .map_or(LogicalPosition::new(0.0, 0.0), |m| m.position().to_logical(m.scale_factor()));
      LogicalPosition::new(p.x + 80.0, p.y + 80.0)
    };
    let attrs = Window::default_attributes()
      .with_title(request.title.clone())
      .with_inner_size(LogicalSize::new(
        f64::from(r.width.max(120.0)),
        f64::from(r.height.max(80.0)),
      ))
      .with_position(position);
    let window = Arc::new(event_loop.create_window(attrs).map_err(|e| e.to_string())?);
    let scale = (window.scale_factor() as f32).max(0.25);
    let phys = window.inner_size();
    let size =
      Size::new((phys.width as f32 / scale).max(1.0), (phys.height as f32 / scale).max(1.0));
    let wake_proxy = proxy.clone();
    let engine = crate::new_engine(request.child.clone(), size, scale, move || {
      let _ = wake_proxy.send_event(UserEvent::WakeUi);
    })?;
    let notify = proxy.clone();
    let render_thread = RenderThread::spawn(
      SurfaceInit::for_window(Arc::clone(&window), size.width, size.height, scale)?,
      Arc::new(move || {
        let _ = notify.send_event(UserEvent::RenderReady);
      }),
    )
    .map_err(|e| e.to_string())?;
    let (_, fonts) = lobo::registered_app_fonts();
    for font in fonts {
      render_thread.register_font(font);
    }
    let mut s = Secondary {
      id: request.id,
      window,
      engine,
      render_thread,
      origin: Offset::ZERO,
      cursor_pos: Offset::ZERO,
      last_cursor: CursorIcon::Default,
      last_title: request.title.clone(),
      on_change: request.on_change.clone(),
      on_close: request.on_close.clone(),
      #[cfg(all(
        feature = "cpu",
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
      ))]
      sb: None,
    };
    s.sync_origin();
    s.window.request_redraw();
    Ok(s)
  }

  /// Takes the request's new title and callbacks (its rect is the user's to change).
  pub fn update(&mut self, request: &WindowRequest) {
    if request.title != self.last_title {
      self.window.set_title(&request.title);
      self.last_title = request.title.clone();
    }
    self.on_change = request.on_change.clone();
    self.on_close = request.on_close.clone();
  }

  fn sync_origin(&mut self) {
    let scale = self.window.scale_factor();
    if let Ok(p) = self.window.inner_position() {
      let p = p.to_logical::<f32>(scale);
      self.origin = Offset::new(p.x, p.y);
      self.engine.set_window_origin(self.origin);
    }
  }

  fn sync_size(&mut self) {
    let phys = self.window.inner_size();
    if phys.width == 0 || phys.height == 0 {
      return;
    }
    let scale = (self.window.scale_factor() as f32).max(0.25);
    let size =
      Size::new((phys.width as f32 / scale).max(1.0), (phys.height as f32 / scale).max(1.0));
    if self.engine.resize(size, scale) {
      self.render_thread.resize(size.width, size.height, scale);
    }
  }

  /// Tells the app where the window is now.
  fn report_rect(&self) {
    let size = self.engine.size();
    if let Some(cb) = &self.on_change {
      cb.call(Rect::new(self.origin.x, self.origin.y, size.width, size.height));
    }
  }

  /// Handles an event of this window; `true` asks for a redraw.
  pub fn handle(&mut self, event: &WindowEvent, modifiers: ModifiersState) -> bool {
    match event {
      WindowEvent::CloseRequested => {
        if let Some(cb) = &self.on_close {
          cb.call();
        }
        false
      }
      WindowEvent::Moved(_) => {
        self.sync_origin();
        self.report_rect();
        false
      }
      WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
        self.sync_size();
        self.report_rect();
        true
      }
      WindowEvent::CursorMoved { position, .. } => {
        let pos = self.engine.physical_to_logical(position.x as f32, position.y as f32);
        self.cursor_pos = pos;
        self.engine.dispatch_pointer(PointerEvent::Move(pos))
      }
      WindowEvent::CursorLeft { .. } => self.engine.dispatch_pointer(PointerEvent::Leave),
      WindowEvent::MouseInput { state, button, .. } => {
        let button = match button {
          MouseButton::Left => PointerButton::Primary,
          MouseButton::Right => PointerButton::Secondary,
          MouseButton::Middle => PointerButton::Middle,
          _ => return false,
        };
        let pos = self.cursor_pos;
        self.engine.dispatch_pointer(match state {
          ElementState::Pressed => PointerEvent::Down { pos, button },
          ElementState::Released => PointerEvent::Up { pos, button },
        })
      }
      WindowEvent::MouseWheel { delta, .. } => {
        let (delta_x, delta_y) = scroll_deltas(*delta, self.engine.scale());
        self.engine.dispatch_pointer(PointerEvent::Scroll {
          pos: self.cursor_pos,
          delta_x,
          delta_y,
        })
      }
      WindowEvent::Touch(touch) => {
        let id = PointerId(touch.id);
        let pos = self.engine.physical_to_logical(touch.location.x as f32, touch.location.y as f32);
        self.engine.dispatch_pointer(match touch.phase {
          TouchPhase::Started => PointerEvent::TouchDown { id, pos },
          TouchPhase::Moved => PointerEvent::TouchMove { id, pos },
          TouchPhase::Ended => PointerEvent::TouchUp { id, pos },
          TouchPhase::Cancelled => PointerEvent::TouchCancel { id },
        })
      }
      WindowEvent::Ime(ime) => self.engine.dispatch_ime(match ime.clone() {
        WinitIme::Enabled => ImeEvent::Enabled,
        WinitIme::Preedit(s, range) => ImeEvent::Preedit(s, range),
        WinitIme::Commit(s) => ImeEvent::Commit(s),
        WinitIme::Disabled => ImeEvent::Disabled,
      }),
      WindowEvent::KeyboardInput { event, .. } => {
        let used = self.engine.dispatch_raw(&map_raw_key(event, modifiers));
        match map_winit_key(event, modifiers) {
          Some(key) if !used && event.state == ElementState::Pressed => {
            self.engine.dispatch_key(&key);
            true
          }
          _ => used,
        }
      }
      WindowEvent::RedrawRequested => {
        self.redraw();
        false
      }
      _ => false,
    }
  }

  /// Builds a frame and sends it to the render thread.
  pub fn redraw(&mut self) {
    self.sync_size();
    let tick = self.engine.tick(RenderTimings::default());
    if tick.cursor != self.last_cursor {
      self.window.set_cursor(map_cursor_icon(tick.cursor));
      self.last_cursor = tick.cursor;
    }
    for font in tick.new_fonts {
      self.render_thread.register_font(font);
    }
    if let Some(frame) = tick.frame {
      self.render_thread.submit_frame(frame);
    }
    if tick.request_next_frame {
      self.window.request_redraw();
    }
  }

  #[cfg(all(
    feature = "cpu",
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
  ))]
  pub fn present_softbuffer(&mut self) {
    crate::runner::present_softbuffer(&self.window, &self.render_thread, &mut self.sb);
  }
}

//! Host-driven, embeddable UI engine decoupled from `winit` and concrete render backends.
//!
//! A host (desktop `winit`, web `<canvas>` + worker, iOS `MTKView`, Android `SurfaceView`,
//! or a headless test harness) creates an [`Engine`], feeds resize/input/lifecycle events,
//! calls [`Engine::tick`], and forwards the resulting owned [`Frame`] to a render thread.

use std::rc::Rc;
use std::sync::Arc;

use web_time::Instant;

#[cfg(debug_assertions)]
use crate::PERF_OVERLAY_SIZE;
use crate::accessibility::{
  AccessibilityAction, AccessibilityTree, AccessibilityUpdate, SemanticsId,
  current_accessibility_tree, dispatch_accessibility_action,
};
use crate::app::{
  CursorIcon, allow_window_close, current_app_title, current_cursor_icon, current_max_fps,
  registered_app_fonts, set_system_dark_mode,
};
use crate::media_query::update_host_media_query;
use crate::render::{Frame, Offset, Renderer, Scene, Size};
use crate::text_edit::{ImeEvent, ImeRequest, current_ime_request, dispatch_ime};
use crate::{
  Context, EventKey, EventResult, Node, Padding, PerfLayer, PointerEvent, RawInput, RenderTimings,
  UiExecutor, Widget, dispatch_event, dispatch_pointer, keys, set_exit_handler, set_redraw_waker,
  take_exit_requested,
};

/// Text-measurement surface used on the UI thread by [`Engine`] so layout and display-list
/// recording run independently of the render thread.
pub trait ViewportMeasurer: Renderer {
  /// Updates logical viewport size and HiDPI scale; returns `true` if either changed.
  fn set_viewport(&mut self, size: Size, scale: f32) -> bool;

  /// Current HiDPI scale factor.
  fn scale(&self) -> f32;

  /// Registers a custom font (TTF/OTF/TTC) so UI-thread layout matches the render backend.
  fn register_font(&mut self, data: Vec<u8>);
}

/// Output of one [`Engine::tick`] turn for the host shell and render thread.
#[derive(Debug)]
pub struct EngineTick {
  /// Owned, `Send` main scene frame to rasterize and present on the render thread, if dirty.
  pub frame: Option<Frame>,
  /// Whether the debug perf HUD overlay should be composited on screen.
  pub show_overlay: bool,
  /// Owned, `Send` perf HUD overlay frame when updated.
  pub overlay_frame: Option<Frame>,
  /// Custom fonts added via `App::fonts` since the last tick (forward to render thread).
  pub new_fonts: Vec<Arc<[u8]>>,
  /// Current application / window title.
  pub title: String,
  /// Current cursor icon requested for the pointer.
  pub cursor: CursorIcon,
  /// Active IME / soft-keyboard state when a text input is focused, or `None`.
  pub ime: Option<ImeRequest>,
  /// Incremental semantic accessibility tree update when nodes or focus changed.
  pub accessibility: Option<AccessibilityUpdate>,
  /// `true` if `lobo::exit()` was invoked.
  pub exit_requested: bool,
  /// `true` if an active animation requested a follow-up frame.
  pub request_next_frame: bool,
  /// Active frame-rate cap from `App::max_fps`, if any.
  pub max_fps: Option<u32>,
  /// Whether a `RawInputListener` holds the pointer lock: hide, grab and stop the cursor, and
  /// send raw mouse motion with [`Engine::dispatch_raw`].
  pub pointer_locked: bool,
}

/// Host-driven Lobo UI engine.
///
/// Owns the retained widget [`Node`] tree, [`Scene`], [`PerfLayer`], UI-thread [`UiExecutor`],
/// and UI-side [`ViewportMeasurer`]. Never names a windowing library or pixel backend.
pub struct Engine {
  /// Which window state is this engine's (see `window`).
  id: u64,
  root: Rc<Node>,
  scene: Scene,
  perf: PerfLayer,
  executor: UiExecutor,
  measurer: Box<dyn ViewportMeasurer>,
  #[cfg(debug_assertions)]
  overlay_measurer: Box<dyn ViewportMeasurer>,
  suspended: bool,
  synced_fonts_gen: u64,
  synced_font_count: usize,
  needs_full_redraw: bool,
  last_a11y_tree: AccessibilityTree,
}

impl Engine {
  /// Mounts `widget` with the given UI-side `measurer` and `wake` callback (called from any
  /// thread whenever async work or a signal marks the tree dirty).
  pub fn new(
    widget: Widget,
    measurer: Box<dyn ViewportMeasurer>,
    overlay_measurer: Box<dyn ViewportMeasurer>,
    wake: impl Fn() + Send + Sync + 'static,
  ) -> Result<Self, String> {
    let id = crate::window::new_engine_id();
    crate::window::activate(id);
    LIVE_ENGINES.with(|n| n.set(n.get() + 1));
    let wake_arc: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
    let exec_wake = Arc::clone(&wake_arc);
    let mut executor = UiExecutor::new(move || exec_wake())?;

    let redraw_wake = Arc::clone(&wake_arc);
    set_redraw_waker(Some(Rc::new(move || redraw_wake())));
    let exit_wake = Arc::clone(&wake_arc);
    set_exit_handler(Some(Rc::new(move || exit_wake())));
    let _ = take_exit_requested();

    let initial_size = measurer.size();
    let initial_scale = measurer.scale();
    update_host_media_query(|mq| {
      mq.size = initial_size;
      mq.device_pixel_ratio = initial_scale;
    });

    let root = executor.enter(|| Node::mount(widget, Context::default()));
    executor.poll();

    #[cfg(not(debug_assertions))]
    let _ = overlay_measurer;

    let mut engine = Engine {
      id,
      root,
      scene: Scene::new(),
      perf: PerfLayer::new(),
      executor,
      measurer,
      #[cfg(debug_assertions)]
      overlay_measurer,
      suspended: false,
      synced_fonts_gen: 0,
      synced_font_count: 0,
      needs_full_redraw: true,
      last_a11y_tree: AccessibilityTree::default(),
    };
    let _ = engine.drain_new_fonts();
    Ok(engine)
  }

  /// Logical viewport size currently configured on the UI measurer.
  pub fn size(&self) -> Size {
    crate::window::activate(self.id);
    self.measurer.size()
  }

  /// HiDPI scale factor currently configured on the UI measurer.
  pub fn scale(&self) -> f32 {
    crate::window::activate(self.id);
    self.measurer.scale()
  }

  /// Updates the logical viewport size and HiDPI scale. Returns `true` if either changed.
  pub fn resize(&mut self, size: Size, scale: f32) -> bool {
    crate::window::activate(self.id);
    let changed = self.measurer.set_viewport(size, scale);
    if changed {
      update_host_media_query(|mq| {
        mq.size = size;
        mq.device_pixel_ratio = scale;
      });
      self.scene.invalidate();
      self.needs_full_redraw = true;
    }
    #[cfg(debug_assertions)]
    if self.overlay_measurer.set_viewport(PERF_OVERLAY_SIZE, scale) {
      self.perf.invalidate();
    }
    changed
  }

  /// Updates safe-area insets (notch, status bar, home indicator, system bars) in logical px.
  pub fn set_safe_area(&mut self, padding: Padding) {
    crate::window::activate(self.id);
    self.executor.enter(|| {
      update_host_media_query(|mq| mq.padding = padding);
      self.root.update();
    });
    self.executor.poll();
  }

  /// Updates transient view insets (e.g. mobile soft keyboard height in `insets.bottom`).
  pub fn set_view_insets(&mut self, view_insets: Padding) {
    crate::window::activate(self.id);
    self.executor.enter(|| {
      update_host_media_query(|mq| mq.view_insets = view_insets);
      self.root.update();
    });
    self.executor.poll();
  }

  /// Updates platform accessibility navigation / screen-reader active state.
  pub fn set_accessible_navigation(&mut self, enabled: bool) {
    crate::window::activate(self.id);
    self.executor.enter(|| {
      update_host_media_query(|mq| mq.accessible_navigation = enabled);
      self.root.update();
    });
    self.executor.poll();
  }

  /// Updates platform reduced-motion preference (`MediaQueryData::disable_animations`).
  pub fn set_disable_animations(&mut self, disabled: bool) {
    crate::window::activate(self.id);
    self.executor.enter(|| {
      update_host_media_query(|mq| mq.disable_animations = disabled);
      self.root.update();
    });
    self.executor.poll();
  }

  /// Registers a custom font with the UI-side measurer and invalidates the scene.
  pub fn register_font(&mut self, data: &[u8]) {
    crate::window::activate(self.id);
    self.measurer.register_font(data.to_vec());
    #[cfg(debug_assertions)]
    self.overlay_measurer.register_font(data.to_vec());
    self.scene.invalidate();
    self.needs_full_redraw = true;
  }

  /// Notifies the engine of an OS/browser light/dark theme change.
  pub fn set_system_dark_mode(&mut self, dark: bool) {
    crate::window::activate(self.id);
    self.executor.enter(|| {
      set_system_dark_mode(dark);
      update_host_media_query(|mq| mq.dark_mode = dark);
      self.root.update();
    });
    self.executor.poll();
  }

  /// Marks the engine suspended (e.g. mobile backgrounding). Keeps widget/signal state intact,
  /// pauses animations, and suppresses frame production until [`Engine::resume`].
  pub fn suspend(&mut self) {
    crate::window::activate(self.id);
    self.suspended = true;
  }

  /// Resumes the engine after [`Engine::suspend`], invalidating the scene for a full redraw.
  pub fn resume(&mut self) {
    crate::window::activate(self.id);
    self.suspended = false;
    self.scene.invalidate();
    #[cfg(debug_assertions)]
    self.perf.invalidate();
    self.needs_full_redraw = true;
  }

  /// Returns whether the engine is currently suspended.
  pub fn is_suspended(&self) -> bool {
    crate::window::activate(self.id);
    self.suspended
  }

  /// Invalidates the retained scene so the next [`Engine::tick`] produces a full-canvas frame.
  pub fn invalidate(&mut self) {
    crate::window::activate(self.id);
    self.scene.invalidate();
    #[cfg(debug_assertions)]
    self.perf.invalidate();
    self.needs_full_redraw = true;
  }

  /// Dispatches a keyboard event into the widget tree inside the UI async context.
  pub fn dispatch_key(&mut self, event: &EventKey) -> EventResult {
    crate::window::activate(self.id);
    let res = self.executor.enter(|| {
      let r = dispatch_event(event);
      self.root.update();
      r
    });
    self.executor.poll();
    res
  }

  /// Delivers a physical key or raw mouse motion to the focused / locking `RawInputListener`;
  /// returns whether it was used. A host sends every key press here first, and as an
  /// [`EventKey`] (`dispatch_key`) only when this returns `false`.
  pub fn dispatch_raw(&mut self, input: &RawInput) -> bool {
    crate::window::activate(self.id);
    let handled = self.executor.enter(|| {
      let used = crate::dispatch_raw_input(input);
      self.root.update();
      used
    });
    self.executor.poll();
    handled
  }

  /// Releases the pointer lock (the window lost focus).
  pub fn release_pointer_lock(&mut self) {
    crate::window::activate(self.id);
    crate::set_pointer_lock(None);
  }

  /// Dispatches a logical-pixel pointer event into the widget tree inside the UI async context.
  pub fn dispatch_pointer(&mut self, event: PointerEvent) -> bool {
    crate::window::activate(self.id);
    let handled = self.executor.enter(|| {
      if dispatch_pointer(event) {
        self.root.update();
        true
      } else {
        false
      }
    });
    self.executor.poll();
    handled
  }

  /// Dispatches a platform IME event (preedit / commit / enable / disable) to the focused field.
  pub fn dispatch_ime(&mut self, event: ImeEvent) -> bool {
    crate::window::activate(self.id);
    let handled = self.executor.enter(|| {
      if dispatch_ime(event) {
        self.root.update();
        true
      } else {
        false
      }
    });
    self.executor.poll();
    handled
  }

  /// Dispatches a platform back navigation gesture / Android system back button press.
  /// Returns `true` if handled by an active modal or navigator.
  pub fn dispatch_back(&mut self) -> bool {
    crate::window::activate(self.id);
    self.dispatch_key(&EventKey::new(keys::BACK)) == EventResult::Handled
  }

  /// Dispatches an assistive [`AccessibilityAction`] to the semantic node with `id`.
  pub fn dispatch_accessibility_action(
    &mut self,
    id: SemanticsId,
    action: AccessibilityAction,
  ) -> bool {
    crate::window::activate(self.id);
    let handled = self.executor.enter(|| {
      if dispatch_accessibility_action(id, action) {
        self.root.update();
        true
      } else {
        false
      }
    });
    self.executor.poll();
    handled
  }

  /// Returns a snapshot of the current [`AccessibilityTree`].
  pub fn accessibility_tree(&self) -> AccessibilityTree {
    crate::window::activate(self.id);
    self.last_a11y_tree.clone()
  }

  /// Runs the active `App::on_close_requested` hook inside the UI async context.
  /// Returns `true` if closing is permitted.
  pub fn request_close(&mut self) -> bool {
    crate::window::activate(self.id);
    let allow = self.executor.enter(allow_window_close);
    self.executor.poll();
    allow || take_exit_requested()
  }

  /// Polls pending UI-thread async tasks and returns `true` if `lobo::exit()` was called.
  pub fn poll_async(&mut self) -> bool {
    crate::window::activate(self.id);
    self.executor.poll();
    take_exit_requested()
  }

  /// Runs one UI frame turn: polls async tasks, reconciles dirty signals, lays out if needed,
  /// records changed display lists, and builds owned [`Frame`] batches for the render thread.
  pub fn tick(&mut self, render_timings: RenderTimings) -> EngineTick {
    crate::window::activate(self.id);
    let exit_requested = self.poll_async();
    if self.suspended {
      return EngineTick {
        frame: None,
        show_overlay: false,
        overlay_frame: None,
        new_fonts: Vec::new(),
        title: current_app_title(),
        cursor: current_cursor_icon(),
        ime: None,
        accessibility: None,
        exit_requested,
        request_next_frame: false,
        max_fps: current_max_fps(),
        pointer_locked: false,
      };
    }

    let t_update = Instant::now();
    self.executor.enter(|| {
      self.root.update();
    });
    let exit_requested = exit_requested || self.poll_async();
    let new_fonts = self.drain_new_fonts();
    if self.needs_full_redraw {
      self.scene.invalidate();
      self.needs_full_redraw = false;
    }
    let update_ms = t_update.elapsed().as_secs_f32() * 1000.0;

    let scale = self.measurer.scale();
    let frame =
      self.perf.build_app_frame(&self.root, &mut self.scene, &*self.measurer, scale, update_ms);

    #[cfg(debug_assertions)]
    let (show_overlay, overlay_frame) = if frame.is_some() || self.perf.is_enabled() {
      self.perf.build_overlay_frame(render_timings, &*self.overlay_measurer, scale)
    } else {
      (false, None)
    };
    #[cfg(not(debug_assertions))]
    let (show_overlay, overlay_frame) = {
      let _ = render_timings;
      (false, None)
    };

    let tree_now = current_accessibility_tree(self.measurer.size());
    let delta = tree_now.diff(&self.last_a11y_tree);
    let accessibility = if delta.is_empty() {
      None
    } else {
      self.last_a11y_tree = tree_now;
      Some(delta)
    };

    let request_next_frame = crate::anim::take_frame_request();
    EngineTick {
      frame,
      show_overlay,
      overlay_frame,
      new_fonts,
      title: current_app_title(),
      cursor: current_cursor_icon(),
      ime: current_ime_request(),
      accessibility,
      exit_requested,
      request_next_frame,
      max_fps: current_max_fps(),
      pointer_locked: crate::pointer_lock().is_some(),
    }
  }

  /// Refreshes live CPU/memory/GPU telemetry on the perf HUD without touching the app scene.
  pub fn refresh_perf_live(&mut self) -> Option<Frame> {
    crate::window::activate(self.id);
    #[cfg(debug_assertions)]
    {
      if self.suspended || !self.perf.is_enabled() {
        return None;
      }
      self.perf.refresh_live_frame(&*self.overlay_measurer, self.overlay_measurer.scale())
    }
    #[cfg(not(debug_assertions))]
    {
      None
    }
  }

  /// Returns whether the debug perf HUD is currently enabled.
  pub fn is_perf_enabled(&self) -> bool {
    crate::window::activate(self.id);
    self.perf.is_enabled()
  }

  /// Sets the reported GPU utilization percentage on the perf HUD.
  pub fn set_gpu_percent(&mut self, gpu_percent: Option<f32>) {
    crate::window::activate(self.id);
    self.perf.set_gpu_percent(gpu_percent);
  }

  /// Drains any newly added custom fonts from `App::fonts`, registering them with the UI measurer.
  fn drain_new_fonts(&mut self) -> Vec<Arc<[u8]>> {
    let (generation, fonts) = registered_app_fonts();
    if generation == self.synced_fonts_gen {
      return Vec::new();
    }
    let added = if fonts.len() > self.synced_font_count {
      fonts[self.synced_font_count..].to_vec()
    } else {
      fonts
    };
    for font in &added {
      self.measurer.register_font(font.to_vec());
      #[cfg(debug_assertions)]
      self.overlay_measurer.register_font(font.to_vec());
    }
    self.synced_fonts_gen = generation;
    self.synced_font_count += added.len();
    if !added.is_empty() {
      self.scene.invalidate();
      self.needs_full_redraw = true;
    }
    added
  }

  /// Root [`Node`] handle (for inspection / debugging).
  pub fn root(&self) -> &Rc<Node> {
    crate::window::activate(self.id);
    &self.root
  }

  /// Returns a debug text dump of the current mounted widget tree.
  pub fn debug_tree(&self) -> String {
    crate::window::activate(self.id);
    let mut out = String::new();
    self.root.debug_tree(0, &mut out);
    out
  }

  /// Sets where the window's content starts on the screen, in logical px
  /// ([`window_origin`](crate::window_origin)); hosts with several windows keep it current.
  pub fn set_window_origin(&mut self, origin: Offset) {
    crate::window::activate(self.id);
    crate::window::set_window_origin(origin);
  }

  /// Moves a drag running in another window over this one, at `pos` in this window.
  /// Returns whether a drag is running.
  pub fn drag_over(&mut self, pos: Offset) -> bool {
    crate::window::activate(self.id);
    if !crate::drag::is_active() {
      return false;
    }
    self.executor.enter(|| {
      crate::drag::update(pos);
      self.root.update();
    });
    self.executor.poll();
    true
  }

  /// Drops a drag running in another window on this one, at `pos` in this window.
  /// Returns whether a target here took it.
  pub fn drag_drop(&mut self, pos: Offset) -> bool {
    crate::window::activate(self.id);
    let dropped = self.executor.enter(|| {
      let dropped = crate::drag::finish(pos);
      self.root.update();
      dropped
    });
    self.executor.poll();
    dropped
  }

  /// Helper for tests / embedded hosts: creates a pointer move event from physical coordinates.
  pub fn physical_to_logical(&self, x: f32, y: f32) -> Offset {
    crate::window::activate(self.id);
    let s = self.scale().max(0.25);
    Offset::new(x / s, y / s)
  }
}

impl Drop for Engine {
  fn drop(&mut self) {
    // The tree unmounts (after this) with this engine's window state current.
    crate::window::retire(self.id);
    let last = LIVE_ENGINES.with(|n| {
      n.set(n.get().saturating_sub(1));
      n.get() == 0
    });
    if last {
      set_redraw_waker(None);
      set_exit_handler(None);
      let _ = take_exit_requested();
    }
  }
}

thread_local! {
  static LIVE_ENGINES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

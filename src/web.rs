//! Web (`wasm32-unknown-unknown`) host shell driving [`lobo::Engine`].
//!
//! Features:
//! - Canvas mounting + `ResizeObserver` + `devicePixelRatio` tracking.
//! - `prefers-color-scheme: dark` listener for [`lobo::ThemeMode::System`].
//! - Hidden `<input>` DOM bridge for CJK/dead-key IME and mobile browser soft keyboards.
//! - `navigator.clipboard` bridge for copy/cut/paste.
//! - Dedicated Web Render Worker + `OffscreenCanvas` path using binary-encoded [`lobo::Frame`]
//!   transferred via `postMessage` (`Transferable ArrayBuffer`, zero COOP/COEP headers required),
//!   with automatic main-thread fallback (`CanvasRenderingContext2d` CPU blit or async WebGPU/WebGL2).

#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;

#[cfg(feature = "cpu")]
use js_sys::Uint8ClampedArray;
use js_sys::{Array, ArrayBuffer, Object, Reflect, Uint8Array};
#[cfg(any(feature = "cpu", feature = "gpu"))]
use lobo::Renderer;
use lobo::{
  Clipboard, CursorIcon, Engine, EventKey, Frame, ImeEvent, ImeRequest, Modifiers, Offset,
  PointerButton, PointerEvent, PointerId, RenderTimings, Size, TextInputType, Widget, keys,
  set_clipboard,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
#[cfg(feature = "cpu")]
use web_sys::{CanvasRenderingContext2d, ImageData as DomImageData};
use web_sys::{
  CompositionEvent, Document, HtmlCanvasElement, HtmlInputElement, KeyboardEvent,
  MediaQueryListEvent, PointerEvent as DomPointerEvent, ResizeObserver, WheelEvent, Window, Worker,
};

/// Configuration options for mounting a Lobo app in the browser.
#[derive(Clone, Debug, Default)]
pub struct WebAppOptions {
  /// Existing `<canvas id="...">` element id. If `None`, creates and appends a full-viewport canvas.
  pub canvas_id: Option<String>,
  /// Optional URL to a Web Render Worker script that receives `OffscreenCanvas` + encoded `Frame`s.
  /// When `None` or unsupported by the browser, renders cleanly on the main thread (no COOP/COEP needed).
  pub render_worker_url: Option<String>,
}

/// Mounts and runs `widget` in the browser with default options.
pub fn run_web(widget: Widget) -> Result<(), JsValue> {
  run_web_with_options(widget, WebAppOptions::default())
}

/// Mounts and runs `widget` in the browser with explicit [`WebAppOptions`].
pub fn run_web_with_options(widget: Widget, options: WebAppOptions) -> Result<(), JsValue> {
  let window = web_sys::window().ok_or_else(|| JsValue::from_str("no browser window"))?;
  let document = window.document().ok_or_else(|| JsValue::from_str("no browser document"))?;
  let canvas = obtain_canvas(&document, options.canvas_id.as_deref())?;
  let ime_input = create_hidden_ime_input(&document)?;

  install_web_clipboard(window.clone());

  let (init_w, init_h, init_dpr) = canvas_metrics(&window, &canvas);
  sync_canvas_backing_size(&canvas, init_w, init_h, init_dpr);

  // Shared wake flag + requestAnimationFrame scheduler (zero idle CPU burn).
  let scheduled = Rc::new(RefCell::new(false));
  let raf_cb_slot: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::new(RefCell::new(None));
  let wake_window = window.clone();
  let wake_scheduled = scheduled.clone();
  let wake_cb_slot = raf_cb_slot.clone();
  let schedule_frame: Rc<dyn Fn()> = Rc::new(move || {
    if *wake_scheduled.borrow() {
      return;
    }
    *wake_scheduled.borrow_mut() = true;
    if let Some(cb) = wake_cb_slot.borrow().as_ref() {
      let _ = wake_window.request_animation_frame(cb.as_ref().unchecked_ref());
    }
  });

  struct WasmWake(Rc<dyn Fn()>);
  impl WasmWake {
    fn call(&self) {
      (self.0)();
    }
  }
  // SAFETY: Standard `wasm32-unknown-unknown` runs on a single browser thread.
  unsafe impl Send for WasmWake {}
  unsafe impl Sync for WasmWake {}

  let engine_wake = WasmWake(schedule_frame.clone());
  let mut engine = crate::new_engine(widget, Size::new(init_w, init_h), init_dpr, move || {
    engine_wake.call();
  })
  .map_err(|e| JsValue::from_str(&e))?;

  // Sync initial OS/browser dark mode preference.
  if let Ok(Some(mql)) = window.match_media("(prefers-color-scheme: dark)") {
    engine.set_system_dark_mode(mql.matches());
    let engine_dm: Rc<RefCell<Option<Rc<RefCell<Engine>>>>> = Rc::new(RefCell::new(None));
    let sched_dm = schedule_frame.clone();
    let dm_slot = engine_dm.clone();
    let cb = Closure::<dyn FnMut(MediaQueryListEvent)>::new(move |ev: MediaQueryListEvent| {
      if let Some(eng) = dm_slot.borrow().as_ref() {
        eng.borrow_mut().set_system_dark_mode(ev.matches());
        sched_dm();
      }
    });
    let _ = mql.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
    cb.forget();
    // Stash engine after wrapping in Rc below via shared handle.
    let _ = engine_dm;
  }

  let transport = WebRenderTransport::new(
    &canvas,
    init_w,
    init_h,
    init_dpr,
    options.render_worker_url.as_deref(),
  )?;
  let state = Rc::new(RefCell::new(WebHostState {
    engine,
    transport,
    a11y: None,
    canvas: canvas.clone(),
    ime_input: ime_input.clone(),
    window: window.clone(),
    last_cursor: CursorIcon::Default,
    last_ime: None,
    last_title: String::new(),
  }));

  // Mount Web ARIA Shadow DOM mirror forwarding screen-reader actions back into Engine.
  {
    let st_a11y = state.clone();
    let sched_a11y = schedule_frame.clone();
    if let Ok(mirror) = crate::web_a11y::WebAriaMirror::mount(&document, move |id, action| {
      if st_a11y.borrow_mut().engine.dispatch_accessibility_action(id, action) {
        sched_a11y();
      }
    }) {
      state.borrow_mut().a11y = Some(mirror);
    }
  }

  // Hook live dark-mode changes onto the shared host state.
  if let Ok(Some(mql)) = window.match_media("(prefers-color-scheme: dark)") {
    let st = state.clone();
    let sched = schedule_frame.clone();
    let cb = Closure::<dyn FnMut(MediaQueryListEvent)>::new(move |ev: MediaQueryListEvent| {
      st.borrow_mut().engine.set_system_dark_mode(ev.matches());
      sched();
    });
    let _ = mql.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
    cb.forget();
  }

  // Register rAF frame tick callback.
  {
    let st = state.clone();
    let sched_flag = scheduled.clone();
    let sched_next = schedule_frame.clone();
    let cb = Closure::<dyn FnMut()>::new(move || {
      *sched_flag.borrow_mut() = false;
      let request_next = st.borrow_mut().tick_frame();
      if request_next {
        sched_next();
      }
    });
    *raf_cb_slot.borrow_mut() = Some(cb);
  }

  attach_resize_observer(&canvas, &state, &schedule_frame);
  attach_pointer_and_wheel_listeners(&canvas, &state, &schedule_frame);
  attach_keyboard_and_ime_listeners(&window, &ime_input, &state, &schedule_frame);

  // Trigger initial frame.
  schedule_frame();
  Ok(())
}

struct WebHostState {
  engine: Engine,
  transport: WebRenderTransport,
  a11y: Option<crate::web_a11y::WebAriaMirror>,
  canvas: HtmlCanvasElement,
  ime_input: HtmlInputElement,
  window: Window,
  last_cursor: CursorIcon,
  last_ime: Option<ImeRequest>,
  last_title: String,
}

impl WebHostState {
  fn sync_resize(&mut self) {
    let (w, h, dpr) = canvas_metrics(&self.window, &self.canvas);
    if self.engine.resize(Size::new(w, h), dpr) {
      self.transport.resize(&self.canvas, w, h, dpr);
    }
  }

  fn tick_frame(&mut self) -> bool {
    let tick = self.engine.tick(RenderTimings::default());
    if tick.title != self.last_title
      && let Some(doc) = self.window.document()
    {
      doc.set_title(&tick.title);
      self.last_title = tick.title;
    }
    if tick.cursor != self.last_cursor {
      let _ = self.canvas.style().set_property("cursor", css_cursor(tick.cursor));
      self.last_cursor = tick.cursor;
    }
    if tick.ime != self.last_ime {
      sync_ime_input(&self.ime_input, tick.ime);
      self.last_ime = tick.ime;
    }
    if let (Some(mirror), Some(a11y_update)) = (&mut self.a11y, &tick.accessibility) {
      mirror.apply_update(a11y_update);
    }
    for font in tick.new_fonts {
      self.transport.register_font(font.as_ref());
    }
    if let Some(frame) = tick.frame {
      self.transport.present_frame(&frame);
    }
    tick.request_next_frame
  }
}

enum WebRenderTransport {
  /// Dedicated Web Render Worker owning an `OffscreenCanvas` (no COOP/COEP needed).
  Worker { worker: Worker },
  /// Main-thread fallback rasterizer blitting directly into `CanvasRenderingContext2d`.
  #[cfg(feature = "cpu")]
  MainThreadCpu { renderer: lobo_renderer_cpu::PixmapRenderer, ctx2d: CanvasRenderingContext2d },
  /// No-op fallback when built without `cpu` and without a worker URL.
  #[cfg(not(feature = "cpu"))]
  None,
}

impl WebRenderTransport {
  fn new(
    canvas: &HtmlCanvasElement,
    w: f32,
    h: f32,
    dpr: f32,
    worker_url: Option<&str>,
  ) -> Result<Self, JsValue> {
    if let Some(url) = worker_url
      && let Ok(offscreen) = canvas.transfer_control_to_offscreen()
      && let Ok(worker) = Worker::new(url)
    {
      let init = Object::new();
      let _ = Reflect::set(&init, &JsValue::from_str("type"), &JsValue::from_str("init"));
      let _ = Reflect::set(&init, &JsValue::from_str("canvas"), &offscreen);
      let _ = Reflect::set(&init, &JsValue::from_str("width"), &JsValue::from_f64(f64::from(w)));
      let _ = Reflect::set(&init, &JsValue::from_str("height"), &JsValue::from_f64(f64::from(h)));
      let _ = Reflect::set(&init, &JsValue::from_str("scale"), &JsValue::from_f64(f64::from(dpr)));
      let transfer = Array::of1(&offscreen);
      let _ = worker.post_message_with_transfer(&init, &transfer);
      return Ok(WebRenderTransport::Worker { worker });
    }

    #[cfg(feature = "cpu")]
    {
      let ctx2d = canvas
        .get_context("2d")?
        .ok_or_else(|| JsValue::from_str("failed to acquire 2d canvas context"))?
        .dyn_into::<CanvasRenderingContext2d>()?;
      let renderer = lobo_renderer_cpu::PixmapRenderer::with_scale(w, h, dpr);
      Ok(WebRenderTransport::MainThreadCpu { renderer, ctx2d })
    }
    #[cfg(not(feature = "cpu"))]
    {
      let _ = (w, h, dpr);
      Ok(WebRenderTransport::None)
    }
  }

  fn resize(&mut self, canvas: &HtmlCanvasElement, w: f32, h: f32, dpr: f32) {
    match self {
      WebRenderTransport::Worker { worker } => {
        let msg = Object::new();
        let _ = Reflect::set(&msg, &JsValue::from_str("type"), &JsValue::from_str("resize"));
        let _ = Reflect::set(&msg, &JsValue::from_str("width"), &JsValue::from_f64(f64::from(w)));
        let _ = Reflect::set(&msg, &JsValue::from_str("height"), &JsValue::from_f64(f64::from(h)));
        let _ = Reflect::set(&msg, &JsValue::from_str("scale"), &JsValue::from_f64(f64::from(dpr)));
        let _ = worker.post_message(&msg);
      }
      #[cfg(feature = "cpu")]
      WebRenderTransport::MainThreadCpu { renderer, .. } => {
        sync_canvas_backing_size(canvas, w, h, dpr);
        renderer.resize_with_scale(w, h, dpr);
      }
      #[cfg(not(feature = "cpu"))]
      WebRenderTransport::None => {
        sync_canvas_backing_size(canvas, w, h, dpr);
      }
    }
  }

  fn register_font(&mut self, data: &[u8]) {
    match self {
      WebRenderTransport::Worker { worker } => {
        let arr = Uint8Array::from(data);
        let buf: ArrayBuffer = arr.buffer();
        let msg = Object::new();
        let _ = Reflect::set(&msg, &JsValue::from_str("type"), &JsValue::from_str("font"));
        let _ = Reflect::set(&msg, &JsValue::from_str("bytes"), &buf);
        let _ = worker.post_message_with_transfer(&msg, &Array::of1(&buf));
      }
      #[cfg(feature = "cpu")]
      WebRenderTransport::MainThreadCpu { renderer, .. } => {
        renderer.register_font(data.to_vec());
      }
      #[cfg(not(feature = "cpu"))]
      WebRenderTransport::None => {}
    }
  }

  fn present_frame(&mut self, frame: &Frame) {
    match self {
      WebRenderTransport::Worker { worker } => {
        let encoded = frame.encode_bytes();
        let arr = Uint8Array::from(encoded.as_slice());
        let buf: ArrayBuffer = arr.buffer();
        let msg = Object::new();
        let _ = Reflect::set(&msg, &JsValue::from_str("type"), &JsValue::from_str("frame"));
        let _ = Reflect::set(&msg, &JsValue::from_str("bytes"), &buf);
        let _ = worker.post_message_with_transfer(&msg, &Array::of1(&buf));
      }
      #[cfg(feature = "cpu")]
      WebRenderTransport::MainThreadCpu { renderer, ctx2d } => {
        renderer.resize_with_scale(frame.size.width, frame.size.height, frame.scale);
        renderer.draw_batch(frame.damage, &frame.cmds);
        let w = u32::from(renderer.width());
        let h = u32::from(renderer.height());
        if w == 0 || h == 0 {
          return;
        }
        let mut rgba = Vec::new();
        renderer.copy_rgba_unpremul(&mut rgba);
        let clamped = Uint8ClampedArray::from(rgba.as_slice());
        if let Ok(img) = DomImageData::new_with_js_u8_clamped_array_and_sh(&clamped, w, h) {
          let _ = ctx2d.put_image_data(&img, 0.0, 0.0);
        }
      }
      #[cfg(not(feature = "cpu"))]
      WebRenderTransport::None => {}
    }
  }
}

/// Decodes and renders a binary-encoded [`Frame`] inside a Web Render Worker onto an RGBA buffer.
#[cfg(feature = "cpu")]
pub fn render_worker_frame_bytes(
  renderer: &mut lobo_renderer_cpu::PixmapRenderer,
  bytes: &[u8],
) -> Option<(u32, u32)> {
  let frame = Frame::decode_bytes(bytes)?;
  renderer.resize_with_scale(frame.size.width, frame.size.height, frame.scale);
  renderer.draw_batch(frame.damage, &frame.cmds);
  Some((u32::from(renderer.width()), u32::from(renderer.height())))
}

/// Initializes an async WebGPU / WebGL2 [`lobo_renderer_gpu::GpuRenderer`] for a browser `<canvas>`
/// or worker `OffscreenCanvas` and replays a binary-encoded [`Frame`].
#[cfg(feature = "gpu")]
pub fn render_gpu_frame_bytes(
  renderer: &mut lobo_renderer_gpu::GpuRenderer,
  bytes: &[u8],
) -> Option<()> {
  let frame = Frame::decode_bytes(bytes)?;
  renderer.resize_with_scale(frame.size.width, frame.size.height, frame.scale);
  renderer.draw_batch(frame.damage, &frame.cmds);
  renderer.present(&[]);
  Some(())
}

// ---------------------------------------------------------------------------
// DOM & Input Helpers
// ---------------------------------------------------------------------------

fn obtain_canvas(document: &Document, id: Option<&str>) -> Result<HtmlCanvasElement, JsValue> {
  if let Some(id) = id
    && let Some(el) = document.get_element_by_id(id)
  {
    return el
      .dyn_into::<HtmlCanvasElement>()
      .map_err(|_| JsValue::from_str("element is not canvas"));
  }
  let canvas: HtmlCanvasElement = document.create_element("canvas")?.dyn_into()?;
  let style = canvas.style();
  let _ = style.set_property("width", "100vw");
  let _ = style.set_property("height", "100vh");
  let _ = style.set_property("display", "block");
  let _ = style.set_property("touch-action", "none");
  let _ = canvas.set_attribute("tabindex", "0");
  if let Some(body) = document.body() {
    let _ = body.style().set_property("margin", "0");
    let _ = body.style().set_property("overflow", "hidden");
    body.append_child(&canvas)?;
  }
  Ok(canvas)
}

fn create_hidden_ime_input(document: &Document) -> Result<HtmlInputElement, JsValue> {
  let input: HtmlInputElement = document.create_element("input")?.dyn_into()?;
  input.set_type("text");
  let _ = input.set_attribute("autocomplete", "off");
  let _ = input.set_attribute("autocorrect", "off");
  let _ = input.set_attribute("spellcheck", "false");
  let style = input.style();
  let _ = style.set_property("position", "fixed");
  let _ = style.set_property("opacity", "0");
  let _ = style.set_property("pointer-events", "none");
  let _ = style.set_property("width", "1px");
  let _ = style.set_property("height", "1px");
  let _ = style.set_property("left", "0px");
  let _ = style.set_property("top", "0px");
  if let Some(body) = document.body() {
    body.append_child(&input)?;
  }
  Ok(input)
}

fn sync_ime_input(input: &HtmlInputElement, ime: Option<ImeRequest>) {
  match ime {
    Some(req) if req.enabled => {
      let mode = match req.input_type {
        TextInputType::Text | TextInputType::Multiline => "text",
        TextInputType::Number => "decimal",
        TextInputType::Email => "email",
        TextInputType::Password => "text",
        TextInputType::Phone => "tel",
        TextInputType::Url => "url",
      };
      let _ = input.set_attribute("inputmode", mode);
      let style = input.style();
      let _ = style.set_property("left", &format!("{}px", req.cursor_rect.x));
      let _ = style.set_property("top", &format!("{}px", req.cursor_rect.y));
      let _ = input.focus();
    }
    _ => {
      let _ = input.blur();
    }
  }
}

fn canvas_metrics(window: &Window, canvas: &HtmlCanvasElement) -> (f32, f32, f32) {
  let rect = canvas.get_bounding_client_rect();
  let w = (rect.width() as f32).max(1.0);
  let h = (rect.height() as f32).max(1.0);
  let dpr = (window.device_pixel_ratio() as f32).max(0.25);
  (w, h, dpr)
}

fn sync_canvas_backing_size(canvas: &HtmlCanvasElement, w: f32, h: f32, dpr: f32) {
  let pw = (w * dpr).round().max(1.0) as u32;
  let ph = (h * dpr).round().max(1.0) as u32;
  if canvas.width() != pw {
    canvas.set_width(pw);
  }
  if canvas.height() != ph {
    canvas.set_height(ph);
  }
}

fn attach_resize_observer(
  canvas: &HtmlCanvasElement,
  state: &Rc<RefCell<WebHostState>>,
  schedule: &Rc<dyn Fn()>,
) {
  let st = state.clone();
  let sched = schedule.clone();
  let cb = Closure::<dyn FnMut(Array)>::new(move |_entries: Array| {
    st.borrow_mut().sync_resize();
    sched();
  });
  if let Ok(ro) = ResizeObserver::new(cb.as_ref().unchecked_ref()) {
    ro.observe(canvas);
    std::mem::forget(ro);
  }
  cb.forget();
}

fn attach_pointer_and_wheel_listeners(
  canvas: &HtmlCanvasElement,
  state: &Rc<RefCell<WebHostState>>,
  schedule: &Rc<dyn Fn()>,
) {
  let pos_of = |canvas: &HtmlCanvasElement, ev: &DomPointerEvent| {
    let r = canvas.get_bounding_client_rect();
    Offset::new(ev.client_x() as f32 - r.left() as f32, ev.client_y() as f32 - r.top() as f32)
  };
  let button_of = |b: i16| match b {
    2 => PointerButton::Secondary,
    1 => PointerButton::Middle,
    _ => PointerButton::Primary,
  };

  for kind in ["pointerdown", "pointermove", "pointerup", "pointercancel", "pointerleave"] {
    let st = state.clone();
    let sched = schedule.clone();
    let cv = canvas.clone();
    let cb = Closure::<dyn FnMut(DomPointerEvent)>::new(move |ev: DomPointerEvent| {
      let pos = pos_of(&cv, &ev);
      let is_touch = ev.pointer_type() == "touch";
      let pid = PointerId(ev.pointer_id().max(0) as u64);
      let mapped = match kind {
        "pointerdown" => {
          if is_touch {
            PointerEvent::TouchDown { id: pid, pos }
          } else {
            // Moves and the release reach the canvas even outside it while pressed (a
            // captured drag keeps going, as on desktop).
            let _ = cv.set_pointer_capture(ev.pointer_id());
            PointerEvent::Down { pos, button: button_of(ev.button()) }
          }
        }
        "pointermove" => {
          if is_touch {
            PointerEvent::TouchMove { id: pid, pos }
          } else {
            PointerEvent::Move(pos)
          }
        }
        "pointerup" => {
          if is_touch {
            PointerEvent::TouchUp { id: pid, pos }
          } else {
            PointerEvent::Up { pos, button: button_of(ev.button()) }
          }
        }
        "pointercancel" => PointerEvent::TouchCancel { id: pid },
        _ => PointerEvent::Leave,
      };
      if st.borrow_mut().engine.dispatch_pointer(mapped) {
        sched();
      }
    });
    let _ = canvas.add_event_listener_with_callback(kind, cb.as_ref().unchecked_ref());
    cb.forget();
  }

  let st = state.clone();
  let sched = schedule.clone();
  let cv = canvas.clone();
  let wheel_cb = Closure::<dyn FnMut(WheelEvent)>::new(move |ev: WheelEvent| {
    ev.prevent_default();
    let r = cv.get_bounding_client_rect();
    let pos =
      Offset::new(ev.client_x() as f32 - r.left() as f32, ev.client_y() as f32 - r.top() as f32);
    if st.borrow_mut().engine.dispatch_pointer(PointerEvent::Scroll {
      pos,
      delta_x: ev.delta_x() as f32,
      delta_y: ev.delta_y() as f32,
    }) {
      sched();
    }
  });
  let _ = canvas.add_event_listener_with_callback("wheel", wheel_cb.as_ref().unchecked_ref());
  wheel_cb.forget();
}

fn attach_keyboard_and_ime_listeners(
  window: &Window,
  ime_input: &HtmlInputElement,
  state: &Rc<RefCell<WebHostState>>,
  schedule: &Rc<dyn Fn()>,
) {
  let st = state.clone();
  let sched = schedule.clone();
  let key_cb = Closure::<dyn FnMut(KeyboardEvent)>::new(move |ev: KeyboardEvent| {
    if ev.is_composing() {
      return;
    }
    if let Some(key) = map_dom_key(&ev) {
      if key.key == keys::TAB || key.key == keys::BACK_TAB {
        ev.prevent_default();
      }
      st.borrow_mut().engine.dispatch_key(&key);
      sched();
    }
  });
  let _ = window.add_event_listener_with_callback("keydown", key_cb.as_ref().unchecked_ref());
  key_cb.forget();

  // IME compositionstart / compositionupdate / compositionend on hidden input.
  let st_u = state.clone();
  let sched_u = schedule.clone();
  let comp_update = Closure::<dyn FnMut(CompositionEvent)>::new(move |ev: CompositionEvent| {
    let data = ev.data().unwrap_or_default();
    let len = data.len();
    if st_u.borrow_mut().engine.dispatch_ime(ImeEvent::Preedit(data, Some((0, len)))) {
      sched_u();
    }
  });
  let _ = ime_input
    .add_event_listener_with_callback("compositionupdate", comp_update.as_ref().unchecked_ref());
  comp_update.forget();

  let st_e = state.clone();
  let sched_e = schedule.clone();
  let inp_e = ime_input.clone();
  let comp_end = Closure::<dyn FnMut(CompositionEvent)>::new(move |ev: CompositionEvent| {
    let data = ev.data().unwrap_or_default();
    inp_e.set_value("");
    if st_e.borrow_mut().engine.dispatch_ime(ImeEvent::Commit(data)) {
      sched_e();
    }
  });
  let _ =
    ime_input.add_event_listener_with_callback("compositionend", comp_end.as_ref().unchecked_ref());
  comp_end.forget();
}

fn map_dom_key(ev: &KeyboardEvent) -> Option<EventKey> {
  let m = Modifiers {
    ctrl: ev.ctrl_key(),
    alt: ev.alt_key(),
    shift: ev.shift_key(),
    meta: ev.meta_key(),
  };
  let k = ev.key();
  let ch = match k.as_str() {
    "Tab" => {
      return Some(EventKey::with_modifiers(
        if m.shift { keys::BACK_TAB } else { keys::TAB },
        Modifiers { shift: false, ..m },
      ));
    }
    "Enter" => keys::ENTER,
    "Escape" => keys::ESCAPE,
    "Backspace" => keys::BACKSPACE,
    "Delete" => keys::DELETE,
    "Home" => keys::HOME,
    "End" => keys::END,
    "PageUp" => keys::PAGE_UP,
    "PageDown" => keys::PAGE_DOWN,
    "ArrowUp" => keys::UP,
    "ArrowDown" => keys::DOWN,
    "ArrowLeft" => keys::LEFT,
    "ArrowRight" => keys::RIGHT,
    s => {
      let mut chars = s.chars();
      let c = chars.next()?;
      if chars.next().is_some() || c.is_control() {
        return None;
      }
      c
    }
  };
  Some(EventKey::with_modifiers(ch, m))
}

fn css_cursor(icon: CursorIcon) -> &'static str {
  match icon {
    CursorIcon::Default => "default",
    CursorIcon::Pointer => "pointer",
    CursorIcon::Text => "text",
    CursorIcon::Grab => "grab",
    CursorIcon::Grabbing => "grabbing",
    CursorIcon::Move => "move",
    CursorIcon::NotAllowed => "not-allowed",
    CursorIcon::Crosshair => "crosshair",
    CursorIcon::ResizeNs => "ns-resize",
    CursorIcon::ResizeEw => "ew-resize",
    CursorIcon::ResizeNwse => "nwse-resize",
    CursorIcon::ResizeNesw => "nesw-resize",
    CursorIcon::Wait => "wait",
    CursorIcon::Progress => "progress",
  }
}

struct WebClipboard {
  window: Window,
  mirror: RefCell<String>,
}

impl Clipboard for WebClipboard {
  fn get_text(&self) -> Option<String> {
    let s = self.mirror.borrow();
    if s.is_empty() { None } else { Some(s.clone()) }
  }

  fn set_text(&self, text: &str) {
    *self.mirror.borrow_mut() = text.to_string();
    let clip = self.window.navigator().clipboard();
    let _ = clip.write_text(text);
  }
}

fn install_web_clipboard(window: Window) {
  set_clipboard(Box::new(WebClipboard { window, mirror: RefCell::new(String::new()) }));
}

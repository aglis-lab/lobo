//! Embeddable C ABI host bridge over [`lobo::Engine`] for iOS (`UIView`/`MTKView`),
//! Android (`SurfaceView`/`View` via JNI), and native C/C++/Swift/Kotlin hosts.
//!
//! Matching C header: `include/lobo.h`.

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

#[cfg(feature = "embedded-cpu")]
use lobo::Renderer;
use lobo::{
  CursorIcon, Engine, EventKey, ImeEvent, Modifiers, Offset, Padding, PointerEvent, PointerId,
  RenderTimings, Size, TextInputType, Widget, clipboard_read, clipboard_write,
};

type AppFactory = fn() -> Widget;

static APP_FACTORY: OnceLock<Mutex<Option<AppFactory>>> = OnceLock::new();

/// Registers the root [`struct@Widget`] constructor used by [`lobo_engine_create`].
/// Call once during library initialization on iOS/Android before creating a `LoboView`.
pub fn register_app_factory(factory: AppFactory) {
  let slot = APP_FACTORY.get_or_init(|| Mutex::new(None));
  if let Ok(mut guard) = slot.lock() {
    *guard = Some(factory);
  }
}

/// Callback invoked from any thread when the UI engine needs a redraw tick.
pub type LoboWakeCallback = extern "C" fn(user_data: *mut c_void);

/// Touch phase codes matching `include/lobo.h`.
pub const LOBO_TOUCH_DOWN: u32 = 0;
pub const LOBO_TOUCH_MOVE: u32 = 1;
pub const LOBO_TOUCH_UP: u32 = 2;
pub const LOBO_TOUCH_CANCEL: u32 = 3;

/// Summary returned from [`lobo_engine_tick`] to synchronize native IME, soft keyboard,
/// cursor, and animation scheduling.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LoboTickInfo {
  pub has_frame: bool,
  pub request_next_frame: bool,
  pub exit_requested: bool,
  pub ime_enabled: bool,
  pub ime_input_type: u32,
  pub ime_x: f32,
  pub ime_y: f32,
  pub ime_width: f32,
  pub ime_height: f32,
  pub cursor_icon: u32,
  pub pixel_width: u32,
  pub pixel_height: u32,
}

/// Opaque engine handle owned by the native host view.
pub struct LoboEngineHandle {
  engine: Engine,
  #[cfg(feature = "embedded-cpu")]
  pixmap: lobo_renderer_cpu::PixmapRenderer,
  #[cfg(feature = "embedded-cpu")]
  rgba_bytes: Vec<u8>,
}

struct SendPtr(*mut c_void);
impl SendPtr {
  fn get(&self) -> *mut c_void {
    self.0
  }
}
// SAFETY: Host wake callbacks are required by `include/lobo.h` to be thread-safe.
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}

/// Creates an embedded Lobo engine backed by the factory registered via [`register_app_factory`].
///
/// # Safety
/// `wake_cb` (when non-null) must be safe to call from any thread with `user_data` until
/// [`lobo_engine_destroy`] is called.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_create(
  width: f32,
  height: f32,
  scale: f32,
  wake_cb: Option<LoboWakeCallback>,
  user_data: *mut c_void,
) -> *mut LoboEngineHandle {
  let factory = APP_FACTORY.get().and_then(|m| m.lock().ok()).and_then(|g| *g);
  let widget = match factory {
    Some(f) => f(),
    None => lobo::ui!(lobo::Container {}),
  };
  let size = Size::new(width.max(1.0), height.max(1.0));
  let scale = scale.max(0.25);
  let ud = SendPtr(user_data);
  let engine = match crate::new_engine(widget, size, scale, move || {
    if let Some(cb) = wake_cb {
      cb(ud.get());
    }
  }) {
    Ok(e) => e,
    Err(_) => return std::ptr::null_mut(),
  };
  let handle = Box::new(LoboEngineHandle {
    engine,
    #[cfg(feature = "embedded-cpu")]
    pixmap: lobo_renderer_cpu::PixmapRenderer::with_scale(size.width, size.height, scale),
    #[cfg(feature = "embedded-cpu")]
    rgba_bytes: Vec::new(),
  });
  Box::into_raw(handle)
}

/// Destroys a handle created by [`lobo_engine_create`].
///
/// # Safety
/// `handle` must be null or a valid pointer returned by [`lobo_engine_create`] and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_destroy(handle: *mut LoboEngineHandle) {
  if !handle.is_null() {
    // SAFETY: pointer originated from `Box::into_raw` in `lobo_engine_create`.
    unsafe {
      drop(Box::from_raw(handle));
    }
  }
}

/// Resizes the logical viewport and HiDPI scale.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_resize(
  handle: *mut LoboEngineHandle,
  width: f32,
  height: f32,
  scale: f32,
) {
  let Some(h) = (unsafe { handle.as_mut() }) else { return };
  let w = width.max(1.0);
  let ht = height.max(1.0);
  let sc = scale.max(0.25);
  h.engine.resize(Size::new(w, ht), sc);
  #[cfg(feature = "embedded-cpu")]
  h.pixmap.resize_with_scale(w, ht, sc);
}

/// Updates safe-area insets (notch, status bar, home indicator, system bars) in logical px.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_set_safe_area(
  handle: *mut LoboEngineHandle,
  left: f32,
  top: f32,
  right: f32,
  bottom: f32,
) {
  let Some(h) = (unsafe { handle.as_mut() }) else { return };
  h.engine.set_safe_area(Padding { left, top, right, bottom });
}

/// Updates transient view insets (e.g. mobile soft keyboard height in `bottom`) in logical px.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_set_view_insets(
  handle: *mut LoboEngineHandle,
  left: f32,
  top: f32,
  right: f32,
  bottom: f32,
) {
  let Some(h) = (unsafe { handle.as_mut() }) else { return };
  h.engine.set_view_insets(Padding { left, top, right, bottom });
}

/// Updates OS light/dark theme preference.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_set_dark_mode(handle: *mut LoboEngineHandle, dark: bool) {
  let Some(h) = (unsafe { handle.as_mut() }) else { return };
  h.engine.set_system_dark_mode(dark);
}

/// Suspends frame production when the mobile app enters background.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_suspend(handle: *mut LoboEngineHandle) {
  let Some(h) = (unsafe { handle.as_mut() }) else { return };
  h.engine.suspend();
}

/// Resumes frame production after backgrounding and schedules a full redraw.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_resume(handle: *mut LoboEngineHandle) {
  let Some(h) = (unsafe { handle.as_mut() }) else { return };
  h.engine.resume();
}

/// Dispatches a multi-touch event (`phase`: 0=Down, 1=Move, 2=Up, 3=Cancel) in logical px.
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_touch(
  handle: *mut LoboEngineHandle,
  phase: u32,
  pointer_id: u64,
  x: f32,
  y: f32,
) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  let id = PointerId(pointer_id);
  let pos = Offset::new(x, y);
  let ev = match phase {
    LOBO_TOUCH_DOWN => PointerEvent::TouchDown { id, pos },
    LOBO_TOUCH_MOVE => PointerEvent::TouchMove { id, pos },
    LOBO_TOUCH_UP => PointerEvent::TouchUp { id, pos },
    _ => PointerEvent::TouchCancel { id },
  };
  h.engine.dispatch_pointer(ev)
}

/// Dispatches a keyboard event (`modifiers`: bit 0=ctrl, 1=alt, 2=shift, 3=meta).
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_key(
  handle: *mut LoboEngineHandle,
  codepoint: u32,
  modifiers: u32,
) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  let Some(ch) = char::from_u32(codepoint) else { return false };
  let mods = Modifiers {
    ctrl: (modifiers & 1) != 0,
    alt: (modifiers & 2) != 0,
    shift: (modifiers & 4) != 0,
    meta: (modifiers & 8) != 0,
  };
  h.engine.dispatch_key(&EventKey::with_modifiers(ch, mods)) == lobo::EventResult::Handled
}

/// Dispatches an active IME preedit (composition) UTF-8 string.
///
/// # Safety
/// `handle` must be valid, and `utf8_ptr` must be valid for `len` bytes when `len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_ime_preedit(
  handle: *mut LoboEngineHandle,
  utf8_ptr: *const u8,
  len: usize,
) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  let text = unsafe { read_utf8_slice(utf8_ptr, len) };
  let byte_len = text.len();
  h.engine.dispatch_ime(ImeEvent::Preedit(text, Some((0, byte_len))))
}

/// Dispatches a finalized IME commit UTF-8 string (also used by iOS `UIKeyInput.insertText` and
/// Android `InputConnection.commitText`).
///
/// # Safety
/// `handle` must be valid, and `utf8_ptr` must be valid for `len` bytes when `len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_ime_commit(
  handle: *mut LoboEngineHandle,
  utf8_ptr: *const u8,
  len: usize,
) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  let text = unsafe { read_utf8_slice(utf8_ptr, len) };
  h.engine.dispatch_ime(ImeEvent::Commit(text))
}

/// Dispatches a platform back navigation gesture / Android system Back press.
/// Returns `true` if handled by an open modal or [`lobo::Navigator`].
///
/// # Safety
/// `handle` must be a valid pointer from [`lobo_engine_create`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_back(handle: *mut LoboEngineHandle) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  h.engine.dispatch_back()
}

/// Pushes text from the native OS clipboard (`UIPasteboard` / `ClipboardManager`) into Lobo.
///
/// # Safety
/// `utf8_ptr` must be valid for `len` bytes when `len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_set_clipboard(utf8_ptr: *const u8, len: usize) {
  let text = unsafe { read_utf8_slice(utf8_ptr, len) };
  clipboard_write(&text);
}

/// Copies Lobo's latest clipboard text into `out_buf` (up to `cap` bytes) and returns total length.
///
/// # Safety
/// `out_buf` must be valid for `cap` writable bytes when `cap > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_get_clipboard(out_buf: *mut u8, cap: usize) -> usize {
  let Some(text) = clipboard_read() else { return 0 };
  let bytes = text.as_bytes();
  if !out_buf.is_null() && cap > 0 {
    let n = bytes.len().min(cap);
    unsafe {
      std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, n);
    }
  }
  bytes.len()
}

/// Runs one engine frame tick, rasterizing any dirty region when the `cpu` feature is enabled.
///
/// # Safety
/// `handle` must be valid; `out_tick` may be null or point to a writable [`LoboTickInfo`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_tick(
  handle: *mut LoboEngineHandle,
  out_tick: *mut LoboTickInfo,
) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  let tick = h.engine.tick(RenderTimings::default());
  #[allow(unused_assignments)]
  let mut has_frame = false;
  let (pw, ph);

  #[cfg(feature = "embedded-cpu")]
  {
    for font in tick.new_fonts {
      h.pixmap.register_font(font.to_vec());
    }
    if let Some(frame) = tick.frame {
      h.pixmap.resize_with_scale(frame.size.width, frame.size.height, frame.scale);
      h.pixmap.draw_batch(frame.damage, &frame.cmds);
      h.pixmap.copy_rgba_premul(&mut h.rgba_bytes);
      has_frame = true;
    }
    pw = u32::from(h.pixmap.width());
    ph = u32::from(h.pixmap.height());
  }
  #[cfg(not(feature = "embedded-cpu"))]
  {
    has_frame = tick.frame.is_some();
    pw = 0;
    ph = 0;
  }

  let (ime_enabled, ime_input_type, ime_x, ime_y, ime_width, ime_height) = match tick.ime {
    Some(req) if req.enabled => (
      true,
      map_input_type(req.input_type),
      req.cursor_rect.x,
      req.cursor_rect.y,
      req.cursor_rect.width,
      req.cursor_rect.height,
    ),
    _ => (false, 0, 0.0, 0.0, 0.0, 0.0),
  };

  if let Some(info) = unsafe { out_tick.as_mut() } {
    *info = LoboTickInfo {
      has_frame,
      request_next_frame: tick.request_next_frame,
      exit_requested: tick.exit_requested,
      ime_enabled,
      ime_input_type,
      ime_x,
      ime_y,
      ime_width,
      ime_height,
      cursor_icon: map_cursor(tick.cursor),
      pixel_width: pw,
      pixel_height: ph,
    };
  }
  has_frame
}

/// Returns a pointer to the premultiplied RGBA8 framebuffer updated by [`lobo_engine_tick`].
/// Valid until the next call to [`lobo_engine_tick`] or [`lobo_engine_destroy`].
///
/// # Safety
/// `handle` must be valid; `out_width` / `out_height` may be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_pixels(
  handle: *const LoboEngineHandle,
  out_width: *mut u32,
  out_height: *mut u32,
) -> *const u8 {
  let Some(h) = (unsafe { handle.as_ref() }) else { return std::ptr::null() };
  #[cfg(feature = "embedded-cpu")]
  {
    if let Some(w) = unsafe { out_width.as_mut() } {
      *w = u32::from(h.pixmap.width());
    }
    if let Some(ht) = unsafe { out_height.as_mut() } {
      *ht = u32::from(h.pixmap.height());
    }
    if h.rgba_bytes.is_empty() { std::ptr::null() } else { h.rgba_bytes.as_ptr() }
  }
  #[cfg(not(feature = "embedded-cpu"))]
  {
    let _ = (h, out_width, out_height);
    std::ptr::null()
  }
}

/// Copies the current accessibility tree serialized as JSON into `out_buf` and returns total bytes.
/// Used by iOS (`UIAccessibilityElement`) and Android (`AccessibilityNodeProvider`).
///
/// # Safety
/// `handle` must be valid; `out_buf` must be valid for `cap` writable bytes when `cap > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_accessibility_json(
  handle: *const LoboEngineHandle,
  out_buf: *mut u8,
  cap: usize,
) -> usize {
  let Some(h) = (unsafe { handle.as_ref() }) else { return 0 };
  let json = h.engine.accessibility_tree().to_json();
  let bytes = json.as_bytes();
  if !out_buf.is_null() && cap > 0 {
    let n = bytes.len().min(cap);
    unsafe {
      std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, n);
    }
  }
  bytes.len()
}

/// Dispatches an accessibility action (`action_kind`: 0=Click, 1=Focus, 2=Increment, 3=Decrement,
/// 4=SetText, 5=ScrollUp, 6=ScrollDown, 7=Dismiss) from VoiceOver / TalkBack to `node_id`.
///
/// # Safety
/// `handle` must be valid; `arg_utf8` must be valid for `arg_len` bytes when `arg_len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lobo_engine_accessibility_action(
  handle: *mut LoboEngineHandle,
  node_id: u64,
  action_kind: u32,
  arg_utf8: *const u8,
  arg_len: usize,
) -> bool {
  let Some(h) = (unsafe { handle.as_mut() }) else { return false };
  let action = match action_kind {
    0 => lobo::AccessibilityAction::Click,
    1 => lobo::AccessibilityAction::Focus,
    2 => lobo::AccessibilityAction::Increment,
    3 => lobo::AccessibilityAction::Decrement,
    4 => lobo::AccessibilityAction::SetText(unsafe { read_utf8_slice(arg_utf8, arg_len) }),
    5 => lobo::AccessibilityAction::ScrollUp,
    6 => lobo::AccessibilityAction::ScrollDown,
    _ => lobo::AccessibilityAction::Dismiss,
  };
  h.engine.dispatch_accessibility_action(lobo::SemanticsId(node_id), action)
}

unsafe fn read_utf8_slice(ptr: *const u8, len: usize) -> String {
  if ptr.is_null() || len == 0 {
    return String::new();
  }
  let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
  String::from_utf8_lossy(slice).into_owned()
}

fn map_input_type(t: TextInputType) -> u32 {
  match t {
    TextInputType::Text => 0,
    TextInputType::Multiline => 1,
    TextInputType::Number => 2,
    TextInputType::Email => 3,
    TextInputType::Password => 4,
    TextInputType::Phone => 5,
    TextInputType::Url => 6,
  }
}

fn map_cursor(c: CursorIcon) -> u32 {
  match c {
    CursorIcon::Default => 0,
    CursorIcon::Pointer => 1,
    CursorIcon::Text => 2,
    CursorIcon::Grab => 3,
    CursorIcon::Grabbing => 4,
    CursorIcon::Move => 5,
    CursorIcon::NotAllowed => 6,
    CursorIcon::Crosshair => 7,
    CursorIcon::ResizeNs => 8,
    CursorIcon::ResizeEw => 9,
    CursorIcon::ResizeNwse => 10,
    CursorIcon::ResizeNesw => 11,
    CursorIcon::Wait => 12,
    CursorIcon::Progress => 13,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn sample_app() -> Widget {
    let ctrl = lobo::Signal::new(String::new());
    lobo::ui!(lobo::App {
      title: "FFI Mobile",
      home: lobo::SafeArea { child: lobo::TextField { controller: ctrl, label: "Name" } },
    })
  }

  #[test]
  fn ffi_mobile_lifecycle_create_resize_safe_area_touch_ime_tick_suspend_destroy() {
    register_app_factory(sample_app);
    unsafe {
      let h = lobo_engine_create(390.0, 844.0, 2.0, None, std::ptr::null_mut());
      assert!(!h.is_null());
      lobo_engine_set_safe_area(h, 0.0, 47.0, 0.0, 34.0);
      lobo_engine_set_view_insets(h, 0.0, 0.0, 0.0, 260.0);
      lobo_engine_set_dark_mode(h, true);

      let mut info = LoboTickInfo::default();
      assert!(lobo_engine_tick(h, &mut info));
      #[cfg(feature = "embedded-cpu")]
      {
        let (mut pw, mut ph) = (0u32, 0u32);
        let px = lobo_engine_pixels(h, &mut pw, &mut ph);
        assert!(!px.is_null());
        assert_eq!((pw, ph), (780, 1688));
      }

      // Tap inside TextField (below top safe area 47px + label 22px -> y = 85px) and commit IME text.
      let _ = lobo_engine_touch(h, LOBO_TOUCH_DOWN, 1, 60.0, 85.0);
      let _ = lobo_engine_touch(h, LOBO_TOUCH_UP, 1, 60.0, 85.0);
      let _ = lobo_engine_tick(h, &mut info);
      assert!(info.ime_enabled, "tapping TextField should request soft keyboard / IME");

      let committed = b"Lobo";
      assert!(lobo_engine_ime_commit(h, committed.as_ptr(), committed.len()));

      // Suspend -> tick yields no frame; resume -> tick yields full redraw.
      lobo_engine_suspend(h);
      assert!(!lobo_engine_tick(h, &mut info));
      lobo_engine_resume(h);
      assert!(lobo_engine_tick(h, &mut info));

      lobo_engine_destroy(h);
    }
  }
}

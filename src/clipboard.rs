//! Platform clipboard adapters installed by `lobo` hosts.

use std::cell::RefCell;

use lobo::{Clipboard, set_clipboard};

/// Installs the best available OS clipboard backend for the current platform.
pub fn install_platform_clipboard() {
  set_clipboard(Box::new(PlatformClipboard::default()));
}

#[derive(Default)]
struct PlatformClipboard {
  fallback: RefCell<String>,
}

impl Clipboard for PlatformClipboard {
  fn get_text(&self) -> Option<String> {
    if let Some(os) = os_get_text() {
      return Some(os);
    }
    let fb = self.fallback.borrow();
    if fb.is_empty() { None } else { Some(fb.clone()) }
  }

  fn set_text(&self, text: &str) {
    *self.fallback.borrow_mut() = text.to_string();
    os_set_text(text);
  }
}

#[cfg(target_os = "macos")]
fn os_get_text() -> Option<String> {
  let out = std::process::Command::new("/usr/bin/pbpaste").output().ok()?;
  if !out.status.success() {
    return None;
  }
  String::from_utf8(out.stdout).ok()
}

#[cfg(target_os = "macos")]
fn os_set_text(text: &str) {
  use std::io::Write;
  use std::process::{Command, Stdio};
  if let Ok(mut child) = Command::new("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn() {
    if let Some(mut stdin) = child.stdin.take() {
      let _ = stdin.write_all(text.as_bytes());
    }
    let _ = child.wait();
  }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn os_get_text() -> Option<String> {
  use std::process::Command;
  for (bin, args) in [
    ("wl-paste", &["--no-newline"][..]),
    ("xclip", &["-selection", "clipboard", "-o"][..]),
    ("xsel", &["--clipboard", "--output"][..]),
  ] {
    if let Ok(out) = Command::new(bin).args(args).output()
      && out.status.success()
      && let Ok(s) = String::from_utf8(out.stdout)
    {
      return Some(s);
    }
  }
  None
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn os_set_text(text: &str) {
  use std::io::Write;
  use std::process::{Command, Stdio};
  for (bin, args) in [
    ("wl-copy", &[][..]),
    ("xclip", &["-selection", "clipboard"][..]),
    ("xsel", &["--clipboard", "--input"][..]),
  ] {
    if let Ok(mut child) = Command::new(bin).args(args).stdin(Stdio::piped()).spawn() {
      if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
      }
      let _ = child.wait();
      return;
    }
  }
}

#[cfg(target_os = "windows")]
mod win32 {
  const CF_UNICODETEXT: u32 = 13;
  const GMEM_MOVEABLE: u32 = 0x0002;

  unsafe extern "system" {
    fn OpenClipboard(hwnd: *mut core::ffi::c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> *mut core::ffi::c_void;
    fn SetClipboardData(format: u32, mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
    fn GlobalLock(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalUnlock(mem: *mut core::ffi::c_void) -> i32;
  }

  pub(super) fn get_text() -> Option<String> {
    unsafe {
      if OpenClipboard(core::ptr::null_mut()) == 0 {
        return None;
      }
      let handle = GetClipboardData(CF_UNICODETEXT);
      let result = if !handle.is_null() {
        let ptr = GlobalLock(handle) as *const u16;
        if !ptr.is_null() {
          let mut len = 0usize;
          while *ptr.add(len) != 0 {
            len += 1;
          }
          let slice = core::slice::from_raw_parts(ptr, len);
          let text = String::from_utf16_lossy(slice);
          GlobalUnlock(handle);
          Some(text)
        } else {
          None
        }
      } else {
        None
      };
      CloseClipboard();
      result
    }
  }

  pub(super) fn set_text(text: &str) {
    let utf16: Vec<u16> = text.encode_utf16().chain(core::iter::once(0)).collect();
    let bytes = utf16.len() * core::mem::size_of::<u16>();
    unsafe {
      if OpenClipboard(core::ptr::null_mut()) == 0 {
        return;
      }
      EmptyClipboard();
      let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
      if !hmem.is_null() {
        let dst = GlobalLock(hmem) as *mut u16;
        if !dst.is_null() {
          core::ptr::copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len());
          GlobalUnlock(hmem);
          SetClipboardData(CF_UNICODETEXT, hmem);
        }
      }
      CloseClipboard();
    }
  }
}

#[cfg(target_os = "windows")]
fn os_get_text() -> Option<String> {
  win32::get_text()
}

#[cfg(target_os = "windows")]
fn os_set_text(text: &str) {
  win32::set_text(text);
}

#[cfg(any(target_arch = "wasm32", target_os = "ios", target_os = "android"))]
fn os_get_text() -> Option<String> {
  None
}

#[cfg(any(target_arch = "wasm32", target_os = "ios", target_os = "android"))]
fn os_set_text(_text: &str) {}

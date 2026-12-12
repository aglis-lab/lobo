//! Pluggable clipboard interface for copy, cut, and paste.
//!
//! By default Lobo uses an in-memory [`MemoryClipboard`] so tests and headless harnesses work
//! everywhere. Host shells (`lobo` desktop, web, iOS, Android) install a platform adapter via
//! [`set_clipboard`].

use std::cell::RefCell;

/// Platform clipboard backend.
pub trait Clipboard {
  /// Returns plain text from the clipboard, if available.
  fn get_text(&self) -> Option<String>;

  /// Stores plain text on the clipboard.
  fn set_text(&self, text: &str);
}

/// Simple in-memory clipboard used as default and in tests.
#[derive(Default)]
pub struct MemoryClipboard {
  text: RefCell<String>,
}

impl MemoryClipboard {
  pub fn new() -> Self {
    Self::default()
  }
}

impl Clipboard for MemoryClipboard {
  fn get_text(&self) -> Option<String> {
    let s = self.text.borrow();
    if s.is_empty() { None } else { Some(s.clone()) }
  }

  fn set_text(&self, text: &str) {
    *self.text.borrow_mut() = text.to_string();
  }
}

thread_local! {
  static CLIPBOARD: RefCell<Box<dyn Clipboard>> = RefCell::new(Box::new(MemoryClipboard::new()));
}

/// Replaces the active clipboard backend for this UI thread.
pub fn set_clipboard(clipboard: Box<dyn Clipboard>) {
  CLIPBOARD.with(|c| *c.borrow_mut() = clipboard);
}

/// Resets the clipboard back to an empty in-memory clipboard (useful in tests).
pub fn reset_clipboard() {
  set_clipboard(Box::new(MemoryClipboard::new()));
}

/// Reads plain text from the active clipboard.
pub fn clipboard_read() -> Option<String> {
  CLIPBOARD.with(|c| c.borrow().get_text())
}

/// Writes plain text to the active clipboard.
pub fn clipboard_write(text: &str) {
  CLIPBOARD.with(|c| c.borrow().set_text(text));
}

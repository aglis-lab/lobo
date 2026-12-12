//! Text editing model, IME composition state, word navigation, selection, and multi-line layout.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

use crate::clipboard::{clipboard_read, clipboard_write};
use crate::render::{Offset, Rect};
use crate::signal::wake;

/// Soft keyboard / input method hint for a [`crate::TextField`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextInputType {
  #[default]
  Text,
  Multiline,
  Number,
  Email,
  Password,
  Phone,
  Url,
}

/// Platform Input Method Editor (IME) event delivered to [`dispatch_ime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeEvent {
  /// Host enabled IME composition on the focused input.
  Enabled,
  /// Active composition string and optional UTF-8 byte cursor range inside `preedit`.
  Preedit(String, Option<(usize, usize)>),
  /// Finalized composed text to insert at the caret.
  Commit(String),
  /// Host disabled IME composition.
  Disabled,
}

/// Current IME and soft-keyboard state reported to the host on [`crate::EngineTick`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImeRequest {
  /// Logical-pixel caret / input rectangle for positioning the OS candidate window.
  pub cursor_rect: Rect,
  /// Keyboard type hint for mobile / web virtual keyboards.
  pub input_type: TextInputType,
  /// Whether a text input is currently focused and accepts IME/soft-keyboard input.
  pub enabled: bool,
}

pub(crate) type ImeCallback = Rc<dyn Fn(&ImeEvent) -> bool>;

#[derive(Default)]
pub(crate) struct ImeGlobalState {
  active_request: Option<ImeRequest>,
  handler: Option<ImeCallback>,
}

thread_local! {
  static IME_STATE: RefCell<ImeGlobalState> = RefCell::new(ImeGlobalState::default());
}

/// Exchanges this window's IME target with `other` (see `window`).
pub(crate) fn swap_window_state(other: &mut ImeGlobalState) {
  IME_STATE.with(|s| std::mem::swap(&mut *s.borrow_mut(), other));
}

pub(crate) fn begin_ime_frame() {
  IME_STATE.with(|s| {
    let mut st = s.borrow_mut();
    st.active_request = None;
    st.handler = None;
  });
}

pub(crate) fn register_active_ime(request: ImeRequest, handler: ImeCallback) {
  IME_STATE.with(|s| {
    let mut st = s.borrow_mut();
    st.active_request = Some(request);
    st.handler = Some(handler);
  });
}

/// Returns the active IME / soft-keyboard request from the last painted frame, if a text field
/// is focused.
pub fn current_ime_request() -> Option<ImeRequest> {
  IME_STATE.with(|s| s.borrow().active_request)
}

/// Dispatches an [`ImeEvent`] to the currently focused text input.
/// Returns `true` if the event was handled.
pub fn dispatch_ime(event: ImeEvent) -> bool {
  let handler = IME_STATE.with(|s| s.borrow().handler.clone());
  if let Some(cb) = handler
    && cb(&event)
  {
    wake();
    return true;
  }
  false
}

/// Caret and selection range in UTF-8 byte offsets within a text buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextSelection {
  /// Fixed end where the selection started.
  pub anchor: usize,
  /// Active end where the caret sits.
  pub extent: usize,
}

impl TextSelection {
  pub const fn collapsed(offset: usize) -> Self {
    TextSelection { anchor: offset, extent: offset }
  }

  pub const fn new(anchor: usize, extent: usize) -> Self {
    TextSelection { anchor, extent }
  }

  #[inline]
  pub fn start(&self) -> usize {
    self.anchor.min(self.extent)
  }

  #[inline]
  pub fn end(&self) -> usize {
    self.anchor.max(self.extent)
  }

  #[inline]
  pub fn is_collapsed(&self) -> bool {
    self.anchor == self.extent
  }

  #[inline]
  pub fn range(&self) -> std::ops::Range<usize> {
    self.start()..self.end()
  }

  pub fn clamp(&mut self, text: &str) {
    self.anchor = clamp_char_boundary(text, self.anchor);
    self.extent = clamp_char_boundary(text, self.extent);
  }
}

/// Clamps `idx` to a valid UTF-8 character boundary in `text`.
pub fn clamp_char_boundary(text: &str, idx: usize) -> usize {
  let mut i = idx.min(text.len());
  while i > 0 && !text.is_char_boundary(i) {
    i -= 1;
  }
  i
}

/// Previous UTF-8 character boundary before `idx` (or `0` at start).
pub fn prev_char_boundary(text: &str, idx: usize) -> usize {
  let i = clamp_char_boundary(text, idx);
  text[..i].char_indices().next_back().map_or(0, |(pos, _)| pos)
}

/// Next UTF-8 character boundary after `idx` (or `text.len()` at end).
pub fn next_char_boundary(text: &str, idx: usize) -> usize {
  let i = clamp_char_boundary(text, idx);
  text[i..].chars().next().map_or(text.len(), |c| i + c.len_utf8())
}

fn is_word_char(c: char) -> bool {
  c.is_alphanumeric() || c == '_'
}

/// Finds the previous word boundary before `idx`.
pub fn prev_word_boundary(text: &str, idx: usize) -> usize {
  let mut i = clamp_char_boundary(text, idx);
  if i == 0 {
    return 0;
  }
  // Skip whitespace / punctuation before the word.
  while i > 0 {
    let p = prev_char_boundary(text, i);
    let ch = text[p..i].chars().next().unwrap_or(' ');
    if is_word_char(ch) {
      break;
    }
    i = p;
  }
  // Walk back to start of word.
  while i > 0 {
    let p = prev_char_boundary(text, i);
    let ch = text[p..i].chars().next().unwrap_or(' ');
    if !is_word_char(ch) {
      break;
    }
    i = p;
  }
  i
}

/// Finds the next word boundary after `idx`.
pub fn next_word_boundary(text: &str, idx: usize) -> usize {
  let mut i = clamp_char_boundary(text, idx);
  let len = text.len();
  if i >= len {
    return len;
  }
  // Walk past non-word chars first.
  while i < len {
    let ch = text[i..].chars().next().unwrap_or(' ');
    if is_word_char(ch) {
      break;
    }
    i += ch.len_utf8();
  }
  // Walk to end of word.
  while i < len {
    let ch = text[i..].chars().next().unwrap_or(' ');
    if !is_word_char(ch) {
      break;
    }
    i += ch.len_utf8();
  }
  i
}

/// Byte range of the word (or whitespace run) containing `idx`.
pub fn word_range_at(text: &str, idx: usize) -> (usize, usize) {
  if text.is_empty() {
    return (0, 0);
  }
  let mut probe = clamp_char_boundary(text, idx);
  if probe == text.len() {
    probe = prev_char_boundary(text, probe);
  }
  let target_word = text[probe..].chars().next().is_some_and(is_word_char);
  let mut start = probe;
  while start > 0 {
    let p = prev_char_boundary(text, start);
    let ch = text[p..start].chars().next().unwrap_or(' ');
    if is_word_char(ch) != target_word {
      break;
    }
    start = p;
  }
  let mut end = next_char_boundary(text, probe);
  while end < text.len() {
    let ch = text[end..].chars().next().unwrap_or(' ');
    if is_word_char(ch) != target_word {
      break;
    }
    end += ch.len_utf8();
  }
  (start, end)
}

/// One visual line produced by wrapping a text buffer, carrying UTF-8 byte offsets into the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualLine {
  pub byte_start: usize,
  pub byte_end: usize,
}

/// Splits `text` into visual lines wrapped to `max_width` (or explicit `\n` lines if `max_width` is
/// infinite). Every byte offset is a valid UTF-8 boundary into `text`.
pub fn layout_visual_lines(
  text: &str,
  max_width: f32,
  measure_width: &dyn Fn(&str) -> f32,
) -> Vec<VisualLine> {
  let mut lines = Vec::new();
  let mut para_start = 0usize;
  loop {
    let para_end = text[para_start..].find('\n').map_or(text.len(), |rel| para_start + rel);
    let para = &text[para_start..para_end];
    if para.is_empty() || !max_width.is_finite() || measure_width(para) <= max_width {
      lines.push(VisualLine { byte_start: para_start, byte_end: para_end });
    } else {
      let mut line_start = para_start;
      let mut last_fit_end = para_start;
      let mut last_space_break: Option<usize> = None;
      for (rel, ch) in para.char_indices() {
        let abs_end = para_start + rel + ch.len_utf8();
        let slice = &text[line_start..abs_end];
        if measure_width(slice) <= max_width || last_fit_end == line_start {
          last_fit_end = abs_end;
          if ch == ' ' {
            last_space_break = Some(abs_end);
          }
        } else {
          let break_at = last_space_break.unwrap_or(last_fit_end);
          lines.push(VisualLine { byte_start: line_start, byte_end: break_at });
          line_start = break_at;
          last_fit_end = abs_end;
          last_space_break = if ch == ' ' { Some(abs_end) } else { None };
        }
      }
      lines.push(VisualLine { byte_start: line_start, byte_end: para_end });
    }
    if para_end == text.len() {
      break;
    }
    para_start = para_end + 1;
  }
  lines
}

/// Finds the UTF-8 byte offset inside `line` closest to logical `x`.
#[allow(dead_code)]
pub fn byte_offset_for_x(line: &str, x: f32, measure_width: &dyn Fn(&str) -> f32) -> usize {
  if x <= 0.0 || line.is_empty() {
    return 0;
  }
  let mut prev_idx = 0usize;
  let mut prev_w = 0.0f32;
  for (idx, ch) in line.char_indices() {
    let next_idx = idx + ch.len_utf8();
    let next_w = measure_width(&line[..next_idx]);
    if x < (prev_w + next_w) * 0.5 {
      return prev_idx;
    }
    prev_idx = next_idx;
    prev_w = next_w;
  }
  line.len()
}

/// Per-field editing state (selection, IME preedit, click streak, horizontal/vertical scroll).
pub struct TextEditState {
  pub selection: TextSelection,
  pub initialized: bool,
  pub preedit: Option<(String, Option<(usize, usize)>)>,
  pub dragging: bool,
  pub scroll_x: f32,
  pub scroll_y: f32,
  last_click_at: Option<Instant>,
  last_click_pos: Offset,
  click_count: u8,
}

impl Default for TextEditState {
  fn default() -> Self {
    Self {
      selection: TextSelection::collapsed(0),
      initialized: false,
      preedit: None,
      dragging: false,
      scroll_x: 0.0,
      scroll_y: 0.0,
      last_click_at: None,
      last_click_pos: Offset::ZERO,
      click_count: 0,
    }
  }
}

impl TextEditState {
  /// Ensures `selection` is initialized (at end on first focus/edit) and clamped to `text`.
  pub fn sync_to_text(&mut self, text: &str) {
    if !self.initialized {
      self.selection = TextSelection::collapsed(text.len());
      self.initialized = true;
    } else {
      self.selection.clamp(text);
    }
  }

  /// Registers a pointer press and returns the click count (`1` = single, `2` = double, `3` = triple).
  pub fn register_click(&mut self, pos: Offset) -> u8 {
    let now = Instant::now();
    let is_repeat =
      self.last_click_at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(450))
        && (pos.x - self.last_click_pos.x).abs() <= 6.0
        && (pos.y - self.last_click_pos.y).abs() <= 6.0;
    self.click_count = if is_repeat { (self.click_count % 3) + 1 } else { 1 };
    self.last_click_at = Some(now);
    self.last_click_pos = pos;
    self.click_count
  }

  pub fn move_left(&mut self, text: &str, shift: bool, word: bool) {
    self.sync_to_text(text);
    if !shift && !self.selection.is_collapsed() {
      let pos = self.selection.start();
      self.selection = TextSelection::collapsed(pos);
      return;
    }
    let next = if word {
      prev_word_boundary(text, self.selection.extent)
    } else {
      prev_char_boundary(text, self.selection.extent)
    };
    self.set_extent(next, shift);
  }

  pub fn move_right(&mut self, text: &str, shift: bool, word: bool) {
    self.sync_to_text(text);
    if !shift && !self.selection.is_collapsed() {
      let pos = self.selection.end();
      self.selection = TextSelection::collapsed(pos);
      return;
    }
    let next = if word {
      next_word_boundary(text, self.selection.extent)
    } else {
      next_char_boundary(text, self.selection.extent)
    };
    self.set_extent(next, shift);
  }

  pub fn move_home(&mut self, text: &str, shift: bool, multiline: bool) {
    self.sync_to_text(text);
    let target =
      if multiline { text[..self.selection.extent].rfind('\n').map_or(0, |i| i + 1) } else { 0 };
    self.set_extent(target, shift);
  }

  pub fn move_end(&mut self, text: &str, shift: bool, multiline: bool) {
    self.sync_to_text(text);
    let target = if multiline {
      text[self.selection.extent..].find('\n').map_or(text.len(), |i| self.selection.extent + i)
    } else {
      text.len()
    };
    self.set_extent(target, shift);
  }

  pub fn move_up(&mut self, text: &str, shift: bool) {
    self.sync_to_text(text);
    let ext = self.selection.extent;
    let line_start = text[..ext].rfind('\n').map_or(0, |i| i + 1);
    if line_start == 0 {
      self.set_extent(0, shift);
      return;
    }
    let col_chars = text[line_start..ext].chars().count();
    let prev_line_end = line_start - 1;
    let prev_line_start = text[..prev_line_end].rfind('\n').map_or(0, |i| i + 1);
    let target = advance_chars(text, prev_line_start, prev_line_end, col_chars);
    self.set_extent(target, shift);
  }

  pub fn move_down(&mut self, text: &str, shift: bool) {
    self.sync_to_text(text);
    let ext = self.selection.extent;
    let line_start = text[..ext].rfind('\n').map_or(0, |i| i + 1);
    let Some(rel_nl) = text[ext..].find('\n') else {
      self.set_extent(text.len(), shift);
      return;
    };
    let col_chars = text[line_start..ext].chars().count();
    let next_line_start = ext + rel_nl + 1;
    let next_line_end =
      text[next_line_start..].find('\n').map_or(text.len(), |i| next_line_start + i);
    let target = advance_chars(text, next_line_start, next_line_end, col_chars);
    self.set_extent(target, shift);
  }

  pub fn select_all(&mut self, text: &str) {
    self.initialized = true;
    self.selection = TextSelection::new(0, text.len());
  }

  pub fn select_word_at(&mut self, text: &str, byte_idx: usize) {
    self.initialized = true;
    let (s, e) = word_range_at(text, byte_idx);
    self.selection = TextSelection::new(s, e);
  }

  pub fn selected_text<'a>(&mut self, text: &'a str) -> &'a str {
    self.sync_to_text(text);
    &text[self.selection.range()]
  }

  /// Inserts `insert` replacing any active selection, respecting `max_length` (in Unicode scalars).
  pub fn insert_text(&mut self, text: &str, insert: &str, max_length: Option<usize>) -> String {
    self.sync_to_text(text);
    let range = self.selection.range();
    let mut out = String::with_capacity(text.len() + insert.len());
    out.push_str(&text[..range.start]);

    let allowed = match max_length {
      Some(max) => {
        let kept = text[..range.start].chars().count() + text[range.end..].chars().count();
        max.saturating_sub(kept)
      }
      None => usize::MAX,
    };
    let added: String = insert.chars().take(allowed).collect();
    out.push_str(&added);
    let new_caret = out.len();
    out.push_str(&text[range.end..]);
    self.selection = TextSelection::collapsed(new_caret);
    out
  }

  /// Deletes the active selection or the character/word immediately before the caret.
  pub fn backspace(&mut self, text: &str, word: bool) -> String {
    self.sync_to_text(text);
    let (start, end) = if !self.selection.is_collapsed() {
      (self.selection.start(), self.selection.end())
    } else if self.selection.extent == 0 {
      return text.to_string();
    } else {
      let s = if word {
        prev_word_boundary(text, self.selection.extent)
      } else {
        prev_char_boundary(text, self.selection.extent)
      };
      (s, self.selection.extent)
    };
    let mut out = String::with_capacity(text.len() - (end - start));
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    self.selection = TextSelection::collapsed(start);
    out
  }

  /// Deletes the active selection or the character/word immediately after the caret.
  pub fn delete_forward(&mut self, text: &str, word: bool) -> String {
    self.sync_to_text(text);
    let (start, end) = if !self.selection.is_collapsed() {
      (self.selection.start(), self.selection.end())
    } else if self.selection.extent >= text.len() {
      return text.to_string();
    } else {
      let e = if word {
        next_word_boundary(text, self.selection.extent)
      } else {
        next_char_boundary(text, self.selection.extent)
      };
      (self.selection.extent, e)
    };
    let mut out = String::with_capacity(text.len() - (end - start));
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    self.selection = TextSelection::collapsed(start);
    out
  }

  /// Copies the current selection (if non-empty) to the clipboard.
  pub fn copy(&mut self, text: &str, obscure: bool) -> bool {
    if obscure {
      return false;
    }
    let sel = self.selected_text(text);
    if sel.is_empty() {
      return false;
    }
    clipboard_write(sel);
    true
  }

  /// Cuts the current selection to the clipboard, returning the updated text if modified.
  pub fn cut(&mut self, text: &str, obscure: bool) -> Option<String> {
    if obscure {
      return None;
    }
    self.sync_to_text(text);
    if self.selection.is_collapsed() {
      return None;
    }
    clipboard_write(&text[self.selection.range()]);
    Some(self.insert_text(text, "", None))
  }

  /// Pastes plain text from the clipboard, stripping newlines when `!multiline`.
  pub fn paste(
    &mut self,
    text: &str,
    multiline: bool,
    max_length: Option<usize>,
  ) -> Option<String> {
    let raw = clipboard_read()?;
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let insert = if multiline { normalized } else { normalized.replace('\n', " ") };
    Some(self.insert_text(text, &insert, max_length))
  }

  fn set_extent(&mut self, target: usize, shift: bool) {
    if shift {
      self.selection.extent = target;
    } else {
      self.selection = TextSelection::collapsed(target);
    }
  }
}

fn advance_chars(text: &str, start: usize, end: usize, count: usize) -> usize {
  let mut i = start;
  let mut remaining = count;
  while remaining > 0 && i < end {
    i = next_char_boundary(text, i).min(end);
    remaining -= 1;
  }
  i
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::clipboard::reset_clipboard;

  #[test]
  fn cursor_selection_word_jump_and_clipboard_operations() {
    reset_clipboard();
    let mut ed = TextEditState::default();
    let mut text = String::from("hello world foo");
    ed.sync_to_text(&text);
    assert_eq!(ed.selection, TextSelection::collapsed(15));

    // Word jump left + select
    ed.move_left(&text, true, true);
    assert_eq!(ed.selected_text(&text), "foo");
    assert!(ed.copy(&text, false));
    assert_eq!(clipboard_read().as_deref(), Some("foo"));

    // Move to start and paste
    ed.move_home(&text, false, false);
    assert_eq!(ed.selection, TextSelection::collapsed(0));
    text = ed.paste(&text, false, None).unwrap();
    assert_eq!(text, "foohello world foo");

    // Cut selected word
    ed.select_word_at(&text, 4);
    assert_eq!(ed.selected_text(&text), "foohello");
    text = ed.cut(&text, false).unwrap();
    assert_eq!(text, " world foo");
    assert_eq!(clipboard_read().as_deref(), Some("foohello"));

    // Delete forward & backspace
    text = ed.delete_forward(&text, false);
    assert_eq!(text, "world foo");
    ed.move_end(&text, false, false);
    text = ed.backspace(&text, true);
    assert_eq!(text, "world ");
  }

  #[test]
  fn multiline_up_down_home_end_and_unicode_safety() {
    let mut ed = TextEditState::default();
    let text = "abcé\n123456\nxy";
    ed.selection = TextSelection::collapsed(text.len());
    ed.initialized = true;

    ed.move_up(text, false);
    assert_eq!(ed.selection.extent, 8); // "12" on line 2 ("abcé\n" = 6 bytes + 2)
    ed.move_home(text, false, true);
    assert_eq!(ed.selection.extent, 6);
    ed.move_end(text, true, true);
    assert_eq!(ed.selected_text(text), "123456");
    ed.move_down(text, false);
    assert_eq!(ed.selection.extent, text.len());
  }
}

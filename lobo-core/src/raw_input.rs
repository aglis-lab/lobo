//! Game-style keyboard and mouse input for viewports: physical keys going down and up, raw
//! mouse motion under pointer lock ([`RawInputListener`]), and keyboard shortcuts that step
//! aside while text is being typed ([`Shortcuts`]).

use std::cell::RefCell;
use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx, focus};
use crate::render::Size;
use crate::signal::wake;
use crate::text_edit::current_ime_request;
use crate::{Element, EventKey, Modifiers, Widget};

/// A physical key going down or up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyInput {
  /// The key's position on the keyboard as a W3C `KeyboardEvent.code` name (`"KeyW"`,
  /// `"ShiftLeft"`, `"Space"`, `"ArrowUp"`), the same whatever the layout.
  pub code: &'static str,
  /// The character or `keys` constant it types, if any (layout-dependent).
  pub key: Option<char>,
  pub pressed: bool,
  /// An OS auto-repeat of a held key.
  pub repeat: bool,
  pub modifiers: Modifiers,
}

/// What a [`RawInputListener`] receives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RawInput {
  Key(KeyInput),
  /// Relative mouse movement in device units, unbounded by the window; sent only to the
  /// listener holding the pointer lock ([`set_pointer_lock`]).
  MouseMotion {
    dx: f32,
    dy: f32,
  },
}

type RawHandler = Rc<dyn Fn(&RawInput) -> bool>;

/// What one window keeps (see `window`).
#[derive(Default)]
pub(crate) struct RawInputState {
  listeners: Vec<(String, RawHandler)>,
  shortcuts: Vec<Shortcut>,
  lock: Option<String>,
}

thread_local! {
  static STATE: RefCell<RawInputState> = RefCell::new(RawInputState::default());
}

pub(crate) fn swap_window_state(other: &mut RawInputState) {
  STATE.with(|s| std::mem::swap(&mut *s.borrow_mut(), other));
}

pub(crate) fn begin_frame() {
  STATE.with(|s| {
    let mut s = s.borrow_mut();
    s.listeners.clear();
    s.shortcuts.clear();
  });
}

/// Locks the pointer to the [`RawInputListener`] with `focus_id` (hidden, held in place, sending
/// [`RawInput::MouseMotion`]), or releases it with `None`. Escape always releases it, as
/// does the window losing focus.
pub fn set_pointer_lock(focus_id: Option<&str>) {
  STATE.with(|s| s.borrow_mut().lock = focus_id.map(str::to_string));
  wake();
}

/// The focus id holding the pointer lock, if any.
pub fn pointer_lock() -> Option<String> {
  STATE.with(|s| s.borrow().lock.clone())
}

/// Delivers `input` to the listener holding the pointer lock, else (keys only) to the
/// focused one. Returns whether it was handled. Escape while locked only releases the lock.
pub fn dispatch_raw_input(input: &RawInput) -> bool {
  let lock = pointer_lock();
  if let (Some(_), RawInput::Key(KeyInput { code: "Escape", pressed: true, .. })) = (&lock, input) {
    set_pointer_lock(None);
    return true;
  }
  let target = match input {
    RawInput::MouseMotion { .. } => lock,
    RawInput::Key(_) => lock.or_else(|| crate::global_events.current_focus()),
  };
  let Some(target) = target else { return false };
  let handler = STATE.with(|s| {
    s.borrow().listeners.iter().rev().find(|(id, _)| *id == target).map(|(_, h)| h.clone())
  });
  match handler {
    Some(handler) => handler(input),
    None => {
      // The lock holder is gone: never keep the pointer hidden for nobody.
      if pointer_lock().as_deref() == Some(target.as_str()) {
        set_pointer_lock(None);
      }
      false
    }
  }
}

/// Gives `child` (a game or scene viewport) physical key presses and releases while it has
/// the keyboard focus (a press on it focuses it), and raw mouse motion while it holds the
/// pointer lock. `on_input` returns `true` when it used the input; a used key press is not
/// delivered again as an ordinary key event (so `W` steers the camera rather than firing a
/// shortcut).
#[derive(Widget)]
#[non_exhaustive]
pub struct RawInputListener {
  /// This listener's focus id (see `global_events`), also what [`set_pointer_lock`] names.
  pub focus_id: String,
  // Kept as literal `Rc<dyn ...>` because `#[derive(Widget)]` inspects it syntactically.
  pub on_input: Rc<dyn Fn(&RawInput) -> bool>,
  pub child: Widget,
}

impl Element for RawInputListener {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.register_focus(&self.focus_id, false);
    let entry = (self.focus_id.clone(), self.on_input.clone());
    cx.on_walk(Rc::new(move || STATE.with(|s| s.borrow_mut().listeners.push(entry.clone()))));
    cx.paint_children();
  }
}

/// One keyboard shortcut of [`Shortcuts`].
#[derive(Clone)]
pub struct Shortcut {
  key: char,
  primary: bool,
  shift: bool,
  alt: bool,
  action: Rc<dyn Fn()>,
}

impl Shortcut {
  /// A plain key (`'f'`, `keys::DELETE`): steps aside while a text field has the focus.
  pub fn key(key: char, action: impl Fn() + 'static) -> Self {
    Shortcut { key, primary: false, shift: false, alt: false, action: Rc::new(action) }
  }

  /// Cmd+`key` on macOS, Ctrl+`key` elsewhere: works everywhere, unless the focused widget
  /// uses the key itself (a text field's own undo).
  pub fn primary(key: char, action: impl Fn() + 'static) -> Self {
    Shortcut { primary: true, ..Shortcut::key(key, action) }
  }

  /// Also needs Shift held.
  pub fn shift(self) -> Self {
    Shortcut { shift: true, ..self }
  }

  /// Also needs Alt / Option held.
  pub fn alt(self) -> Self {
    Shortcut { alt: true, ..self }
  }

  fn matches(&self, event: &EventKey) -> bool {
    let m = event.modifiers;
    event.key.to_lowercase().eq(self.key.to_lowercase())
      && m.is_primary() == self.primary
      && m.shift == self.shift
      && m.alt == self.alt
  }
}

/// Runs a [`Shortcut`]'s action when its keys are pressed anywhere in `child`'s window and
/// nothing focused used them first. Inner `Shortcuts` win over outer ones.
#[derive(Widget)]
#[non_exhaustive]
pub struct Shortcuts {
  pub bindings: Vec<Shortcut>,
  pub child: Widget,
}

impl Element for Shortcuts {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let bindings = self.bindings.clone();
    cx.on_walk(Rc::new(move || {
      STATE.with(|s| s.borrow_mut().shortcuts.extend(bindings.iter().cloned()))
    }));
    cx.paint_children();
  }
}

/// Runs the innermost shortcut matching `event`, if any; a plain-key one only while no text
/// field is being typed into.
pub(crate) fn run_shortcut(event: &EventKey) -> bool {
  let typing = current_ime_request().is_some_and(|r| r.enabled);
  let found = STATE.with(|s| {
    let s = s.borrow();
    s.shortcuts.iter().rev().find(|sc| sc.matches(event) && (sc.primary || !typing)).cloned()
  });
  let Some(shortcut) = found else { return false };
  (shortcut.action)();
  wake();
  true
}

/// Clears listeners, shortcuts and the lock (tests).
pub fn clear_raw_input_state() {
  STATE.with(|s| *s.borrow_mut() = RawInputState::default());
  focus::set(None);
}

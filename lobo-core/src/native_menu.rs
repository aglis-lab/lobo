//! The app's own entries in the system's Window menu (the macOS menu bar). The host builds
//! the native menu from [`set_window_menu`]; where there is none, [`has_window_menu`]
//! stays false and the app shows the same choices in its own UI.

use std::cell::{Cell, RefCell};

use crate::{Callback, Signal};

/// One entry of the Window menu.
#[derive(Clone)]
pub enum WindowMenuItem {
  /// A choice, ticked when `checked`.
  Item {
    title: String,
    checked: bool,
    on_select: Callback,
  },
  Separator,
}

impl WindowMenuItem {
  pub fn item(title: impl Into<String>, checked: bool, on_select: impl Fn() + 'static) -> Self {
    WindowMenuItem::Item { title: title.into(), checked, on_select: on_select.into() }
  }

  pub fn separator() -> Self {
    WindowMenuItem::Separator
  }

  /// What the native menu shows: the title (empty for a separator) and the tick.
  fn shown(&self) -> (String, bool) {
    match self {
      WindowMenuItem::Item { title, checked, .. } => (title.clone(), *checked),
      WindowMenuItem::Separator => (String::new(), false),
    }
  }
}

thread_local! {
  static ITEMS: RefCell<Vec<WindowMenuItem>> = const { RefCell::new(Vec::new()) };
  /// The native menu is out of date.
  static DIRTY: Cell<bool> = const { Cell::new(false) };
  /// Set by the host once its menu is in the menu bar. A signal: that happens after the
  /// first build, and the app's own copy of the choices can step aside then.
  static HOSTED: Signal<bool> = Signal::new(false);
}

/// Sets the app's entries of the Window menu. Cheap to call on every build: the native
/// menu is only rebuilt when a title or tick changed.
pub fn set_window_menu(items: Vec<WindowMenuItem>) {
  ITEMS.with(|cur| {
    let mut cur = cur.borrow_mut();
    let same =
      cur.len() == items.len() && cur.iter().zip(&items).all(|(a, b)| a.shown() == b.shown());
    if !same {
      DIRTY.with(|d| d.set(true));
    }
    *cur = items;
  });
}

/// Whether the system shows the Window menu (subscribes: false until the host has it).
pub fn has_window_menu() -> bool {
  HOSTED.with(Signal::get)
}

/// For the host: its native Window menu is in place (or gone).
#[doc(hidden)]
pub fn set_window_menu_hosted(hosted: bool) {
  HOSTED.with(|h| {
    if h.peek() != hosted {
      h.set(hosted);
    }
  });
  DIRTY.with(|d| d.set(true));
}

/// For the host: the entries to show — title (empty = separator) and tick — when they
/// changed since the last call.
#[doc(hidden)]
pub fn take_window_menu() -> Option<Vec<(String, bool)>> {
  if !DIRTY.with(|d| d.replace(false)) {
    return None;
  }
  Some(ITEMS.with(|i| i.borrow().iter().map(WindowMenuItem::shown).collect()))
}

/// For the host: the entry at `index` was chosen.
#[doc(hidden)]
pub fn select_window_menu_item(index: usize) {
  let cb = ITEMS.with(|i| match i.borrow().get(index) {
    Some(WindowMenuItem::Item { on_select, .. }) => Some(on_select.clone()),
    _ => None,
  });
  if let Some(cb) = cb {
    cb.call();
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::rc::Rc;

  #[test]
  fn the_host_rebuilds_only_on_change_and_selects_by_index() {
    let hits = Rc::new(Cell::new(0));
    let h = hits.clone();
    let menu = |checked: bool, h: Rc<Cell<i32>>| {
      vec![
        WindowMenuItem::item("Logs", checked, move || h.set(h.get() + 1)),
        WindowMenuItem::separator(),
      ]
    };
    set_window_menu(menu(false, h.clone()));
    assert_eq!(take_window_menu(), Some(vec![("Logs".into(), false), (String::new(), false)]));
    set_window_menu(menu(false, h.clone()));
    assert_eq!(take_window_menu(), None, "nothing shown changed");
    set_window_menu(menu(true, h));
    assert_eq!(take_window_menu().unwrap()[0], ("Logs".into(), true));
    select_window_menu_item(0);
    select_window_menu_item(1);
    select_window_menu_item(9);
    assert_eq!(hits.get(), 1, "only the item runs; a separator or a stale index does nothing");
  }
}

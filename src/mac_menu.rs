//! The macOS Window menu: Minimize and Zoom, then the app's entries from
//! `lobo::set_window_menu`. AppKit adds the window list below them.

use std::cell::RefCell;
use std::ffi::CString;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, class, msg_send, sel};

struct Menu {
  menu: Retained<AnyObject>,
  /// Receives the app's entries' clicks.
  target: Retained<AnyObject>,
  /// The app's entries now in `menu`, after Minimize, Zoom and a separator.
  items: Vec<Retained<AnyObject>>,
}

thread_local! {
  static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
  /// Indexes of chosen entries, run by the runner outside AppKit's menu tracking.
  static CHOSEN: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
  /// Wakes the runner after a choice.
  static WAKE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// Adds the Window menu to the menu bar (once; winit made the app menu at launch).
/// `wake` is called when an entry is chosen.
pub(crate) fn install(wake: impl Fn() + 'static) {
  if MENU.with(|m| m.borrow().is_some()) {
    return;
  }
  unsafe {
    let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
    let bar: Option<Retained<AnyObject>> = msg_send![&app, mainMenu];
    let bar = match bar {
      Some(bar) => bar,
      None => {
        let bar: Retained<AnyObject> = msg_send![class!(NSMenu), new];
        let _: () = msg_send![&app, setMainMenu: &*bar];
        bar
      }
    };
    let title = ns_string("Window");
    let menu: Retained<AnyObject> = msg_send![class!(NSMenu), new];
    let _: () = msg_send![&menu, setTitle: &*title];
    let top: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
    let _: () = msg_send![&top, setTitle: &*title];
    let _: () = msg_send![&top, setSubmenu: &*menu];
    let _: () = msg_send![&bar, addItem: &*top];
    // Sent up the responder chain to the key window.
    add(&menu, &item("Minimize", "m", Some(sel!(performMiniaturize:)), None));
    add(&menu, &item("Zoom", "", Some(sel!(performZoom:)), None));
    let sep: Retained<AnyObject> = msg_send![class!(NSMenuItem), separatorItem];
    add(&menu, &sep);
    let _: () = msg_send![&app, setWindowsMenu: &*menu];
    let target: Retained<AnyObject> = msg_send![target_class(), new];
    MENU.with(|m| *m.borrow_mut() = Some(Menu { menu, target, items: Vec::new() }));
    WAKE.with(|w| *w.borrow_mut() = Some(Box::new(wake)));
  }
  lobo::set_window_menu_hosted(true);
}

/// Shows the app's entries (title, tick; an empty title is a separator).
pub(crate) fn update(entries: &[(String, bool)]) {
  MENU.with(|m| {
    let mut m = m.borrow_mut();
    let Some(m) = m.as_mut() else { return };
    unsafe {
      for old in m.items.drain(..) {
        let _: () = msg_send![&m.menu, removeItem: &*old];
      }
      for (i, (title, checked)) in entries.iter().enumerate() {
        let it = if title.is_empty() {
          msg_send![class!(NSMenuItem), separatorItem]
        } else {
          let it = item(title, "", Some(sel!(loboSelect:)), Some(&m.target));
          let _: () = msg_send![&it, setTag: i as isize];
          let _: () = msg_send![&it, setState: isize::from(*checked)];
          it
        };
        // After Minimize, Zoom, the separator and the entries before it.
        let at = 3 + i as isize;
        let _: () = msg_send![&m.menu, insertItem: &*it, atIndex: at];
        m.items.push(it);
      }
    }
  });
}

/// The entries chosen since the last call.
pub(crate) fn take_chosen() -> Vec<usize> {
  CHOSEN.with(|c| std::mem::take(&mut *c.borrow_mut()))
}

unsafe fn item(
  title: &str,
  key: &str,
  action: Option<Sel>,
  target: Option<&AnyObject>,
) -> Retained<AnyObject> {
  unsafe {
    let it: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
    let _: () = msg_send![&it, setTitle: &*ns_string(title)];
    let _: () = msg_send![&it, setKeyEquivalent: &*ns_string(key)];
    let _: () = msg_send![&it, setAction: action];
    let _: () = msg_send![&it, setTarget: target];
    it
  }
}

unsafe fn add(menu: &AnyObject, item: &AnyObject) {
  unsafe {
    let _: () = msg_send![menu, addItem: item];
  }
}

fn ns_string(s: &str) -> Retained<AnyObject> {
  let c = CString::new(s.replace('\0', "")).unwrap_or_default();
  unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
}

/// An `NSObject` subclass whose `loboSelect:` records the item's tag.
fn target_class() -> &'static AnyClass {
  static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
  CLASS.get_or_init(|| {
    extern "C-unwind" fn select(_this: *mut NSObject, _cmd: Sel, item: *mut AnyObject) {
      let Some(item) = (unsafe { item.as_ref() }) else { return };
      let tag: isize = unsafe { msg_send![item, tag] };
      if let Ok(i) = usize::try_from(tag) {
        CHOSEN.with(|c| c.borrow_mut().push(i));
        WAKE.with(|w| w.borrow().as_ref().map(|wake| wake()));
      }
    }
    let mut b = ClassBuilder::new(c"LoboWindowMenuTarget", NSObject::class())
      .expect("one LoboWindowMenuTarget class");
    unsafe {
      b.add_method(
        sel!(loboSelect:),
        select as extern "C-unwind" fn(*mut NSObject, Sel, *mut AnyObject),
      );
    }
    b.register()
  })
}

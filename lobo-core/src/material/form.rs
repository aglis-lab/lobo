//! Form validation container (`Form`, `FormController`, `TextValidator`).

use std::cell::RefCell;
use std::rc::Rc;

use anymap3::AnyMap;

use crate::{Context, Element, NodeCx, Widget};

type ValidatorFn = Rc<dyn Fn(&str) -> Option<String>>;

/// Validator function for a text input: returns `Some(error_message)` if invalid, `None` if valid.
#[derive(Clone)]
pub struct TextValidator(ValidatorFn);

impl TextValidator {
  pub fn validate(&self, value: &str) -> Option<String> {
    (self.0)(value)
  }
}

impl<F: Fn(&str) -> Option<String> + 'static> From<F> for TextValidator {
  fn from(f: F) -> Self {
    TextValidator(Rc::new(f))
  }
}

type FieldValidateFn = Rc<dyn Fn() -> bool>;
type FieldResetFn = Rc<dyn Fn()>;

#[derive(Clone)]
struct RegisteredField {
  id: u64,
  validate: FieldValidateFn,
  reset: FieldResetFn,
}

#[derive(Default)]
struct FormInner {
  next_id: u64,
  fields: Vec<RegisteredField>,
}

/// Controller for a [`Form`] widget. Call [`FormController::validate`] on submit to run every
/// descendant field's validator and display error messages inline.
#[derive(Clone, Default)]
pub struct FormController {
  inner: Rc<RefCell<FormInner>>,
}

impl FormController {
  pub fn new() -> Self {
    Self::default()
  }

  /// Validates every registered field inside the form. Returns `true` only if all fields pass.
  pub fn validate(&self) -> bool {
    let fields = self.inner.borrow().fields.clone();
    let mut all_valid = true;
    for field in fields {
      if !(field.validate)() {
        all_valid = false;
      }
    }
    all_valid
  }

  /// Clears validation errors on all registered fields.
  pub fn reset(&self) {
    let fields = self.inner.borrow().fields.clone();
    for field in fields {
      (field.reset)();
    }
  }

  pub(crate) fn register(&self, validate: FieldValidateFn, reset: FieldResetFn) -> FormFieldGuard {
    let id = {
      let mut inner = self.inner.borrow_mut();
      inner.next_id += 1;
      let id = inner.next_id;
      inner.fields.push(RegisteredField { id, validate, reset });
      id
    };
    FormFieldGuard { inner: Rc::clone(&self.inner), id }
  }
}

pub(crate) struct FormFieldGuard {
  inner: Rc<RefCell<FormInner>>,
  id: u64,
}

impl Drop for FormFieldGuard {
  fn drop(&mut self) {
    self.inner.borrow_mut().fields.retain(|f| f.id != self.id);
  }
}

/// Groups validated inputs under a shared [`FormController`] (Flutter's `Form`).
#[derive(Widget)]
#[non_exhaustive]
pub struct Form {
  pub controller: FormController,
  pub child: Widget,
}

impl Element for Form {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let mut values = AnyMap::new();
    values.insert(Rc::new(self.controller.clone()));
    Some(cx.context().with_scope(values))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(self.child.clone())
  }
}

//! Route-stack [`Navigator`] with named routes, system Back handling, and [`Hero`] shared-element
//! transitions across routes.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use anymap3::AnyMap;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::render::{Offset, Rect, Renderer, Size};
use crate::{Context, Element, EventKey, InputEvent, NodeCx, Signal, Widget, keys};

type RouteBuilderFn = Rc<dyn Fn(&Context) -> Widget>;

/// Builder closure that constructs a route's screen widget.
#[derive(Clone)]
pub struct RouteBuilder(RouteBuilderFn);

impl RouteBuilder {
  pub fn build(&self, context: &Context) -> Widget {
    (self.0)(context)
  }
}

impl<F: Fn(&Context) -> Widget + 'static> From<F> for RouteBuilder {
  fn from(f: F) -> Self {
    RouteBuilder(Rc::new(f))
  }
}

/// One route entry on a [`Navigator`] stack.
#[derive(Clone)]
pub struct Route {
  pub id: u64,
  pub name: Option<String>,
  pub builder: RouteBuilder,
}

impl PartialEq for Route {
  fn eq(&self, other: &Self) -> bool {
    self.id == other.id
  }
}

/// Imperative controller for a [`Navigator`] route stack (Flutter's `NavigatorState`).
#[derive(Clone)]
pub struct NavigatorController {
  stack: Signal<Vec<Route>>,
  named_routes: Rc<RefCell<HashMap<String, RouteBuilder>>>,
  next_id: Rc<Cell<u64>>,
}

impl Default for NavigatorController {
  fn default() -> Self {
    Self::new()
  }
}

impl NavigatorController {
  pub fn new() -> Self {
    NavigatorController {
      stack: Signal::new(Vec::new()),
      named_routes: Rc::new(RefCell::new(HashMap::new())),
      next_id: Rc::new(Cell::new(1)),
    }
  }

  /// Registers named routes for [`Self::push_named`].
  pub fn set_routes(&self, routes: HashMap<String, RouteBuilder>) {
    *self.named_routes.borrow_mut() = routes;
  }

  /// Pushes a new route onto the stack.
  pub fn push(&self, name: Option<String>, builder: impl Into<RouteBuilder>) {
    let id = self.next_id.get();
    self.next_id.set(id + 1);
    let mut s = self.stack.peek();
    s.push(Route { id, name, builder: builder.into() });
    self.stack.set(s);
  }

  /// Pushes a named route previously registered on [`Navigator::routes`].
  /// Returns `true` if the route existed.
  pub fn push_named(&self, name: &str) -> bool {
    let builder = self.named_routes.borrow().get(name).cloned();
    if let Some(b) = builder {
      self.push(Some(name.to_string()), b);
      true
    } else {
      false
    }
  }

  /// Replaces the top route with a new route.
  pub fn push_replacement(&self, name: Option<String>, builder: impl Into<RouteBuilder>) {
    let id = self.next_id.get();
    self.next_id.set(id + 1);
    let mut s = self.stack.peek();
    let _ = s.pop();
    s.push(Route { id, name, builder: builder.into() });
    self.stack.set(s);
  }

  /// Pops the top route if more than one route is on the stack. Returns `true` if popped.
  pub fn pop(&self) -> bool {
    let mut s = self.stack.peek();
    if s.len() > 1 {
      s.pop();
      self.stack.set(s);
      true
    } else {
      false
    }
  }

  /// Pops routes until `predicate` returns `true` for the top route (always keeping the root).
  pub fn pop_until(&self, predicate: impl Fn(&Route) -> bool) {
    let mut s = self.stack.peek();
    let before = s.len();
    while s.len() > 1 && !s.last().is_some_and(&predicate) {
      s.pop();
    }
    if s.len() != before {
      self.stack.set(s);
    }
  }

  /// Pops the top route when `can_pop()` is true (convenience alias matching Flutter).
  pub fn maybe_pop(&self) -> bool {
    self.pop()
  }

  pub fn can_pop(&self) -> bool {
    self.stack.peek().len() > 1
  }

  pub fn depth(&self) -> usize {
    self.stack.peek().len()
  }

  pub fn current_name(&self) -> Option<String> {
    self.stack.peek().last().and_then(|r| r.name.clone())
  }
}

#[derive(Default)]
struct NavigatorMountState {
  controller: Option<NavigatorController>,
  initialized: bool,
}

/// Manages a stack of routes with `push`, `pop`, named routes, and system Back dispatch
/// (Flutter's `Navigator`).
#[derive(Widget)]
#[non_exhaustive]
pub struct Navigator {
  /// Optional external controller; created automatically when unset.
  #[widget(optional)]
  pub controller: Option<NavigatorController>,
  /// Named route table (`"/settings" => RouteBuilder::from(...)`).
  #[widget(optional)]
  pub routes: HashMap<String, RouteBuilder>,
  /// Initial route name looked up in `routes` when mounting.
  #[widget(optional)]
  pub initial_route: Option<String>,
  /// Fallback initial route widget when `initial_route` is unset.
  #[widget(optional)]
  pub home: Option<Widget>,
}

impl Navigator {
  /// Returns the nearest enclosing [`NavigatorController`].
  pub fn of(context: &Context) -> Option<NavigatorController> {
    context.try_read::<NavigatorController>().map(|c| (*c).clone())
  }
}

impl Element for Navigator {
  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<NavigatorMountState>();
    let mut st = state.borrow_mut();
    let ctrl = self
      .controller
      .clone()
      .unwrap_or_else(|| st.controller.get_or_insert_with(NavigatorController::new).clone());
    if !self.routes.is_empty() {
      ctrl.set_routes(self.routes.clone());
    }
    if !st.initialized {
      st.initialized = true;
      if ctrl.depth() == 0 {
        let pushed_named = self.initial_route.as_deref().is_some_and(|n| ctrl.push_named(n));
        if !pushed_named && let Some(home) = self.home.clone() {
          ctrl.push(Some("/".to_string()), move |_: &Context| home.clone());
        }
      }
    }
    let mut values = AnyMap::new();
    values.insert(Rc::new(ctrl));
    Some(cx.context().with_scope(values))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(NavigatorBody))
  }
}

struct NavigatorBody;

impl Element for NavigatorBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let ctrl = context.read::<NavigatorController>();
    let stack = ctrl.stack.get();
    let top = stack.last()?;
    let screen = top.builder.build(context).with_key(top.id);
    let back_ctrl = (*ctrl).clone();
    Some(Widget::from(InputEvent {
      event: Rc::new(move |ev: &EventKey| {
        if ev.key == keys::BACK && back_ctrl.pop() {
          ev.handle();
        }
      }),
      focus_id: None,
      focusable: false,
      activate_on_click: None,
      child: Some(screen),
    }))
  }
}

// ---------------------------------------------------------------------------
// Hero (Tier 3 shared-element transition across routes)
// ---------------------------------------------------------------------------

thread_local! {
  static HERO_RECTS: RefCell<HashMap<String, Rect>> = RefCell::new(HashMap::new());
}

/// Exchanges this window's hero rects with `other` (see `window`).
pub(crate) fn swap_window_state(other: &mut HashMap<String, Rect>) {
  HERO_RECTS.with(|h| std::mem::swap(&mut *h.borrow_mut(), other));
}

#[derive(Default)]
struct HeroState {
  from_rect: Option<Rect>,
  initialized: bool,
}

/// Shared-element transition widget (Flutter's `Hero`).
///
/// When a new route mounts a `Hero` with the same `tag` as a `Hero` from the previous route,
/// it smoothly interpolates from the prior screen position to its new laid-out position.
#[derive(Widget)]
#[non_exhaustive]
pub struct Hero {
  pub tag: String,
  /// Transition duration in milliseconds (default `260.0`).
  #[widget(optional)]
  pub duration_ms: f32,
  pub child: Widget,
}

impl Element for Hero {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let target = cx.rect();
    let state = cx.state::<HeroState>();
    let from = {
      let mut st = state.borrow_mut();
      if !st.initialized {
        st.initialized = true;
        let prev = HERO_RECTS.with(|m| m.borrow().get(&self.tag).copied());
        if let Some(prev_rect) = prev
          && ((prev_rect.x - target.x).abs() > 1.0 || (prev_rect.y - target.y).abs() > 1.0)
        {
          st.from_rect = Some(prev_rect);
        }
      }
      st.from_rect
    };

    let dur = if self.duration_ms > 0.0 { self.duration_ms } else { 260.0 };
    if let Some(prev) = from {
      let t = cx.animate_f32(1.0, dur, crate::Curve::FastOutSlowIn);
      if t >= 0.999 {
        state.borrow_mut().from_rect = None;
      } else {
        // Subtle flight indicator connecting previous and target origins during transition.
        let dx = (prev.x - target.x) * (1.0 - t);
        let dy = (prev.y - target.y) * (1.0 - t);
        let flight = target.translate(Offset::new(dx, dy));
        cx.renderer.fill_rect(
          flight,
          cx.theme().color_scheme.primary.with_opacity(0.08 * (1.0 - t)),
          8.0,
        );
      }
    }
    HERO_RECTS.with(|m| {
      m.borrow_mut().insert(self.tag.clone(), target);
    });
    cx.paint_children();
  }
}

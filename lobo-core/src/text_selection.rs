//! Browser-like text selection over many [`Text`](crate::Text) widgets: [`SelectionArea`].
//!
//! Every `Text` painted inside an area registers itself (its rect, its visual lines and
//! where each character sits) once per frame, in paint order, which is reading order.
//! The area turns presses and drags into a selection between two points of that list,
//! draws nothing itself, and asks each `Text` to repaint its own highlight.
//!
//! Registration rides on `PaintCx::on_walk`, so a `Text` whose cached paint is replayed
//! still takes its place in the list.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate::layout::{Constraints, LayoutCx, PaintCx, focus};
use crate::pointer::{DragRole, PointerButton, PointerEvent, alloc_region_id, focus_target_at};
use crate::render::{Offset, Rect, Renderer, Size, TextPaint};
use crate::tree::Repaint;
use crate::{
  Element, EventCallback, EventKey, NodeCx, Widget, clipboard_write, global_events, keys,
};

/// Makes the text of every `Text` in `child` selectable, as on a web page: drag across
/// any number of them, double-click a word, triple-click a whole `Text`, then press
/// Cmd/Ctrl+C; Cmd/Ctrl+A selects all of the area's text, Escape clears it.
///
/// A drag may start on a tap-only `GestureDetector` (a clickable row): once the pointer
/// moves [`DRAG_THRESHOLD`](crate::DRAG_THRESHOLD) px the tap is cancelled and the drag
/// selects. Buttons, fields and other focusable widgets keep their presses.
/// Copied text puts a tab between `Text`s on the same row and a newline between rows.
/// One area holds the selection at a time: pressing in another clears it.
/// `disabled: true` turns selection off for `child`, also inside another area.
#[derive(Widget)]
#[non_exhaustive]
pub struct SelectionArea {
  pub child: Widget,
  #[widget(optional)]
  pub disabled: bool,
}

/// A point in an area's text: a `Text` (by its layer id) and a byte offset in its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pos {
  key: u64,
  byte: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sel {
  anchor: Pos,
  focus: Pos,
}

/// One visual line of a `Text`: its byte range in the text, and the x of every
/// character boundary in it (from `start` to `end`), relative to the text's left edge.
pub(crate) struct Line {
  pub(crate) start: usize,
  pub(crate) end: usize,
  pub(crate) xs: Vec<(usize, f32)>,
}

impl Line {
  fn x_of(&self, byte: usize) -> f32 {
    let i = self.xs.partition_point(|&(b, _)| b < byte);
    self.xs.get(i).or(self.xs.last()).map_or(0.0, |&(_, x)| x)
  }

  /// The boundary nearest to `x`.
  fn byte_at(&self, x: f32) -> usize {
    let mut prev = (self.start, 0.0);
    for &(b, bx) in &self.xs {
      if bx >= x {
        return if x - prev.1 < bx - x { prev.0 } else { b };
      }
      prev = (b, bx);
    }
    self.end
  }
}

/// What a selectable `Text` registers each frame.
struct Entry {
  key: u64,
  rect: Rect,
  text: Rc<str>,
  lines: Rc<Vec<Line>>,
  line_height: f32,
  /// Cut with `…`: a selection reaching the end of what shows copies the rest too.
  truncated: bool,
  repaint: Repaint,
}

impl Entry {
  fn shown_end(&self) -> usize {
    self.lines.last().map_or(0, |l| l.end)
  }

  fn pos_at(&self, p: Offset) -> usize {
    if self.lines.is_empty() || p.y < self.rect.y {
      return 0;
    }
    if p.y >= self.rect.bottom() {
      return self.text.len();
    }
    let i = ((p.y - self.rect.y) / self.line_height.max(1.0)) as usize;
    self.lines[i.min(self.lines.len() - 1)].byte_at(p.x - self.rect.x)
  }

  /// Vertical, then horizontal distance from `p` to this text's box.
  fn distance(&self, p: Offset) -> (f32, f32) {
    let r = self.rect;
    let gap = |v: f32, lo: f32, hi: f32| {
      if v < lo {
        lo - v
      } else if v > hi {
        v - hi
      } else {
        0.0
      }
    };
    (gap(p.y, r.y, r.bottom()), gap(p.x, r.x, r.right()))
  }
}

#[derive(Default)]
pub(crate) struct Area {
  enabled: Cell<bool>,
  /// This frame's entries, while the walk is inside the area.
  building: RefCell<Vec<Rc<Entry>>>,
  /// The last complete frame's entries, in reading order.
  entries: RefCell<Vec<Rc<Entry>>>,
  sel: Cell<Option<Sel>>,
  dragging: Cell<bool>,
  last_click: Cell<Option<(web_time::Instant, Offset, u8)>>,
}

thread_local! {
  /// Areas the paint walk is inside, innermost last.
  static STACK: RefCell<Vec<Rc<Area>>> = const { RefCell::new(Vec::new()) };
  /// The area that was last pressed: it takes Cmd/Ctrl+C and Cmd/Ctrl+A.
  static ACTIVE: RefCell<Weak<Area>> = const { RefCell::new(Weak::new()) };
}

fn innermost() -> Option<Rc<Area>> {
  STACK.with(|s| s.borrow().last().cloned())
}

fn is_active(area: &Rc<Area>) -> bool {
  ACTIVE.with(|a| a.borrow().upgrade().is_some_and(|x| Rc::ptr_eq(&x, area)))
}

impl Area {
  fn index(&self, key: u64) -> Option<usize> {
    self.entries.borrow().iter().position(|e| e.key == key)
  }

  /// The selection as (first index, byte), (last index, byte), in reading order.
  fn span(&self) -> Option<((usize, usize), (usize, usize))> {
    let sel = self.sel.get()?;
    let a = (self.index(sel.anchor.key)?, sel.anchor.byte);
    let f = (self.index(sel.focus.key)?, sel.focus.byte);
    let (s, e) = if a <= f { (a, f) } else { (f, a) };
    (s != e).then_some((s, e))
  }

  /// The selected byte range of the `Text` with `key` (the end may pass its length).
  fn range_of(&self, key: u64) -> Option<(usize, usize)> {
    let ((si, sb), (ei, eb)) = self.span()?;
    let i = self.index(key)?;
    if i < si || i > ei {
      return None;
    }
    let start = if i == si { sb } else { 0 };
    let end = if i == ei { eb } else { usize::MAX };
    (start < end).then_some((start, end))
  }

  fn set(&self, sel: Option<Sel>) {
    if self.sel.replace(sel) != sel {
      for e in self.entries.borrow().iter() {
        e.repaint.mark();
      }
    }
  }

  fn hit(&self, p: Offset) -> Option<Pos> {
    let entries = self.entries.borrow();
    let e = entries.iter().min_by(|a, b| {
      let (da, db) = (a.distance(p), b.distance(p));
      da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })?;
    Some(Pos { key: e.key, byte: e.pos_at(p) })
  }

  fn press(self: &Rc<Self>, p: Offset) {
    let previous = ACTIVE.with(|a| a.replace(Rc::downgrade(self)));
    if let Some(prev) = previous.upgrade()
      && !Rc::ptr_eq(&prev, self)
    {
      prev.set(None);
    }
    // Like a click on a web page's text: fields lose the keyboard focus.
    focus::set(None);

    let now = web_time::Instant::now();
    let clicks = match self.last_click.get() {
      Some((at, q, n))
        if now.duration_since(at).as_millis() < 500 && (p.x - q.x).hypot(p.y - q.y) < 4.0 =>
      {
        n % 3 + 1
      }
      _ => 1,
    };
    self.last_click.set(Some((now, p, clicks)));

    let Some(hit) = self.hit(p) else {
      self.set(None);
      return;
    };
    let text = self.entries.borrow().iter().find(|e| e.key == hit.key).map(|e| e.text.clone());
    let text = text.unwrap_or_default();
    let (start, end) = match clicks {
      1 => (hit.byte, hit.byte),
      2 => crate::text_edit::word_range_at(&text, hit.byte.min(text.len())),
      _ => (0, text.len()),
    };
    self.dragging.set(clicks == 1);
    self.set(Some(Sel {
      anchor: Pos { key: hit.key, byte: start },
      focus: Pos { key: hit.key, byte: end },
    }));
  }

  fn drag_to(&self, p: Offset) {
    if let (Some(sel), Some(focus)) = (self.sel.get(), self.hit(p)) {
      self.set(Some(Sel { anchor: sel.anchor, focus }));
    }
  }

  fn select_all(&self) {
    let entries = self.entries.borrow();
    let (Some(first), Some(last)) = (entries.first(), entries.last()) else { return };
    let sel = Sel {
      anchor: Pos { key: first.key, byte: 0 },
      focus: Pos { key: last.key, byte: last.text.len() },
    };
    drop(entries);
    self.set(Some(sel));
  }

  /// The selected text: a tab between `Text`s on one row, a newline between rows.
  pub(crate) fn selected_text(&self) -> String {
    let Some(((si, sb), (ei, eb))) = self.span() else { return String::new() };
    let entries = self.entries.borrow();
    let mut out = String::new();
    for i in si..=ei {
      let e = &entries[i];
      let len = e.text.len();
      let start = if i == si { sb.min(len) } else { 0 };
      let mut end = if i == ei { eb.min(len) } else { len };
      if e.truncated && end >= e.shown_end() {
        end = len;
      }
      if i > si {
        let prev = &entries[i - 1];
        out.push(if e.rect.y >= prev.rect.bottom() - 1.0 { '\n' } else { '\t' });
      }
      out.push_str(&e.text[start..end.max(start)]);
    }
    out
  }

  fn on_key(self: &Rc<Self>, event: &EventKey) {
    if !is_active(self) {
      return;
    }
    let primary = event.modifiers.is_primary();
    match event.key {
      'c' | 'C' if primary => {
        let text = self.selected_text();
        if !text.is_empty() {
          clipboard_write(&text);
          event.handle();
        }
      }
      'a' | 'A' if primary => {
        self.select_all();
        event.handle();
      }
      keys::ESCAPE if self.span().is_some() => {
        self.set(None);
        event.handle();
      }
      _ => {}
    }
  }
}

/// What a `SelectionArea` node keeps.
#[derive(Default)]
struct AreaState {
  area: Rc<Area>,
  region_id: Option<u64>,
  keys: Option<KeyListener>,
}

struct KeyListener(EventCallback);

impl Drop for KeyListener {
  fn drop(&mut self) {
    global_events.remove(&self.0);
  }
}

impl Element for SelectionArea {
  fn children(&self) -> Vec<Widget> {
    vec![self.child.clone()]
  }

  fn attach(&self, cx: &NodeCx) {
    let state = cx.state::<AreaState>();
    let mut st = state.borrow_mut();
    if st.keys.is_none() {
      let area = Rc::downgrade(&st.area);
      let callback: EventCallback = Rc::new(move |e: &EventKey| {
        if let Some(area) = area.upgrade() {
          area.on_key(e);
        }
      });
      global_events.register(&callback, None);
      st.keys = Some(KeyListener(callback));
    }
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    cx.layout_stacked(constraints)
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<AreaState>();
    let (area, id) = {
      let mut st = state.borrow_mut();
      let id = *st.region_id.get_or_insert_with(alloc_region_id);
      (st.area.clone(), id)
    };
    area.enabled.set(!self.disabled);
    if self.disabled {
      area.set(None);
    }

    let begin = area.clone();
    cx.on_walk(Rc::new(move || {
      begin.building.borrow_mut().clear();
      STACK.with(|s| s.borrow_mut().push(begin.clone()));
    }));
    if !self.disabled {
      // Under the children: a press goes to anything inside that handles it first.
      let a = area.clone();
      cx.register_pointer_role(
        id,
        DragRole::Claims,
        Rc::new(move |ev: &PointerEvent, _| match *ev {
          PointerEvent::Down { pos, button: PointerButton::Primary } => {
            if focus_target_at(pos) {
              return false;
            }
            a.press(pos);
            true
          }
          PointerEvent::Move(pos) if a.dragging.get() => {
            a.drag_to(pos);
            true
          }
          PointerEvent::Up { button: PointerButton::Primary, .. } => a.dragging.replace(false),
          PointerEvent::TouchCancel { .. } => {
            a.dragging.set(false);
            false
          }
          _ => false,
        }),
      );
    }
    cx.paint_children();
    let end = area.clone();
    cx.on_walk(Rc::new(move || {
      STACK.with(|s| s.borrow_mut().pop());
      let built = std::mem::take(&mut *end.building.borrow_mut());
      *end.entries.borrow_mut() = built;
    }));
  }
}

/// Per-`Text` cache of where its characters sit.
#[derive(Default)]
struct TextCache {
  key: Option<(Rc<str>, u32, TextPaint)>,
  lines: Rc<Vec<Line>>,
}

/// Byte ranges of `lines` (as `Text` wrapped them) in `text`. A cut last line ends
/// with `…`, which is not part of the text.
pub(crate) fn locate_lines(text: &str, lines: &[String], truncated: bool) -> Vec<(usize, usize)> {
  let mut at = 0;
  let mut out = Vec::with_capacity(lines.len());
  for (i, line) in lines.iter().enumerate() {
    let line = if truncated && i + 1 == lines.len() { line.trim_end_matches('…') } else { line };
    let start = text[at..].find(line).map_or(at, |o| at + o);
    let end = (start + line.len()).min(text.len());
    out.push((start, end));
    at = end;
  }
  out
}

/// For `Text::paint`, inside an enabled `SelectionArea`: draws the selection behind the
/// text and registers the text with the area. Does nothing outside one.
pub(crate) fn paint_text(
  cx: &mut PaintCx,
  text: &str,
  lines: &[String],
  truncated: bool,
  paint: &TextPaint,
  line_height: f32,
) {
  let Some(area) = innermost().filter(|a| a.enabled.get()) else { return };
  let rect = cx.rect();
  let key = cx.layer_id.0;

  let cache = cx.state::<TextCache>();
  let cache_key = (Rc::<str>::from(text), rect.width.to_bits(), paint.clone());
  let (text_rc, lines_rc) = {
    let mut c = cache.borrow_mut();
    if c.key.as_ref() != Some(&cache_key) {
      let ranges = locate_lines(text, lines, truncated);
      let built = ranges
        .iter()
        .map(|&(start, end)| {
          let slice = &text[start..end];
          let mut xs = vec![(start, 0.0)];
          for (rel, ch) in slice.char_indices() {
            let to = rel + ch.len_utf8();
            xs.push((start + to, cx.renderer.measure_text(&slice[..to], paint).width));
          }
          Line { start, end, xs }
        })
        .collect();
      c.lines = Rc::new(built);
      c.key = Some(cache_key);
    }
    (c.key.as_ref().map(|k| k.0.clone()).unwrap_or_default(), c.lines.clone())
  };

  if let Some((s, e)) = area.range_of(key) {
    // Light text sits on a dark or colored fill: a light highlight shows there.
    let c = paint.color;
    let light = 0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32 > 160.0;
    let color = if light {
      crate::render::Color::WHITE.with_opacity(0.35)
    } else {
      cx.theme().color_scheme.primary.with_opacity(0.25)
    };
    for (i, line) in lines_rc.iter().enumerate() {
      let (from, to) = (s.max(line.start), e.min(line.end));
      // A selection running on past this line's end also covers the break.
      let past = e > line.end && s <= line.end;
      if from >= to && !past {
        continue;
      }
      let x0 = line.x_of(from.min(line.end));
      let x1 = if from < to { line.x_of(to) } else { x0 };
      let w = (x1 - x0) + if past { line_height * 0.3 } else { 0.0 };
      let y = rect.y + i as f32 * line_height;
      cx.renderer.fill_rect(Rect::new(rect.x + x0, y, w.max(1.0), line_height), color, 2.0);
    }
  }

  let entry = Rc::new(Entry {
    key,
    rect,
    text: text_rc,
    lines: lines_rc,
    line_height,
    truncated,
    repaint: cx.repaint_handle(),
  });
  cx.on_walk(Rc::new(move || {
    if let Some(area) = innermost() {
      area.building.borrow_mut().push(entry.clone());
    }
  }));
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn wrapped_and_cut_lines_map_back_to_the_text() {
    let text = "alpha beta\ngamma delta";
    let lines = vec!["alpha".to_string(), "beta".into(), "gamma de…".into()];
    assert_eq!(locate_lines(text, &lines, true), vec![(0, 5), (6, 10), (11, 19)]);
  }
}

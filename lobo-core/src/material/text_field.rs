//! Single-line and multi-line text input with full cursor navigation, selection, clipboard,
//! IME composition, soft-keyboard hints, and form validation.

use std::cell::RefCell;
use std::rc::Rc;

use crate::app::CursorIcon;
use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{ValueChanged, control_no_activate, disabled_fg};
use crate::material::form::{FormController, FormFieldGuard, TextValidator};
use crate::render::Color;
use crate::render::{
  Border, BoxPaint, IconData, Offset, Rect, Renderer, Size, TextPaint, draw_box, draw_caret,
  draw_icon,
};
use crate::text_edit::{
  ImeEvent, ImeRequest, TextEditState, TextInputType, TextSelection, VisualLine,
  layout_visual_lines,
};
use crate::theme::ThemeData;
use crate::{Context, Element, EventKey, KeyHandler, NodeCx, PointerEvent, Signal, Widget, keys};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextFieldVariant {
  #[default]
  Outlined,
  Filled,
  /// No box, border or inset: looks like plain text and is exactly as tall as its text
  /// (wrapped, when multi-line). With `read_only` it is selectable text.
  Plain,
}

/// A single-line or multi-line text input (Flutter's `TextField`).
///
/// The text lives in `controller`, so the app reads and writes it like any signal.
/// Supports caret movement (arrows, Home/End, Cmd/Ctrl word jumps, Up/Down in multi-line),
/// Shift+navigation selection, click/double-click/triple-click/drag selection, clipboard
/// (Cmd/Ctrl+C/X/V), IME preedit & commit, `error_text`, and [`crate::Form`] validation.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct TextField {
  pub controller: Signal<String>,
  /// Label rendered above the input box.
  #[widget(optional)]
  pub label: Option<String>,
  /// Placeholder shown inside the input box while empty.
  #[widget(optional)]
  pub hint: Option<String>,
  /// Helper / description text rendered below the input box.
  #[widget(optional)]
  pub helper_text: Option<String>,
  /// Error message rendered in error color below the input box (overrides `helper_text`).
  #[widget(optional)]
  pub error_text: Option<String>,
  /// Optional validator run when an enclosing [`crate::Form`] validates.
  #[widget(optional)]
  pub validator: Option<TextValidator>,
  #[widget(optional)]
  pub prefix_icon: Option<IconData>,
  #[widget(optional)]
  pub suffix_icon: Option<IconData>,
  #[widget(optional)]
  pub obscure_text: bool,
  #[widget(optional)]
  pub disabled: bool,
  #[widget(optional)]
  pub max_length: Option<usize>,
  /// Maximum visible lines. Defaults to single-line (`Some(1)`); set to `Some(n)` with `n > 1`
  /// for a multi-line box.
  #[widget(optional)]
  pub max_lines: Option<usize>,
  /// Minimum visible lines for multi-line fields.
  #[widget(optional)]
  pub min_lines: Option<usize>,
  /// Soft keyboard / input method hint.
  #[widget(optional)]
  pub input_type: TextInputType,
  #[widget(optional)]
  pub variant: TextFieldVariant,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<String>>,
  #[widget(optional)]
  pub on_submitted: Option<ValueChanged<String>>,
  /// Selectable and copyable (click, drag, double/triple click, Cmd/Ctrl+A/C) but not
  /// editable, and without a caret.
  #[widget(optional)]
  pub read_only: bool,
  /// Text size in logical pixels (default: the theme's `body_medium`).
  #[widget(optional)]
  pub font_size: Option<f32>,
}

impl TextField {
  fn plain(&self) -> bool {
    self.variant == TextFieldVariant::Plain
  }

  /// The paint for the field's text.
  fn body_paint(&self, t: &ThemeData) -> TextPaint {
    let mut style = t.text_theme.body_medium.clone();
    if let Some(size) = self.font_size {
      style.size = size;
    }
    style.resolve(t)
  }

  fn is_multiline(&self) -> bool {
    self.max_lines.is_some_and(|n| n > 1) || self.input_type == TextInputType::Multiline
  }

  fn visible_line_count(&self) -> usize {
    if !self.is_multiline() {
      return 1;
    }
    let min = self.min_lines.unwrap_or(3).max(1);
    self.max_lines.unwrap_or(min).max(min)
  }

  fn effective_input_type(&self) -> TextInputType {
    if self.obscure_text {
      TextInputType::Password
    } else if self.is_multiline() && self.input_type == TextInputType::Text {
      TextInputType::Multiline
    } else {
      self.input_type
    }
  }

  fn set_text(&self, text: String) {
    self.controller.set(text.clone());
    if let Some(cb) = &self.on_changed {
      cb.call(text);
    }
  }
}

#[derive(Clone)]
struct TextFieldShared {
  edit: Rc<RefCell<TextEditState>>,
  rev: Signal<u64>,
  validation_error: Signal<Option<String>>,
  /// Snapshot of the last painted text layout geometry for accurate pointer hit-testing.
  hit_cache: Rc<RefCell<HitCache>>,
  region_id: Rc<RefCell<Option<u64>>>,
}

impl TextFieldShared {
  fn new() -> Self {
    TextFieldShared {
      edit: Rc::new(RefCell::new(TextEditState::default())),
      rev: Signal::new(0),
      validation_error: Signal::new(None),
      hit_cache: Rc::new(RefCell::new(HitCache::default())),
      region_id: Rc::new(RefCell::new(None)),
    }
  }

  fn bump(&self) {
    self.rev.set(self.rev.peek().wrapping_add(1));
  }
}

#[derive(Default)]
struct HitCache {
  text_origin: Offset,
  line_height: f32,
  lines: Vec<(usize, usize, String)>,
  char_widths: Vec<(usize, Vec<(usize, f32)>)>,
  obscure: bool,
  scroll_x: f32,
  scroll_y: f32,
}

impl HitCache {
  fn byte_index_at(&self, pos: Offset, text: &str) -> usize {
    if self.lines.is_empty() || text.is_empty() {
      return 0;
    }
    let lh = self.line_height.max(1.0);
    let rel_y = (pos.y - self.text_origin.y + self.scroll_y).max(0.0);
    let line_idx = ((rel_y / lh).floor() as usize).min(self.lines.len() - 1);
    let rel_x = (pos.x - self.text_origin.x + self.scroll_x).max(0.0);
    let (byte_start, byte_end, _) = &self.lines[line_idx];
    let Some((_, widths)) = self.char_widths.get(line_idx) else {
      return *byte_end;
    };
    let mut prev_offset = *byte_start;
    let mut prev_w = 0.0f32;
    for &(byte_off, w) in widths {
      if rel_x < (prev_w + w) * 0.5 {
        return prev_offset;
      }
      prev_offset = byte_off;
      prev_w = w;
    }
    let res = *byte_end;
    if self.obscure {
      // Map char index from obscured bullets back into raw text byte offset.
      let chars = self.lines[..line_idx].iter().map(|(_, _, s)| s.chars().count()).sum::<usize>()
        + widths.iter().take_while(|&&(o, _)| o <= prev_offset).count();
      text.char_indices().nth(chars).map_or(text.len(), |(b, _)| b)
    } else {
      res.min(text.len())
    }
  }
}

#[derive(Default)]
struct TextFieldMountState {
  shared: Option<TextFieldShared>,
  form_guard: Option<FormFieldGuard>,
}

#[derive(Clone)]
struct TextFieldHandler {
  field: TextField,
  shared: TextFieldShared,
}

impl TextFieldHandler {
  fn apply_text(&self, next: String) {
    if self.field.read_only {
      return;
    }
    self.field.set_text(next);
    if self.shared.validation_error.peek().is_some()
      && let Some(v) = &self.field.validator
    {
      self.shared.validation_error.set(v.validate(&self.field.controller.peek()));
    }
    self.shared.bump();
  }

  fn handle_ime(&self, event: &ImeEvent) -> bool {
    let mut ed = self.shared.edit.borrow_mut();
    match event {
      ImeEvent::Enabled => true,
      ImeEvent::Preedit(s, range) => {
        ed.preedit = if s.is_empty() { None } else { Some((s.clone(), *range)) };
        drop(ed);
        self.shared.bump();
        true
      }
      ImeEvent::Commit(_) if self.field.read_only => {
        ed.preedit = None;
        true
      }
      ImeEvent::Commit(s) => {
        ed.preedit = None;
        let cur = self.field.controller.peek();
        let insert = if self.field.is_multiline() { s.clone() } else { s.replace('\n', " ") };
        let next = ed.insert_text(&cur, &insert, self.field.max_length);
        drop(ed);
        self.apply_text(next);
        true
      }
      ImeEvent::Disabled => {
        let had = ed.preedit.take().is_some();
        drop(ed);
        if had {
          self.shared.bump();
        }
        had
      }
    }
  }
}

impl KeyHandler for TextFieldHandler {
  fn on_key(&self, event: &EventKey) -> bool {
    let primary = event.modifiers.is_primary();
    let shift = event.modifiers.shift;
    let word = event.modifiers.alt || event.modifiers.ctrl;
    let multiline = self.field.is_multiline();
    let text = self.field.controller.peek();

    if primary {
      match event.key {
        'a' | 'A' => {
          self.shared.edit.borrow_mut().select_all(&text);
          self.shared.bump();
          return true;
        }
        'c' | 'C' => {
          let _ = self.shared.edit.borrow_mut().copy(&text, self.field.obscure_text);
          return true;
        }
        'x' | 'X' if self.field.read_only => {
          let _ = self.shared.edit.borrow_mut().copy(&text, self.field.obscure_text);
          return true;
        }
        'x' | 'X' => {
          let cut = self.shared.edit.borrow_mut().cut(&text, self.field.obscure_text);
          if let Some(next) = cut {
            self.apply_text(next);
          }
          return true;
        }
        'v' | 'V' => {
          let pasted = self.shared.edit.borrow_mut().paste(&text, multiline, self.field.max_length);
          if let Some(next) = pasted {
            self.apply_text(next);
          }
          return true;
        }
        keys::LEFT => {
          let mut ed = self.shared.edit.borrow_mut();
          if event.modifiers.meta {
            ed.move_home(&text, shift, multiline);
          } else {
            ed.move_left(&text, shift, true);
          }
          drop(ed);
          self.shared.bump();
          return true;
        }
        keys::RIGHT => {
          let mut ed = self.shared.edit.borrow_mut();
          if event.modifiers.meta {
            ed.move_end(&text, shift, multiline);
          } else {
            ed.move_right(&text, shift, true);
          }
          drop(ed);
          self.shared.bump();
          return true;
        }
        keys::ENTER => {
          if let Some(cb) = &self.field.on_submitted {
            cb.call(text);
          }
          return true;
        }
        keys::BACKSPACE => {
          let next = self.shared.edit.borrow_mut().backspace(&text, true);
          self.apply_text(next);
          return true;
        }
        keys::DELETE => {
          let next = self.shared.edit.borrow_mut().delete_forward(&text, true);
          self.apply_text(next);
          return true;
        }
        _ => return false,
      }
    }

    match event.key {
      keys::LEFT => {
        self.shared.edit.borrow_mut().move_left(&text, shift, word);
        self.shared.bump();
        true
      }
      keys::RIGHT => {
        self.shared.edit.borrow_mut().move_right(&text, shift, word);
        self.shared.bump();
        true
      }
      keys::UP if multiline => {
        self.shared.edit.borrow_mut().move_up(&text, shift);
        self.shared.bump();
        true
      }
      keys::DOWN if multiline => {
        self.shared.edit.borrow_mut().move_down(&text, shift);
        self.shared.bump();
        true
      }
      keys::HOME => {
        self.shared.edit.borrow_mut().move_home(&text, shift, multiline);
        self.shared.bump();
        true
      }
      keys::END => {
        self.shared.edit.borrow_mut().move_end(&text, shift, multiline);
        self.shared.bump();
        true
      }
      keys::ESCAPE => {
        let mut ed = self.shared.edit.borrow_mut();
        let changed = !ed.selection.is_collapsed() || ed.preedit.take().is_some();
        if !ed.selection.is_collapsed() {
          let end = ed.selection.end();
          ed.selection = TextSelection::collapsed(end);
        }
        drop(ed);
        if changed {
          self.shared.bump();
        }
        changed
      }
      keys::ENTER => {
        if multiline {
          let next = self.shared.edit.borrow_mut().insert_text(&text, "\n", self.field.max_length);
          self.apply_text(next);
        } else {
          let mut ed = self.shared.edit.borrow_mut();
          ed.preedit = None;
          drop(ed);
          if let Some(cb) = &self.field.on_submitted {
            cb.call(text);
          }
        }
        true
      }
      keys::BACKSPACE => {
        let next = self.shared.edit.borrow_mut().backspace(&text, word);
        self.apply_text(next);
        true
      }
      keys::DELETE => {
        let next = self.shared.edit.borrow_mut().delete_forward(&text, word);
        self.apply_text(next);
        true
      }
      _ if event.modifiers.alt => false,
      k if k.is_control() || ('\u{F700}'..='\u{F8FF}').contains(&k) => false,
      k => {
        let mut buf = [0u8; 4];
        let s = k.encode_utf8(&mut buf);
        let next = self.shared.edit.borrow_mut().insert_text(&text, s, self.field.max_length);
        self.apply_text(next);
        true
      }
    }
  }
}

struct TextFieldBody {
  field: TextField,
  shared: TextFieldShared,
  handler: TextFieldHandler,
}

impl Element for TextField {
  fn attach(&self, cx: &NodeCx) {
    let state = cx.state::<TextFieldMountState>();
    let mut st = state.borrow_mut();
    let shared = st.shared.get_or_insert_with(TextFieldShared::new).clone();
    if let (Some(form), Some(validator)) =
      (cx.context().try_read::<FormController>(), self.validator.clone())
    {
      let ctrl = self.controller.clone();
      let err_sig = shared.validation_error.clone();
      let err_reset = shared.validation_error.clone();
      st.form_guard = Some(form.register(
        Rc::new(move || {
          let err = validator.validate(&ctrl.peek());
          let ok = err.is_none();
          err_sig.set(err);
          ok
        }),
        Rc::new(move || err_reset.set(None)),
      ));
    } else {
      st.form_guard = None;
    }
  }

  fn scope(&self, cx: &NodeCx) -> Option<Context> {
    let state = cx.state::<TextFieldMountState>();
    let shared = state.borrow_mut().shared.get_or_insert_with(TextFieldShared::new).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(shared));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _cx: &Context) -> Option<Widget> {
    Some(Widget::from(TextFieldControl { field: self.clone() }))
  }
}

struct TextFieldControl {
  field: TextField,
}

impl Element for TextFieldControl {
  fn build(&self, context: &Context) -> Option<Widget> {
    let shared = (*context.read::<TextFieldShared>()).clone();
    let enabled = !self.field.disabled;
    let handler = TextFieldHandler { field: self.field.clone(), shared: shared.clone() };
    Some(control_no_activate(
      &handler,
      TextFieldBody { field: self.field.clone(), shared, handler: handler.clone() },
      enabled,
    ))
  }
}

impl TextFieldBody {
  /// A plain field's height: its (wrapped) lines, within `min_lines`/`max_lines`.
  fn plain_height(&self, cx: &LayoutCx, text: &str, body: &TextPaint, width: f32) -> f32 {
    let line_h = cx.measure_text("", body).height.max(body.size * 1.2);
    let lines = if self.field.is_multiline() {
      let n = layout_visual_lines(text, width, &|s| cx.measure_text(s, body).width).len();
      let n = n.max(self.field.min_lines.unwrap_or(1));
      self.field.max_lines.map_or(n, |m| n.min(m.max(1)))
    } else {
      1
    };
    lines.max(1) as f32 * line_h
  }

  const INPUT_HEIGHT: f32 = 40.0;
  const LINE_HEIGHT_EST: f32 = 20.0;
  const LABEL_GAP: f32 = 22.0;
  const HELPER_GAP: f32 = 22.0;

  fn box_height(&self) -> f32 {
    if self.field.is_multiline() {
      let lines = self.field.visible_line_count().max(1) as f32;
      (lines * Self::LINE_HEIGHT_EST + 20.0).max(Self::INPUT_HEIGHT)
    } else {
      Self::INPUT_HEIGHT
    }
  }

  fn has_footer(&self) -> bool {
    self.field.helper_text.is_some()
      || self.field.error_text.is_some()
      || self.shared.validation_error.peek().is_some()
      || self.field.validator.is_some()
  }

  fn total_height(&self) -> f32 {
    let mut h = self.box_height();
    if self.field.label.is_some() {
      h += Self::LABEL_GAP;
    }
    if self.has_footer() {
      h += Self::HELPER_GAP;
    }
    h
  }
}

impl Element for TextFieldBody {
  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    if self.field.plain() {
      let text = self.field.controller.peek();
      let body = self.field.body_paint(cx.theme());
      let w = if constraints.has_bounded_width() {
        constraints.max_width
      } else {
        cx.measure_text(&text, &body).width + 2.0
      };
      let h = self.plain_height(cx, &text, &body, w);
      return constraints.constrain(Size::new(w, h));
    }
    let w = if constraints.has_bounded_width() { constraints.max_width } else { 280.0 };
    constraints.constrain(Size::new(w, self.total_height()))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let outer = cx.rect();
    let focused = cx.is_focused();
    let hovered = cx.is_hovered();
    // Subscribe to text, editing revision (caret/selection/IME), and validation error.
    let text = self.field.controller.get();
    let _rev = self.shared.rev.get();
    let val_error = self.shared.validation_error.get();
    let active_error = self.field.error_text.as_ref().or(val_error.as_ref());

    if hovered && !self.field.disabled {
      cx.set_hover_cursor(CursorIcon::Text);
    }
    let plain = self.field.plain();

    // 1. Optional label above input box.
    let mut input_y = outer.y;
    if let Some(label) = &self.field.label {
      let label_color = if active_error.is_some() {
        s.error
      } else if self.field.disabled {
        s.on_surface_variant.with_opacity(0.6)
      } else {
        s.on_surface
      };
      let label_paint =
        TextPaint { color: label_color, size: 13.5, bold: true, ..Default::default() };
      cx.renderer.draw_text(Offset::new(outer.x, outer.y), label, &label_paint);
      input_y += Self::LABEL_GAP;
    }

    let box_h = if plain {
      outer.bottom() - input_y
    } else {
      self.box_height().min(outer.bottom() - input_y).max(0.0)
    };
    let r = cx.renderer.snap_rect(Rect::new(outer.x, input_y, outer.width, box_h));

    // 2. Input box + focus / error border.
    let bg = match self.field.variant {
      TextFieldVariant::Outlined => {
        if self.field.disabled {
          s.surface_container_low
        } else {
          s.surface
        }
      }
      TextFieldVariant::Filled => s.surface_container,
      TextFieldVariant::Plain => Color::TRANSPARENT,
    };
    let border_color = if active_error.is_some() {
      s.error
    } else if self.field.disabled {
      s.outline_variant
    } else if focused {
      s.primary
    } else {
      s.outline
    };
    if focused && !self.field.disabled && !plain {
      let ring_color = if active_error.is_some() {
        s.error.with_opacity(0.45)
      } else {
        s.secondary.with_opacity(0.65)
      };
      cx.renderer.stroke_rect(r.inflate(2.0), Border { color: ring_color, width: 2.0 }, 8.0);
    }
    if !plain {
      draw_box(
        &mut cx.renderer,
        r,
        &BoxPaint {
          color: bg,
          border: Some(Border { color: border_color, width: 1.0 }),
          radius: 6.0,
          elevation: 0.0,
        },
      );
    }

    // 3. Optional prefix / suffix icons: centred on a single line (shrinking to fit compact
    // 22-28 px fields), on the first line of a multi-line field.
    let inset = if plain { 0.0 } else { 12.0 };
    let pad_y = if plain { 0.0 } else { 10.0 };
    let multiline = self.field.is_multiline();
    let icon_size = (r.height - 6.0).clamp(12.0, 20.0);
    let icon_y = if multiline { r.y + pad_y } else { r.center().y - icon_size / 2.0 };
    let icon_inset = if plain { 0.0 } else { 10.0 };
    let mut text_left = r.x + inset;
    if let Some(icon) = self.field.prefix_icon {
      let at = Rect::new(r.x + icon_inset, icon_y, icon_size, icon_size);
      draw_icon(&mut cx.renderer, at, icon, s.on_surface_variant);
      text_left = at.right() + 8.0;
    }
    let mut text_right = r.right() - inset;
    if let Some(icon) = self.field.suffix_icon {
      let at = Rect::new(r.right() - icon_inset - icon_size, icon_y, icon_size, icon_size);
      draw_icon(&mut cx.renderer, at, icon, s.on_surface_variant);
      text_right = at.x - 8.0;
    }
    let available_w = (text_right - text_left).max(4.0);

    // 4. Compute displayed text (with IME preedit or bullet masking) and selection/caret layout.
    let body = self.field.body_paint(&t);
    let line_h = if plain {
      cx.renderer.measure_text("", &body).height.max(body.size * 1.2)
    } else {
      cx.renderer.measure_text("", &body).height.max(16.0)
    };
    let text_top = if multiline { r.y + pad_y } else { r.center().y - line_h / 2.0 };
    let clip_inset = if plain { 0.0 } else { 2.0 };
    let clip_rect = Rect::new(
      text_left - 2.0,
      r.y + clip_inset,
      available_w + 4.0,
      (r.height - 2.0 * clip_inset).max(0.0),
    );

    let (selection, preedit) = {
      let mut ed = self.shared.edit.borrow_mut();
      ed.sync_to_text(&text);
      if !focused {
        ed.dragging = false;
        ed.preedit = None;
      }
      (ed.selection, ed.preedit.clone())
    };

    // Build displayed buffer (incorporating active IME preedit at the caret).
    let (display_raw, preedit_range) = if let Some((ref pre, _)) = preedit {
      let mut buf = String::with_capacity(text.len() + pre.len());
      let ins = selection.start();
      buf.push_str(&text[..ins]);
      buf.push_str(pre);
      let pre_end = buf.len();
      buf.push_str(&text[selection.end()..]);
      (buf, Some((ins, pre_end)))
    } else {
      (text.clone(), None)
    };
    let display = if self.field.obscure_text {
      "•".repeat(display_raw.chars().count())
    } else {
      display_raw.clone()
    };

    let map_byte_to_display = |raw_byte: usize| -> usize {
      if !self.field.obscure_text {
        return raw_byte.min(display.len());
      }
      let chars = text[..raw_byte.min(text.len())].chars().count();
      display.char_indices().nth(chars).map_or(display.len(), |(b, _)| b)
    };
    let disp_sel_start = map_byte_to_display(selection.start());
    let disp_sel_end = map_byte_to_display(selection.end());
    let disp_caret = match preedit_range {
      Some((_, end)) => map_byte_to_display(end),
      None => map_byte_to_display(selection.extent),
    };

    let visual_lines: Vec<VisualLine> = if multiline {
      layout_visual_lines(&display, available_w, &|str_s| {
        cx.renderer.measure_text(str_s, &body).width
      })
    } else {
      vec![VisualLine { byte_start: 0, byte_end: display.len() }]
    };

    // Locate caret (line index, x offset within line) and update horizontal/vertical scroll.
    let mut caret_line = visual_lines.len().saturating_sub(1);
    let mut caret_x_in_line = 0.0f32;
    for (idx, vl) in visual_lines.iter().enumerate() {
      if disp_caret >= vl.byte_start && disp_caret <= vl.byte_end {
        caret_line = idx;
        caret_x_in_line =
          cx.renderer.measure_text(&display[vl.byte_start..disp_caret], &body).width;
        break;
      }
    }

    let (scroll_x, scroll_y) = {
      let mut ed = self.shared.edit.borrow_mut();
      if multiline {
        ed.scroll_x = 0.0;
        let visible_h = (r.height - 2.0 * pad_y).max(line_h);
        let caret_top = caret_line as f32 * line_h;
        if caret_top < ed.scroll_y {
          ed.scroll_y = caret_top;
        } else if caret_top + line_h > ed.scroll_y + visible_h {
          ed.scroll_y = (caret_top + line_h - visible_h).max(0.0);
        }
      } else {
        ed.scroll_y = 0.0;
        let total_w = cx.renderer.measure_text(&display, &body).width;
        if total_w <= available_w {
          ed.scroll_x = 0.0;
        } else {
          if caret_x_in_line < ed.scroll_x {
            ed.scroll_x = caret_x_in_line;
          } else if caret_x_in_line > ed.scroll_x + available_w - 2.0 {
            ed.scroll_x = caret_x_in_line - available_w + 2.0;
          }
          ed.scroll_x = ed.scroll_x.clamp(0.0, (total_w - available_w + 2.0).max(0.0));
        }
      }
      (ed.scroll_x, ed.scroll_y)
    };

    // Update pointer hit-test cache.
    {
      let mut hc = self.shared.hit_cache.borrow_mut();
      hc.text_origin = Offset::new(text_left, text_top);
      hc.line_height = line_h;
      hc.obscure = self.field.obscure_text;
      hc.scroll_x = scroll_x;
      hc.scroll_y = scroll_y;
      hc.lines.clear();
      hc.char_widths.clear();
      for vl in &visual_lines {
        let slice = &display[vl.byte_start..vl.byte_end];
        let mut widths = Vec::new();
        for (rel, ch) in slice.char_indices() {
          let end_rel = rel + ch.len_utf8();
          let w = cx.renderer.measure_text(&slice[..end_rel], &body).width;
          widths.push((vl.byte_start + end_rel, w));
        }
        hc.lines.push((vl.byte_start, vl.byte_end, slice.to_string()));
        hc.char_widths.push((vl.byte_start, widths));
      }
    }

    // Register pointer hit-testing for click caret positioning, double/triple click, and drag select.
    if !self.field.disabled {
      let region_id = {
        let mut slot = self.shared.region_id.borrow_mut();
        *slot.get_or_insert_with(crate::pointer::alloc_region_id)
      };
      let shared_ptr = self.shared.clone();
      let ctrl_ptr = self.field.controller.clone();
      cx.register_pointer(
        region_id,
        Rc::new(move |ev: &PointerEvent, _rect: Rect| {
          if let Some(pos) = ev.is_primary_down() {
            let text = ctrl_ptr.peek();
            let byte_idx = shared_ptr.hit_cache.borrow().byte_index_at(pos, &text);
            let mut ed = shared_ptr.edit.borrow_mut();
            ed.initialized = true;
            match ed.register_click(pos) {
              2 => {
                ed.select_word_at(&text, byte_idx);
                ed.dragging = false;
              }
              3 => {
                ed.select_all(&text);
                ed.dragging = false;
              }
              _ => {
                ed.selection = TextSelection::collapsed(byte_idx);
                ed.dragging = true;
              }
            }
            drop(ed);
            shared_ptr.bump();
            return true;
          }
          if let Some(pos) = ev.is_move() {
            let is_dragging = shared_ptr.edit.borrow().dragging;
            if is_dragging {
              let text = ctrl_ptr.peek();
              let byte_idx = shared_ptr.hit_cache.borrow().byte_index_at(pos, &text);
              let mut ed = shared_ptr.edit.borrow_mut();
              if ed.selection.extent != byte_idx {
                ed.selection.extent = byte_idx;
                drop(ed);
                shared_ptr.bump();
              }
              return true;
            }
          }
          if ev.is_primary_up().is_some() || matches!(ev, PointerEvent::TouchCancel { .. }) {
            let was = std::mem::replace(&mut shared_ptr.edit.borrow_mut().dragging, false);
            return was;
          }
          false
        }),
      );
    }

    // Paint text, selection highlight, IME preedit underline, and caret inside clip rect.
    cx.renderer.push_clip(clip_rect);
    if display.is_empty() {
      if let Some(hint) = &self.field.hint {
        let hint_color = if self.field.disabled {
          s.on_surface_variant.with_opacity(0.5)
        } else {
          s.on_surface_variant
        };
        cx.renderer.draw_text(
          Offset::new(text_left, text_top),
          hint,
          &TextPaint { color: hint_color, ..body.clone() },
        );
      }
    } else {
      let text_color = if self.field.disabled { disabled_fg(&t) } else { s.on_surface };
      let text_paint = TextPaint { color: text_color, ..body.clone() };
      let has_sel = focused && !self.field.disabled && disp_sel_start < disp_sel_end;

      for (idx, vl) in visual_lines.iter().enumerate() {
        let y = text_top + idx as f32 * line_h - scroll_y;
        if y + line_h < clip_rect.y || y > clip_rect.bottom() {
          continue;
        }
        let line_str = &display[vl.byte_start..vl.byte_end];

        // Selection highlight on this line.
        if has_sel && disp_sel_end > vl.byte_start && disp_sel_start < vl.byte_end {
          let s_start = disp_sel_start.max(vl.byte_start);
          let s_end = disp_sel_end.min(vl.byte_end);
          let x0 = text_left - scroll_x
            + cx.renderer.measure_text(&display[vl.byte_start..s_start], &body).width;
          let x1 = text_left - scroll_x
            + cx.renderer.measure_text(&display[vl.byte_start..s_end], &body).width;
          cx.renderer.fill_rect(
            Rect::new(x0, y - 1.0, (x1 - x0).max(4.0), line_h + 2.0),
            s.primary.with_opacity(0.22),
            2.0,
          );
        }

        // IME preedit underline on this line.
        if let Some((p_start, p_end)) = preedit_range
          && p_end > vl.byte_start
          && p_start < vl.byte_end
        {
          let u_start = p_start.max(vl.byte_start);
          let u_end = p_end.min(vl.byte_end);
          let x0 = text_left - scroll_x
            + cx.renderer.measure_text(&display[vl.byte_start..u_start], &body).width;
          let x1 = text_left - scroll_x
            + cx.renderer.measure_text(&display[vl.byte_start..u_end], &body).width;
          cx.renderer.draw_line(
            Offset::new(x0, y + line_h - 1.0),
            Offset::new(x1, y + line_h - 1.0),
            s.primary,
            1.5,
          );
        }

        cx.renderer.draw_text(Offset::new(text_left - scroll_x, y), line_str, &text_paint);
      }
    }

    let caret_pos = Offset::new(
      text_left - scroll_x + caret_x_in_line,
      text_top + caret_line as f32 * line_h - scroll_y,
    );
    if focused && !self.field.disabled {
      if (selection.is_collapsed() || preedit_range.is_some()) && !self.field.read_only {
        draw_caret(&mut cx.renderer, caret_pos, line_h, s.on_surface);
      }
      // Register active IME handler & cursor rect for host candidate window & mobile soft keyboard.
      let ime_handler = self.handler.clone();
      cx.register_ime(
        ImeRequest {
          cursor_rect: Rect::new(caret_pos.x, caret_pos.y, 2.0, line_h),
          input_type: self.field.effective_input_type(),
          enabled: true,
        },
        Rc::new(move |ev| ime_handler.handle_ime(ev)),
      );
    }
    cx.renderer.pop_clip();

    // 5. Optional error or helper text below input box.
    if let Some(err) = active_error {
      let err_paint = TextPaint { color: s.error, size: 12.5, ..Default::default() };
      cx.renderer.draw_text(Offset::new(outer.x, r.bottom() + 6.0), err, &err_paint);
    } else if let Some(helper) = &self.field.helper_text {
      let helper_color = if self.field.disabled {
        s.on_surface_variant.with_opacity(0.55)
      } else {
        s.on_surface_variant
      };
      let helper_paint = TextPaint { color: helper_color, size: 12.5, ..Default::default() };
      cx.renderer.draw_text(Offset::new(outer.x, r.bottom() + 6.0), helper, &helper_paint);
    }

    let mut a11y_actions = vec![crate::accessibility::AccessibilityActionKind::Focus];
    let a11y_handler: Option<crate::accessibility::SemanticsActionHandler> = if !self.field.disabled
    {
      a11y_actions.push(crate::accessibility::AccessibilityActionKind::SetText);
      let field_clone = self.field.clone();
      let shared_clone = self.shared.clone();
      Some(Rc::new(move |act| match act {
        crate::accessibility::AccessibilityAction::SetText(s) => {
          field_clone.set_text(s.clone());
          shared_clone.edit.borrow_mut().selection = TextSelection::collapsed(s.len());
          shared_clone.bump();
          true
        }
        _ => false,
      }))
    } else {
      None
    };
    cx.register_semantics(
      crate::accessibility::SemanticsData {
        role: crate::accessibility::AccessibilityRole::TextField,
        label: self.field.label.clone(),
        value: Some(if self.field.obscure_text {
          "•".repeat(text.chars().count())
        } else {
          text
        }),
        hint: self.field.hint.clone(),
        disabled: self.field.disabled,
        focused,
        actions: a11y_actions,
        ..Default::default()
      },
      a11y_handler,
    );
  }
}

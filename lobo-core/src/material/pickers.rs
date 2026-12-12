//! Date and time pickers: `Date`, `CalendarDatePicker`, `TimeOfDay`, `TimePicker`.

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{ValueChanged, control, disabled_fg};
use crate::render::{
  Border, BoxPaint, Color, Offset, Rect, Renderer, Size, TextPaint, draw_box, draw_focus, draw_icon,
};
use crate::{Element, EventKey, Icons, KeyHandler, Widget, keys};

// ---------------------------------------------------------------------------
// Date picker
// ---------------------------------------------------------------------------

/// A calendar date (proleptic Gregorian).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
  pub year: i32,
  /// 1..=12
  pub month: u32,
  /// 1..=31
  pub day: u32,
}

impl Date {
  pub const fn new(year: i32, month: u32, day: u32) -> Self {
    Date { year, month, day }
  }

  pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
      1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
      4 | 6 | 9 | 11 => 30,
      _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
      _ => 28,
    }
  }

  /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
  pub fn to_days(&self) -> i64 {
    let y = self.year as i64 - i64::from(self.month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = self.month as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + self.day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
  }

  pub fn from_days(days: i64) -> Self {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    Date { year, month, day }
  }

  /// 0 = Sunday .. 6 = Saturday.
  pub fn weekday(&self) -> u32 {
    (self.to_days() + 4).rem_euclid(7) as u32
  }

  pub fn add_days(&self, days: i64) -> Self {
    Date::from_days(self.to_days() + days)
  }

  /// Same day in another month, clamped to that month's length.
  pub fn add_months(&self, months: i32) -> Self {
    let index = self.year * 12 + self.month as i32 - 1 + months;
    let (year, month) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
    Date { year, month, day: self.day.min(Date::days_in_month(year, month)) }
  }
}

const MONTHS: [&str; 12] = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];

/// A month calendar for picking a date (Flutter's `CalendarDatePicker`). When focused:
/// arrows move by a day / week, `<` and `>` by a month.
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct CalendarDatePicker {
  pub selected: Date,
  #[widget(optional)]
  pub on_date_changed: Option<ValueChanged<Date>>,
  #[widget(optional)]
  pub first_date: Option<Date>,
  #[widget(optional)]
  pub last_date: Option<Date>,
}

const DAY: f32 = 40.0;
const HEADER: f32 = 48.0;
const WEEKDAYS: f32 = 32.0;

impl CalendarDatePicker {
  fn day_rect(&self, r: Rect, day: u32) -> Rect {
    let first = Date::new(self.selected.year, self.selected.month, 1).weekday();
    let cell = first + day - 1;
    Rect::new(
      r.x + 12.0 + (cell % 7) as f32 * DAY,
      r.y + HEADER + WEEKDAYS + (cell / 7) as f32 * DAY,
      DAY,
      DAY,
    )
  }

  fn clamp(&self, d: Date) -> Date {
    let d = self.first_date.map_or(d, |f| d.max(f));
    self.last_date.map_or(d, |l| d.min(l))
  }
}

impl KeyHandler for CalendarDatePicker {
  fn on_key(&self, event: &EventKey) -> bool {
    let Some(cb) = &self.on_date_changed else { return false };
    let next = match event.key {
      keys::LEFT => self.selected.add_days(-1),
      keys::RIGHT => self.selected.add_days(1),
      keys::UP => self.selected.add_days(-7),
      keys::DOWN => self.selected.add_days(7),
      '<' | ',' => self.selected.add_months(-1),
      '>' | '.' => self.selected.add_months(1),
      _ => return false,
    };
    let next = self.clamp(next);
    if next != self.selected {
      cb.call(next);
    }
    true
  }
}

/// The drawn `CalendarDatePicker`; `CalendarDatePicker` wraps it to make it focusable.
struct CalendarDatePickerBody(CalendarDatePicker);

impl std::ops::Deref for CalendarDatePickerBody {
  type Target = CalendarDatePicker;
  fn deref(&self) -> &CalendarDatePicker {
    &self.0
  }
}

impl Element for CalendarDatePicker {
  fn build(&self, _: &crate::Context) -> Option<Widget> {
    let enabled = self.on_date_changed.is_some();
    Some(control(self, CalendarDatePickerBody(self.clone()), enabled))
  }
}

impl Element for CalendarDatePickerBody {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(7.0 * DAY + 24.0, HEADER + WEEKDAYS + 6.0 * DAY))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let r = cx.rect();
    let enabled = self.on_date_changed.is_some();

    let title = format!("{} {}", MONTHS[(self.selected.month - 1) as usize], self.selected.year);
    let header = t.text_theme.title_small.clone().with_color(s.on_surface_variant).resolve(&t);
    let hs = cx.renderer.measure_text(&title, &header);
    cx.renderer.draw_text(
      Offset::new(r.x + 24.0, r.y + (HEADER - hs.height) / 2.0),
      &title,
      &header,
    );
    let arrows = Rect::new(r.right() - 88.0, r.y + 4.0, 40.0, 40.0);
    draw_icon(&mut cx.renderer, arrows, Icons::CHEVRON_LEFT, s.on_surface_variant);
    draw_icon(
      &mut cx.renderer,
      arrows.translate(Offset::new(40.0, 0.0)),
      Icons::CHEVRON_RIGHT,
      s.on_surface_variant,
    );

    let small = t.text_theme.body_small.clone().with_color(s.on_surface).resolve(&t);
    for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
      let cell = Rect::new(r.x + 12.0 + i as f32 * DAY, r.y + HEADER, DAY, WEEKDAYS);
      let ds = cx.renderer.measure_text(d, &small);
      cx.renderer.draw_text(cell.center_rect(ds).origin(), d, &small);
    }

    let body = t.text_theme.body_large.clone().resolve(&t);
    for day in 1..=Date::days_in_month(self.selected.year, self.selected.month) {
      let cell = self.day_rect(r, day);
      let date = Date::new(self.selected.year, self.selected.month, day);
      let in_range = self.clamp(date) == date;
      let selected = day == self.selected.day;
      let color = if selected {
        if enabled { s.on_primary } else { s.surface }
      } else if in_range && enabled {
        s.on_surface
      } else {
        disabled_fg(&t)
      };
      if selected {
        cx.renderer.fill_rect(cell, if enabled { s.primary } else { disabled_fg(&t) }, DAY / 2.0);
      }
      let text = day.to_string();
      let paint = TextPaint { color, ..body.clone() };
      let ts = cx.renderer.measure_text(&text, &paint);
      cx.renderer.draw_text(cell.center_rect(ts).origin(), &text, &paint);
    }
    if cx.is_focused() {
      // Ring around the selected day rather than the whole calendar.
      let color = cx.theme().color_scheme.secondary;
      let cell = self.day_rect(cx.rect(), self.selected.day);
      draw_focus(&mut cx.renderer, cell, color, DAY / 2.0);
    }
  }
}

// ---------------------------------------------------------------------------
// Time picker
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeOfDay {
  /// 0..=23
  pub hour: u32,
  /// 0..=59
  pub minute: u32,
}

impl TimeOfDay {
  pub const fn new(hour: u32, minute: u32) -> Self {
    TimeOfDay { hour, minute }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimePart {
  Hour,
  Minute,
  Period,
}

#[derive(Clone)]
struct TimeField {
  part: TimePart,
  time: TimeOfDay,
  use_24_hour: bool,
  on_changed: Option<ValueChanged<TimeOfDay>>,
}

impl TimeField {
  fn text(&self) -> String {
    match self.part {
      TimePart::Hour if self.use_24_hour => format!("{:02}", self.time.hour),
      TimePart::Hour => format!("{:02}", (self.time.hour + 11) % 12 + 1),
      TimePart::Minute => format!("{:02}", self.time.minute),
      TimePart::Period => if self.time.hour < 12 { "AM" } else { "PM" }.to_string(),
    }
  }
}

impl KeyHandler for TimeField {
  fn on_key(&self, event: &EventKey) -> bool {
    let Some(cb) = &self.on_changed else { return false };
    let up = match event.key {
      keys::UP | '+' | '=' => true,
      keys::DOWN | '-' => false,
      k if keys::is_activate(k) && self.part == TimePart::Period => true,
      _ => return false,
    };
    let TimeOfDay { hour, minute } = self.time;
    let next = match self.part {
      TimePart::Hour => TimeOfDay::new((hour + if up { 1 } else { 23 }) % 24, minute),
      TimePart::Minute => TimeOfDay::new(hour, (minute + if up { 1 } else { 59 }) % 60),
      TimePart::Period => TimeOfDay::new((hour + 12) % 24, minute),
    };
    cb.call(next);
    true
  }
}

impl Element for TimeField {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let w = if self.part == TimePart::Period { 52.0 } else { 96.0 };
    constraints.constrain(Size::new(w, 72.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let r = cx.rect();
    let focused = cx.is_focused();
    let (bg, fg) = if focused {
      (s.primary_container, s.on_primary_container)
    } else {
      (s.surface_container_highest, s.on_surface)
    };
    let border = (self.part == TimePart::Period).then_some(Border { color: s.outline, width: 1.0 });
    draw_box(
      &mut cx.renderer,
      r,
      &BoxPaint {
        color: if self.part == TimePart::Period && !focused { Color::TRANSPARENT } else { bg },
        border,
        radius: 8.0,
        elevation: 0.0,
      },
    );
    let style = if self.part == TimePart::Period {
      &t.text_theme.title_medium
    } else {
      &t.text_theme.display_medium
    };
    let paint = style.clone().with_color(fg).resolve(&t);
    let text = self.text();
    let ts = cx.renderer.measure_text(&text, &paint);
    cx.renderer.draw_text(r.center_rect(ts).origin(), &text, &paint);
  }
}

/// Time entry (Material 3 time input: hour and minute fields plus AM/PM).
/// When a field is focused, Up/Down or `+`/`-` change it; Enter toggles AM/PM.
#[derive(Widget)]
#[non_exhaustive]
pub struct TimePicker {
  pub time: TimeOfDay,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<TimeOfDay>>,
  #[widget(optional)]
  pub use_24_hour: bool,
}

impl Element for TimePicker {
  fn children(&self) -> Vec<Widget> {
    let field = |part| {
      let field = TimeField {
        part,
        time: self.time,
        use_24_hour: self.use_24_hour,
        on_changed: self.on_changed.clone(),
      };
      let enabled = field.on_changed.is_some();
      control(&field.clone(), field, enabled)
    };
    let mut out = vec![field(TimePart::Hour), field(TimePart::Minute)];
    if !self.use_24_hour {
      out.push(field(TimePart::Period));
    }
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let mut x = 0.0;
    for i in 0..cx.child_count() {
      let s = cx.layout_child(i, Constraints::loose(Size::new(96.0, 72.0)));
      cx.place_child(i, Offset::new(x, 0.0));
      // 24 px between hour and minute holds the colon.
      x += s.width + if i == 0 { 24.0 } else { 12.0 };
    }
    constraints.constrain(Size::new(x - 12.0, 72.0))
  }

  fn paint(&self, cx: &mut PaintCx) {
    cx.paint_children();
    let t = cx.theme().clone();
    let paint =
      t.text_theme.display_medium.clone().with_color(t.color_scheme.on_surface).resolve(&t);
    let hour = cx.child_rect(0);
    let colon = Rect::new(hour.right(), hour.y, 24.0, hour.height);
    let s = cx.renderer.measure_text(":", &paint);
    cx.renderer.draw_text(colon.center_rect(s).origin(), ":", &paint);
  }
}

// ---------------------------------------------------------------------------
// DateRangePicker & Dialog Pickers (Tier 3)
// ---------------------------------------------------------------------------

/// Inclusive calendar date range selected by [`DateRangePicker`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DateRange {
  pub start: Date,
  pub end: Date,
}

impl DateRange {
  pub fn new(start: Date, end: Date) -> Self {
    if start <= end { DateRange { start, end } } else { DateRange { start: end, end: start } }
  }

  pub fn contains(&self, date: Date) -> bool {
    date >= self.start && date <= self.end
  }
}

#[derive(Default)]
struct DateRangeState {
  region_id: Option<u64>,
  picking_end: bool,
}

/// Month calendar for selecting an inclusive [`DateRange`].
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct DateRangePicker {
  pub range: DateRange,
  #[widget(optional)]
  pub on_range_changed: Option<ValueChanged<DateRange>>,
}

impl Element for DateRangePicker {
  fn layout(&self, _cx: &mut LayoutCx, constraints: Constraints) -> Size {
    constraints.constrain(Size::new(7.0 * DAY + 24.0, HEADER + WEEKDAYS + 6.0 * DAY))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let r = cx.rect();
    let year = self.range.start.year;
    let month = self.range.start.month;

    let title = format!("{} {}", MONTHS[(month - 1) as usize], year);
    let header = t.text_theme.title_small.clone().with_color(s.on_surface_variant).resolve(&t);
    let hs = cx.renderer.measure_text(&title, &header);
    cx.renderer.draw_text(
      Offset::new(r.x + 24.0, r.y + (HEADER - hs.height) / 2.0),
      &title,
      &header,
    );

    let small = t.text_theme.body_small.clone().with_color(s.on_surface).resolve(&t);
    for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
      let cell = Rect::new(r.x + 12.0 + i as f32 * DAY, r.y + HEADER, DAY, WEEKDAYS);
      let ds = cx.renderer.measure_text(d, &small);
      cx.renderer.draw_text(cell.center_rect(ds).origin(), d, &small);
    }

    let first_wd = Date::new(year, month, 1).weekday();
    let days = Date::days_in_month(year, month);
    let body = t.text_theme.body_large.clone().resolve(&t);
    for day in 1..=days {
      let cell_idx = first_wd + day - 1;
      let cell = Rect::new(
        r.x + 12.0 + (cell_idx % 7) as f32 * DAY,
        r.y + HEADER + WEEKDAYS + (cell_idx / 7) as f32 * DAY,
        DAY,
        DAY,
      );
      let date = Date::new(year, month, day);
      let is_edge = date == self.range.start || date == self.range.end;
      let in_span = self.range.contains(date);
      if in_span && !is_edge {
        cx.renderer.fill_rect(cell, s.secondary_container, 0.0);
      }
      if is_edge {
        cx.renderer.fill_rect(cell, s.primary, DAY / 2.0);
      }
      let color = if is_edge {
        s.on_primary
      } else if in_span {
        s.on_secondary_container
      } else {
        s.on_surface
      };
      let label = day.to_string();
      let paint = TextPaint { color, ..body.clone() };
      let ts = cx.renderer.measure_text(&label, &paint);
      cx.renderer.draw_text(cell.center_rect(ts).origin(), &label, &paint);
    }

    if let Some(cb) = self.on_range_changed.clone() {
      let state = cx.state::<DateRangeState>();
      let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
      let range = self.range;
      let st_cb = state.clone();
      cx.register_pointer(
        id,
        std::rc::Rc::new(move |ev: &crate::PointerEvent, rect: Rect| {
          let Some(pos) = ev.is_primary_down() else { return false };
          let grid_x = pos.x - (rect.x + 12.0);
          let grid_y = pos.y - (rect.y + HEADER + WEEKDAYS);
          if grid_x < 0.0 || grid_y < 0.0 {
            return false;
          }
          let col = (grid_x / DAY).floor() as u32;
          let row = (grid_y / DAY).floor() as u32;
          if col >= 7 || row >= 6 {
            return false;
          }
          let cell_idx = row * 7 + col;
          if cell_idx < first_wd {
            return false;
          }
          let day = cell_idx - first_wd + 1;
          if day > days {
            return false;
          }
          let clicked = Date::new(year, month, day);
          let mut st = st_cb.borrow_mut();
          let next = if st.picking_end {
            st.picking_end = false;
            DateRange::new(range.start, clicked)
          } else {
            st.picking_end = true;
            DateRange::new(clicked, clicked)
          };
          drop(st);
          cb.call(next);
          true
        }),
      );
    }
  }
}

/// Opens a modal date picker dialog in the nearest [`crate::Overlay`] (Flutter's `showDatePicker`).
pub fn show_date_picker(
  context: &crate::Context,
  initial: Date,
  on_selected: impl Fn(Date) + 'static,
) -> Option<crate::OverlayHandle> {
  let picked = crate::Signal::new(initial);
  let on_selected = std::rc::Rc::new(on_selected);
  crate::show_dialog(context, true, move |close| {
    let p_cal = picked.clone();
    let p_ok = picked.clone();
    let on_sel = on_selected.clone();
    let close_cancel = close.clone();
    let close_ok = close;
    crate::ui!(crate::AlertDialog {
      title: crate::Text { text: "Select date" },
      content: crate::SignalBuilder {
        builder: move |_| {
          let p_change = p_cal.clone();
          Some(crate::ui!(CalendarDatePicker {
            selected: p_cal.get(),
            on_date_changed: move |d: Date| p_change.set(d),
          }))
        },
      },
      actions: [
        crate::TextButton {
          on_pressed: move || close_cancel.call(),
          child: crate::Text { text: "Cancel" },
        },
        crate::FilledButton {
          on_pressed: move || {
            on_sel(p_ok.peek());
            close_ok.call();
          },
          child: crate::Text { text: "OK" },
        },
      ],
    })
  })
}

/// Opens a modal time picker dialog in the nearest [`crate::Overlay`] (Flutter's `showTimePicker`).
pub fn show_time_picker(
  context: &crate::Context,
  initial: TimeOfDay,
  on_selected: impl Fn(TimeOfDay) + 'static,
) -> Option<crate::OverlayHandle> {
  let picked = crate::Signal::new(initial);
  let on_selected = std::rc::Rc::new(on_selected);
  crate::show_dialog(context, true, move |close| {
    let p_time = picked.clone();
    let p_ok = picked.clone();
    let on_sel = on_selected.clone();
    let close_cancel = close.clone();
    let close_ok = close;
    crate::ui!(crate::AlertDialog {
      title: crate::Text { text: "Select time" },
      content: crate::SignalBuilder {
        builder: move |_| {
          let p_change = p_time.clone();
          Some(crate::ui!(TimePicker {
            time: p_time.get(),
            on_changed: move |t: TimeOfDay| p_change.set(t),
          }))
        },
      },
      actions: [
        crate::TextButton {
          on_pressed: move || close_cancel.call(),
          child: crate::Text { text: "Cancel" },
        },
        crate::FilledButton {
          on_pressed: move || {
            on_sel(p_ok.peek());
            close_ok.call();
          },
          child: crate::Text { text: "OK" },
        },
      ],
    })
  })
}

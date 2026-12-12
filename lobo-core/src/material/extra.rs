//! Additional Material 3 Tier 2 & Tier 3 widgets:
//! [`CircleAvatar`] (`Avatar`), [`ExpansionTile`], [`ExpansionPanelList`], [`SearchBar`],
//! [`SearchAnchor`], [`DataTable`], [`Stepper`], [`RefreshIndicator`], [`MaterialBanner`]
//! (`Banner`), [`Carousel`], and [`SliverAppBar`].

use std::rc::Rc;

use crate::layout::{Constraints, LayoutCx, PaintCx};
use crate::material::common::{Callback, ValueChanged, pressable, styled};
use crate::render::{
  Border, BoxPaint, Color, ImageData, ImageFit, Offset, Rect, Renderer, Size, TextPaint, draw_box,
  draw_icon,
};
use crate::scroll::ScrollController;
use crate::{
  Axis, Center, CircularProgressIndicator, Column, Container, Context, CrossAxisAlignment, Element,
  FilledButton, Icon, Icons, ListTile, MainAxisAlignment, MainAxisSize, Padding, PointerEvent, Row,
  Signal, SingleChildScrollView, SizedBox, Text, TextButton, TextField, TextFieldVariant, Widget,
  ui,
};

// ---------------------------------------------------------------------------
// CircleAvatar / Avatar (Tier 2)
// ---------------------------------------------------------------------------

/// Circular user avatar showing an image or centered initials/icon (Flutter's `CircleAvatar`).
#[derive(Widget)]
#[non_exhaustive]
pub struct CircleAvatar {
  /// Radius in logical px (default `20.0`, giving a 40x40 circle).
  #[widget(optional)]
  pub radius: f32,
  #[widget(optional)]
  pub background_color: Option<Color>,
  #[widget(optional)]
  pub foreground_color: Option<Color>,
  #[widget(optional)]
  pub image: Option<ImageData>,
  #[widget(optional)]
  pub child: Option<Widget>,
}

/// Alias for [`CircleAvatar`].
pub type Avatar = CircleAvatar;

impl Element for CircleAvatar {
  fn children(&self) -> Vec<Widget> {
    let fg = self.foreground_color;
    self
      .child
      .iter()
      .map(|c| {
        styled(c.clone(), move |t| {
          t.text_theme
            .title_medium
            .clone()
            .with_color(fg.unwrap_or(t.color_scheme.on_primary_container))
        })
      })
      .collect()
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let r = if self.radius > 0.0 { self.radius } else { 20.0 };
    let d = r * 2.0;
    let size = constraints.constrain(Size::new(d, d));
    if cx.child_count() > 0 {
      let s = cx.layout_child(0, Constraints::loose(size));
      cx.place_child(0, Offset::new((size.width - s.width) * 0.5, (size.height - s.height) * 0.5));
    }
    size
  }

  fn paint(&self, cx: &mut PaintCx) {
    let rect = cx.rect();
    let rad = rect.width.min(rect.height) * 0.5;
    let bg = self.background_color.unwrap_or(cx.theme().color_scheme.primary_container);
    cx.renderer.fill_circle(rect.center(), rad, bg);
    if let Some(img) = &self.image {
      cx.renderer.push_clip_rrect(rect, rad);
      cx.renderer.draw_image(img, rect, ImageFit::Cover);
      cx.renderer.pop_clip();
    }
    cx.paint_children();
  }
}

// ---------------------------------------------------------------------------
// ExpansionTile & ExpansionPanelList (Tier 2)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ExpandMountState {
  expanded: Option<Signal<bool>>,
}

/// Expandable list tile / accordion row (Flutter's `ExpansionTile`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct ExpansionTile {
  pub title: Widget,
  #[widget(optional)]
  pub subtitle: Option<Widget>,
  #[widget(optional)]
  pub leading: Option<Widget>,
  #[widget(optional)]
  pub initially_expanded: bool,
  #[widget(optional)]
  pub on_expansion_changed: Option<ValueChanged<bool>>,
  pub children: Vec<Widget>,
}

impl Element for ExpansionTile {
  fn scope(&self, cx: &crate::NodeCx) -> Option<Context> {
    let st = cx.state::<ExpandMountState>();
    let sig =
      st.borrow_mut().expanded.get_or_insert_with(|| Signal::new(self.initially_expanded)).clone();
    let mut map = anymap3::AnyMap::new();
    map.insert(Rc::new(sig));
    Some(cx.context().with_scope(map))
  }

  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(Widget::from(ExpansionTileBody { tile: self.clone() }))
  }
}

struct ExpansionTileBody {
  tile: ExpansionTile,
}

impl Element for ExpansionTileBody {
  fn build(&self, context: &Context) -> Option<Widget> {
    let sig = (*context.read::<Signal<bool>>()).clone();
    let expanded = sig.get();
    let on_change = self.tile.on_expansion_changed.clone();
    let toggle_sig = sig.clone();
    let header = ui!(ListTile {
      leading: self.tile.leading.clone(),
      title: self.tile.title.clone(),
      subtitle: self.tile.subtitle.clone(),
      trailing: Icon { icon: if expanded { Icons::EXPAND_LESS } else { Icons::EXPAND_MORE } },
      on_tap: move || {
        let next = !toggle_sig.peek();
        toggle_sig.set(next);
        if let Some(cb) = &on_change {
          cb.call(next);
        }
      },
    });
    let mut rows = vec![header];
    if expanded {
      rows.push(ui!(Container {
        padding: Padding { left: 16.0, right: 16.0, top: 4.0, bottom: 12.0 },
        child: Column {
          spacing: 6.0,
          main_axis_size: MainAxisSize::Min,
          children: self.tile.children.clone(),
        },
      }));
    }
    Some(ui!(Column { main_axis_size: MainAxisSize::Min, children: rows }))
  }
}

/// One panel in an [`ExpansionPanelList`].
#[derive(Widget, Clone)]
pub struct ExpansionPanel {
  pub header: Widget,
  pub body: Widget,
  #[widget(optional)]
  pub is_expanded: bool,
}

/// Accordion list of controlled [`ExpansionPanel`]s (Flutter's `ExpansionPanelList`).
#[derive(Widget)]
#[non_exhaustive]
pub struct ExpansionPanelList {
  pub panels: Vec<ExpansionPanel>,
  /// Called with `(panel_index, !was_expanded)`.
  #[widget(optional)]
  pub expansion_callback: Option<ValueChanged<(usize, bool)>>,
}

impl Element for ExpansionPanelList {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let mut items = Vec::with_capacity(self.panels.len());
    for (idx, panel) in self.panels.iter().enumerate() {
      let cb = self.expansion_callback.clone();
      let is_exp = panel.is_expanded;
      let header = ui!(ListTile {
        title: panel.header.clone(),
        trailing: Icon { icon: if is_exp { Icons::EXPAND_LESS } else { Icons::EXPAND_MORE } },
        on_tap: move || {
          if let Some(f) = &cb {
            f.call((idx, !is_exp));
          }
        },
      });
      let mut col = vec![header];
      if is_exp {
        col.push(ui!(Container {
          padding: Padding { left: 16.0, right: 16.0, top: 4.0, bottom: 12.0 },
          child: panel.body.clone(),
        }));
      }
      items.push(ui!(crate::Card {
        variant: crate::CardVariant::Outlined,
        child: Column { main_axis_size: MainAxisSize::Min, children: col },
      }));
    }
    Some(ui!(Column { spacing: 4.0, main_axis_size: MainAxisSize::Min, children: items }))
  }
}

// ---------------------------------------------------------------------------
// SearchBar & SearchAnchor (Tier 2)
// ---------------------------------------------------------------------------

/// Pill-shaped Material 3 search input (Flutter's `SearchBar`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct SearchBar {
  pub controller: Signal<String>,
  #[widget(optional)]
  pub hint: Option<String>,
  #[widget(optional)]
  pub on_changed: Option<ValueChanged<String>>,
  #[widget(optional)]
  pub on_submitted: Option<ValueChanged<String>>,
}

impl Element for SearchBar {
  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(ui!(TextField {
      controller: self.controller.clone(),
      hint: self.hint.clone().unwrap_or_else(|| "Search…".to_string()),
      prefix_icon: Icons::SEARCH,
      variant: TextFieldVariant::Filled,
      on_changed: self.on_changed.clone(),
      on_submitted: self.on_submitted.clone(),
    }))
  }
}

/// Search bar paired with a live filtered suggestions dropdown (Flutter's `SearchAnchor`).
#[derive(Widget, Clone)]
#[non_exhaustive]
pub struct SearchAnchor {
  pub controller: Signal<String>,
  #[widget(optional)]
  pub hint: Option<String>,
  pub suggestions: Vec<String>,
  #[widget(optional)]
  pub on_selected: Option<ValueChanged<String>>,
}

impl Element for SearchAnchor {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let query = self.controller.get().to_lowercase();
    let matches: Vec<Widget> = if query.is_empty() {
      Vec::new()
    } else {
      self
        .suggestions
        .iter()
        .filter(|s| s.to_lowercase().contains(&query))
        .take(8)
        .map(|s| {
          let val = s.clone();
          let ctrl = self.controller.clone();
          let cb = self.on_selected.clone();
          ui!(crate::MenuItemButton {
            leading_icon: Icons::SEARCH,
            on_pressed: move || {
              ctrl.set(val.clone());
              if let Some(f) = &cb {
                f.call(val.clone());
              }
            },
            child: Text { text: s.clone() },
          })
        })
        .collect()
    };
    let open = !matches.is_empty();
    let ctrl_dismiss = self.controller.clone();
    Some(ui!(crate::MenuAnchor {
      open: open,
      on_dismiss: move || ctrl_dismiss.set(String::new()),
      child: SearchBar { controller: self.controller.clone(), hint: self.hint.clone() },
      menu_children: matches,
    }))
  }
}

// ---------------------------------------------------------------------------
// DataTable (Tier 2)
// ---------------------------------------------------------------------------

/// Column definition for [`DataTable`].
#[derive(Widget, Clone)]
pub struct DataColumn {
  pub label: String,
  #[widget(optional)]
  pub numeric: bool,
}

/// One cell in a [`DataRow`].
#[derive(Widget, Clone)]
pub struct DataCell {
  pub child: Widget,
}

/// One row in a [`DataTable`].
#[derive(Widget, Clone)]
pub struct DataRow {
  pub cells: Vec<DataCell>,
  #[widget(optional)]
  pub selected: bool,
}

/// Tabular data view with clickable sortable column headers and row striping (Flutter's `DataTable`).
#[derive(Widget)]
#[non_exhaustive]
pub struct DataTable {
  pub columns: Vec<DataColumn>,
  pub rows: Vec<DataRow>,
  #[widget(optional)]
  pub sort_column_index: Option<usize>,
  #[widget(optional)]
  pub sort_ascending: bool,
  /// Called with `(column_index, next_ascending)` when a column header is pressed.
  #[widget(optional)]
  pub on_sort: Option<ValueChanged<(usize, bool)>>,
}

impl Element for DataTable {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let mut header_cells = Vec::with_capacity(self.columns.len());
    for (idx, col) in self.columns.iter().enumerate() {
      let is_sorted = self.sort_column_index == Some(idx);
      let label = if is_sorted {
        format!("{} {}", col.label, if self.sort_ascending { "▲" } else { "▼" })
      } else {
        col.label.clone()
      };
      let on_sort = self.on_sort.clone();
      let asc = if is_sorted { !self.sort_ascending } else { true };
      let style = crate::TextStyle { bold: Some(true), size: 13.0, ..crate::TextStyle::default() };
      let cell = ui!(Container {
        padding: Padding::symmetric(12.0, 10.0),
        child: Text { text: label, style: style },
      });
      let clickable = match on_sort {
        Some(cb) => pressable(cell, Some(Callback::from(move || cb.call((idx, asc))))),
        None => cell,
      };
      header_cells.push(ui!(crate::Expanded { child: clickable }));
    }

    let mut table_rows =
      vec![ui!(Row { main_axis_size: MainAxisSize::Max, children: header_cells })];
    table_rows.push(ui!(crate::Divider { height: 1.0 }));
    for row in &self.rows {
      let cells: Vec<Widget> = row
        .cells
        .iter()
        .map(|c| {
          ui!(crate::Expanded {
            child: Container { padding: Padding::symmetric(12.0, 10.0), child: c.child.clone() },
          })
        })
        .collect();
      table_rows.push(ui!(Row { main_axis_size: MainAxisSize::Max, children: cells }));
      table_rows.push(ui!(crate::Divider { height: 1.0 }));
    }

    Some(ui!(crate::Card {
      variant: crate::CardVariant::Outlined,
      child: Column { main_axis_size: MainAxisSize::Min, children: table_rows },
    }))
  }
}

// ---------------------------------------------------------------------------
// Stepper (Tier 2)
// ---------------------------------------------------------------------------

/// One step inside a [`Stepper`].
#[derive(Widget, Clone)]
pub struct Step {
  pub title: String,
  #[widget(optional)]
  pub subtitle: Option<String>,
  pub content: Widget,
  #[widget(optional)]
  pub completed: bool,
}

/// Multi-step wizard / progress flow (Flutter's `Stepper`).
#[derive(Widget)]
#[non_exhaustive]
pub struct Stepper {
  pub steps: Vec<Step>,
  #[widget(optional)]
  pub current_step: usize,
  #[widget(optional)]
  pub on_step_tapped: Option<ValueChanged<usize>>,
  #[widget(optional)]
  pub on_step_continue: Option<Callback>,
  #[widget(optional)]
  pub on_step_cancel: Option<Callback>,
}

impl Element for Stepper {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let mut rows = Vec::with_capacity(self.steps.len());
    for (idx, step) in self.steps.iter().enumerate() {
      let active = idx == self.current_step;
      let badge_text = if step.completed { "✓".to_string() } else { (idx + 1).to_string() };
      let on_tap = self.on_step_tapped.clone().map(|cb| Callback::from(move || cb.call(idx)));
      let header = ui!(ListTile {
        leading: CircleAvatar { radius: 14.0, child: Text { text: badge_text } },
        title: Text { text: step.title.clone() },
        subtitle: step.subtitle.as_ref().map(|s| ui!(Text { text: s.clone() })),
        on_tap: on_tap,
      });
      rows.push(header);
      if active {
        let mut controls = Vec::new();
        if let Some(cb) = self.on_step_continue.clone() {
          controls.push(ui!(FilledButton {
            on_pressed: move || cb.call(),
            child: Text { text: "Continue" },
          }));
        }
        if let Some(cb) = self.on_step_cancel.clone() {
          controls
            .push(ui!(TextButton { on_pressed: move || cb.call(), child: Text { text: "Back" } }));
        }
        rows.push(ui!(Container {
          padding: Padding { left: 48.0, right: 16.0, top: 4.0, bottom: 12.0 },
          child: Column {
            spacing: 12.0,
            main_axis_size: MainAxisSize::Min,
            children: [
              step.content.clone(),
              Row { spacing: 8.0, main_axis_size: MainAxisSize::Min, children: controls },
            ],
          },
        }));
      }
    }
    Some(ui!(Column { spacing: 4.0, main_axis_size: MainAxisSize::Min, children: rows }))
  }
}

// ---------------------------------------------------------------------------
// RefreshIndicator (Tier 2 pull-to-refresh)
// ---------------------------------------------------------------------------

struct RefreshState {
  region_id: Option<u64>,
  pulling: bool,
  start_y: f32,
  pull_dist: Signal<f32>,
}

impl Default for RefreshState {
  fn default() -> Self {
    RefreshState { region_id: None, pulling: false, start_y: 0.0, pull_dist: Signal::new(0.0) }
  }
}

/// Pull-to-refresh wrapper (Flutter's `RefreshIndicator`). Dragging down past `displacement`
/// (default `64.0` dp) invokes `on_refresh` and displays a [`CircularProgressIndicator`] while
/// `refreshing` is `true`.
#[derive(Widget)]
#[non_exhaustive]
pub struct RefreshIndicator {
  #[widget(optional)]
  pub refreshing: bool,
  /// Pull distance threshold in logical px (default `64.0`).
  #[widget(optional)]
  pub displacement: f32,
  pub on_refresh: Callback,
  pub child: Widget,
}

impl Element for RefreshIndicator {
  fn children(&self) -> Vec<Widget> {
    let mut out = vec![self.child.clone()];
    if self.refreshing {
      out.push(ui!(Center { child: CircularProgressIndicator {} }));
    }
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let s = cx.layout_child(0, constraints);
    if cx.child_count() > 1 {
      let ind = cx.layout_child(1, Constraints::loose(Size::new(s.width, 56.0)));
      cx.place_child(1, Offset::new((s.width - ind.width) * 0.5, 8.0));
    }
    s
  }

  fn paint(&self, cx: &mut PaintCx) {
    let state = cx.state::<RefreshState>();
    let pull = state.borrow().pull_dist.get();
    let id = *state.borrow_mut().region_id.get_or_insert_with(crate::pointer::alloc_region_id);
    let threshold = if self.displacement > 0.0 { self.displacement } else { 64.0 };
    let on_refresh = self.on_refresh.clone();
    let st_cb = state.clone();
    cx.register_pointer(
      id,
      Rc::new(move |ev: &PointerEvent, _r: Rect| match *ev {
        PointerEvent::TouchDown { pos, .. } => {
          let mut st = st_cb.borrow_mut();
          st.pulling = true;
          st.start_y = pos.y;
          false
        }
        PointerEvent::TouchMove { pos, .. } => {
          let st = st_cb.borrow();
          if st.pulling && pos.y > st.start_y + 12.0 {
            let d = (pos.y - st.start_y).min(threshold * 1.5);
            st.pull_dist.set(d);
            return true;
          }
          false
        }
        PointerEvent::TouchUp { .. } | PointerEvent::TouchCancel { .. } => {
          let (was, dist) = {
            let mut st = st_cb.borrow_mut();
            let was = std::mem::replace(&mut st.pulling, false);
            let d = st.pull_dist.peek();
            st.pull_dist.set(0.0);
            (was, d)
          };
          if was && dist >= threshold {
            on_refresh.call();
            return true;
          }
          false
        }
        _ => false,
      }),
    );
    cx.paint_child(0);
    if cx.child_count() > 1 {
      cx.paint_child_on_top(1);
    } else if pull > 8.0 {
      let frac = (pull / threshold).clamp(0.0, 1.0);
      let s = cx.theme().color_scheme;
      let c = Offset::new(cx.rect().center().x, cx.rect().y + 20.0 + pull * 0.25);
      cx.renderer.fill_circle(c, 16.0, s.surface);
      cx.renderer.stroke_circle(
        c,
        10.0,
        Border { color: s.primary.with_opacity(frac), width: 2.5 },
      );
    }
  }
}

// ---------------------------------------------------------------------------
// MaterialBanner / Banner (Tier 3)
// ---------------------------------------------------------------------------

/// Prominent top banner with message and action buttons (Flutter's `MaterialBanner`).
#[derive(Widget)]
#[non_exhaustive]
pub struct MaterialBanner {
  pub content: Widget,
  #[widget(optional)]
  pub leading: Option<Widget>,
  pub actions: Vec<Widget>,
  #[widget(optional)]
  pub background_color: Option<Color>,
}

/// Alias for [`MaterialBanner`].
pub type Banner = MaterialBanner;

impl Element for MaterialBanner {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let mut top = Vec::new();
    if let Some(lead) = &self.leading {
      top.push(lead.clone());
    }
    top.push(ui!(crate::Expanded { child: self.content.clone() }));
    Some(ui!(Container {
      padding: Padding { left: 16.0, right: 16.0, top: 12.0, bottom: 8.0 },
      color: self.background_color,
      child: Column {
        spacing: 8.0,
        main_axis_size: MainAxisSize::Min,
        children: [
          Row { spacing: 12.0, cross_axis_alignment: CrossAxisAlignment::Center, children: top },
          Row {
            spacing: 8.0,
            main_axis_alignment: MainAxisAlignment::End,
            children: self.actions.clone(),
          },
          crate::Divider { height: 1.0 },
        ],
      },
    }))
  }
}

// ---------------------------------------------------------------------------
// Carousel (Tier 3)
// ---------------------------------------------------------------------------

/// Horizontal scrollable carousel of fixed-width items (Material 3 `CarouselView`).
#[derive(Widget)]
#[non_exhaustive]
pub struct Carousel {
  /// Width of each carousel item in logical px (default `240.0`).
  #[widget(optional)]
  pub item_extent: f32,
  #[widget(optional)]
  pub spacing: f32,
  #[widget(optional)]
  pub padding: Padding,
  #[widget(optional)]
  pub controller: Option<ScrollController>,
  pub children: Vec<Widget>,
}

impl Element for Carousel {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let item_w = if self.item_extent > 0.0 { self.item_extent } else { 240.0 };
    let wrapped: Vec<Widget> =
      self.children.iter().map(|c| ui!(SizedBox { width: item_w, child: c.clone() })).collect();
    Some(ui!(SingleChildScrollView {
      scroll_direction: Axis::Horizontal,
      padding: self.padding,
      controller: self.controller.clone(),
      child: Row {
        spacing: if self.spacing > 0.0 { self.spacing } else { 12.0 },
        main_axis_size: MainAxisSize::Min,
        children: wrapped,
      },
    }))
  }
}

// ---------------------------------------------------------------------------
// SliverAppBar (Tier 3 collapsible medium / large app bar)
// ---------------------------------------------------------------------------

/// Collapsible app bar whose height interpolates smoothly between `expanded_height` and
/// `collapsed_height` as `scroll_controller` scrolls (Material 3 medium/large `SliverAppBar`).
#[derive(Widget)]
#[non_exhaustive]
pub struct SliverAppBar {
  pub title: String,
  #[widget(optional)]
  pub leading: Option<Widget>,
  #[widget(optional)]
  pub actions: Vec<Widget>,
  /// Expanded height in logical px (default `152.0` for Material 3 Large top app bar).
  #[widget(optional)]
  pub expanded_height: f32,
  /// Collapsed height in logical px (default `64.0`).
  #[widget(optional)]
  pub collapsed_height: f32,
  /// Scroll controller driving collapse progress.
  #[widget(optional)]
  pub scroll_controller: Option<ScrollController>,
  #[widget(optional)]
  pub background_color: Option<Color>,
}

impl Element for SliverAppBar {
  fn children(&self) -> Vec<Widget> {
    let mut out: Vec<Widget> = self.leading.iter().cloned().collect();
    out.extend(self.actions.iter().cloned());
    out
  }

  fn layout(&self, cx: &mut LayoutCx, constraints: Constraints) -> Size {
    let expanded = if self.expanded_height > 0.0 { self.expanded_height } else { 152.0 };
    let collapsed =
      if self.collapsed_height > 0.0 { self.collapsed_height } else { 64.0 }.min(expanded);
    let scroll = self.scroll_controller.as_ref().map_or(0.0, ScrollController::offset);
    let height = (expanded - scroll).clamp(collapsed, expanded);
    let width = if constraints.has_bounded_width() { constraints.max_width } else { 360.0 };

    let loose = Constraints::loose(Size::new(width, collapsed));
    let mut start = 0;
    if self.leading.is_some() {
      let s = cx.layout_child(0, loose);
      cx.place_child(0, Offset::new(4.0, (collapsed - s.height) * 0.5));
      start = 1;
    }
    let mut right = width - 4.0;
    for i in (start..cx.child_count()).rev() {
      let s = cx.layout_child(i, loose);
      right -= s.width;
      cx.place_child(i, Offset::new(right, (collapsed - s.height) * 0.5));
    }
    constraints.constrain(Size::new(width, height))
  }

  fn paint(&self, cx: &mut PaintCx) {
    let t = cx.theme().clone();
    let s = t.color_scheme;
    let rect = cx.rect();
    let expanded = if self.expanded_height > 0.0 { self.expanded_height } else { 152.0 };
    let collapsed =
      if self.collapsed_height > 0.0 { self.collapsed_height } else { 64.0 }.min(expanded);
    let collapse_t = if (expanded - collapsed).abs() < 0.5 {
      1.0
    } else {
      ((expanded - rect.height) / (expanded - collapsed)).clamp(0.0, 1.0)
    };

    let bg = self.background_color.unwrap_or(if collapse_t > 0.5 {
      s.surface_container
    } else {
      s.surface
    });
    draw_box(
      &mut cx.renderer,
      rect,
      &BoxPaint { color: bg, border: None, radius: 0.0, elevation: collapse_t },
    );
    cx.paint_children();

    let title_size = 28.0 - 8.0 * collapse_t;
    let paint =
      TextPaint { color: s.on_surface, size: title_size, bold: true, ..Default::default() };
    let ts = cx.renderer.measure_text(&self.title, &paint);
    let collapsed_x = if self.leading.is_some() { 56.0 } else { 16.0 };
    let title_x = 16.0 + (collapsed_x - 16.0) * collapse_t;
    let expanded_y = rect.bottom() - ts.height - 16.0;
    let collapsed_y = rect.y + (collapsed - ts.height) * 0.5;
    let title_y = expanded_y + (collapsed_y - expanded_y) * collapse_t;
    cx.renderer.draw_text(Offset::new(title_x, title_y), &self.title, &paint);
    let _ = draw_icon;
  }
}

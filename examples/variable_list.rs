//! Virtualized 100,000-row variable-height list with randomized row heights and go-to-item controls.
//!
//! Demonstrates index-anchored virtualization (`ListViewBuilder` without a fixed `item_extent`):
//! jumping or animating between `#0`, `#1,000`, `#50,000`, and `#99,999` builds, measures, and
//! renders only the visible items around the target — never skipped intermediate rows.
//!
//! Run with:
//! ```bash
//! cargo run --release --example variable_list
//! ```

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use lobo::*;

const ITEM_COUNT: usize = 100_000;

/// Fast O(1) per-index PRNG (splitmix64) so 100k rows get randomized heights without allocating.
fn mix64(mut x: u64) -> u64 {
  x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
  x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
  x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
  x ^ (x >> 31)
}

fn initial_seed() -> u64 {
  let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(42, |d| d.as_nanos() as u64);
  mix64(nanos)
}

/// Returns a randomized height in `48.0..=236.0` logical px for row `idx` under `seed`.
fn random_row_height(seed: u64, idx: usize) -> f32 {
  let h = mix64(seed ^ (idx as u64).wrapping_mul(0x517c_c1b7_2722_0a95));
  // Mix short rows, medium cards, and occasional tall cards for a realistic variable-height feed.
  match h % 10 {
    0..=3 => 48.0 + (h >> 8) as f32 % 32.0, // 48..80 px (compact)
    4..=7 => 88.0 + (h >> 8) as f32 % 56.0, // 88..144 px (medium)
    _ => 152.0 + (h >> 8) as f32 % 84.0,    // 152..236 px (tall)
  }
  .round()
}

fn row_accent(seed: u64, idx: usize) -> Color {
  const PALETTE: [Color; 6] = [
    Color::rgb(79, 129, 245),
    Color::rgb(142, 102, 246),
    Color::rgb(26, 168, 134),
    Color::rgb(235, 132, 52),
    Color::rgb(224, 82, 126),
    Color::rgb(52, 152, 219),
  ];
  let h = mix64(seed.wrapping_add(idx as u64 * 31));
  PALETTE[(h as usize) % PALETTE.len()]
}

#[derive(Widget)]
struct StatusBar {
  controller: ScrollController,
  builds: Rc<Cell<usize>>,
  status: Signal<String>,
}

impl Element for StatusBar {
  fn build(&self, context: &Context) -> Option<Widget> {
    let scheme = ThemeData::of(context).color_scheme;
    // Reading `offset()` subscribes only this small status bar to scroll updates.
    let _offset = self.controller.offset();
    let anchor = self.controller.anchor_index();
    let built = self.builds.get();
    let msg = self.status.get();
    Some(ui!(Container {
      color: scheme.surface_container_low,
      padding: Padding::symmetric(16.0, 8.0),
      child: Row {
        spacing: 16.0,
        cross_axis_alignment: CrossAxisAlignment::Center,
        children: [
          Text {
            text: format!("Top visible: #{anchor} / {}", ITEM_COUNT - 1),
            style: TextStyle { size: 13.0, bold: true },
          },
          Text {
            text: format!("Total item_builder calls: {built}"),
            style: TextStyle { size: 13.0, color: Some(scheme.primary) },
          },
          Expanded {
            child: Text {
              text: msg,
              style: TextStyle { size: 12.5, color: Some(scheme.on_surface_variant) },
            },
          },
        ],
      },
    }))
  }
}

#[derive(Widget)]
struct VariableListApp {
  controller: ScrollController,
  target_input: Signal<String>,
  align_idx: Signal<usize>,
  seed: Signal<u64>,
  selected: Signal<Option<usize>>,
  status: Signal<String>,
  builds: Rc<Cell<usize>>,
}

impl Element for VariableListApp {
  fn build(&self, _context: &Context) -> Option<Widget> {
    Some(ui!(App {
      title: "Lobo 100k Variable-Height ListViewBuilder",
      perf_monitor: true,
      home: VariableListScreen {
        controller: self.controller.clone(),
        target_input: self.target_input.clone(),
        align_idx: self.align_idx.clone(),
        seed: self.seed.clone(),
        selected: self.selected.clone(),
        status: self.status.clone(),
        builds: self.builds.clone(),
      },
    }))
  }
}

#[derive(Widget)]
struct VariableListScreen {
  controller: ScrollController,
  target_input: Signal<String>,
  align_idx: Signal<usize>,
  seed: Signal<u64>,
  selected: Signal<Option<usize>>,
  status: Signal<String>,
  builds: Rc<Cell<usize>>,
}

impl VariableListScreen {
  fn alignment(idx: usize) -> ScrollAlignment {
    match idx {
      0 => ScrollAlignment::Start,
      1 => ScrollAlignment::Center,
      2 => ScrollAlignment::End,
      _ => ScrollAlignment::Nearest,
    }
  }

  fn parse_target(text: &str) -> Option<usize> {
    text.trim().replace([',', '_'], "").parse::<usize>().ok().filter(|&i| i < ITEM_COUNT)
  }
}

impl Element for VariableListScreen {
  fn build(&self, context: &Context) -> Option<Widget> {
    let scheme = ThemeData::of(context).color_scheme;
    let seed_val = self.seed.get();
    let align_sel = self.align_idx.get();
    let align = Self::alignment(align_sel);
    let selected_val = self.selected.get();

    let go = |animate: bool, preset: Option<usize>| {
      let ctrl = self.controller.clone();
      let input = self.target_input.clone();
      let status = self.status.clone();
      let selected = self.selected.clone();
      let builds = self.builds.clone();
      move || {
        let idx = match preset {
          Some(p) => {
            input.set(p.to_string());
            Some(p)
          }
          None => Self::parse_target(&input.peek()),
        };
        let Some(target) = idx else {
          status.set(format!("Enter an index between 0 and {}", ITEM_COUNT - 1));
          return;
        };
        let before = builds.get();
        let h = random_row_height(seed_val, target);
        selected.set(Some(target));
        if animate {
          ctrl.animate_to_index(target, align, 280.0, Curve::FastOutSlowIn);
          status.set(format!(
            "Animated to #{target} (height {h:.0}px, {align:?}) — builds before: {before}"
          ));
        } else {
          ctrl.jump_to_index(target, align);
          status.set(format!(
            "Jumped to #{target} (height {h:.0}px, {align:?}) — builds before: {before}"
          ));
        }
      }
    };

    let randomize = {
      let seed = self.seed.clone();
      let status = self.status.clone();
      let builds = self.builds.clone();
      move || {
        let next = mix64(seed.peek().wrapping_add(1));
        builds.set(0);
        seed.set(next);
        status.set(format!("Randomized all {ITEM_COUNT} row heights (seed {next:#x})"));
      }
    };

    let align_chip = |label: &'static str, idx: usize| {
      let sig = self.align_idx.clone();
      ui!(ChoiceChip {
        label: label,
        selected: align_sel == idx,
        on_selected: move |_: bool| sig.set(idx),
      })
    };

    let builds_cb = self.builds.clone();
    let selected_cb = self.selected.clone();
    let status_cb = self.status.clone();

    Some(ui!(Scaffold {
      app_bar: AppBar {
        title: Text { text: format!("{ITEM_COUNT} Variable-Height Virtualized Rows") },
      },
      body: Column {
        children: [
          Container {
            color: scheme.surface_container,
            padding: Padding::symmetric(16.0, 12.0),
            child: Column {
              spacing: 10.0,
              children: [
                Wrap {
                  spacing: 8.0,
                  run_spacing: 8.0,
                  children: [
                    SizedBox {
                      width: 160.0,
                      child: TextField {
                        controller: self.target_input.clone(),
                        hint: "Index 0..99999",
                        on_submitted: {
                          let jump_now = go(false, None);
                          move |_: String| jump_now()
                        },
                      },
                    },
                    FilledButton { on_pressed: go(false, None), child: Text { text: "Jump" } },
                    FilledButton {
                      tonal: true,
                      on_pressed: go(true, None),
                      child: Text { text: "Animate" },
                    },
                    OutlinedButton {
                      on_pressed: randomize,
                      child: Text { text: "Randomize heights" },
                    },
                    OutlinedButton { on_pressed: go(false, Some(0)), child: Text { text: "#0" } },
                    OutlinedButton {
                      on_pressed: go(false, Some(1_000)),
                      child: Text { text: "#1,000" },
                    },
                    OutlinedButton {
                      on_pressed: go(true, Some(50_000)),
                      child: Text { text: "Anim #50,000" },
                    },
                    OutlinedButton {
                      on_pressed: go(false, Some(ITEM_COUNT - 1)),
                      child: Text { text: "#99,999" },
                    },
                  ],
                },
                Wrap {
                  spacing: 8.0,
                  run_spacing: 6.0,
                  children: [
                    Text {
                      text: "Alignment:",
                      style: TextStyle { size: 13.0, color: Some(scheme.on_surface_variant) },
                    },
                    align_chip("Start", 0),
                    align_chip("Center", 1),
                    align_chip("End", 2),
                    align_chip("Nearest", 3),
                  ],
                },
              ],
            },
          },
          StatusBar {
            controller: self.controller.clone(),
            builds: self.builds.clone(),
            status: self.status.clone(),
          },
          Expanded {
            child: Scrollbar {
              controller: self.controller.clone(),
              child: ListViewBuilder {
                controller: self.controller.clone(),
                item_count: ITEM_COUNT,
                // Omit `item_extent` -> variable heights measured on demand per visible item.
                estimated_item_extent: 110.0,
                padding: Padding::symmetric(16.0, 12.0),
                spacing: 10.0,
                overscan: 3usize,
                item_builder: move |idx: usize| {
                  builds_cb.set(builds_cb.get() + 1);
                  let h = random_row_height(seed_val, idx);
                  let accent = row_accent(seed_val, idx);
                  let is_selected = selected_val == Some(idx);
                  let card_bg = if is_selected {
                    scheme.primary_container
                  } else {
                    scheme.surface_container_lowest
                  };
                  let border_color =
                    if is_selected { scheme.primary } else { scheme.outline_variant };
                  let sel = selected_cb.clone();
                  let st = status_cb.clone();

                  let detail = if h >= 150.0 {
                    "Tall dynamic card — measured directly at layout without measuring rows 0..idx."
                  } else if h >= 88.0 {
                    "Medium dynamic row — index-anchored positioning prevents scroll jumps."
                  } else {
                    "Compact row"
                  };

                  ui!(GestureDetector {
                    on_tap: move || {
                      sel.set(Some(idx));
                      st.set(format!("Selected row #{idx} (height {h:.0}px)"));
                    },
                    child: Container {
                      height: h,
                      color: card_bg,
                      radius: 12.0,
                      border: Border::new(border_color, if is_selected { 2.0 } else { 1.0 }),
                      padding: Padding::all(12.0),
                      child: Row {
                        spacing: 12.0,
                        cross_axis_alignment: CrossAxisAlignment::Center,
                        children: [
                          Container {
                            width: 6.0,
                            height: (h - 24.0).max(20.0),
                            color: accent,
                            radius: 3.0,
                          },
                          Expanded {
                            child: Column {
                              spacing: 4.0,
                              main_axis_alignment: MainAxisAlignment::Center,
                              children: [
                                Row {
                                  spacing: 10.0,
                                  cross_axis_alignment: CrossAxisAlignment::Center,
                                  children: [
                                    Text {
                                      text: format!("Item #{idx}"),
                                      style: TextStyle { size: 15.0, bold: true },
                                    },
                                    Container {
                                      color: accent.with_opacity(0.16),
                                      radius: 6.0,
                                      padding: Padding::symmetric(8.0, 2.0),
                                      child: Text {
                                        text: format!("{h:.0} px"),
                                        style: TextStyle {
                                          size: 12.0,
                                          bold: true,
                                          color: Some(accent),
                                        },
                                      },
                                    },
                                  ],
                                },
                                Text {
                                  text: detail,
                                  style: TextStyle {
                                    size: 13.0,
                                    color: Some(scheme.on_surface_variant),
                                  },
                                },
                              ],
                            },
                          },
                        ],
                      },
                    },
                  })
                },
              },
            },
          },
        ],
      },
    }))
  }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  run_app(ui!(VariableListApp {
    controller: ScrollController::new(),
    target_input: Signal::new(String::from("1000")),
    align_idx: Signal::new(0),
    seed: Signal::new(initial_seed()),
    selected: Signal::new(None),
    status: Signal::new(String::from(
      "Scroll, click Jump/Animate, or Randomize heights (F3: perf HUD)"
    )),
    builds: Rc::new(Cell::new(0)),
  }))
}

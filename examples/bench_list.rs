//! Large virtualized list benchmark: 10,000 rows via `ListViewBuilder`.
//!
//! Run with: `cargo run --release --example bench_list`

use lobo::*;

const ITEM_COUNT: usize = 10_000;

#[derive(Widget)]
struct ListBenchApp {
  selected: Signal<usize>,
}

impl Element for ListBenchApp {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let selected = self.selected.clone();
    Some(ui!(App {
      title: "Lobo 10k Virtualized List Benchmark",
      perf_monitor: true,
      home: Scaffold {
        app_bar: AppBar { title: Text { text: format!("{ITEM_COUNT} Virtualized Rows") } },
        body: ListViewBuilder {
          item_count: ITEM_COUNT,
          item_extent: 56.0,
          padding: Padding::symmetric(12.0, 8.0),
          spacing: 4.0,
          item_builder: move |i: usize| {
            let sel = selected.clone();
            let is_sel = sel.peek() == i;
            ui!(ListTile {
              title: Text { text: format!("Row #{i}") },
              subtitle: Text { text: format!("Virtualized item {i} of {ITEM_COUNT}") },
              selected: is_sel,
              on_tap: move || sel.set(i),
            })
          },
        },
      },
    }))
  }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
  run_app(ui!(ListBenchApp { selected: Signal::new(0) }))
}

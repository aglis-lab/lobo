#![cfg(feature = "cpu")]

use std::sync::{
  Arc,
  atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use lobo::render_thread::{RenderThread, SurfaceInit};
use lobo::*;

#[derive(Widget)]
struct CounterView {
  count: Signal<u32>,
}

impl Element for CounterView {
  fn build(&self, _context: &Context) -> Option<Widget> {
    let n = self.count.get();
    Some(ui!(App {
      title: format!("Count {n}"),
      home: Center { child: Text { text: format!("Value: {n}") } },
    }))
  }
}

#[test]
fn engine_and_render_thread_run_decoupled_with_suspend_resume_and_timings() {
  let count = Signal::new(1u32);
  let wakes = Arc::new(AtomicUsize::new(0));
  let wakes_cb = Arc::clone(&wakes);
  let mut engine = new_engine(
    ui!(CounterView { count: count.clone() }),
    Size::new(320.0, 200.0),
    2.0,
    move || {
      wakes_cb.fetch_add(1, Ordering::SeqCst);
    },
  )
  .expect("engine");

  let render_thread =
    RenderThread::spawn(SurfaceInit::headless_cpu(320.0, 200.0, 2.0), Arc::new(|| {}))
      .expect("render thread");

  // Frame 1: initial full draw.
  let t1 = engine.tick(render_thread.latest_timings());
  assert_eq!(t1.title, "Count 1");
  let f1 = t1.frame.expect("first frame");
  assert_eq!(f1.scale, 2.0);
  let seq1 = f1.seq;
  render_thread.submit_frame(f1);

  // Wait for render thread to process frame 1 and report timings.
  let deadline = web_time::Instant::now() + Duration::from_secs(2);
  while render_thread.latest_timings().seq < seq1 && web_time::Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(5));
  }
  assert_eq!(render_thread.latest_timings().seq, seq1);

  // Clean tick produces no frame.
  let clean = engine.tick(render_thread.latest_timings());
  assert!(clean.frame.is_none());

  // Signal change updates title and produces a damaged frame.
  count.set(2);
  let t2 = engine.tick(render_thread.latest_timings());
  assert_eq!(t2.title, "Count 2");
  let f2 = t2.frame.expect("dirty frame");
  let seq2 = f2.seq;
  render_thread.submit_frame(f2);
  let deadline = web_time::Instant::now() + Duration::from_secs(2);
  while render_thread.latest_timings().seq < seq2 && web_time::Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(5));
  }
  assert_eq!(render_thread.latest_timings().seq, seq2);

  // Suspend drops the surface cleanly and suppresses frames while preserving Signal state.
  engine.suspend();
  render_thread.suspend();
  count.set(3);
  assert!(engine.tick(render_thread.latest_timings()).frame.is_none());

  // Resume recreates the surface and produces a fresh full frame reflecting `count == 3`.
  render_thread.resume(SurfaceInit::headless_cpu(320.0, 200.0, 2.0)).expect("resume");
  engine.resume();
  let t3 = engine.tick(render_thread.latest_timings());
  assert_eq!(t3.title, "Count 3");
  assert!(t3.frame.is_some());
}

#[test]
fn variable_height_list_idles_with_zero_wakes_and_zero_frames() {
  let ctrl = ScrollController::new();
  let wakes = Arc::new(AtomicUsize::new(0));
  let wakes_cb = Arc::clone(&wakes);
  let input = Signal::new(String::from("1000"));
  let c_ui = ctrl.clone();

  #[derive(Widget)]
  struct MiniStatus {
    ctrl: ScrollController,
  }
  impl Element for MiniStatus {
    fn build(&self, _: &Context) -> Option<Widget> {
      let _ = self.ctrl.offset();
      Some(ui!(Text { text: format!("anchor={}", self.ctrl.anchor_index()) }))
    }
  }

  let widget = ui!(App {
    title: "Idle Test",
    home: Scaffold {
      app_bar: AppBar { title: Text { text: "Idle Test" } },
      body: Column {
        children: [
          Row {
            spacing: 8.0,
            children: [
              SizedBox { width: 120.0, child: TextField { controller: input } },
              FilledButton { on_pressed: || {}, child: Text { text: "Jump" } },
            ],
          },
          MiniStatus { ctrl: c_ui.clone() },
          Expanded {
            child: Scrollbar {
              controller: c_ui.clone(),
              child: ListViewBuilder {
                controller: c_ui,
                item_count: 100_000usize,
                estimated_item_extent: 110.0,
                padding: Padding::symmetric(16.0, 12.0),
                spacing: 10.0,
                overscan: 3usize,
                item_builder: |idx: usize| {
                  let h = 48.0 + ((idx * 37) % 180) as f32;
                  ui!(Container {
                    height: h,
                    child: Text { text: format!("Item #{idx} ({h:.0}px)") },
                  })
                },
              },
            },
          },
        ],
      },
    },
  });

  let mut engine = new_engine(widget, Size::new(1280.0, 720.0), 2.0, move || {
    wakes_cb.fetch_add(1, Ordering::SeqCst);
  })
  .expect("engine");

  // Allow up to 3 initial settling ticks.
  for _ in 0..3 {
    let _ = engine.tick(RenderTimings::default());
  }
  wakes.store(0, Ordering::SeqCst);
  for i in 0..5 {
    let t = engine.tick(RenderTimings::default());
    assert!(
      t.frame.is_none() && !t.request_next_frame && wakes.load(Ordering::SeqCst) == 0,
      "startup idle tick {i} must emit zero work (frame={}, next={}, wakes={})",
      t.frame.is_some(),
      t.request_next_frame,
      wakes.load(Ordering::SeqCst)
    );
  }

  // Jump to index 1000 and verify it settles to 0 wakes / 0 frames.
  assert!(ctrl.jump_to_index(1000, ScrollAlignment::Start));
  for _ in 0..3 {
    let _ = engine.tick(RenderTimings::default());
  }
  wakes.store(0, Ordering::SeqCst);
  for i in 0..5 {
    let t = engine.tick(RenderTimings::default());
    assert!(
      t.frame.is_none() && !t.request_next_frame && wakes.load(Ordering::SeqCst) == 0,
      "post-jump idle tick {i} must emit zero work (frame={}, next={}, wakes={})",
      t.frame.is_some(),
      t.request_next_frame,
      wakes.load(Ordering::SeqCst)
    );
  }

  // Animate to index 50,000, let it finish, and verify it settles to 0 wakes / 0 frames.
  assert!(ctrl.animate_to_index(50_000, ScrollAlignment::Center, 35.0, Curve::FastOutSlowIn));
  for _ in 0..6 {
    std::thread::sleep(Duration::from_millis(12));
    let _ = engine.tick(RenderTimings::default());
  }
  assert!(!ctrl.is_animating());
  for _ in 0..2 {
    let _ = engine.tick(RenderTimings::default());
  }
  wakes.store(0, Ordering::SeqCst);
  for i in 0..5 {
    let t = engine.tick(RenderTimings::default());
    assert!(
      t.frame.is_none() && !t.request_next_frame && wakes.load(Ordering::SeqCst) == 0,
      "post-animate idle tick {i} must emit zero work (frame={}, next={}, wakes={})",
      t.frame.is_some(),
      t.request_next_frame,
      wakes.load(Ordering::SeqCst)
    );
  }
}

#[test]
fn rapid_scroll_and_pointer_interaction_stays_responsive_across_threads() {
  let ctrl = ScrollController::new();
  let c_ui = ctrl.clone();
  let widget = ui!(App {
    title: "Stress Test",
    perf_monitor: true,
    home: Scaffold {
      app_bar: AppBar { title: Text { text: "Stress Test" } },
      body: Scrollbar {
        controller: c_ui.clone(),
        child: ListViewBuilder {
          controller: c_ui,
          item_count: 100_000usize,
          estimated_item_extent: 110.0,
          padding: Padding::symmetric(16.0, 12.0),
          spacing: 10.0,
          overscan: 3usize,
          item_builder: |idx: usize| {
            let h = 56.0 + ((idx * 37) % 160) as f32;
            ui!(Container {
              height: h,
              color: Color::hex(0xFFFFFF),
              radius: 10.0,
              padding: Padding::all(10.0),
              child: Text { text: format!("Item #{idx} — height {h:.0} px") },
            })
          },
        },
      },
    },
  });

  let mut engine = new_engine(widget, Size::new(1280.0, 720.0), 2.0, || {}).expect("engine");
  let rt = RenderThread::spawn(SurfaceInit::headless_cpu(1280.0, 720.0, 2.0), Arc::new(|| {}))
    .expect("render thread");

  let start = web_time::Instant::now();
  let mut last_seq = 0u64;
  for step in 0..40 {
    let _ = engine
      .dispatch_pointer(PointerEvent::Move(Offset::new(400.0, 200.0 + (step % 5) as f32 * 40.0)));
    let _ = engine.dispatch_pointer(PointerEvent::Scroll {
      pos: Offset::new(400.0, 360.0),
      delta_x: 0.0,
      delta_y: 85.0,
    });
    if step % 10 == 0 {
      ctrl.jump_to_index(step * 1_000, ScrollAlignment::Start);
    }
    let tick = engine.tick(rt.latest_timings());
    if tick.overlay_frame.is_some() {
      rt.submit_overlay(tick.show_overlay, tick.overlay_frame);
    }
    if let Some(frame) = tick.frame {
      last_seq = frame.seq;
      rt.submit_frame(frame);
    }
  }

  let deadline = web_time::Instant::now() + Duration::from_secs(3);
  while rt.latest_timings().seq < last_seq && web_time::Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(5));
  }
  let elapsed = start.elapsed();
  assert_eq!(rt.latest_timings().seq, last_seq, "render thread stalled before seq {last_seq}");
  assert!(elapsed < Duration::from_secs(3), "40 interactive frames took too long: {elapsed:?}");
}

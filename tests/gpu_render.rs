#![cfg(feature = "gpu")]

use lobo::*;
use lobo_renderer_gpu::GpuRenderer;

const RED: [u8; 4] = [0xF4, 0x43, 0x36, 255];
const WHITE: [u8; 4] = [255; 4];
const NONE: [u8; 4] = [0; 4];

/// A headless renderer, or `None` (test skipped) on a machine without a GPU adapter.
fn gpu(width: f32, height: f32, scale: f32) -> Option<GpuRenderer> {
  match GpuRenderer::headless(width, height, scale) {
    Ok(r) => Some(r),
    Err(e) => {
      eprintln!("skipping: no GPU ({e})");
      None
    }
  }
}

fn pixel(r: &mut GpuRenderer, x: u32, y: u32) -> [u8; 4] {
  let i = ((y * r.width() + x) * 4) as usize;
  r.read_rgba8()[i..i + 4].try_into().unwrap()
}

#[test]
fn fill_rect_writes_premultiplied_rgba() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.fill_rect(Rect::new(10.0, 10.0, 20.0, 20.0), Color::RED, 0.0);
  r.fill_rect(Rect::new(0.0, 0.0, 10.0, 10.0), Color::rgba(0, 0, 255, 128), 0.0);
  assert_eq!(r.read_rgba8().len(), 40 * 40 * 4);
  assert_eq!(pixel(&mut r, 20, 20), RED);
  assert_eq!(pixel(&mut r, 5, 5), [0, 0, 128, 128]);
  assert_eq!(pixel(&mut r, 35, 35), NONE);
}

#[test]
fn rounded_corner_keeps_background() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.clear(Color::WHITE);
  r.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), Color::RED, 12.0);
  assert_eq!(pixel(&mut r, 0, 0), WHITE);
  assert_eq!(pixel(&mut r, 39, 39), WHITE);
  assert_eq!(pixel(&mut r, 20, 0), RED);
  assert_eq!(pixel(&mut r, 20, 20), RED);
}

#[test]
fn nested_clips_intersect() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.push_clip(Rect::new(0.0, 0.0, 20.0, 40.0));
  r.push_clip(Rect::new(10.0, 0.0, 30.0, 40.0));
  r.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), Color::RED, 0.0);
  r.pop_clip();
  r.fill_rect(Rect::new(0.0, 30.0, 40.0, 10.0), Color::RED, 0.0);
  r.pop_clip();
  assert_eq!(pixel(&mut r, 5, 10), NONE);
  assert_eq!(pixel(&mut r, 15, 10), RED);
  assert_eq!(pixel(&mut r, 25, 10), NONE);
  assert_eq!(pixel(&mut r, 5, 35), RED);
  assert_eq!(pixel(&mut r, 25, 35), NONE);
}

#[test]
fn stroke_rect_stays_inside_its_bounds() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.stroke_rect(Rect::new(10.0, 10.0, 20.0, 20.0), Border::new(Color::RED, 2.0), 4.0);
  assert_eq!(pixel(&mut r, 9, 20), NONE);
  assert_eq!(pixel(&mut r, 10, 20), RED);
  assert_eq!(pixel(&mut r, 11, 20), RED);
  assert_eq!(pixel(&mut r, 12, 20), NONE);
  assert_eq!(pixel(&mut r, 20, 29), RED);
  assert_eq!(pixel(&mut r, 20, 30), NONE);
  assert_eq!(pixel(&mut r, 10, 10), NONE, "rounded corner");
}

#[test]
fn circles_fill_and_stroke() {
  let Some(mut r) = gpu(60.0, 30.0, 1.0) else { return };
  r.fill_circle(Offset::new(15.0, 15.0), 10.0, Color::RED);
  r.stroke_circle(Offset::new(45.0, 15.0), 10.0, Border::new(Color::RED, 2.0));
  assert_eq!(pixel(&mut r, 15, 15), RED);
  assert_eq!(pixel(&mut r, 15, 7), RED);
  assert_eq!(pixel(&mut r, 7, 7), NONE);
  assert_eq!(pixel(&mut r, 45, 15), NONE, "ring centre");
  assert_eq!(pixel(&mut r, 54, 15), RED);
  assert_eq!(pixel(&mut r, 57, 15), NONE);
}

#[test]
fn line_covers_its_width() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.draw_line(Offset::new(5.0, 20.0), Offset::new(35.0, 20.0), Color::RED, 2.0);
  assert_eq!(pixel(&mut r, 20, 19), RED);
  assert_eq!(pixel(&mut r, 20, 20), RED);
  assert_eq!(pixel(&mut r, 20, 22), NONE);
  assert_eq!(pixel(&mut r, 2, 20), NONE);
}

#[test]
fn fill_polygon_covers_inside_and_leaves_outside() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.clear(Color::WHITE);
  let tri = [Offset::new(0.0, 0.0), Offset::new(40.0, 0.0), Offset::new(0.0, 40.0)];
  r.fill_polygon(&tri, Color::RED);
  assert_eq!(pixel(&mut r, 5, 5), RED);
  assert_eq!(pixel(&mut r, 35, 35), WHITE);
}

#[test]
fn draw_batch_replaces_damage_and_keeps_the_rest() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.clear(Color::WHITE);
  let half_red = Color::rgba(255, 0, 0, 128);
  let fill =
    DrawCmd::FillRect { rect: Rect::new(0.0, 0.0, 40.0, 40.0), color: half_red, radius: 0.0 };
  r.draw_batch(Rect::new(0.0, 0.0, 20.0, 40.0), &[fill]);
  // Redrawn from transparent inside the damage, not blended over the old white.
  assert_eq!(pixel(&mut r, 10, 10), [128, 0, 0, 128]);
  assert_eq!(pixel(&mut r, 30, 10), WHITE);
}

#[test]
fn resize_clears_and_reports_changes() {
  let Some(mut r) = gpu(40.0, 40.0, 1.0) else { return };
  r.clear(Color::WHITE);
  assert!(!r.resize_with_scale(40.0, 40.0, 1.0));
  assert_eq!(pixel(&mut r, 0, 0), WHITE);
  assert!(r.resize_with_scale(50.0, 30.0, 1.0));
  assert_eq!((r.width(), r.height()), (50, 30));
  assert!(r.read_rgba8().iter().all(|&b| b == 0));
}

#[test]
fn hidpi_scale_maps_logical_to_physical() {
  let Some(mut r) = gpu(20.0, 20.0, 2.0) else { return };
  assert_eq!((r.width(), r.height(), r.size()), (40, 40, Size::new(20.0, 20.0)));
  r.fill_rect(Rect::new(5.0, 5.0, 5.0, 5.0), Color::RED, 0.0);
  assert_eq!(pixel(&mut r, 9, 9), NONE);
  assert_eq!(pixel(&mut r, 10, 10), RED);
  assert_eq!(pixel(&mut r, 19, 19), RED);
  assert_eq!(pixel(&mut r, 20, 20), NONE);

  let mut overlay = r.overlay(10.0, 5.0);
  assert_eq!((overlay.width(), overlay.height(), overlay.scale()), (20, 10, 2.0));
  overlay.clear(Color::WHITE);
  assert_eq!(pixel(&mut overlay, 19, 9), WHITE);
}

#[test]
fn retained_tree_redraws_changed_box() {
  #[derive(Widget)]
  struct Swatches {
    color: Signal<Color>,
  }

  impl Element for Swatches {
    fn build(&self, _: &Context) -> Option<Widget> {
      let color = self.color.get();
      Some(ui!(Align {
        alignment: Alignment::TOP_LEFT,
        child: Row {
          children: [
            Container { width: 20.0, height: 20.0, color },
            Container { width: 20.0, height: 20.0, color: Color::GREEN },
          ],
        },
      }))
    }
  }

  let Some(mut r) = gpu(60.0, 30.0, 1.0) else { return };
  let color = Signal::new(Color::RED);
  let node = Node::mount(ui!(Swatches { color: color.clone() }), Context::default());
  let mut scene = Scene::new();
  node.present(&mut scene, &mut r);
  assert_eq!(pixel(&mut r, 10, 10), RED);
  assert_eq!(pixel(&mut r, 30, 10), [76, 175, 80, 255]);

  color.set(Color::BLUE);
  node.update();
  assert!(node.present(&mut scene, &mut r).is_some());
  assert_eq!(pixel(&mut r, 10, 10), [33, 150, 243, 255]);
  assert_eq!(pixel(&mut r, 30, 10), [76, 175, 80, 255]);
}

#[test]
fn text_draws_inside_its_measured_box() {
  let Some(mut r) = gpu(120.0, 40.0, 1.0) else { return };
  r.clear(Color::WHITE);
  let paint = TextPaint { size: 20.0, ..TextPaint::default() };
  let size = r.measure_text("Hello", &paint);
  assert!(size.width > 10.0 && size.height > 10.0);
  r.draw_text(Offset::new(4.0, 4.0), "Hello", &paint);
  let pixels = r.read_rgba8();
  let ink = |x: usize, y: usize| pixels[(y * 120 + x) * 4] < 128;
  let (right, bottom) = ((4.0 + size.width).ceil() as usize, (4.0 + size.height).ceil() as usize);
  assert!((4..right).any(|x| (4..bottom).any(|y| ink(x, y))), "no ink inside the box");
  assert!(!(right + 2..120).any(|x| (0..40).any(|y| ink(x, y))), "ink right of the box");
}

#[test]
fn text_in_a_batch_is_clipped_and_tinted() {
  let Some(mut r) = gpu(120.0, 40.0, 1.0) else { return };
  let paint = TextPaint { color: Color::RED, size: 20.0, ..TextPaint::default() };
  let text = DrawCmd::Text { origin: Offset::new(4.0, 4.0), text: "HHHH".into(), paint };
  let canvas = Rect::new(0.0, 0.0, 120.0, 40.0);
  r.draw_batch(
    canvas,
    &[DrawCmd::PushClip(Rect::new(0.0, 0.0, 20.0, 40.0)), text, DrawCmd::PopClip],
  );
  let pixels = r.read_rgba8();
  let px = |x: usize, y: usize| &pixels[(y * 120 + x) * 4..][..4];
  // The most covered glyph pixel is red, premultiplied by its coverage.
  let inked = (0..20).flat_map(|x| (0..40).map(move |y| px(x, y)));
  let p = inked.max_by_key(|p| p[3]).unwrap();
  assert!(p[3] > 200, "glyph coverage {p:?}");
  for (c, red) in p.iter().zip(RED) {
    assert!(c.abs_diff((u32::from(red) * u32::from(p[3]) / 255) as u8) <= 2, "{p:?}");
  }
  assert!((20..120).all(|x| (0..40).all(|y| px(x, y)[3] == 0)), "clipped at x = 20");
}

#[test]
fn paths_fill_and_stroke_in_path_units_at_hidpi() {
  let Some(mut r) = gpu(40.0, 40.0, 2.0) else { return };
  // A 10-unit square doubled: logical 2..22.
  r.fill_path("M0 0H10V10H0Z", Offset::new(2.0, 2.0), 2.0, Color::RED);
  // A 2-unit stroke doubled: 4 logical px around y = 30.
  r.stroke_path("M0 0H10", Offset::new(5.0, 30.0), 2.0, Border::new(Color::RED, 2.0));
  assert_eq!(pixel(&mut r, 24, 24), RED);
  assert_eq!(pixel(&mut r, 46, 46), NONE);
  assert_eq!(pixel(&mut r, 30, 59), RED);
  assert_eq!(pixel(&mut r, 30, 66), NONE);
}

#[test]
fn font_and_path_icons_draw_inside_their_rect() {
  let Some(mut r) = gpu(60.0, 30.0, 1.0) else { return };
  draw_icon(&mut r, Rect::new(0.0, 0.0, 24.0, 24.0), Icons::ADD, Color::RED);
  draw_icon(&mut r, Rect::new(30.0, 0.0, 24.0, 24.0), Icons::STAR, Color::RED);
  let alpha = |r: &mut GpuRenderer, x, y| pixel(r, x, y)[3];
  // The plus (a font glyph): ink at its centre and along its bar, none in the corner.
  assert!(alpha(&mut r, 12, 12) > 128 && alpha(&mut r, 12, 7) > 128);
  assert_eq!(alpha(&mut r, 3, 3), 0);
  // The filled star (a path): ink at its centre, none below it.
  assert!(alpha(&mut r, 42, 13) > 128);
  assert_eq!(alpha(&mut r, 42, 28), 0);
}

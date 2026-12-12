//! Pure `renderer` + `renderer-cpu` tests (no `lobo` dependency).

use lobo_renderer::{
  Color, DEFAULT_TEXT_FONT_FAMILY, ImageData, ImageFit, Offset, Rect, Renderer, Scene, TextPaint,
};
use lobo_renderer_cpu::PixmapRenderer;

#[test]
fn bundled_default_sans_renders_visible_ink_in_cpu_backend() {
  let mut r = PixmapRenderer::with_scale(220.0, 60.0, 2.0);
  r.clear(Color::WHITE);
  let paint = TextPaint {
    color: Color::BLACK,
    family: Some(DEFAULT_TEXT_FONT_FAMILY),
    size: 20.0,
    ..TextPaint::default()
  };
  let size = r.measure_text("Hello Lobo!", &paint);
  assert!(size.width > 40.0 && size.height > 15.0);
  r.draw_text(Offset::new(10.0, 10.0), "Hello Lobo!", &paint);

  let mut dark_pixels = 0usize;
  for y in 0..r.height() {
    for x in 0..r.width() {
      let [red, green, blue, _] = r.pixel(x, y);
      if red < 200 && green < 200 && blue < 200 {
        dark_pixels += 1;
      }
    }
  }
  assert!(dark_pixels > 80, "expected crisp ink pixels from Lobo Sans, got {dark_pixels}");
}

#[test]
fn scene_build_frame_matches_draw_batch_on_pixmap_renderer() {
  let mut r = PixmapRenderer::new(100, 100);
  let mut scene = Scene::new();
  let mut rec = lobo_renderer::Recorder::new(&r);
  rec.clear(Color::WHITE);
  rec.fill_rect(Rect::new(10.0, 10.0, 30.0, 30.0), Color::RED, 0.0);
  scene.set_root(lobo_renderer::LayerId(1));
  scene.set(lobo_renderer::LayerId(1), rec.finish());

  let frame = scene.build_frame(r.size(), 1.0).expect("first frame");
  r.draw_batch(frame.damage, &frame.cmds);
  assert_eq!(r.pixel(20, 20), [0xF4, 0x43, 0x36, 255]);
  assert_eq!(r.pixel(80, 80), [255, 255, 255, 255]);
  assert!(scene.build_frame(r.size(), 1.0).is_none());
}

#[test]
fn draw_image_clip_rrect_and_opacity_work_in_cpu_backend() {
  let mut r = PixmapRenderer::new(80, 80);
  r.clear(Color::WHITE);

  // 2x2 red/green/blue/yellow image drawn across 0..40, 0..40
  let rgba = vec![
    255, 0, 0, 255, 0, 255, 0, 255, // top row: red, green
    0, 0, 255, 255, 255, 255, 0, 255, // bottom row: blue, yellow
  ];
  let img = ImageData::new(2, 2, rgba).unwrap();
  r.draw_image(&img, Rect::new(0.0, 0.0, 40.0, 40.0), ImageFit::Fill);
  assert!(r.pixel(5, 5)[0] > 200 && r.pixel(5, 5)[1] < 50, "top-left red");
  assert!(r.pixel(35, 5)[1] > 200 && r.pixel(35, 5)[0] < 50, "top-right green");
  assert!(r.pixel(5, 35)[2] > 200 && r.pixel(5, 35)[0] < 50, "bottom-left blue");

  // Rounded-rect clip leaves the outer corner white while filling the interior blue.
  r.push_clip_rrect(Rect::new(40.0, 0.0, 40.0, 40.0), 16.0);
  r.fill_rect(Rect::new(40.0, 0.0, 40.0, 40.0), Color::BLUE, 0.0);
  r.pop_clip();
  assert_eq!(r.pixel(41, 1), [255, 255, 255, 255], "rounded clip corner stays white");
  assert_eq!(r.pixel(60, 20), [0x21, 0x96, 0xF3, 255], "rounded clip center is blue");

  // Opacity blends black at 0.5 over white -> ~128 grey.
  r.push_opacity(0.5);
  r.fill_rect(Rect::new(0.0, 40.0, 40.0, 40.0), Color::BLACK, 0.0);
  r.pop_opacity();
  let grey = r.pixel(20, 60);
  assert!((grey[0] as i32 - 128).abs() <= 4, "expected ~50% grey, got {grey:?}");
}

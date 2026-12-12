//! Pure `renderer` + `renderer-gpu` tests (no `lobo` dependency).

use lobo_renderer::{
  Color, DEFAULT_TEXT_FONT_FAMILY, ImageData, ImageFit, Offset, Rect, Renderer, Scene, TextPaint,
};
use lobo_renderer_gpu::GpuRenderer;

#[test]
fn bundled_default_sans_renders_visible_ink_in_gpu_backend() {
  let Ok(mut r) = GpuRenderer::headless(220.0, 60.0, 2.0) else {
    eprintln!("no GPU adapter; skipping");
    return;
  };
  r.clear(Color::WHITE);
  let paint = TextPaint {
    color: Color::BLACK,
    family: Some(DEFAULT_TEXT_FONT_FAMILY),
    size: 20.0,
    ..TextPaint::default()
  };
  r.draw_text(Offset::new(10.0, 10.0), "Hello GPU!", &paint);
  let rgba = r.read_rgba8();
  let dark =
    rgba.as_chunks::<4>().0.iter().filter(|px| px[0] < 200 && px[1] < 200 && px[2] < 200).count();
  assert!(dark > 80, "expected crisp ink pixels from Lobo Sans on GPU, got {dark}");
}

#[test]
fn scene_build_frame_replays_into_gpu_renderer() {
  let Ok(mut r) = GpuRenderer::headless(64.0, 64.0, 1.0) else {
    eprintln!("no GPU adapter; skipping");
    return;
  };
  let mut scene = Scene::new();
  let mut rec = lobo_renderer::Recorder::new(&r);
  rec.clear(Color::WHITE);
  rec.fill_rect(Rect::new(8.0, 8.0, 24.0, 24.0), Color::BLUE, 0.0);
  scene.set_root(lobo_renderer::LayerId(1));
  scene.set(lobo_renderer::LayerId(1), rec.finish());

  let frame = scene.build_frame(r.size(), 1.0).expect("first frame");
  r.draw_batch(frame.damage, &frame.cmds);
  let rgba = r.read_rgba8();
  let px = |x: usize, y: usize| rgba[(y * 64 + x) * 4..][..4].to_vec();
  assert_eq!(px(16, 16), vec![0x21, 0x96, 0xF3, 255]);
  assert_eq!(px(50, 50), vec![255, 255, 255, 255]);
}

#[test]
fn gpu_image_clip_rrect_opacity_and_antialiased_polygon() {
  let Ok(mut r) = GpuRenderer::headless(80.0, 80.0, 1.0) else {
    eprintln!("no GPU adapter; skipping");
    return;
  };
  r.clear(Color::WHITE);

  // Image drawing
  let rgba = vec![
    255, 0, 0, 255, 0, 255, 0, 255, // red, green
    0, 0, 255, 255, 255, 255, 0, 255, // blue, yellow
  ];
  let img = ImageData::new(2, 2, rgba).unwrap();
  r.draw_image(&img, Rect::new(0.0, 0.0, 40.0, 40.0), ImageFit::Fill);

  // Rounded-rect clip
  r.push_clip_rrect(Rect::new(40.0, 0.0, 40.0, 40.0), 16.0);
  r.fill_rect(Rect::new(40.0, 0.0, 40.0, 40.0), Color::BLUE, 0.0);
  r.pop_clip();

  // Opacity
  r.push_opacity(0.5);
  r.fill_rect(Rect::new(0.0, 40.0, 40.0, 40.0), Color::BLACK, 0.0);
  r.pop_opacity();

  // Diagonal triangle (checks antialiased edge fringe has intermediate blended pixels)
  r.fill_polygon(
    &[Offset::new(44.0, 76.0), Offset::new(60.0, 44.0), Offset::new(76.0, 76.0)],
    Color::BLACK,
  );

  let data = r.read_rgba8();
  let px = |x: usize, y: usize| data[(y * 80 + x) * 4..][..4].to_vec();

  assert!(px(4, 4)[0] > 200 && px(4, 4)[1] < 50, "top-left red: {:?}", px(4, 4));
  assert!(px(36, 4)[1] > 200 && px(36, 4)[0] < 50, "top-right green: {:?}", px(36, 4));
  assert_eq!(px(41, 1), vec![255, 255, 255, 255], "rounded clip corner stays white");
  assert_eq!(px(60, 20), vec![0x21, 0x96, 0xF3, 255], "rounded clip interior is blue");
  assert!(
    (px(20, 60)[0] as i32 - 128).abs() <= 4,
    "opacity 0.5 black over white: {:?}",
    px(20, 60)
  );

  // Verify antialiased polygon edge produces intermediate grey pixels (not purely 0 or 255).
  let mut aa_pixels = 0usize;
  for y in 42..78 {
    for x in 42..78 {
      let c = px(x, y)[0];
      if c > 10 && c < 245 {
        aa_pixels += 1;
      }
    }
  }
  assert!(aa_pixels >= 8, "expected antialiased edge pixels on diagonal polygon, got {aa_pixels}");
}

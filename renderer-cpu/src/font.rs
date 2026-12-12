use lobo_renderer::{Color, ICON_FONT_FAMILY, Offset, ParleyTextShaper, Size, TextPaint};
use parley::PositionedLayoutItem;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::Affine;
use vello_cpu::{Glyph, RenderContext, Resources};

/// Parley-backed text shaping, measurement, and `vello_cpu` glyph rendering engine.
pub(crate) struct TextEngine {
  shaper: ParleyTextShaper,
}

impl TextEngine {
  pub(crate) fn new() -> Self {
    TextEngine { shaper: ParleyTextShaper::new() }
  }

  /// Registers a custom font (TTF/OTF/TTC) with the engine and clears cached layouts.
  pub(crate) fn register_font(&mut self, data: Vec<u8>) {
    self.shaper.register_font(data);
  }

  /// Measures single-line `text` in logical pixels using Parley.
  pub(crate) fn measure_text(&mut self, text: &str, paint: &TextPaint, scale: f32) -> Size {
    self.shaper.measure_text(text, paint, scale)
  }

  /// Renders single-line `text` into `ctx` with its top-left at logical `origin`.
  ///
  /// Expects `ctx` to be in logical-pixel transform space (`Affine::scale(scale)`),
  /// switches temporarily to physical-pixel coordinates for hinted/quantized glyph rendering,
  /// and restores the logical transform before returning.
  pub(crate) fn draw_text(
    &mut self,
    ctx: &mut RenderContext,
    resources: &mut Resources,
    origin: Offset,
    text: &str,
    paint: &TextPaint,
    scale: f32,
  ) {
    if paint.color.a == 0 || text.is_empty() {
      return;
    }
    let layout = self.shaper.layout(text, paint, scale);
    // The icon font has no hinting instructions; the autohinter would bend icons toward
    // text metrics, so only text is hinted.
    let hint = paint.family != Some(ICON_FONT_FAMILY);
    let ox = f64::from((origin.x * scale).round());
    let oy = f64::from((origin.y * scale).round());

    ctx.set_transform(Affine::translate((ox, oy)));
    ctx.set_paint(to_paint(paint.color));

    for line in layout.lines() {
      for item in line.items() {
        let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
          continue;
        };
        let run = glyph_run.run();
        let font = run.font();
        let font_size = run.font_size();
        let normalized_coords: Vec<i16> =
          run.normalized_coords().iter().map(|c| c.to_bits()).collect();
        let glyph_xform = run
          .synthesis()
          .skew()
          .map(|angle| Affine::skew(-f64::from(angle).to_radians().tan(), 0.0));

        let glyphs: Vec<Glyph> =
          glyph_run.positioned_glyphs().map(|g| Glyph { id: g.id, x: g.x, y: g.y }).collect();

        let mut builder = ctx
          .glyph_run(resources, font)
          .font_size(font_size)
          .hint(hint)
          .normalized_coords(&normalized_coords);
        if let Some(xform) = glyph_xform {
          builder = builder.glyph_transform(xform);
        }
        let _ = builder.fill_glyphs(glyphs.iter().copied());

        if paint.underline {
          let metrics = run.font_metrics();
          let x0 = glyph_run.offset();
          let x1 = x0 + glyph_run.advance();
          let underline_size = metrics.underline_size.max(scale);
          let mut dec = ctx
            .glyph_run(resources, font)
            .font_size(font_size)
            .hint(hint)
            .normalized_coords(&normalized_coords);
          if let Some(xform) = glyph_xform {
            dec = dec.glyph_transform(xform);
          }
          dec.render_decoration(
            glyphs.iter().copied(),
            x0..=x1,
            glyph_run.baseline(),
            metrics.underline_offset,
            underline_size,
            (1.5 * scale).max(1.0),
          );
        }
      }
    }

    if (scale - 1.0).abs() > f32::EPSILON {
      ctx.set_transform(Affine::scale(f64::from(scale)));
    } else {
      ctx.set_transform(Affine::IDENTITY);
    }
  }
}

fn to_paint(c: Color) -> AlphaColor<Srgb> {
  AlphaColor::<Srgb>::from_rgba8(c.r, c.g, c.b, c.a)
}

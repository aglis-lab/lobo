//! Text: `parley` shaping and layout, `swash` glyph rasterization into an R8 atlas.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use parley::{
  FontContext, FontData, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily, Layout,
  LayoutContext, LineHeight, PositionedLayoutItem, StyleProperty,
};
use renderer::{ICON_FONT, Offset, Size, TextPaint};
use swash::FontRef;
use swash::scale::image::{Content, Image};
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Angle, Cap, Fill, Format, Join, Mask, Stroke, Style, Transform};

const MAX_CACHE_ENTRIES: usize = 2048;

// Same list as the CPU backend, so both backends pick the same fonts.
const DEFAULT_FONT_FAMILIES: &[FontFamilyName<'static>] = &[
  FontFamilyName::Generic(GenericFamily::SystemUi),
  FontFamilyName::Generic(GenericFamily::SansSerif),
  #[cfg(target_os = "macos")]
  FontFamilyName::Named(Cow::Borrowed("Apple Symbols")),
  #[cfg(target_os = "macos")]
  FontFamilyName::Named(Cow::Borrowed("Zapf Dingbats")),
  #[cfg(target_os = "windows")]
  FontFamilyName::Named(Cow::Borrowed("Segoe UI Symbol")),
  #[cfg(not(any(target_os = "macos", target_os = "windows")))]
  FontFamilyName::Named(Cow::Borrowed("DejaVu Sans")),
];

const SIZE: u32 = TextEngine::ATLAS_SIZE;
/// Side of the opaque block at the atlas's top-left that underline quads sample.
const SOLID: u32 = 4;
/// Empty texels right of and below each glyph, so filtering never picks up a neighbour.
const PAD: u32 = 1;

/// One glyph (or underline) quad: where it goes on the canvas and what it samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GlyphQuad {
  /// Canvas rect in physical pixels: `[x, y, width, height]`.
  pub rect: [f32; 4],
  /// Normalized atlas rect: `[u0, v0, u1, v1]`. Underlines sample the atlas's solid block.
  pub uv: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
  text: String,
  family: Option<&'static str>,
  size_bits: u32,
  scale_bits: u32,
  bold: bool,
  italic: bool,
}

/// One rasterized glyph: the font instance, size and shear it was drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
  font: u64,
  index: u32,
  glyph: u16,
  size_bits: u32,
  /// Hash of the run's normalized variation coordinates.
  coords: u64,
  skew_bits: u32,
}

/// Where a cached glyph's coverage sits in the atlas, and its offset from the pen position
/// (`left` to the right, `top` above the baseline). Zero-sized for blank glyphs.
#[derive(Clone, Copy, Debug, Default)]
struct Slot {
  x: u32,
  y: u32,
  width: u32,
  height: u32,
  left: i32,
  top: i32,
}

/// Shapes, measures and rasterizes text into a CPU-side coverage atlas that the
/// renderer uploads to an `R8Unorm` texture of `ATLAS_SIZE` x `ATLAS_SIZE`.
pub(crate) struct TextEngine {
  font_cx: FontContext,
  layout_cx: LayoutContext<()>,
  cache: HashMap<CacheKey, Arc<Layout<()>>>,
  scale_cx: ScaleContext,
  glyphs: HashMap<GlyphKey, Slot>,
  /// Rasterized paths, keyed by (hash of the path data, physical scale bits, stroke bits).
  paths: HashMap<(u64, u32, u32), Slot>,
  atlas: Atlas,
}

impl TextEngine {
  pub(crate) const ATLAS_SIZE: u32 = 2048;

  pub(crate) fn new() -> Self {
    let mut font_cx = FontContext::new();
    font_cx.collection.register_fonts(ICON_FONT.to_vec().into(), None);
    TextEngine {
      font_cx,
      layout_cx: LayoutContext::new(),
      cache: HashMap::new(),
      scale_cx: ScaleContext::new(),
      glyphs: HashMap::new(),
      paths: HashMap::new(),
      atlas: Atlas::new(),
    }
  }

  /// Registers a custom font (TTF/OTF/TTC) and clears cached layouts.
  pub(crate) fn register_font(&mut self, data: Vec<u8>) {
    self.font_cx.collection.register_fonts(data.into(), None);
    // Glyphs are keyed by font blob, so the atlas stays valid.
    self.cache.clear();
  }

  fn layout(&mut self, text: &str, paint: &TextPaint, scale: f32) -> Arc<Layout<()>> {
    let size = paint.size.max(1.0);
    let key = CacheKey {
      text: text.to_owned(),
      family: paint.family,
      size_bits: size.to_bits(),
      scale_bits: scale.to_bits(),
      bold: paint.bold,
      italic: paint.italic,
    };
    if let Some(cached) = self.cache.get(&key) {
      return Arc::clone(cached);
    }
    if self.cache.len() >= MAX_CACHE_ENTRIES {
      self.cache.clear();
    }

    let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, text, scale, true);
    let family = match paint.family {
      Some(name) => FontFamily::Single(FontFamilyName::Named(Cow::Borrowed(name))),
      None => FontFamily::List(Cow::Borrowed(DEFAULT_FONT_FAMILIES)),
    };
    builder.push_default(StyleProperty::FontFamily(family));
    builder.push_default(StyleProperty::FontSize(size));
    builder.push_default(StyleProperty::LineHeight(LineHeight::NORMAL));
    if paint.bold {
      builder.push_default(StyleProperty::FontWeight(FontWeight::SEMI_BOLD));
    }
    if paint.italic {
      builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }

    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    let layout = Arc::new(layout);
    self.cache.insert(key, Arc::clone(&layout));
    layout
  }

  /// One-line size of `text` in logical pixels; agrees with `glyph_quads`.
  pub(crate) fn measure_text(&mut self, text: &str, paint: &TextPaint, scale: f32) -> Size {
    let inv_scale = 1.0 / scale;
    if text.is_empty() {
      let probe = self.layout(" ", paint, scale);
      return Size::new(0.0, probe.height() * inv_scale);
    }
    let layout = self.layout(text, paint, scale);
    let width = layout.full_width() * inv_scale;
    let height = if layout.height() > 0.0 {
      layout.height() * inv_scale
    } else {
      self.layout(" ", paint, scale).height() * inv_scale
    };
    Size::new(width, height)
  }

  /// Call at the start of each batch: resets the atlas if it is nearly full, so glyphs are
  /// never evicted in the middle of a batch.
  pub(crate) fn begin_batch(&mut self) {
    if self.atlas.used() > SIZE / 4 * 3 {
      self.glyphs.clear();
      self.paths.clear();
      self.atlas.clear();
    }
  }

  /// Appends quads for `text` with its top-left at logical `origin`, rasterizing glyphs that
  /// are missing from the atlas. The caller tints each quad with `paint.color`.
  pub(crate) fn glyph_quads(
    &mut self,
    origin: Offset,
    text: &str,
    paint: &TextPaint,
    scale: f32,
    out: &mut Vec<GlyphQuad>,
  ) {
    if paint.color.a == 0 || text.is_empty() {
      return;
    }
    let layout = self.layout(text, paint, scale);
    // Whole physical pixels, like the CPU backend, so hinted glyphs stay sharp.
    let ox = (origin.x * scale).round();
    let oy = (origin.y * scale).round();

    for line in layout.lines() {
      for item in line.items() {
        let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
          continue;
        };
        let run = glyph_run.run();
        let font = run.font();
        let font_size = run.font_size();
        let coords: Vec<i16> = run.normalized_coords().iter().map(|c| c.to_bits()).collect();
        let skew = run.synthesis().skew().unwrap_or(0.0);
        let mut hasher = DefaultHasher::new();
        coords.hash(&mut hasher);
        let coords_hash = hasher.finish();

        for g in glyph_run.positioned_glyphs() {
          let Ok(glyph) = u16::try_from(g.id) else {
            continue;
          };
          let key = GlyphKey {
            font: font.data.id(),
            index: font.index,
            glyph,
            size_bits: font_size.to_bits(),
            coords: coords_hash,
            skew_bits: skew.to_bits(),
          };
          let slot = match self.glyphs.get(&key) {
            Some(slot) => *slot,
            None => {
              let image = rasterize(&mut self.scale_cx, font, font_size, &coords, skew, glyph);
              // A full atlas skips the glyph, uncached, until `begin_batch` makes room.
              let Some(slot) = self.atlas.insert(image.as_ref()) else {
                continue;
              };
              self.glyphs.insert(key, slot);
              slot
            }
          };
          if slot.width == 0 || slot.height == 0 {
            continue;
          }
          let s = SIZE as f32;
          out.push(GlyphQuad {
            rect: [
              ox + g.x.round() + slot.left as f32,
              oy + g.y.round() - slot.top as f32,
              slot.width as f32,
              slot.height as f32,
            ],
            uv: [
              slot.x as f32 / s,
              slot.y as f32 / s,
              (slot.x + slot.width) as f32 / s,
              (slot.y + slot.height) as f32 / s,
            ],
          });
        }

        if paint.underline {
          // Like the CPU decoration (without skipping ink): `underline_offset` is the
          // top edge's height above the baseline, at least one logical pixel thick.
          let metrics = run.font_metrics();
          let x0 = glyph_run.offset().round();
          let x1 = (glyph_run.offset() + glyph_run.advance()).round();
          let y = (glyph_run.baseline() - metrics.underline_offset).round();
          let height = metrics.underline_size.max(scale).round().max(1.0);
          let centre = SOLID as f32 / 2.0 / SIZE as f32;
          out.push(GlyphQuad { rect: [ox + x0, oy + y, x1 - x0, height], uv: [centre; 4] });
        }
      }
    }
  }

  /// Quad for SVG path data `d`, scaled by `path_scale` with its origin at logical `origin`
  /// (rounded to whole physical pixels): filled, or stroked `stroke` path units wide with round
  /// caps and joins. The mask is cached in the atlas like a glyph. `None` when the path is
  /// empty or doesn't fit the atlas.
  pub(crate) fn path_quad(
    &mut self,
    d: &str,
    origin: Offset,
    path_scale: f32,
    stroke: Option<f32>,
    scale: f32,
  ) -> Option<GlyphQuad> {
    let k = path_scale * scale;
    let mut hasher = DefaultHasher::new();
    d.hash(&mut hasher);
    let key = (hasher.finish(), k.to_bits(), stroke.unwrap_or(0.0).to_bits());
    let slot = match self.paths.get(&key) {
      Some(slot) => *slot,
      None => {
        let mut line = Stroke::new(0.0);
        let style: Style = match stroke {
          Some(width) => {
            // In path units: zeno scales the stroke with the transform.
            line.width = width;
            line.cap(Cap::Round).join(Join::Round);
            line.into()
          }
          None => Fill::NonZero.into(),
        };
        let (data, placement) =
          Mask::new(d).style(style).transform(Some(Transform::scale(k, k))).render();
        let image = Image { source: Source::Outline, content: Content::Mask, placement, data };
        let slot = self.atlas.insert(Some(&image))?;
        self.paths.insert(key, slot);
        slot
      }
    };
    if slot.width == 0 || slot.height == 0 {
      return None;
    }
    let s = SIZE as f32;
    let (ox, oy) = ((origin.x * scale).round(), (origin.y * scale).round());
    Some(GlyphQuad {
      rect: [ox + slot.left as f32, oy + slot.top as f32, slot.width as f32, slot.height as f32],
      uv: [
        slot.x as f32 / s,
        slot.y as f32 / s,
        (slot.x + slot.width) as f32 / s,
        (slot.y + slot.height) as f32 / s,
      ],
    })
  }

  /// Uploads atlas pixels changed since the last call into `texture`
  /// (`R8Unorm`, `ATLAS_SIZE` x `ATLAS_SIZE`).
  pub(crate) fn upload(&mut self, queue: &wgpu::Queue, texture: &wgpu::Texture) {
    let Some([x0, y0, x1, y1]) = self.atlas.dirty.take() else {
      return;
    };
    queue.write_texture(
      wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin: wgpu::Origin3d { x: x0, y: y0, z: 0 },
        aspect: wgpu::TextureAspect::All,
      },
      // Rows keep the atlas pitch; `write_texture` needs no 256-byte row alignment.
      &self.atlas.pixels[(y0 * SIZE + x0) as usize..],
      wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE), rows_per_image: None },
      wgpu::Extent3d { width: x1 - x0, height: y1 - y0, depth_or_array_layers: 1 },
    );
  }
}

/// Rasterizes one glyph outline to 8-bit coverage at `size` physical pixels per em.
fn rasterize(
  cx: &mut ScaleContext,
  font: &FontData,
  size: f32,
  coords: &[i16],
  skew: f32,
  glyph: u16,
) -> Option<Image> {
  let font_ref = FontRef::from_index(font.data.data(), font.index as usize)?;
  // A stable id lets swash reuse its parsed font and hinting state across calls.
  let id = [font.data.id(), u64::from(font.index)];
  let mut scaler =
    cx.builder_with_id(font_ref, id).size(size).hint(true).normalized_coords(coords).build();
  // Synthetic italic: shear right by the run's angle (outlines are y-up here).
  let shear = (skew != 0.0).then(|| Transform::skew(Angle::from_degrees(skew), Angle::ZERO));
  Render::new(&[Source::Outline]).format(Format::Alpha).transform(shear).render(&mut scaler, glyph)
}

/// CPU copy of the coverage atlas, packed in shelves: left to right, then top to bottom.
struct Atlas {
  pixels: Vec<u8>,
  /// Next free position on the current shelf, and the shelf's height so far.
  x: u32,
  y: u32,
  shelf: u32,
  /// Region changed since the last upload: `[x0, y0, x1, y1]`.
  dirty: Option<[u32; 4]>,
}

impl Atlas {
  fn new() -> Self {
    let mut atlas =
      Atlas { pixels: vec![0; (SIZE * SIZE) as usize], x: 0, y: 0, shelf: 0, dirty: None };
    atlas.clear();
    atlas
  }

  /// Rows in use, counted from the top.
  fn used(&self) -> u32 {
    self.y + self.shelf
  }

  /// Empties the atlas but for the solid block that underlines sample.
  fn clear(&mut self) {
    let used = self.used();
    self.pixels[..(used * SIZE) as usize].fill(0);
    for row in 0..SOLID {
      let start = (row * SIZE) as usize;
      self.pixels[start..start + SOLID as usize].fill(255);
    }
    self.mark(0, 0, SIZE, used.max(SOLID));
    (self.x, self.y, self.shelf) = (SOLID + PAD, 0, SOLID + PAD);
  }

  /// Copies a glyph's coverage into free space. `None` when the atlas is full.
  fn insert(&mut self, image: Option<&Image>) -> Option<Slot> {
    let Some(image) = image.filter(|i| i.placement.width > 0 && i.placement.height > 0) else {
      return Some(Slot::default());
    };
    let (w, h) = (image.placement.width, image.placement.height);
    if self.x + w + PAD > SIZE {
      (self.x, self.y, self.shelf) = (0, self.y + self.shelf, 0);
    }
    if self.x + w + PAD > SIZE || self.y + h + PAD > SIZE {
      return None;
    }
    let (x, y) = (self.x, self.y);
    self.x += w + PAD;
    self.shelf = self.shelf.max(h + PAD);

    for row in 0..h as usize {
      let src = &image.data[row * w as usize..][..w as usize];
      let dst = (y as usize + row) * SIZE as usize + x as usize;
      self.pixels[dst..dst + w as usize].copy_from_slice(src);
    }
    self.mark(x, y, x + w, y + h);
    let p = image.placement;
    Some(Slot { x, y, width: w, height: h, left: p.left, top: p.top })
  }

  fn mark(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
    self.dirty = Some(match self.dirty {
      Some([a, b, c, d]) => [a.min(x0), b.min(y0), c.max(x1), d.max(y1)],
      None => [x0, y0, x1, y1],
    });
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const SCALE: f32 = 2.0;

  fn paint() -> TextPaint {
    TextPaint { size: 16.0, ..TextPaint::default() }
  }

  fn quads(engine: &mut TextEngine, text: &str, paint: &TextPaint) -> Vec<GlyphQuad> {
    let mut out = Vec::new();
    engine.glyph_quads(Offset::ZERO, text, paint, SCALE, &mut out);
    out
  }

  fn texel(engine: &TextEngine, u: f32, v: f32) -> u8 {
    let (x, y) = ((u * SIZE as f32) as usize, (v * SIZE as f32) as usize);
    engine.atlas.pixels[y * SIZE as usize + x]
  }

  /// Sum of atlas coverage under a quad's uv rect.
  fn coverage(engine: &TextEngine, uv: [f32; 4]) -> u32 {
    let s = SIZE as f32;
    let [x0, y0, x1, y1] = uv.map(|c| (c * s) as usize);
    (y0..y1)
      .flat_map(|y| (x0..x1).map(move |x| y * SIZE as usize + x))
      .map(|i| u32::from(engine.atlas.pixels[i]))
      .sum()
  }

  #[test]
  fn measure_is_non_zero_and_grows_with_length() {
    let mut engine = TextEngine::new();
    let short = engine.measure_text("H", &paint(), SCALE);
    let long = engine.measure_text("Hello", &paint(), SCALE);
    assert!(short.width > 0.0 && short.height > 0.0);
    assert!(long.width > short.width);
    assert_eq!(engine.measure_text("", &paint(), SCALE).height, short.height);
  }

  #[test]
  fn bold_is_at_least_as_wide_as_regular() {
    let mut engine = TextEngine::new();
    let regular = engine.measure_text("Hello world", &paint(), SCALE);
    let bold = engine.measure_text("Hello world", &TextPaint { bold: true, ..paint() }, SCALE);
    assert!(bold.width >= regular.width);
  }

  #[test]
  fn glyphs_lie_inside_the_measured_box() {
    let mut engine = TextEngine::new();
    let size = engine.measure_text("Hi", &paint(), SCALE);
    let quads = quads(&mut engine, "Hi", &paint());
    assert_eq!(quads.len(), 2);
    for GlyphQuad { rect: [x, y, w, h], .. } in quads {
      assert!(w > 0.0 && h > 0.0);
      assert!(x >= 0.0 && x + w <= size.width * SCALE, "x {x} w {w} in {size:?}");
      assert!(y >= 0.0 && y + h <= size.height * SCALE, "y {y} h {h} in {size:?}");
    }
  }

  #[test]
  fn origin_moves_quads_by_whole_physical_pixels() {
    let mut engine = TextEngine::new();
    let at_zero = quads(&mut engine, "H", &paint());
    let mut moved = Vec::new();
    engine.glyph_quads(Offset::new(10.3, 5.0), "H", &paint(), SCALE, &mut moved);
    assert_eq!(moved[0].rect[0], at_zero[0].rect[0] + 21.0);
    assert_eq!(moved[0].rect[1], at_zero[0].rect[1] + 10.0);
  }

  #[test]
  fn a_space_gives_no_quads() {
    let mut engine = TextEngine::new();
    assert!(quads(&mut engine, " ", &paint()).is_empty());
  }

  #[test]
  fn underline_adds_one_quad_sampling_the_solid_block() {
    let mut engine = TextEngine::new();
    let plain = quads(&mut engine, "Hi", &paint());
    let underlined = quads(&mut engine, "Hi", &TextPaint { underline: true, ..paint() });
    assert_eq!(underlined.len(), plain.len() + 1);
    let line = underlined.last().unwrap();
    assert!(line.rect[2] > 0.0 && line.rect[3] >= 1.0);
    assert_eq!(texel(&engine, line.uv[0], line.uv[1]), 255);
  }

  #[test]
  fn uv_lies_in_the_atlas_and_covers_ink() {
    let mut engine = TextEngine::new();
    for quad in quads(&mut engine, "Hi", &paint()) {
      assert!(quad.uv.iter().all(|c| (0.0..=1.0).contains(c)));
      // One texel per physical pixel, so the GPU samples texel centres.
      assert_eq!((quad.uv[2] - quad.uv[0]) * SIZE as f32, quad.rect[2]);
      assert!(coverage(&engine, quad.uv) > 0);
    }
  }

  #[test]
  fn drawing_a_glyph_again_reuses_its_atlas_space() {
    let mut engine = TextEngine::new();
    let first = quads(&mut engine, "H", &paint());
    let used = (engine.atlas.x, engine.atlas.y);
    let again = quads(&mut engine, "HH", &paint());
    assert_eq!((engine.atlas.x, engine.atlas.y), used);
    assert_eq!(again[0].uv, first[0].uv);
    assert_eq!(again[1].uv, first[0].uv);
  }

  #[test]
  fn begin_batch_resets_only_a_nearly_full_atlas() {
    let mut engine = TextEngine::new();
    quads(&mut engine, "Hi", &paint());
    engine.begin_batch();
    assert_eq!(engine.glyphs.len(), 2);

    engine.atlas.y = SIZE - 64; // as if many glyphs had been packed
    let used = engine.atlas.used();
    engine.begin_batch();
    assert!(engine.glyphs.is_empty());
    assert_eq!(engine.atlas.dirty, Some([0, 0, SIZE, used]), "cleared rows re-upload");
    let quad = quads(&mut engine, "H", &paint())[0];
    assert!(quad.uv[3] < 0.1, "repacked from the top");
  }

  #[test]
  fn a_full_atlas_skips_new_glyphs_mid_batch() {
    let mut engine = TextEngine::new();
    engine.atlas.y = SIZE - 2;
    assert!(quads(&mut engine, "W", &paint()).is_empty());
    assert!(engine.glyphs.is_empty());
  }

  #[test]
  fn upload_matches_the_cpu_atlas() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
      eprintln!("no GPU adapter; skipping");
      return;
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let texture = device.create_texture(&wgpu::TextureDescriptor {
      label: None,
      size: wgpu::Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
      mip_level_count: 1,
      sample_count: 1,
      dimension: wgpu::TextureDimension::D2,
      format: wgpu::TextureFormat::R8Unorm,
      usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
      view_formats: &[],
    });
    let mut engine = TextEngine::new();
    quads(&mut engine, "Hi", &paint());
    engine.upload(&queue, &texture);
    // The second upload is a rect that starts mid-row.
    quads(&mut engine, "World", &paint());
    assert!(engine.atlas.dirty.is_some_and(|[x0, ..]| x0 > 0));
    engine.upload(&queue, &texture);
    assert_eq!(engine.atlas.dirty, None);

    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
      label: None,
      size: u64::from(SIZE * SIZE),
      usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
      mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let layout =
      wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(SIZE), rows_per_image: None };
    encoder.copy_texture_to_buffer(
      texture.as_image_copy(),
      wgpu::TexelCopyBufferInfo { buffer: &buffer, layout },
      texture.size(),
    );
    queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert!(*buffer.get_mapped_range(..).unwrap() == engine.atlas.pixels[..]);
  }
}

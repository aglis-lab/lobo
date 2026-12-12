// Shapes: every primitive is a quad (or triangle) in one vertex stream, drawn in order.
// The fragment shader turns the primitive's parameters into pixel coverage.
// Colours are premultiplied, sRGB-encoded values; blending happens in that space.

// The R8 glyph/path atlas for shapes, or the source canvas/image for blits.
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler;
// Canvas size in physical pixels (xy).
@group(0) @binding(2) var<uniform> canvas: vec4<f32>;
// Secondary RGBA8 atlas for color emoji glyphs.
@group(0) @binding(3) var color_tex: texture_2d<f32>;
// Linear filtering sampler for scaled color glyphs, large paths, and images.
@group(0) @binding(4) var linear_samp: sampler;

// Coverage is 1 inside the clip (polygons interior, erasing).
const SOLID: u32 = 0u;
// Rounded rect: `shape` = centre, half size; `extra.x` = corner radius.
const FILL: u32 = 1u;
// Band of half-width `extra.y` around the rounded rect's outline.
const STROKE: u32 = 2u;
// Round-capped segment: `shape` = both end points, `extra.y` = half width.
const LINE: u32 = 3u;
// R8 coverage from `tex` at `uv` (nearest).
const GLYPH: u32 = 4u;
// Premultiplied RGBA8 color glyph from `color_tex` at `uv`, scaled by `color.a` (opacity).
const COLOR_GLYPH: u32 = 5u;
// Anti-aliased polygon edge fringe: `uv.x` interpolates 1 (inner edge) -> 0 (outer 1px edge).
const POLY_EDGE: u32 = 6u;
// R8 coverage from `tex` at `uv` with linear filtering (for large scaled SVG paths).
const PATH_LINEAR: u32 = 7u;
// Premultiplied RGBA8 image sampled from `tex` (when bound by image pipeline) with linear filtering.
const IMAGE_QUAD: u32 = 8u;

struct VertexIn {
  @location(0) pos: vec2<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) color: vec4<f32>,
  @location(3) shape: vec4<f32>,
  @location(4) extra: vec2<f32>,
  @location(5) clip: vec4<f32>,
  @location(6) kind: u32,
  @location(7) clip_radius: f32,
}

struct VertexOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) @interpolate(flat, either) color: vec4<f32>,
  @location(2) @interpolate(flat, either) shape: vec4<f32>,
  @location(3) @interpolate(flat, either) extra: vec2<f32>,
  @location(4) @interpolate(flat, either) clip: vec4<f32>,
  @location(5) @interpolate(flat, either) kind: u32,
  @location(6) @interpolate(flat, either) clip_radius: f32,
}

@vertex
fn vs_shape(v: VertexIn) -> VertexOut {
  let ndc = vec2(v.pos.x / canvas.x * 2.0 - 1.0, 1.0 - v.pos.y / canvas.y * 2.0);
  return VertexOut(
    vec4(ndc, 0.0, 1.0),
    v.uv,
    v.color,
    v.shape,
    v.extra,
    v.clip,
    v.kind,
    v.clip_radius,
  );
}

fn sd_round_rect(p: vec2<f32>, center: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
  let q = abs(p - center) - half + r;
  return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
  let pa = p - a;
  let ba = b - a;
  let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
  return length(pa - ba * h);
}

fn band(d: f32, half: f32) -> f32 {
  let w = max(half, 0.5);
  return clamp(0.5 - (d - w), 0.0, 1.0) * min(half * 2.0, 1.0);
}

fn clip_coverage(p: vec2<f32>, clip: vec4<f32>, radius: f32) -> f32 {
  if radius > 0.0 {
    let center = (clip.xy + clip.zw) * 0.5;
    let half = max((clip.zw - clip.xy) * 0.5, vec2(0.0));
    let r = min(radius, min(half.x, half.y));
    return clamp(0.5 - sd_round_rect(p, center, half, r), 0.0, 1.0);
  }
  let inside = clamp(min(p + 0.5, clip.zw) - max(p - 0.5, clip.xy), vec2(0.0), vec2(1.0));
  return inside.x * inside.y;
}

@fragment
fn fs_shape(in: VertexOut) -> @location(0) vec4<f32> {
  let p = in.pos.xy;
  let clip_cov = clip_coverage(p, in.clip, in.clip_radius);
  if in.kind == COLOR_GLYPH {
    let sample = textureSampleLevel(color_tex, linear_samp, in.uv, 0.0);
    return sample * (in.color.a * clip_cov);
  }
  if in.kind == IMAGE_QUAD {
    let sample = textureSampleLevel(tex, linear_samp, in.uv, 0.0);
    return sample * (in.color.a * clip_cov);
  }
  var cov = 1.0;
  switch in.kind {
    case FILL: {
      cov = clamp(0.5 - sd_round_rect(p, in.shape.xy, in.shape.zw, in.extra.x), 0.0, 1.0);
    }
    case STROKE: {
      cov = band(abs(sd_round_rect(p, in.shape.xy, in.shape.zw, in.extra.x)), in.extra.y);
    }
    case LINE: {
      cov = band(sd_segment(p, in.shape.xy, in.shape.zw), in.extra.y);
    }
    case GLYPH: {
      cov = textureSampleLevel(tex, nearest, in.uv, 0.0).r;
    }
    case POLY_EDGE: {
      cov = clamp(in.uv.x, 0.0, 1.0);
    }
    case PATH_LINEAR: {
      cov = textureSampleLevel(tex, linear_samp, in.uv, 0.0).r;
    }
    default: {}
  }
  return in.color * (cov * clip_cov);
}

// Blits: a full-viewport triangle sampling `tex` one texel per pixel.

override SRGB_TARGET: bool = false;

struct BlitOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
}

@vertex
fn vs_blit(@builtin(vertex_index) i: u32) -> BlitOut {
  let uv = vec2(f32((i << 1u) & 2u), f32(i & 2u));
  return BlitOut(vec4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0), uv);
}

@fragment
fn fs_blit(in: BlitOut) -> @location(0) vec4<f32> {
  let c = textureSampleLevel(tex, nearest, in.uv, 0.0);
  if SRGB_TARGET {
    let linear = select(pow((c.rgb + 0.055) / 1.055, vec3(2.4)), c.rgb / 12.92, c.rgb <= vec3(0.04045));
    return vec4(linear, c.a);
  }
  return c;
}

// Shapes: every primitive is a quad (or triangle) in one vertex stream, drawn in order.
// The fragment shader turns the primitive's parameters into pixel coverage.
// Colours are premultiplied, sRGB-encoded values; blending happens in that space.

// The glyph atlas for shapes, or the source canvas for blits.
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler;
// Canvas size in physical pixels (xy).
@group(0) @binding(2) var<uniform> canvas: vec4<f32>;

// Coverage is 1 inside the clip (polygons, erasing).
const SOLID: u32 = 0u;
// Rounded rect: `shape` = centre, half size; `extra.x` = corner radius.
const FILL: u32 = 1u;
// Band of half-width `extra.y` around the rounded rect's outline.
const STROKE: u32 = 2u;
// Round-capped segment: `shape` = both end points, `extra.y` = half width.
const LINE: u32 = 3u;
// Coverage from the atlas at `uv`.
const GLYPH: u32 = 4u;

struct VertexIn {
  @location(0) pos: vec2<f32>,
  @location(1) uv: vec2<f32>,
  @location(2) color: vec4<f32>,
  @location(3) shape: vec4<f32>,
  @location(4) extra: vec2<f32>,
  @location(5) clip: vec4<f32>,
  @location(6) kind: u32,
}

struct VertexOut {
  @builtin(position) pos: vec4<f32>,
  @location(0) uv: vec2<f32>,
  @location(1) @interpolate(flat, either) color: vec4<f32>,
  @location(2) @interpolate(flat, either) shape: vec4<f32>,
  @location(3) @interpolate(flat, either) extra: vec2<f32>,
  @location(4) @interpolate(flat, either) clip: vec4<f32>,
  @location(5) @interpolate(flat, either) kind: u32,
}

@vertex
fn vs_shape(v: VertexIn) -> VertexOut {
  let ndc = vec2(v.pos.x / canvas.x * 2.0 - 1.0, 1.0 - v.pos.y / canvas.y * 2.0);
  return VertexOut(vec4(ndc, 0.0, 1.0), v.uv, v.color, v.shape, v.extra, v.clip, v.kind);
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

// Coverage of a band of half-width `half` around a centre line at distance `d`. Bands
// thinner than a pixel are drawn one pixel wide and faded, so hairlines stay visible.
fn band(d: f32, half: f32) -> f32 {
  let w = max(half, 0.5);
  return clamp(0.5 - (d - w), 0.0, 1.0) * min(half * 2.0, 1.0);
}

@fragment
fn fs_shape(in: VertexOut) -> @location(0) vec4<f32> {
  let p = in.pos.xy;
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
    default: {}
  }
  // Fraction of this pixel inside the clip rect.
  let inside = clamp(min(p + 0.5, in.clip.zw) - max(p - 0.5, in.clip.xy), vec2(0.0), vec2(1.0));
  return in.color * (cov * inside.x * inside.y);
}

// Blits: a full-viewport triangle sampling `tex` one texel per pixel.

// True when the surface is sRGB: it encodes what we write, so decode first.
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

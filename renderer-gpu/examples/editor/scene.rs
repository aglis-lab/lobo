//! The viewport's software 3D: an orbit camera with perspective (or orthographic)
//! projection, a floor grid, flat-shaded meshes with back-face culling and painter's
//! sorting, ground shadows, the dashed selection box, transform gizmos and the axis
//! widget, all drawn as lines and convex polygons through the `Renderer`.

use std::ops::{Add, Mul, Neg, Sub};

use lobo::*;

use crate::{Tool, Transform};

const NEAR: f32 = 0.1;
const FOV_DEG: f32 = 60.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
  pub x: f32,
  pub y: f32,
  pub z: f32,
}

impl V3 {
  pub const fn new(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
  }

  fn from(a: [f32; 3]) -> V3 {
    V3::new(a[0], a[1], a[2])
  }

  fn dot(self, o: V3) -> f32 {
    self.x * o.x + self.y * o.y + self.z * o.z
  }

  fn cross(self, o: V3) -> V3 {
    V3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
  }

  fn len(self) -> f32 {
    self.dot(self).sqrt()
  }

  fn norm(self) -> V3 {
    self * (1.0 / self.len().max(1e-6))
  }

  /// Rotated by Euler angles in degrees (z, then x, then y, like Unity).
  fn rotate(self, deg: [f32; 3]) -> V3 {
    let [ax, ay, az] = deg.map(f32::to_radians);
    let (s, c) = az.sin_cos();
    let v = V3::new(self.x * c - self.y * s, self.x * s + self.y * c, self.z);
    let (s, c) = ax.sin_cos();
    let v = V3::new(v.x, v.y * c - v.z * s, v.y * s + v.z * c);
    let (s, c) = ay.sin_cos();
    V3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c)
  }
}

impl Add for V3 {
  type Output = V3;
  fn add(self, o: V3) -> V3 {
    V3::new(self.x + o.x, self.y + o.y, self.z + o.z)
  }
}

impl Sub for V3 {
  type Output = V3;
  fn sub(self, o: V3) -> V3 {
    V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
  }
}

impl Mul<f32> for V3 {
  type Output = V3;
  fn mul(self, k: f32) -> V3 {
    V3::new(self.x * k, self.y * k, self.z * k)
  }
}

impl Neg for V3 {
  type Output = V3;
  fn neg(self) -> V3 {
    self * -1.0
  }
}

/// An orbit camera around `Camera::TARGET`. Angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
  pub yaw: f32,
  pub pitch: f32,
  pub distance: f32,
}

impl Camera {
  pub const TARGET: V3 = V3::new(0.0, 1.2, -5.0);

  /// Orbits by a pointer drag of `d` logical pixels.
  pub fn orbit(self, d: Offset) -> Camera {
    let pitch = (self.pitch + d.y * 0.008).clamp(0.05, 1.45);
    Camera { yaw: self.yaw - d.x * 0.008, pitch, ..self }
  }

  /// Zooms by a scroll of `dy` logical pixels (positive = away).
  pub fn zoom(self, dy: f32) -> Camera {
    Camera { distance: (self.distance * (dy * 0.002).exp()).clamp(2.5, 30.0), ..self }
  }
}

impl Default for Camera {
  fn default() -> Self {
    Camera { yaw: 0.5, pitch: 0.16, distance: 4.4 }
  }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
  Cube,
  Cylinder,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Object {
  pub shape: Shape,
  pub t: Transform,
  pub color: Color,
}

/// The camera basis and projection for one frame.
struct View {
  eye: V3,
  right: V3,
  up: V3,
  fwd: V3,
  /// Focal length in px (perspective) or px per world unit (orthographic).
  scale: f32,
  center: Offset,
  ortho: bool,
}

impl View {
  fn new(cam: Camera, rect: Rect, ortho: bool) -> View {
    let (sy, cy) = cam.yaw.sin_cos();
    let (sp, cp) = cam.pitch.sin_cos();
    let back = V3::new(cp * sy, sp, cp * cy);
    let fwd = -back;
    let right = fwd.cross(V3::new(0.0, 1.0, 0.0)).norm();
    let up = right.cross(fwd);
    let focal = rect.height * 0.5 / (FOV_DEG.to_radians() * 0.5).tan();
    // Orthographic: the eye backs off so nothing is behind it; the zoom is the scale.
    let (eye, scale) = if ortho {
      (Camera::TARGET + back * 100.0, focal / cam.distance)
    } else {
      (Camera::TARGET + back * cam.distance, focal)
    };
    View { eye, right, up, fwd, scale, center: rect.center(), ortho }
  }

  fn to_cam(&self, p: V3) -> V3 {
    let v = p - self.eye;
    V3::new(v.dot(self.right), v.dot(self.up), v.dot(self.fwd))
  }

  fn screen(&self, c: V3) -> Offset {
    let k = if self.ortho { self.scale } else { self.scale / c.z };
    Offset::new(self.center.x + c.x * k, self.center.y - c.y * k)
  }

  fn project(&self, p: V3) -> Option<Offset> {
    let c = self.to_cam(p);
    (c.z > NEAR).then(|| self.screen(c))
  }

  /// The visible part of segment `a`-`b` (clipped at the near plane).
  fn segment(&self, a: V3, b: V3) -> Option<(Offset, Offset)> {
    let (mut a, mut b) = (self.to_cam(a), self.to_cam(b));
    if a.z < NEAR && b.z < NEAR {
      return None;
    }
    if a.z < NEAR {
      a = a + (b - a) * ((NEAR - a.z) / (b.z - a.z));
    } else if b.z < NEAR {
      b = b + (a - b) * ((NEAR - b.z) / (a.z - b.z));
    }
    Some((self.screen(a), self.screen(b)))
  }

  /// Distance used for painter's sorting (larger = farther).
  fn depth(&self, p: V3) -> f32 {
    if self.ortho { (p - self.eye).dot(self.fwd) } else { (p - self.eye).len() }
  }

  /// Whether a face at `p` with outward `normal` faces the camera.
  fn faces(&self, p: V3, normal: V3) -> bool {
    let to_eye = if self.ortho { -self.fwd } else { self.eye - p };
    normal.dot(to_eye) > 0.0
  }
}

/// Everything the viewport draws; compared field by field to skip identical frames.
#[derive(PartialEq)]
pub struct ScenePainter {
  pub camera: Camera,
  pub ortho: bool,
  pub objects: Vec<Object>,
  /// Index into `objects` of the selected one.
  pub selected: Option<usize>,
  /// Where the gizmo sits when not at the selected object's centre (a selected parent's
  /// pivot).
  pub pivot: Option<[f32; 3]>,
  pub tool: Tool,
  pub local: bool,
  pub grid: bool,
  pub gizmos: bool,
  pub lit: bool,
}

impl CustomPainter for ScenePainter {
  fn paint(&self, canvas: &mut Recorder<'_>, rect: Rect, _: &ThemeData) {
    let r: &mut dyn Renderer = canvas;
    r.push_clip(rect);
    background(r, rect);
    let view = View::new(self.camera, rect, self.ortho);
    if self.grid {
      grid(r, &view);
    }
    for o in &self.objects {
      shadow(r, &view, o);
    }
    meshes(r, &view, &self.objects, self.lit);
    if let Some(o) = self.selected.map(|i| &self.objects[i]) {
      selection_box(r, &view, o);
      if self.gizmos {
        let origin = V3::from(self.pivot.unwrap_or(o.t.pos));
        gizmo(r, &view, o, origin, self.tool, self.local, self.camera.distance);
      }
    }
    axis_widget(r, &view, rect);
    r.pop_clip();
  }

  fn should_repaint(&self, old: &Self) -> bool {
    self != old
  }
}

fn background(r: &mut dyn Renderer, rect: Rect) {
  let (top, bottom) = (Color::hex(0x1C1C2B), Color::hex(0x13131B));
  let bands = 32;
  let h = rect.height / bands as f32;
  for i in 0..bands {
    let color = lerp_color(top, bottom, i as f32 / (bands - 1) as f32);
    r.fill_rect(Rect::new(rect.x, rect.y + i as f32 * h, rect.width, h + 1.0), color, 0.0);
  }
}

/// Floor lines every world unit, fading with distance.
fn grid(r: &mut dyn Renderer, view: &View) {
  const N: i32 = 24;
  const STEP: i32 = 4;
  let line = Color::hex(0x34344C);
  for i in -N..=N {
    for j in (-N..N).step_by(STEP as usize) {
      let (i, j0, j1) = (i as f32, j as f32, (j + STEP) as f32);
      for (a, b) in
        [(V3::new(i, 0.0, j0), V3::new(i, 0.0, j1)), (V3::new(j0, 0.0, i), V3::new(j1, 0.0, i))]
      {
        let fade = 1.0 - (view.depth((a + b) * 0.5) - 6.0) / 30.0;
        if fade <= 0.0 {
          continue;
        }
        if let Some((p, q)) = view.segment(a, b) {
          r.draw_line(p, q, line.with_opacity(fade.min(1.0)), 1.0);
        }
      }
    }
  }
}

/// Unit-size vertices and faces (vertex index lists) of `shape`.
fn mesh(shape: Shape) -> (Vec<V3>, Vec<Vec<usize>>) {
  match shape {
    Shape::Cube => {
      let verts = (0..8)
        .map(|i| V3::new((i & 1) as f32 - 0.5, ((i >> 1) & 1) as f32 - 0.5, (i >> 2) as f32 - 0.5))
        .collect();
      let faces =
        [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
      (verts, faces.iter().map(|f| f.to_vec()).collect())
    }
    Shape::Cylinder => {
      const SIDES: usize = 14;
      let mut verts = Vec::new();
      for y in [-0.5, 0.5] {
        for k in 0..SIDES {
          let a = k as f32 / SIDES as f32 * std::f32::consts::TAU;
          verts.push(V3::new(0.5 * a.cos(), y, 0.5 * a.sin()));
        }
      }
      let mut faces: Vec<Vec<usize>> = (0..SIDES)
        .map(|k| {
          let n = (k + 1) % SIDES;
          vec![k, n, SIDES + n, SIDES + k]
        })
        .collect();
      faces.push((0..SIDES).collect());
      faces.push((SIDES..2 * SIDES).collect());
      (verts, faces)
    }
  }
}

fn world_verts(o: &Object) -> (Vec<V3>, Vec<Vec<usize>>) {
  let (verts, faces) = mesh(o.shape);
  let [sx, sy, sz] = o.t.scale;
  let pos = V3::from(o.t.pos);
  let verts = verts.iter().map(|v| pos + V3::new(v.x * sx, v.y * sy, v.z * sz).rotate(o.t.rot));
  (verts.collect(), faces)
}

fn shade(c: Color, k: f32) -> Color {
  let ch = |v: u8| (v as f32 * k).round().clamp(0.0, 255.0) as u8;
  Color::rgba(ch(c.r), ch(c.g), ch(c.b), c.a)
}

/// All camera-facing faces of all objects, far to near, with Lambert shading.
fn meshes(r: &mut dyn Renderer, view: &View, objects: &[Object], lit: bool) {
  let light = V3::new(-0.35, 0.85, 0.55).norm();
  let mut faces = Vec::new();
  for o in objects {
    let (verts, idx) = world_verts(o);
    let middle = V3::from(o.t.pos);
    for face in idx {
      let pts: Vec<V3> = face.iter().map(|&i| verts[i]).collect();
      let center = pts.iter().fold(V3::default(), |a, &p| a + p) * (1.0 / pts.len() as f32);
      let mut normal = (pts[1] - pts[0]).cross(pts[2] - pts[0]).norm();
      if normal.dot(center - middle) < 0.0 {
        normal = -normal;
      }
      if !view.faces(center, normal) {
        continue;
      }
      let Some(screen) = pts.iter().map(|&p| view.project(p)).collect::<Option<Vec<_>>>() else {
        continue;
      };
      let k = if lit { 0.38 + 0.78 * normal.dot(light).max(0.0) } else { 1.0 };
      // Boxes get light edges; a cylinder's facet edges would only add noise.
      let edge = (o.shape == Shape::Cube).then(|| shade(o.color, 1.25).with_opacity(0.55));
      faces.push((view.depth(center), screen, shade(o.color, k), edge));
    }
  }
  faces.sort_by(|a, b| b.0.total_cmp(&a.0));
  for (_, pts, fill, edge) in faces {
    r.fill_polygon(&pts, fill);
    if let Some(edge) = edge {
      for i in 0..pts.len() {
        r.draw_line(pts[i], pts[(i + 1) % pts.len()], edge, 1.0);
      }
    }
  }
}

/// A soft ellipse on the floor under the object.
fn shadow(r: &mut dyn Renderer, view: &View, o: &Object) {
  let [sx, _, sz] = o.t.scale;
  let lift = (o.t.pos[1] * 0.15).max(0.0);
  for (grow, alpha) in [(1.3, 0.14), (0.95, 0.3)] {
    let pts: Option<Vec<Offset>> = (0..32)
      .map(|k| {
        let a = k as f32 / 32.0 * std::f32::consts::TAU;
        let (rx, rz) = ((0.8 * sx + lift) * grow, (0.8 * sz + lift) * grow);
        view.project(V3::new(o.t.pos[0] + rx * a.cos(), 0.0, o.t.pos[2] + rz * a.sin()))
      })
      .collect();
    if let Some(pts) = pts {
      r.fill_polygon(&pts, Color::BLACK.with_opacity(alpha));
    }
  }
}

fn dashed_line(r: &mut dyn Renderer, a: Offset, b: Offset, color: Color) {
  let (dx, dy) = (b.x - a.x, b.y - a.y);
  let len = (dx * dx + dy * dy).sqrt();
  let (dash, period) = (6.0, 10.0);
  let mut t = 0.0;
  while t < len {
    let t1 = (t + dash).min(len);
    let p = |t: f32| Offset::new(a.x + dx * t / len, a.y + dy * t / len);
    r.draw_line(p(t), p(t1), color, 1.6);
    t += period;
  }
}

/// The dashed orange rectangle around the selected object's screen bounds.
fn selection_box(r: &mut dyn Renderer, view: &View, o: &Object) {
  let (verts, _) = world_verts(o);
  let Some(pts) = verts.iter().map(|&v| view.project(v)).collect::<Option<Vec<_>>>() else {
    return;
  };
  let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
  for p in pts {
    (x0, y0, x1, y1) = (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y));
  }
  let (x0, y0, x1, y1) = (x0 - 6.0, y0 - 6.0, x1 + 6.0, y1 + 6.0);
  let orange = Color::hex(0xE87928);
  let corners =
    [Offset::new(x0, y0), Offset::new(x1, y0), Offset::new(x1, y1), Offset::new(x0, y1)];
  for i in 0..4 {
    dashed_line(r, corners[i], corners[(i + 1) % 4], orange);
  }
}

const AXES: [(V3, u32, &str); 3] = [
  (V3::new(1.0, 0.0, 0.0), 0xE57373, "X"),
  (V3::new(0.0, 1.0, 0.0), 0x81C784, "Y"),
  (V3::new(0.0, 0.0, 1.0), 0x64B5F6, "Z"),
];

fn unit(a: Offset, b: Offset) -> Option<Offset> {
  let (dx, dy) = (b.x - a.x, b.y - a.y);
  let len = (dx * dx + dy * dy).sqrt();
  (len > 1e-3).then(|| Offset::new(dx / len, dy / len))
}

/// The active tool's handles on the selected object: arrows (select), arrows and plane
/// handles (move), rings (rotate) or boxed axes (scale).
fn gizmo(
  r: &mut dyn Renderer,
  view: &View,
  o: &Object,
  origin: V3,
  tool: Tool,
  local: bool,
  dist: f32,
) {
  let len = 0.25 * dist;
  let dirs = AXES.map(|(a, _, _)| if local { a.rotate(o.t.rot) } else { a });
  if tool == Tool::Move {
    // A small square in each axis pair's plane, coloured like the third axis.
    let (q0, q1) = (len * 0.12, len * 0.32);
    for (i, j, k) in [(1, 2, 0), (0, 2, 1), (0, 1, 2)] {
      let (a, b) = (dirs[i], dirs[j]);
      let quad = [a * q0 + b * q0, a * q1 + b * q0, a * q1 + b * q1, a * q0 + b * q1];
      if let Some(pts) = quad.iter().map(|&p| view.project(origin + p)).collect::<Option<Vec<_>>>()
      {
        r.fill_polygon(&pts, Color::hex(AXES[k].1).with_opacity(0.45));
      }
    }
  }
  let mut axes: Vec<(V3, Color)> =
    dirs.iter().zip(AXES).map(|(d, (_, c, _))| (*d, Color::hex(c))).collect();
  // Far handles first, so near ones draw on top.
  axes.sort_by(|a, b| view.depth(origin + b.0).total_cmp(&view.depth(origin + a.0)));
  for (dir, color) in axes {
    match tool {
      Tool::Select | Tool::Move | Tool::Scale => {
        let Some((a, b)) = view.segment(origin, origin + dir * len) else { continue };
        r.draw_line(a, b, color, 2.5);
        let Some(d) = unit(a, b) else { continue };
        let n = Offset::new(-d.y, d.x);
        let at = |u: f32, v: f32| Offset::new(b.x + d.x * u + n.x * v, b.y + d.y * u + n.y * v);
        if tool == Tool::Scale {
          r.fill_polygon(&[at(-4.5, -4.5), at(4.5, -4.5), at(4.5, 4.5), at(-4.5, 4.5)], color);
        } else {
          r.fill_polygon(&[at(12.0, 0.0), at(0.0, 5.5), at(0.0, -5.5)], color);
        }
      }
      Tool::Rotate => {
        // The ring lies in the plane perpendicular to the axis.
        let helper =
          if dir.y.abs() < 0.9 { V3::new(0.0, 1.0, 0.0) } else { V3::new(1.0, 0.0, 0.0) };
        let u = dir.cross(helper).norm();
        let v = dir.cross(u);
        let ring: Vec<V3> = (0..=48)
          .map(|k| {
            let a = k as f32 / 48.0 * std::f32::consts::TAU;
            origin + (u * a.cos() + v * a.sin()) * (len * 0.9)
          })
          .collect();
        for w in ring.windows(2) {
          if let Some((a, b)) = view.segment(w[0], w[1]) {
            r.draw_line(a, b, color, 2.0);
          }
        }
      }
    }
  }
  if tool == Tool::Scale
    && let Some(c) = view.project(origin)
  {
    r.fill_rect(Rect::new(c.x - 4.5, c.y - 4.5, 9.0, 9.0), Color::hex(0xD1D5DC), 1.0);
  }
}

/// The orientation gizmo in the top-right corner: world axes seen from the camera.
fn axis_widget(r: &mut dyn Renderer, view: &View, rect: Rect) {
  let c = Offset::new(rect.right() - 58.0, rect.y + 98.0);
  r.fill_circle(c, 31.0, Color::WHITE.with_opacity(0.02));
  r.stroke_circle(c, 31.0, Border::new(Color::hex(0x2E3247), 1.0));
  let mut ends: Vec<(f32, Offset, Color, String, bool)> = Vec::new();
  for (axis, hex, name) in AXES {
    for (sign, positive) in [(1.0, true), (-1.0, false)] {
      let a = axis * sign;
      let s = Offset::new(a.dot(view.right) * 22.0, -a.dot(view.up) * 22.0);
      let color = if positive { Color::hex(hex) } else { Color::hex(0x5B6472) };
      let label = if positive { name.to_string() } else { format!("-{name}") };
      ends.push((a.dot(view.fwd), s, color, label, positive));
    }
  }
  ends.sort_by(|a, b| b.0.total_cmp(&a.0));
  for (_, s, color, label, positive) in ends {
    let tip = Offset::new(c.x + s.x, c.y + s.y);
    r.draw_line(c, tip, color.with_opacity(0.8), if positive { 1.5 } else { 1.0 });
    let paint = TextPaint { color, size: 9.5, bold: positive, ..TextPaint::default() };
    let size = r.measure_text(&label, &paint);
    let at = Offset::new(c.x + s.x * 1.32 - size.width / 2.0, c.y + s.y * 1.32 - size.height / 2.0);
    r.draw_text(at, &label, &paint);
  }
}

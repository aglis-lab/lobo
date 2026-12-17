//! Compact binary codec for [`Frame`] so display-list batches transfer cleanly across
//! Web Worker `postMessage` (`Transferable ArrayBuffer`, no COOP/COEP required) or IPC/FFI.

use std::sync::Arc;

use crate::{
  Border, Color, DEFAULT_TEXT_FONT_FAMILY, DrawCmd, ExternalImage, Frame, ICON_FONT_FAMILY,
  ImageData, ImageFit, Offset, Rect, Size, TextPaint,
};

const MAGIC: &[u8; 4] = b"LBF1";

impl Frame {
  /// Encodes this frame into a compact, self-contained binary buffer suitable for zero-copy
  /// `ArrayBuffer` transfer to a Web Worker or cross-process transport.
  pub fn encode_bytes(&self) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + self.cmds.len() * 32);
    out.extend_from_slice(MAGIC);
    put_u64(&mut out, self.seq);
    put_f32(&mut out, self.size.width);
    put_f32(&mut out, self.size.height);
    put_f32(&mut out, self.scale);
    put_rect(&mut out, self.damage);
    put_u32(&mut out, self.cmds.len() as u32);
    for cmd in &self.cmds {
      encode_cmd(&mut out, cmd);
    }
    out
  }

  /// Decodes a frame previously produced by [`Frame::encode_bytes`].
  pub fn decode_bytes(bytes: &[u8]) -> Option<Frame> {
    let mut cur = Cursor(bytes);
    if cur.take(4)? != MAGIC {
      return None;
    }
    let seq = cur.u64()?;
    let size = Size::new(cur.f32()?, cur.f32()?);
    let scale = cur.f32()?;
    let damage = cur.rect()?;
    let count = cur.u32()? as usize;
    let mut cmds = Vec::with_capacity(count.min(65_536));
    for _ in 0..count {
      cmds.push(decode_cmd(&mut cur)?);
    }
    Some(Frame { size, scale, damage, cmds, seq })
  }
}

fn encode_cmd(out: &mut Vec<u8>, cmd: &DrawCmd) {
  match cmd {
    DrawCmd::Clear(c) => {
      out.push(0);
      put_color(out, *c);
    }
    DrawCmd::FillRect { rect, color, radius } => {
      out.push(1);
      put_rect(out, *rect);
      put_color(out, *color);
      put_f32(out, *radius);
    }
    DrawCmd::StrokeRect { rect, border, radius } => {
      out.push(2);
      put_rect(out, *rect);
      put_border(out, *border);
      put_f32(out, *radius);
    }
    DrawCmd::Line { from, to, color, width } => {
      out.push(3);
      put_offset(out, *from);
      put_offset(out, *to);
      put_color(out, *color);
      put_f32(out, *width);
    }
    DrawCmd::FillCircle { center, radius, color } => {
      out.push(4);
      put_offset(out, *center);
      put_f32(out, *radius);
      put_color(out, *color);
    }
    DrawCmd::StrokeCircle { center, radius, border } => {
      out.push(5);
      put_offset(out, *center);
      put_f32(out, *radius);
      put_border(out, *border);
    }
    DrawCmd::Polygon { points, color } => {
      out.push(6);
      put_u32(out, points.len() as u32);
      for p in points.iter() {
        put_offset(out, *p);
      }
      put_color(out, *color);
    }
    DrawCmd::FillPath { d, origin, scale, color } => {
      out.push(7);
      put_str(out, d);
      put_offset(out, *origin);
      put_f32(out, *scale);
      put_color(out, *color);
    }
    DrawCmd::StrokePath { d, origin, scale, border } => {
      out.push(8);
      put_str(out, d);
      put_offset(out, *origin);
      put_f32(out, *scale);
      put_border(out, *border);
    }
    DrawCmd::Text { origin, text, paint } => {
      out.push(9);
      put_offset(out, *origin);
      put_str(out, text);
      put_color(out, paint.color);
      let fam_tag: u8 = match paint.family {
        None => 0,
        Some(f) if f == ICON_FONT_FAMILY => 1,
        Some(f) if f == DEFAULT_TEXT_FONT_FAMILY => 2,
        Some(_) => 0,
      };
      out.push(fam_tag);
      put_f32(out, paint.size);
      let flags =
        u8::from(paint.bold) | (u8::from(paint.italic) << 1) | (u8::from(paint.underline) << 2);
      out.push(flags);
    }
    DrawCmd::Image { image, rect, fit } => {
      out.push(10);
      put_u64(out, image.id);
      put_u64(out, image.generation);
      put_u32(out, image.width);
      put_u32(out, image.height);
      put_u32(out, image.rgba.len() as u32);
      out.extend_from_slice(&image.rgba);
      put_rect(out, *rect);
      out.push(fit_tag(*fit));
    }
    DrawCmd::External { image, rect, fit } => {
      out.push(16);
      put_u64(out, image.id);
      put_u64(out, image.generation);
      put_u32(out, image.width);
      put_u32(out, image.height);
      put_rect(out, *rect);
      out.push(fit_tag(*fit));
    }
    DrawCmd::PushClip(r) => {
      out.push(11);
      put_rect(out, *r);
    }
    DrawCmd::PushClipRRect { rect, radius } => {
      out.push(12);
      put_rect(out, *rect);
      put_f32(out, *radius);
    }
    DrawCmd::PopClip => out.push(13),
    DrawCmd::PushOpacity(a) => {
      out.push(14);
      put_f32(out, *a);
    }
    DrawCmd::PopOpacity => out.push(15),
  }
}

fn decode_cmd(cur: &mut Cursor<'_>) -> Option<DrawCmd> {
  match cur.u8()? {
    0 => Some(DrawCmd::Clear(cur.color()?)),
    1 => Some(DrawCmd::FillRect { rect: cur.rect()?, color: cur.color()?, radius: cur.f32()? }),
    2 => Some(DrawCmd::StrokeRect { rect: cur.rect()?, border: cur.border()?, radius: cur.f32()? }),
    3 => Some(DrawCmd::Line {
      from: cur.offset()?,
      to: cur.offset()?,
      color: cur.color()?,
      width: cur.f32()?,
    }),
    4 => {
      Some(DrawCmd::FillCircle { center: cur.offset()?, radius: cur.f32()?, color: cur.color()? })
    }
    5 => Some(DrawCmd::StrokeCircle {
      center: cur.offset()?,
      radius: cur.f32()?,
      border: cur.border()?,
    }),
    6 => {
      let n = cur.u32()? as usize;
      let mut pts = Vec::with_capacity(n.min(4096));
      for _ in 0..n {
        pts.push(cur.offset()?);
      }
      Some(DrawCmd::Polygon { points: pts.into(), color: cur.color()? })
    }
    7 => Some(DrawCmd::FillPath {
      d: Arc::from(cur.str()?),
      origin: cur.offset()?,
      scale: cur.f32()?,
      color: cur.color()?,
    }),
    8 => Some(DrawCmd::StrokePath {
      d: Arc::from(cur.str()?),
      origin: cur.offset()?,
      scale: cur.f32()?,
      border: cur.border()?,
    }),
    9 => {
      let origin = cur.offset()?;
      let text: Arc<str> = Arc::from(cur.str()?);
      let color = cur.color()?;
      let family = match cur.u8()? {
        1 => Some(ICON_FONT_FAMILY),
        2 => Some(DEFAULT_TEXT_FONT_FAMILY),
        _ => None,
      };
      let size = cur.f32()?;
      let flags = cur.u8()?;
      Some(DrawCmd::Text {
        origin,
        text,
        paint: TextPaint {
          color,
          family,
          size,
          bold: (flags & 1) != 0,
          italic: (flags & 2) != 0,
          underline: (flags & 4) != 0,
        },
      })
    }
    10 => {
      let id = cur.u64()?;
      let generation = cur.u64()?;
      let width = cur.u32()?;
      let height = cur.u32()?;
      let len = cur.u32()? as usize;
      let rgba: Arc<[u8]> = Arc::from(cur.take(len)?);
      let rect = cur.rect()?;
      let fit = fit_from_tag(cur.u8()?);
      Some(DrawCmd::Image { image: ImageData { id, generation, width, height, rgba }, rect, fit })
    }
    11 => Some(DrawCmd::PushClip(cur.rect()?)),
    12 => Some(DrawCmd::PushClipRRect { rect: cur.rect()?, radius: cur.f32()? }),
    13 => Some(DrawCmd::PopClip),
    14 => Some(DrawCmd::PushOpacity(cur.f32()?)),
    15 => Some(DrawCmd::PopOpacity),
    16 => {
      let (id, generation) = (cur.u64()?, cur.u64()?);
      let (width, height) = (cur.u32()?, cur.u32()?);
      let image = ExternalImage { id, generation, width, height };
      Some(DrawCmd::External { image, rect: cur.rect()?, fit: fit_from_tag(cur.u8()?) })
    }
    _ => None,
  }
}

fn fit_tag(fit: ImageFit) -> u8 {
  match fit {
    ImageFit::Contain => 0,
    ImageFit::Cover => 1,
    ImageFit::Fill => 2,
    ImageFit::ScaleDown => 3,
    ImageFit::None => 4,
  }
}

fn fit_from_tag(tag: u8) -> ImageFit {
  match tag {
    0 => ImageFit::Contain,
    1 => ImageFit::Cover,
    2 => ImageFit::Fill,
    3 => ImageFit::ScaleDown,
    _ => ImageFit::None,
  }
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
  out.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, v: u64) {
  out.extend_from_slice(&v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f32) {
  out.extend_from_slice(&v.to_le_bytes());
}
fn put_offset(out: &mut Vec<u8>, o: Offset) {
  put_f32(out, o.x);
  put_f32(out, o.y);
}
fn put_rect(out: &mut Vec<u8>, r: Rect) {
  put_f32(out, r.x);
  put_f32(out, r.y);
  put_f32(out, r.width);
  put_f32(out, r.height);
}
fn put_color(out: &mut Vec<u8>, c: Color) {
  out.extend_from_slice(&[c.r, c.g, c.b, c.a]);
}
fn put_border(out: &mut Vec<u8>, b: Border) {
  put_color(out, b.color);
  put_f32(out, b.width);
}
fn put_str(out: &mut Vec<u8>, s: &str) {
  put_u32(out, s.len() as u32);
  out.extend_from_slice(s.as_bytes());
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
  fn take(&mut self, n: usize) -> Option<&'a [u8]> {
    if self.0.len() < n {
      return None;
    }
    let (head, tail) = self.0.split_at(n);
    self.0 = tail;
    Some(head)
  }
  fn u8(&mut self) -> Option<u8> {
    Some(self.take(1)?[0])
  }
  fn u32(&mut self) -> Option<u32> {
    Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
  }
  fn u64(&mut self) -> Option<u64> {
    Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
  }
  fn f32(&mut self) -> Option<f32> {
    Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
  }
  fn offset(&mut self) -> Option<Offset> {
    Some(Offset::new(self.f32()?, self.f32()?))
  }
  fn rect(&mut self) -> Option<Rect> {
    Some(Rect::new(self.f32()?, self.f32()?, self.f32()?, self.f32()?))
  }
  fn color(&mut self) -> Option<Color> {
    let b = self.take(4)?;
    Some(Color::rgba(b[0], b[1], b[2], b[3]))
  }
  fn border(&mut self) -> Option<Border> {
    Some(Border { color: self.color()?, width: self.f32()? })
  }
  fn str(&mut self) -> Option<&'a str> {
    let n = self.u32()? as usize;
    std::str::from_utf8(self.take(n)?).ok()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn frame_binary_codec_round_trips_all_draw_commands() {
    let first = ImageData::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
    let img = first.next_frame(2, 1, vec![0, 0, 255, 255, 0, 255, 0, 255]).unwrap();
    let frame = Frame {
      size: Size::new(800.0, 600.0),
      scale: 2.0,
      damage: Rect::new(0.0, 0.0, 800.0, 600.0),
      seq: 42,
      cmds: vec![
        DrawCmd::Clear(Color::WHITE),
        DrawCmd::FillRect {
          rect: Rect::new(10.0, 20.0, 30.0, 40.0),
          color: Color::RED,
          radius: 6.0,
        },
        DrawCmd::Text {
          origin: Offset::new(5.0, 10.0),
          text: Arc::from("Hello 世界"),
          paint: TextPaint {
            color: Color::BLACK,
            family: Some(DEFAULT_TEXT_FONT_FAMILY),
            size: 16.0,
            bold: true,
            italic: false,
            underline: true,
          },
        },
        DrawCmd::Image { image: img, rect: Rect::new(0.0, 0.0, 20.0, 10.0), fit: ImageFit::Cover },
        DrawCmd::External {
          image: ExternalImage::new(640, 360).next_frame(800, 450),
          rect: Rect::new(0.0, 0.0, 80.0, 45.0),
          fit: ImageFit::Contain,
        },
        DrawCmd::PushClipRRect { rect: Rect::new(0.0, 0.0, 50.0, 50.0), radius: 8.0 },
        DrawCmd::PushOpacity(0.5),
        DrawCmd::PopOpacity,
        DrawCmd::PopClip,
      ],
    };
    let encoded = frame.encode_bytes();
    let decoded = Frame::decode_bytes(&encoded).expect("valid frame bytes");
    assert_eq!(frame, decoded);
  }
}

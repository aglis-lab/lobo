#!/usr/bin/env python3
"""Generates a compact, MIT-licensed geometric sans-serif TrueType font (`Lobo Sans`)
for browser (`wasm32`) and headless environments where OS fonts are unavailable.

Writes `renderer/assets/default_sans.ttf` (~15 KB) with no external dependencies.
"""

import math
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT_PATH = ROOT / "renderer" / "assets" / "default_sans.ttf"

UNITS_PER_EM = 1000
ASCENT = 820
DESCENT = -220
CAP_H = 700
X_H = 510
STROKE = 68.0


def stroke_polyline(pts, half_w=STROKE / 2.0):
  """Turns an open polyline into a clean clockwise closed TrueType contour."""
  if len(pts) < 2:
    return []
  left = []
  right = []
  n = len(pts)
  for i in range(n):
    x, y = pts[i]
    if i == 0:
      dx, dy = pts[1][0] - x, pts[1][1] - y
    elif i == n - 1:
      dx, dy = x - pts[i - 1][0], y - pts[i - 1][1]
    else:
      dx1, dy1 = x - pts[i - 1][0], y - pts[i - 1][1]
      l1 = math.hypot(dx1, dy1) or 1.0
      dx2, dy2 = pts[i + 1][0] - x, pts[i + 1][1] - y
      l2 = math.hypot(dx2, dy2) or 1.0
      dx, dy = dx1 / l1 + dx2 / l2, dy1 / l1 + dy2 / l2
    length = math.hypot(dx, dy) or 1.0
    nx, ny = -dy / length, dx / length
    left.append((round(x + nx * half_w), round(y + ny * half_w)))
    right.append((round(x - nx * half_w), round(y - ny * half_w)))
  contour = left + list(reversed(right))
  return ensure_winding(contour, clockwise=True)


def circle_contour(cx, cy, r, steps=12, clockwise=True):
  pts = []
  for i in range(steps):
    ang = 2.0 * math.pi * i / steps
    pts.append((round(cx + math.cos(ang) * r), round(cy + math.sin(ang) * r)))
  return ensure_winding(pts, clockwise=clockwise)


def rect_contour(x0, y0, x1, y1, clockwise=True):
  pts = [(round(x0), round(y0)), (round(x0), round(y1)), (round(x1), round(y1)), (round(x1), round(y0))]
  return ensure_winding(pts, clockwise=clockwise)


def ring_contours(cx, cy, rx, ry, thickness=STROKE, steps=16):
  outer = []
  inner = []
  irx = max(rx - thickness, 10)
  iry = max(ry - thickness, 10)
  for i in range(steps):
    ang = 2.0 * math.pi * i / steps
    outer.append((round(cx + math.cos(ang) * rx), round(cy + math.sin(ang) * ry)))
    inner.append((round(cx + math.cos(ang) * irx), round(cy + math.sin(ang) * iry)))
  return [ensure_winding(outer, clockwise=True), ensure_winding(inner, clockwise=False)]


def arc_pts(cx, cy, rx, ry, deg_start, deg_end, steps=10):
  pts = []
  for i in range(steps + 1):
    ang = math.radians(deg_start + (deg_end - deg_start) * i / steps)
    pts.append((cx + math.cos(ang) * rx, cy + math.sin(ang) * ry))
  return pts


def signed_area(pts):
  area = 0.0
  n = len(pts)
  for i in range(n):
    x1, y1 = pts[i]
    x2, y2 = pts[(i + 1) % n]
    area += (x1 * y2) - (x2 * y1)
  return area * 0.5


def ensure_winding(pts, clockwise=True):
  # In TrueType (y-up), clockwise contours have negative signed area (solid fill),
  # counter-clockwise have positive signed area (hole).
  a = signed_area(pts)
  if clockwise and a > 0:
    pts = list(reversed(pts))
  elif not clockwise and a < 0:
    pts = list(reversed(pts))
  return pts


def build_glyph_shapes():
  """Returns dict: codepoint -> (advance_width, list_of_contours)."""
  g = {}
  S = stroke_polyline
  R = rect_contour
  C = circle_contour
  O = ring_contours

  # .notdef (index 0 handled separately)
  g[0x20] = (280, [])  # space

  # Punctuation & symbols
  g[ord("!")] = (280, [R(106, 200, 174, 700), C(140, 56, 44)])
  g[ord('"')] = (380, [R(90, 480, 152, 700), R(228, 480, 290, 700)])
  g[ord("#")] = (560, [S([(170, 40), (240, 680)]), S([(350, 40), (420, 680)]),
                       S([(70, 240), (500, 240)]), S([(90, 460), (520, 460)])])
  g[ord("$")] = (540, [S([(270, -40), (270, 760)]),
                       S(arc_pts(270, 520, 150, 130, 20, 260, 10) + arc_pts(270, 210, 160, 140, 90, -160, 10))])
  g[ord("%")] = (740, O(190, 560, 110, 110, 56) + O(550, 140, 110, 110, 56) + [S([(150, 20), (590, 680)])])
  g[ord("&")] = (640, [S([(540, 30), (190, 460), (190, 580), (270, 660), (370, 660),
                          (430, 580), (390, 470), (140, 260), (130, 120), (240, 30), (400, 50), (520, 260)])])
  g[ord("'")] = (220, [R(78, 480, 142, 700)])
  g[ord("(")] = (320, [S(arc_pts(270, 320, 150, 430, 125, 235, 10))])
  g[ord(")")] = (320, [S(arc_pts(50, 320, 150, 430, -55, 55, 10))])
  g[ord("*")] = (440, [S([(220, 430), (220, 690)]), S([(110, 495), (330, 625)]), S([(330, 495), (110, 625)])])
  g[ord("+")] = (540, [S([(270, 140), (270, 520)]), S([(80, 330), (460, 330)])])
  g[ord(",")] = (260, [S([(150, 110), (105, -70)])])
  g[ord("-")] = (340, [S([(60, 300), (280, 300)])])
  g[ord(".")] = (260, [C(130, 48, 46)])
  g[ord("/")] = (360, [S([(70, -40), (290, 720)])])
  g[ord(":")] = (260, [C(130, 420, 44), C(130, 48, 44)])
  g[ord(";")] = (260, [C(130, 420, 44), S([(148, 110), (100, -70)])])
  g[ord("<")] = (540, [S([(440, 510), (100, 330), (440, 150)])])
  g[ord("=")] = (540, [S([(80, 410), (460, 410)]), S([(80, 230), (460, 230)])])
  g[ord(">")] = (540, [S([(100, 510), (440, 330), (100, 150)])])
  g[ord("?")] = (500, [S(arc_pts(250, 540, 145, 140, 175, -60, 10) + [(250, 330), (250, 200)]), C(250, 50, 44)])
  g[ord("@")] = (820, [S(arc_pts(410, 340, 310, 320, -35, 310, 16)),
                       *O(410, 340, 145, 155, 56)])
  g[ord("[")] = (300, [S([(240, 720), (105, 720), (105, -100), (240, -100)])])
  g[ord("\\")] = (360, [S([(70, 720), (290, -40)])])
  g[ord("]")] = (300, [S([(60, 720), (195, 720), (195, -100), (60, -100)])])
  g[ord("^")] = (480, [S([(90, 440), (240, 700), (390, 440)])])
  g[ord("_")] = (500, [S([(20, -90), (480, -90)])])
  g[ord("`")] = (300, [S([(110, 720), (200, 580)])])
  g[ord("{")] = (340, [S([(270, 720), (185, 690), (165, 390), (85, 310), (165, 230), (185, -70), (270, -100)])])
  g[ord("|")] = (260, [R(98, -120, 162, 740)])
  g[ord("}")] = (340, [S([(70, 720), (155, 690), (175, 390), (255, 310), (175, 230), (155, -70), (70, -100)])])
  g[ord("~")] = (540, [S([(70, 310), (170, 390), (370, 250), (470, 330)])])

  # Digits 0-9
  g[ord("0")] = (560, O(280, 350, 215, 345))
  g[ord("1")] = (520, [S([(130, 540), (280, 680), (280, 20)]), S([(120, 34), (420, 34)])])
  g[ord("2")] = (560, [S(arc_pts(275, 515, 175, 165, 170, -25, 10) + [(95, 34), (470, 34)])])
  g[ord("3")] = (560, [S(arc_pts(265, 520, 170, 155, 160, -85, 10)),
                       S(arc_pts(270, 200, 185, 175, 95, -165, 10))])
  g[ord("4")] = (560, [S([(380, 20), (380, 670), (85, 220), (485, 220)])])
  g[ord("5")] = (560, [S([(450, 666), (140, 666), (125, 385)] + arc_pts(275, 215, 185, 185, 125, -155, 10))])
  g[ord("6")] = (560, [S(arc_pts(290, 380, 185, 290, 50, 200, 10))] + O(280, 225, 185, 195))
  g[ord("7")] = (540, [S([(80, 666), (465, 666), (205, 15)])])
  g[ord("8")] = (560, O(280, 515, 165, 160) + O(280, 200, 190, 180))
  g[ord("9")] = (560, O(275, 470, 180, 190) + [S(arc_pts(265, 315, 185, 290, 10, -135, 10))])

  # Uppercase A-Z
  g[ord("A")] = (640, [S([(75, 15), (320, 685), (565, 15)]), S([(165, 240), (475, 240)])])
  g[ord("B")] = (600, [S([(115, 34), (115, 666), (330, 666)] + arc_pts(330, 510, 150, 156, 90, -90, 8) + [(115, 354)]),
                       S([(330, 354)] + arc_pts(340, 194, 165, 160, 90, -90, 8) + [(115, 34)])])
  g[ord("C")] = (640, [S(arc_pts(350, 350, 245, 320, 42, 318, 14))])
  g[ord("D")] = (660, [S([(115, 34), (115, 666), (300, 666)] + arc_pts(300, 350, 265, 316, 90, -90, 12) + [(115, 34)])])
  g[ord("E")] = (560, [S([(480, 666), (115, 666), (115, 34), (485, 34)]), S([(115, 360), (445, 360)])])
  g[ord("F")] = (540, [S([(470, 666), (115, 666), (115, 15)]), S([(115, 360), (425, 360)])])
  g[ord("G")] = (680, [S(arc_pts(365, 350, 255, 320, 42, 355, 15) + [(610, 340), (380, 340)])])
  g[ord("H")] = (660, [S([(115, 15), (115, 685)]), S([(545, 15), (545, 685)]), S([(115, 360), (545, 360)])])
  g[ord("I")] = (280, [R(106, 15, 174, 685)])
  g[ord("J")] = (480, [S([(365, 685), (365, 200)] + arc_pts(225, 200, 140, 170, 0, -170, 8))])
  g[ord("K")] = (620, [S([(115, 15), (115, 685)]), S([(535, 685), (125, 320)]), S([(230, 415), (545, 15)])])
  g[ord("L")] = (520, [S([(115, 685), (115, 34), (465, 34)])])
  g[ord("M")] = (780, [S([(105, 15), (105, 685), (390, 160), (675, 685), (675, 15)])])
  g[ord("N")] = (680, [S([(115, 15), (115, 685), (565, 15), (565, 685)])])
  g[ord("O")] = (700, O(350, 350, 275, 345))
  g[ord("P")] = (580, [S([(115, 15), (115, 666), (335, 666)] + arc_pts(335, 495, 165, 171, 90, -90, 10) + [(115, 324)])])
  g[ord("Q")] = (700, O(350, 350, 275, 345) + [S([(430, 180), (645, -35)])])
  g[ord("R")] = (600, [S([(115, 15), (115, 666), (335, 666)] + arc_pts(335, 500, 165, 166, 90, -90, 10) + [(115, 334)]),
                       S([(345, 334), (535, 15)])])
  g[ord("S")] = (580, [S(arc_pts(290, 515, 185, 155, 25, 255, 10) + arc_pts(290, 195, 195, 165, 85, -165, 10))])
  g[ord("T")] = (580, [S([(50, 666), (530, 666)]), S([(290, 666), (290, 15)])])
  g[ord("U")] = (660, [S([(115, 685), (115, 240)] + arc_pts(330, 240, 215, 210, 180, 360, 10) + [(545, 685)])])
  g[ord("V")] = (620, [S([(70, 685), (310, 25), (550, 685)])])
  g[ord("W")] = (880, [S([(65, 685), (225, 25), (440, 530), (655, 25), (815, 685)])])
  g[ord("X")] = (600, [S([(85, 685), (515, 15)]), S([(515, 685), (85, 15)])])
  g[ord("Y")] = (600, [S([(75, 685), (300, 335), (525, 685)]), S([(300, 335), (300, 15)])])
  g[ord("Z")] = (580, [S([(85, 666), (505, 666), (85, 34), (510, 34)])])

  # Lowercase a-z
  g[ord("a")] = (540, [S(arc_pts(265, 380, 165, 120, 165, 0, 8) + [(430, 15)]),
                       S([(430, 275), (220, 260)] + arc_pts(225, 145, 130, 115, 95, 340, 10))])
  g[ord("b")] = (560, [S([(105, 720), (105, 15)])] + O(295, 255, 195, 245))
  g[ord("c")] = (510, [S(arc_pts(280, 255, 190, 225, 42, 318, 12))])
  g[ord("d")] = (560, [S([(455, 720), (455, 15)])] + O(265, 255, 195, 245))
  g[ord("e")] = (540, [S([(95, 265), (455, 265)] + arc_pts(275, 255, 180, 225, 0, 325, 14))])
  g[ord("f")] = (340, [S(arc_pts(270, 595, 105, 115, 85, 180, 6) + [(165, 15)]), S([(60, 475), (310, 475)])])
  g[ord("g")] = (560, O(265, 265, 190, 230) + [S([(455, 480), (455, -25)] + arc_pts(270, -25, 185, 155, 0, -155, 8))])
  g[ord("h")] = (540, [S([(105, 720), (105, 15)]),
                       S([(105, 310)] + arc_pts(275, 310, 165, 165, 180, 0, 8) + [(440, 15)])])
  g[ord("i")] = (240, [R(88, 15, 152, 495), C(120, 645, 44)])
  g[ord("j")] = (250, [S([(145, 495), (145, -30)] + arc_pts(55, -30, 90, 140, 0, -125, 6)), C(145, 645, 44)])
  g[ord("k")] = (510, [S([(105, 720), (105, 15)]), S([(435, 485), (115, 225)]), S([(210, 300), (455, 15)])])
  g[ord("l")] = (240, [R(88, 15, 152, 720)])
  g[ord("m")] = (800, [S([(100, 495), (100, 15)]),
                       S([(100, 335)] + arc_pts(250, 335, 150, 145, 180, 0, 8) + [(400, 15)]),
                       S([(400, 335)] + arc_pts(550, 335, 150, 145, 180, 0, 8) + [(700, 15)])])
  g[ord("n")] = (540, [S([(105, 495), (105, 15)]),
                       S([(105, 330)] + arc_pts(275, 330, 165, 150, 180, 0, 8) + [(440, 15)])])
  g[ord("o")] = (560, O(280, 255, 210, 245))
  g[ord("p")] = (560, [S([(105, 495), (105, -200)])] + O(295, 255, 195, 245))
  g[ord("q")] = (560, [S([(455, 495), (455, -200)])] + O(265, 255, 195, 245))
  g[ord("r")] = (350, [S([(105, 495), (105, 15)]), S([(105, 345)] + arc_pts(245, 345, 140, 135, 180, 75, 6))])
  g[ord("s")] = (490, [S(arc_pts(245, 375, 150, 105, 25, 255, 8) + arc_pts(245, 145, 160, 115, 85, -165, 8))])
  g[ord("t")] = (350, [S([(165, 645), (165, 145)] + arc_pts(255, 145, 90, 115, 180, 285, 6)), S([(55, 475), (305, 475)])])
  g[ord("u")] = (540, [S([(105, 495), (105, 185)] + arc_pts(270, 185, 165, 155, 180, 360, 8) + [(435, 495)]),
                       S([(435, 495), (435, 15)])])
  g[ord("v")] = (510, [S([(65, 495), (255, 25), (445, 495)])])
  g[ord("w")] = (740, [S([(60, 495), (195, 25), (370, 405), (545, 25), (680, 495)])])
  g[ord("x")] = (500, [S([(80, 495), (420, 15)]), S([(420, 495), (80, 15)])])
  g[ord("y")] = (510, [S([(70, 495), (255, 35)]), S([(440, 495), (165, -200)])])
  g[ord("z")] = (490, [S([(80, 475), (415, 475), (80, 34), (420, 34)])])

  # Common UI symbols
  g[0x2013] = (500, [S([(50, 300), (450, 300)])])  # en-dash
  g[0x2014] = (760, [S([(40, 300), (720, 300)])])  # em-dash
  g[0x2018] = (240, [S([(140, 680), (95, 520)])])
  g[0x2019] = (240, [S([(100, 680), (145, 520)])])
  g[0x201C] = (400, [S([(140, 680), (95, 520)]), S([(290, 680), (245, 520)])])
  g[0x201D] = (400, [S([(100, 680), (145, 520)]), S([(250, 680), (295, 520)])])
  g[0x2022] = (420, [C(210, 330, 100)])  # bullet
  g[0x2026] = (720, [C(130, 48, 46), C(360, 48, 46), C(590, 48, 46)])  # ellipsis
  g[0x00D7] = (540, [S([(110, 500), (430, 180)]), S([(430, 500), (110, 180)])])  # ×
  g[0x2713] = (640, [S([(85, 310), (245, 110), (555, 620)])])  # ✓
  return g


def encode_glyf_entry(contours):
  if not contours:
    return b"", (0, 0, 0, 0)
  all_pts = [p for c in contours for p in c]
  xmin = min(p[0] for p in all_pts)
  ymin = min(p[1] for p in all_pts)
  xmax = max(p[0] for p in all_pts)
  ymax = max(p[1] for p in all_pts)

  end_pts = []
  idx = 0
  for c in contours:
    idx += len(c)
    end_pts.append(idx - 1)

  # Simple glyph header: numberOfContours, xMin, yMin, xMax, yMax
  out = bytearray(struct.pack(">hhhhh", len(contours), xmin, ymin, xmax, ymax))
  for e in end_pts:
    out += struct.pack(">H", e)
  out += struct.pack(">H", 0)  # instructionLength = 0

  # Flags: on-curve (0x01), 16-bit deltas (no short flags)
  out += bytes([0x01] * len(all_pts))

  # X deltas
  prev_x = 0
  for x, _ in all_pts:
    out += struct.pack(">h", x - prev_x)
    prev_x = x
  # Y deltas
  prev_y = 0
  for _, y in all_pts:
    out += struct.pack(">h", y - prev_y)
    prev_y = y

  while len(out) % 4 != 0:
    out.append(0)
  return bytes(out), (xmin, ymin, xmax, ymax)


def build_cmap_format4(cp_to_gid):
  # Build contiguous segments
  cps = sorted(cp_to_gid.keys())
  segs = []
  start = cps[0]
  prev = cps[0]
  for cp in cps[1:]:
    if cp == prev + 1 and cp_to_gid[cp] == cp_to_gid[prev] + 1:
      prev = cp
    else:
      segs.append((start, prev, (cp_to_gid[start] - start) & 0xFFFF))
      start = cp
      prev = cp
  segs.append((start, prev, (cp_to_gid[start] - start) & 0xFFFF))
  segs.append((0xFFFF, 0xFFFF, 1))

  seg_count = len(segs)
  seg_count_x2 = seg_count * 2
  search_range = 2 * (1 << (seg_count.bit_length() - 1))
  entry_selector = (search_range // 2).bit_length() - 1
  range_shift = seg_count_x2 - search_range

  sub = bytearray()
  sub += struct.pack(">HHHHHHH", 4, 0, 0, seg_count_x2, search_range, entry_selector, range_shift)
  for _, end, _ in segs:
    sub += struct.pack(">H", end)
  sub += struct.pack(">H", 0)  # reservedPad
  for st, _, _ in segs:
    sub += struct.pack(">H", st)
  for _, _, delta in segs:
    sub += struct.pack(">H", delta)
  for _ in segs:
    sub += struct.pack(">H", 0)  # idRangeOffset = 0
  struct.pack_into(">H", sub, 2, len(sub))

  # cmap header: version 0, numTables 2 (platform 0 enc 3 + platform 3 enc 1)
  header = struct.pack(">HH", 0, 2)
  offset = 4 + 2 * 8
  rec0 = struct.pack(">HHL", 0, 3, offset)
  rec1 = struct.pack(">HHL", 3, 1, offset)
  return header + rec0 + rec1 + bytes(sub)


def build_name_table():
  strings = [
    (0, "MIT License (Lobo UI)"),
    (1, "Lobo Sans"),
    (2, "Regular"),
    (3, "LoboSans-Regular"),
    (4, "Lobo Sans"),
    (5, "Version 1.0"),
    (6, "LoboSans-Regular"),
  ]
  records = []
  storage = bytearray()
  for plat, enc, lang in [(3, 1, 0x0409), (1, 0, 0)]:
    for name_id, text in strings:
      raw = text.encode("utf-16-be") if plat == 3 else text.encode("ascii")
      records.append((plat, enc, lang, name_id, len(raw), len(storage)))
      storage += raw
  records.sort(key=lambda r: (r[0], r[1], r[2], r[3]))
  string_offset = 6 + len(records) * 12
  out = bytearray(struct.pack(">HHH", 0, len(records), string_offset))
  for r in records:
    out += struct.pack(">HHHHHH", *r)
  out += storage
  return bytes(out)


def checksum(data):
  padded = data + b"\x00" * ((4 - len(data) % 4) % 4)
  total = 0
  for i in range(0, len(padded), 4):
    total = (total + struct.unpack(">I", padded[i : i + 4])[0]) & 0xFFFFFFFF
  return total


def write_ttf(out_path: Path):
  shapes = build_glyph_shapes()
  # Build glyph list: index 0 = .notdef
  notdef = (520, [rect_contour(80, 0, 440, 700, True), rect_contour(140, 60, 380, 640, False)])
  glyphs = [notdef]
  cp_to_gid = {}
  for cp in sorted(shapes.keys()):
    cp_to_gid[cp] = len(glyphs)
    glyphs.append(shapes[cp])

  glyf = bytearray()
  loca = bytearray()
  hmtx = bytearray()
  g_xmin, g_ymin, g_xmax, g_ymax = 0, 0, 0, 0
  max_pts = 0
  max_contours = 0
  max_adv = 0

  for adv, contours in glyphs:
    loca += struct.pack(">I", len(glyf))
    blob, (x0, y0, x1, y1) = encode_glyf_entry(contours)
    glyf += blob
    lsb = x0 if contours else 0
    hmtx += struct.pack(">Hh", adv, lsb)
    max_adv = max(max_adv, adv)
    if contours:
      g_xmin = min(g_xmin, x0)
      g_ymin = min(g_ymin, y0)
      g_xmax = max(g_xmax, x1)
      g_ymax = max(g_ymax, y1)
      max_pts = max(max_pts, sum(len(c) for c in contours))
      max_contours = max(max_contours, len(contours))
  loca += struct.pack(">I", len(glyf))

  num_glyphs = len(glyphs)

  head = bytearray(struct.pack(
    ">IIIIHHQQhhhhHHhhh",
    0x00010000,  # version
    0x00010000,  # fontRevision
    0,  # checkSumAdjustment (filled later)
    0x5F0F3CF5,  # magicNumber
    0x000B,  # flags
    UNITS_PER_EM,
    0,  # created
    0,  # modified
    g_xmin, g_ymin, g_xmax, g_ymax,
    0,  # macStyle
    8,  # lowestRecPPEM
    2,  # fontDirectionHint
    1,  # indexToLocFormat = long (32-bit)
    0,  # glyphDataFormat
  ))

  hhea = struct.pack(
    ">IhhhHhhhhhhhhhhhH",
    0x00010000,
    ASCENT,
    DESCENT,
    0,  # lineGap
    max_adv,
    g_xmin,
    0,
    g_xmax,
    1, 0, 0,  # caret
    0, 0, 0, 0,  # reserved
    0,  # metricDataFormat
    num_glyphs,
  )

  maxp = struct.pack(
    ">IHHHHHHHHHHHHHH",
    0x00010000,
    num_glyphs,
    max_pts,
    max_contours,
    0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0,
  )

  os2 = struct.pack(
    ">HhHHh" "hhhhhhhhhhh" "10B" "IIII" "4s" "HHH" "hhh" "HH" "II" "hhHHH",
    4,  # version
    520,  # xAvgCharWidth
    400,  # usWeightClass (Regular)
    5,  # usWidthClass (Normal)
    0,  # fsType (installable)
    650, 600, 0, 75,  # subscript
    650, 600, 0, 350,  # superscript
    50, 300,  # strikeout
    0,  # sFamilyClass
    2, 11, 5, 3, 2, 2, 2, 2, 2, 4,  # PANOSE sans-serif
    0x00000001, 0x00000000, 0, 0,  # ulUnicodeRange
    b"LOBO",  # achVendID
    0x0040 | 0x0080,  # fsSelection: REGULAR | USE_TYPO_METRICS
    0x0020,  # usFirstCharIndex
    0x2713,  # usLastCharIndex
    ASCENT, DESCENT, 0,  # sTypo*
    ASCENT, abs(DESCENT),  # usWinAscent / Descent
    0x00000001, 0,  # ulCodePageRange
    X_H, CAP_H, 0, 0x20, 2,
  )

  post = struct.pack(">IihhIIIII", 0x00030000, 0, -100, 50, 0, 0, 0, 0, 0)
  cmap = build_cmap_format4(cp_to_gid)
  name = build_name_table()

  tables = {
    b"OS/2": os2,
    b"cmap": cmap,
    b"glyf": bytes(glyf),
    b"head": bytes(head),
    b"hhea": hhea,
    b"hmtx": bytes(hmtx),
    b"loca": bytes(loca),
    b"maxp": maxp,
    b"name": name,
    b"post": post,
  }

  tags = sorted(tables.keys())
  n_tables = len(tags)
  entry_selector = n_tables.bit_length() - 1
  search_range = (1 << entry_selector) * 16
  range_shift = n_tables * 16 - search_range

  sfnt = bytearray(struct.pack(">IHHHH", 0x00010000, n_tables, search_range, entry_selector, range_shift))
  data_offset = 12 + n_tables * 16
  body = bytearray()
  head_offset = 0

  for tag in tags:
    raw = tables[tag]
    off = data_offset + len(body)
    if tag == b"head":
      head_offset = off
    sfnt += struct.pack(">4sIII", tag, checksum(raw), off, len(raw))
    body += raw
    while len(body) % 4 != 0:
      body.append(0)

  full = sfnt + body
  adj = (0xB1B0AFBA - checksum(bytes(full))) & 0xFFFFFFFF
  struct.pack_into(">I", full, head_offset + 8, adj)

  out_path.parent.mkdir(parents=True, exist_ok=True)
  out_path.write_bytes(bytes(full))
  print(f"Wrote {out_path} ({len(full)} bytes, {num_glyphs} glyphs)")


if __name__ == "__main__":
  write_ttf(OUT_PATH)

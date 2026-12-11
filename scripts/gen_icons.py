#!/usr/bin/env python3
"""Generates lobo's `Icons` table and the bundled icon font from a Lucide release.

    npm pack lucide-static && tar xzf lucide-static-*.tgz      # -> ./package
    pip install fonttools
    python3 scripts/gen_icons.py package                      # writes the two files below
    python3 scripts/gen_icons.py package --path search        # prints a path icon literal

Writes `src/material/icons.rs` and `renderer/assets/lucide.ttf` (the font subset to the icons
in `ICONS`, so it stays small). Any other Lucide icon can be used as a path icon via `--path`.
"""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# lobo name -> Lucide name. `FILLED` entries become filled path icons: Lucide has no filled
# variants, so filling the outline stands in for Material's filled icons.
ICONS = [
  ("ADD", "plus"), ("REMOVE", "minus"), ("MENU", "menu"), ("SEARCH", "search"),
  ("CLOSE", "x"), ("CHECK", "check"), ("ARROW_BACK", "arrow-left"),
  ("ARROW_FORWARD", "arrow-right"), ("ARROW_UPWARD", "arrow-up"),
  ("ARROW_DOWNWARD", "arrow-down"), ("CHEVRON_LEFT", "chevron-left"),
  ("CHEVRON_RIGHT", "chevron-right"), ("EXPAND_MORE", "chevron-down"),
  ("EXPAND_LESS", "chevron-up"), ("MORE_VERT", "ellipsis-vertical"),
  ("MORE_HORIZ", "ellipsis"), ("HOME", "house"), ("SETTINGS", "settings"),
  ("FAVORITE", "heart"), ("FAVORITE_BORDER", "heart"), ("STAR", "star"),
  ("STAR_BORDER", "star"), ("PERSON", "user"), ("MAIL", "mail"), ("INBOX", "inbox"),
  ("SEND", "send"), ("EDIT", "pencil"), ("DELETE", "trash-2"), ("SHARE", "share-2"),
  ("INFO", "info"), ("WARNING", "triangle-alert"), ("ERROR", "circle-x"),
  ("HELP", "circle-question-mark"), ("NOTIFICATIONS", "bell"),
  ("CALENDAR_TODAY", "calendar"), ("SCHEDULE", "clock"), ("PHONE", "phone"),
  ("IMAGE", "image"), ("FOLDER", "folder"), ("FOLDER_OPEN", "folder-open"),
  ("ATTACH_FILE", "paperclip"), ("DOWNLOAD", "download"), ("UPLOAD", "upload"),
  ("REFRESH", "refresh-cw"), ("FILTER_LIST", "list-filter"), ("FILTER", "funnel"),
  ("SORT", "arrow-up-down"), ("LIST", "list"), ("GRID_VIEW", "layout-grid"),
  ("GRID", "grid-3x3"), ("DASHBOARD", "layout-dashboard"), ("PLAY_ARROW", "play"),
  ("PAUSE", "pause"), ("STOP", "square"), ("BOOKMARK", "bookmark"), ("EXPLORE", "compass"),
  ("LABEL", "tag"), ("ARCHIVE", "archive"), ("LOCK", "lock"), ("VISIBILITY", "eye"),
  ("VISIBILITY_OFF", "eye-off"), ("LOCATION_ON", "map-pin"),
  ("SHOPPING_CART", "shopping-cart"), ("LOGOUT", "log-out"), ("PALETTE", "palette"),
  ("WIDGETS", "shapes"), ("FILE", "file-text"), ("SAVE", "save"), ("UNDO", "undo-2"),
  ("REDO", "redo-2"), ("POINTER", "mouse-pointer-2"), ("MOVE", "move"),
  ("ROTATE", "rotate-cw"), ("SCALE", "scale"), ("LAYERS", "layers"),
  ("MONITOR", "monitor"), ("WIFI", "wifi"), ("SUN", "sun"), ("CAMERA", "camera"),
  ("LIGHTBULB", "lightbulb"), ("BOX", "box"), ("CIRCLE", "circle"), ("MUSIC", "music"),
]
FILLED = {"FAVORITE", "STAR"}


def fmt(v):
  return ("%.3f" % float(v)).rstrip("0").rstrip(".")


def node_to_d(tag, a):
  """SVG path data for one Lucide element."""
  g = lambda k, d=0: float(a.get(k, d))
  if tag == "path":
    return a["d"]
  if tag == "line":
    return f"M{fmt(g('x1'))} {fmt(g('y1'))}L{fmt(g('x2'))} {fmt(g('y2'))}"
  if tag in ("polyline", "polygon"):
    pts = a["points"].replace(",", " ").split()
    xy = " ".join(pts)
    return f"M{xy}" + ("Z" if tag == "polygon" else "")
  if tag in ("circle", "ellipse"):
    cx, cy = g("cx"), g("cy")
    rx = g("r") if tag == "circle" else g("rx")
    ry = g("r") if tag == "circle" else g("ry")
    return (f"M{fmt(cx - rx)} {fmt(cy)}a{fmt(rx)} {fmt(ry)} 0 1 0 {fmt(2 * rx)} 0"
            f"a{fmt(rx)} {fmt(ry)} 0 1 0 {fmt(-2 * rx)} 0Z")
  if tag == "rect":
    x, y, w, h = g("x"), g("y"), g("width"), g("height")
    r = min(g("rx", a.get("ry", 0)), w / 2, h / 2)
    if r <= 0:
      return f"M{fmt(x)} {fmt(y)}h{fmt(w)}v{fmt(h)}h{fmt(-w)}Z"
    return (f"M{fmt(x + r)} {fmt(y)}h{fmt(w - 2 * r)}a{fmt(r)} {fmt(r)} 0 0 1 {fmt(r)} {fmt(r)}"
            f"v{fmt(h - 2 * r)}a{fmt(r)} {fmt(r)} 0 0 1 {fmt(-r)} {fmt(r)}h{fmt(2 * r - w)}"
            f"a{fmt(r)} {fmt(r)} 0 0 1 {fmt(-r)} {fmt(-r)}v{fmt(2 * r - h)}"
            f"a{fmt(r)} {fmt(r)} 0 0 1 {fmt(r)} {fmt(-r)}Z")
  raise ValueError(f"unsupported element <{tag}>")


def path_literal(nodes, name, filled=False, indent=""):
  """An `IconData::Path` literal, laid out the way rustfmt formats it."""
  d = "".join(node_to_d(tag, attrs) for tag, attrs in nodes[name])
  stroke = "None" if filled else "Some(2.0)"
  return (f'IconData::Path {{\n{indent}  d: "{d}",\n{indent}  size: 24.0,\n'
          f'{indent}  stroke: {stroke},\n{indent}}}')


def main():
  if len(sys.argv) < 2:
    sys.exit(__doc__)
  pkg = Path(sys.argv[1])
  codepoints = json.loads((pkg / "font/codepoints.json").read_text())
  nodes = json.loads((pkg / "icon-nodes.json").read_text())
  if len(sys.argv) == 4 and sys.argv[2] == "--path":
    print(path_literal(nodes, sys.argv[3]))
    return

  lines = []
  used = set()
  for const, name in ICONS:
    if const in FILLED:
      lines.append(f"  /// Lucide `{name}`, filled.\n  pub const {const}: IconData = "
                   f"{path_literal(nodes, name, filled=True, indent='  ')};")
    else:
      cp = codepoints[name]
      used.add(cp)
      lines.append(f"  /// Lucide `{name}`.\n  pub const {const}: IconData = "
                   f"IconData::Font('\\u{{{cp:04X}}}');")
  all_list = "".join(f"    Icons::{c},\n" for c, _ in ICONS)
  rs = f'''//! Icon set: [Lucide](https://lucide.dev) (ISC). Generated by `scripts/gen_icons.py`; edit
//! the list there, not this file.
//!
//! Most icons are glyphs of the bundled Lucide font (`IconData::Font`); filled variants are
//! Lucide outlines drawn as filled paths (`IconData::Path`). For any other Lucide icon, or
//! your own SVG, build an `IconData::Path` (`gen_icons.py --path <name>` prints one).

use crate::render::IconData;

/// `Icons::ADD`, `Icons::MENU`, ... (Flutter's `Icons.add`).
pub struct Icons;

impl Icons {{
{chr(10).join(lines)}

  /// Every icon in the set.
  pub const ALL: &'static [IconData] = &[
{all_list}  ];
}}
'''
  (ROOT / "src/material/icons.rs").write_text(rs)

  from fontTools import subset
  from fontTools.ttLib import TTFont
  opts = subset.Options()
  opts.layout_features = []
  opts.hinting = False
  opts.name_IDs = [1, 2, 4, 6]
  opts.notdef_outline = True
  font = TTFont(pkg / "font/lucide.ttf")
  # Icons are looked up by code point; Lucide's ligature tables are not needed (and are
  # malformed in some releases).
  for tag in ("GSUB", "GPOS", "GDEF"):
    if tag in font:
      del font[tag]
  sub = subset.Subsetter(opts)
  sub.populate(unicodes=sorted(used))
  sub.subset(font)
  # Lucide's font declares a left side bearing of 0 for every glyph; rasterizers that trust
  # it (skrifa) shift each outline left. Set it to the outline's real left edge.
  glyf, hmtx = font["glyf"], font["hmtx"]
  for name in font.getGlyphOrder():
    g = glyf[name]
    g.recalcBounds(glyf)
    advance, _ = hmtx[name]
    hmtx[name] = (advance, getattr(g, "xMin", 0))
  out = ROOT / "renderer/assets/lucide.ttf"
  out.parent.mkdir(exist_ok=True)
  font.save(out)
  print(f"wrote {len(ICONS)} icons; font subset {out.stat().st_size} bytes")


if __name__ == "__main__":
  main()

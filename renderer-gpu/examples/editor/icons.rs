//! Icon helpers. Icons are Lucide glyphs from lobo's `Icons`; the asset-tile folder flap is
//! a custom SVG path icon.

use lobo::*;

/// `icon` in a `size` x `size` box, tinted `color`.
pub fn icon(icon: IconData, size: f32, color: Color) -> Widget {
  ui!(Icon { icon, size, color })
}

/// The front flap of Lucide's `folder-open`, filled under the outline on asset tiles.
pub const FOLDER_FLAP: IconData = IconData::Path {
  d: "M7.5 11.1A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4Z",
  size: 24.0,
  stroke: None,
};

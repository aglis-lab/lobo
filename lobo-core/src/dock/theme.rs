//! Colours and sizes of the dock chrome.

use crate::{Color, ThemeData};

/// How tabs, splitters, floating frames and drop previews look.
/// [`DockTheme::from_theme`] (the default) derives one from the app theme.
#[derive(Clone, Debug, PartialEq)]
pub struct DockTheme {
  pub tab_height: f32,
  /// Height of a floating frame's title bar.
  pub title_height: f32,
  pub tab_bar: Color,
  pub tab_active: Color,
  pub text: Color,
  pub text_active: Color,
  /// Marks the shown tab of the focused group, focused splitters and drop previews.
  pub accent: Color,
  pub panel: Color,
  pub splitter: Color,
  pub drop_preview: Color,
}

impl DockTheme {
  pub fn from_theme(theme: &ThemeData) -> Self {
    let s = &theme.color_scheme;
    let a = s.primary;
    DockTheme {
      tab_height: 28.0,
      title_height: 24.0,
      tab_bar: s.surface_container_low,
      tab_active: s.surface,
      text: s.on_surface_variant,
      text_active: s.on_surface,
      accent: a,
      panel: s.surface,
      splitter: s.outline_variant,
      drop_preview: Color::rgba(a.r, a.g, a.b, 64),
    }
  }
}

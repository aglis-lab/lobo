//! Material 3 components, following the Flutter catalog
//! (<https://docs.flutter.dev/ui/widgets/material>). See `docs/material-widgets.md`
//! for coverage details.

mod actions;
mod chips;
mod color_picker;
mod common;
mod communication;
mod containment;
mod extra;
mod form;
mod icons;
mod menu;
mod navigation;
mod pickers;
mod selection;
mod text_field;

pub use actions::*;
pub use chips::*;
pub use color_picker::*;
pub(crate) use common::focus_on_open;
pub use common::{Callback, DefaultTextStyle, ValueChanged};
pub use communication::*;
pub use containment::*;
pub use extra::*;
pub use form::*;
pub use icons::Icons;
pub use menu::*;
pub use navigation::*;
pub use pickers::*;
pub use selection::*;
pub use text_field::*;

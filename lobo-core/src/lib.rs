// Lets `ui!` output (`::lobo::Widget`) resolve inside this crate too.
extern crate self as lobo;

pub mod accessibility;
mod anchor_scroll;
pub mod anim;
mod app;
mod basic;
mod clipboard;
mod context;
mod custom_paint;
pub mod dock;
pub mod drag;
mod engine;
mod executor;
mod image;
pub mod layout;
pub mod material;
mod media_query;
mod navigator;
mod overlay;
mod perf;
pub mod pointer;
mod provider;
mod render;
mod scroll;
mod scroll_widgets;
mod signal;
mod taffy_layout;
mod task;
mod text_edit;
mod theme;
mod tree;
mod virtual_list;
mod widget;
mod widgets_extra;
mod window;

// Re-exported so `#[derive(Model)]` output can name them without an extra dependency.
pub use serde;
pub use serde_json;
pub use taffy;

pub use accessibility::{
  AccessibilityAction, AccessibilityActionKind, AccessibilityRole, AccessibilityTree,
  AccessibilityUpdate, LiveRegion, Semantics, SemanticsData, SemanticsId, SemanticsNode,
  clear_accessibility_state, current_accessibility_tree, dispatch_accessibility_action,
};
pub use anim::{
  AnimatedF32, AnimatedSpring, AnimatedValue, Curve, Lerp, LoopingPhase, Spring, Tween,
  ValueBuilder, lerp, lerp_color,
};
pub use app::*;
pub use basic::*;
pub use clipboard::{
  Clipboard, MemoryClipboard, clipboard_read, clipboard_write, reset_clipboard, set_clipboard,
};
pub use context::*;
pub use custom_paint::{CustomPaint, CustomPainter, Painter};
pub use drag::{DRAG_THRESHOLD, DragData, DragFilter, DragTarget, Draggable};
pub use engine::{Engine, EngineTick, ViewportMeasurer};
pub use executor::{UiExecutor, off_thread, off_thread_async};
pub use image::{Image, ImageSource, decode_png_rgba};
pub use layout::{Constraints, Flex, FlexFit, LayoutCx, PaintCx, focus};
pub use material::*;
pub use media_query::{
  MediaQuery, MediaQueryData, SafeArea, host_media_query, peek_host_media_query,
  set_host_media_query,
};
pub use navigator::{Hero, Navigator, NavigatorController, Route, RouteBuilder};
pub use overlay::{
  ModalBarrier, Overlay, OverlayController, OverlayEntry, OverlayHandle, ScaffoldMessenger,
  ScaffoldMessengerController, show_dialog, show_modal_bottom_sheet,
};
pub use perf::*;
pub use pointer::{
  GestureDetector, PointerButton, PointerCallback, PointerEvent, PointerId, PointerKind,
  PointerListener, TOUCH_SLOP, clear_pointer_state, dispatch_pointer,
};
pub use provider::*;
pub use render::*;
pub use scroll::{ScrollAlignment, ScrollController, Scrollbar, SingleChildScrollView};
pub use signal::*;
pub use taffy_layout::{Grid, LayoutItem, TaffyBox};
pub use task::*;
pub use text_edit::{
  ImeEvent, ImeRequest, TextEditState, TextInputType, TextSelection, current_ime_request,
  dispatch_ime,
};
pub use theme::*;
pub use tree::*;
pub use virtual_list::{GridView, ListViewBuilder};
pub use widget::*;
pub use widgets_extra::{
  AnimatedContainer, AnimatedOpacity, AnimatedSwitcher, ClipRRect, Dismissible, MouseRegion,
  Opacity,
};
pub use window::{
  SecondaryWindow, WindowRequest, multi_window_supported, set_multi_window_supported,
  window_origin, window_requests,
};

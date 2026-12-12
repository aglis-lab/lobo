//! Standalone Android `GameActivity` runner behind the `android` feature flag.
//!
//! Android app crates define:
//! ```ignore
//! #[unsafe(no_mangle)]
//! fn android_main(app: android_activity::AndroidApp) {
//!   lobo::run_android(app, my_root_widget());
//! }
//! ```

#![cfg(all(target_os = "android", feature = "android", any(feature = "cpu", feature = "gpu")))]

use android_activity::AndroidApp;
use lobo::Widget;
use winit::event_loop::EventLoop;
use winit::platform::android::EventLoopBuilderExtAndroid;

/// Runs a Lobo widget tree inside an Android `GameActivity` with full suspend/resume
/// surface teardown, touch/IME dispatch, and off-UI-thread rendering.
pub fn run_android(
  android_app: AndroidApp,
  widget: Widget,
) -> Result<(), Box<dyn std::error::Error>> {
  let mut builder = EventLoop::with_user_event();
  builder.with_android_app(android_app);
  let event_loop = builder.build()?;
  crate::runner::run_with_event_loop(event_loop, widget)
}

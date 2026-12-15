pub use makepad_widgets;

pub mod app;
pub mod runtime;

#[cfg(target_os = "android")]
pub mod android_auto;

pub use app::App;

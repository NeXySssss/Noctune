pub use makepad_widgets;

pub mod gestures;
mod login;
pub mod app;
pub mod metrics;
pub mod motion;
pub mod qr_scan;
pub mod runtime;
pub mod screens;
pub mod state;
pub mod theme;
pub mod widgets;

#[cfg(target_os = "android")]
pub mod android_auto;

pub use app::App;

pub use makepad_widgets;

pub mod gestures;
pub mod live_activity_wire;
mod login;
pub mod app;
pub mod metrics;
pub mod motion;
pub mod qr_scan;
pub mod runtime;
pub mod screens;
pub mod state;
pub mod theme;
pub mod uncensor_ui;
pub mod widgets;

#[cfg(target_os = "android")]
pub mod android_auto;

#[cfg(target_os = "ios")]
pub mod ios_bridge;

pub use app::App;

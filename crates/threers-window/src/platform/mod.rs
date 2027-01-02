//! One backend for each system. Each has `run`, `create_window` and a
//! `Window` that does [`Command`](crate::Command)s, wakes the loop and gives
//! its handles; what happens goes to [`dispatch`](crate::dispatch).

#[cfg(target_vendor = "apple")]
mod apple;

#[cfg(any(test, not(any(target_os = "macos", target_os = "android"))))]
mod scancode;
#[cfg(any(test, target_os = "linux", target_os = "freebsd"))]
mod uris;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod imp;
#[cfg(any(target_os = "ios", target_os = "visionos"))]
#[path = "uikit.rs"]
mod imp;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod imp;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[path = "unix/mod.rs"]
mod imp;
#[cfg(target_os = "android")]
#[path = "android.rs"]
mod imp;

pub(crate) use imp::{create_window, run, Window};

#[cfg(target_os = "windows")]
pub(crate) use imp::app;
#[cfg(target_os = "android")]
pub use imp::set_app;
#[cfg(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))]
pub(crate) use imp::set_app;

#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
))]
pub(crate) use imp::{
    app_command, displays, keep_awake, may_sleep, opens_at_login, power, recents,
    set_app_file_icon, set_open_at_login, settings, tabs,
};

#[cfg(target_vendor = "apple")]
pub(crate) use imp::{host_closed, host_view};

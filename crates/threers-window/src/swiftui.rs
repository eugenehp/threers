//! A program written for [`run_window`](crate::run_window) as a view in a
//! SwiftUI app, on macOS, iOS and visionOS.
//!
//! Export it with [`swiftui_app!`](crate::swiftui_app) from a static
//! library, and add `swift/ThreersWindow.swift`, which is in this crate, to
//! the app:
//!
//! ```no_run
//! use threers_window::{Window, run_window};
//!
//! fn app() {
//!     run_window(Window::default_attributes(), |window| {
//!         move |event, target| { /* as anywhere else */ }
//!     });
//! }
//! threers_window::swiftui_app!(app);
//! # fn main() {}
//! ```
//!
//! ```swift
//! @main struct Demo: App {
//!     var body: some Scene {
//!         Window("Demo", id: "demo") {
//!             VStack { Text("SwiftUI around it"); ThreersWindow() }
//!         }
//!     }
//! }
//! ```
//!
//! SwiftUI has the window and the loop, so [`run_window`](crate::run_window)
//! returns at once, and what is asked of the window (its size, full screen)
//! is asked of the one the view is in. There is one such view at a time.
//! Showing the view starts the program: [`Resumed`](crate::event::Event) comes
//! once the view has a size. When SwiftUI drops the view, the program gets
//! `CloseRequested` and `LoopExiting`, and its handler is dropped.

use std::cell::Cell;
use std::ffi::c_void;

use crate::platform;

thread_local! {
    static HOSTED: Cell<bool> = const { Cell::new(false) };
}

pub(crate) fn hosted() -> bool {
    HOSTED.get()
}

/// The view `app` draws in, as [`swiftui_app!`](crate::swiftui_app) gives it
/// to Swift: retained, and null if one is already open. On the main thread.
#[doc(hidden)]
pub fn open(app: impl FnOnce()) -> *mut c_void {
    HOSTED.set(true);
    let view = platform::host_view();
    if !view.is_null() {
        app();
    }
    view
}

/// Swift has done with the view.
#[doc(hidden)]
pub fn close() {
    platform::host_closed();
}

/// Exports `$app`, a function that calls [`run_window`](crate::run_window),
/// to `ThreersWindow.swift`. See [`swiftui`](crate::swiftui). Expands to
/// nothing off Apple's systems.
#[macro_export]
macro_rules! swiftui_app {
    ($app:expr) => {
        #[cfg(target_vendor = "apple")]
        const _: () = {
            #[unsafe(no_mangle)]
            extern "C" fn threers_window_open() -> *mut ::core::ffi::c_void {
                $crate::swiftui::open($app)
            }
            #[unsafe(no_mangle)]
            extern "C" fn threers_window_close() {
                $crate::swiftui::close()
            }
        };
    };
}

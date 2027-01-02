//! The event loop: [`run`], and what its handler can tell it.

use std::cell::Cell;
use std::time::Instant;

use crate::event::Event;
use crate::{dispatch, platform, Error, Window, WindowAttributes};

/// How long the loop sleeps when nothing is happening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlFlow {
    /// Until something happens.
    #[default]
    Wait,
    /// Not at all.
    Poll,
    /// Until something happens or this time comes.
    WaitUntil(Instant),
}

/// The running loop, as its handler has it.
#[derive(Debug, Default)]
pub struct ActiveEventLoop {
    control_flow: Cell<ControlFlow>,
    exit: Cell<bool>,
}

impl ActiveEventLoop {
    /// Opens a window. On Android, iOS and visionOS there is one; ask for it
    /// on [`Event::Resumed`] or later.
    pub fn create_window(&self, attributes: WindowAttributes) -> Result<Window, Error> {
        let transparent = attributes.transparent;
        let window = platform::create_window(attributes)?;
        window.set_known_transparent(transparent);
        Ok(window)
    }

    /// Ends the loop once this event and those already waiting are handled.
    pub fn exit(&self) {
        self.exit.set(true);
    }

    pub fn exiting(&self) -> bool {
        self.exit.get()
    }

    /// Stays as last set.
    pub fn set_control_flow(&self, flow: ControlFlow) {
        self.control_flow.set(flow);
    }

    pub fn control_flow(&self) -> ControlFlow {
        self.control_flow.get()
    }
}

/// Runs the event loop until [`ActiveEventLoop::exit`], calling `handler`
/// with everything that happens. Call it on the main thread. One loop runs at
/// a time; another may be run after it. On iOS and visionOS the app ends with
/// it.
///
/// Where another loop is already running the app, SwiftUI's (see
/// [`swiftui_app!`](crate::swiftui_app)), this returns at once and `handler`
/// is called from that one.
///
/// [`run_window`](crate::run_window) opens one window and runs its loop.
pub fn run(handler: impl FnMut(Event, &ActiveEventLoop) + 'static) -> Result<(), Error> {
    #[cfg(target_vendor = "apple")]
    if crate::swiftui::hosted() {
        return dispatch::install(handler);
    }
    dispatch::with_handler(handler, platform::run)
}

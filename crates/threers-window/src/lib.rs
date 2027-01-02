//! Windows, input and the event loop, for threers' renderers and any other
//! that takes a [raw window handle](raw_window_handle).
//!
//! macOS, iOS, visionOS, Windows, Linux and FreeBSD (Wayland and X11), and
//! Android, each through the system's own library. A browser has its canvas
//! and tvOS its own views; there is nothing to build there.
//!
//! ```no_run
//! use threers_window::event::{Event, WindowEvent};
//! use threers_window::{Window, run_window};
//!
//! let attributes = Window::default_attributes().with_title("demo");
//! run_window(attributes, |window| {
//!     move |event, target| match event {
//!         Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => target.exit(),
//!         Event::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
//!             let size = window.inner_size();
//!             // draw size.width × size.height pixels
//! #           let _ = size;
//!         }
//!         Event::AboutToWait => window.request_redraw(),
//!         _ => {}
//!     }
//! });
//! ```
//!
//! A [`Window`]'s methods may be called from any thread. What it says of
//! itself is what the last event said, so asking never waits for the main
//! thread; what it is told to do from another thread is done by the main one
//! soon after.
//!
//! On Linux the window is Wayland's where the compositor draws title bars or
//! `libdecor` is installed to (GNOME leaves them to it), else X11's where
//! there is an X server, else Wayland's with no title bar.
//! `THREERS_WINDOW=x11` or `wayland` chooses.

#![cfg(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "visionos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd",
    target_os = "android"
))]
#![warn(unsafe_op_in_unsafe_fn)]

use std::fmt;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub mod desktop;
pub mod dpi;
pub mod event;
pub mod event_loop;
pub mod keyboard;

mod dispatch;
mod platform;
mod state;
#[cfg(target_vendor = "apple")]
pub mod swiftui;

pub use raw_window_handle;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

/// Android: the activity.
#[cfg(target_os = "android")]
pub mod android {
    pub use crate::platform::set_app;
    /// The activity `android_main` is given.
    pub use android_activity::AndroidApp;
}

use dpi::{PhysicalPosition, PhysicalSize, Position, Size};
use event::Event;
use event_loop::ActiveEventLoop;
use state::State;

/// Something the system would not do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

/// Which window: no other in this process has the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub(crate) u64);

impl WindowId {
    pub(crate) fn next() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
impl From<WindowId> for u64 {
    fn from(id: WindowId) -> u64 {
        id.0
    }
}

/// Whether the system shows windows light or dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Theme {
    Light,
    Dark,
}

/// What the pointer may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CursorGrabMode {
    None,
    /// It stays inside the window. Not on a Mac.
    Confined,
    /// It stays where it is; how the mouse moves is told in
    /// [`DeviceEvent::MouseMotion`](event::DeviceEvent). Not on X11, which
    /// can only confine.
    Locked,
}

/// The pointer's shape, by CSS's names. A system without one shows the
/// nearest it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum CursorIcon {
    #[default]
    Default,
    ContextMenu,
    Help,
    /// The hand, over a link.
    Pointer,
    Progress,
    Wait,
    Cell,
    Crosshair,
    /// The I-beam.
    Text,
    VerticalText,
    Alias,
    Copy,
    Move,
    NoDrop,
    NotAllowed,
    Grab,
    Grabbing,
    EResize,
    NResize,
    NeResize,
    NwResize,
    SResize,
    SeResize,
    SwResize,
    WResize,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
    AllScroll,
    ZoomIn,
    ZoomOut,
}

/// A window to be opened: [`Window::default_attributes`], and what is not to
/// be as it says.
#[derive(Debug, Clone)]
#[must_use]
pub struct WindowAttributes {
    pub(crate) title: String,
    pub(crate) inner_size: Option<Size>,
    pub(crate) min_inner_size: Option<Size>,
    pub(crate) position: Option<Position>,
    pub(crate) resizable: bool,
    pub(crate) visible: bool,
    pub(crate) decorations: bool,
    pub(crate) transparent: bool,
    pub(crate) maximized: bool,
    pub(crate) fullscreen: bool,
    pub(crate) under_title_bar: bool,
    pub(crate) app_id: Option<String>,
    pub(crate) looks: desktop::Looks,
}

impl Default for WindowAttributes {
    fn default() -> Self {
        Self {
            title: "threers".into(),
            inner_size: None,
            min_inner_size: None,
            position: None,
            resizable: true,
            visible: true,
            decorations: true,
            transparent: false,
            maximized: false,
            fullscreen: false,
            under_title_bar: false,
            app_id: None,
            looks: desktop::Looks::default(),
        }
    }
}

macro_rules! with {
    ($($(#[$doc:meta])* $name:ident($field:ident: $t:ty);)+) => {$(
        $(#[$doc])*
        pub fn $name(mut self, $field: $t) -> Self {
            self.$field = $field;
            self
        }
    )+};
}

#[allow(dead_code)]
impl WindowAttributes {
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
    /// Its contents' size: 800 × 600 logical pixels if not asked for. On
    /// Android and iOS a window is the screen; on visionOS the system decides,
    /// and may say no.
    pub fn with_inner_size(mut self, size: impl Into<Size>) -> Self {
        self.inner_size = Some(size.into());
        self
    }
    pub fn with_min_inner_size(mut self, size: impl Into<Size>) -> Self {
        self.min_inner_size = Some(size.into());
        self
    }
    /// Where on the desktop: the system's choice if not asked for, and
    /// always on Wayland.
    pub fn with_position(mut self, position: impl Into<Position>) -> Self {
        self.position = Some(position.into());
        self
    }
    /// The application's name to a Linux desktop, to find its icon by, and to
    /// Windows, whose taskbar puts windows of one name together.
    pub fn with_app_id(mut self, id: impl Into<String>) -> Self {
        self.app_id = Some(id.into());
        self
    }
    with! {
        with_resizable(resizable: bool);
        with_visible(visible: bool);
        /// A title bar and a border.
        with_decorations(decorations: bool);
        /// What is drawn see-through shows what is behind the window.
        with_transparent(transparent: bool);
        with_maximized(maximized: bool);
        with_fullscreen(fullscreen: bool);
        /// On a Mac: the contents reach the window's top, the close, minimise
        /// and zoom buttons over them and no title shown.
        with_contents_under_title_bar(under_title_bar: bool);
        /// On a Mac, Windows and Linux: its bars, panes and the rest (see [`desktop`]).
        with_looks(looks: desktop::Looks);
    }

    pub(crate) fn size(&self) -> Size {
        self.inner_size
            .unwrap_or(Size::Logical(dpi::LogicalSize::new(800.0, 600.0)))
    }
}

/// What a window is told to do. Backends do it on the loop's thread.
#[derive(Debug, Clone)]
#[allow(dead_code)] // no system does every one of them
pub(crate) enum Command {
    Title(String),
    InnerSize(Size),
    MinInnerSize(Option<Size>),
    Position(Position),
    Visible(bool),
    Resizable(bool),
    Cursor(CursorIcon),
    CursorVisible(bool),
    Grab(CursorGrabMode),
    ImeAllowed(bool),
    ImeArea(PhysicalPosition<f64>, PhysicalSize<f64>),
    Maximized(bool),
    Minimized(bool),
    Fullscreen(bool),
    Drag,
    Focus,
    Looks(Box<desktop::Looks>),
    /// The [`Window`] was dropped.
    Close,
}

/// A window. It closes when this is dropped.
///
/// Its methods may be called from any thread: see the [crate docs](crate).
pub struct Window {
    state: Arc<State>,
    platform: platform::Window,
}

impl fmt::Debug for Window {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Window").field(&self.state.id.0).finish()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.platform.command(Command::Close);
    }
}

impl Window {
    pub(crate) fn set_known_transparent(&self, transparent: bool) {
        self.state.now().transparent = transparent;
    }

    pub(crate) fn new(state: Arc<State>, platform: platform::Window) -> Self {
        dispatch::register(&state);
        Self { state, platform }
    }

    pub fn default_attributes() -> WindowAttributes {
        WindowAttributes::default()
    }

    pub fn id(&self) -> WindowId {
        self.state.id
    }

    /// Its contents' size, as the last `Resized` said.
    pub fn inner_size(&self) -> PhysicalSize<u32> {
        self.state.now().size
    }

    /// Physical pixels per logical pixel, as the last `ScaleFactorChanged`
    /// said.
    pub fn scale_factor(&self) -> f64 {
        self.state.now().scale
    }

    /// Where it is on the desktop, where the system says.
    pub fn outer_position(&self) -> Option<PhysicalPosition<i32>> {
        self.state.now().position
    }

    pub fn has_focus(&self) -> bool {
        self.state.now().focused
    }

    pub fn is_maximized(&self) -> bool {
        self.state.now().maximized
    }

    pub fn is_fullscreen(&self) -> bool {
        self.state.now().fullscreen
    }

    /// Whether it was made [`with_transparent`](WindowAttributes::with_transparent).
    pub fn is_transparent(&self) -> bool {
        self.state.now().transparent
    }

    /// Whether the system shows it light or dark, where it says.
    pub fn theme(&self) -> Option<Theme> {
        self.state.now().theme
    }

    /// How many times a second its display refreshes, where the system says.
    pub fn refresh_rate(&self) -> Option<f32> {
        self.state.now().refresh_rate
    }

    /// Asks for a [`RedrawRequested`](event::WindowEvent::RedrawRequested):
    /// one, however many times it is asked before that comes.
    pub fn request_redraw(&self) {
        if !self.state.redraw.swap(true, Ordering::AcqRel) {
            self.platform.wake();
        }
    }

    fn command(&self, command: Command) {
        if let Err(e) = self.platform.command(command) {
            log::debug!("window: {e}");
        }
    }

    pub fn set_title(&self, title: &str) {
        self.command(Command::Title(title.into()));
    }

    /// Asks for another size. A `Resized` says what it became.
    pub fn request_inner_size(&self, size: impl Into<Size>) {
        self.command(Command::InnerSize(size.into()));
    }

    pub fn set_min_inner_size(&self, size: Option<impl Into<Size>>) {
        self.command(Command::MinInnerSize(size.map(Into::into)));
    }

    /// Moves it on the desktop. Not on Wayland.
    pub fn set_outer_position(&self, position: impl Into<Position>) {
        self.command(Command::Position(position.into()));
    }

    pub fn set_visible(&self, visible: bool) {
        self.command(Command::Visible(visible));
    }

    pub fn set_resizable(&self, resizable: bool) {
        self.command(Command::Resizable(resizable));
    }

    /// The pointer's shape over it.
    pub fn set_cursor(&self, icon: CursorIcon) {
        self.command(Command::Cursor(icon));
    }

    pub fn set_cursor_visible(&self, visible: bool) {
        self.command(Command::CursorVisible(visible));
    }

    /// Keeps the pointer in the window, or where it is. Fails where the
    /// system has no such mode.
    pub fn set_cursor_grab(&self, mode: CursorGrabMode) -> Result<(), Error> {
        self.platform.command(Command::Grab(mode))
    }

    /// Whether what is typed goes through the user's input method, and comes
    /// as [`Ime`](event::Ime) events when it does. On a phone it also shows
    /// the keyboard. Off at first.
    pub fn set_ime_allowed(&self, allowed: bool) {
        self.command(Command::ImeAllowed(allowed));
    }

    /// Where text is being typed: the input method's candidates are shown
    /// beside it.
    pub fn set_ime_cursor_area(&self, position: impl Into<Position>, size: impl Into<Size>) {
        let scale = self.scale_factor();
        let at = position.into().to_physical(scale);
        let size = size.into().to_physical(scale).cast();
        self.command(Command::ImeArea(at, size));
    }

    pub fn set_maximized(&self, maximized: bool) {
        self.command(Command::Maximized(maximized));
    }

    pub fn set_minimized(&self, minimized: bool) {
        self.command(Command::Minimized(minimized));
    }

    /// Fills the display it is on, with no borders.
    pub fn set_fullscreen(&self, fullscreen: bool) {
        self.command(Command::Fullscreen(fullscreen));
    }

    /// On a Mac, Windows and Linux: how it looks from now on (see [`desktop`]). Fails in
    /// a SwiftUI app and for another [`Kind`](desktop::Kind) than it was opened with;
    /// elsewhere it does nothing.
    pub fn set_looks(&self, looks: desktop::Looks) -> Result<(), Error> {
        if cfg!(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )) {
            self.platform.command(Command::Looks(Box::new(looks)))
        } else {
            Ok(())
        }
    }

    /// Brings it to the front and has keys go to it, if the system lets it.
    pub fn focus(&self) {
        self.command(Command::Focus);
    }

    /// Moves it with the pointer until the button now down is released.
    pub fn drag_window(&self) -> Result<(), Error> {
        self.platform.command(Command::Drag)
    }
}

impl HasWindowHandle for Window {
    /// On a Mac and iOS on the main thread only, as their views are.
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = self.platform.window_handle()?;
        // SAFETY: the window lives as long as `self`.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = self.platform.display_handle()?;
        // SAFETY: the display is open as long as its windows are.
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

/// Opens one window and runs its event loop: `init` turns the window into
/// the handler, called then with everything that happens. Blocks until the
/// loop exits (inside a SwiftUI app it returns at once: see
/// [`event_loop::run`]). See the [crate docs](crate).
///
/// # Panics
///
/// If there is no display to open a window on.
pub fn run_window<I, H>(attributes: WindowAttributes, init: I)
where
    I: FnOnce(Arc<Window>) -> H + 'static,
    H: FnMut(Event, &ActiveEventLoop) + 'static,
{
    let mut start = Some((attributes, init));
    let mut handler: Option<H> = None;
    let ran = event_loop::run(move |event, target| {
        if event == Event::Resumed
            && let Some((attributes, init)) = start.take()
        {
            let window = target
                .create_window(attributes)
                .unwrap_or_else(|e| panic!("window: {e}"));
            handler = Some(init(Arc::new(window)));
        }
        if let Some(handler) = handler.as_mut() {
            handler(event, target);
        }
    });
    if let Err(e) = ran {
        panic!("event loop: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_goes_to_other_threads() {
        fn both<T: Send + Sync + 'static>() {}
        both::<Window>();
        both::<Arc<Window>>();
    }

    #[test]
    fn sizes_convert_both_ways() {
        let l = dpi::LogicalSize::new(1280u32, 720u32);
        let p: PhysicalSize<u32> = l.to_physical(1.5);
        assert_eq!(p, PhysicalSize::new(1920, 1080));
        assert_eq!(p.to_logical::<u32>(1.5), l);
        assert_eq!(
            Size::from(l).to_physical(2.0),
            PhysicalSize::new(2560, 1440)
        );
    }
}

//! What the event loop tells the program.

use std::path::PathBuf;
use std::time::Instant;

use crate::desktop::DesktopEvent;
use crate::dpi::{PhysicalPosition, PhysicalSize};
use crate::keyboard::{Key, KeyLocation, ModifiersState, PhysicalKey};
use crate::{Theme, WindowId};

/// Everything the handler is called with.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The loop has woken; what woke it follows.
    NewEvents(StartCause),
    WindowEvent {
        window_id: WindowId,
        event: WindowEvent,
    },
    /// Input from a device rather than to a window.
    DeviceEvent { event: DeviceEvent },
    /// The app has a screen to draw on: once at the start, and on Android
    /// and iOS each time it comes back from the background.
    Resumed,
    /// On Android and iOS: the app is going to the background. Android takes
    /// its surface away with it.
    Suspended,
    /// Everything that had happened has been told and drawn; the loop is
    /// about to sleep, as [`ControlFlow`](crate::event_loop::ControlFlow)
    /// says.
    AboutToWait,
    /// The last event.
    LoopExiting,
    /// The system is short of memory (Android, iOS).
    MemoryWarning,
    /// The id of what was chosen from a menu, a toolbar or the Dock: see
    /// [`desktop`](crate::desktop).
    MenuCommand(String),
    /// The app's icon in the Dock was pressed, or the app was started again.
    Reopen { has_visible_windows: bool },
    /// On a Mac, Windows and Linux: files (as `file:` URLs) dropped on the app's icon or opened
    /// with it, or URLs of a scheme its Info.plist claims.
    OpenUrls(Vec<String>),
    /// What a desktop tells: dialogs, controls, notifications and the rest.
    Desktop(DesktopEvent),
}

/// Why the loop woke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartCause {
    /// It has just started.
    Init,
    /// The time [`ControlFlow::WaitUntil`](crate::event_loop::ControlFlow)
    /// named has come.
    ResumeTimeReached {
        start: Instant,
        requested_resume: Instant,
    },
    /// Something happened first.
    WaitCancelled {
        start: Instant,
        requested_resume: Option<Instant>,
    },
    /// It never slept.
    Poll,
}

/// What happened to a window.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum WindowEvent {
    /// Its contents' new size.
    Resized(PhysicalSize<u32>),
    /// Its new place on the desktop, where the system tells (not Wayland).
    Moved(PhysicalPosition<i32>),
    /// The user has asked to close it. It stays until dropped.
    CloseRequested,
    /// It is gone.
    Destroyed,
    /// A file let go of over it, one event for each.
    DroppedFile(PathBuf),
    /// On a Mac and Windows: text let go of over it.
    DroppedText(String),
    /// On a Mac and Windows: a link.
    DroppedUrl(String),
    /// On a Mac and Windows: a picture that is no file, as a PNG or a TIFF.
    DroppedImage(std::sync::Arc<[u8]>),
    /// A file held over it.
    HoveredFile(PathBuf),
    /// The files held over it have been taken away.
    HoveredFileCancelled,
    Focused(bool),
    KeyboardInput {
        event: KeyEvent,
    },
    ModifiersChanged(ModifiersState),
    /// Text from an input method, once
    /// [`set_ime_allowed`](crate::Window::set_ime_allowed).
    Ime(Ime),
    /// From the top left of the contents.
    CursorMoved {
        position: PhysicalPosition<f64>,
    },
    CursorEntered,
    CursorLeft,
    /// Positive is content moving right and down: the wheel pushed away.
    MouseWheel {
        delta: MouseScrollDelta,
        phase: TouchPhase,
    },
    MouseInput {
        state: ElementState,
        button: MouseButton,
    },
    /// Two fingers on a trackpad: the change of scale, `0.1` for ten percent
    /// larger.
    PinchGesture {
        delta: f64,
        phase: TouchPhase,
    },
    /// Two fingers turned on a trackpad, in degrees, anticlockwise positive.
    RotationGesture {
        delta: f32,
        phase: TouchPhase,
    },
    /// On a Mac's trackpad: how hard it is pressed, 0 to 1 and then, past the
    /// second click (`deep`), 0 to 1 again.
    Pressure {
        pressure: f32,
        deep: bool,
    },
    /// Three fingers swiped across a trackpad, where the user has apps do
    /// that: 1 or -1 each way, right and down positive.
    SwipeGesture {
        x: i8,
        y: i8,
    },
    /// Two fingers tapped twice on a trackpad: show closer what is there, or
    /// all again.
    SmartZoom,
    /// On a Mac: a pen on a tablet, told before each `CursorMoved` and
    /// `MouseInput` it makes.
    Pen(Pen),
    Touch(Touch),
    /// It is on a display of another density. `Resized` follows.
    ScaleFactorChanged {
        scale_factor: f64,
    },
    ThemeChanged(Theme),
    /// Whether none of it can be seen.
    Occluded(bool),
    /// Draw it: asked for with
    /// [`request_redraw`](crate::Window::request_redraw), or by the system.
    RedrawRequested,
}

/// How a pen is held.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pen {
    /// 0 to 1.
    pub pressure: f32,
    /// How far it leans right and up, each -1 to 1.
    pub tilt: (f32, f32),
    /// In degrees, for those that know.
    pub rotation: f32,
    /// It is the other end.
    pub eraser: bool,
}

/// Input no window had to be under.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum DeviceEvent {
    /// How far the mouse moved, wherever the pointer is: what a program
    /// that has locked the pointer steers by.
    MouseMotion { delta: (f64, f64) },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ElementState {
    Pressed,
    Released,
}

impl ElementState {
    pub fn is_pressed(self) -> bool {
        self == Self::Pressed
    }
    #[allow(dead_code)]
    pub(crate) fn of(pressed: bool) -> Self {
        if pressed {
            Self::Pressed
        } else {
            Self::Released
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseScrollDelta {
    /// Notches of a wheel.
    LineDelta(f32, f32),
    /// Physical pixels, from a trackpad or a smooth wheel.
    PixelDelta(PhysicalPosition<f64>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TouchPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

/// A finger on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Touch {
    pub phase: TouchPhase,
    pub location: PhysicalPosition<f64>,
    /// How hard, 0 to 1, where the screen can tell.
    pub force: Option<f64>,
    /// The same finger from `Started` to `Ended`.
    pub id: u64,
}

/// A key pressed or released.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub physical_key: PhysicalKey,
    pub logical_key: Key,
    /// What the press types; `None` on a release, and with ⌘ or Control held.
    pub text: Option<String>,
    pub location: KeyLocation,
    pub state: ElementState,
    /// The key is held and the system is repeating it.
    pub repeat: bool,
}

/// An input method at work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ime {
    /// Ready: the others may follow.
    Enabled,
    /// Text being composed, in place of what it was before, and where the
    /// caret or the selection in it is, in bytes (`None`: show none). Empty
    /// when the composing is over.
    Preedit(String, Option<(usize, usize)>),
    /// Text to put in.
    Commit(String),
    Disabled,
}

//! macOS, through AppKit.
//!
//! The classes AppKit calls into (the view, the window and app delegates and
//! the application) are registered here and hold only a window's number; the
//! rest is in `WINDOWS`, on the main thread.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, CStr};
use std::path::PathBuf;
use std::ptr::{null_mut, NonNull};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use objc2::rc::{autoreleasepool, Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};
use raw_window_handle::{
    AppKitDisplayHandle, AppKitWindowHandle, HandleError, RawDisplayHandle, RawWindowHandle,
};

use super::apple::{self, later, on_main, string};
use crate::desktop::{AppKind, Kind, Looks, StripEdge, TitleBar};
use crate::dpi::{PhysicalPosition, PhysicalSize, Position};
use crate::event::{
    DeviceEvent, ElementState, Event, Ime, KeyEvent, MouseButton, MouseScrollDelta, TouchPhase,
    WindowEvent,
};
use crate::keyboard::{named, named_text, Key, KeyCode, KeyLocation, ModifiersState, PhysicalKey};
use crate::state::State;
use crate::{
    dispatch, Command, CursorGrabMode, CursorIcon, Error, Theme, WindowAttributes, WindowId,
};

#[path = "macos/app.rs"]
mod app;
#[path = "macos/chrome.rs"]
mod chrome;
#[path = "macos/controls.rs"]
mod controls;
#[path = "macos/dialogs.rs"]
mod dialogs;
#[path = "macos/icons.rs"]
mod icons;
#[path = "macos/input.rs"]
mod input;
#[path = "macos/panes.rs"]
mod panes;
#[path = "macos/place.rs"]
mod place;
#[path = "macos/system.rs"]
mod system;

pub(crate) use app::{app_command, set_app_file_icon};
pub(crate) use dialogs::recents;
pub(crate) use place::{displays, tabs};
pub(crate) use system::{
    keep_awake, may_sleep, opens_at_login, power, set_open_at_login, settings,
};

type Id = *mut AnyObject;

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGAssociateMouseAndMouseCursorPosition(connected: u32) -> i32;
}

// NSWindowStyleMask
const TITLED: usize = 1;
const CLOSABLE: usize = 1 << 1;
const MINIATURIZABLE: usize = 1 << 2;
const RESIZABLE: usize = 1 << 3;
const FULL_SCREEN: usize = 1 << 14;
const FULL_SIZE_CONTENT: usize = 1 << 15;
// NSEventModifierFlags
const FLAG_SHIFT: usize = 1 << 17;
const FLAG_CONTROL: usize = 1 << 18;
const FLAG_OPTION: usize = 1 << 19;
const FLAG_COMMAND: usize = 1 << 20;
// NSEventType
const KEY_UP: usize = 11;
const APPLICATION_DEFINED: usize = 15;
const NOT_FOUND: usize = isize::MAX as usize;

/// One window, on the main thread.
struct Win {
    state: Arc<State>,
    /// Its own window; `None` for a view in SwiftUI's.
    own: Option<Retained<AnyObject>>,
    view: Retained<AnyObject>,
    /// The window keeps its delegate weakly.
    delegate: Retained<AnyObject>,
    cursor: Cell<CursorIcon>,
    cursor_visible: Cell<bool>,
    inside: Cell<bool>,
    ime: RefCell<Composing>,
    /// Keys whose press was told, so that a release that follows one the
    /// input method took is not.
    held: RefCell<HashSet<u16>>,
    modifiers: Cell<ModifiersState>,
    transparent: bool,
    /// How it looks now.
    mac: RefCell<Looks>,
    /// The view, or what is behind it with the view inside.
    body: RefCell<Retained<AnyObject>>,
    split: RefCell<Option<panes::Split>>,
    /// Each with where it is and what AppKit has it as.
    strips: RefCell<Vec<(controls::Group, StripEdge, Retained<AnyObject>)>>,
    /// Shown in one, and not in its own window.
    popover: RefCell<Option<Retained<AnyObject>>>,
    /// It may be over the menu bar.
    anywhere: Cell<bool>,
    /// What VoiceOver finds, by id.
    elements: RefCell<HashMap<String, Retained<AnyObject>>>,
}

impl Win {
    /// The window it is in, if it is in one.
    fn window(&self) -> Option<Retained<AnyObject>> {
        if self.popover.borrow().is_none() && self.own.is_some() {
            return self.own.clone();
        }
        // SAFETY: a live view, on the main thread.
        let of_view = unsafe { Retained::retain(msg_send![&*self.view, window]) };
        of_view.or_else(|| self.own.clone())
    }
}

#[derive(Default)]
struct Composing {
    allowed: bool,
    enabled: bool,
    marked: String,
    /// Where the caret is, for the candidates, in the view's points.
    area: Option<NSRect>,
    /// The key being interpreted turned into a composition.
    took: bool,
    /// What the key being interpreted types by itself.
    typing: String,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<u64, Rc<Win>>> = RefCell::default();
    static LAUNCHED: Cell<bool> = const { Cell::new(false) };
}

fn win(id: u64) -> Option<Rc<Win>> {
    WINDOWS.with(|w| w.borrow().get(&id).cloned())
}

/// What a [`crate::Window`] holds: enough to reach it from any thread.
pub(crate) struct Window {
    id: WindowId,
    view: usize,
}

impl Window {
    pub(crate) fn wake(&self) {
        apple::wake();
    }

    pub(crate) fn command(&self, command: Command) -> Result<(), Error> {
        if matches!(command, Command::Grab(CursorGrabMode::Confined)) {
            return Err(Error::new("macOS can lock the pointer, not confine it"));
        }
        let id = self.id.0;
        if on_main() {
            obey(id, command)
        } else {
            later(move || {
                if let Err(e) = obey(id, command) {
                    log::debug!("window: {e}");
                }
            });
            Ok(())
        }
    }

    pub(crate) fn window_handle(&self) -> Result<RawWindowHandle, HandleError> {
        if !on_main() {
            return Err(HandleError::Unavailable);
        }
        let view = NonNull::new(self.view as *mut c_void).ok_or(HandleError::Unavailable)?;
        Ok(RawWindowHandle::AppKit(AppKitWindowHandle::new(view)))
    }

    pub(crate) fn display_handle(&self) -> Result<RawDisplayHandle, HandleError> {
        Ok(RawDisplayHandle::AppKit(AppKitDisplayHandle::new()))
    }
}

fn app() -> Id {
    // Its own class first, so that the shared application is one: see
    // `send_event`.
    // SAFETY: the shared application, on the main thread.
    unsafe { msg_send![application_class(), sharedApplication] }
}

pub(crate) fn run() -> Result<(), Error> {
    if !on_main() {
        return Err(Error::new(
            "macOS runs the event loop on the main thread only",
        ));
    }
    apple::watch(stop);
    // SAFETY: AppKit's own start, on the main thread.
    unsafe {
        autoreleasepool(|_| {
            let app = app();
            if LAUNCHED.get() {
                // A second loop in one process: AppKit says it launched once.
                dispatch::started();
                dispatch::send(Event::Resumed);
            } else {
                let delegate: Retained<AnyObject> = msg_send![app_delegate_class(), new];
                let _: () = msg_send![app, setDelegate: &*delegate];
                std::mem::forget(delegate); // kept weakly, wanted always
            }
            let _: () = msg_send![app, run];
            dispatch::exited();
        });
    }
    Ok(())
}

/// Has `[NSApp run]` return: it looks whether it was stopped after an event.
fn stop() {
    // Ending by itself while the system waits to hear whether it may.
    dialogs::answer_quit(true);
    // SAFETY: AppKit calls on the main thread.
    unsafe {
        let app = app();
        let _: () = msg_send![app, stop: null_mut::<AnyObject>()];
        let event: Id = msg_send![class!(NSEvent),
            otherEventWithType: APPLICATION_DEFINED,
            location: NSPoint::new(0.0, 0.0),
            modifierFlags: 0usize,
            timestamp: 0.0f64,
            windowNumber: 0isize,
            context: null_mut::<AnyObject>(),
            subtype: 0i16,
            data1: 0isize,
            data2: 0isize];
        let _: () = msg_send![app, postEvent: event, atStart: true];
    }
}

pub(crate) fn create_window(attributes: WindowAttributes) -> Result<crate::Window, Error> {
    if !on_main() {
        return Err(Error::new("macOS makes windows on the main thread only"));
    }
    if crate::swiftui::hosted() {
        let view = HOST.with(|h| h.borrow().clone());
        return match view.filter(|v| this(v).is_none()) {
            Some(view) => Ok(adopt(view, &attributes)),
            None => Err(Error::new("SwiftUI has the windows, and gave one view")),
        };
    }
    autoreleasepool(|_| open(attributes))
}

/// A view to draw in, not yet any window's.
unsafe fn make_view(rect: NSRect) -> Retained<AnyObject> {
    // SAFETY: AppKit objects made and used on the main thread, each message
    // with the types its header gives.
    unsafe {
        let view: Allocated<AnyObject> = msg_send![view_class(), alloc];
        let view: Retained<AnyObject> = msg_send![view, initWithFrame: rect];
        let _: () = msg_send![&*view, setWantsLayer: true];
        // A tracking area follows the view's size and tells of a pointer
        // over a window that is not in front.
        // MouseEnteredAndExited | MouseMoved | ActiveAlways | InVisibleRect
        let area: Allocated<AnyObject> = msg_send![class!(NSTrackingArea), alloc];
        let area: Retained<AnyObject> = msg_send![area,
            initWithRect: rect, options: 0x01usize | 0x02 | 0x80 | 0x200,
            owner: &*view, userInfo: null_mut::<AnyObject>()];
        let _: () = msg_send![&*view, addTrackingArea: &*area];
        let _: () = msg_send![&*view, registerForDraggedTypes: input::takes()];
        view
    }
}

// In a SwiftUI app: see `crate::swiftui`.

/// The id of a view of SwiftUI's before the program has made its window.
const WAITING: u64 = u64::MAX;

thread_local! {
    static HOST: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

pub(crate) fn host_view() -> *mut c_void {
    if !on_main() || dispatch::running() || HOST.with(|h| h.borrow().is_some()) {
        log::error!("one ThreersWindow at a time, on the main thread");
        return null_mut();
    }
    // SAFETY: on the main thread.
    let view = unsafe { make_view(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))) };
    set_id(&view, WAITING);
    HOST.with(|h| *h.borrow_mut() = Some(view.clone()));
    apple::watch(host_ended);
    Retained::into_raw(view).cast()
}

pub(crate) fn host_closed() {
    let view = HOST.with(|h| h.borrow().clone());
    if let Some(w) = view.and_then(|v| this(&v)) {
        dispatch::window(w.state.id, WindowEvent::CloseRequested);
    }
    host_ended();
}

/// The program has asked to end, or been closed.
fn host_ended() {
    let Some(view) = HOST.with(|h| h.borrow_mut().take()) else {
        return;
    };
    dispatch::exited();
    set_id(&view, 0);
    if dispatch::uninstall().is_some() {
        // It has said why. There is no caller to hand a panic to.
        std::process::abort();
    }
}

/// Starts the program once its view is in a window and has a size.
fn host_ready(view: &AnyObject) {
    if ready(view) {
        apple::after_frame(host_start);
    }
}

fn ready(view: &AnyObject) -> bool {
    let ivar = view.class().instance_variable(IVAR).expect("our class");
    // SAFETY: as in `set_id`; the view is live, on the main thread.
    unsafe {
        let r: NSRect = msg_send![view, bounds];
        let window: Id = msg_send![view, window];
        *ivar.load::<u64>(view) == WAITING
            && r.size.width > 0.0
            && r.size.height > 0.0
            && !window.is_null()
    }
}

/// Opening a renderer can take seconds, so not from inside the app's layout:
/// its own views would not show until then.
fn host_start() {
    // It may have been taken away, or swapped for another, since.
    if let Some(view) = HOST.with(|h| h.borrow().clone())
        && ready(&view)
    {
        set_id(&view, 0);
        dispatch::started();
        dispatch::send(Event::Resumed);
    }
}

/// The program's window, which is the one its view is in.
fn adopt(view: Retained<AnyObject>, a: &WindowAttributes) -> crate::Window {
    let id = WindowId::next();
    let state = Arc::new(State::new(id));
    // SAFETY: live objects, on the main thread, each message with the types
    // its header gives. The delegate's methods are what notifications call.
    unsafe {
        let window: Id = msg_send![&*view, window];
        let delegate: Retained<AnyObject> = msg_send![window_delegate_class(), new];
        set_id(&delegate, id.0);
        let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
        for (name, method) in [
            (
                "NSWindowDidChangeScreenNotification",
                sel!(windowDidChangeScreen:),
            ),
            (
                "NSWindowDidChangeBackingPropertiesNotification",
                sel!(windowDidChangeBackingProperties:),
            ),
            (
                "NSWindowDidEnterFullScreenNotification",
                sel!(windowDidEnterFullScreen:),
            ),
            (
                "NSWindowDidExitFullScreenNotification",
                sel!(windowDidExitFullScreen:),
            ),
            ("NSWindowDidResizeNotification", sel!(windowDidResize:)),
            ("NSWindowDidMoveNotification", sel!(windowDidMove:)),
            (
                "NSWindowDidBecomeKeyNotification",
                sel!(windowDidBecomeKey:),
            ),
            (
                "NSWindowDidResignKeyNotification",
                sel!(windowDidResignKey:),
            ),
            (
                "NSWindowDidChangeOcclusionStateNotification",
                sel!(windowDidChangeOcclusionState:),
            ),
        ] {
            let _: () = msg_send![center, addObserver: &*delegate, selector: method,
                name: &*NSString::from_str(name), object: window];
        }
        let _: () = msg_send![window, setAcceptsMouseMovedEvents: true];
        let _: bool = msg_send![window, makeFirstResponder: &*view];
        if a.transparent {
            let clear: Id = msg_send![class!(NSColor), clearColor];
            let _: () = msg_send![window, setOpaque: false];
            let _: () = msg_send![window, setBackgroundColor: clear];
        }
        set_id(&view, id.0);
        let key: bool = msg_send![window, isKeyWindow];
        state.now().focused = key;
        keep(state, None, view, delegate, a)
    }
}

/// Reads what the window is now, and has it found by its id.
unsafe fn keep(
    state: Arc<State>,
    own: Option<Retained<AnyObject>>,
    view: Retained<AnyObject>,
    delegate: Retained<AnyObject>,
    a: &WindowAttributes,
) -> crate::Window {
    let id = state.id;
    let at = Retained::as_ptr(&view) as usize;
    let win = Rc::new(Win {
        state: state.clone(),
        own,
        body: RefCell::new(view.clone()),
        split: RefCell::default(),
        strips: RefCell::default(),
        popover: RefCell::default(),
        anywhere: Cell::new(false),
        elements: RefCell::default(),
        view,
        delegate,
        cursor: Cell::new(CursorIcon::Default),
        cursor_visible: Cell::new(true),
        inside: Cell::new(false),
        ime: RefCell::default(),
        held: RefCell::default(),
        modifiers: Cell::default(),
        transparent: a.transparent,
        mac: RefCell::new(chrome::plain(a.looks.kind)),
    });
    if let Some(window) = win.window() {
        // SAFETY: live objects, on the main thread.
        unsafe {
            let mut now = state.now();
            now.scale = msg_send![&*window, backingScaleFactor];
            now.size = view_size(&win.view, now.scale);
            now.theme = Some(theme(&win.view));
            now.refresh_rate = refresh_rate(&window);
            now.position = Some(position(&window));
        }
    }
    WINDOWS.with(|w| w.borrow_mut().insert(id.0, win));
    crate::Window::new(state, Window { id, view: at })
}

fn open(a: WindowAttributes) -> Result<crate::Window, Error> {
    let id = WindowId::next();
    let state = Arc::new(State::new(id));
    // SAFETY: AppKit objects made and used on the main thread, each message
    // with the types its header gives.
    unsafe {
        let screen: Id = msg_send![class!(NSScreen), mainScreen];
        let scale: f64 = if screen.is_null() {
            1.0
        } else {
            msg_send![screen, backingScaleFactor]
        };
        let size = a.size().to_logical(scale);
        let mut style = 0;
        if a.decorations {
            style |= TITLED | CLOSABLE | MINIATURIZABLE;
        }
        if a.resizable {
            style |= RESIZABLE;
        }
        let (class, bits) = chrome::kind(a.looks.kind);
        style |= bits;
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(size.width, size.height));
        let window: Allocated<AnyObject> = msg_send![class, alloc];
        let window: Option<Retained<AnyObject>> = msg_send![window,
            initWithContentRect: rect, styleMask: style, backing: 2usize, defer: false];
        let window = window.ok_or_else(|| Error::new("AppKit made no window"))?;
        let _: () = msg_send![&*window, setReleasedWhenClosed: false];
        let _: () = msg_send![&*window, setAcceptsMouseMovedEvents: true];
        let _: () = msg_send![&*window, setTitle: &*NSString::from_str(&a.title)];
        if a.looks.kind != Kind::Window {
            let _: () = msg_send![&*window, setFloatingPanel: true];
            // It would go when another app comes to the front.
            let _: () = msg_send![&*window, setHidesOnDeactivate: false];
        }

        let view = make_view(rect);
        set_id(&view, id.0);

        let delegate: Retained<AnyObject> = msg_send![window_delegate_class(), new];
        set_id(&delegate, id.0);
        let _: () = msg_send![&*window, setDelegate: &*delegate];
        // Not heard of yet: `state` is filled in, and then changes are news.
        let _: () = msg_send![&*window, setContentView: &*view];
        let _: bool = msg_send![&*window, makeFirstResponder: &*view];
        if let Some(s) = a.min_inner_size {
            let s = s.to_logical(scale);
            let _: () = msg_send![&*window, setContentMinSize: NSSize::new(s.width, s.height)];
        }
        match a.position {
            Some(p) => set_position(&window, p),
            None => {
                let _: () = msg_send![&*window, center];
            }
        }

        let out = keep(state, Some(window.clone()), view, delegate, &a);
        let mut looks = a.looks.clone();
        if a.under_title_bar && looks.title_bar == TitleBar::Standard {
            looks.title_bar = TitleBar::ButtonsOnly;
        }
        if let Some(w) = win(id.0) {
            chrome::dress(&w, looks)?;
        }
        // Where it was last time, or else in the middle: the bars have made
        // it taller.
        let was = a.looks.remember.as_deref().map(NSString::from_str);
        let back = was.as_ref().is_some_and(|name| {
            let back: bool = msg_send![&*window, setFrameUsingName: &**name];
            let _: bool = msg_send![&*window, setFrameAutosaveName: &**name];
            back
        });
        if a.position.is_none() && a.looks.display.is_none() && !back {
            let _: () = msg_send![&*window, center];
        }
        if a.maximized {
            let _: () = msg_send![&*window, zoom: null_mut::<AnyObject>()];
        }
        if a.visible {
            let _: () = msg_send![&*window, makeKeyAndOrderFront: null_mut::<AnyObject>()];
        }
        if a.fullscreen {
            let _: () = msg_send![&*window, toggleFullScreen: null_mut::<AnyObject>()];
        }
        Ok(out)
    }
}

/// Does what a [`crate::Window`] was asked, on the main thread.
fn obey(id: u64, command: Command) -> Result<(), Error> {
    let Some(w) = win(id) else { return Ok(()) };
    let window = w.window();
    let view = &*w.view;
    let nil = null_mut::<AnyObject>();
    // SAFETY: live objects (`w` keeps them), on the main thread, each message
    // with the types its header gives.
    unsafe {
        if let Command::Close = command {
            // Out of the map first: closing calls the delegate back.
            WINDOWS.with(|m| m.borrow_mut().remove(&id));
            set_id(view, 0);
            panes::close_popover(&w);
            let center: Id = msg_send![class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![center, removeObserver: &*w.delegate];
            if let Some(window) = &w.own {
                let _: () = msg_send![&**window, setDelegate: nil];
                let _: () = msg_send![&**window, close];
            }
            dispatch::window(WindowId(id), WindowEvent::Destroyed);
            return Ok(());
        }
        let Some(window) = window else {
            return Err(Error::new("the view is in no window"));
        };
        let window = &*window;
        match command {
            Command::Title(t) => {
                let _: () = msg_send![window, setTitle: &*NSString::from_str(&t)];
            }
            Command::InnerSize(s) => {
                let s = s.to_logical(scale(&w));
                let _: () = msg_send![window, setContentSize: NSSize::new(s.width, s.height)];
            }
            Command::MinInnerSize(s) => {
                let s = s.map_or(NSSize::new(0.0, 0.0), |s| {
                    let s = s.to_logical(scale(&w));
                    NSSize::new(s.width, s.height)
                });
                let _: () = msg_send![window, setContentMinSize: s];
            }
            Command::Position(p) => set_position(window, p),
            Command::Visible(true) => {
                let _: () = msg_send![window, makeKeyAndOrderFront: nil];
            }
            Command::Visible(false) => {
                let _: () = msg_send![window, orderOut: nil];
            }
            Command::Resizable(on) => {
                let style: usize = msg_send![window, styleMask];
                let style = if on {
                    style | RESIZABLE
                } else {
                    style & !RESIZABLE
                };
                let _: () = msg_send![window, setStyleMask: style];
            }
            Command::Cursor(icon) => {
                w.cursor.set(icon);
                show_cursor(&w);
            }
            Command::CursorVisible(on) => {
                w.cursor_visible.set(on);
                show_cursor(&w);
            }
            Command::Grab(mode) => {
                let connected = u32::from(mode != CursorGrabMode::Locked);
                let e = CGAssociateMouseAndMouseCursorPosition(connected);
                if e != 0 {
                    return Err(Error::new(format!("the pointer is not grabbed: {e}")));
                }
            }
            Command::ImeAllowed(on) => {
                let (was, ended) = {
                    let mut ime = w.ime.borrow_mut();
                    let was = std::mem::replace(&mut ime.allowed, on);
                    let ended = !on && std::mem::take(&mut ime.enabled);
                    if !on {
                        ime.marked.clear();
                    }
                    (was, ended)
                };
                if was && !on {
                    let context: Id = msg_send![view, inputContext];
                    let _: () = msg_send![context, discardMarkedText];
                }
                if ended {
                    ime_event(&w, Ime::Disabled);
                }
            }
            Command::ImeArea(p, s) => {
                let k = scale(&w);
                w.ime.borrow_mut().area = Some(NSRect::new(
                    NSPoint::new(p.x / k, p.y / k),
                    NSSize::new(s.width / k, s.height / k),
                ));
                let context: Id = msg_send![view, inputContext];
                let _: () = msg_send![context, invalidateCharacterCoordinates];
            }
            Command::Maximized(on) => {
                let is: bool = msg_send![window, isZoomed];
                if is != on {
                    let _: () = msg_send![window, zoom: nil];
                }
                refresh(&w);
            }
            Command::Minimized(true) => {
                let _: () = msg_send![window, miniaturize: nil];
            }
            Command::Minimized(false) => {
                let _: () = msg_send![window, deminiaturize: nil];
            }
            Command::Fullscreen(on) => {
                let style: usize = msg_send![window, styleMask];
                if (style & FULL_SCREEN != 0) != on {
                    let _: () = msg_send![window, toggleFullScreen: nil];
                }
            }
            Command::Looks(looks) => chrome::dress(&w, *looks)?,
            Command::Drag => {
                let event: Id = msg_send![app(), currentEvent];
                if event.is_null() {
                    return Err(Error::new("no press for the window to follow"));
                }
                let _: () = msg_send![window, performWindowDragWithEvent: event];
            }
            Command::Focus => {
                let _: () = msg_send![app(), activateIgnoringOtherApps: true];
                let _: () = msg_send![window, makeKeyAndOrderFront: nil];
            }
            Command::Close => {}
        }
    }
    Ok(())
}

// What AppKit says of a window.

fn scale(w: &Win) -> f64 {
    w.state.now().scale
}

unsafe fn view_size(view: &AnyObject, scale: f64) -> PhysicalSize<u32> {
    // SAFETY: a live view, on the main thread.
    let r: NSRect = unsafe { msg_send![view, bounds] };
    PhysicalSize::new(
        (r.size.width * scale).round() as u32,
        (r.size.height * scale).round() as u32,
    )
}

unsafe fn theme(view: &AnyObject) -> Theme {
    // SAFETY: a live view, on the main thread.
    unsafe {
        let names = objc2_foundation::NSArray::from_retained_slice(&[
            NSString::from_str("NSAppearanceNameAqua"),
            NSString::from_str("NSAppearanceNameDarkAqua"),
        ]);
        let appearance: Id = msg_send![view, effectiveAppearance];
        let best: Id = msg_send![appearance, bestMatchFromAppearancesWithNames: &*names];
        if string(best).contains("Dark") {
            Theme::Dark
        } else {
            Theme::Light
        }
    }
}

unsafe fn refresh_rate(window: &AnyObject) -> Option<f32> {
    // SAFETY: a live window, on the main thread.
    unsafe {
        let screen: Id = msg_send![window, screen];
        if screen.is_null() {
            return None;
        }
        let hz: isize = msg_send![screen, maximumFramesPerSecond];
        (hz > 0).then_some(hz as f32)
    }
}

/// The height of the display AppKit measures from the bottom of.
unsafe fn desktop_height() -> f64 {
    // SAFETY: on the main thread; the first screen is the one with the menu.
    unsafe {
        let screens: Id = msg_send![class!(NSScreen), screens];
        let n: usize = msg_send![screens, count];
        if n == 0 {
            return 0.0;
        }
        let first: Id = msg_send![screens, objectAtIndex: 0usize];
        let r: NSRect = msg_send![first, frame];
        r.size.height
    }
}

unsafe fn position(window: &AnyObject) -> PhysicalPosition<i32> {
    // SAFETY: a live window, on the main thread.
    unsafe {
        let r: NSRect = msg_send![window, frame];
        let k: f64 = msg_send![window, backingScaleFactor];
        let top = desktop_height() - (r.origin.y + r.size.height);
        PhysicalPosition::new((r.origin.x * k).round() as i32, (top * k).round() as i32)
    }
}

unsafe fn set_position(window: &AnyObject, p: Position) {
    // SAFETY: a live window, on the main thread.
    unsafe {
        let k: f64 = msg_send![window, backingScaleFactor];
        let p = p.to_physical(k);
        let at = NSPoint::new(p.x / k, desktop_height() - p.y / k);
        let _: () = msg_send![window, setFrameTopLeftPoint: at];
    }
}

/// Has the system load one of its frameworks, for what few programs use.
fn framework(name: &str) {
    unsafe extern "C" {
        fn dlopen(path: *const std::ffi::c_char, mode: i32) -> *mut c_void;
    }
    let path = format!("/System/Library/Frameworks/{name}.framework/{name}\0");
    // SAFETY: a path that ends; RTLD_LAZY. It stays loaded.
    if unsafe { dlopen(path.as_ptr().cast(), 1) }.is_null() {
        log::warn!("this macOS has no {name}");
    }
}

/// Takes in the window's size, density and state, telling what is new.
fn refresh(w: &Win) {
    let Some(window) = w.window() else { return };
    // SAFETY: live objects, on the main thread.
    let (scale, size) = unsafe {
        let scale: f64 = msg_send![&*window, backingScaleFactor];
        let style: usize = msg_send![&*window, styleMask];
        let zoomed: bool = msg_send![&*window, isZoomed];
        let mut now = w.state.now();
        now.refresh_rate = refresh_rate(&window).or(now.refresh_rate);
        now.fullscreen = style & FULL_SCREEN != 0;
        now.maximized = zoomed;
        (scale, view_size(&w.view, scale))
    };
    w.state.rescaled(scale);
    w.state.resized(size);
}

fn cursor_object(icon: CursorIcon) -> Id {
    use CursorIcon as C;
    let private = |name: Sel| -> Option<Id> {
        // SAFETY: asked for only if the class has it.
        unsafe {
            let has: bool = msg_send![class!(NSCursor), respondsToSelector: name];
            has.then(|| {
                let c: Id = msg_send![class!(NSCursor), performSelector: name];
                c
            })
        }
    };
    let cursor = match icon {
        C::Pointer => sel!(pointingHandCursor),
        C::Crosshair | C::Cell => sel!(crosshairCursor),
        C::Text => sel!(IBeamCursor),
        C::VerticalText => sel!(IBeamCursorForVerticalLayout),
        C::Alias => sel!(dragLinkCursor),
        C::Copy => sel!(dragCopyCursor),
        C::ContextMenu => sel!(contextualMenuCursor),
        C::Move | C::AllScroll | C::Grab => sel!(openHandCursor),
        C::Grabbing => sel!(closedHandCursor),
        C::NoDrop | C::NotAllowed => sel!(operationNotAllowedCursor),
        C::EResize | C::WResize | C::EwResize | C::ColResize => sel!(resizeLeftRightCursor),
        C::NResize | C::SResize | C::NsResize | C::RowResize => sel!(resizeUpDownCursor),
        // AppKit has these and does not say so; the arrow if it stops.
        C::NeResize | C::SwResize | C::NeswResize => sel!(_windowResizeNorthEastSouthWestCursor),
        C::NwResize | C::SeResize | C::NwseResize => sel!(_windowResizeNorthWestSouthEastCursor),
        C::Help => sel!(_helpCursor),
        C::ZoomIn => sel!(_zoomInCursor),
        C::ZoomOut => sel!(_zoomOutCursor),
        C::Progress | C::Wait => sel!(busyButClickableCursor),
        C::Default => sel!(arrowCursor),
    };
    private(cursor)
        .filter(|c| !c.is_null())
        // SAFETY: a public class method.
        .unwrap_or_else(|| unsafe { msg_send![class!(NSCursor), arrowCursor] })
}

/// A cursor with nothing in it. `[NSCursor hide]` hides it everywhere, and
/// has to be undone exactly as often.
fn no_cursor() -> Id {
    thread_local! {
        static NONE: OnceLock<Retained<AnyObject>> = const { OnceLock::new() };
    }
    NONE.with(|c| {
        let c = c.get_or_init(|| {
            // SAFETY: an empty image and a cursor of it, on the main thread.
            unsafe {
                let image: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
                let image: Retained<AnyObject> =
                    msg_send![image, initWithSize: NSSize::new(16.0, 16.0)];
                let cursor: Allocated<AnyObject> = msg_send![class!(NSCursor), alloc];
                msg_send![cursor, initWithImage: &*image, hotSpot: NSPoint::new(0.0, 0.0)]
            }
        });
        Retained::as_ptr(c).cast_mut()
    })
}

fn show_cursor(w: &Win) {
    // SAFETY: live objects, on the main thread.
    unsafe {
        if let Some(window) = w.window() {
            let _: () = msg_send![&*window, invalidateCursorRectsForView: &*w.view];
        }
        if w.inside.get() {
            let _: () = msg_send![current_cursor(w), set];
        }
    }
}

fn current_cursor(w: &Win) -> Id {
    if w.cursor_visible.get() {
        cursor_object(w.cursor.get())
    } else {
        no_cursor()
    }
}

// Classes. Each is made once and lives as long as the process.

const IVAR: &CStr = c"threersWindow";

fn set_id(object: &AnyObject, id: u64) {
    let ivar = object.class().instance_variable(IVAR).expect("our class");
    // SAFETY: a `u64` that only this module touches, on the main thread.
    unsafe { *ivar.load_ptr::<u64>(object) = id };
}

fn this(object: &AnyObject) -> Option<Rc<Win>> {
    let ivar = object.class().instance_variable(IVAR)?;
    // SAFETY: as in `set_id`; zeroed when made, and no window is 0.
    win(unsafe { *ivar.load::<u64>(object) })
}

fn make(
    cell: &'static OnceLock<&'static AnyClass>,
    name: &CStr,
    parent: &AnyClass,
    fill: impl FnOnce(&mut ClassBuilder),
) -> &'static AnyClass {
    cell.get_or_init(|| {
        let mut b = ClassBuilder::new(name, parent)
            .unwrap_or_else(|| panic!("a class called {name:?} is already there"));
        fill(&mut b);
        b.register()
    })
}

fn application_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    /// AppKit does not tell a window of a key released while ⌘ is held.
    unsafe extern "C-unwind" fn send_event(app: &AnyObject, _: Sel, event: Id) {
        // SAFETY: AppKit's event, on the main thread.
        unsafe {
            let kind: usize = msg_send![event, type];
            let flags: usize = msg_send![event, modifierFlags];
            if kind == KEY_UP && flags & FLAG_COMMAND != 0 {
                let window: Id = msg_send![app, keyWindow];
                if !window.is_null() {
                    let _: () = msg_send![window, sendEvent: event];
                }
            } else {
                let _: () = msg_send![super(app, class!(NSApplication)), sendEvent: event];
            }
        }
    }
    make(
        &CLASS,
        c"ThreersApplication",
        class!(NSApplication),
        |b| unsafe {
            b.add_method(
                sel!(sendEvent:),
                send_event as unsafe extern "C-unwind" fn(_, _, _),
            );
            input::add_app_methods(b);
        },
    )
}

fn app_delegate_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    unsafe extern "C-unwind" fn launched(_: &AnyObject, _: Sel, _: Id) {
        LAUNCHED.set(true);
        // SAFETY: AppKit calls on the main thread.
        unsafe {
            let app = app();
            // An app in a bundle says for itself, in its Info.plist, whether
            // it is in the Dock.
            let bundle: Id = msg_send![class!(NSBundle), mainBundle];
            let bundled: Id = msg_send![bundle, bundleIdentifier];
            if bundled.is_null() && app::kind().is_none() {
                let _: bool = msg_send![app, setActivationPolicy: 0isize];
            }
            if app::kind() != Some(AppKind::Background) {
                let _: () = msg_send![app, activateIgnoringOtherApps: true];
            }
            let _: () = msg_send![class!(NSWindow), setAllowsAutomaticWindowTabbing: false];
            // A key held repeats, rather than offering its accents.
            let defaults: Id = msg_send![class!(NSUserDefaults), standardUserDefaults];
            let no: Id = msg_send![class!(NSNumber), numberWithBool: false];
            let set: Id = msg_send![class!(NSDictionary), dictionaryWithObject: no,
                forKey: &*NSString::from_str("ApplePressAndHoldEnabled")];
            let _: () = msg_send![defaults, registerDefaults: set];
            // The menu every app has, if the program has made none.
            let has: Id = msg_send![app, mainMenu];
            if has.is_null() {
                app::menu_bar(app, &[]);
            }
            system::listen();
        }
        dispatch::started();
        dispatch::send(Event::Resumed);
        app::launched();
    }
    unsafe extern "C-unwind" fn terminating(_: &AnyObject, _: Sel, _: Id) {
        dispatch::exited();
    }
    make(
        &CLASS,
        c"ThreersAppDelegate",
        class!(NSObject),
        |b| unsafe {
            b.add_method(
                sel!(applicationDidFinishLaunching:),
                launched as unsafe extern "C-unwind" fn(_, _, _),
            );
            b.add_method(
                sel!(applicationWillTerminate:),
                terminating as unsafe extern "C-unwind" fn(_, _, _),
            );
            app::add_delegate_methods(b);
        },
    )
}

/// One without a title bar would take no keys.
fn take_keys(b: &mut ClassBuilder) {
    unsafe extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    for s in [sel!(canBecomeKeyWindow), sel!(canBecomeMainWindow)] {
        // SAFETY: the type NSWindow gives them.
        unsafe { b.add_method(s, yes as unsafe extern "C-unwind" fn(_, _) -> _) };
    }
    // SAFETY: the same.
    unsafe {
        b.add_method(
            sel!(constrainFrameRect:toScreen:),
            place::constrain as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
    }
}

fn window_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    make(&CLASS, c"ThreersWindow", class!(NSWindow), |b| {
        take_keys(b);
        place::add_tab_methods(b);
    })
}

fn panel_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    make(&CLASS, c"ThreersPanel", class!(NSPanel), take_keys)
}

fn window_delegate_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    type Told<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id);
    unsafe extern "C-unwind" fn should_close(t: &AnyObject, _: Sel, _: Id) -> Bool {
        if let Some(w) = this(t) {
            dispatch::window(w.state.id, WindowEvent::CloseRequested);
        }
        Bool::NO
    }
    unsafe extern "C-unwind" fn changed(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t) {
            chrome::lay_out(&w);
            refresh(&w);
        }
    }
    unsafe extern "C-unwind" fn moved(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t)
            && let Some(window) = w.window()
        {
            // SAFETY: a live window, on the main thread.
            w.state.moved(unsafe { position(&window) });
        }
    }
    unsafe extern "C-unwind" fn key(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t) {
            w.state.focus(true);
        }
    }
    unsafe extern "C-unwind" fn not_key(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t) {
            // What is released elsewhere is not told here.
            w.held.borrow_mut().clear();
            if !w.modifiers.replace(ModifiersState::default()).is_empty() {
                dispatch::window(
                    w.state.id,
                    WindowEvent::ModifiersChanged(ModifiersState::default()),
                );
            }
            w.state.focus(false);
        }
    }
    unsafe extern "C-unwind" fn occlusion(t: &AnyObject, _: Sel, _: Id) {
        if let Some(w) = this(t)
            && let Some(window) = w.window()
        {
            // SAFETY: a live window, on the main thread.
            let state: usize = unsafe { msg_send![&*window, occlusionState] };
            w.state.occluded(state & 2 == 0);
        }
    }
    make(
        &CLASS,
        c"ThreersWindowDelegate",
        class!(NSObject),
        |b| unsafe {
            b.add_ivar::<u64>(IVAR);
            b.add_method(
                sel!(windowShouldClose:),
                should_close as unsafe extern "C-unwind" fn(_, _, _) -> _,
            );
            for s in [
                sel!(windowDidResize:),
                sel!(windowDidChangeBackingProperties:),
                sel!(windowDidChangeScreen:),
                sel!(windowDidEnterFullScreen:),
                sel!(windowDidExitFullScreen:),
            ] {
                b.add_method(s, changed as Told<'_>);
            }
            chrome::add_toolbar_methods(b);
            b.add_method(sel!(popoverDidClose:), panes::popover_closed as Told<'_>);
            b.add_method(sel!(windowDidMove:), moved as Told<'_>);
            b.add_method(sel!(windowDidBecomeKey:), key as Told<'_>);
            b.add_method(sel!(windowDidResignKey:), not_key as Told<'_>);
            b.add_method(sel!(windowDidChangeOcclusionState:), occlusion as Told<'_>);
        },
    )
}

fn view_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    type Handle<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel, Id);
    type Ask<'a> = unsafe extern "C-unwind" fn(&'a AnyObject, Sel) -> Bool;

    unsafe extern "C-unwind" fn yes(_: &AnyObject, _: Sel) -> Bool {
        Bool::YES
    }
    unsafe extern "C-unwind" fn yes_to(_: &AnyObject, _: Sel, _: Id) -> Bool {
        Bool::YES
    }
    make(&CLASS, c"ThreersView", class!(NSView), |b| unsafe {
        b.add_ivar::<u64>(IVAR);
        if let Some(p) = AnyProtocol::get(c"NSTextInputClient") {
            b.add_protocol(p);
        }
        b.add_method(sel!(isFlipped), yes as Ask<'_>);
        b.add_method(sel!(acceptsFirstResponder), yes as Ask<'_>);
        b.add_method(
            sel!(acceptsFirstMouse:),
            yes_to as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(
            sel!(drawRect:),
            draw_rect as unsafe extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(setFrameSize:),
            set_frame_size as unsafe extern "C-unwind" fn(_, _, _),
        );
        b.add_method(
            sel!(viewDidMoveToWindow),
            moved_to_window as unsafe extern "C-unwind" fn(_, _),
        );
        b.add_method(
            sel!(resetCursorRects),
            reset_cursor_rects as unsafe extern "C-unwind" fn(_, _),
        );
        b.add_method(
            sel!(viewDidChangeEffectiveAppearance),
            appearance as unsafe extern "C-unwind" fn(_, _),
        );
        for (s, f) in [
            (sel!(mouseDown:), mouse_down as Handle<'_>),
            (sel!(rightMouseDown:), mouse_down),
            (sel!(otherMouseDown:), mouse_down),
            (sel!(mouseUp:), mouse_up),
            (sel!(rightMouseUp:), mouse_up),
            (sel!(otherMouseUp:), mouse_up),
            (sel!(mouseMoved:), mouse_moved),
            (sel!(mouseDragged:), mouse_moved),
            (sel!(rightMouseDragged:), mouse_moved),
            (sel!(otherMouseDragged:), mouse_moved),
            (sel!(mouseEntered:), mouse_entered),
            (sel!(mouseExited:), mouse_exited),
            (sel!(scrollWheel:), scroll_wheel),
            (sel!(magnifyWithEvent:), magnify),
            (sel!(rotateWithEvent:), rotate),
            (sel!(keyDown:), key_down),
            (sel!(keyUp:), key_up),
            (sel!(flagsChanged:), flags_changed),
        ] {
            b.add_method(s, f);
        }
        input::add_view_methods(b);
        // NSTextInputClient
        b.add_method(sel!(hasMarkedText), has_marked as Ask<'_>);
        b.add_method(
            sel!(markedRange),
            marked_range as unsafe extern "C-unwind" fn(_, _) -> _,
        );
        b.add_method(
            sel!(selectedRange),
            selected_range as unsafe extern "C-unwind" fn(_, _) -> _,
        );
        b.add_method(
            sel!(setMarkedText:selectedRange:replacementRange:),
            set_marked as unsafe extern "C-unwind" fn(_, _, _, _, _),
        );
        b.add_method(
            sel!(unmarkText),
            unmark as unsafe extern "C-unwind" fn(_, _),
        );
        b.add_method(
            sel!(validAttributesForMarkedText),
            attributes as unsafe extern "C-unwind" fn(_, _) -> _,
        );
        b.add_method(
            sel!(attributedSubstringForProposedRange:actualRange:),
            substring as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(characterIndexForPoint:),
            index_at as unsafe extern "C-unwind" fn(_, _, _) -> _,
        );
        b.add_method(
            sel!(firstRectForCharacterRange:actualRange:),
            first_rect as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
        );
        b.add_method(
            sel!(insertText:replacementRange:),
            insert_text as unsafe extern "C-unwind" fn(_, _, _, _),
        );
        b.add_method(
            sel!(doCommandBySelector:),
            do_command as unsafe extern "C-unwind" fn(_, _, _),
        );
    })
}

// The view's methods. SAFETY, for them all: AppKit calls them on the main
// thread with the objects its headers say, live for the call.

unsafe extern "C-unwind" fn draw_rect(t: &AnyObject, _: Sel, _: NSRect) {
    if let Some(w) = this(t) {
        dispatch::redraw_now(&w.state);
    }
}

unsafe extern "C-unwind" fn set_frame_size(t: &AnyObject, _: Sel, size: NSSize) {
    let _: () = unsafe { msg_send![super(t, class!(NSView)), setFrameSize: size] };
    if let Some(w) = this(t) {
        refresh(&w);
        // Drawn again in the transaction that shows it at this size.
        let _: () = unsafe { msg_send![t, setNeedsDisplay: true] };
    } else {
        host_ready(t);
    }
}

unsafe extern "C-unwind" fn moved_to_window(t: &AnyObject, _: Sel) {
    match this(t) {
        // SwiftUI took it out of one window and put it in another.
        Some(w) => refresh(&w),
        None => host_ready(t),
    }
}

unsafe extern "C-unwind" fn reset_cursor_rects(t: &AnyObject, _: Sel) {
    if let Some(w) = this(t) {
        unsafe {
            let r: NSRect = msg_send![t, bounds];
            let _: () = msg_send![t, addCursorRect: r, cursor: current_cursor(&w)];
        }
    }
}

unsafe extern "C-unwind" fn appearance(t: &AnyObject, _: Sel) {
    if let Some(w) = this(t) {
        w.state.themed(unsafe { theme(t) });
    }
}

unsafe fn location(w: &Win, event: Id) -> PhysicalPosition<f64> {
    unsafe {
        let p: NSPoint = msg_send![event, locationInWindow];
        let p: NSPoint = msg_send![&*w.view, convertPoint: p, fromView: null_mut::<AnyObject>()];
        let k = scale(w);
        PhysicalPosition::new(p.x * k, p.y * k)
    }
}

unsafe fn pointer_at(w: &Win, event: Id) {
    let position = unsafe { location(w, event) };
    dispatch::window(w.state.id, WindowEvent::CursorMoved { position });
}

unsafe fn button(t: &AnyObject, event: Id, state: ElementState) {
    let Some(w) = this(t) else { return };
    let n: isize = unsafe { msg_send![event, buttonNumber] };
    let button = match n {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        n => MouseButton::Other(n as u16),
    };
    unsafe {
        modifiers(&w, event);
        input::pen(&w, event);
        // A press can come where no move led, as after a menu closes.
        pointer_at(&w, event);
    }
    dispatch::window(w.state.id, WindowEvent::MouseInput { state, button });
}

unsafe extern "C-unwind" fn mouse_down(t: &AnyObject, _: Sel, event: Id) {
    unsafe { button(t, event, ElementState::Pressed) }
}

unsafe extern "C-unwind" fn mouse_up(t: &AnyObject, _: Sel, event: Id) {
    unsafe { button(t, event, ElementState::Released) }
}

unsafe extern "C-unwind" fn mouse_moved(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    unsafe {
        modifiers(&w, event);
        input::pen(&w, event);
        let dx: f64 = msg_send![event, deltaX];
        let dy: f64 = msg_send![event, deltaY];
        if dx != 0.0 || dy != 0.0 {
            dispatch::send(Event::DeviceEvent {
                event: DeviceEvent::MouseMotion { delta: (dx, dy) },
            });
        }
        pointer_at(&w, event);
    }
}

unsafe extern "C-unwind" fn mouse_entered(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    if !w.inside.replace(true) {
        dispatch::window(w.state.id, WindowEvent::CursorEntered);
        unsafe { pointer_at(&w, event) };
    }
}

unsafe extern "C-unwind" fn mouse_exited(t: &AnyObject, _: Sel, _: Id) {
    let Some(w) = this(t) else { return };
    if w.inside.replace(false) {
        dispatch::window(w.state.id, WindowEvent::CursorLeft);
    }
}

/// NSEventPhase: began 1, changed 4, ended 8, cancelled 16, may begin 32.
fn phase(p: usize) -> TouchPhase {
    match p {
        1 | 32 => TouchPhase::Started,
        8 => TouchPhase::Ended,
        16 => TouchPhase::Cancelled,
        _ => TouchPhase::Moved,
    }
}

unsafe extern "C-unwind" fn scroll_wheel(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    unsafe {
        modifiers(&w, event);
        let x: f64 = msg_send![event, scrollingDeltaX];
        let y: f64 = msg_send![event, scrollingDeltaY];
        let precise: bool = msg_send![event, hasPreciseScrollingDeltas];
        let k = scale(&w);
        let delta = if precise {
            MouseScrollDelta::PixelDelta(PhysicalPosition::new(x * k, y * k))
        } else {
            MouseScrollDelta::LineDelta(x as f32, y as f32)
        };
        // Gliding on after the fingers have gone counts as moving still.
        let own: usize = msg_send![event, phase];
        let glide: usize = msg_send![event, momentumPhase];
        let phase = match (own, glide) {
            (0, 8) => TouchPhase::Ended,
            (0, _) => TouchPhase::Moved,
            (p, _) => phase(p),
        };
        dispatch::window(w.state.id, WindowEvent::MouseWheel { delta, phase });
    }
}

unsafe extern "C-unwind" fn magnify(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    let (delta, p): (f64, usize) =
        unsafe { (msg_send![event, magnification], msg_send![event, phase]) };
    let phase = phase(p);
    dispatch::window(w.state.id, WindowEvent::PinchGesture { delta, phase });
}

unsafe extern "C-unwind" fn rotate(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    let (delta, p): (f32, usize) = unsafe { (msg_send![event, rotation], msg_send![event, phase]) };
    let phase = phase(p);
    dispatch::window(w.state.id, WindowEvent::RotationGesture { delta, phase });
}

// Keys.

unsafe fn modifiers(w: &Win, event: Id) -> usize {
    let flags: usize = unsafe { msg_send![event, modifierFlags] };
    let now = ModifiersState {
        shift: flags & FLAG_SHIFT != 0,
        control: flags & FLAG_CONTROL != 0,
        alt: flags & FLAG_OPTION != 0,
        meta: flags & FLAG_COMMAND != 0,
    };
    if w.modifiers.replace(now) != now {
        dispatch::window(w.state.id, WindowEvent::ModifiersChanged(now));
    }
    flags
}

/// The key `event` is, and what it types.
unsafe fn key_event(event: Id, state: ElementState) -> KeyEvent {
    let (code, flags): (u16, usize) =
        unsafe { (msg_send![event, keyCode], msg_send![event, modifierFlags]) };
    let place = key_code(code);
    let physical_key = place.map_or(PhysicalKey::Unidentified(code.into()), PhysicalKey::Code);
    let command = flags & (FLAG_COMMAND | FLAG_CONTROL) != 0;
    let (typed, plain, repeat) = unsafe {
        (
            string(msg_send![event, characters]),
            string(msg_send![event, charactersIgnoringModifiers]),
            msg_send![event, isARepeat],
        )
    };
    // The numeric pad's Enter and Delete say so; everything that types a
    // character says which. AppKit gives function keys private characters.
    let printable = |s: &str| {
        !s.is_empty()
            && !s
                .chars()
                .any(|c| c.is_control() || ('\u{f700}'..='\u{f8ff}').contains(&c))
    };
    let (logical_key, text) = if let Some(n) = place.and_then(named) {
        (Key::Named(n), named_text(n).map(str::to_owned))
    } else if command && printable(&plain) {
        (Key::Character(plain), None)
    } else if printable(&typed) {
        (Key::Character(typed.clone()), Some(typed))
    } else if typed.is_empty() && !plain.is_empty() {
        // An accent, waiting for its letter.
        (Key::Dead(plain.chars().next()), None)
    } else if printable(&plain) {
        (Key::Character(plain), None)
    } else {
        (Key::Unidentified, None)
    };
    KeyEvent {
        physical_key,
        logical_key,
        text: text.filter(|_| state.is_pressed() && !command),
        location: place.map_or(KeyLocation::Standard, KeyLocation::of),
        state,
        repeat,
    }
}

unsafe extern "C-unwind" fn key_down(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    unsafe {
        modifiers(&w, event);
        let key = key_event(event, ElementState::Pressed);
        let composing = {
            let mut ime = w.ime.borrow_mut();
            ime.took = false;
            ime.typing = string(msg_send![event, characters]);
            ime.allowed.then(|| !ime.marked.is_empty())
        };
        if let Some(was_marked) = composing {
            let events: Id = msg_send![class!(NSArray), arrayWithObject: event];
            let _: () = msg_send![t, interpretKeyEvents: events];
            // The input method had it: while it composes, Return, Escape and
            // the arrows are its own too.
            if was_marked || w.ime.borrow().took {
                return;
            }
        }
        let code: u16 = msg_send![event, keyCode];
        w.held.borrow_mut().insert(code);
        dispatch::window(w.state.id, WindowEvent::KeyboardInput { event: key });
    }
}

unsafe extern "C-unwind" fn key_up(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    unsafe {
        modifiers(&w, event);
        let code: u16 = msg_send![event, keyCode];
        if w.held.borrow_mut().remove(&code) {
            let event = key_event(event, ElementState::Released);
            dispatch::window(w.state.id, WindowEvent::KeyboardInput { event });
        }
    }
}

unsafe extern "C-unwind" fn flags_changed(t: &AnyObject, _: Sel, event: Id) {
    let Some(w) = this(t) else { return };
    let code: u16 = unsafe { msg_send![event, keyCode] };
    let flags: usize = unsafe { msg_send![event, modifierFlags] };
    if let Some(place) = key_code(code) {
        use KeyCode as K;
        // Each side has a bit of its own, below the public ones; without it
        // the left's release while the right is held would look like nothing.
        let bit = match place {
            K::ControlLeft => 0x0001,
            K::ShiftLeft => 0x0002,
            K::ShiftRight => 0x0004,
            K::SuperLeft => 0x0008,
            K::SuperRight => 0x0010,
            K::AltLeft => 0x0020,
            K::AltRight => 0x0040,
            K::ControlRight => 0x2000,
            K::CapsLock => 1 << 16,
            K::Fn => 1 << 23,
            _ => 0,
        };
        if let Some(n) = named(place).filter(|_| bit != 0) {
            let pressed = flags & bit != 0;
            let event = KeyEvent {
                physical_key: PhysicalKey::Code(place),
                logical_key: Key::Named(n),
                text: None,
                location: KeyLocation::of(place),
                state: ElementState::of(pressed),
                repeat: false,
            };
            dispatch::window(w.state.id, WindowEvent::KeyboardInput { event });
        }
    }
    unsafe { modifiers(&w, event) };
}

// Input methods: NSTextInputClient.

fn ime_event(w: &Win, ime: Ime) {
    dispatch::window(w.state.id, WindowEvent::Ime(ime));
}

fn enable(w: &Win) {
    let first = !std::mem::replace(&mut w.ime.borrow_mut().enabled, true);
    if first {
        ime_event(w, Ime::Enabled);
    }
}

/// Bytes into `s` for `n` of the UTF-16 units AppKit counts in.
fn utf8_offset(s: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= n {
            return i;
        }
        units += c.len_utf16();
    }
    s.len()
}

unsafe extern "C-unwind" fn has_marked(t: &AnyObject, _: Sel) -> Bool {
    Bool::new(this(t).is_some_and(|w| !w.ime.borrow().marked.is_empty()))
}

unsafe extern "C-unwind" fn marked_range(t: &AnyObject, _: Sel) -> NSRange {
    let n = this(t).map_or(0, |w| w.ime.borrow().marked.encode_utf16().count());
    if n == 0 {
        NSRange::new(NOT_FOUND, 0)
    } else {
        NSRange::new(0, n)
    }
}

unsafe extern "C-unwind" fn selected_range(_: &AnyObject, _: Sel) -> NSRange {
    NSRange::new(0, 0)
}

unsafe extern "C-unwind" fn set_marked(
    t: &AnyObject,
    _: Sel,
    text: Id,
    selected: NSRange,
    _: NSRange,
) {
    let Some(w) = this(t) else { return };
    let text = unsafe { string(text) };
    let cursor = (selected.location != NOT_FOUND && !text.is_empty()).then(|| {
        (
            utf8_offset(&text, selected.location),
            utf8_offset(&text, selected.location.saturating_add(selected.length)),
        )
    });
    {
        let mut ime = w.ime.borrow_mut();
        ime.took = true;
        ime.marked.clone_from(&text);
    }
    enable(&w);
    ime_event(&w, Ime::Preedit(text, cursor));
}

unsafe extern "C-unwind" fn unmark(t: &AnyObject, _: Sel) {
    let Some(w) = this(t) else { return };
    let had = !std::mem::take(&mut w.ime.borrow_mut().marked).is_empty();
    unsafe {
        let context: Id = msg_send![t, inputContext];
        let _: () = msg_send![context, discardMarkedText];
    }
    if had {
        ime_event(&w, Ime::Preedit(String::new(), None));
    }
}

unsafe extern "C-unwind" fn attributes(_: &AnyObject, _: Sel) -> Id {
    unsafe { msg_send![class!(NSArray), array] }
}

unsafe extern "C-unwind" fn substring(_: &AnyObject, _: Sel, _: NSRange, _: *mut NSRange) -> Id {
    null_mut()
}

unsafe extern "C-unwind" fn index_at(_: &AnyObject, _: Sel, _: NSPoint) -> usize {
    NOT_FOUND
}

unsafe extern "C-unwind" fn first_rect(
    t: &AnyObject,
    _: Sel,
    _: NSRange,
    _: *mut NSRange,
) -> NSRect {
    let zero = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
    let Some(w) = this(t) else { return zero };
    let Some(window) = w.window() else {
        return zero;
    };
    let r = w.ime.borrow().area.unwrap_or(zero);
    unsafe {
        let r: NSRect = msg_send![t, convertRect: r, toView: null_mut::<AnyObject>()];
        msg_send![&*window, convertRectToScreen: r]
    }
}

unsafe extern "C-unwind" fn insert_text(t: &AnyObject, _: Sel, text: Id, _: NSRange) {
    let Some(w) = this(t) else { return };
    let text = unsafe { string(text) };
    let (had, plain) = {
        let mut ime = w.ime.borrow_mut();
        let had = !std::mem::take(&mut ime.marked).is_empty();
        // What the key types by itself is told as a key.
        let plain = !had && text == ime.typing;
        ime.took |= !plain;
        (had, plain)
    };
    if plain {
        return;
    }
    enable(&w);
    if had {
        ime_event(&w, Ime::Preedit(String::new(), None));
    }
    ime_event(&w, Ime::Commit(text));
}

/// Return, the arrows, ⌃A: keys, told as keys. AppKit beeps if this is not
/// here.
unsafe extern "C-unwind" fn do_command(_: &AnyObject, _: Sel, _: Sel) {}

/// Apple's virtual key codes (Carbon's `kVK_*`).
fn key_code(code: u16) -> Option<KeyCode> {
    use KeyCode::*;
    Some(match code {
        0x00 => KeyA,
        0x01 => KeyS,
        0x02 => KeyD,
        0x03 => KeyF,
        0x04 => KeyH,
        0x05 => KeyG,
        0x06 => KeyZ,
        0x07 => KeyX,
        0x08 => KeyC,
        0x09 => KeyV,
        0x0a => IntlBackslash,
        0x0b => KeyB,
        0x0c => KeyQ,
        0x0d => KeyW,
        0x0e => KeyE,
        0x0f => KeyR,
        0x10 => KeyY,
        0x11 => KeyT,
        0x12 => Digit1,
        0x13 => Digit2,
        0x14 => Digit3,
        0x15 => Digit4,
        0x16 => Digit6,
        0x17 => Digit5,
        0x18 => Equal,
        0x19 => Digit9,
        0x1a => Digit7,
        0x1b => Minus,
        0x1c => Digit8,
        0x1d => Digit0,
        0x1e => BracketRight,
        0x1f => KeyO,
        0x20 => KeyU,
        0x21 => BracketLeft,
        0x22 => KeyI,
        0x23 => KeyP,
        0x24 => Enter,
        0x25 => KeyL,
        0x26 => KeyJ,
        0x27 => Quote,
        0x28 => KeyK,
        0x29 => Semicolon,
        0x2a => Backslash,
        0x2b => Comma,
        0x2c => Slash,
        0x2d => KeyN,
        0x2e => KeyM,
        0x2f => Period,
        0x30 => Tab,
        0x31 => Space,
        0x32 => Backquote,
        0x33 => Backspace,
        0x35 => Escape,
        0x36 => SuperRight,
        0x37 => SuperLeft,
        0x38 => ShiftLeft,
        0x39 => CapsLock,
        0x3a => AltLeft,
        0x3b => ControlLeft,
        0x3c => ShiftRight,
        0x3d => AltRight,
        0x3e => ControlRight,
        0x3f => Fn,
        0x40 => F17,
        0x41 => NumpadDecimal,
        0x43 => NumpadMultiply,
        0x45 => NumpadAdd,
        0x47 => NumLock,
        0x48 => AudioVolumeUp,
        0x49 => AudioVolumeDown,
        0x4a => AudioVolumeMute,
        0x4b => NumpadDivide,
        0x4c => NumpadEnter,
        0x4e => NumpadSubtract,
        0x4f => F18,
        0x50 => F19,
        0x51 => NumpadEqual,
        0x52 => Numpad0,
        0x53 => Numpad1,
        0x54 => Numpad2,
        0x55 => Numpad3,
        0x56 => Numpad4,
        0x57 => Numpad5,
        0x58 => Numpad6,
        0x59 => Numpad7,
        0x5a => F20,
        0x5b => Numpad8,
        0x5c => Numpad9,
        0x5d => IntlYen,
        0x5e => IntlRo,
        0x5f => NumpadComma,
        0x60 => F5,
        0x61 => F6,
        0x62 => F7,
        0x63 => F3,
        0x64 => F8,
        0x65 => F9,
        0x66 => Lang2,
        0x67 => F11,
        0x68 => Lang1,
        0x69 => F13,
        0x6a => F16,
        0x6b => F14,
        0x6d => F10,
        0x6e => ContextMenu,
        0x6f => F12,
        0x71 => F15,
        0x72 => Insert,
        0x73 => Home,
        0x74 => PageUp,
        0x75 => Delete,
        0x76 => F4,
        0x77 => End,
        0x78 => F2,
        0x79 => PageDown,
        0x7a => F1,
        0x7b => ArrowLeft,
        0x7c => ArrowRight,
        0x7d => ArrowDown,
        0x7e => ArrowUp,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::utf8_offset;

    #[test]
    fn a_caret_in_utf16_units_lands_between_characters() {
        // 日 is one unit and three bytes, 𝄞 two units and four.
        let s = "a日𝄞b";
        assert_eq!([0, 1, 2, 4, 5].map(|n| utf8_offset(s, n)), [0, 1, 4, 8, 9]);
        assert_eq!(utf8_offset(s, 99), s.len());
    }
}

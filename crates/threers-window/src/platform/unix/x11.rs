//! X11, through Xlib: the pointer by XInput 2 (which has smooth wheels and
//! touches), keys and text by the server's own keymap, with `XIM` for input
//! methods.

#![allow(non_upper_case_globals)] // Xlib's names, matched against

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};
use std::mem::zeroed;
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::ptr::{null, null_mut, NonNull};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use raw_window_handle::{RawDisplayHandle, RawWindowHandle, XlibDisplayHandle, XlibWindowHandle};
use x11_dl::xcursor::Xcursor;
use x11_dl::xinput2::*;
use x11_dl::xlib::{self, *};
use x11_dl::xrandr::Xrandr;

mod chrome;

use self::chrome::{Bubble, Dragged, Moving, Piece};
use super::super::{scancode, uris};
use super::desktop::payload::Payload;
use super::desktop::{self, a11y};
use super::stage::{self, Ask, Insets, Spot, Stage};
use super::{cursor_names, keysym, poll, Backend, Parent, Window as Handle};
use crate::desktop::{AppCommand, Display as Screen, Icon, Looks, Shortcut};
use crate::dpi::{PhysicalPosition, PhysicalSize, Size};
use crate::event::{
    DeviceEvent, ElementState, Event, Ime, KeyEvent, MouseButton, MouseScrollDelta, Touch,
    TouchPhase, WindowEvent,
};
use crate::keyboard::{named_text, Key, KeyLocation, ModifiersState, PhysicalKey};
use crate::state::State;
use crate::{dispatch, Command, CursorGrabMode, CursorIcon, Error, WindowAttributes, WindowId};

macro_rules! atoms {
    ($($name:ident = $text:literal,)+) => {
        #[allow(non_snake_case)]
        struct Atoms { $($name: Atom,)+ }
        impl Atoms {
            unsafe fn new(x: &Xlib, d: *mut Display) -> Self {
                // SAFETY: an open display, and names that end in nul.
                unsafe {
                    Self { $($name: (x.XInternAtom)(d, concat!($text, "\0").as_ptr().cast(), 0),)+ }
                }
            }
        }
    };
}
atoms! {
    WM_PROTOCOLS = "WM_PROTOCOLS",
    WM_DELETE_WINDOW = "WM_DELETE_WINDOW",
    PING = "_NET_WM_PING",
    PID = "_NET_WM_PID",
    NAME = "_NET_WM_NAME",
    UTF8 = "UTF8_STRING",
    STATE = "_NET_WM_STATE",
    FULLSCREEN = "_NET_WM_STATE_FULLSCREEN",
    MAX_X = "_NET_WM_STATE_MAXIMIZED_HORZ",
    MAX_Y = "_NET_WM_STATE_MAXIMIZED_VERT",
    MOVERESIZE = "_NET_WM_MOVERESIZE",
    ACTIVE = "_NET_ACTIVE_WINDOW",
    STARTUP_ID = "_NET_STARTUP_ID",
    STARTUP_BEGIN = "_NET_STARTUP_INFO_BEGIN",
    STARTUP_MORE = "_NET_STARTUP_INFO",
    MOTIF = "_MOTIF_WM_HINTS",
    DND_AWARE = "XdndAware",
    DND_POSITION = "XdndPosition",
    DND_STATUS = "XdndStatus",
    DND_DROP = "XdndDrop",
    DND_FINISHED = "XdndFinished",
    DND_SELECTION = "XdndSelection",
    DND_COPY = "XdndActionCopy",
    URI_LIST = "text/uri-list",
    DND_ENTER = "XdndEnter",
    DND_LEAVE = "XdndLeave",
    DND_TYPES = "XdndTypeList",
    TARGETS = "TARGETS",
    CLIPBOARD = "CLIPBOARD",
    TYPE = "_NET_WM_WINDOW_TYPE",
    TYPE_NORMAL = "_NET_WM_WINDOW_TYPE_NORMAL",
    TYPE_UTILITY = "_NET_WM_WINDOW_TYPE_UTILITY",
    TYPE_DIALOG = "_NET_WM_WINDOW_TYPE_DIALOG",
    TYPE_MENU = "_NET_WM_WINDOW_TYPE_POPUP_MENU",
    ABOVE = "_NET_WM_STATE_ABOVE",
    BELOW = "_NET_WM_STATE_BELOW",
    STICKY = "_NET_WM_STATE_STICKY",
    MODAL = "_NET_WM_STATE_MODAL",
    SKIP_TASKBAR = "_NET_WM_STATE_SKIP_TASKBAR",
    SKIP_PAGER = "_NET_WM_STATE_SKIP_PAGER",
    OPACITY = "_NET_WM_WINDOW_OPACITY",
    ICON = "_NET_WM_ICON",
    WORKAREA = "_NET_WORKAREA",
    EXTENTS = "_NET_FRAME_EXTENTS",
}

/// A wheel's or a trackpad's running total.
struct Scroll {
    device: c_int,
    number: c_int,
    vertical: bool,
    increment: f64,
    last: Option<f64>,
}

/// An input method, on the connection.
struct Method {
    im: XIM,
    style: c_long,
}

struct Win {
    state: Arc<State>,
    window: xlib::Window,
    /// The one the window manager has: the same, unless there are bars and
    /// panes around it.
    outer: xlib::Window,
    visual: (*mut Visual, c_int),
    insets: Cell<Insets>,
    title: RefCell<String>,
    looks: RefCell<Looks>,
    /// It is cut to a shape now.
    cut: Cell<bool>,
    /// How large the outer one was last said to be.
    seen: Cell<(u32, u32)>,
    /// Turns key presses into text: dead keys and Compose, no method.
    plain: Option<XIC>,
    /// The user's input method's.
    method: Option<XIC>,
    ime: Cell<bool>,
    preedit: RefCell<Vec<char>>,
    /// The key an accent or a composition took, to put with what it types.
    taken: Cell<u32>,
    held: RefCell<HashSet<u32>>,
    modifiers: Cell<ModifiersState>,
    pointer: Cell<PhysicalPosition<f64>>,
    icon: Cell<CursorIcon>,
    visible: Cell<bool>,
    /// Where it was to be from the start.
    wished: Cell<Option<PhysicalPosition<i32>>>,
    resizable: Cell<bool>,
    min: Cell<Option<Size>>,
}

pub(super) struct X11 {
    x: Xlib,
    xi: XInput2,
    xcursor: Option<Xcursor>,
    xrandr: Option<Xrandr>,
    d: *mut Display,
    screen: c_int,
    root: xlib::Window,
    atoms: Atoms,
    /// The extension's number, that its events come with.
    opcode: c_int,
    xkb: c_int,
    scale: f64,
    plain: Option<Method>,
    method: Option<Method>,
    windows: RefCell<HashMap<u64, Rc<Win>>>,
    scrolls: RefCell<Vec<Scroll>>,
    cursors: RefCell<HashMap<Option<CursorIcon>, Cursor>>,
    grabbed: Cell<bool>,
    /// When the last raw motion was, and how far.
    raw: Cell<Option<(Time, (f64, f64))>>,
    /// Who is dragging something over one of the windows.
    dragging: Cell<Option<(xlib::Window, u64)>>,
    stage: RefCell<Stage>,
    pieces: RefCell<HashMap<Spot, Piece>>,
    moving: RefCell<Vec<Moving>>,
    /// Parents and children.
    attached: RefCell<Vec<(u64, u64)>>,
    bubbles: RefCell<Vec<Bubble>>,
    helper: Cell<xlib::Window>,
    owned: RefCell<Vec<(Atom, Arc<Payload>)>>,
    out: RefCell<Option<Dragged>>,
    /// Id, key and modifiers.
    global: RefCell<Vec<(String, c_int, c_uint)>>,
    /// The window that had the keys last.
    last: Cell<Option<u64>>,
    /// The alert that has them.
    alert: Cell<Option<u64>>,
}

thread_local! {
    /// One connection for the life of the process: a renderer's surfaces
    /// may outlast the loop.
    static OPEN: RefCell<Option<Rc<X11>>> = const { RefCell::new(None) };
}

/// Xlib's own ends the program for a window that closed a moment ago.
unsafe extern "C" fn on_error(_: *mut Display, e: *mut XErrorEvent) -> c_int {
    // SAFETY: Xlib's event, good for the call.
    let e = unsafe { &*e };
    log::debug!("X error {} from request {}", e.error_code, e.request_code);
    0
}

pub(super) fn open() -> Result<Rc<X11>, Error> {
    if let Some(x) = OPEN.with(|o| o.borrow().clone()) {
        return Ok(x);
    }
    let missing = |e: x11_dl::error::OpenError| Error::new(e.to_string());
    let x = Xlib::open().map_err(missing)?;
    let xi = XInput2::open().map_err(missing)?;
    // SAFETY: Xlib as its manual has it: threads first, then the display,
    // and each call with the arguments it documents.
    unsafe {
        // The renderer uses the display from other threads.
        (x.XInitThreads)();
        libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
        let d = (x.XOpenDisplay)(null());
        if d.is_null() {
            return Err(Error::new("the X server does not answer"));
        }
        (x.XSetErrorHandler)(Some(on_error));
        let screen = (x.XDefaultScreen)(d);
        let root = (x.XDefaultRootWindow)(d);

        let (mut opcode, mut event, mut error) = (0, 0, 0);
        let name = c"XInputExtension".as_ptr();
        if (x.XQueryExtension)(d, name, &mut opcode, &mut event, &mut error) == 0 {
            return Err(Error::new("the X server has no XInput"));
        }
        let (mut major, mut minor) = (2, 2);
        (xi.XIQueryVersion)(d, &mut major, &mut minor);

        let (mut code, mut xkb, mut a, mut b, mut c) = (0, 0, 0, 1, 0);
        (x.XkbQueryExtension)(d, &mut code, &mut xkb, &mut a, &mut b, &mut c);
        const CORE_KEYBOARD: c_uint = 0x100;
        let state = 1 << XkbStateNotify;
        (x.XkbSelectEvents)(d, CORE_KEYBOARD, state, state);
        // A key held is presses with no releases between.
        (x.XkbSetDetectableAutoRepeat)(d, 1, null_mut());

        let atoms = Atoms::new(&x, d);
        let scale = scale(&x, d);
        let plain = method(&x, d, c"@im=none", false);
        let method = method(&x, d, c"", true);
        let this = Rc::new(X11 {
            xcursor: Xcursor::open().ok(),
            xrandr: Xrandr::open().ok(),
            x,
            xi,
            d,
            screen,
            root,
            atoms,
            opcode,
            xkb,
            scale,
            plain,
            method,
            windows: RefCell::default(),
            scrolls: RefCell::default(),
            cursors: RefCell::default(),
            grabbed: Cell::new(false),
            raw: Cell::new(None),
            dragging: Cell::new(None),
            stage: RefCell::default(),
            pieces: RefCell::default(),
            moving: RefCell::default(),
            attached: RefCell::default(),
            bubbles: RefCell::default(),
            helper: Cell::new(0),
            owned: RefCell::default(),
            out: RefCell::new(None),
            global: RefCell::default(),
            last: Cell::new(None),
            alert: Cell::new(None),
        });
        this.select(root, XIAllMasterDevices, &[XI_RawMotion]);
        this.select(root, XIAllDevices, &[XI_HierarchyChanged, XI_DeviceChanged]);
        this.find_scrolls();
        OPEN.with(|o| *o.borrow_mut() = Some(this.clone()));
        Ok(this)
    }
}

/// Dots per inch over 96, as the desktop's settings have it.
unsafe fn scale(x: &Xlib, d: *mut Display) -> f64 {
    // SAFETY: an open display; its resources are a string it keeps.
    let text = unsafe {
        let s = (x.XResourceManagerString)(d);
        if s.is_null() {
            return 1.0;
        }
        CStr::from_ptr(s).to_string_lossy()
    };
    text.lines()
        .find_map(|l| l.strip_prefix("Xft.dpi:")?.trim().parse::<f64>().ok())
        .filter(|dpi| (24.0..=960.0).contains(dpi))
        .map_or(1.0, |dpi| dpi / 96.0)
}

const PREEDIT_CALLBACKS: c_long = 0x0002;
const PREEDIT_NOTHING: c_long = 0x0008;
const STATUS_NOTHING: c_long = 0x0400;

unsafe fn method(x: &Xlib, d: *mut Display, modifiers: &CStr, inline: bool) -> Option<Method> {
    // SAFETY: an open display; the styles are Xlib's, freed after.
    unsafe {
        (x.XSetLocaleModifiers)(modifiers.as_ptr());
        let im = (x.XOpenIM)(d, null_mut(), null_mut(), null_mut());
        if im.is_null() {
            return None;
        }
        #[repr(C)]
        struct Styles {
            count: u16,
            styles: *const c_ulong,
        }
        let mut styles: *mut Styles = null_mut();
        (x.XGetIMValues)(
            im,
            c"queryInputStyle".as_ptr(),
            &mut styles,
            null_mut::<c_void>(),
        );
        let mut has = Vec::new();
        if let Some(s) = styles.as_ref() {
            has.extend((0..s.count as usize).map(|i| *s.styles.add(i) as c_long));
            (x.XFree)(styles.cast());
        }
        let shown_here = PREEDIT_CALLBACKS | STATUS_NOTHING;
        let style = if inline && has.contains(&shown_here) {
            shown_here
        } else {
            PREEDIT_NOTHING | STATUS_NOTHING
        };
        Some(Method { im, style })
    }
}

/// The numbers of the valuators an event has, and their values.
unsafe fn valuators(mask: *const u8, len: c_int, values: *const f64) -> Vec<(c_int, f64)> {
    let mut out = Vec::new();
    for i in 0..len * 8 {
        // SAFETY: `len` bytes of mask, and a value for each bit set.
        unsafe {
            if *mask.add(i as usize / 8) & (1 << (i % 8)) != 0 {
                out.push((i, *values.add(out.len())));
            }
        }
    }
    out
}

fn mask_of(events: &[c_int]) -> [u8; 4] {
    let mut mask = [0u8; 4];
    for e in events {
        mask[*e as usize / 8] |= 1 << (e % 8);
    }
    mask
}

/// What is heard of it over a window of ours.
const POINTER: [c_int; 8] = [
    XI_Motion,
    XI_ButtonPress,
    XI_ButtonRelease,
    XI_Enter,
    XI_Leave,
    XI_TouchBegin,
    XI_TouchUpdate,
    XI_TouchEnd,
];

/// As a startup message has a value: in quotes, with its own escaped.
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// When the user asked for it, which a startup word ends with.
fn time_of(token: &str) -> Option<c_long> {
    token.rsplit_once("_TIME")?.1.parse().ok()
}

fn modifiers_of(mask: c_uint) -> ModifiersState {
    ModifiersState {
        shift: mask & ShiftMask != 0,
        control: mask & ControlMask != 0,
        alt: mask & Mod1Mask != 0,
        meta: mask & Mod4Mask != 0,
    }
}

// SAFETY, for them all: Xlib called on the thread that opened the display,
// with windows of ours and the arguments its manual asks for.
impl X11 {
    fn win(&self, window: xlib::Window) -> Option<Rc<Win>> {
        let w = self.windows.borrow();
        let is = |w: &&Rc<Win>| w.window == window || w.outer == window;
        w.values().find(is).cloned()
    }

    fn last_focused(&self) -> Option<u64> {
        let w = self.windows.borrow();
        let last = self.last.get().filter(|id| w.contains_key(id));
        last.or_else(|| w.keys().max().copied())
    }

    unsafe fn select(&self, window: xlib::Window, device: c_int, events: &[c_int]) {
        let mut mask = mask_of(events);
        let mut m = XIEventMask {
            deviceid: device,
            mask_len: 4,
            mask: mask.as_mut_ptr(),
        };
        unsafe { (self.xi.XISelectEvents)(self.d, window, &mut m, 1) };
    }

    unsafe fn find_scrolls(&self) {
        let mut out = Vec::new();
        unsafe {
            let mut n = 0;
            let devices = (self.xi.XIQueryDevice)(self.d, XIAllDevices, &mut n);
            for i in 0..n as usize * usize::from(!devices.is_null()) {
                let dev = &*devices.add(i);
                let classes: Vec<_> = (0..dev.num_classes as usize)
                    .map(|c| *dev.classes.add(c))
                    .collect();
                let value = |number: c_int| {
                    classes.iter().find_map(|&c| {
                        let v = c.cast::<XIValuatorClassInfo>();
                        ((*c)._type == XIValuatorClass && (*v).number == number).then(|| (*v).value)
                    })
                };
                for &c in classes.iter().filter(|&&c| (*c)._type == XIScrollClass) {
                    let s = &*c.cast::<XIScrollClassInfo>();
                    out.push(Scroll {
                        device: dev.deviceid,
                        number: s.number,
                        vertical: s.scroll_type == XIScrollTypeVertical,
                        increment: s.increment,
                        last: value(s.number),
                    });
                }
            }
            if !devices.is_null() {
                (self.xi.XIFreeDeviceInfo)(devices);
            }
        }
        *self.scrolls.borrow_mut() = out;
    }

    unsafe fn set_text(&self, w: xlib::Window, title: &str) {
        let c = CString::new(title.replace('\0', "")).unwrap_or_default();
        unsafe {
            (self.x.XStoreName)(self.d, w, c.as_ptr());
        }
        unsafe { self.set_text_as(w, self.atoms.NAME, title) }
    }

    unsafe fn set_text_as(&self, w: xlib::Window, name: Atom, text: &str) {
        let bytes = text.as_bytes();
        unsafe {
            (self.x.XChangeProperty)(
                self.d,
                w,
                name,
                self.atoms.UTF8,
                8,
                PropModeReplace,
                bytes.as_ptr(),
                bytes.len() as c_int,
            );
        }
    }

    /// 32-bit values, which Xlib wants as longs.
    unsafe fn set_longs(&self, w: xlib::Window, name: Atom, kind: Atom, v: &[c_ulong]) {
        unsafe {
            (self.x.XChangeProperty)(
                self.d,
                w,
                name,
                kind,
                32,
                PropModeReplace,
                v.as_ptr().cast(),
                v.len() as c_int,
            );
        }
    }

    unsafe fn property(&self, w: xlib::Window, name: Atom) -> (c_int, Vec<u8>) {
        unsafe {
            let (mut kind, mut format, mut n, mut left) = (0, 0, 0, 0);
            let mut data: *mut u8 = null_mut();
            (self.x.XGetWindowProperty)(
                self.d,
                w,
                name,
                0,
                1 << 24,
                0,
                AnyPropertyType as Atom,
                &mut kind,
                &mut format,
                &mut n,
                &mut left,
                &mut data,
            );
            if data.is_null() {
                return (0, Vec::new());
            }
            let unit = match format {
                32 => size_of::<c_long>(),
                16 => 2,
                _ => 1,
            };
            let bytes = std::slice::from_raw_parts(data, n as usize * unit).to_vec();
            (self.x.XFree)(data.cast());
            (format, bytes)
        }
    }

    /// The desktop waits for it to say so, its pointer busy until then.
    unsafe fn has_started(&self, window: xlib::Window, token: &str) {
        let mut said = format!("remove: ID={}", quoted(token)).into_bytes();
        said.push(0);
        let mut kind = self.atoms.STARTUP_BEGIN;
        for part in said.chunks(20) {
            let mut all = [0; 20];
            all[..part.len()].copy_from_slice(part);
            unsafe {
                let mut e: XEvent = zeroed();
                e.client_message = XClientMessageEvent {
                    type_: ClientMessage,
                    serial: 0,
                    send_event: 1,
                    display: self.d,
                    window,
                    message_type: kind,
                    format: 8,
                    data: ClientMessageData::from(all),
                };
                (self.x.XSendEvent)(self.d, self.root, 0, PropertyChangeMask, &mut e);
            }
            kind = self.atoms.STARTUP_MORE;
        }
    }

    unsafe fn send(&self, to: xlib::Window, window: xlib::Window, kind: Atom, data: [c_long; 5]) {
        unsafe {
            let mut e: XEvent = zeroed();
            e.client_message = XClientMessageEvent {
                type_: ClientMessage,
                serial: 0,
                send_event: 1,
                display: self.d,
                window,
                message_type: kind,
                format: 32,
                data: ClientMessageData::from(data),
            };
            let mask = if to == self.root {
                SubstructureRedirectMask | SubstructureNotifyMask
            } else {
                0
            };
            (self.x.XSendEvent)(self.d, to, 0, mask, &mut e);
        }
    }

    /// Asks the window manager for a state: on, or off.
    unsafe fn wish(&self, w: xlib::Window, on: bool, a: Atom, b: Atom) {
        let data = [c_long::from(on), a as c_long, b as c_long, 1, 0];
        unsafe { self.send(self.root, w, self.atoms.STATE, data) };
    }

    unsafe fn hints(&self, w: &Win) {
        let size = w.state.now().size;
        unsafe { self.hints_for(w, size) };
    }

    /// For contents of this size, which one that is held to its size keeps.
    unsafe fn hints_for(&self, w: &Win, size: PhysicalSize<u32>) {
        let (l, t, r, b) = w.insets.get();
        let n = |v: i32| (f64::from(v) * self.scale).round() as c_int;
        let more = (n(l + r), n(t + b));
        let looks = w.looks.borrow();
        let physical = |s: crate::dpi::LogicalSize<f64>| {
            let s: PhysicalSize<u32> = s.to_physical(self.scale);
            (s.width as c_int, s.height as c_int)
        };
        unsafe {
            let mut h: XSizeHints = zeroed();
            // A place is the contents', whatever frame the manager puts round.
            h.flags = PWinGravity;
            h.win_gravity = StaticGravity;
            if let Some(p) = w.wished.get() {
                // Or the window manager finds a place of its own.
                h.flags |= PPosition | USPosition;
                (h.x, h.y) = (p.x, p.y);
            }
            if !w.resizable.get() {
                h.flags |= PMinSize | PMaxSize;
                h.min_width = size.width as c_int + more.0;
                h.min_height = size.height as c_int + more.1;
                (h.max_width, h.max_height) = (h.min_width, h.min_height);
            } else {
                if let Some(s) = w.min.get() {
                    let s = s.to_physical(self.scale);
                    h.flags |= PMinSize;
                    h.min_width = s.width as c_int + more.0;
                    h.min_height = s.height as c_int + more.1;
                }
                if let Some(s) = looks.max_size.map(physical) {
                    h.flags |= PMaxSize;
                    (h.max_width, h.max_height) = (s.0 + more.0, s.1 + more.1);
                }
                if let Some((x, y)) = looks.aspect_ratio {
                    h.flags |= PAspect | PBaseSize;
                    // Of what is left without these.
                    (h.base_width, h.base_height) = more;
                    h.min_aspect.x = (x * 1000.0) as c_int;
                    h.min_aspect.y = (y * 1000.0) as c_int;
                    h.max_aspect = h.min_aspect;
                }
                if let Some(s) = looks.resize_step.map(physical) {
                    h.flags |= PResizeInc | PBaseSize;
                    (h.width_inc, h.height_inc) = (s.0.max(1), s.1.max(1));
                    (h.base_width, h.base_height) = more;
                }
            }
            (self.x.XSetWMNormalHints)(self.d, w.outer, &mut h);
        }
    }

    fn refresh_rate(&self) -> Option<f32> {
        let r = self.xrandr.as_ref()?;
        unsafe {
            let c = (r.XRRGetScreenInfo)(self.d, self.root);
            if c.is_null() {
                return None;
            }
            let hz = (r.XRRConfigCurrentRate)(c);
            (r.XRRFreeScreenConfigInfo)(c);
            (hz > 0).then_some(hz as f32)
        }
    }

    fn cursor(&self, icon: Option<CursorIcon>) -> Cursor {
        *self
            .cursors
            .borrow_mut()
            .entry(icon)
            .or_insert_with(|| unsafe {
                let Some(icon) = icon else {
                    // One pixel, and it see-through.
                    let zero = [0 as c_char; 1];
                    let dot =
                        (self.x.XCreateBitmapFromData)(self.d, self.root, zero.as_ptr(), 1, 1);
                    let mut black: XColor = zeroed();
                    let mut same: XColor = zeroed();
                    let c =
                        (self.x.XCreatePixmapCursor)(self.d, dot, dot, &mut black, &mut same, 0, 0);
                    (self.x.XFreePixmap)(self.d, dot);
                    return c;
                };
                let Some(lib) = &self.xcursor else { return 0 };
                cursor_names(icon)
                    .iter()
                    .map(|name| {
                        let name = CString::new(*name).unwrap_or_default();
                        (lib.XcursorLibraryLoadCursor)(self.d, name.as_ptr())
                    })
                    .find(|&c| c != 0)
                    .unwrap_or(0)
            })
    }

    fn show_cursor(&self, w: &Win) {
        let c = self.cursor(w.visible.get().then(|| w.icon.get()));
        unsafe { (self.x.XDefineCursor)(self.d, w.window, c) };
    }

    // Input methods.

    unsafe fn context(&self, m: &Method, window: xlib::Window, id: u64) -> Option<XIC> {
        unsafe {
            let ic = if m.style & PREEDIT_CALLBACKS != 0 {
                type Call = unsafe extern "C" fn(XIM, XPointer, XPointer);
                let call = |f: Call| XIMCallback {
                    client_data: id as usize as XPointer,
                    callback: Some(f),
                };
                // Returns a number, which `XIMProc` has no room to say.
                let start = call(std::mem::transmute::<
                    unsafe extern "C" fn(XIM, XPointer, XPointer) -> c_int,
                    Call,
                >(preedit_start));
                let (done, draw, caret) =
                    (call(preedit_done), call(preedit_draw), call(preedit_caret));
                let list = (self.x.XVaCreateNestedList)(
                    0,
                    c"preeditStartCallback".as_ptr(),
                    &start,
                    c"preeditDoneCallback".as_ptr(),
                    &done,
                    c"preeditDrawCallback".as_ptr(),
                    &draw,
                    c"preeditCaretCallback".as_ptr(),
                    &caret,
                    null_mut::<c_void>(),
                );
                let ic = (self.x.XCreateIC)(
                    m.im,
                    c"inputStyle".as_ptr(),
                    m.style,
                    c"clientWindow".as_ptr(),
                    window,
                    c"preeditAttributes".as_ptr(),
                    list,
                    null_mut::<c_void>(),
                );
                (self.x.XFree)(list);
                ic
            } else {
                (self.x.XCreateIC)(
                    m.im,
                    c"inputStyle".as_ptr(),
                    m.style,
                    c"clientWindow".as_ptr(),
                    window,
                    null_mut::<c_void>(),
                )
            };
            (!ic.is_null()).then_some(ic)
        }
    }

    fn ic(&self, w: &Win) -> Option<XIC> {
        if w.ime.get() {
            w.method.or(w.plain)
        } else {
            w.plain
        }
    }

    fn focus_method(&self, w: &Win) {
        unsafe {
            for ic in [w.plain, w.method].into_iter().flatten() {
                (self.x.XUnsetICFocus)(ic);
            }
            if let Some(ic) = self.ic(w)
                && w.state.now().focused
            {
                (self.x.XSetICFocus)(ic);
            }
        }
    }

    // Keys.

    /// What a press types with this context, and its keysym.
    unsafe fn look_up(&self, ic: Option<XIC>, e: &mut XKeyEvent) -> (String, u32) {
        let mut sym: KeySym = 0;
        let mut text = vec![0u8; 64];
        unsafe {
            let Some(ic) = ic else {
                let n =
                    (self.x.XLookupString)(e, text.as_mut_ptr().cast(), 64, &mut sym, null_mut());
                // Latin-1, which is Unicode's first 256.
                let s = text[..n.max(0) as usize].iter().map(|&b| b as char);
                return (s.collect(), sym as u32);
            };
            let mut status = 0;
            let mut n = (self.x.Xutf8LookupString)(
                ic,
                e,
                text.as_mut_ptr().cast(),
                64,
                &mut sym,
                &mut status,
            );
            if status == XBufferOverflow {
                text.resize(n as usize, 0);
                n = (self.x.Xutf8LookupString)(
                    ic,
                    e,
                    text.as_mut_ptr().cast(),
                    n,
                    &mut sym,
                    &mut status,
                );
            }
            text.truncate(n.max(0) as usize);
            (String::from_utf8_lossy(&text).into_owned(), sym as u32)
        }
    }

    unsafe fn key(&self, e: &mut XKeyEvent, pressed_code: u32, filtered: bool) {
        let Some(w) = self.win(e.window) else { return };
        let pressed = e.type_ == KeyPress;
        let printable = |s: &str| !s.is_empty() && !s.chars().any(char::is_control);
        if pressed_code != 0 && filtered {
            w.taken.set(pressed_code);
        }
        // A method's text, or a composition's, comes as a press of no key.
        if e.keycode == 0 {
            if !pressed || filtered {
                return;
            }
            let (text, _) = unsafe { self.look_up(self.ic(&w), e) };
            if !printable(&text) {
                return;
            }
            if w.ime.get() && w.method.is_some() {
                if !std::mem::take(&mut *w.preedit.borrow_mut()).is_empty() {
                    ime_event(&w, Ime::Preedit(String::new(), None));
                }
                ime_event(&w, Ime::Commit(text));
            } else {
                let code = w.taken.replace(0);
                self.tell_key(
                    &w,
                    code,
                    true,
                    false,
                    Key::Character(text.clone()),
                    Some(text),
                );
            }
            return;
        }
        let code = e.keycode;
        let command = e.state & (ControlMask | Mod4Mask) != 0;
        // What it is with the modifiers that change the character only.
        let mut bare = *e;
        bare.state &= !(ControlMask | Mod1Mask | Mod4Mask);
        let mut sym = 0;
        let mut name = String::new();
        unsafe {
            let (s, k) = self.look_up(None, &mut bare);
            sym = if k != 0 { k } else { sym };
            name.push_str(&s);
        }
        if filtered {
            // Taken. An accent is worth telling; a method's keys are its own.
            if pressed
                && !w.ime.get()
                && let Some(c) = keysym::dead(sym)
            {
                self.tell_key(&w, code, true, false, Key::Dead(c), None);
            }
            return;
        }
        let repeat = pressed && !w.held.borrow_mut().insert(code);
        if !pressed && !w.held.borrow_mut().remove(&code) {
            return; // pressed in another window, or taken
        }
        let mut text = String::new();
        if pressed {
            text = unsafe { self.look_up(self.ic(&w), e) }.0;
            if !command && printable(&text) {
                name.clone_from(&text);
            } else {
                // Latin-1 only without a context; a press can ask one.
                let t = unsafe { self.look_up(w.plain, &mut bare) }.0;
                if printable(&t) {
                    name = t;
                }
            }
        } else if let Some(c) = unicode(sym) {
            name = c.to_string();
        }
        let (key, text) = if let Some(n) = keysym::named(sym) {
            (Key::Named(n), named_text(n).map(str::to_owned))
        } else if let Some(c) = keysym::dead(sym) {
            (Key::Dead(c), None)
        } else if printable(&name) {
            (Key::Character(name), printable(&text).then_some(text))
        } else {
            (Key::Unidentified, None)
        };
        let text = text.filter(|_| pressed && !command);
        self.tell_key(&w, code, pressed, repeat, key, text);
    }

    fn tell_key(
        &self,
        w: &Win,
        code: u32,
        pressed: bool,
        repeat: bool,
        logical_key: Key,
        text: Option<String>,
    ) {
        if pressed && code != 0 {
            w.held.borrow_mut().insert(code);
        }
        let event = Self::key_event(code, pressed, repeat, logical_key, text);
        let id = w.state.id.0;
        let held = w.modifiers.get();
        let asks = {
            let mut stage = self.stage.borrow_mut();
            let alert = stage.blocked(id);
            stage.key(Some(id), alert, &event, held)
        };
        match asks {
            Some(asks) => self.do_asks(asks),
            None => dispatch::window(w.state.id, WindowEvent::KeyboardInput { event }),
        }
    }

    fn key_event(
        code: u32,
        pressed: bool,
        repeat: bool,
        logical_key: Key,
        text: Option<String>,
    ) -> KeyEvent {
        // Eight above the kernel's, for a reason lost to time.
        let place = scancode::linux(code.wrapping_sub(8));
        KeyEvent {
            physical_key: place.map_or(PhysicalKey::Unidentified(code), PhysicalKey::Code),
            logical_key,
            text,
            location: place.map_or(KeyLocation::Standard, KeyLocation::of),
            state: ElementState::of(pressed),
            repeat,
        }
    }

    /// A key for an alert, which has no input method.
    unsafe fn alert_key(&self, id: u64, e: &mut XKeyEvent) {
        let pressed = e.type_ == KeyPress;
        let held = modifiers_of(e.state);
        let (text, sym) = unsafe { self.look_up(None, e) };
        let printable = !text.is_empty() && !text.chars().any(char::is_control);
        let key = match keysym::named(sym) {
            Some(n) => Key::Named(n),
            None if printable => Key::Character(text.clone()),
            None => match unicode(sym) {
                Some(c) => Key::Character(c.to_string()),
                None => Key::Unidentified,
            },
        };
        let text = (printable && pressed).then_some(text);
        let event = Self::key_event(e.keycode, pressed, false, key, text);
        self.staged(|s| s.key(None, Some(id), &event, held).unwrap_or_default());
    }

    fn set_modifiers(&self, now: ModifiersState) {
        for w in self.windows.borrow().values() {
            if w.state.now().focused && w.modifiers.replace(now) != now {
                dispatch::window(w.state.id, WindowEvent::ModifiersChanged(now));
            }
        }
    }

    fn focus(&self, w: &Win, on: bool) {
        w.state.focus(on);
        if on {
            self.last.set(Some(w.state.id.0));
            self.alert.set(None);
        } else if self.stage.borrow().has_popups() {
            self.staged(|s| s.close(0));
        }
        let id = w.state.id.0;
        self.staged(|s| {
            s.change(id, |f| f.active = on);
            f_paint(s, id)
        });
        self.bubble_focus(id, on);
        self.read_out(w);
        self.focus_method(w);
        if on {
            unsafe {
                let mut s: XkbStateRec = zeroed();
                (self.x.XkbGetState)(self.d, 0x100, &mut s);
                self.set_modifiers(modifiers_of(s.mods as c_uint));
            }
        } else {
            // What is released elsewhere is not told here.
            w.held.borrow_mut().clear();
            if !w.modifiers.replace(ModifiersState::default()).is_empty() {
                let none = ModifiersState::default();
                dispatch::window(w.state.id, WindowEvent::ModifiersChanged(none));
            }
        }
    }

    // The pointer.

    fn pointer_at(&self, w: &Win, x: f64, y: f64) {
        let position = PhysicalPosition::new(x, y);
        if w.pointer.replace(position) != position {
            dispatch::window(w.state.id, WindowEvent::CursorMoved { position });
        }
    }

    /// How far the wheels have turned with a motion: up and left are more.
    fn wheels(&self, e: &XIDeviceEvent) -> (f64, f64) {
        let v = unsafe { valuators(e.valuators.mask, e.valuators.mask_len, e.valuators.values) };
        let (mut x, mut y) = (0.0, 0.0);
        for s in self.scrolls.borrow_mut().iter_mut() {
            let new = v.iter().find(|v| v.0 == s.number);
            if s.device == e.sourceid
                && let Some(&(_, new)) = new
                && let Some(last) = s.last.replace(new)
                && s.increment != 0.0
            {
                // Up and left are less.
                let n = (last - new) / s.increment;
                if s.vertical {
                    y += n
                } else {
                    x += n
                }
            }
        }
        (x, y)
    }

    unsafe fn input(&self, kind: c_int, data: *const c_void) {
        let kinds = [XI_HierarchyChanged, XI_DeviceChanged];
        if kinds.contains(&kind) {
            unsafe { self.find_scrolls() };
            return;
        }
        if kind == XI_RawMotion {
            unsafe {
                let e = &*data.cast::<XIRawEvent>();
                let v = valuators(e.valuators.mask, e.valuators.mask_len, e.raw_values);
                let of = |n| v.iter().find(|v| v.0 == n).map_or(0.0, |v| v.1);
                let delta = (of(0), of(1));
                // While the pointer is grabbed the server sends each one
                // twice: to the grab, and to the root window.
                let this = Some((e.time, delta));
                if self.grabbed.get() && self.raw.get() == this {
                    self.raw.set(None);
                    return;
                }
                self.raw.set(this);
                if delta != (0.0, 0.0) {
                    dispatch::send(Event::DeviceEvent {
                        event: DeviceEvent::MouseMotion { delta },
                    });
                }
            }
            return;
        }
        if kind == XI_Enter || kind == XI_Leave {
            let e = unsafe { &*data.cast::<XIEnterEvent>() };
            if let Some(spot) = self.spot(e.event) {
                if kind == XI_Leave {
                    self.staged(|s| s.left(spot));
                } else {
                    unsafe { self.find_scrolls() };
                }
                return;
            }
            let Some(w) = self.win(e.event) else { return };
            if kind == XI_Enter {
                // The wheels may have turned over another window.
                unsafe { self.find_scrolls() };
                dispatch::window(w.state.id, WindowEvent::CursorEntered);
                self.pointer_at(&w, e.event_x, e.event_y);
            } else if e.mode == XINotifyNormal || e.mode == XINotifyUngrab {
                dispatch::window(w.state.id, WindowEvent::CursorLeft);
            }
            return;
        }
        let e = unsafe { &*data.cast::<XIDeviceEvent>() };
        if unsafe { self.drag_on(kind, e) } {
            return;
        }
        if let Some(spot) = self.spot(e.event) {
            return self.on_piece(spot, kind, e);
        }
        let Some(w) = self.win(e.event) else { return };
        // The frame's own pointer is over none of its parts.
        if e.event != w.window || self.stage.borrow().blocked(w.state.id.0).is_some() {
            return;
        }
        if kind == XI_ButtonPress {
            let (taken, asks) = self.stage.borrow_mut().pressed_contents(w.state.id.0);
            self.do_asks(asks);
            if taken {
                return;
            }
        }
        let tell = |e: WindowEvent| dispatch::window(w.state.id, e);
        const EMULATED: c_int = 1 << 16;
        match kind {
            XI_Motion => {
                let (x, y) = self.wheels(e);
                self.pointer_at(&w, e.event_x, e.event_y);
                if x != 0.0 || y != 0.0 {
                    tell(WindowEvent::MouseWheel {
                        delta: MouseScrollDelta::LineDelta(x as f32, y as f32),
                        phase: TouchPhase::Moved,
                    });
                }
            }
            XI_ButtonPress | XI_ButtonRelease => {
                let down = kind == XI_ButtonPress;
                self.pointer_at(&w, e.event_x, e.event_y);
                let button = match e.detail {
                    1 => MouseButton::Left,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Right,
                    // A wheel, unless it was told of as motion.
                    4..=7 => {
                        if down && e.flags & EMULATED == 0 {
                            let (x, y) = [(0.0, 1.0), (0.0, -1.0), (1.0, 0.0), (-1.0, 0.0)]
                                [e.detail as usize - 4];
                            tell(WindowEvent::MouseWheel {
                                delta: MouseScrollDelta::LineDelta(x, y),
                                phase: TouchPhase::Moved,
                            });
                        }
                        return;
                    }
                    8 => MouseButton::Back,
                    9 => MouseButton::Forward,
                    n => MouseButton::Other(n as u16),
                };
                // Of a touch, which is told as one.
                if e.flags & EMULATED == 0 {
                    let state = ElementState::of(down);
                    tell(WindowEvent::MouseInput { state, button });
                }
            }
            XI_TouchBegin | XI_TouchUpdate | XI_TouchEnd => tell(WindowEvent::Touch(Touch {
                phase: match kind {
                    XI_TouchBegin => TouchPhase::Started,
                    XI_TouchUpdate => TouchPhase::Moved,
                    _ => TouchPhase::Ended,
                },
                location: PhysicalPosition::new(e.event_x, e.event_y),
                force: None,
                id: e.detail as u64,
            })),
            _ => {}
        }
    }

    // Files dragged over: the XDND protocol, of which only what a window
    // that takes files must say.

    unsafe fn message(&self, e: &XClientMessageEvent) {
        let a = &self.atoms;
        let kind = e.message_type;
        let l = |i| e.data.get_long(i);
        if kind == a.DND_STATUS || kind == a.DND_FINISHED {
            return self.drag_answer(kind, l(1) & 1 != 0);
        }
        if let Some(Spot::Alert(id)) = self.spot(e.window) {
            if kind == a.WM_PROTOCOLS && l(0) as Atom == a.WM_DELETE_WINDOW {
                self.staged(|s| s.give_up(id));
            }
            return;
        }
        let Some(w) = self.win(e.window) else { return };
        unsafe {
            if kind == a.WM_PROTOCOLS {
                if l(0) as Atom == a.WM_DELETE_WINDOW {
                    dispatch::window(w.state.id, WindowEvent::CloseRequested);
                } else if l(0) as Atom == a.PING {
                    // Still here.
                    let data = [l(0), l(1), l(2), 0, 0];
                    self.send(self.root, self.root, a.WM_PROTOCOLS, data);
                }
            } else if kind == a.DND_POSITION {
                let from = l(0) as xlib::Window;
                let (x, y) = ((l(2) >> 16) as i16, l(2) as i16);
                let (mut wx, mut wy, mut child) = (0, 0, 0);
                (self.x.XTranslateCoordinates)(
                    self.d,
                    self.root,
                    w.window,
                    x.into(),
                    y.into(),
                    &mut wx,
                    &mut wy,
                    &mut child,
                );
                self.pointer_at(&w, wx as f64, wy as f64);
                let yes = [w.outer as c_long, 1, 0, 0, a.DND_COPY as c_long];
                self.send(from, from, a.DND_STATUS, yes);
            } else if kind == a.DND_DROP {
                self.dragging
                    .set(Some((l(0) as xlib::Window, w.state.id.0)));
                (self.x.XConvertSelection)(
                    self.d,
                    a.DND_SELECTION,
                    a.URI_LIST,
                    a.DND_SELECTION,
                    w.outer,
                    l(2) as Time,
                );
            }
        }
    }

    unsafe fn dropped(&self, e: &XSelectionEvent) {
        if e.selection == self.atoms.CLIPBOARD {
            let text = match e.property {
                0 => Vec::new(),
                p => unsafe { self.property(e.requestor, p) }.1,
            };
            let text = String::from_utf8_lossy(&text).into_owned();
            return desktop::run(move || super::pasted(&text));
        }
        let Some((from, id)) = self.dragging.take() else {
            return;
        };
        let Some(w) = self.windows.borrow().get(&id).cloned() else {
            return;
        };
        let files: Vec<PathBuf> = if e.property != 0 {
            uris::files(&unsafe { self.property(w.outer, e.property) }.1)
        } else {
            Vec::new()
        };
        let took = c_long::from(!files.is_empty());
        for f in files {
            dispatch::window(w.state.id, WindowEvent::DroppedFile(f));
        }
        let copy = self.atoms.DND_COPY as c_long * took;
        let data = [w.outer as c_long, took, copy, 0, 0];
        unsafe { self.send(from, from, self.atoms.DND_FINISHED, data) };
    }

    fn read_state(&self, w: &Win) {
        let (format, bytes) = unsafe { self.property(w.outer, self.atoms.STATE) };
        if format != 32 && !bytes.is_empty() {
            return;
        }
        let (atoms, _) = bytes.as_chunks();
        let has = |a: Atom| atoms.contains(&a.to_ne_bytes());
        let mut now = w.state.now();
        now.maximized = has(self.atoms.MAX_X) && has(self.atoms.MAX_Y);
        let fullscreen = has(self.atoms.FULLSCREEN);
        let was = std::mem::replace(&mut now.fullscreen, fullscreen);
        drop(now);
        if was != fullscreen {
            let id = w.state.id.0;
            self.staged(|s| s.change(id, |f| f.fullscreen = fullscreen));
        }
    }

    unsafe fn handle(&self, e: &mut XEvent) {
        unsafe {
            let kind = e.get_type();
            // Every event goes by the methods, which take what is theirs, and
            // may take its key's number out of it too.
            let code = if kind == KeyPress { e.key.keycode } else { 0 };
            let filtered = (self.x.XFilterEvent)(e, 0) != 0;
            if kind == KeyPress && e.key.window == self.root {
                return self.global_key(&e.key);
            }
            if kind == KeyPress || kind == KeyRelease {
                if let Some(Spot::Alert(id)) = self.spot(e.key.window) {
                    return self.alert_key(id, &mut e.key);
                }
                self.key(&mut e.key, code, filtered);
                return;
            }
            if filtered {
                return;
            }
            if kind == self.xkb {
                let e = &*(&raw const *e).cast::<XkbStateNotifyEvent>();
                if e.xkb_type == XkbStateNotify {
                    self.set_modifiers(modifiers_of(e.mods));
                }
                return;
            }
            match kind {
                GenericEvent => {
                    let c = &mut e.generic_event_cookie;
                    if c.extension == self.opcode && (self.x.XGetEventData)(self.d, c) != 0 {
                        self.input(c.evtype, c.data);
                        (self.x.XFreeEventData)(self.d, c);
                    }
                }
                ConfigureNotify => {
                    let c = e.configure;
                    let Some(w) = self.win(c.window) else { return };
                    // The contents go where they are put.
                    if c.window != w.outer {
                        return;
                    }
                    let size = (c.width as u32, c.height as u32);
                    let new = w.seen.replace(size) != size;
                    if w.outer != w.window {
                        if new {
                            self.arrange(&w, size);
                        }
                    } else {
                        w.state.resized(PhysicalSize::new(size.0, size.1));
                    }
                    if new && w.cut.get() {
                        self.cut(&w);
                    }
                    let (mut x, mut y, mut child) = (0, 0, 0);
                    (self.x.XTranslateCoordinates)(
                        self.d, c.window, self.root, 0, 0, &mut x, &mut y, &mut child,
                    );
                    self.carry(&w, PhysicalPosition::new(x, y));
                    w.state.moved(PhysicalPosition::new(x, y));
                }
                Expose => {
                    if let Some(spot) = self.spot(e.expose.window) {
                        self.do_asks(vec![Ask::Paint(spot)]);
                    } else if let Some(w) = self.win(e.expose.window) {
                        w.state
                            .redraw
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                }
                FocusIn | FocusOut => {
                    let f = e.focus_change;
                    // A window manager's shortcut holds the keyboard for a
                    // moment; the window keeps its focus.
                    if f.mode == NotifyGrab || f.mode == NotifyUngrab || f.detail == NotifyPointer {
                        return;
                    }
                    if let Some(Spot::Alert(id)) = self.spot(f.window) {
                        self.alert.set((kind == FocusIn).then_some(id));
                    } else if let Some(w) = self.win(f.window)
                        && f.window == w.outer
                    {
                        self.focus(&w, kind == FocusIn);
                    }
                }
                VisibilityNotify => {
                    if let Some(w) = self.win(e.visibility.window) {
                        let hidden = e.visibility.state == VisibilityFullyObscured;
                        w.state.occluded(hidden);
                    }
                }
                PropertyNotify => {
                    if e.property.atom == self.atoms.STATE
                        && let Some(w) = self.win(e.property.window)
                    {
                        self.read_state(&w);
                    }
                }
                ClientMessage => self.message(&e.client_message),
                SelectionNotify => self.dropped(&e.selection),
                SelectionRequest => self.asked_for(&e.selection_request),
                SelectionClear => {
                    let gone = e.selection_clear.selection;
                    self.owned.borrow_mut().retain(|o| o.0 != gone);
                }
                MappingNotify => {
                    (self.x.XRefreshKeyboardMapping)(&mut e.mapping);
                }
                _ => {}
            }
        }
    }
}

impl X11 {
    /// The window manager moves it with the pointer, which is down.
    unsafe fn move_by_pointer(&self, window: xlib::Window) {
        let (x, d, a) = (&self.x, self.d, &self.atoms);
        unsafe {
            let (mut root, mut child, mut mask) = (0, 0, 0);
            let (mut rx, mut ry, mut wx, mut wy) = (0, 0, 0, 0);
            (x.XQueryPointer)(
                d, window, &mut root, &mut child, &mut rx, &mut ry, &mut wx, &mut wy, &mut mask,
            );
            // The press holds the pointer; the window manager needs it.
            (x.XUngrabPointer)(d, CurrentTime);
            let mut n = 0;
            let all = (self.xi.XIQueryDevice)(d, XIAllMasterDevices, &mut n);
            for i in 0..n as usize * usize::from(!all.is_null()) {
                if (*all.add(i))._use == XIMasterPointer {
                    (self.xi.XIUngrabDevice)(d, (*all.add(i)).deviceid, CurrentTime);
                }
            }
            if !all.is_null() {
                (self.xi.XIFreeDeviceInfo)(all);
            }
            const MOVE: c_long = 8;
            let data = [rx.into(), ry.into(), MOVE, 1, 1];
            self.send(self.root, window, a.MOVERESIZE, data);
        }
    }

    unsafe fn set_class(&self, w: xlib::Window, id: &str) {
        let class = CString::new(id.replace('\0', "")).unwrap_or_default();
        let mut class = XClassHint {
            res_name: class.as_ptr().cast_mut(),
            res_class: class.as_ptr().cast_mut(),
        };
        unsafe { (self.x.XSetClassHint)(self.d, w, &mut class) };
    }
}

/// All of a window's parts.
fn f_paint(s: &mut Stage, id: u64) -> Vec<Ask> {
    let f = s.frame(id);
    let all = f.map_or(&[][..], |f| &f.parts).iter();
    all.map(|p| Ask::Paint(Spot::Part(id, p.slot))).collect()
}

/// The character of a keysym that says one: Latin-1's, and those X has in
/// Unicode's own numbers.
fn unicode(sym: u32) -> Option<char> {
    match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x0100_0100..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        _ => None,
    }
}

impl Backend for X11 {
    fn deadline(&self) -> Option<Instant> {
        let moves = !self.moving.borrow().is_empty();
        let next = moves.then(|| Instant::now() + Duration::from_millis(8));
        match (next, self.stage.borrow_mut().deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn stage(&self, change: &mut dyn FnMut(&mut Stage) -> Vec<Ask>) {
        self.staged(change);
    }

    fn parent(&self, over: Option<u64>, then: Parent) {
        let w = over.and_then(|id| self.by_id(id));
        then(w.map_or_else(String::new, |w| format!("x11:{:x}", w.outer)));
    }

    fn focused(&self) -> Option<u64> {
        self.last_focused()
    }

    fn command(&self, c: AppCommand) {
        self.obey_app(c);
    }

    fn urgent(&self, on: bool) {
        unsafe {
            for w in self.windows.borrow().values() {
                let mut h: XWMHints = zeroed();
                h.flags = InputHint | if on { XUrgencyHint } else { 0 };
                h.input = 1;
                (self.x.XSetWMHints)(self.d, w.outer, &mut h);
            }
            (self.x.XFlush)(self.d);
        }
    }

    fn set_icon(&self, icon: Option<Icon>) {
        for w in self.windows.borrow().values() {
            self.put_icon(w.outer, icon.as_ref());
        }
        unsafe { (self.x.XFlush)(self.d) };
    }

    fn displays(&self) -> Vec<Screen> {
        self.screens()
    }

    fn copy(&self, what: Arc<Payload>) {
        self.own(self.atoms.CLIPBOARD, Some(what));
    }

    fn global_shortcut(&self, id: &str, keys: Option<&Shortcut>) -> bool {
        self.grab_key(id, keys)
    }

    fn turn(&self, wake: RawFd, timeout: Option<Duration>) -> Result<(), Error> {
        unsafe {
            // This sends what is waiting to be sent, too.
            if (self.x.XPending)(self.d) == 0 {
                poll([(self.x.XConnectionNumber)(self.d), wake], timeout)?;
            }
            dispatch::woke();
            // Those that are here now: more may come as fast as they go.
            for _ in 0..(self.x.XPending)(self.d) {
                let mut e: XEvent = zeroed();
                if (self.x.XPending)(self.d) == 0 {
                    break;
                }
                (self.x.XNextEvent)(self.d, &mut e);
                self.handle(&mut e);
            }
        }
        self.step();
        let asks = self.stage.borrow_mut().tick();
        if !asks.is_empty() {
            self.do_asks(asks);
        }
        Ok(())
    }

    fn create_window(&self, a: WindowAttributes) -> Result<crate::Window, Error> {
        let id = WindowId::next();
        let state = Arc::new(State::new(id));
        let size = a.size().to_physical(self.scale);
        let size = PhysicalSize::new(size.width.max(1), size.height.max(1));
        let at = a.position.map(|p| p.to_physical(self.scale));
        // Bars and panes of its own: in a window around it.
        let own = desktop::draw::can() && stage::wanted(&a.looks, a.decorations);
        let mut insets = (0, 0, 0, 0);
        if own {
            let mut stage = self.stage.borrow_mut();
            stage.add(
                id.0,
                a.looks.clone(),
                &a.title,
                (false, a.decorations),
                a.resizable,
            );
            insets = stage.frame(id.0).map_or(insets, |f| f.insets());
        }
        if let Some(id) = &a.app_id {
            desktop::app::set_id(id);
        }
        let n = |v: i32| (f64::from(v) * self.scale).round() as u32;
        let whole = (
            size.width + n(insets.0 + insets.2),
            size.height + n(insets.1 + insets.3),
        );
        unsafe {
            let x = &self.x;
            // See-through windows have a visual of their own, with alpha.
            let mut info: XVisualInfo = zeroed();
            let alpha = a.transparent
                && (x.XMatchVisualInfo)(self.d, self.screen, 32, TrueColor, &mut info) != 0;
            let (visual, depth) = if alpha {
                (info.visual, info.depth)
            } else {
                (
                    (x.XDefaultVisual)(self.d, self.screen),
                    (x.XDefaultDepth)(self.d, self.screen),
                )
            };
            let mut set: XSetWindowAttributes = zeroed();
            set.colormap = (x.XCreateColormap)(self.d, self.root, visual, AllocNone);
            set.event_mask = ExposureMask
                | StructureNotifyMask
                | VisibilityChangeMask
                | KeyPressMask
                | KeyReleaseMask
                | FocusChangeMask
                | PropertyChangeMask;
            // The border has to be said, or its parent's depth is asked for.
            let window = (x.XCreateWindow)(
                self.d,
                self.root,
                at.map_or(0, |p| p.x as c_int),
                at.map_or(0, |p| p.y as c_int),
                whole.0,
                whole.1,
                0,
                depth,
                InputOutput as c_uint,
                visual,
                CWColormap | CWEventMask | CWBorderPixel,
                &mut set,
            );
            if window == 0 {
                return Err(Error::new("the X server made no window"));
            }
            let outer = window;
            let window = if own {
                // Its keys go up to the outer one, which has the focus.
                set.event_mask = ExposureMask | VisibilityChangeMask;
                let w = (x.XCreateWindow)(
                    self.d,
                    outer,
                    n(insets.0) as c_int,
                    n(insets.1) as c_int,
                    size.width,
                    size.height,
                    0,
                    depth,
                    InputOutput as c_uint,
                    visual,
                    CWColormap | CWEventMask | CWBorderPixel,
                    &mut set,
                );
                (x.XMapWindow)(self.d, w);
                w
            } else {
                outer
            };
            self.select(window, XIAllMasterDevices, &POINTER);
            let atoms = &self.atoms;
            let mut protocols = [atoms.WM_DELETE_WINDOW, atoms.PING];
            (x.XSetWMProtocols)(self.d, outer, protocols.as_mut_ptr(), 2);
            self.set_longs(outer, atoms.PID, XA_CARDINAL, &[std::process::id().into()]);
            self.set_longs(outer, atoms.DND_AWARE, XA_ATOM, &[5]);
            self.set_text(outer, &a.title);
            self.set_class(outer, &desktop::app::id());
            if !a.decorations {
                // Flags: decorations are said. Then: none.
                self.set_longs(outer, atoms.MOTIF, atoms.MOTIF, &[2, 0, 0, 0, 0]);
            }
            let mut wished = Vec::new();
            if a.maximized {
                wished.extend([atoms.MAX_X, atoms.MAX_Y]);
            }
            if a.fullscreen {
                wished.push(atoms.FULLSCREEN);
            }
            if !wished.is_empty() {
                self.set_longs(outer, atoms.STATE, XA_ATOM, &wished);
            }

            {
                let mut now = state.now();
                now.scale = self.scale;
                now.size = size;
                now.refresh_rate = self.refresh_rate();
                now.maximized = a.maximized;
                now.fullscreen = a.fullscreen;
            }
            let context = |m: &Option<Method>| self.context(m.as_ref()?, outer, id.0);
            let win = Rc::new(Win {
                state: state.clone(),
                window,
                outer,
                visual: (visual, depth),
                insets: Cell::new(insets),
                title: RefCell::new(a.title.clone()),
                looks: RefCell::new(a.looks.clone()),
                cut: Cell::new(false),
                seen: Cell::new((0, 0)),
                plain: context(&self.plain),
                method: context(&self.method),
                ime: Cell::new(false),
                preedit: RefCell::default(),
                taken: Cell::new(0),
                held: RefCell::default(),
                modifiers: Cell::default(),
                pointer: Cell::new(PhysicalPosition::new(-1.0, -1.0)),
                icon: Cell::default(),
                visible: Cell::new(true),
                wished: Cell::new(at.map(|p| p.cast())),
                resizable: Cell::new(a.resizable),
                min: Cell::new(a.min_inner_size),
            });
            state.now().theme = super::theme_of(&a.looks);
            self.windows.borrow_mut().insert(id.0, win.clone());
            self.apply_looks(&win, &a.looks, true);
            if own {
                self.arrange(&win, whole);
            }
            self.read_out(&win);

            let mut handle = XlibWindowHandle::new(window);
            handle.visual_id = (x.XVisualIDFromVisual)(visual);
            let display = XlibDisplayHandle::new(NonNull::new(self.d.cast()), self.screen);
            let out = crate::Window::new(
                state,
                Handle::new(
                    id,
                    RawWindowHandle::Xlib(handle),
                    RawDisplayHandle::Xlib(display),
                )?,
            );
            if a.visible {
                let token = desktop::app::take_token();
                if let Some(t) = &token {
                    self.set_text_as(outer, self.atoms.STARTUP_ID, t);
                }
                (x.XMapRaised)(self.d, outer);
                if let Some(t) = &token {
                    self.has_started(outer, t);
                }
            }
            (x.XFlush)(self.d);
            Ok(out)
        }
    }

    fn obey(&self, id: u64, command: Command) -> Result<(), Error> {
        let Some(w) = self.windows.borrow().get(&id).cloned() else {
            return Ok(());
        };
        let window = w.outer;
        let (x, d, a) = (&self.x, self.d, &self.atoms);
        unsafe {
            match command {
                Command::Title(t) => {
                    self.set_text(window, &t);
                    w.title.replace(t.clone());
                    self.staged(|s| s.change(id, |f| f.title = t));
                    self.read_out(&w);
                }
                Command::InnerSize(s) => {
                    let s = s.to_physical(self.scale);
                    if !w.resizable.get() {
                        // It is held to a size: to this one, then.
                        self.hints_for(&w, PhysicalSize::new(s.width, s.height));
                    }
                    let (l, t, r, b) = w.insets.get();
                    let n = |v: i32| (f64::from(v) * self.scale).round() as u32;
                    (x.XResizeWindow)(
                        d,
                        window,
                        s.width.max(1) + n(l + r),
                        s.height.max(1) + n(t + b),
                    );
                }
                Command::MinInnerSize(s) => {
                    w.min.set(s);
                    self.hints(&w);
                }
                Command::Position(p) => {
                    let p = p.to_physical(self.scale);
                    (x.XMoveWindow)(d, window, p.x as c_int, p.y as c_int);
                }
                Command::Visible(true) => {
                    (x.XMapRaised)(d, window);
                }
                Command::Visible(false) => {
                    (x.XUnmapWindow)(d, window);
                }
                Command::Resizable(on) => {
                    w.resizable.set(on);
                    self.hints(&w);
                }
                Command::Cursor(icon) => {
                    w.icon.set(icon);
                    self.show_cursor(&w);
                }
                Command::CursorVisible(on) => {
                    w.visible.set(on);
                    self.show_cursor(&w);
                }
                Command::Grab(mode) => {
                    (x.XUngrabPointer)(d, CurrentTime);
                    self.grabbed.set(false);
                    match mode {
                        CursorGrabMode::None => {}
                        CursorGrabMode::Locked => {
                            return Err(Error::new("X11 can confine the pointer, not lock it"));
                        }
                        CursorGrabMode::Confined => {
                            let mask = ButtonPressMask | ButtonReleaseMask | PointerMotionMask;
                            let r = (x.XGrabPointer)(
                                d,
                                w.window,
                                1,
                                mask as c_uint,
                                GrabModeAsync,
                                GrabModeAsync,
                                w.window,
                                0,
                                CurrentTime,
                            );
                            if r != GrabSuccess {
                                return Err(Error::new(format!(
                                    "the pointer is another program's: {r}"
                                )));
                            }
                            self.grabbed.set(true);
                        }
                    }
                }
                Command::ImeAllowed(on) => {
                    if w.ime.replace(on) != on && w.method.is_some() {
                        w.preedit.borrow_mut().clear();
                        self.focus_method(&w);
                        ime_event(&w, if on { Ime::Enabled } else { Ime::Disabled });
                    }
                }
                Command::ImeArea(p, s) => {
                    if let Some(ic) = w.method {
                        // The candidates go under it.
                        let spot = XPoint {
                            x: p.x as i16,
                            y: (p.y + s.height) as i16,
                        };
                        let list = (x.XVaCreateNestedList)(
                            0,
                            c"spotLocation".as_ptr(),
                            &spot,
                            null_mut::<c_void>(),
                        );
                        (x.XSetICValues)(
                            ic,
                            c"preeditAttributes".as_ptr(),
                            list,
                            null_mut::<c_void>(),
                        );
                        (x.XFree)(list);
                    }
                }
                Command::Maximized(on) => self.wish(window, on, a.MAX_X, a.MAX_Y),
                Command::Fullscreen(on) => self.wish(window, on, a.FULLSCREEN, 0),
                Command::Looks(l) => {
                    let framed = self.stage.borrow_mut().frame(id).is_some();
                    if !framed && stage::wanted(&l, false) {
                        return Err(Error::new(
                            "bars and panes are for a window opened with some",
                        ));
                    }
                    self.apply_looks(&w, &l, false);
                    if let Some(t) = super::theme_of(&l) {
                        w.state.themed(t);
                    }
                    self.staged(|s| s.set_looks(id, *l));
                }
                Command::Minimized(true) => {
                    (x.XIconifyWindow)(d, window, self.screen);
                }
                Command::Minimized(false) | Command::Focus => {
                    (x.XMapRaised)(d, window);
                    // A window manager goes by when the user asked for it.
                    let token = desktop::app::take_token();
                    let at = token.as_deref().and_then(time_of);
                    let data = [1, at.unwrap_or(CurrentTime as c_long), 0, 0, 0];
                    self.send(self.root, window, a.ACTIVE, data);
                    if let Some(t) = token {
                        self.has_started(window, &t);
                    }
                }
                Command::Drag => self.move_by_pointer(window),
                Command::Close => {
                    self.staged(|s| s.remove(id));
                    let parts: Vec<Spot> = {
                        let p = self.pieces.borrow();
                        let its = |s: &&Spot| matches!(s, Spot::Part(of, _) if *of == id);
                        p.keys().filter(its).copied().collect()
                    };
                    for p in parts {
                        self.drop_piece(p);
                    }
                    self.attached
                        .borrow_mut()
                        .retain(|a| a.0 != id && a.1 != id);
                    a11y::gone(w.state.id);
                    self.windows.borrow_mut().remove(&id);
                    for ic in [w.plain, w.method].into_iter().flatten() {
                        (x.XDestroyIC)(ic);
                    }
                    (x.XDestroyWindow)(d, window);
                    dispatch::window(w.state.id, WindowEvent::Destroyed);
                }
            }
            (x.XFlush)(d);
        }
        Ok(())
    }
}

/// The program's name, for a window that gives none.
pub(super) fn program() -> String {
    std::env::args_os()
        .next()
        .and_then(|p| {
            let name = std::path::Path::new(&p).file_name()?;
            Some(name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "threers".into())
}

fn ime_event(w: &Win, ime: Ime) {
    dispatch::window(w.state.id, WindowEvent::Ime(ime));
}

// The method's callbacks. SAFETY, for them all: Xlib calls them from inside
// `XFilterEvent`, on the loop's thread, with the id given to `context`.

fn composing(id: XPointer) -> Option<Rc<Win>> {
    let x = OPEN.with(|o| o.borrow().clone())?;
    let w = x.windows.borrow().get(&(id as usize as u64)).cloned()?;
    w.ime.get().then_some(w)
}

fn tell_preedit(w: &Win, caret: c_int) {
    let chars = w.preedit.borrow();
    let text: String = chars.iter().collect();
    let at: usize = chars
        .iter()
        .take(caret.max(0) as usize)
        .map(|c| c.len_utf8())
        .sum();
    let cursor = (!text.is_empty()).then_some((at, at));
    drop(chars);
    ime_event(w, Ime::Preedit(text, cursor));
}

unsafe extern "C" fn preedit_start(_: XIM, id: XPointer, _: XPointer) -> c_int {
    if let Some(w) = composing(id) {
        w.preedit.borrow_mut().clear();
    }
    -1 // any length
}

unsafe extern "C" fn preedit_done(_: XIM, id: XPointer, _: XPointer) {
    if let Some(w) = composing(id)
        && !std::mem::take(&mut *w.preedit.borrow_mut()).is_empty()
    {
        ime_event(&w, Ime::Preedit(String::new(), None));
    }
}

unsafe extern "C" fn preedit_draw(_: XIM, id: XPointer, data: XPointer) {
    let Some(w) = composing(id) else { return };
    // SAFETY: the structure this callback is documented to get.
    let (first, length, caret, new) = unsafe {
        let c = &*data.cast::<XIMPreeditDrawCallbackStruct>();
        let mut new = None;
        if c.text.is_null() {
            new = Some(String::new());
        } else {
            let t = &*c.text;
            let s = t.string.multi_byte;
            // Null: the text stays, and how it is shown changes.
            if !s.is_null() && t.encoding_is_wchar == 0 {
                new = Some(CStr::from_ptr(s).to_string_lossy().into_owned());
            } else if !s.is_null() {
                let wide = std::slice::from_raw_parts(s.cast::<libc::wchar_t>(), t.length as usize);
                #[allow(clippy::unnecessary_cast)] // signed on some machines
                let text = wide.iter().filter_map(|&c| char::from_u32(c as u32));
                new = Some(text.collect());
            }
        }
        (c.chg_first, c.chg_length, c.caret, new)
    };
    if let Some(new) = new {
        let mut chars = w.preedit.borrow_mut();
        let from = (first.max(0) as usize).min(chars.len());
        let to = from.saturating_add(length.max(0) as usize).min(chars.len());
        chars.splice(from..to, new.chars());
    }
    tell_preedit(&w, caret);
}

unsafe extern "C" fn preedit_caret(_: XIM, id: XPointer, data: XPointer) {
    #[repr(C)]
    struct Caret {
        position: c_int,
        direction: c_int,
        style: c_int,
    }
    const ABSOLUTE: c_int = 10;
    let Some(w) = composing(id) else { return };
    // SAFETY: the structure this callback is documented to get.
    let c = unsafe { &*data.cast::<Caret>() };
    if c.direction == ABSOLUTE {
        tell_preedit(&w, c.position);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_startup_word_is_read() {
        assert_eq!(time_of("gnome-shell/Parts/28-3-host_TIME2125"), Some(2125));
        assert_eq!(time_of("3f2c-of-wayland"), None);
        assert_eq!(quoted(r#"a "b" \c"#), r#""a \"b\" \\c""#);
    }
}

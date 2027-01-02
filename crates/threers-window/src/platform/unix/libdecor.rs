//! Title bars where the compositor draws none (GNOME): `libdecor`, the
//! system's own library for them, opened if it is there.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem::transmute;
use std::ptr::null_mut;

type P = *mut c_void;

/// Its functions, as `libdecor.h` declares them.
macro_rules! functions {
    ($($name:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        #[derive(Clone, Copy)]
        #[allow(non_snake_case)]
        struct Functions {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)+
        }
        impl Functions {
            fn open() -> Option<Self> {
                // SAFETY: a library's start-up code, and functions by the
                // names and types its header gives. It is never closed.
                unsafe {
                    let lib = libc::dlopen(c"libdecor-0.so.0".as_ptr(), libc::RTLD_NOW);
                    if lib.is_null() {
                        return None;
                    }
                    Some(Self {
                        $($name: {
                            let name = concat!("libdecor_", stringify!($name), "\0");
                            let f = libc::dlsym(lib, name.as_ptr().cast());
                            if f.is_null() {
                                return None;
                            }
                            transmute::<P, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(f)
                        },)+
                    })
                }
            }
        }
    };
}

functions! {
    new: fn(P, *const Interface) -> P;
    dispatch: fn(P, c_int) -> c_int;
    decorate: fn(P, P, *const FrameInterface, P) -> P;
    frame_unref: fn(P);
    frame_set_title: fn(P, *const c_char);
    frame_set_app_id: fn(P, *const c_char);
    frame_set_min_content_size: fn(P, c_int, c_int);
    frame_set_capabilities: fn(P, c_int);
    frame_unset_capabilities: fn(P, c_int);
    frame_move: fn(P, P, u32);
    frame_set_maximized: fn(P);
    frame_unset_maximized: fn(P);
    frame_set_fullscreen: fn(P, P);
    frame_unset_fullscreen: fn(P);
    frame_set_minimized: fn(P);
    frame_map: fn(P);
    frame_commit: fn(P, P, P);
    frame_get_xdg_surface: fn(P) -> P;
    frame_translate_coordinate: fn(P, c_int, c_int, *mut c_int, *mut c_int);
    state_new: fn(c_int, c_int) -> P;
    state_free: fn(P);
    configuration_get_content_size: fn(P, P, *mut c_int, *mut c_int) -> bool;
    configuration_get_window_state: fn(P, *mut c_int) -> bool;
}

#[repr(C)]
struct Interface {
    error: unsafe extern "C" fn(P, c_int, *const c_char),
    reserved: [P; 10],
}
#[repr(C)]
struct FrameInterface {
    configure: unsafe extern "C" fn(P, P, P),
    close: unsafe extern "C" fn(P, P),
    commit: unsafe extern "C" fn(P, P),
    dismiss_popup: unsafe extern "C" fn(P, *const c_char, P),
    reserved: [P; 10],
}
// SAFETY: functions, and nulls.
unsafe impl Sync for Interface {}
// SAFETY: as above.
unsafe impl Sync for FrameInterface {}

static INTERFACE: Interface = Interface {
    error,
    reserved: [null_mut(); 10],
};
static FRAME: FrameInterface = FrameInterface {
    configure,
    close,
    commit,
    dismiss_popup,
    reserved: [null_mut(); 10],
};

unsafe extern "C" fn error(_: P, code: c_int, message: *const c_char) {
    // SAFETY: the library's own string.
    let message = unsafe { CStr::from_ptr(message) };
    log::error!("libdecor {code}: {}", message.to_string_lossy());
}

/// What it asks of the window it frames. Called from [`Libdecor::dispatch`]
/// and, some, from inside [`Frame`]'s methods.
pub(super) trait Framed {
    /// The size it is to have, if the compositor says, and how it is shown;
    /// gives back the size it will have.
    fn configure(&self, size: Option<(i32, i32)>, shown: Shown) -> (i32, i32);
    fn close(&self);
    /// Commit the surface: the frame has changed with it.
    fn commit(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Shown {
    pub(super) active: bool,
    pub(super) maximized: bool,
    pub(super) fullscreen: bool,
    pub(super) suspended: bool,
}

struct User {
    functions: Functions,
    window: Box<dyn Framed>,
}

unsafe extern "C" fn configure(frame: P, configuration: P, user: P) {
    // SAFETY: `user` is the box `Frame` keeps, and the rest the library's,
    // good for the call.
    unsafe {
        let user = &*user.cast::<User>();
        let f = &user.functions;
        let (mut w, mut h, mut bits) = (0, 0, 0);
        let said = (f.configuration_get_content_size)(configuration, frame, &mut w, &mut h);
        (f.configuration_get_window_state)(configuration, &mut bits);
        let shown = Shown {
            active: bits & 1 != 0,
            maximized: bits & 2 != 0,
            fullscreen: bits & 4 != 0,
            suspended: bits & 0x80 != 0,
        };
        let (w, h) = user.window.configure(said.then_some((w, h)), shown);
        let state = (f.state_new)(w, h);
        (f.frame_commit)(frame, state, configuration);
        (f.state_free)(state);
    }
}
unsafe extern "C" fn close(_: P, user: P) {
    // SAFETY: as above.
    unsafe { (*user.cast::<User>()).window.close() }
}
unsafe extern "C" fn commit(_: P, user: P) {
    // SAFETY: as above.
    unsafe { (*user.cast::<User>()).window.commit() }
}
unsafe extern "C" fn dismiss_popup(_: P, _: *const c_char, _: P) {}

/// The library, on a display.
pub(super) struct Libdecor {
    functions: Functions,
    context: P,
}

impl Libdecor {
    /// # Safety
    /// `display` is a live `wl_display`, never closed.
    pub(super) unsafe fn open(display: P) -> Option<Self> {
        let functions = Functions::open()?;
        // SAFETY: as the caller promises.
        let context = unsafe { (functions.new)(display, &INTERFACE) };
        (!context.is_null()).then_some(Self { functions, context })
    }

    /// Does what has come for it, without waiting.
    pub(super) fn dispatch(&self) {
        // SAFETY: a live context, on the thread that made it.
        unsafe { (self.functions.dispatch)(self.context, 0) };
    }

    /// A frame round `surface`.
    ///
    /// # Safety
    /// `surface` is a live `wl_surface` with no role, and outlives the frame.
    pub(super) unsafe fn frame(&self, surface: P, window: Box<dyn Framed>) -> Option<Frame> {
        let user = Box::into_raw(Box::new(User {
            functions: self.functions,
            window,
        }));
        // SAFETY: as the caller promises; `user` lives until the frame goes.
        let frame =
            unsafe { (self.functions.decorate)(self.context, surface, &FRAME, user.cast()) };
        let made = Frame {
            functions: self.functions,
            frame,
            user,
        };
        (!frame.is_null()).then_some(made)
    }
}

pub(super) struct Frame {
    functions: Functions,
    frame: P,
    user: *mut User,
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: made by `Libdecor::frame`, and gone after this.
        unsafe {
            if !self.frame.is_null() {
                (self.functions.frame_unref)(self.frame);
            }
            drop(Box::from_raw(self.user));
        }
    }
}

// SAFETY, for them all: a live frame, on the thread that made it.
impl Frame {
    pub(super) fn set_title(&self, title: &str) {
        let title = CString::new(title.replace('\0', "")).unwrap_or_default();
        unsafe { (self.functions.frame_set_title)(self.frame, title.as_ptr()) }
    }
    pub(super) fn set_app_id(&self, id: &str) {
        let id = CString::new(id.replace('\0', "")).unwrap_or_default();
        unsafe { (self.functions.frame_set_app_id)(self.frame, id.as_ptr()) }
    }
    pub(super) fn set_min(&self, w: i32, h: i32) {
        unsafe { (self.functions.frame_set_min_content_size)(self.frame, w, h) }
    }
    pub(super) fn set_resizable(&self, on: bool) {
        const RESIZE: c_int = 2;
        let f = if on {
            self.functions.frame_set_capabilities
        } else {
            self.functions.frame_unset_capabilities
        };
        unsafe { f(self.frame, RESIZE) }
    }
    /// For a menu on it: its `xdg_surface`, and where a place in the contents
    /// is in the frame.
    pub(super) fn parent(&self, (x, y): (i32, i32)) -> (P, (i32, i32)) {
        let (mut fx, mut fy) = (x, y);
        unsafe {
            (self.functions.frame_translate_coordinate)(self.frame, x, y, &mut fx, &mut fy);
            ((self.functions.frame_get_xdg_surface)(self.frame), (fx, fy))
        }
    }
    /// # Safety
    /// `seat` is a live `wl_seat`.
    pub(super) unsafe fn drag(&self, seat: P, serial: u32) {
        unsafe { (self.functions.frame_move)(self.frame, seat, serial) }
    }
    pub(super) fn set_maximized(&self, on: bool) {
        let f = if on {
            self.functions.frame_set_maximized
        } else {
            self.functions.frame_unset_maximized
        };
        unsafe { f(self.frame) }
    }
    pub(super) fn set_fullscreen(&self, on: bool) {
        unsafe {
            if on {
                (self.functions.frame_set_fullscreen)(self.frame, null_mut());
            } else {
                (self.functions.frame_unset_fullscreen)(self.frame);
            }
        }
    }
    pub(super) fn minimize(&self) {
        unsafe { (self.functions.frame_set_minimized)(self.frame) }
    }
    /// Another size, of the program's choosing.
    pub(super) fn resize(&self, w: i32, h: i32) {
        unsafe {
            let state = (self.functions.state_new)(w, h);
            (self.functions.frame_commit)(self.frame, state, null_mut());
            (self.functions.state_free)(state);
        }
    }
    pub(super) fn map(&self) {
        unsafe { (self.functions.frame_map)(self.frame) }
    }
}

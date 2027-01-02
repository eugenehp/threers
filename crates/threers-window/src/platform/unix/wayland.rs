//! Wayland: `xdg-shell` windows, with title bars from the compositor or
//! `libdecor`, and whatever of the newer protocols the compositor has.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer, wl_keyboard,
    wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_subsurface, wl_surface,
    wl_touch,
};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_cursor::CursorTheme;
use wayland_protocols::wp::alpha_modifier::v1::client::wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1;
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::pointer_constraints::zv1::client::{
    zwp_confined_pointer_v1::ZwpConfinedPointerV1,
    zwp_locked_pointer_v1::ZwpLockedPointerV1,
    zwp_pointer_constraints_v1::{Lifetime, ZwpPointerConstraintsV1},
};
use wayland_protocols::wp::pointer_gestures::zv1::client::{
    zwp_pointer_gesture_pinch_v1::{self, ZwpPointerGesturePinchV1},
    zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ZwpTextInputV3},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
    zxdg_toplevel_decoration_v1::{Mode, ZxdgToplevelDecorationV1},
};
use wayland_protocols::xdg::foreign::zv2::client::zxdg_exported_v2::ZxdgExportedV2;
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

mod chrome;

use self::chrome::{At, Extras, Piece, Where};
use super::super::uris;
use super::desktop::payload::Payload;
use super::desktop::{self, a11y};
use super::libdecor::{Frame, Framed, Libdecor, Shown};
use super::stage::{self, Ask, Insets, Spot, Stage};
use super::xkb::Keyboard;
use super::{cursor_names, poll, Backend, Parent, Window as Handle};
use crate::desktop::{AppCommand, DesktopEvent, Display, Icon, Place};
use crate::dpi::{LogicalSize, PhysicalPosition, Size};
use crate::event::{
    DeviceEvent, ElementState, Event, Ime, KeyEvent, MouseButton, MouseScrollDelta, Touch,
    TouchPhase, WindowEvent,
};
use crate::keyboard::ModifiersState;
use crate::state::State;
use crate::{dispatch, Command, CursorGrabMode, CursorIcon, Error, WindowAttributes, WindowId};

const FILES: &str = "text/uri-list";

fn pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: two descriptors, owned from here on.
    unsafe {
        (libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) == 0)
            .then(|| (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])))
    }
}

/// What makes a surface a window.
enum Shell {
    Plain {
        surface: XdgSurface,
        toplevel: XdgToplevel,
        decoration: Option<ZxdgToplevelDecorationV1>,
    },
    Framed(Frame),
}

enum Grab {
    Locked(ZwpLockedPointerV1),
    Confined(ZwpConfinedPointerV1),
}

/// What a window with a frame drawn here stands on: a surface as large as all
/// of it, with nothing on it, and the contents on that. The compositor goes by
/// it: GNOME's has no menu that does not touch it, and a pane's would not
/// touch the contents.
struct Base {
    surface: wl_surface::WlSurface,
    viewport: WpViewport,
    /// The contents, on it.
    sub: wl_subsurface::WlSubsurface,
    mapped: Cell<bool>,
    /// Something of it waits for a commit.
    changed: Cell<bool>,
}

/// `libdecor` calls this from inside its own functions, so it is reached
/// through a `Weak` and nothing in it is borrowed over a call.
struct Win {
    state: Arc<State>,
    surface: wl_surface::WlSurface,
    base: Option<Base>,
    shell: OnceCell<Shell>,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    grab: RefCell<Option<Grab>>,
    /// The displays it is on.
    outputs: RefCell<Vec<wl_output::WlOutput>>,
    /// The compositor's own word on the scale, better than its displays'.
    told_scale: Cell<bool>,
    logical: Cell<(i32, i32)>,
    /// What it goes back to from filling the display.
    restored: Cell<(i32, i32)>,
    /// What the next configure says, until its serial comes.
    pending: Cell<(Option<(i32, i32)>, Shown)>,
    shown: Cell<Shown>,
    configured: Cell<bool>,
    resizable: Cell<bool>,
    min: Cell<Option<Size>>,
    icon: Cell<CursorIcon>,
    visible: Cell<bool>,
    ime: Cell<bool>,
    ime_area: Cell<(i32, i32, i32, i32)>,
    /// What the frame drawn here takes around the contents.
    insets: Cell<Insets>,
    /// With a shadow, and edges to resize it by.
    edges: bool,
    max: Cell<Option<(i32, i32)>>,
    exported: RefCell<Option<(ZxdgExportedV2, Option<String>)>>,
    alpha: RefCell<Option<WpAlphaModifierSurfaceV1>>,
    opacity: Cell<f64>,
    title: RefCell<String>,
}

impl Win {
    fn tell(&self, event: WindowEvent) {
        dispatch::window(self.state.id, event);
    }

    fn scale(&self) -> f64 {
        self.state.now().scale
    }

    fn physical(&self, x: f64, y: f64) -> PhysicalPosition<f64> {
        let k = self.scale();
        PhysicalPosition::new(x * k, y * k)
    }

    /// The surface that is the window to the compositor.
    fn top(&self) -> &wl_surface::WlSurface {
        self.base.as_ref().map_or(&self.surface, |b| &b.surface)
    }

    /// Where on it the frame begins.
    fn corner(&self) -> (i32, i32) {
        let (l, t, ..) = self.insets.get();
        if self.base.is_some() {
            (0, 0)
        } else {
            (-l, -t)
        }
    }

    /// A place in the contents, on it.
    fn on_top(&self, x: i32, y: i32) -> (i32, i32) {
        let (l, t, ..) = self.insets.get();
        let (cx, cy) = self.corner();
        (x + l + cx, y + t + cy)
    }

    /// Has the surface be its size at its scale, from the next frame.
    fn apply(&self) {
        let (w, h) = self.logical.get();
        let k = self.scale();
        if let Some(v) = &self.viewport {
            v.set_destination(w, h);
        } else if self.surface.version() >= 3 {
            self.surface.set_buffer_scale(k as i32);
        }
        if let Some(Shell::Plain { surface, .. }) = self.shell.get() {
            let (l, t, r, b) = self.insets.get();
            let (x, y) = self.corner();
            surface.set_window_geometry(x, y, w + l + r, h + t + b);
            if let Some(base) = &self.base {
                base.viewport.set_destination(w + l + r, h + t + b);
                base.sub.set_position(l, t);
                base.changed.set(true);
            }
        }
        self.state.resized(LogicalSize::new(w, h).to_physical(k));
        // The compositor waits for a frame of this size.
        self.state.redraw.store(true, Ordering::Release);
    }

    fn configure(&self, size: Option<(i32, i32)>, shown: Shown) -> (i32, i32) {
        let before = self.shown.replace(shown);
        // All of it is meant, and the contents are what the frame leaves.
        let (l, t, r, b) = self.insets.get();
        let size = size.map(|(w, h)| (w - l - r, h - t - b));
        let fills = |s: Shown| s.maximized || s.fullscreen;
        let (w, h) = size.unwrap_or(if fills(before) && !fills(shown) {
            self.restored.get()
        } else {
            self.logical.get()
        });
        let size = (w.max(1), h.max(1));
        if !fills(shown) {
            self.restored.set(size);
        }
        {
            let mut now = self.state.now();
            now.maximized = shown.maximized;
            now.fullscreen = shown.fullscreen;
        }
        if before.suspended != shown.suspended {
            self.state.occluded(shown.suspended);
        }
        self.logical.set(size);
        self.configured.set(true);
        self.apply();
        size
    }

    fn rescale(&self, k: f64) {
        self.state.rescaled(k);
        self.apply();
    }

    /// Goes by the displays it is on, where nothing better is told.
    fn outputs_changed(&self) {
        let outputs = self.outputs.borrow();
        let most = |f: fn(&Output) -> &AtomicI32| {
            outputs
                .iter()
                .filter_map(|o| Some(f(o.data::<Output>()?).load(Ordering::Relaxed)))
                .max()
        };
        if let Some(hz) = most(|o| &o.millihertz).filter(|&hz| hz > 0) {
            self.state.now().refresh_rate = Some(hz as f32 / 1000.0);
        }
        let scale = most(|o| &o.scale);
        drop(outputs);
        if let Some(k) = scale
            && !self.told_scale.get()
            && self.viewport.is_none()
        {
            self.rescale(f64::from(k.max(1)));
        }
    }

    fn limits(&self) {
        let logical = |s: Size| {
            let s: LogicalSize<i32> = s.to_logical(self.scale()).cast();
            (s.width.max(1), s.height.max(1))
        };
        let (w, h) = self.min.get().map_or((0, 0), logical);
        let (l, t, r, b) = self.insets.get();
        match self.shell.get() {
            Some(Shell::Plain { toplevel, .. }) => {
                if self.resizable.get() {
                    toplevel.set_min_size(w + l + r, h + t + b);
                    let (w, h) = self
                        .max
                        .get()
                        .map_or((0, 0), |m| (m.0 + l + r, m.1 + t + b));
                    toplevel.set_max_size(w, h);
                } else {
                    let (w, h) = self.logical.get();
                    toplevel.set_min_size(w + l + r, h + t + b);
                    toplevel.set_max_size(w + l + r, h + t + b);
                }
            }
            Some(Shell::Framed(f)) => {
                f.set_min(w.max(1), h.max(1));
                f.set_resizable(self.resizable.get());
            }
            None => {}
        }
    }

    fn resize(&self, size: Size) {
        let s: LogicalSize<i32> = size.to_logical(self.scale()).cast();
        let s = (s.width.max(1), s.height.max(1));
        self.restored.set(s);
        let shown = self.shown.get();
        if shown.maximized || shown.fullscreen {
            return;
        }
        self.logical.set(s);
        if let Some(Shell::Framed(f)) = self.shell.get() {
            f.resize(s.0, s.1);
        }
        self.limits();
        self.apply();
    }
}

impl Drop for Win {
    fn drop(&mut self) {
        // What was made of the surface goes before it.
        if let Some(g) = self.grab.take() {
            release(g);
        }
        if let Some((e, _)) = self.exported.take() {
            e.destroy();
        }
        if let Some(a) = self.alpha.take() {
            a.destroy();
        }
        if let Some(f) = &self.fractional {
            f.destroy();
        }
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        match self.shell.take() {
            Some(Shell::Plain {
                surface,
                toplevel,
                decoration,
            }) => {
                if let Some(d) = decoration {
                    d.destroy();
                }
                toplevel.destroy();
                surface.destroy();
            }
            Some(Shell::Framed(f)) => drop(f),
            None => {}
        }
        if let Some(b) = &self.base {
            b.sub.destroy();
            b.viewport.destroy();
        }
        self.surface.destroy();
        if let Some(b) = &self.base {
            b.surface.destroy();
        }
    }
}

fn release(grab: Grab) {
    match grab {
        Grab::Locked(l) => l.destroy(),
        Grab::Confined(c) => c.destroy(),
    }
}

struct Decorated(Weak<Win>);

impl Framed for Decorated {
    fn configure(&self, size: Option<(i32, i32)>, shown: Shown) -> (i32, i32) {
        match self.0.upgrade() {
            Some(w) => w.configure(size, shown),
            None => size.unwrap_or((1, 1)),
        }
    }
    fn close(&self) {
        if let Some(w) = self.0.upgrade() {
            w.tell(WindowEvent::CloseRequested);
        }
    }
    fn commit(&self) {
        if let Some(w) = self.0.upgrade() {
            w.surface.commit();
        }
    }
}

/// A display's, kept with its object.
struct Output {
    name: u32,
    millihertz: AtomicI32,
    scale: AtomicI32,
    at: Mutex<At>,
}

/// What the compositor may or may not have.
struct Globals {
    compositor: wl_compositor::WlCompositor,
    shm: Option<wl_shm::WlShm>,
    shell: XdgWmBase,
    decorations: Option<ZxdgDecorationManagerV1>,
    fractional: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    shapes: Option<WpCursorShapeManagerV1>,
    constraints: Option<ZwpPointerConstraintsV1>,
    relative: Option<ZwpRelativePointerManagerV1>,
    gestures: Option<ZwpPointerGesturesV1>,
    text: Option<ZwpTextInputManagerV3>,
    data: Option<wl_data_device_manager::WlDataDeviceManager>,
}

/// A wheel's turn or fingers' slide, gathered until the pointer's frame.
#[derive(Default)]
struct Scroll {
    pixels: (f64, f64),
    /// Of 120 a notch.
    notches: (i32, i32),
    fingers: bool,
    stopped: bool,
}

struct Pointer {
    object: wl_pointer::WlPointer,
    shape: Option<WpCursorShapeDeviceV1>,
    relative: Option<ZwpRelativePointerV1>,
    pinch: Option<ZwpPointerGesturePinchV1>,
    entered: u32,
    over: Option<u64>,
    /// On a part of a frame, a menu or an alert, and where on it.
    at: Option<(Where, (f64, f64))>,
    scroll: Scroll,
    /// Fingers are on it, sliding.
    sliding: bool,
    /// Buttons whose press the program was told of.
    held: Vec<MouseButton>,
    pinched: Option<u64>,
    pinch_scale: f64,
}

struct Repeat {
    code: u32,
    at: Instant,
}

/// What the input method has said since its last `done`.
#[derive(Default)]
struct Typed {
    preedit: Option<(String, i32, i32)>,
    commit: Option<String>,
}

/// Something dragged over a window, or dropped on it.
struct Drag {
    offer: wl_data_offer::WlDataOffer,
    over: u64,
}

struct App {
    globals: Globals,
    qh: QueueHandle<App>,
    conn: Connection,
    windows: HashMap<u64, Rc<Win>>,
    outputs: Vec<wl_output::WlOutput>,

    seat: Option<(u32, wl_seat::WlSeat)>,
    pointer: Option<Pointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    touch: Option<wl_touch::WlTouch>,
    text_input: Option<ZwpTextInputV3>,
    data_device: Option<wl_data_device::WlDataDevice>,
    /// The last press's, that a drag of the window has to name.
    pressed: u32,

    keys: Keyboard,
    focused: Option<u64>,
    held: HashSet<u32>,
    modifiers: ModifiersState,
    /// Before the first and between two, as the user has set them.
    repeat: Option<(Duration, Duration)>,
    repeating: Option<Repeat>,
    /// Where each finger is.
    fingers: HashMap<i32, (u64, PhysicalPosition<f64>)>,

    /// The window the input method is on, and the one that has been told so.
    text_over: Option<u64>,
    text_on: Option<u64>,
    typed: Typed,
    composing: bool,

    stage: Stage,
    extras: Extras,
    pieces: HashMap<Where, Piece>,
    /// The menu or the alert the keys go to.
    keys_on: Option<Spot>,
    /// The window that had them last.
    last_focused: Option<u64>,
    /// Waiting for their window's name.
    parents: Vec<(u64, Parent)>,
    primary: Option<ZwpPrimarySelectionDeviceV1>,
    /// What others have copied, in the forms it has.
    clipboard: Option<(wl_data_offer::WlDataOffer, Vec<String>)>,
    /// What is under the pointer while something is dragged out.
    dragged: Option<(wl_surface::WlSurface, Option<WpViewport>)>,

    offers: HashMap<wayland_client::backend::ObjectId, Vec<String>>,
    drag: Option<Drag>,
    dropped: Option<Drag>,
    drops: (mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>),

    cursors: HashMap<u32, CursorTheme>,
    cursor_surface: Option<wl_surface::WlSurface>,
}

pub(super) struct Wayland {
    conn: Connection,
    libdecor: Option<Libdecor>,
    queue: RefCell<EventQueue<App>>,
    app: RefCell<App>,
}

thread_local! {
    /// One connection for the life of the process: a renderer's surfaces
    /// may outlast the loop.
    static OPEN: RefCell<Option<Rc<Wayland>>> = const { RefCell::new(None) };
}

pub(super) fn open() -> Result<Rc<Wayland>, Error> {
    if let Some(w) = OPEN.with(|o| o.borrow().clone()) {
        return Ok(w);
    }
    let conn = Connection::connect_to_env().map_err(|e| Error::new(e.to_string()))?;
    let (list, mut queue) =
        registry_queue_init::<App>(&conn).map_err(|e| Error::new(e.to_string()))?;
    let qh = queue.handle();
    let missing = |e: wayland_client::globals::BindError| Error::new(e.to_string());
    let globals = Globals {
        compositor: list.bind(&qh, 1..=6, ()).map_err(missing)?,
        shell: list.bind(&qh, 1..=6, ()).map_err(missing)?,
        shm: list.bind(&qh, 1..=1, ()).ok(),
        decorations: list.bind(&qh, 1..=1, ()).ok(),
        fractional: list.bind(&qh, 1..=1, ()).ok(),
        viewporter: list.bind(&qh, 1..=1, ()).ok(),
        shapes: list.bind(&qh, 1..=1, ()).ok(),
        constraints: list.bind(&qh, 1..=1, ()).ok(),
        relative: list.bind(&qh, 1..=1, ()).ok(),
        gestures: list.bind(&qh, 1..=3, ()).ok(),
        text: list.bind(&qh, 1..=1, ()).ok(),
        data: list.bind(&qh, 1..=3, ()).ok(),
    };
    let extras = Extras {
        subs: list.bind(&qh, 1..=1, ()).ok(),
        foreign: list.bind(&qh, 1..=1, ()).ok(),
        dialogs: list.bind(&qh, 1..=1, ()).ok(),
        icons: list.bind(&qh, 1..=1, ()).ok(),
        alpha: list.bind(&qh, 1..=1, ()).ok(),
        outputs: list.bind(&qh, 2..=3, ()).ok(),
        primary: list.bind(&qh, 1..=1, ()).ok(),
        activation: list.bind(&qh, 1..=1, ()).ok(),
    };
    // SAFETY: the connection's display, which `OPEN` keeps for good.
    let libdecor = globals
        .decorations
        .is_none()
        .then(|| unsafe { Libdecor::open(conn.backend().display_ptr().cast()) })
        .flatten();
    let mut app = App {
        globals,
        qh,
        conn: conn.clone(),
        windows: HashMap::new(),
        outputs: Vec::new(),
        seat: None,
        pointer: None,
        keyboard: None,
        touch: None,
        text_input: None,
        data_device: None,
        pressed: 0,
        keys: Keyboard::new()?,
        focused: None,
        held: HashSet::new(),
        modifiers: ModifiersState::default(),
        repeat: Some((Duration::from_millis(400), Duration::from_millis(40))),
        repeating: None,
        fingers: HashMap::new(),
        text_over: None,
        text_on: None,
        typed: Typed::default(),
        composing: false,
        stage: Stage::default(),
        extras,
        pieces: HashMap::new(),
        keys_on: None,
        last_focused: None,
        parents: Vec::new(),
        primary: None,
        clipboard: None,
        dragged: None,
        offers: HashMap::new(),
        drag: None,
        dropped: None,
        drops: mpsc::channel(),
        cursors: HashMap::new(),
        cursor_surface: None,
    };
    app.find(&list);
    // The seat's keyboard and pointer, and the displays' scales.
    for _ in 0..2 {
        queue
            .roundtrip(&mut app)
            .map_err(|e| Error::new(e.to_string()))?;
    }
    let w = Rc::new(Wayland {
        conn,
        libdecor,
        queue: RefCell::new(queue),
        app: RefCell::new(app),
    });
    OPEN.with(|o| *o.borrow_mut() = Some(w.clone()));
    Ok(w)
}

impl App {
    /// The displays and the seat that are there from the start.
    fn find(&mut self, list: &GlobalList) {
        for g in list.contents().clone_list() {
            self.appeared(list.registry(), g.name, &g.interface, g.version);
        }
    }

    fn appeared(
        &mut self,
        registry: &wl_registry::WlRegistry,
        name: u32,
        interface: &str,
        version: u32,
    ) {
        if interface == wl_output::WlOutput::interface().name {
            let data = Output {
                name,
                millihertz: AtomicI32::new(0),
                scale: AtomicI32::new(1),
                at: Mutex::default(),
            };
            let o = registry.bind(name, version.min(4), &self.qh, data);
            if let Some(m) = &self.extras.outputs {
                m.get_xdg_output(&o, &self.qh, name);
            }
            self.outputs.push(o);
        } else if interface == wl_seat::WlSeat::interface().name && self.seat.is_none() {
            let seat: wl_seat::WlSeat = registry.bind(name, version.min(8), &self.qh, ());
            self.text_input = self
                .globals
                .text
                .as_ref()
                .map(|t| t.get_text_input(&seat, &self.qh, ()));
            self.data_device = self
                .globals
                .data
                .as_ref()
                .map(|d| d.get_data_device(&seat, &self.qh, ()));
            self.primary = self
                .extras
                .primary
                .as_ref()
                .map(|p| p.get_device(&seat, &self.qh, ()));
            self.seat = Some((name, seat));
        }
    }

    fn win_of(&self, surface: &wl_surface::WlSurface) -> Option<Rc<Win>> {
        // `libdecor`'s surfaces come here too, and have no data of ours.
        self.win(Some(*surface.data::<u64>()?))
    }

    fn win(&self, id: Option<u64>) -> Option<Rc<Win>> {
        self.windows.get(&id?).cloned()
    }

    /// Puts the base under a new window at once: a program may show frames
    /// before it is back here, and a second waits for the first to be seen.
    fn stand(&self, w: &Win) {
        if let Some(b) = w.base.as_ref().filter(|b| !b.mapped.get())
            && let Some(clear) = self.buffer(&[0; 4], 1, 1)
        {
            b.surface.attach(Some(&clear), 0, 0);
            b.surface.commit();
            b.mapped.set(true);
            b.changed.set(false);
        }
    }

    /// After the program has drawn: the frame is of the size its contents are.
    fn settle(&self) {
        for b in self.windows.values().filter_map(|w| w.base.as_ref()) {
            if b.mapped.get() && b.changed.replace(false) {
                b.surface.commit();
            }
        }
    }

    fn over(&self) -> Option<Rc<Win>> {
        self.win(self.pointer.as_ref()?.over)
    }

    // Keys.

    fn key(&mut self, code: u32, pressed: bool) {
        let w = self.win(self.focused);
        if w.is_none() && self.keys_on.is_none() {
            return;
        }
        if pressed {
            self.held.insert(code);
        } else if !self.held.remove(&code) {
            return;
        }
        if pressed {
            if let Some((delay, _)) = self.repeat
                && self.keys.repeats(code)
            {
                let at = Instant::now() + delay;
                self.repeating = Some(Repeat { code, at });
            }
        } else if self.repeating.as_ref().is_some_and(|r| r.code == code) {
            self.repeating = None;
        }
        let event = self.keys.key(code, ElementState::of(pressed), false);
        self.tell_key(event);
    }

    /// To what is drawn here if it is for that, else to the program.
    fn tell_key(&mut self, event: KeyEvent) {
        let alert = match self.keys_on {
            Some(Spot::Alert(id)) => Some(id),
            _ => self.focused.and_then(|w| self.stage.blocked(w)),
        };
        if let Some(asks) = self.stage.key(self.focused, alert, &event, self.modifiers) {
            return self.do_asks(asks);
        }
        if let Some(w) = self.win(self.focused) {
            w.tell(WindowEvent::KeyboardInput { event });
        }
    }

    /// The window as a screen reader is told of it.
    fn read_out(&self, w: &Win) {
        let (x, y) = w.logical.get();
        let (l, t, r, b) = w.insets.get();
        let size = (f64::from(x + l + r), f64::from(y + t + b));
        a11y::window(w.state.id, &w.title.borrow(), w.state.now().focused, size);
    }

    /// A menu over a window's own contents.
    fn menu_over(&mut self, id: u64, lines: Vec<desktop::ui::Line>, at: crate::desktop::Area) {
        let Some(w) = self.win(Some(id)) else { return };
        let dark = desktop::theme() == Some(crate::Theme::Dark);
        let asks = self
            .stage
            .popup(Spot::Contents(id), lines, at, w.scale(), dark);
        self.do_asks(asks);
    }

    /// The compositor sends a press and a release; what comes between is ours.
    fn repeat_keys(&mut self) {
        let now = Instant::now();
        let Some((_, every)) = self.repeat else {
            return;
        };
        let Some(r) = self.repeating.as_mut().filter(|r| r.at <= now) else {
            return;
        };
        // One, however late: a program that was busy does not get them all.
        r.at = (r.at + every).max(now);
        let code = r.code;
        let event = self.keys.key(code, ElementState::Pressed, true);
        self.tell_key(event);
    }

    fn set_modifiers(&mut self, now: ModifiersState) {
        if std::mem::replace(&mut self.modifiers, now) != now
            && let Some(w) = self.win(self.focused)
        {
            w.tell(WindowEvent::ModifiersChanged(now));
        }
    }

    fn unfocus(&mut self) {
        self.repeating = None;
        self.held.clear();
        self.keys.reset();
        self.set_modifiers(ModifiersState::default());
        let id = self.focused.take();
        self.keys_on = None;
        if let Some(w) = self.win(id) {
            w.state.focus(false);
            self.read_out(&w);
        }
    }

    // The input method.

    /// Turns it on or off, if what the window wants is not how it is.
    fn sync_text(&mut self) {
        let Some(t) = &self.text_input else { return };
        let want = self.text_over.filter(|id| {
            self.stage.types(*id) || self.windows.get(id).is_some_and(|w| w.ime.get())
        });
        if want == self.text_on {
            return;
        }
        let before = std::mem::replace(&mut self.text_on, want);
        if want.is_some() {
            t.enable();
            t.set_content_type(
                zwp_text_input_v3::ContentHint::None,
                zwp_text_input_v3::ContentPurpose::Normal,
            );
            if let Some(w) = self.win(want) {
                let (x, y, wide, high) = w.ime_area.get();
                let (x, y) = w.on_top(x, y);
                t.set_cursor_rectangle(x, y, wide, high);
            }
        } else {
            t.disable();
        }
        t.commit();
        self.typed = Typed::default();
        let composing = std::mem::take(&mut self.composing);
        if let Some(w) = self.win(before) {
            if composing {
                w.tell(WindowEvent::Ime(Ime::Preedit(String::new(), None)));
            }
            w.tell(WindowEvent::Ime(Ime::Disabled));
        }
        if let Some(w) = self.win(want) {
            w.tell(WindowEvent::Ime(Ime::Enabled));
        }
    }

    fn typed(&mut self) {
        let Typed { preedit, commit } = std::mem::take(&mut self.typed);
        if let Some(id) = self.text_on.filter(|id| self.stage.types(*id)) {
            let asks = self.stage.put(Some(id), None, &commit.unwrap_or_default());
            return self.do_asks(asks);
        }
        let Some(w) = self.win(self.text_on) else {
            return;
        };
        if self.composing && (commit.is_some() || preedit.is_none()) {
            w.tell(WindowEvent::Ime(Ime::Preedit(String::new(), None)));
        }
        self.composing = false;
        if let Some(text) = commit.filter(|t| !t.is_empty()) {
            w.tell(WindowEvent::Ime(Ime::Commit(text)));
        }
        if let Some((text, a, b)) = preedit {
            self.composing = true;
            let at = |n: i32| {
                usize::try_from(n)
                    .ok()
                    .filter(|&n| text.is_char_boundary(n))
            };
            let cursor = at(a).zip(at(b));
            w.tell(WindowEvent::Ime(Ime::Preedit(text, cursor)));
        }
    }

    // The pointer.

    fn show_cursor(&mut self) {
        let Some(at) = self.pointer.as_ref().map(|p| p.at) else {
            return;
        };
        let (icon, visible, scale) = match (at, self.over()) {
            (Some((at, place)), _) => (self.at_cursor(at, place), true, self.most_scale()),
            (_, Some(w)) => (w.icon.get(), w.visible.get(), w.scale()),
            _ => return,
        };
        let Some(p) = &self.pointer else { return };
        if !visible {
            p.object.set_cursor(p.entered, None, 0, 0);
            return;
        }
        if let Some(shape) = &p.shape {
            // Its numbers are in the order of `CursorIcon`'s names.
            if let Ok(s) = wp_cursor_shape_device_v1::Shape::try_from(icon as u32 + 1) {
                shape.set_shape(p.entered, s);
            }
            return;
        }
        let Some(shm) = self.globals.shm.clone() else {
            return;
        };
        let k = scale.ceil().max(1.0) as u32;
        if let std::collections::hash_map::Entry::Vacant(e) = self.cursors.entry(k) {
            let size = std::env::var("XCURSOR_SIZE")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(24u32);
            let Ok(theme) = CursorTheme::load(&self.conn, shm, size * k) else {
                return;
            };
            e.insert(theme);
        }
        let Some(theme) = self.cursors.get_mut(&k) else {
            return;
        };
        let names = cursor_names(icon).iter().chain(&["default", "left_ptr"]);
        let Some(image) = names
            .filter_map(|n| theme.get_cursor(n).map(|c| c[0].clone()))
            .next()
        else {
            return;
        };
        let surface = self
            .cursor_surface
            .get_or_insert_with(|| self.globals.compositor.create_surface(&self.qh, ()));
        let ((hx, hy), k) = (image.hotspot(), k as i32);
        p.object
            .set_cursor(p.entered, Some(surface), hx as i32 / k, hy as i32 / k);
        if surface.version() >= 3 {
            surface.set_buffer_scale(k);
        }
        surface.attach(Some(&image), 0, 0);
        surface.damage(0, 0, i32::MAX, i32::MAX);
        surface.commit();
    }

    fn scrolled(&mut self) {
        let Some(p) = &mut self.pointer else { return };
        let s = std::mem::take(&mut p.scroll);
        let id = p.over;
        if let Some((Where::Spot(spot), _)) = p.at {
            let lines = f64::from(s.notches.1) / 120.0 * 40.0;
            let by = if s.notches.1 != 0 { lines } else { s.pixels.1 };
            let asks = self.stage.scrolled(spot, by);
            return self.do_asks(asks);
        }
        let before = p.sliding;
        if s.fingers || s.stopped {
            p.sliding = !s.stopped;
        }
        let Some(w) = self.win(id) else { return };
        // Down and right are more here, and less in an event.
        let delta = if s.notches != (0, 0) {
            let (x, y) = s.notches;
            MouseScrollDelta::LineDelta(-x as f32 / 120.0, -y as f32 / 120.0)
        } else if s.pixels != (0.0, 0.0) || (s.stopped && before) {
            // Not -0, for a slide that has stopped.
            MouseScrollDelta::PixelDelta(w.physical(0.0 - s.pixels.0, 0.0 - s.pixels.1))
        } else {
            return;
        };
        let phase = match (s.fingers || s.stopped, before) {
            (true, true) if s.stopped => TouchPhase::Ended,
            (true, false) => TouchPhase::Started,
            _ => TouchPhase::Moved,
        };
        w.tell(WindowEvent::MouseWheel { delta, phase });
    }

    fn moved(&self, w: &Win, x: f64, y: f64) {
        let position = w.physical(x, y);
        w.tell(WindowEvent::CursorMoved { position });
    }

    fn lose_pointer(&mut self) {
        let Some(p) = self.pointer.take() else { return };
        if let Some(w) = self.win(p.over) {
            w.tell(WindowEvent::CursorLeft);
        }
        for w in self.windows.values() {
            if let Some(g) = w.grab.take() {
                release(g);
            }
        }
        if let Some(s) = p.shape {
            s.destroy();
        }
        if let Some(r) = p.relative {
            r.destroy();
        }
        if let Some(g) = p.pinch {
            g.destroy();
        }
        if p.object.version() >= 3 {
            p.object.release();
        }
    }

    fn lose_keyboard(&mut self) {
        self.unfocus();
        if let Some(k) = self.keyboard.take()
            && k.version() >= 3
        {
            k.release();
        }
    }

    fn lose_touch(&mut self) {
        self.cancel_touches();
        if let Some(t) = self.touch.take()
            && t.version() >= 3
        {
            t.release();
        }
    }

    fn touched(&self, id: i32, over: u64, phase: TouchPhase, location: PhysicalPosition<f64>) {
        if let Some(w) = self.win(Some(over)) {
            w.tell(WindowEvent::Touch(Touch {
                phase,
                location,
                force: None,
                id: id as u64,
            }));
        }
    }

    fn cancel_touches(&mut self) {
        for (id, (over, at)) in std::mem::take(&mut self.fingers) {
            self.touched(id, over, TouchPhase::Cancelled, at);
        }
    }

    // Files dropped.

    /// Reads what was dropped, on a thread: the other program writes it when
    /// it likes, or never.
    fn read_drop(&mut self, drag: Drag) {
        let Some((read, write)) = pipe() else { return };
        drag.offer.receive(FILES.into(), write.as_fd());
        self.dropped = Some(drag);
        let send = self.drops.0.clone();
        let Ok(remote) = super::remote() else { return };
        std::thread::spawn(move || {
            let mut list = Vec::new();
            // Of paths: more than this is something else.
            let _ = File::from(read).take(16 << 20).read_to_end(&mut list);
            let _ = send.send(list);
            remote.wake();
        });
    }

    fn take_drops(&mut self) {
        while let Ok(list) = self.drops.1.try_recv() {
            let Some(d) = self.dropped.take() else { return };
            if let Some(w) = self.win(Some(d.over)) {
                for f in uris::files(&list) {
                    w.tell(WindowEvent::DroppedFile(f));
                }
            }
            if d.offer.version() >= 3 {
                d.offer.finish();
            }
            d.offer.destroy();
        }
    }

    fn forget_drag(&mut self) {
        if let Some(d) = self.drag.take() {
            self.offers.remove(&d.offer.id());
            d.offer.destroy();
        }
    }
}

impl Wayland {
    pub(super) fn has_title_bars(&self) -> bool {
        self.libdecor.is_some() || self.app.borrow().globals.decorations.is_some()
    }

    fn lost(&self, e: impl std::fmt::Display) -> Error {
        // What the compositor had against it says more than a closed pipe.
        match self.conn.protocol_error() {
            Some(p) => Error::new(format!("Wayland: {p}")),
            None => Error::new(format!("Wayland: {e}")),
        }
    }

    fn flush(&self) -> Result<(), Error> {
        match self.conn.flush() {
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => Ok(()),
            r => r.map_err(|e| self.lost(e)),
        }
    }

    fn dispatch(&self) -> Result<(), Error> {
        if let Some(l) = &self.libdecor {
            l.dispatch();
        }
        self.queue
            .borrow_mut()
            .dispatch_pending(&mut self.app.borrow_mut())
            .map_err(|e| self.lost(e))?;
        Ok(())
    }
}

impl Backend for Wayland {
    fn deadline(&self) -> Option<Instant> {
        let mut app = self.app.borrow_mut();
        let keys = app.repeating.as_ref().map(|r| r.at);
        match (keys, app.stage.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn stage(&self, change: &mut dyn FnMut(&mut Stage) -> Vec<Ask>) {
        let mut app = self.app.borrow_mut();
        let asks = change(&mut app.stage);
        app.do_asks(asks);
        app.sync_text();
    }

    fn parent(&self, over: Option<u64>, then: Parent) {
        self.app.borrow_mut().parent(over, then);
    }

    fn focused(&self) -> Option<u64> {
        let app = self.app.borrow();
        let last = app.last_focused.filter(|id| app.windows.contains_key(id));
        last.or_else(|| app.windows.keys().max().copied())
    }

    fn set_icon(&self, icon: Option<Icon>) {
        self.app.borrow_mut().set_icon(icon.as_ref());
    }

    fn displays(&self) -> Vec<Display> {
        self.app.borrow().displays()
    }

    fn copy(&self, what: Arc<Payload>) {
        self.app.borrow_mut().copy(what);
    }

    fn command(&self, c: AppCommand) {
        use AppCommand as C;
        let mut app = self.app.borrow_mut();
        let no = |what: &str| log::warn!("Wayland lets no program {what}");
        match c {
            C::Share(id, items, at) => {
                let lines = desktop::payload::share(items);
                app.menu_over(id.0, lines, at);
            }
            C::Fonts(family, size) => {
                let w = app.last_focused.and_then(|id| app.win(Some(id)));
                let Some(w) = w else { return };
                let lines = desktop::payload::fonts(&family, size);
                app.menu_over(
                    w.state.id.0,
                    lines,
                    crate::desktop::Area::new(12.0, 0.0, 1.0, 1.0),
                );
            }
            C::DragOut(id, items, picture) => {
                let what = Payload::new(items);
                app.drag_out(id.0, &what, picture);
            }
            C::Selection(text) => app.select(text.map(|t| Payload::text(&t))),
            C::Attach(parent, child, on) => {
                let (p, c) = (app.win(Some(parent.0)), app.win(Some(child.0)));
                let top = |w: &Option<Rc<Win>>| match w.as_ref()?.shell.get()? {
                    Shell::Plain { toplevel, .. } => Some(toplevel.clone()),
                    Shell::Framed(_) => None,
                };
                if let Some(c) = top(&c) {
                    c.set_parent(top(&p).filter(|_| on).as_ref());
                }
            }
            C::Animate(id, to, _) => {
                let Some(w) = app.win(Some(id.0)) else { return };
                if to.position.is_some() {
                    no("place its window");
                }
                if let Some(s) = to.size {
                    w.resize(s.into());
                    app.dress(id.0);
                }
                if let Some(o) = to.opacity
                    && let Some(f) = app.stage.frame(id.0)
                {
                    let mut looks = f.looks.clone();
                    looks.opacity = o;
                    app.apply_looks(&w, &looks);
                }
            }
            C::Place(id, place, _) => {
                let w = app.win(Some(id.0));
                match w.as_ref().and_then(|w| w.shell.get()) {
                    Some(Shell::Plain { toplevel, .. }) if place == Place::Fill => {
                        toplevel.set_maximized();
                    }
                    Some(Shell::Framed(f)) if place == Place::Fill => f.set_maximized(true),
                    _ => no("place its window"),
                }
            }
            C::Popover(..) | C::ClosePopover(_) => no("put a window by another"),
            C::AddTab(..) | C::Tab(..) => log::debug!("windows are no tabs here"),
            _ => {}
        }
        drop(app);
        if let Err(e) = self.flush() {
            log::debug!("{e}");
        }
    }

    fn turn(&self, wake: RawFd, timeout: Option<Duration>) -> Result<(), Error> {
        self.app.borrow().settle();
        // Whatever another reader, the renderer or `libdecor`, has read for
        // us is taken before sleeping on the socket.
        let guard = loop {
            self.dispatch()?;
            if let Some(g) = self.queue.borrow().prepare_read() {
                break g;
            }
        };
        self.flush()?;
        let timeout = if dispatch::pending() {
            Some(Duration::ZERO)
        } else {
            timeout
        };
        poll([self.conn.backend().poll_fd().as_raw_fd(), wake], timeout)?;
        dispatch::woke();
        match guard.read() {
            Err(WaylandError::Io(e)) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => return Err(self.lost(e)),
            Ok(_) => {}
        }
        self.dispatch()?;
        let mut app = self.app.borrow_mut();
        app.repeat_keys();
        app.take_drops();
        let asks = app.stage.tick();
        app.do_asks(asks);
        drop(app);
        self.flush()
    }

    fn create_window(&self, a: WindowAttributes) -> Result<crate::Window, Error> {
        let id = WindowId::next();
        let state = Arc::new(State::new(id));
        let win = {
            let app = &mut *self.app.borrow_mut();
            // Bars and panes of its own: this draws the title bar too.
            let own = app.extras.subs.is_some()
                && desktop::draw::can()
                && stage::wanted(&a.looks, a.decorations);
            let (g, qh) = (&app.globals, &app.qh);
            // A guess, till the compositor says: it has one display, mostly.
            let guess = app
                .outputs
                .iter()
                .filter_map(|o| Some(o.data::<Output>()?.scale.load(Ordering::Relaxed)))
                .max()
                .unwrap_or(1)
                .max(1);
            state.now().scale = f64::from(guess);
            let surface = g.compositor.create_surface(qh, id.0);
            // Both or neither: a scale that is no whole number needs a
            // viewport to say the size by.
            let (viewport, fractional) = match (&g.viewporter, &g.fractional) {
                (Some(v), Some(f)) => (
                    Some(v.get_viewport(&surface, qh, ())),
                    Some(f.get_fractional_scale(&surface, qh, id.0)),
                ),
                _ => (None, None),
            };
            if !a.transparent {
                let all = g.compositor.create_region(qh, ());
                all.add(0, 0, i32::MAX, i32::MAX);
                surface.set_opaque_region(Some(&all));
                all.destroy();
            }
            let base = match (&g.viewporter, &app.extras.subs) {
                (Some(v), Some(subs)) if own => {
                    let base = g.compositor.create_surface(qh, id.0);
                    let none = g.compositor.create_region(qh, ());
                    base.set_input_region(Some(&none));
                    none.destroy();
                    let sub = subs.get_subsurface(&surface, &base, qh, ());
                    sub.set_desync();
                    Some(Base {
                        viewport: v.get_viewport(&base, qh, ()),
                        surface: base,
                        sub,
                        mapped: Cell::new(false),
                        changed: Cell::new(false),
                    })
                }
                _ => None,
            };
            let size: LogicalSize<i32> = a.size().to_logical(f64::from(guess)).cast();
            let size = (size.width.max(1), size.height.max(1));
            let win = Rc::new(Win {
                state: state.clone(),
                surface,
                base,
                shell: OnceCell::new(),
                viewport,
                fractional,
                grab: RefCell::default(),
                outputs: RefCell::default(),
                told_scale: Cell::new(false),
                logical: Cell::new(size),
                restored: Cell::new(size),
                pending: Cell::default(),
                shown: Cell::default(),
                configured: Cell::new(false),
                resizable: Cell::new(a.resizable),
                min: Cell::new(a.min_inner_size),
                icon: Cell::default(),
                visible: Cell::new(true),
                ime: Cell::new(false),
                ime_area: Cell::default(),
                insets: Cell::default(),
                edges: own && a.decorations && a.looks.shadow,
                max: Cell::default(),
                exported: RefCell::default(),
                alpha: RefCell::default(),
                opacity: Cell::new(1.0),
                title: RefCell::new(a.title.clone()),
            });
            if own {
                let bar = a.decorations;
                app.stage
                    .add(id.0, a.looks.clone(), &a.title, (bar, bar), a.resizable);
                if let Some(f) = app.stage.frame(id.0) {
                    win.insets.set(f.insets());
                }
            }
            state.now().theme = super::theme_of(&a.looks);
            if let Some(id) = &a.app_id {
                desktop::app::set_id(id);
            }
            let app_id = desktop::app::id();
            let frame = self
                .libdecor
                .as_ref()
                .filter(|_| a.decorations && !own)
                .and_then(|l| {
                    let surface = win.surface.id().as_ptr().cast();
                    let window = Box::new(Decorated(Rc::downgrade(&win)));
                    // SAFETY: a new surface; `Win` lets the frame go first.
                    unsafe { l.frame(surface, window) }
                });
            let shell = if let Some(f) = frame {
                f.set_title(&a.title);
                f.set_app_id(&app_id);
                if a.maximized {
                    f.set_maximized(true);
                }
                if a.fullscreen {
                    f.set_fullscreen(true);
                }
                Shell::Framed(f)
            } else {
                let surface = g.shell.get_xdg_surface(win.top(), qh, id.0);
                let toplevel = surface.get_toplevel(qh, id.0);
                toplevel.set_title(a.title.clone());
                toplevel.set_app_id(app_id);
                let decoration = g.decorations.as_ref().map(|d| {
                    let d = d.get_toplevel_decoration(&toplevel, qh, ());
                    d.set_mode(if a.decorations && !own {
                        Mode::ServerSide
                    } else {
                        Mode::ClientSide
                    });
                    d
                });
                if a.maximized {
                    toplevel.set_maximized();
                }
                if a.fullscreen {
                    toplevel.set_fullscreen(None);
                }
                Shell::Plain {
                    surface,
                    toplevel,
                    decoration,
                }
            };
            let _ = win.shell.set(shell);
            win.limits();
            match win.shell.get() {
                Some(Shell::Framed(f)) => f.map(),
                _ => win.top().commit(),
            }
            app.windows.insert(id.0, win.clone());
            app.apply_looks(&win, &a.looks);
            win
        };
        // Nothing may be drawn before the first configure.
        let ready = dispatch::hold(|| {
            let until = Instant::now() + Duration::from_secs(5);
            while !win.configured.get() {
                if Instant::now() > until {
                    return Err(Error::new("the compositor does not show the window"));
                }
                if let Some(l) = &self.libdecor {
                    l.dispatch();
                }
                self.queue
                    .borrow_mut()
                    .roundtrip(&mut self.app.borrow_mut())
                    .map_err(|e| self.lost(e))?;
            }
            Ok(())
        });
        if let Err(e) = ready {
            self.app.borrow_mut().windows.remove(&id.0);
            return Err(e);
        }
        // Pixels asked for are of the scale it has turned out to have.
        if let Some(size @ Size::Physical(_)) = a.inner_size {
            win.resize(size);
        }
        win.limits();
        {
            let mut app = self.app.borrow_mut();
            app.dress(id.0);
            app.read_out(&win);
            app.has_started(&win);
        }

        let surface = NonNull::new(win.surface.id().as_ptr().cast());
        let display = NonNull::new(self.conn.backend().display_ptr().cast());
        let (Some(surface), Some(display)) = (surface, display) else {
            return Err(Error::new("the connection has closed"));
        };
        self.flush()?;
        Ok(crate::Window::new(
            state,
            Handle::new(
                id,
                RawWindowHandle::Wayland(WaylandWindowHandle::new(surface)),
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display)),
            )?,
        ))
    }

    fn obey(&self, id: u64, command: Command) -> Result<(), Error> {
        let mut app = self.app.borrow_mut();
        let Some(w) = app.win(Some(id)) else {
            return Ok(());
        };
        let Some(shell) = w.shell.get() else {
            return Ok(());
        };
        let no = |what: &str| Err(Error::new(format!("Wayland lets no program {what}")));
        match command {
            Command::Title(t) => {
                match shell {
                    Shell::Plain { toplevel, .. } => toplevel.set_title(t.clone()),
                    Shell::Framed(f) => f.set_title(&t),
                }
                w.title.replace(t.clone());
                let asks = app.stage.change(id, |f| f.title = t);
                app.do_asks(asks);
                app.read_out(&w);
            }
            Command::InnerSize(s) => {
                w.resize(s);
                app.dress(id);
            }
            Command::MinInnerSize(s) => {
                w.min.set(s);
                w.limits();
            }
            Command::Looks(l) => {
                if app.stage.frame(id).is_none() && stage::wanted(&l, false) {
                    return Err(Error::new(
                        "bars and panes are for a window opened with some",
                    ));
                }
                app.apply_looks(&w, &l);
                if let Some(t) = super::theme_of(&l) {
                    w.state.themed(t);
                }
                let asks = app.stage.set_looks(id, *l);
                app.do_asks(asks);
            }
            Command::Position(_) => return no("place its window"),
            Command::Visible(_) => return no("hide its window"),
            Command::Focus => {
                if app.extras.activation.is_none() {
                    return no("take the focus");
                }
                app.come_forward(&w);
            }
            Command::Minimized(false) => return no("bring its window back"),
            Command::Resizable(on) => {
                w.resizable.set(on);
                w.limits();
                let asks = app.stage.change(id, |f| f.resizable = on);
                app.do_asks(asks);
            }
            Command::Cursor(icon) => {
                if w.icon.replace(icon) != icon && app.over().is_some_and(|o| Rc::ptr_eq(&o, &w)) {
                    app.show_cursor();
                }
            }
            Command::CursorVisible(on) => {
                if w.visible.replace(on) != on && app.over().is_some_and(|o| Rc::ptr_eq(&o, &w)) {
                    app.show_cursor();
                }
            }
            Command::Grab(mode) => {
                // One at a time, or it is an error that ends the connection.
                if let Some(g) = w.grab.take() {
                    release(g);
                }
                if mode != CursorGrabMode::None {
                    let (Some(c), Some(p)) = (&app.globals.constraints, &app.pointer) else {
                        return Err(Error::new("no pointer that can be held"));
                    };
                    let (s, p, qh) = (&w.surface, &p.object, &app.qh);
                    let grab = if mode == CursorGrabMode::Locked {
                        Grab::Locked(c.lock_pointer(s, p, None, Lifetime::Persistent, qh, ()))
                    } else {
                        Grab::Confined(c.confine_pointer(s, p, None, Lifetime::Persistent, qh, ()))
                    };
                    w.grab.replace(Some(grab));
                }
            }
            Command::ImeAllowed(on) => {
                w.ime.set(on);
                app.sync_text();
            }
            Command::ImeArea(p, s) => {
                let k = w.scale();
                let n = |v: f64| (v / k).round() as i32;
                let area = (n(p.x), n(p.y), n(s.width).max(1), n(s.height).max(1));
                if w.ime_area.replace(area) != area
                    && app.text_on == Some(id)
                    && let Some(t) = &app.text_input
                {
                    let (x, y) = w.on_top(area.0, area.1);
                    t.set_cursor_rectangle(x, y, area.2, area.3);
                    t.commit();
                }
            }
            Command::Maximized(on) => match shell {
                Shell::Plain { toplevel, .. } if on => toplevel.set_maximized(),
                Shell::Plain { toplevel, .. } => toplevel.unset_maximized(),
                Shell::Framed(f) => f.set_maximized(on),
            },
            Command::Fullscreen(on) => match shell {
                Shell::Plain { toplevel, .. } if on => toplevel.set_fullscreen(None),
                Shell::Plain { toplevel, .. } => toplevel.unset_fullscreen(),
                Shell::Framed(f) => f.set_fullscreen(on),
            },
            Command::Minimized(true) => match shell {
                Shell::Plain { toplevel, .. } => toplevel.set_minimized(),
                Shell::Framed(f) => f.minimize(),
            },
            Command::Drag => {
                let Some((_, seat)) = &app.seat else {
                    return Err(Error::new("no pointer"));
                };
                match shell {
                    Shell::Plain { toplevel, .. } => toplevel._move(seat, app.pressed),
                    // SAFETY: a live seat.
                    Shell::Framed(f) => unsafe {
                        f.drag(seat.id().as_ptr().cast(), app.pressed);
                    },
                }
            }
            Command::Close => {
                let asks = app.stage.remove(id);
                app.do_asks(asks);
                app.pieces.retain(|at, _| match at {
                    Where::Spot(Spot::Part(of, _)) | Where::Edge(of, _) => *of != id,
                    _ => true,
                });
                let pieces = &app.pieces;
                let gone = |(at, _): (Where, _)| !pieces.contains_key(&at);
                if app.pointer.as_ref().is_some_and(|p| p.at.is_some_and(gone))
                    && let Some(p) = &mut app.pointer
                {
                    p.at = None;
                }
                app.parents.retain(|p| p.0 != id);
                a11y::gone(w.state.id);
                app.windows.remove(&id);
                if let Some(p) = &mut app.pointer
                    && p.over == Some(id)
                {
                    p.over = None;
                }
                if app.focused == Some(id) {
                    app.unfocus();
                }
                app.fingers.retain(|_, f| f.0 != id);
                if app.drag.as_ref().is_some_and(|d| d.over == id) {
                    app.forget_drag();
                }
                app.sync_text();
                w.tell(WindowEvent::Destroyed);
            }
        }
        drop(app);
        drop(w);
        self.flush()
    }
}

// What the compositor says.

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        app: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => app.appeared(registry, name, &interface, version),
            wl_registry::Event::GlobalRemove { name } => {
                app.outputs.retain(|o| {
                    let gone = o.data::<Output>().is_some_and(|d| d.name == name);
                    if gone {
                        for w in app.windows.values() {
                            w.outputs.borrow_mut().retain(|on| on != o);
                        }
                        if o.version() >= 3 {
                            o.release();
                        }
                    }
                    !gone
                });
                if app.seat.as_ref().is_some_and(|s| s.0 == name) {
                    app.lose_pointer();
                    app.lose_keyboard();
                    app.lose_touch();
                    app.text_over = None;
                    app.sync_text();
                    if let Some(t) = app.text_input.take() {
                        t.destroy();
                    }
                    app.forget_drag();
                    app.data_device = None;
                    app.seat = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, Output> for App {
    fn event(
        app: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        data: &Output,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                refresh,
                width,
                height,
            } if flags.contains(wl_output::Mode::Current) => {
                data.millihertz.store(refresh, Ordering::Relaxed);
                data.at.lock().unwrap_or_else(|e| e.into_inner()).pixels = (width, height);
            }
            wl_output::Event::Geometry { x, y, .. } => {
                data.at.lock().unwrap_or_else(|e| e.into_inner()).place = (x, y);
            }
            wl_output::Event::Name { name } => {
                data.at.lock().unwrap_or_else(|e| e.into_inner()).name = name;
            }
            wl_output::Event::Scale { factor } => data.scale.store(factor, Ordering::Relaxed),
            wl_output::Event::Done => {
                dispatch::send(Event::Desktop(DesktopEvent::DisplaysChanged));
                for w in app.windows.values() {
                    if w.outputs.borrow().contains(output) {
                        w.outputs_changed();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_surface::WlSurface, u64> for App {
    fn event(
        app: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(w) = app.win(Some(*id)) else { return };
        match event {
            wl_surface::Event::Enter { output } => {
                w.outputs.borrow_mut().push(output);
                w.outputs_changed();
            }
            wl_surface::Event::Leave { output } => {
                w.outputs.borrow_mut().retain(|o| *o != output);
                w.outputs_changed();
            }
            wl_surface::Event::PreferredBufferScale { factor } if w.viewport.is_none() => {
                w.told_scale.set(true);
                w.rescale(f64::from(factor.max(1)));
                app.dress(*id);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_surface::WlSurface, Where> for App {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        _: &Where,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Its window's scale is its own.
    }
}

impl Dispatch<WpFractionalScaleV1, u64> for App {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(w) = app.win(Some(*id))
        {
            w.rescale(f64::from(scale.max(1)) / 120.0);
            app.dress(*id);
        }
    }
}

impl Dispatch<XdgWmBase, ()> for App {
    fn event(
        _: &mut Self,
        shell: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
        }
    }
}

impl Dispatch<XdgToplevel, u64> for App {
    fn event(
        app: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(w) = app.win(Some(*id)) else { return };
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                let has = |s: xdg_toplevel::State| {
                    let (states, _) = states.as_chunks();
                    states.contains(&(s as u32).to_ne_bytes())
                };
                let shown = Shown {
                    active: has(xdg_toplevel::State::Activated),
                    maximized: has(xdg_toplevel::State::Maximized),
                    fullscreen: has(xdg_toplevel::State::Fullscreen),
                    suspended: has(xdg_toplevel::State::Suspended),
                };
                // 0 × 0 is "you choose".
                let size = (width > 0 && height > 0).then_some((width, height));
                w.pending.set((size, shown));
            }
            xdg_toplevel::Event::Close => w.tell(WindowEvent::CloseRequested),
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, u64> for App {
    fn event(
        app: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            if let Some(w) = app.win(Some(*id)) {
                let (size, shown) = w.pending.get();
                app.frame_shown(&w, shown);
                w.configure(size, shown);
                app.dress(*id);
                app.stand(&w);
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(
        app: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        else {
            return;
        };
        if !has.contains(wl_seat::Capability::Pointer) {
            app.lose_pointer();
        } else if app.pointer.is_none() {
            let g = &app.globals;
            let object = seat.get_pointer(qh, ());
            app.pointer = Some(Pointer {
                shape: g.shapes.as_ref().map(|s| s.get_pointer(&object, qh, ())),
                relative: g
                    .relative
                    .as_ref()
                    .map(|r| r.get_relative_pointer(&object, qh, ())),
                pinch: g
                    .gestures
                    .as_ref()
                    .map(|p| p.get_pinch_gesture(&object, qh, ())),
                object,
                entered: 0,
                over: None,
                at: None,
                scroll: Scroll::default(),
                sliding: false,
                held: Vec::new(),
                pinched: None,
                pinch_scale: 1.0,
            });
        }
        if !has.contains(wl_seat::Capability::Keyboard) {
            app.lose_keyboard();
        } else if app.keyboard.is_none() {
            app.keyboard = Some(seat.get_keyboard(qh, ()));
        }
        if !has.contains(wl_seat::Capability::Touch) {
            app.lose_touch();
        } else if app.touch.is_none() {
            app.touch = Some(seat.get_touch(qh, ()));
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => app.keys.set_keymap(fd, size as usize),
            wl_keyboard::Event::Enter { surface, .. } => {
                app.unfocus();
                if let Some(Where::Spot(spot)) = surface.data::<Where>() {
                    app.keys_on = Some(*spot);
                } else if let Some(w) = app.win_of(&surface) {
                    app.focused = Some(w.state.id.0);
                    app.last_focused = app.focused;
                    w.state.focus(true);
                    app.read_out(&w);
                }
            }
            wl_keyboard::Event::Leave { .. } => app.unfocus(),
            wl_keyboard::Event::Key {
                serial, key, state, ..
            } => {
                let pressed = state == WEnum::Value(wl_keyboard::KeyState::Pressed);
                if pressed {
                    app.pressed = serial;
                }
                app.key(key, pressed);
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                let now = app
                    .keys
                    .set_modifiers(mods_depressed, mods_latched, mods_locked, group);
                app.set_modifiers(now);
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                app.repeat = (rate > 0).then(|| {
                    (
                        Duration::from_millis(delay.max(0) as u64),
                        Duration::from_secs(1) / rate as u32,
                    )
                });
                if rate <= 0 {
                    app.repeating = None;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        object: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::{Axis, AxisSource, ButtonState, Event as E};
        // Before version 5 each scroll is a frame of its own.
        let framed = object.version() >= 5;
        match event {
            E::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                let place = (surface_x, surface_y);
                let at = surface.data::<Where>().map(|at| (*at, place));
                let w = app.win_of(&surface);
                if let Some(p) = &mut app.pointer {
                    p.entered = serial;
                    p.over = w.as_ref().map(|w| w.state.id.0);
                    p.at = at;
                }
                if at.is_some() {
                    return app.at_moved(surface_x, surface_y);
                }
                if let Some(w) = w {
                    app.show_cursor();
                    w.tell(WindowEvent::CursorEntered);
                    app.moved(&w, surface_x, surface_y);
                }
            }
            E::Leave { .. } => {
                let w = app.over();
                let mut at = None;
                if let Some(p) = &mut app.pointer {
                    p.over = None;
                    p.sliding = false;
                    at = p.at.take();
                }
                if let Some((Where::Spot(spot), _)) = at {
                    let asks = app.stage.left(spot);
                    app.do_asks(asks);
                }
                if let Some(w) = w {
                    w.tell(WindowEvent::CursorLeft);
                }
            }
            E::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if app.pointer.as_ref().is_some_and(|p| p.at.is_some()) {
                    app.at_moved(surface_x, surface_y);
                } else if let Some(w) = app.over() {
                    app.moved(&w, surface_x, surface_y);
                }
            }
            E::Button {
                serial,
                button,
                state,
                ..
            } => {
                let pressed = state == WEnum::Value(ButtonState::Pressed);
                if pressed {
                    app.pressed = serial;
                }
                // The kernel's numbers.
                let button = match button {
                    0x110 => MouseButton::Left,
                    0x111 => MouseButton::Right,
                    0x112 => MouseButton::Middle,
                    0x113 | 0x116 => MouseButton::Back,
                    0x114 | 0x115 => MouseButton::Forward,
                    n => MouseButton::Other(n as u16),
                };
                let state = ElementState::of(pressed);
                if app.pointer.as_ref().is_some_and(|p| p.at.is_some()) {
                    app.at_button(button, state);
                    return app.sync_text();
                }
                let Some(w) = app.over() else { return };
                let id = w.state.id.0;
                if app.stage.blocked(id).is_some() {
                    return;
                }
                if pressed {
                    let (taken, asks) = app.stage.pressed_contents(id);
                    app.do_asks(asks);
                    app.sync_text();
                    if taken {
                        return;
                    }
                }
                // No release without its press: that was for a frame or a menu.
                if let Some(p) = &mut app.pointer {
                    let known = p.held.len();
                    p.held.retain(|b| *b != button);
                    if pressed {
                        p.held.push(button);
                    } else if p.held.len() == known {
                        return;
                    }
                }
                w.tell(WindowEvent::MouseInput { state, button });
            }
            E::Axis { axis, value, .. } => {
                if let Some(p) = &mut app.pointer {
                    match axis {
                        WEnum::Value(Axis::HorizontalScroll) => p.scroll.pixels.0 += value,
                        _ => p.scroll.pixels.1 += value,
                    }
                }
                if !framed {
                    app.scrolled();
                }
            }
            E::AxisValue120 { axis, value120 } => {
                if let Some(p) = &mut app.pointer {
                    match axis {
                        WEnum::Value(Axis::HorizontalScroll) => p.scroll.notches.0 += value120,
                        _ => p.scroll.notches.1 += value120,
                    }
                }
            }
            E::AxisDiscrete { axis, discrete } => {
                if let Some(p) = &mut app.pointer {
                    match axis {
                        WEnum::Value(Axis::HorizontalScroll) => {
                            p.scroll.notches.0 += discrete * 120;
                        }
                        _ => p.scroll.notches.1 += discrete * 120,
                    }
                }
            }
            E::AxisSource { axis_source } => {
                if let Some(p) = &mut app.pointer {
                    p.scroll.fingers = axis_source == WEnum::Value(AxisSource::Finger);
                }
            }
            E::AxisStop { .. } => {
                if let Some(p) = &mut app.pointer {
                    p.scroll.stopped = true;
                }
            }
            E::Frame => app.scrolled(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion {
            dx_unaccel,
            dy_unaccel,
            ..
        } = event
        {
            dispatch::send(Event::DeviceEvent {
                event: DeviceEvent::MouseMotion {
                    delta: (dx_unaccel, dy_unaccel),
                },
            });
        }
    }
}

impl Dispatch<ZwpPointerGesturePinchV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event as E;
        let Some(p) = &mut app.pointer else { return };
        let (delta, turn, phase) = match event {
            E::Begin { surface, .. } => {
                p.pinched = surface.data::<u64>().copied();
                p.pinch_scale = 1.0;
                (0.0, 0.0, TouchPhase::Started)
            }
            E::Update {
                scale, rotation, ..
            } => {
                let delta = scale - std::mem::replace(&mut p.pinch_scale, scale);
                // Clockwise here, the other way in the event.
                (delta, 0.0 - rotation as f32, TouchPhase::Moved)
            }
            E::End { cancelled: 0, .. } => (0.0, 0.0, TouchPhase::Ended),
            _ => (0.0, 0.0, TouchPhase::Cancelled),
        };
        let id = p.pinched;
        if let Some(w) = app.win(id) {
            w.tell(WindowEvent::PinchGesture { delta, phase });
            w.tell(WindowEvent::RotationGesture { delta: turn, phase });
        }
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_touch::WlTouch,
        event: wl_touch::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down {
                serial,
                surface,
                id,
                x,
                y,
                ..
            } => {
                app.pressed = serial;
                if let Some(w) = app.win_of(&surface) {
                    let (over, at) = (w.state.id.0, w.physical(x, y));
                    app.fingers.insert(id, (over, at));
                    app.touched(id, over, TouchPhase::Started, at);
                }
            }
            wl_touch::Event::Motion { id, x, y, .. } => {
                let Some(&(over, _)) = app.fingers.get(&id) else {
                    return;
                };
                let Some(w) = app.win(Some(over)) else { return };
                let at = w.physical(x, y);
                app.fingers.insert(id, (over, at));
                app.touched(id, over, TouchPhase::Moved, at);
            }
            wl_touch::Event::Up { id, .. } => {
                if let Some((over, at)) = app.fingers.remove(&id) {
                    app.touched(id, over, TouchPhase::Ended, at);
                }
            }
            wl_touch::Event::Cancel => app.cancel_touches(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputV3, ()> for App {
    fn event(
        app: &mut Self,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event as E;
        match event {
            E::Enter { surface } => {
                app.text_over = app.win_of(&surface).map(|w| w.state.id.0);
                app.sync_text();
            }
            E::Leave { .. } => {
                app.text_over = None;
                app.sync_text();
            }
            E::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                app.typed.preedit = text
                    .filter(|t| !t.is_empty())
                    .map(|t| (t, cursor_begin, cursor_end));
            }
            E::CommitString { text } => app.typed.commit = text,
            E::Done { .. } => app.typed(),
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for App {
    fn event(
        app: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_device::Event as E;
        match event {
            E::Enter {
                serial,
                surface,
                id: Some(offer),
                x,
                y,
            } => {
                app.forget_drag();
                let files = app
                    .offers
                    .get(&offer.id())
                    .is_some_and(|k| k.iter().any(|k| k == FILES));
                let Some(w) = app.win_of(&surface).filter(|_| files) else {
                    offer.accept(serial, None);
                    offer.destroy();
                    return;
                };
                offer.accept(serial, Some(FILES.into()));
                if offer.version() >= 3 {
                    let copy = wl_data_device_manager::DndAction::Copy;
                    offer.set_actions(copy, copy);
                }
                app.moved(&w, x, y);
                app.drag = Some(Drag {
                    offer,
                    over: w.state.id.0,
                });
            }
            E::Motion { x, y, .. } => {
                if let Some(w) = app.win(app.drag.as_ref().map(|d| d.over)) {
                    app.moved(&w, x, y);
                }
            }
            E::Leave => app.forget_drag(),
            E::Drop => {
                if let Some(d) = app.drag.take() {
                    app.offers.remove(&d.offer.id());
                    app.read_drop(d);
                }
            }
            E::Selection { id } => {
                if let Some((old, _)) = app.clipboard.take() {
                    old.destroy();
                }
                app.clipboard = id.map(|o| {
                    let kinds = app.offers.remove(&o.id()).unwrap_or_default();
                    (o, kinds)
                });
            }
            _ => {}
        }
    }

    event_created_child!(App, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for App {
    fn event(
        app: &mut Self,
        offer: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            app.offers.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

// These say nothing, or nothing of use.
delegate_noop!(App: ignore wl_surface::WlSurface);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: ignore wl_buffer::WlBuffer);
delegate_noop!(App: wl_compositor::WlCompositor);
delegate_noop!(App: wl_region::WlRegion);
delegate_noop!(App: ignore wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(App: ZxdgDecorationManagerV1);
delegate_noop!(App: ignore ZxdgToplevelDecorationV1);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpCursorShapeManagerV1);
delegate_noop!(App: WpCursorShapeDeviceV1);
delegate_noop!(App: ZwpPointerConstraintsV1);
delegate_noop!(App: ignore ZwpLockedPointerV1);
delegate_noop!(App: ignore ZwpConfinedPointerV1);
delegate_noop!(App: ZwpRelativePointerManagerV1);
delegate_noop!(App: ZwpPointerGesturesV1);
delegate_noop!(App: ZwpTextInputManagerV3);

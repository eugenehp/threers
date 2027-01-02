//! Linux and FreeBSD: Wayland or X11, whichever suits (see [`choose`]).
//! Neither library is linked; each is opened when it is wanted.

use std::cell::RefCell;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use raw_window_handle::{HandleError, RawDisplayHandle, RawWindowHandle};

use crate::desktop::{Alert, AppCommand, Area, DesktopEvent, Display, Icon, Role, Shortcut, Value};
use crate::dispatch::{self, Sleep};
use crate::dpi::{LogicalSize, PhysicalSize, Size};
use crate::event::{Event, WindowEvent};
use crate::{Command, CursorIcon, Error, Theme, WindowAttributes, WindowId};
use desktop::payload::Payload;
use stage::{Ask, Stage};

mod desktop;
mod keysym;
mod libdecor;
#[path = "../drawn/stage.rs"]
mod stage;
mod wayland;
mod x11;
mod xkb;

/// One of the two.
trait Backend {
    fn create_window(&self, attributes: WindowAttributes) -> Result<crate::Window, Error>;
    fn obey(&self, id: u64, command: Command) -> Result<(), Error>;
    /// Sleeps until something comes, `wake` can be read or the time is up,
    /// and sends what has come.
    fn turn(&self, wake: RawFd, timeout: Option<Duration>) -> Result<(), Error>;
    /// When it wants to be turned even if nothing comes.
    fn deadline(&self) -> Option<Instant> {
        None
    }
    /// Has the bars, menus and alerts change, and does what they ask for.
    fn stage(&self, change: &mut dyn FnMut(&mut Stage) -> Vec<Ask>);
    /// How another program names a window, to put a dialog over it.
    fn parent(&self, over: Option<u64>, then: Parent);
    /// The window that has the keys, or had them last.
    fn focused(&self) -> Option<u64>;
    /// What [`crate::desktop`] says of windows.
    fn command(&self, c: AppCommand);
    fn urgent(&self, _: bool) {}
    fn set_icon(&self, icon: Option<Icon>);
    fn displays(&self) -> Vec<Display>;
    fn copy(&self, what: Arc<Payload>);
    /// Whether it is done here, and not by the portal.
    fn global_shortcut(&self, _: &str, _: Option<&Shortcut>) -> bool {
        false
    }
}

/// Told a window's name, now or later.
type Parent = Box<dyn FnOnce(String) + Send>;

thread_local! {
    static BACKEND: RefCell<Option<Rc<dyn Backend>>> = const { RefCell::new(None) };
}

fn backend() -> Result<Rc<dyn Backend>, Error> {
    BACKEND
        .with(|b| b.borrow().clone())
        .ok_or_else(|| Error::new("windows are made on the event loop's thread"))
}

/// How any thread reaches the loop's.
struct Remote {
    read: OwnedFd,
    write: OwnedFd,
    thread: std::thread::ThreadId,
    asked: Mutex<Vec<(u64, Command)>>,
}

impl Remote {
    fn wake(&self) {
        // SAFETY: one byte into a pipe of ours. A full one is awake already.
        unsafe { libc::write(self.write.as_raw_fd(), [1u8].as_ptr().cast(), 1) };
    }
}

/// The loop's, made once: the display is kept open too.
static REMOTE: OnceLock<Arc<Remote>> = OnceLock::new();

fn remote() -> Result<Arc<Remote>, Error> {
    if let Some(r) = REMOTE.get() {
        return Ok(r.clone());
    }
    let mut fds = [0; 2];
    // SAFETY: two descriptors, owned from here on.
    let (read, write) = unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) != 0 {
            return Err(Error::new(format!(
                "no pipe: {}",
                std::io::Error::last_os_error()
            )));
        }
        (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
    };
    let r = Arc::new(Remote {
        read,
        write,
        thread: std::thread::current().id(),
        asked: Mutex::default(),
    });
    Ok(REMOTE.get_or_init(|| r).clone())
}

pub(crate) struct Window {
    id: WindowId,
    remote: Arc<Remote>,
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

// SAFETY: the handles are pointers and numbers for libraries that take them
// on any thread; the rest goes through `Remote`.
unsafe impl Send for Window {}
// SAFETY: as above.
unsafe impl Sync for Window {}

impl Window {
    fn new(
        id: WindowId,
        window: RawWindowHandle,
        display: RawDisplayHandle,
    ) -> Result<Self, Error> {
        Ok(Self {
            id,
            remote: remote()?,
            window,
            display,
        })
    }

    pub(crate) fn wake(&self) {
        self.remote.wake();
    }

    pub(crate) fn command(&self, command: Command) -> Result<(), Error> {
        if std::thread::current().id() == self.remote.thread {
            return match backend() {
                Ok(b) => dispatch::hold(|| b.obey(self.id.0, command)),
                // The loop is over, and its windows with it.
                Err(_) => Ok(()),
            };
        }
        self.remote
            .asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((self.id.0, command));
        self.wake();
        Ok(())
    }

    pub(crate) fn window_handle(&self) -> Result<RawWindowHandle, HandleError> {
        Ok(self.window)
    }

    pub(crate) fn display_handle(&self) -> Result<RawDisplayHandle, HandleError> {
        Ok(self.display)
    }
}

// What `desktop` has of the windows. On the loop's thread, but for `wake`.

fn wake() {
    if let Some(r) = REMOTE.get() {
        r.wake();
    }
}

fn with(f: impl FnOnce(&dyn Backend)) {
    if let Ok(b) = backend() {
        dispatch::hold(|| f(&*b));
    }
}

fn change(mut f: impl FnMut(&mut Stage) -> Vec<Ask>) {
    with(|b| b.stage(&mut f));
}

fn menus_changed() {
    change(Stage::refresh);
}

fn settings_changed() {
    if let Some(theme) = desktop::theme() {
        for w in dispatch::windows() {
            w.themed(theme);
        }
    }
    menus_changed();
}

fn parent(over: Option<WindowId>, then: Parent) {
    with(|b| b.parent(over.map(|w| w.0).or_else(|| b.focused()), then));
}

fn alert(a: Alert, over: Option<WindowId>) {
    let mut a = Some(a);
    change(|s| {
        a.take()
            .map_or_else(Vec::new, |a| s.ask(a, over.map(|w| w.0), 1.0))
    });
}

fn global_shortcut(id: String, keys: Option<Shortcut>) {
    if !backend().is_ok_and(|b| b.global_shortcut(&id, keys.as_ref())) {
        desktop::shortcut(id, keys);
    }
}

fn window_command(c: AppCommand) {
    with(|b| b.command(c));
}

fn urgent(on: bool) {
    with(|b| b.urgent(on));
}

fn set_icon(icon: Option<Icon>) {
    with(|b| b.set_icon(icon));
}

fn copy(what: Arc<Payload>) {
    with(|b| b.copy(what));
}

/// Into the field that has the keys.
fn pasted(text: &str) {
    let w = backend().ok().and_then(|b| b.focused());
    change(|s| {
        let alert = w.and_then(|w| s.blocked(w));
        s.put(w, alert, text)
    });
}

fn press(w: WindowId, bar: usize, id: &str) {
    change(|s| s.press(w.0, bar, id));
}

/// A colour was picked for a control, or for whoever asked.
fn colored(id: &str, value: Value) {
    change(|s| s.told(id, &value));
    dispatch::send(Event::Desktop(DesktopEvent::Control {
        id: id.into(),
        value,
    }));
}

fn come_forward() {
    with(|b| {
        if let Some(w) = b.focused()
            && let Err(e) = b.obey(w, Command::Focus)
        {
            log::debug!("{e}");
        }
    });
}

/// Started again while it runs.
fn reopen() {
    come_forward();
    let has_visible_windows = !dispatch::windows().is_empty();
    dispatch::send(Event::Reopen {
        has_visible_windows,
    });
}

/// A status item's window, under its picture.
fn bubble(w: WindowId, at: Area) {
    window_command(AppCommand::Popover(
        w,
        WindowId(0),
        at,
        crate::desktop::Edge::Below,
    ));
}

/// What the menus' own lines do, to the window that has the keys.
fn role(r: Role) {
    if r == Role::Quit {
        return desktop::quit();
    }
    let id = backend().ok().and_then(|b| b.focused());
    if r == Role::About {
        let name = desktop::app::name();
        return alert(Alert::new("", name).buttons(["OK"]), id.map(WindowId));
    }
    let Some(id) = id else { return };
    let now = dispatch::windows().into_iter().find(|w| w.id.0 == id);
    let Some(now) = now.map(|w| *w.now()) else {
        return;
    };
    let command = match r {
        Role::CloseWindow => {
            return dispatch::window(WindowId(id), WindowEvent::CloseRequested);
        }
        Role::ToggleSidebar => return change(|s| s.toggle(id, desktop::Act::Sidebar)),
        Role::Minimize => Command::Minimized(true),
        Role::Zoom => Command::Maximized(!now.maximized),
        Role::FullScreen => Command::Fullscreen(!now.fullscreen),
        _ => return,
    };
    with(|b| {
        if let Err(e) = b.obey(id, command) {
            log::debug!("{e}");
        }
    });
}

pub(crate) use desktop::{
    app_command, keep_awake, may_sleep, opens_at_login, power, recents, set_app, set_open_at_login,
    settings,
};

pub(crate) fn set_app_file_icon(icon: Option<&Icon>) -> Result<(), Error> {
    desktop::app::set_app_file_icon(icon)
}

pub(crate) fn displays() -> Vec<Display> {
    backend().map_or_else(|_| Vec::new(), |b| b.displays())
}

/// No desktop has windows as tabs of one.
pub(crate) fn tabs(_: WindowId) -> Vec<WindowId> {
    Vec::new()
}

/// Light or dark, as a window begins.
fn theme_of(looks: &crate::desktop::Looks) -> Option<Theme> {
    looks.theme.or_else(desktop::theme)
}

pub(crate) fn create_window(attributes: WindowAttributes) -> Result<crate::Window, Error> {
    let mut a = attributes;
    if let Some(id) = &a.app_id {
        desktop::app::set_id(id);
    }
    let sides = stage::sides(&a.looks);
    if sides > 0.0 {
        a.inner_size = Some(match a.size() {
            Size::Logical(s) => LogicalSize::new((s.width - sides).max(1.0), s.height).into(),
            // Which display it opens on is not known yet, nor its scale.
            Size::Physical(s) => {
                PhysicalSize::new(s.width.saturating_sub(sides as u32).max(1), s.height).into()
            }
        });
    }
    // What is remembered is without them.
    let name = desktop::remember::apply(&mut a);
    let w = backend()?.create_window(a)?;
    if let Some(name) = name {
        desktop::remember::watch(name, &w.state);
    }
    Ok(w)
}

fn set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Wayland if the compositor or `libdecor` draws title bars, else X11 if
/// there is a server, else Wayland without them. `THREERS_WINDOW` overrules.
fn choose() -> Result<Rc<dyn Backend>, Error> {
    let x11 = || x11::open().map(|b| b as Rc<dyn Backend>);
    let wayland = || wayland::open().map(|b| b as Rc<dyn Backend>);
    match std::env::var("THREERS_WINDOW").as_deref() {
        Ok("x11") => return x11(),
        Ok("wayland") => return wayland(),
        _ => {}
    }
    let mut why = Vec::new();
    if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
        match wayland::open() {
            Ok(w) if w.has_title_bars() || !set("DISPLAY") => return Ok(w),
            Ok(w) => {
                log::debug!("nothing draws title bars on this Wayland: trying X11");
                return x11().or(Ok(w));
            }
            Err(e) => why.push(format!("Wayland: {e}")),
        }
    }
    if set("DISPLAY") {
        match x11() {
            Ok(b) => return Ok(b),
            Err(e) => why.push(format!("X11: {e}")),
        }
    }
    if why.is_empty() {
        why.push("neither WAYLAND_DISPLAY nor DISPLAY is set".into());
    }
    Err(Error::new(format!("no display: {}", why.join("; "))))
}

pub(crate) fn run() -> Result<(), Error> {
    let remote = remote()?;
    if remote.thread != std::thread::current().id() {
        return Err(Error::new(
            "the event loop runs on the thread that first ran one",
        ));
    }
    if !desktop::begin() {
        // The one that runs has been told what this was started for.
        return Ok(());
    }
    let b = choose()?;
    BACKEND.with(|slot| *slot.borrow_mut() = Some(b.clone()));
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            BACKEND.with(|slot| slot.borrow_mut().take());
        }
    }
    let _clear = Clear;

    dispatch::started();
    dispatch::send(Event::Resumed);
    loop {
        desktop::work();
        desktop::remember::look();
        let sleep = dispatch::before_wait();
        if dispatch::exiting() {
            break;
        }
        let until = match sleep {
            Sleep::No => Some(Instant::now()),
            Sleep::Forever => None,
            Sleep::Until(at) => Some(at),
        };
        let until = match (until, b.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let timeout = until.map(|at| at.saturating_duration_since(Instant::now()));
        dispatch::hold(|| b.turn(remote.read.as_raw_fd(), timeout))?;
        // Empty the pipe first: what is asked after this wakes the next turn.
        let mut some = [0u8; 64];
        // SAFETY: a buffer of the size said; the pipe does not block.
        while unsafe { libc::read(remote.read.as_raw_fd(), some.as_mut_ptr().cast(), 64) } > 0 {}
        let asked = std::mem::take(&mut *remote.asked.lock().unwrap_or_else(|e| e.into_inner()));
        for (id, command) in asked {
            if let Err(e) = dispatch::hold(|| b.obey(id, command)) {
                log::debug!("window: {e}");
            }
        }
    }
    desktop::remember::done();
    dispatch::exited();
    // The handler goes when this returns, and its windows ask to be closed:
    // the backend has to be there.
    dispatch::uninstall_handler();
    Ok(())
}

/// Sleeps until one of `fds` can be read, or `timeout`.
fn poll(fds: [RawFd; 2], timeout: Option<Duration>) -> Result<(), Error> {
    let mut p = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // `ppoll`, for its nanoseconds: rounded to milliseconds a frame's wait is
    // late or turns idly.
    let time = timeout.map(|t| libc::timespec {
        tv_sec: t.as_secs().min(1 << 30) as libc::time_t,
        tv_nsec: t.subsec_nanos() as _,
    });
    let time = time.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: the array and the time outlive the call.
    let n = unsafe { libc::ppoll(p.as_mut_ptr(), 2, time, std::ptr::null()) };
    if n < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(Error::new(format!("poll: {e}")));
        }
    }
    Ok(())
}

/// What cursor themes call it: the CSS name, then the X ones older themes
/// have.
fn cursor_names(icon: CursorIcon) -> &'static [&'static str] {
    use CursorIcon as C;
    match icon {
        C::Default => &["default", "left_ptr"],
        C::ContextMenu => &["context-menu", "left_ptr"],
        C::Help => &["help", "question_arrow"],
        C::Pointer => &["pointer", "hand2", "hand1"],
        C::Progress => &["progress", "left_ptr_watch"],
        C::Wait => &["wait", "watch"],
        C::Cell => &["cell", "plus"],
        C::Crosshair => &["crosshair", "cross"],
        C::Text => &["text", "xterm"],
        C::VerticalText => &["vertical-text", "xterm"],
        C::Alias => &["alias", "dnd-link"],
        C::Copy => &["copy", "dnd-copy"],
        C::Move => &["move", "dnd-move", "fleur"],
        C::NoDrop => &["no-drop", "dnd-no-drop", "circle"],
        C::NotAllowed => &["not-allowed", "crossed_circle", "circle"],
        C::Grab => &["grab", "openhand", "hand1"],
        C::Grabbing => &["grabbing", "closedhand", "fleur"],
        C::EResize => &["e-resize", "right_side"],
        C::NResize => &["n-resize", "top_side"],
        C::NeResize => &["ne-resize", "top_right_corner"],
        C::NwResize => &["nw-resize", "top_left_corner"],
        C::SResize => &["s-resize", "bottom_side"],
        C::SeResize => &["se-resize", "bottom_right_corner"],
        C::SwResize => &["sw-resize", "bottom_left_corner"],
        C::WResize => &["w-resize", "left_side"],
        C::EwResize => &["ew-resize", "sb_h_double_arrow"],
        C::NsResize => &["ns-resize", "sb_v_double_arrow"],
        C::NeswResize => &["nesw-resize", "fd_double_arrow"],
        C::NwseResize => &["nwse-resize", "bd_double_arrow"],
        C::ColResize => &["col-resize", "sb_h_double_arrow"],
        C::RowResize => &["row-resize", "sb_v_double_arrow"],
        C::AllScroll => &["all-scroll", "fleur"],
        C::ZoomIn => &["zoom-in", "left_ptr"],
        C::ZoomOut => &["zoom-out", "left_ptr"],
    }
}

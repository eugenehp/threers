//! Windows, through Win32.
//!
//! Messages come to `procedure`, sometimes from inside a call made here;
//! [`dispatch`] keeps the handler from being entered twice. While a window is
//! dragged or resized Windows runs a loop of its own, and a timer goes on
//! drawing.
//!
//! A window with bars or panes of its own is two: the outer one is Windows',
//! and draws them around the other, which has the contents (`windows/chrome.rs`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::num::NonZeroIsize;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use raw_window_handle::{
    HandleError, RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmEnableBlurBehindWindow, DwmSetWindowAttribute, DWM_BB_BLURREGION, DWM_BB_ENABLE,
    DWM_BLURBEHIND,
};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRectRgn, DeleteObject, EnumDisplaySettingsW, GetMonitorInfoW,
    MonitorFromWindow, ValidateRect, DEVMODEW, ENUM_CURRENT_SETTINGS, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE,
    TIMER_ALL_ACCESS,
};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::Ime::{
    ImmAssociateContextEx, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT,
    COMPOSITIONFORM, GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR, HIMC, IACE_CHILDREN,
    IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Input::Touch::{
    CloseTouchInputHandle, GetTouchInputInfo, RegisterTouchWindow, TOUCHEVENTF_DOWN,
    TOUCHEVENTF_UP, TOUCHINPUT,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIM_TYPEMOUSE,
};
use windows_sys::Win32::UI::Shell::{DragFinish, DragQueryFileW, DragQueryPoint};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::scancode;
use crate::dispatch::{self, Sleep};
use crate::dpi::{LogicalSize, PhysicalPosition, PhysicalSize, Size};
use crate::event::{
    DeviceEvent, ElementState, Event, Ime, KeyEvent, MouseButton, MouseScrollDelta, Touch,
    TouchPhase, WindowEvent,
};
use crate::keyboard::{named_text, Key, KeyLocation, ModifiersState, NamedKey, PhysicalKey};
use crate::state::State;
use crate::{Command, CursorGrabMode, CursorIcon, Error, Theme, WindowAttributes, WindowId};

#[path = "windows/chrome.rs"]
mod chrome;
#[path = "windows/desktop/mod.rs"]
mod desktop;
#[path = "drawn/stage.rs"]
mod stage;

use chrome::{colored, menus_changed, press, role, staged};
pub(crate) use chrome::{displays, tabs};
pub(crate) use desktop::app;
pub(crate) use desktop::{
    app_command, keep_awake, may_sleep, opens_at_login, power, recents, set_app, set_app_file_icon,
    set_open_at_login, settings,
};

/// Posted to have the loop turn: to draw, or to do what another thread asks.
const WAKE: u32 = WM_APP + 1;
/// The timer that draws while Windows runs its own loop.
const TIMER: usize = 1;

struct Win {
    state: Arc<State>,
    /// The contents'.
    hwnd: HWND,
    /// Windows' own: the same where nothing is drawn around the contents.
    outer: HWND,
    title: RefCell<String>,
    looks: RefCell<crate::desktop::Looks>,
    insets: Cell<stage::Insets>,
    /// The title bar is drawn here too.
    own_bar: bool,
    /// Cut to an outline now.
    cut: Cell<bool>,
    cursor: Cell<CursorIcon>,
    cursor_visible: Cell<bool>,
    grab: Cell<CursorGrabMode>,
    inside: Cell<bool>,
    /// Where the pointer was last said to be: Windows says it again when
    /// anything under it changes.
    pointer: Cell<Option<(i32, i32)>>,
    /// Buttons down: the mouse is ours until they are all up.
    buttons: Cell<u32>,
    min: Cell<Option<Size>>,
    /// Before full screen: the style and the place to go back to.
    before: Cell<Option<(u32, WINDOWPLACEMENT)>>,
    /// Moved by [`Command::Drag`], whose release Windows keeps.
    dragging: Cell<bool>,
    ime: Cell<bool>,
    composing: Cell<bool>,
    ime_area: Cell<RECT>,
    modifiers: Cell<ModifiersState>,
    /// What each key down was told as, for its release.
    held: RefCell<HashMap<u32, Key>>,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<u64, Rc<Win>>> = RefCell::default();
}

/// What other threads have asked.
static ASKED: Mutex<Vec<(u64, Command)>> = Mutex::new(Vec::new());

fn wins() -> Vec<Rc<Win>> {
    WINDOWS.with(|w| w.borrow().values().cloned().collect())
}

/// Has the loop turn, for what is no window's.
fn wake() {
    desktop::wake();
}

fn win(id: u64) -> Option<Rc<Win>> {
    WINDOWS.with(|w| w.borrow().get(&id).cloned())
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn last_error(what: &str) -> Error {
    Error::new(format!("{what}: {}", std::io::Error::last_os_error()))
}

pub(crate) struct Window {
    id: WindowId,
    hwnd: isize,
    thread: std::thread::ThreadId,
}

impl Window {
    pub(crate) fn wake(&self) {
        // SAFETY: posting to a window is any thread's to do; to one that is
        // gone, it fails.
        unsafe { PostMessageW(self.hwnd as HWND, WAKE, 0, 0) };
    }

    pub(crate) fn command(&self, command: Command) -> Result<(), Error> {
        if std::thread::current().id() == self.thread {
            return match win(self.id.0) {
                Some(w) => obey(&w, command),
                None => Ok(()),
            };
        }
        ASKED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((self.id.0, command));
        self.wake();
        Ok(())
    }

    pub(crate) fn window_handle(&self) -> Result<RawWindowHandle, HandleError> {
        let hwnd = NonZeroIsize::new(self.hwnd).ok_or(HandleError::Unavailable)?;
        let mut handle = Win32WindowHandle::new(hwnd);
        // SAFETY: this program's own module.
        handle.hinstance = NonZeroIsize::new(unsafe { GetModuleHandleW(null()) } as isize);
        Ok(RawWindowHandle::Win32(handle))
    }

    pub(crate) fn display_handle(&self) -> Result<RawDisplayHandle, HandleError> {
        Ok(RawDisplayHandle::Windows(WindowsDisplayHandle::new()))
    }
}

pub(crate) fn run() -> Result<(), Error> {
    if !desktop::begin() {
        // The one that runs has been told what this was started for.
        return Ok(());
    }
    // SAFETY: plain calls, with the arguments their documentation asks for;
    // messages are for this thread's own windows.
    unsafe {
        // Refused if the manifest has said, which then stands.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // How the mouse moves, not where the pointer gets to.
        let mouse = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: 0,
            hwndTarget: null_mut(),
        };
        RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32);
        // Times out within a millisecond; a plain timeout is up to 16 late.
        // Null before Windows 10 1803.
        let timer = CreateWaitableTimerExW(
            null(),
            null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        );

        dispatch::started();
        dispatch::send(Event::Resumed);
        'turns: loop {
            by_itself();
            let sleep = dispatch::before_wait();
            if dispatch::exiting() {
                break;
            }
            let sleep = match (sleep, chrome::deadline()) {
                (Sleep::Forever, Some(at)) => Sleep::Until(at),
                (Sleep::Until(a), Some(b)) => Sleep::Until(a.min(b)),
                (s, _) => s,
            };
            let (handles, wait) = match sleep {
                Sleep::No => (0, 0),
                Sleep::Forever => (0, INFINITE),
                Sleep::Until(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    // In 100 ns, negative for "from now".
                    let due = -((left.as_nanos() / 100).min(i64::MAX as u128) as i64);
                    if !timer.is_null() && SetWaitableTimer(timer, &due, 0, None, null(), 0) != 0 {
                        (1, INFINITE)
                    } else {
                        // Rounded up, or it would turn idly for the last one.
                        let ms = left.as_micros().div_ceil(1000);
                        (0, ms.min(u128::from(INFINITE - 1)) as u32)
                    }
                }
            };
            if wait != 0 {
                MsgWaitForMultipleObjectsEx(
                    handles,
                    if handles == 0 { null() } else { &timer },
                    wait,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
            dispatch::woke();
            let mut m: MSG = zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if m.message == WM_QUIT {
                    break 'turns;
                }
                TranslateMessage(&m);
                DispatchMessageW(&m);
                if dispatch::exiting() {
                    break;
                }
            }
        }
        desktop::remember::done();
        dispatch::exited();
        ClipCursor(null());
        // Its windows go with the handler, and the desktop after them.
        dispatch::uninstall_handler();
        desktop::end();
    }
    Ok(())
}

/// What goes on without the program: what it asked of the desktop, and what
/// moves.
fn by_itself() {
    desktop::work();
    desktop::remember::look();
    chrome::tick();
}

type Procedure = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

fn class() -> *const u16 {
    static NAME: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        register(
            "threers-window",
            procedure,
            CS_OWNDC | CS_HREDRAW | CS_VREDRAW,
        )
    })
    .as_ptr()
}

fn register(name: &str, procedure: Procedure, style: WNDCLASS_STYLES) -> Vec<u16> {
    {
        let name = wide(name);
        // SAFETY: a filled-in class whose name outlives the call.
        unsafe {
            let module = GetModuleHandleW(null());
            let c = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style,
                lpfnWndProc: Some(procedure),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: module,
                // The program's own icon, by the number resource compilers
                // give the first.
                hIcon: LoadIconW(module, std::ptr::without_provenance(1)),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: name.as_ptr(),
                hIconSm: null_mut(),
            };
            RegisterClassExW(&c);
        }
        name
    }
}

/// The whole window's size for contents of `size`.
fn outer(size: PhysicalSize<u32>, style: u32, dpi: u32) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: size.width as i32,
        bottom: size.height as i32,
    };
    // SAFETY: a rectangle of ours.
    unsafe { AdjustWindowRectExForDpi(&mut r, style, 0, 0, dpi) };
    (r.right - r.left, r.bottom - r.top)
}

pub(crate) fn create_window(mut a: WindowAttributes) -> Result<crate::Window, Error> {
    if !dispatch::running() {
        return Err(Error::new("windows are made on the event loop's thread"));
    }
    if let Some(id) = &a.app_id {
        desktop::app::set_id(id);
    }
    let sides = stage::sides(&a.looks);
    if sides > 0.0 {
        // As on a Mac, the panes take from the contents.
        let s = a.size().to_logical(1.0);
        if matches!(a.size(), Size::Logical(_)) {
            a.inner_size = Some(LogicalSize::new((s.width - sides).max(1.0), s.height).into());
        }
    }
    let name = desktop::remember::apply(&mut a);
    let w = make(a)?;
    if let Some(name) = name {
        desktop::remember::watch(name, &w.state);
    }
    Ok(w)
}

fn make(a: WindowAttributes) -> Result<crate::Window, Error> {
    let id = WindowId::next();
    let state = Arc::new(State::new(id));
    let framed = desktop::draw::can() && stage::wanted(&a.looks, a.decorations);
    let own_bar = framed && a.decorations && chrome::own_bar(&a.looks);
    let mut insets = (0, 0, 0, 0);
    if framed {
        insets = chrome::add(id.0, &a, own_bar);
    }
    let mut style = WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
    style |= if a.decorations {
        let b = a.looks.buttons;
        let small = if b.minimize { WS_MINIMIZEBOX } else { 0 };
        // With a menu of Windows', its buttons are drawn under ours.
        let menu = if own_bar { 0 } else { WS_SYSMENU };
        WS_CAPTION | menu | small
    } else {
        WS_POPUP
    };
    if a.resizable {
        style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
    }
    // SAFETY: Win32 calls on this thread's own new window, with the
    // arguments their documentation asks for.
    unsafe {
        let title = wide(&a.title);
        let clear = a.transparent;
        let more = chrome::extended(&a.looks);
        let module = GetModuleHandleW(null());
        let place = CW_USEDEFAULT;
        let outer_hwnd = CreateWindowExW(
            // Without the surface Windows keeps for a window, where nothing is
            // to be on it: below what is drawn, or around it.
            more | if clear
                && !framed
                && matches!(
                    a.looks.backdrop,
                    None | Some(crate::desktop::Backdrop::Clear)
                ) {
                WS_EX_NOREDIRECTIONBITMAP
            } else {
                0
            },
            if framed { chrome::class() } else { class() },
            title.as_ptr(),
            style,
            place,
            place,
            place,
            place,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if outer_hwnd.is_null() {
            chrome::remove(id.0);
            return Err(last_error("no window"));
        }
        let hwnd = if framed {
            CreateWindowExW(
                if clear { WS_EX_NOREDIRECTIONBITMAP } else { 0 },
                class(),
                title.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                outer_hwnd,
                null_mut(),
                module,
                null(),
            )
        } else {
            outer_hwnd
        };
        if hwnd.is_null() {
            let e = last_error("no window");
            DestroyWindow(outer_hwnd);
            chrome::remove(id.0);
            return Err(e);
        }
        // Which display it is on, and so its density, is known only now.
        let dpi = GetDpiForWindow(outer_hwnd).max(96);
        let scale = dpi as f64 / 96.0;
        if clear && !chrome::blurred(&a.looks) {
            see_through(outer_hwnd);
        }
        RegisterTouchWindow(hwnd, 0);
        // No input method until it is asked for.
        ImmAssociateContextEx(hwnd, null_mut(), IACE_CHILDREN);

        let theme = a.looks.theme.unwrap_or_else(system_theme);
        dark_frame(outer_hwnd, theme);
        {
            let mut now = state.now();
            now.scale = scale;
            now.theme = Some(theme);
            now.transparent = clear;
        }
        let win = Rc::new(Win {
            state: state.clone(),
            hwnd,
            outer: outer_hwnd,
            title: RefCell::new(a.title.clone()),
            looks: RefCell::new(a.looks.clone()),
            insets: Cell::new(insets),
            own_bar,
            cut: Cell::new(false),
            cursor: Cell::default(),
            cursor_visible: Cell::new(true),
            grab: Cell::new(CursorGrabMode::None),
            inside: Cell::new(false),
            pointer: Cell::default(),
            buttons: Cell::new(0),
            min: Cell::new(a.min_inner_size),
            before: Cell::new(None),
            dragging: Cell::new(false),
            ime: Cell::new(false),
            composing: Cell::new(false),
            ime_area: Cell::new(zeroed()),
            modifiers: Cell::default(),
            held: RefCell::default(),
        });
        WINDOWS.with(|w| w.borrow_mut().insert(id.0, win.clone()));
        for h in [outer_hwnd, hwnd] {
            SetWindowLongPtrW(h, GWLP_USERDATA, id.0 as _);
        }
        if own_bar || !a.decorations {
            // Asks anew what of it is the frame, now that it is known.
            restyle(outer_hwnd, style);
        }
        let (w, h) = whole(&win, a.size().to_physical(scale));
        let (x, y, keep) = match a.position {
            Some(p) => {
                let p = p.to_physical(scale);
                (p.x as i32, p.y as i32, 0)
            }
            None => (0, 0, SWP_NOMOVE),
        };
        let how = keep | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(outer_hwnd, null_mut(), x, y, w, h, how);
        if a.looks.display.is_some() {
            chrome::to_display(&win);
        }
        if framed {
            chrome::arrange(&win);
        }
        {
            let mut now = state.now();
            now.size = client_size(hwnd);
            now.position = position(outer_hwnd);
            now.refresh_rate = refresh_rate(outer_hwnd);
        }
        desktop::payload::take_drops(hwnd, id);
        chrome::apply_looks(&win, &a.looks, true);
        let out = crate::Window::new(
            state,
            Window {
                id,
                hwnd: hwnd as isize,
                thread: std::thread::current().id(),
            },
        );
        desktop::taskbar::new_window(outer_hwnd);
        if a.visible {
            let quiet = a.looks.kind == crate::desktop::Kind::NonActivating;
            let how = match (a.maximized, quiet) {
                (true, _) => SW_MAXIMIZE,
                (_, true) => SW_SHOWNOACTIVATE,
                _ => SW_SHOW,
            };
            ShowWindow(outer_hwnd, how);
        }
        if a.fullscreen {
            obey(&win, Command::Fullscreen(true))?;
        }
        chrome::read_out(&win);
        Ok(out)
    }
}

/// Has the alpha of what is drawn looked at: a blur of an empty region.
unsafe fn see_through(hwnd: HWND) {
    // SAFETY: a window of this thread, and a region freed here.
    unsafe {
        let region = CreateRectRgn(0, 0, -1, -1);
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: 1,
            hRgnBlur: region,
            fTransitionOnMaximized: 0,
        };
        DwmEnableBlurBehindWindow(hwnd, &blur);
        DeleteObject(region);
    }
}

/// Without decorations. Windows would still have a frame around one that can be
/// resized, so it is told that there is none.
fn bare(w: &Win) -> bool {
    // SAFETY: a window of this thread.
    unsafe { GetWindowLongPtrW(w.outer, GWL_STYLE) as u32 & WS_CAPTION == 0 }
}

/// The whole window's size for contents of `size`, with what is around them.
fn whole(w: &Win, size: PhysicalSize<u32>) -> (i32, i32) {
    let (k, (l, t, r, b)) = (w.state.now().scale, w.insets.get());
    let n = |v: i32| (f64::from(v) * k).round() as u32;
    let size = PhysicalSize::new(size.width + n(l) + n(r), size.height + n(t) + n(b));
    if bare(w) {
        return (size.width as i32, size.height as i32);
    }
    // SAFETY: a window of this thread.
    unsafe {
        let style = GetWindowLongPtrW(w.outer, GWL_STYLE) as u32;
        let (x, y) = outer(size, style, GetDpiForWindow(w.outer).max(96));
        if !w.own_bar || w.before.get().is_some() {
            return (x, y);
        }
        // Its title bar is drawn here, and is in the insets.
        let (_, without) = outer(
            PhysicalSize::new(0, 0),
            style,
            GetDpiForWindow(w.outer).max(96),
        );
        let side = outer(
            PhysicalSize::new(0, 0),
            style,
            GetDpiForWindow(w.outer).max(96),
        )
        .0 / 2;
        (x, y - without + side)
    }
}

fn client_size(hwnd: HWND) -> PhysicalSize<u32> {
    // SAFETY: a window of this thread, and a rectangle of ours.
    unsafe {
        let mut r: RECT = zeroed();
        GetClientRect(hwnd, &mut r);
        PhysicalSize::new(r.right.max(0) as u32, r.bottom.max(0) as u32)
    }
}

fn position(hwnd: HWND) -> Option<PhysicalPosition<i32>> {
    // SAFETY: as above.
    unsafe {
        let mut r: RECT = zeroed();
        (GetWindowRect(hwnd, &mut r) != 0).then(|| PhysicalPosition::new(r.left, r.top))
    }
}

fn monitor(hwnd: HWND) -> Option<MONITORINFOEXW> {
    // SAFETY: a structure of ours that says its own size.
    unsafe {
        let mut m: MONITORINFOEXW = zeroed();
        m.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let display = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        (GetMonitorInfoW(display, (&raw mut m).cast::<MONITORINFO>()) != 0).then_some(m)
    }
}

fn refresh_rate(hwnd: HWND) -> Option<f32> {
    let m = monitor(hwnd)?;
    // SAFETY: a structure of ours that says its own size.
    unsafe {
        let mut mode: DEVMODEW = zeroed();
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        let said = EnumDisplaySettingsW(m.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0;
        // 0 and 1 are "the hardware's default".
        (said && mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency as f32)
    }
}

fn system_theme() -> Theme {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: names that end in nul, and a value of the size said.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut light).cast(),
            &mut size,
        );
    }
    if light == 0 {
        Theme::Dark
    } else {
        Theme::Light
    }
}

/// The title bar in the system's theme.
fn dark_frame(hwnd: HWND, theme: Theme) {
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    let on = i32::from(theme == Theme::Dark);
    // SAFETY: a BOOL, of its size. An older Windows says no.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as _,
            (&raw const on).cast(),
            size_of::<i32>() as u32,
        );
    }
}

fn obey(w: &Win, command: Command) -> Result<(), Error> {
    let hwnd = w.outer;
    // SAFETY: Win32 calls on this thread's own window, with the arguments
    // their documentation asks for.
    unsafe {
        match command {
            Command::Title(t) => {
                SetWindowTextW(hwnd, wide(&t).as_ptr());
                w.title.replace(t.clone());
                staged(|s| s.change(w.state.id.0, |f| f.title = t));
                chrome::read_out(w);
            }
            Command::InnerSize(s) => {
                let size = s.to_physical(w.state.now().scale);
                let (x, y) = whole(w, size);
                if IsZoomed(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    x,
                    y,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            Command::MinInnerSize(s) => w.min.set(s),
            Command::Position(p) => {
                let p = p.to_physical(w.state.now().scale);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    p.x as i32,
                    p.y as i32,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            Command::Visible(on) => {
                let quiet = w.looks.borrow().kind == crate::desktop::Kind::NonActivating;
                let show = if quiet { SW_SHOWNOACTIVATE } else { SW_SHOW };
                ShowWindow(hwnd, if on { show } else { SW_HIDE });
            }
            Command::Resizable(on) => {
                let bits = WS_THICKFRAME | WS_MAXIMIZEBOX;
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
                let style = if on { style | bits } else { style & !bits };
                restyle(hwnd, style);
                staged(|s| s.change(w.state.id.0, |f| f.resizable = on));
            }
            Command::Cursor(icon) => {
                w.cursor.set(icon);
                show_cursor(w);
            }
            Command::CursorVisible(on) => {
                w.cursor_visible.set(on);
                show_cursor(w);
            }
            Command::Grab(mode) => {
                w.grab.set(mode);
                clip(w)?;
            }
            Command::ImeAllowed(on) => {
                if w.ime.replace(on) != on {
                    chrome::input_method(w);
                    w.composing.set(false);
                    ime_event(w, if on { Ime::Enabled } else { Ime::Disabled });
                }
            }
            Command::ImeArea(p, s) => {
                w.ime_area.set(RECT {
                    left: p.x as i32,
                    top: p.y as i32,
                    right: (p.x + s.width) as i32,
                    bottom: (p.y + s.height) as i32,
                });
                place_candidates(w);
            }
            Command::Maximized(on) => {
                ShowWindow(hwnd, if on { SW_MAXIMIZE } else { SW_RESTORE });
            }
            Command::Minimized(on) => {
                ShowWindow(hwnd, if on { SW_MINIMIZE } else { SW_RESTORE });
            }
            Command::Fullscreen(on) => fullscreen(w, on),
            Command::Looks(l) => return chrome::set_looks(w, *l),
            Command::Drag => {
                w.dragging.set(true);
                ReleaseCapture();
                w.buttons.set(0);
                // As if its title bar had been pressed.
                take_hold(hwnd);
            }
            Command::Focus => {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
            Command::Close => {
                chrome::let_go(w);
                DestroyWindow(hwnd);
            }
        }
    }
    Ok(())
}

/// Moves with the pointer, as if its title bar had been pressed.
unsafe fn take_hold(hwnd: HWND) {
    // SAFETY: a window of this thread, and a point of ours.
    unsafe {
        let mut p: POINT = zeroed();
        GetCursorPos(&mut p);
        let at = (p.x as u16 as u32 | (p.y as u16 as u32) << 16) as LPARAM;
        PostMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, at);
    }
}

fn restyle(hwnd: HWND, style: u32) {
    // SAFETY: a window of this thread.
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style as _);
        SetWindowPos(
            hwnd,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

fn fullscreen(w: &Win, on: bool) {
    let hwnd = w.outer;
    // SAFETY: a window of this thread, and structures of ours that say
    // their own size.
    unsafe {
        if on && w.before.get().is_none() {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let mut place: WINDOWPLACEMENT = zeroed();
            place.length = size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(hwnd, &mut place);
            let Some(m) = monitor(hwnd) else { return };
            w.before.set(Some((style, place)));
            w.state.now().fullscreen = true;
            let frame = WS_CAPTION | WS_THICKFRAME;
            SetWindowLongPtrW(hwnd, GWL_STYLE, (style & !frame | WS_POPUP) as _);
            let r = chrome::display_of(w).unwrap_or(m.monitorInfo.rcMonitor);
            staged(|s| s.change(w.state.id.0, |f| f.fullscreen = true));
            SetWindowPos(
                hwnd,
                HWND_TOP,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
            );
        } else if !on && let Some((style, place)) = w.before.take() {
            w.state.now().fullscreen = false;
            staged(|s| s.change(w.state.id.0, |f| f.fullscreen = false));
            SetWindowLongPtrW(hwnd, GWL_STYLE, style as _);
            SetWindowPlacement(hwnd, &place);
            restyle(
                hwnd,
                style | GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE,
            );
        }
    }
}

fn show_cursor(w: &Win) {
    if w.inside.get() {
        // SAFETY: a cursor of the system's, or none.
        unsafe { SetCursor(cursor(w)) };
    }
}

fn cursor(w: &Win) -> HCURSOR {
    use CursorIcon as C;
    if !w.cursor_visible.get() {
        return null_mut();
    }
    let name = match w.cursor.get() {
        C::Pointer => IDC_HAND,
        C::Crosshair | C::Cell => IDC_CROSS,
        C::Text | C::VerticalText => IDC_IBEAM,
        C::NotAllowed | C::NoDrop => IDC_NO,
        C::Move | C::AllScroll | C::Grab | C::Grabbing => IDC_SIZEALL,
        C::EResize | C::WResize | C::EwResize | C::ColResize => IDC_SIZEWE,
        C::NResize | C::SResize | C::NsResize | C::RowResize => IDC_SIZENS,
        C::NeResize | C::SwResize | C::NeswResize => IDC_SIZENESW,
        C::NwResize | C::SeResize | C::NwseResize => IDC_SIZENWSE,
        C::Wait => IDC_WAIT,
        C::Progress => IDC_APPSTARTING,
        C::Help => IDC_HELP,
        _ => IDC_ARROW,
    };
    // SAFETY: a cursor every Windows has.
    unsafe { LoadCursorW(null_mut(), name) }
}

/// Holds the pointer as [`Win::grab`] says, while the window has the keys:
/// Windows lets go of it whenever another window is in front.
fn clip(w: &Win) -> Result<(), Error> {
    // SAFETY: rectangles and points of ours.
    let done = unsafe {
        match w.grab.get() {
            CursorGrabMode::None => ClipCursor(null()),
            _ if GetForegroundWindow() != w.outer => return Ok(()),
            CursorGrabMode::Confined => {
                let mut r: RECT = zeroed();
                GetClientRect(w.hwnd, &mut r);
                let mut corner = POINT { x: 0, y: 0 };
                ClientToScreen(w.hwnd, &mut corner);
                r.left += corner.x;
                r.right += corner.x;
                r.top += corner.y;
                r.bottom += corner.y;
                ClipCursor(&r)
            }
            // To the one pixel it is on.
            CursorGrabMode::Locked => {
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                ClipCursor(&RECT {
                    left: p.x,
                    top: p.y,
                    right: p.x + 1,
                    bottom: p.y + 1,
                })
            }
        }
    };
    if done == 0 {
        return Err(last_error("the pointer is not grabbed"));
    }
    Ok(())
}

/// Draws and tells the handler, from inside a loop of Windows' own.
fn turn() {
    dispatch::woke();
    by_itself();
    dispatch::before_wait();
}

fn refresh(w: &Win) {
    {
        let mut now = w.state.now();
        // SAFETY: a window of this thread.
        now.maximized = unsafe { IsZoomed(w.outer) } != 0;
        now.refresh_rate = refresh_rate(w.outer).or(now.refresh_rate);
    }
    if w.outer != w.hwnd {
        let n = *w.state.now();
        let (big, full) = (n.maximized, n.fullscreen);
        staged(|s| {
            s.change(w.state.id.0, |f| {
                f.maximized = big;
                f.fullscreen = full;
            })
        });
    } else {
        w.state.resized(client_size(w.hwnd));
    }
}

fn point(l: LPARAM) -> (i32, i32) {
    (l as u16 as i16 as i32, (l >> 16) as u16 as i16 as i32)
}

fn moved(w: &Win, x: i32, y: i32) {
    if w.pointer.replace(Some((x, y))) == Some((x, y)) {
        return;
    }
    let position = PhysicalPosition::new(x as f64, y as f64);
    dispatch::window(w.state.id, WindowEvent::CursorMoved { position });
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the window is this thread's: Windows calls this there.
    let id = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u64;
    if let Some(w) = win(id)
        // SAFETY: the message as Windows gave it.
        && let Some(r) = unsafe { message(&w, hwnd, msg, wp, lp) }
    {
        return r;
    }
    // SAFETY: as above.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// `None` for Windows to do what it does.
unsafe fn message(w: &Win, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if w.outer != w.hwnd && hwnd == w.hwnd {
        // The outer one's to hear of, as far as it is its own.
        match msg {
            WM_DESTROY => {
                desktop::payload::no_drops(hwnd);
                return None;
            }
            WM_SIZE | WM_MOVE | WM_CLOSE | WM_SETTINGCHANGE => return Some(0),
            _ => {}
        }
    }
    let id = w.state.id;
    let tell = |e: WindowEvent| dispatch::window(id, e);
    // SAFETY: Win32 calls on this thread's own window, and pointers in
    // `lp` that the message says are there.
    unsafe {
        match msg {
            WAKE => {
                let asked = std::mem::take(&mut *ASKED.lock().unwrap_or_else(|e| e.into_inner()));
                for (id, command) in asked {
                    if let Some(w) = win(id)
                        && let Err(e) = obey(&w, command)
                    {
                        log::debug!("window: {e}");
                    }
                }
            }
            WM_GETOBJECT => return desktop::a11y::object(w.state.id, hwnd, hwnd == w.hwnd, wp, lp),
            WM_CLOSE => tell(WindowEvent::CloseRequested),
            WM_DESTROY => {
                for h in [w.outer, w.hwnd] {
                    SetWindowLongPtrW(h, GWLP_USERDATA, 0);
                }
                desktop::payload::no_drops(w.hwnd);
                chrome::gone(w);
                WINDOWS.with(|m| m.borrow_mut().remove(&id.0));
                tell(WindowEvent::Destroyed);
            }
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => {
                if hwnd == w.hwnd {
                    chrome::ground(w);
                }
                ValidateRect(hwnd, null());
                w.state.redraw.store(true, Ordering::Release);
            }
            WM_NCCALCSIZE if hwnd == w.outer && wp != 0 && bare(w) => {
                // All of it is contents. Maximised, it is larger than the
                // display by the frame it does not have.
                if IsZoomed(hwnd) != 0
                    && let Some(m) = monitor(hwnd)
                {
                    *(lp as *mut RECT) = m.monitorInfo.rcWork;
                }
                return Some(0);
            }
            // Nor is it drawn, which Windows would do over the contents.
            WM_NCPAINT if hwnd == w.outer && bare(w) => {}
            WM_NCACTIVATE if hwnd == w.outer && bare(w) => {
                return Some(DefWindowProcW(hwnd, msg, wp, -1));
            }
            WM_NCHITTEST if bare(w) && chrome::edge(w, lp).is_some() => {
                let edge = chrome::edge(w, lp).filter(|_| hwnd == w.outer);
                return Some(edge.map_or(HTTRANSPARENT as LRESULT, |e| e as LRESULT));
            }
            WM_NCHITTEST if hwnd != w.outer && chrome::top_edge(w, lp) => {
                // The outer one's to be resized by.
                return Some(HTTRANSPARENT as LRESULT);
            }
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                staged(|s| s.close(0));
                return None;
            }
            WM_ENTERSIZEMOVE => {
                staged(|s| s.close(0));
                SetTimer(hwnd, TIMER, USER_TIMER_MINIMUM, None);
            }
            WM_TIMER if wp == TIMER => turn(),
            WM_EXITSIZEMOVE => {
                KillTimer(hwnd, TIMER);
                if w.dragging.replace(false) {
                    tell(WindowEvent::MouseInput {
                        state: ElementState::Released,
                        button: MouseButton::Left,
                    });
                }
            }
            WM_SIZE => {
                if wp as u32 == SIZE_MINIMIZED {
                    w.state.occluded(true);
                } else {
                    if wp as u32 == SIZE_RESTORED || wp as u32 == SIZE_MAXIMIZED {
                        w.state.occluded(false);
                    }
                    refresh(w);
                    chrome::cut(w);
                    let _ = clip(w);
                    w.state.redraw.store(true, Ordering::Release);
                    turn();
                }
            }
            WM_MOVE => {
                if IsIconic(hwnd) == 0
                    && let Some(p) = position(hwnd)
                {
                    chrome::carry(w, p);
                    w.state.moved(p);
                    let _ = clip(w);
                }
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp as *mut MINMAXINFO);
                let k = w.state.now().scale;
                if let Some(min) = w.min.get() {
                    let (x, y) = whole(w, min.to_physical(k));
                    info.ptMinTrackSize = POINT { x, y };
                }
                if let Some(max) = w.looks.borrow().max_size {
                    let (x, y) = whole(w, max.to_physical(k));
                    info.ptMaxTrackSize = POINT { x, y };
                }
            }
            WM_SIZING => {
                if !chrome::held_to(w, wp as u32, &mut *(lp as *mut RECT)) {
                    return None;
                }
                return Some(1);
            }
            WM_WINDOWPOSCHANGING if w.looks.borrow().level == crate::desktop::Level::Desktop => {
                // It stays under the others.
                let p = &mut *(lp as *mut WINDOWPOS);
                p.hwndInsertAfter = HWND_BOTTOM;
                p.flags &= !SWP_NOZORDER;
            }
            WM_ACTIVATE => {
                let on = wp as u16 != 0;
                chrome::active(w, on);
                return None;
            }
            WM_QUERYENDSESSION => return Some(isize::from(desktop::may_end(hwnd))),
            WM_DPICHANGED => {
                w.state.rescaled((wp as u16).max(96) as f64 / 96.0);
                chrome::rescaled(w);
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            WM_SETTINGCHANGE => {
                let theme = w.looks.borrow().theme.unwrap_or_else(system_theme);
                dark_frame(hwnd, theme);
                w.state.themed(theme);
                return None;
            }
            WM_SETFOCUS => {
                w.state.focus(true);
                modifiers(w);
                let _ = clip(w);
            }
            WM_KILLFOCUS => {
                w.held.borrow_mut().clear();
                if !w.modifiers.replace(ModifiersState::default()).is_empty() {
                    tell(WindowEvent::ModifiersChanged(ModifiersState::default()));
                }
                w.state.focus(false);
            }

            WM_SETCURSOR if (lp as u16) as u32 == HTCLIENT => {
                SetCursor(cursor(w));
                return Some(1);
            }
            // Windows makes mouse messages of touches, signed as such.
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP
                if GetMessageExtraInfo() as u32 & 0xffff_ff80 == 0xff51_5780 => {}
            WM_MOUSEMOVE => {
                if !w.inside.replace(true) {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut t);
                    tell(WindowEvent::CursorEntered);
                }
                let (x, y) = point(lp);
                moved(w, x, y);
            }
            WM_MOUSELEAVE => {
                w.inside.set(false);
                w.pointer.set(None);
                tell(WindowEvent::CursorLeft);
            }
            WM_LBUTTONDOWN => return button(w, MouseButton::Left, true),
            WM_LBUTTONUP => return button(w, MouseButton::Left, false),
            WM_RBUTTONDOWN => return button(w, MouseButton::Right, true),
            WM_RBUTTONUP => return button(w, MouseButton::Right, false),
            WM_MBUTTONDOWN => return button(w, MouseButton::Middle, true),
            WM_MBUTTONUP => return button(w, MouseButton::Middle, false),
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let which = match (wp >> 16) as u16 {
                    1 => MouseButton::Back,
                    2 => MouseButton::Forward,
                    n => MouseButton::Other(n),
                };
                button(w, which, msg == WM_XBUTTONDOWN);
                return Some(1);
            }
            WM_CAPTURECHANGED => {
                if lp != hwnd as LPARAM {
                    w.buttons.set(0);
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let n = (wp >> 16) as u16 as i16 as f32 / WHEEL_DELTA as f32;
                let delta = if msg == WM_MOUSEWHEEL {
                    MouseScrollDelta::LineDelta(0.0, n)
                } else {
                    // Its right is the contents' left.
                    MouseScrollDelta::LineDelta(-n, 0.0)
                };
                modifiers(w);
                tell(WindowEvent::MouseWheel {
                    delta,
                    phase: TouchPhase::Moved,
                });
            }
            WM_INPUT => {
                let mut raw: RAWINPUT = zeroed();
                let mut size = size_of::<RAWINPUT>() as u32;
                let n = GetRawInputData(
                    lp as _,
                    RID_INPUT,
                    (&raw mut raw).cast(),
                    &mut size,
                    size_of::<RAWINPUTHEADER>() as u32,
                );
                // Relative: a tablet's or a remote desktop's says a place.
                if n != u32::MAX
                    && raw.header.dwType == RIM_TYPEMOUSE
                    && raw.data.mouse.usFlags & 1 == 0
                {
                    let (x, y) = (raw.data.mouse.lLastX, raw.data.mouse.lLastY);
                    if x != 0 || y != 0 {
                        dispatch::send(Event::DeviceEvent {
                            event: DeviceEvent::MouseMotion {
                                delta: (x as f64, y as f64),
                            },
                        });
                    }
                }
                return None; // it has to clean up
            }
            WM_TOUCH => {
                let n = wp as u16 as usize;
                let mut all: Vec<TOUCHINPUT> = vec![zeroed(); n];
                let size = size_of::<TOUCHINPUT>() as i32;
                if GetTouchInputInfo(lp as _, n as u32, all.as_mut_ptr(), size) == 0 {
                    return None;
                }
                CloseTouchInputHandle(lp as _);
                let mut corner = POINT { x: 0, y: 0 };
                ClientToScreen(hwnd, &mut corner);
                for t in all {
                    let phase = if t.dwFlags & TOUCHEVENTF_DOWN != 0 {
                        TouchPhase::Started
                    } else if t.dwFlags & TOUCHEVENTF_UP != 0 {
                        TouchPhase::Ended
                    } else {
                        TouchPhase::Moved
                    };
                    // In hundredths of a pixel, from the desktop's corner.
                    let location = PhysicalPosition::new(
                        t.x as f64 / 100.0 - corner.x as f64,
                        t.y as f64 / 100.0 - corner.y as f64,
                    );
                    tell(WindowEvent::Touch(Touch {
                        phase,
                        location,
                        force: None,
                        id: t.dwID as u64,
                    }));
                }
            }
            WM_DROPFILES => {
                let drop = wp as *mut c_void;
                let mut p: POINT = zeroed();
                DragQueryPoint(drop as _, &mut p);
                moved(w, p.x, p.y);
                for i in 0..DragQueryFileW(drop as _, u32::MAX, null_mut(), 0) {
                    let n = DragQueryFileW(drop as _, i, null_mut(), 0);
                    let mut name = vec![0u16; n as usize + 1];
                    DragQueryFileW(drop as _, i, name.as_mut_ptr(), n + 1);
                    name.truncate(n as usize);
                    use std::os::windows::ffi::OsStringExt;
                    let path = PathBuf::from(std::ffi::OsString::from_wide(&name));
                    tell(WindowEvent::DroppedFile(path));
                }
                DragFinish(drop as _);
            }

            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => return key(w, msg, wp, lp),
            // A character no key led to: another program typing.
            WM_CHAR => {
                let c = char::from_u32(wp as u32).filter(|c| !c.is_control());
                if let Some(c) = c
                    && !chrome::put(w, &c.to_string())
                {
                    typed(w, c.to_string());
                }
            }
            // Alt and a letter: Windows beeps, having no menu for it.
            WM_SYSCHAR if wp != VK_SPACE as usize => {}

            WM_IME_SETCONTEXT if own_ime(w) => {
                // The composition is the program's to show.
                let show = lp & !(ISC_SHOWUICOMPOSITIONWINDOW as LPARAM);
                return Some(DefWindowProcW(hwnd, msg, wp, show));
            }
            WM_IME_STARTCOMPOSITION if own_ime(w) => place_candidates(w),
            WM_IME_COMPOSITION if own_ime(w) => {
                let context = ImmGetContext(hwnd);
                if lp as u32 & GCS_RESULTSTR != 0 {
                    let text = composition(context, GCS_RESULTSTR);
                    if w.composing.replace(false) {
                        ime_event(w, Ime::Preedit(String::new(), None));
                    }
                    ime_event(w, Ime::Commit(String::from_utf16_lossy(&text)));
                }
                if lp as u32 & GCS_COMPSTR != 0 {
                    let text = composition(context, GCS_COMPSTR);
                    let at = ImmGetCompositionStringW(context, GCS_CURSORPOS, null_mut(), 0);
                    let at = (at as u16 as usize).min(text.len());
                    let at = String::from_utf16_lossy(&text[..at]).len();
                    let text = String::from_utf16_lossy(&text);
                    let some = !text.is_empty();
                    if some || w.composing.get() {
                        ime_event(w, Ime::Preedit(text, some.then_some((at, at))));
                    }
                    w.composing.set(some);
                }
                ImmReleaseContext(hwnd, context);
            }
            WM_IME_ENDCOMPOSITION if own_ime(w) => {
                if w.composing.replace(false) {
                    ime_event(w, Ime::Preedit(String::new(), None));
                }
            }
            _ if msg == desktop::taskbar::button_made() => desktop::taskbar::new_window(hwnd),
            _ => return None,
        }
    }
    Some(0)
}

/// The program is the one who shows what is composed, and not a field in a bar.
fn own_ime(w: &Win) -> bool {
    w.ime.get() && !chrome::types(w)
}

fn button(w: &Win, button: MouseButton, down: bool) -> Option<LRESULT> {
    // One beside an open menu only puts it away.
    if down && chrome::pressed_contents(w) {
        return Some(0);
    }
    // SAFETY: a window of this thread.
    unsafe {
        if down {
            if w.buttons.replace(w.buttons.get() + 1) == 0 {
                // Heard of until it is up, wherever the pointer goes.
                SetCapture(w.hwnd);
            }
        } else {
            let left = w.buttons.get().saturating_sub(1);
            w.buttons.set(left);
            if left == 0 {
                ReleaseCapture();
            }
        }
    }
    modifiers(w);
    let state = ElementState::of(down);
    dispatch::window(w.state.id, WindowEvent::MouseInput { state, button });
    Some(0)
}

// Keys.

fn down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: a key's number.
    unsafe { GetKeyState(vk as i32) < 0 }
}

fn held_now() -> ModifiersState {
    ModifiersState {
        shift: down(VK_SHIFT),
        control: down(VK_CONTROL),
        alt: down(VK_MENU),
        meta: down(VK_LWIN) || down(VK_RWIN),
    }
}

fn modifiers(w: &Win) {
    let now = held_now();
    if w.modifiers.replace(now) != now {
        dispatch::window(w.state.id, WindowEvent::ModifiersChanged(now));
    }
}

/// Text from nowhere: a press and a release.
fn typed(w: &Win, text: String) {
    for state in [ElementState::Pressed, ElementState::Released] {
        let event = KeyEvent {
            physical_key: PhysicalKey::Unidentified(0),
            logical_key: Key::Character(text.clone()),
            text: state.is_pressed().then(|| text.clone()),
            location: KeyLocation::Standard,
            state,
            repeat: false,
        };
        dispatch::window(w.state.id, WindowEvent::KeyboardInput { event });
    }
}

unsafe fn key(w: &Win, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let vk = wp as u16;
    // SAFETY: the message as it came.
    let event = match unsafe { read_key(w.hwnd, &w.held, msg, wp, lp) } {
        Ok(e) => e,
        Err(r) => return r,
    };
    modifiers(w);
    if chrome::key(w, &event) {
        return Some(0);
    }
    dispatch::window(w.state.id, WindowEvent::KeyboardInput { event });
    // Alt+F4 and Alt+Space are Windows' to act on. Alt alone and F10 would
    // go to a menu bar there is none of, and take the keys with them.
    let system = msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP;
    (!(system && (vk == VK_F4 || vk == VK_SPACE))).then_some(0)
}

/// What key it is; or that it is none, and what Windows is to be told.
unsafe fn read_key(
    hwnd: HWND,
    held: &RefCell<HashMap<u32, Key>>,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> Result<KeyEvent, Option<LRESULT>> {
    let vk = wp as u16;
    let pressed = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let system = msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP;
    // Taken by the input method, which will say what came of it.
    if vk == VK_PROCESSKEY {
        return Err(None);
    }
    let extended = lp & (1 << 24) != 0;
    // SAFETY: messages of this thread, taken off its queue.
    unsafe {
        // AltGr is Control and Alt to Windows; the Control is made up, at the
        // same moment, and not a key anyone pressed.
        if vk == VK_CONTROL && !extended {
            let mut next: MSG = zeroed();
            if PeekMessageW(&mut next, hwnd, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE) != 0
                && next.wParam as u16 == VK_MENU
                && next.lParam & (1 << 24) != 0
                && next.time == GetMessageTime() as u32
            {
                return Err(Some(0));
            }
        }
    }
    let scan = ((lp >> 16) & 0xff) as u32;
    let scan = if scan == 0 {
        // Another program's, which gave none.
        // SAFETY: a key's number.
        match unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) } {
            s if s & 0xff00 == 0xe000 => 0x100 | s & 0xff,
            s => s & 0xff,
        }
    } else {
        scan | if extended { 0x100 } else { 0 }
    };
    let alt_space = system && vk == VK_SPACE;

    // `TranslateMessage` has put what the key types right behind it.
    let mut units: Vec<u16> = Vec::new();
    let mut dead = None;
    if pressed && !alt_space {
        for (first, last) in [(WM_CHAR, WM_DEADCHAR), (WM_SYSCHAR, WM_SYSDEADCHAR)] {
            // SAFETY: as above.
            unsafe {
                let mut m: MSG = zeroed();
                while PeekMessageW(&mut m, hwnd, first, last, PM_REMOVE) != 0 {
                    if m.message == WM_DEADCHAR || m.message == WM_SYSDEADCHAR {
                        dead = char::from_u32(m.wParam as u32);
                    } else {
                        units.push(m.wParam as u16);
                    }
                }
            }
        }
    }

    let place = scancode::windows(scan);
    let printable: String = String::from_utf16_lossy(&units)
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let plain = || {
        // SAFETY: a key's number. The top bit marks an accent.
        let c = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_CHAR) } & 0xffff;
        char::from_u32(c)
            .filter(|c| !c.is_control())
            .map(|c| c.to_lowercase().to_string())
    };
    let mut text = None;
    let logical_key = if let Some(n) = virtual_name(vk) {
        text = named_text(n).map(str::to_owned);
        Key::Named(n)
    } else if !pressed && let Some(k) = held.borrow_mut().remove(&scan) {
        k
    } else if dead.is_some() {
        Key::Dead(dead)
    } else if !printable.is_empty() {
        text = Some(printable.clone());
        Key::Character(printable)
    } else {
        plain().map_or(Key::Unidentified, Key::Character)
    };
    if pressed {
        held.borrow_mut().insert(scan, logical_key.clone());
    } else {
        held.borrow_mut().remove(&scan);
    }
    let m = held_now();
    // Control and Alt together are AltGr, which does type.
    let command = m.meta || (m.control != m.alt);
    Ok(KeyEvent {
        physical_key: place.map_or(PhysicalKey::Unidentified(scan), PhysicalKey::Code),
        logical_key,
        text: text.filter(|_| pressed && !command),
        location: place.map_or(KeyLocation::Standard, KeyLocation::of),
        state: ElementState::of(pressed),
        repeat: pressed && lp & (1 << 30) != 0,
    })
}

fn virtual_name(vk: VIRTUAL_KEY) -> Option<NamedKey> {
    use NamedKey as N;
    const FUNCTION: [NamedKey; 24] = [
        N::F1,
        N::F2,
        N::F3,
        N::F4,
        N::F5,
        N::F6,
        N::F7,
        N::F8,
        N::F9,
        N::F10,
        N::F11,
        N::F12,
        N::F13,
        N::F14,
        N::F15,
        N::F16,
        N::F17,
        N::F18,
        N::F19,
        N::F20,
        N::F21,
        N::F22,
        N::F23,
        N::F24,
    ];
    Some(match vk {
        VK_BACK => N::Backspace,
        VK_TAB => N::Tab,
        VK_CLEAR => N::Clear,
        VK_RETURN => N::Enter,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => N::Shift,
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => N::Control,
        VK_MENU | VK_LMENU | VK_RMENU => N::Alt,
        VK_PAUSE => N::Pause,
        VK_CAPITAL => N::CapsLock,
        VK_KANA => N::KanaMode,
        VK_KANJI => N::KanjiMode,
        VK_CONVERT => N::Convert,
        VK_NONCONVERT => N::NonConvert,
        VK_ESCAPE => N::Escape,
        VK_SPACE => N::Space,
        VK_PRIOR => N::PageUp,
        VK_NEXT => N::PageDown,
        VK_END => N::End,
        VK_HOME => N::Home,
        VK_LEFT => N::ArrowLeft,
        VK_UP => N::ArrowUp,
        VK_RIGHT => N::ArrowRight,
        VK_DOWN => N::ArrowDown,
        VK_SELECT => N::Select,
        VK_EXECUTE => N::Execute,
        VK_SNAPSHOT => N::PrintScreen,
        VK_INSERT => N::Insert,
        VK_DELETE => N::Delete,
        VK_HELP => N::Help,
        VK_LWIN | VK_RWIN => N::Super,
        VK_APPS => N::ContextMenu,
        VK_SLEEP => N::Standby,
        VK_F1..=VK_F24 => FUNCTION[(vk - VK_F1) as usize],
        VK_NUMLOCK => N::NumLock,
        VK_SCROLL => N::ScrollLock,
        VK_BROWSER_BACK => N::BrowserBack,
        VK_BROWSER_FORWARD => N::BrowserForward,
        VK_BROWSER_REFRESH => N::BrowserRefresh,
        VK_BROWSER_STOP => N::BrowserStop,
        VK_BROWSER_SEARCH => N::BrowserSearch,
        VK_BROWSER_FAVORITES => N::BrowserFavorites,
        VK_BROWSER_HOME => N::BrowserHome,
        VK_VOLUME_MUTE => N::AudioVolumeMute,
        VK_VOLUME_DOWN => N::AudioVolumeDown,
        VK_VOLUME_UP => N::AudioVolumeUp,
        VK_MEDIA_NEXT_TRACK => N::MediaTrackNext,
        VK_MEDIA_PREV_TRACK => N::MediaTrackPrevious,
        VK_MEDIA_STOP => N::MediaStop,
        VK_MEDIA_PLAY_PAUSE => N::MediaPlayPause,
        VK_LAUNCH_MAIL => N::LaunchMail,
        VK_LAUNCH_APP1 => N::LaunchApplication1,
        VK_LAUNCH_APP2 => N::LaunchApplication2,
        _ => return None,
    })
}

// Input methods.

fn ime_event(w: &Win, ime: Ime) {
    dispatch::window(w.state.id, WindowEvent::Ime(ime));
}

unsafe fn composition(context: HIMC, what: IME_COMPOSITION_STRING) -> Vec<u16> {
    // SAFETY: a context held by the caller, and a buffer of the size asked.
    unsafe {
        let bytes = ImmGetCompositionStringW(context, what, null_mut(), 0).max(0) as usize;
        let mut text = vec![0u16; bytes / 2];
        ImmGetCompositionStringW(context, what, text.as_mut_ptr().cast(), bytes as u32);
        text
    }
}

fn place_candidates(w: &Win) {
    let r = w.ime_area.get();
    let at = POINT {
        x: r.left,
        y: r.top,
    };
    // SAFETY: a window of this thread, and its context, given back.
    unsafe {
        let context = ImmGetContext(w.hwnd);
        if context.is_null() {
            return;
        }
        ImmSetCompositionWindow(
            context,
            &COMPOSITIONFORM {
                dwStyle: CFS_POINT,
                ptCurrentPos: at,
                rcArea: r,
            },
        );
        ImmSetCandidateWindow(
            context,
            &CANDIDATEFORM {
                dwIndex: 0,
                dwStyle: CFS_EXCLUDE,
                ptCurrentPos: at,
                rcArea: r,
            },
        );
        ImmReleaseContext(w.hwnd, context);
    }
}

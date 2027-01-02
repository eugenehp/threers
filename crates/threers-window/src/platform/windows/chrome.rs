//! The windows of a [`Stage`]: the bars and panes drawn into the outer window
//! of one that has them, the menus and alerts in windows of their own. And
//! what else Windows lets a program do with a window: be placed, be cut out,
//! be see-through.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmGetWindowAttribute, DwmSetWindowAttribute,
    DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreatePolygonRgn, EndPaint, EnumDisplayDevicesW,
    EnumDisplayMonitors, EnumDisplaySettingsW, GetDC, GetMonitorInfoW, InvalidateRect,
    MonitorFromPoint, ReleaseDC, ScreenToClient, SetWindowRgn, StretchDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, DEVMODEW, DIB_RGB_COLORS, DISPLAY_DEVICEW,
    ENUM_CURRENT_SETTINGS, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    PAINTSTRUCT, SRCCOPY, WINDING,
};
use windows_sys::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForWindow, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI,
};
use windows_sys::Win32::UI::Input::Ime::{ImmAssociateContextEx, IACE_CHILDREN, IACE_DEFAULT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetActiveWindow, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent,
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::desktop::draw::Canvas;
use super::desktop::{self, a11y, Act};
use super::stage::{Ask, Frame, Insets, Slot, Spot, Stage, POPUP_EDGE};
use super::{
    bare, client_size, dark_frame, held_now, message, monitor, obey, point, read_key, register,
    restyle, system_theme, take_hold, whole, wide, win, wins, Win,
};
use crate::desktop::{
    Alert, AppCommand, Area, Backdrop, DesktopEvent, Display, Edge, Item, Kind, Level, Looks,
    Material, Place, Role, Shape, StripEdge, Value,
};
use crate::dpi::{PhysicalPosition, PhysicalSize};
use crate::event::{Event, KeyEvent, WindowEvent};
use crate::keyboard::Key;
use crate::{dispatch, Command, CursorIcon, Error, Theme, WindowAttributes, WindowId};

/// A surface of the stage: a place in the outer window, or a window of its own.
struct Piece {
    hwnd: HWND,
    at: RECT,
    canvas: Option<Canvas>,
}

/// On its way from one place to another.
struct Moving {
    id: u64,
    from: [f64; 4],
    to: [f64; 4],
    opacity: Option<(f64, f64)>,
    began: Instant,
    time: Duration,
}

#[derive(Default)]
struct App {
    stage: RefCell<Stage>,
    pieces: RefCell<HashMap<Spot, Piece>>,
    moving: RefCell<Vec<Moving>>,
    attached: RefCell<Vec<(u64, u64)>>,
    /// Popovers that show.
    bubbles: RefCell<Vec<u64>>,
    /// The one that went last, and when.
    went: Cell<Option<(u64, Instant)>>,
    /// What each key down in an alert was told as.
    held: RefCell<HashMap<u32, Key>>,
    /// The part the pointer is on, and the one it was pressed on.
    hot: Cell<Option<Spot>>,
    down: Cell<Option<Spot>>,
    /// The window that last had the keys.
    last: Cell<u64>,
}

thread_local!(static APP: App = App::default());

fn with_stage<R>(f: impl FnOnce(&mut Stage) -> R) -> R {
    APP.with(|a| f(&mut a.stage.borrow_mut()))
}

/// Changes the stage, and does what it asks for.
pub(super) fn staged(f: impl FnOnce(&mut Stage) -> Vec<Ask>) {
    dispatch::hold(|| do_asks(with_stage(f)));
}

pub(super) fn menus_changed() {
    staged(Stage::refresh);
}

/// Everything a program left, when its loop is over.
pub(super) fn end() {
    APP.with(|a| {
        a.pieces.borrow_mut().clear();
        *a.stage.borrow_mut() = Stage::default();
    });
}

fn do_asks(asks: Vec<Ask>) {
    for a in asks {
        match a {
            Ask::Paint(spot) => paint(spot),
            Ask::Layout(id) => lay_out(id),
            Ask::Popup {
                depth,
                over,
                under,
                size,
                beside,
            } => open_popup(depth, over, under, size, beside),
            Ask::Close(depth) => (depth..16).rev().for_each(|n| drop_piece(Spot::Popup(n))),
            Ask::Act(id, act) => do_act(id, act),
            Ask::Alert { id, over, size } => open_alert(id, over, size),
            Ask::CloseAlert(id) => close_alert(id),
            Ask::Copy(text) => desktop::payload::copy_text(&text),
            Ask::Paste => {
                let text = desktop::payload::pasted();
                let (w, alert) = typing_in();
                staged(|s| s.put(w, alert, &text));
            }
        }
    }
}

/// The window, or the alert, that the keys go to.
fn typing_in() -> (Option<u64>, Option<u64>) {
    // SAFETY: a plain question.
    let active = unsafe { GetActiveWindow() };
    let alert = APP.with(|a| {
        let all = a.pieces.borrow();
        let mut alerts = all.iter().filter(|p| p.1.hwnd == active);
        alerts.find_map(|p| match p.0 {
            Spot::Alert(id) => Some(*id),
            _ => None,
        })
    });
    (focused(), alert)
}

pub(super) fn focused() -> Option<u64> {
    // SAFETY: as above.
    let active = unsafe { GetActiveWindow() };
    let all = wins();
    let now = all.iter().find(|w| w.outer == active).map(|w| w.state.id.0);
    let last = APP.with(|a| a.last.get());
    now.or_else(|| all.iter().find(|w| w.state.id.0 == last).map(|_| last))
        .or_else(|| all.iter().map(|w| w.state.id.0).min())
}

// Surfaces.

fn paint(spot: Spot) {
    let Some(c) = with_stage(|s| s.draw(spot)) else {
        return;
    };
    APP.with(|a| {
        let mut all = a.pieces.borrow_mut();
        let Some(p) = all.get_mut(&spot) else { return };
        if p.hwnd.is_null() {
            if let Spot::Part(id, _) = spot
                && let Some(w) = win(id)
            {
                // SAFETY: a window of this thread.
                unsafe { InvalidateRect(w.outer, &p.at, 0) };
            }
        } else {
            let alpha = match spot {
                Spot::Part(id, _) => win(id).map_or(1.0, |w| w.looks.borrow().opacity),
                _ => 1.0,
            };
            layer(p.hwnd, &c, alpha);
        }
        p.canvas = Some(c);
    });
}

/// Puts a picture with its alpha in a layered window.
fn layer(hwnd: HWND, c: &Canvas, opacity: f64) {
    let size = SIZE {
        cx: c.width as i32,
        cy: c.height as i32,
    };
    let blend = BLENDFUNCTION {
        BlendOp: 0,
        BlendFlags: 0,
        SourceConstantAlpha: (opacity.clamp(0.0, 1.0) * 255.0).round() as u8,
        AlphaFormat: 1,
    };
    let from = POINT { x: 0, y: 0 };
    // SAFETY: a layered window of this thread, and a bitmap of the size said.
    unsafe {
        let here = null();
        UpdateLayeredWindow(
            hwnd,
            null_mut(),
            here,
            &size,
            c.dc(),
            &from,
            0,
            &blend,
            ULW_ALPHA,
        );
    }
}

fn drop_piece(spot: Spot) {
    let p = APP.with(|a| {
        if a.hot.get() == Some(spot) {
            a.hot.set(None);
        }
        a.pieces.borrow_mut().remove(&spot)
    });
    if let Some(p) = p
        && !p.hwnd.is_null()
    {
        // SAFETY: a window of this thread, out of the list already.
        unsafe { DestroyWindow(p.hwnd) };
    }
}

fn spot_of(hwnd: HWND) -> Option<Spot> {
    APP.with(|a| {
        let all = a.pieces.borrow();
        all.iter().find(|p| p.1.hwnd == hwnd).map(|p| *p.0)
    })
}

pub(super) fn class() -> *const u16 {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    NAME.get_or_init(|| register("threers-frame", frame_procedure, CS_DBLCLKS))
        .as_ptr()
}
fn piece_class() -> *const u16 {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    NAME.get_or_init(|| register("threers-piece", piece_procedure, CS_DROPSHADOW))
        .as_ptr()
}
fn plain_piece_class() -> *const u16 {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    NAME.get_or_init(|| register("threers-layer", piece_procedure, 0))
        .as_ptr()
}

fn open_piece(spot: Spot, [x, y, w, h]: [i32; 4], more: u32, owner: HWND) -> Option<HWND> {
    let class = match spot {
        Spot::Alert(_) => piece_class(),
        _ => plain_piece_class(),
    };
    // SAFETY: a new window of this thread, with the arguments asked for.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | more,
            class,
            wide(&desktop::app::name()).as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            owner,
            null_mut(),
            null_mut(),
            null(),
        )
    };
    if hwnd.is_null() {
        return None;
    }
    let p = Piece {
        hwnd,
        // SAFETY: four numbers.
        at: unsafe { zeroed() },
        canvas: None,
    };
    APP.with(|a| a.pieces.borrow_mut().insert(spot, p));
    Some(hwnd)
}

fn rect_of(hwnd: HWND) -> RECT {
    // SAFETY: a rectangle of ours.
    unsafe {
        let mut r: RECT = zeroed();
        GetWindowRect(hwnd, &mut r);
        r
    }
}

fn corner(hwnd: HWND) -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: a point of ours.
    unsafe { ClientToScreen(hwnd, &mut p) };
    (p.x, p.y)
}

/// Where a surface is on the desktop, and the outer window it is of.
fn origin(spot: Spot) -> Option<((i32, i32), HWND)> {
    let piece = |s: Spot| {
        APP.with(|a| {
            a.pieces
                .borrow()
                .get(&s)
                .map(|p| (p.hwnd, p.at.left, p.at.top))
        })
    };
    match spot {
        Spot::Contents(id) => win(id).map(|w| (corner(w.hwnd), w.outer)),
        Spot::Part(id, _) => {
            let w = win(id)?;
            let (h, x, y) = piece(spot)?;
            if h.is_null() {
                let c = corner(w.outer);
                Some(((c.0 + x, c.1 + y), w.outer))
            } else {
                Some((corner(h), w.outer))
            }
        }
        Spot::Popup(_) | Spot::Alert(_) => {
            let (h, ..) = piece(spot)?;
            // SAFETY: a window of this thread.
            Some((corner(h), unsafe { GetWindow(h, GW_OWNER) }))
        }
    }
}

// Frames.

/// Whether its title bar has more than Windows' own can.
pub(super) fn own_bar(l: &Looks) -> bool {
    let d = Looks::default();
    let beside = |e: StripEdge| matches!(e, StripEdge::Leading | StripEdge::Trailing);
    l.toolbar.is_some()
        || l.strips.iter().any(|s| beside(s.edge))
        || l.title_bar != d.title_bar
        || l.buttons != d.buttons
        || !l.subtitle.is_empty()
        || l.edited
        || l.document_icon.is_some()
}

/// A new window's frame, and what it takes around the contents.
pub(super) fn add(id: u64, a: &WindowAttributes, own_bar: bool) -> Insets {
    with_stage(|s| {
        let how = (own_bar, a.decorations);
        s.add(id, a.looks.clone(), &a.title, how, a.resizable);
        s.frame(id).map_or((0, 0, 0, 0), |f| f.insets())
    })
}
pub(super) fn remove(id: u64) {
    staged(|s| s.remove(id));
}

fn lay_out(id: u64) {
    let Some(w) = win(id) else { return };
    if w.outer == w.hwnd {
        return;
    }
    if let Some(i) = with_stage(|s| s.frame(id).map(|f| f.insets())) {
        w.insets.set(i);
    }
    arrange(&w);
}

/// Puts a frame's parts around its contents.
pub(super) fn arrange(w: &Win) {
    let id = w.state.id.0;
    let k = w.state.now().scale;
    let outer = client_size(w.outer);
    // SAFETY: windows of this thread, for them all.
    if outer.width == 0 || unsafe { IsIconic(w.outer) } != 0 {
        return;
    }
    let n = |v: i32| (f64::from(v) * k).round() as i32;
    let (l, t, r, b) = w.insets.get();
    let inner = (
        (outer.width as i32 - n(l) - n(r)).max(1),
        (outer.height as i32 - n(t) - n(b)).max(1),
    );
    let quiet = SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe {
        let how = quiet | SWP_NOCOPYBITS;
        SetWindowPos(w.hwnd, null_mut(), n(l), n(t), inner.0, inner.1, how);
    }
    let (parts, over): (Vec<(Slot, Area)>, bool) = with_stage(|s| {
        let Some(f) = s.frame(id) else {
            return (Vec::new(), false);
        };
        let logical = |v: i32| (f64::from(v) / k).round() as i32;
        f.place((logical(inner.0), logical(inner.1)), k);
        (f.parts.iter().map(|p| (p.slot, p.at)).collect(), f.over())
    });
    let gone: Vec<Spot> = APP.with(|a| {
        let all = a.pieces.borrow();
        let old = all.keys().filter(|s| {
            matches!(s, Spot::Part(of, slot) if *of == id && !parts.iter().any(|p| p.0 == *slot))
        });
        old.copied().collect()
    });
    gone.into_iter().for_each(drop_piece);
    for (slot, at) in parts {
        let spot = Spot::Part(id, slot);
        // Each edge rounded by itself: neighbours touch.
        let e = |v: f64| (v * k).round() as i32;
        let (x, y) = (at.x + f64::from(l), at.y + f64::from(t));
        let at = RECT {
            left: e(x),
            top: e(y),
            right: e(x + at.width),
            bottom: e(y + at.height),
        };
        let above = over && slot == Slot::Header;
        let old = APP.with(|a| a.pieces.borrow().get(&spot).map(|p| p.hwnd));
        if old.is_some_and(|h| h.is_null() == above) {
            drop_piece(spot);
        }
        if above && old.is_none_or(|h| h.is_null()) {
            let (wide, high) = (at.right - at.left, at.bottom - at.top);
            let more = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            open_piece(spot, [0, 0, wide, high], more, w.outer);
        }
        APP.with(|a| {
            let mut all = a.pieces.borrow_mut();
            let p = all.entry(spot).or_insert(Piece {
                hwnd: null_mut(),
                at,
                canvas: None,
            });
            p.at = at;
        });
        paint(spot);
    }
    follow(w);
    w.state
        .resized(PhysicalSize::new(inner.0 as u32, inner.1 as u32));
    with_stage(|s| s.tell_reader(id));
    read_out(w);
}

/// A bar that is over the contents goes with its window.
fn follow(w: &Win) {
    let spot = Spot::Part(w.state.id.0, Slot::Header);
    let bar = APP.with(|a| {
        let all = a.pieces.borrow();
        all.get(&spot)
            .filter(|p| !p.hwnd.is_null())
            .map(|p| (p.hwnd, p.at))
    });
    let Some((hwnd, at)) = bar else { return };
    let (x, y) = corner(w.outer);
    // SAFETY: windows of this thread.
    unsafe {
        let shown = IsWindowVisible(w.outer) != 0 && IsIconic(w.outer) == 0;
        let show = if shown {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
        let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | show;
        SetWindowPos(hwnd, null_mut(), x + at.left, y + at.top, 0, 0, how);
    }
}

/// Another density, on another display.
pub(super) fn rescaled(w: &Win) {
    staged(|s| s.change(w.state.id.0, |_| {}));
}

/// The window has the keys, or no longer.
pub(super) fn active(w: &Win, on: bool) {
    let id = w.state.id.0;
    if on {
        APP.with(|a| a.last.set(id));
    } else {
        staged(|s| s.close(0));
    }
    staged(|s| s.change(id, |f| f.active = on));
    read_out(w);
    if !on && APP.with(|a| a.bubbles.borrow().contains(&id)) {
        end_bubble(id);
    }
}

/// How far from the top of a window with no frame there it is resized by.
fn grip(w: &Win) -> i32 {
    let now = w.state.now();
    // SAFETY: a window of this thread.
    let fixed = unsafe { GetWindowLongPtrW(w.outer, GWL_STYLE) } as u32 & WS_THICKFRAME == 0;
    if fixed || now.maximized || now.fullscreen {
        0
    } else {
        (5.0 * now.scale).round() as i32
    }
}

/// The edge of a window without a frame that a place on the desktop is at, to
/// resize it by.
pub(super) fn edge(w: &Win, lp: LPARAM) -> Option<u32> {
    let (g, (x, y), r) = (grip(w), point(lp), rect_of(w.outer));
    let side = |v: i32, from: i32, to: i32, g: i32| match v {
        v if v < from + g => 0,
        v if v >= to - g => 2,
        _ => 1,
    };
    let at = |g| (side(x, r.left, r.right, g), side(y, r.top, r.bottom, g));
    if g == 0 || at(g) == (1, 1) {
        return None;
    }
    // Near a corner it is the corner.
    Some(match at(2 * g) {
        (0, 0) => HTTOPLEFT,
        (2, 0) => HTTOPRIGHT,
        (0, 2) => HTBOTTOMLEFT,
        (2, 2) => HTBOTTOMRIGHT,
        (0, _) => HTLEFT,
        (2, _) => HTRIGHT,
        (_, 0) => HTTOP,
        _ => HTBOTTOM,
    })
}

/// Whether a place on the desktop is on it, over the contents.
pub(super) fn top_edge(w: &Win, lp: LPARAM) -> bool {
    w.own_bar && point(lp).1 - corner(w.outer).1 < grip(w)
}

fn part_at(w: &Win, x: i32, y: i32) -> Option<(Spot, f64, f64)> {
    let (id, k) = (w.state.id.0, w.state.now().scale);
    APP.with(|a| {
        let all = a.pieces.borrow();
        let inside = |r: &RECT| x >= r.left && y >= r.top && x < r.right && y < r.bottom;
        // Where it was pressed, until it is let go.
        let held = a
            .down
            .get()
            .filter(|s| matches!(s, Spot::Part(of, _) if *of == id));
        let (spot, p) = match held {
            Some(s) => all.get_key_value(&s)?,
            None => all.iter().find(|(s, p)| {
                matches!(s, Spot::Part(of, _) if *of == id) && p.hwnd.is_null() && inside(&p.at)
            })?,
        };
        let at = |v: i32, from: i32| f64::from(v - from) / k;
        Some((*spot, at(x, p.at.left), at(y, p.at.top)))
    })
}

unsafe extern "system" fn frame_procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the window is this thread's, and the message as Windows gave it.
    unsafe {
        let id = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u64;
        if let Some(w) = win(id)
            && let Some(r) = frame_message(&w, msg, wp, lp)
        {
            return r;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

unsafe fn frame_message(w: &Win, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let hwnd = w.outer;
    let here = |lp: LPARAM| {
        let (x, y) = point(lp);
        part_at(w, x, y)
    };
    // SAFETY: as in `message`.
    unsafe {
        match msg {
            WM_NCCALCSIZE if w.own_bar && wp != 0 && w.before.get().is_none() => {
                let r = &mut *(lp as *mut RECT);
                let top = r.top;
                DefWindowProcW(hwnd, msg, wp, lp);
                r.top = top;
                if IsZoomed(hwnd) != 0 {
                    // It is larger than the display by its borders.
                    let dpi = GetDpiForWindow(hwnd);
                    r.top += GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                        + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                }
            }
            WM_NCHITTEST if w.own_bar => {
                let d = DefWindowProcW(hwnd, msg, wp, lp);
                if d != HTCLIENT as LRESULT {
                    return Some(d);
                }
                return Some(hit(w, lp) as LRESULT);
            }
            WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_NCLBUTTONDBLCLK
                if wp == HTMAXBUTTON as WPARAM =>
            {
                let (x, y) = point(lp);
                let c = corner(hwnd);
                let (spot, x, y) = part_at(w, x - c.0, y - c.1)?;
                if msg == WM_NCMOUSEMOVE {
                    hover(hwnd, spot, TME_LEAVE | TME_NONCLIENT);
                    staged(|s| s.moved(spot, x, y));
                } else {
                    staged(|s| s.button(spot, x, y, msg != WM_NCLBUTTONUP));
                }
            }
            WM_NCMOUSELEAVE => {
                left();
                return None;
            }
            WM_NCRBUTTONUP if w.own_bar && wp as u32 == HTCAPTION => {
                let (x, y) = point(lp);
                system_menu(w, x, y);
            }
            // Alt and the space bar.
            WM_SYSCOMMAND if w.own_bar && wp as u32 & 0xfff0 == SC_KEYMENU && lp == 0x20 => {
                let (x, y) = corner(hwnd);
                system_menu(w, x, y);
            }
            WM_PAINT => {
                let mut p: PAINTSTRUCT = zeroed();
                let dc = BeginPaint(hwnd, &mut p);
                blit(w.state.id.0, dc);
                EndPaint(hwnd, &p);
            }
            WM_ERASEBKGND => return Some(1),
            WM_SETFOCUS => {
                SetFocus(w.hwnd);
            }
            WM_SHOWWINDOW | WM_WINDOWPOSCHANGED => {
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                follow(w);
                return Some(r);
            }
            WM_SETCURSOR if (lp as u16) as u32 == HTCLIENT => {
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                ScreenToClient(hwnd, &mut p);
                let (spot, x, _) = part_at(w, p.x, p.y)?;
                set_cursor(spot, x);
                return Some(1);
            }
            WM_MOUSEMOVE => {
                if let Some((spot, x, y)) = here(lp) {
                    hover(hwnd, spot, TME_LEAVE);
                    staged(|s| s.moved(spot, x, y));
                } else {
                    left();
                }
            }
            WM_MOUSELEAVE => left(),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (spot, x, y) = here(lp)?;
                SetCapture(hwnd);
                APP.with(|a| a.down.set(Some(spot)));
                staged(|s| s.button(spot, x, y, true));
                input_method(w);
                // The pointer goes on into a menu that has opened.
                if with_stage(|s| s.has_popups()) {
                    APP.with(|a| a.down.set(None));
                    ReleaseCapture();
                }
            }
            WM_LBUTTONUP => {
                let at = here(lp);
                APP.with(|a| a.down.set(None));
                ReleaseCapture();
                if let Some((spot, x, y)) = at {
                    staged(|s| s.button(spot, x, y, false));
                }
            }
            WM_CAPTURECHANGED => APP.with(|a| a.down.set(None)),
            WM_RBUTTONDOWN | WM_MBUTTONDOWN => staged(|s| s.close(0)),
            WM_MOUSEWHEEL => {
                let (x, y) = point(lp);
                let c = corner(hwnd);
                let (spot, ..) = part_at(w, x - c.0, y - c.1)?;
                let n = f64::from((wp >> 16) as u16 as i16) / f64::from(WHEEL_DELTA);
                staged(|s| s.scrolled(spot, -n * 40.0));
            }
            WM_GETOBJECT | WM_CLOSE | WM_DESTROY | WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE
            | WM_TIMER | WM_SIZE | WM_MOVE | WM_GETMINMAXINFO | WM_SIZING
            | WM_WINDOWPOSCHANGING | WM_ACTIVATE | WM_QUERYENDSESSION | WM_DPICHANGED
            | WM_SETTINGCHANGE | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                return message(w, hwnd, msg, wp, lp);
            }
            WM_NCCALCSIZE | WM_NCHITTEST | WM_NCPAINT | WM_NCACTIVATE if bare(w) => {
                return message(w, hwnd, msg, wp, lp)
            }
            _ if msg == desktop::taskbar::button_made() => desktop::taskbar::new_window(hwnd),
            _ => return None,
        }
    }
    Some(0)
}

/// Windows' own menu for a window, which one without its buttons has not.
fn system_menu(w: &Win, x: i32, y: i32) {
    let hwnd = w.outer;
    // SAFETY: a window of this thread, and a menu that is its own.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, style | WS_SYSMENU as isize);
        let m = GetSystemMenu(hwnd, 0);
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        let (big, style) = (IsZoomed(hwnd) != 0, style as u32);
        let sized = style & WS_THICKFRAME != 0;
        for (what, on) in [
            (SC_RESTORE, big),
            (SC_MOVE, !big),
            (SC_SIZE, !big && sized),
            (SC_MINIMIZE, style & WS_MINIMIZEBOX != 0),
            (SC_MAXIMIZE, !big && style & WS_MAXIMIZEBOX != 0),
        ] {
            EnableMenuItem(m, what, if on { MF_ENABLED } else { MF_GRAYED });
        }
        SetMenuDefaultItem(m, SC_CLOSE, 0);
        let what = TrackPopupMenuEx(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, hwnd, null());
        if what != 0 {
            PostMessageW(hwnd, WM_SYSCOMMAND, what as WPARAM, 0);
        }
    }
}

/// What of a frame is at a place, where the title bar is drawn here.
fn hit(w: &Win, lp: LPARAM) -> u32 {
    let (x, y) = point(lp);
    let c = corner(w.outer);
    let (x, y) = (x - c.0, y - c.1);
    let g = grip(w);
    if y < g {
        let wide = client_size(w.outer).width as i32;
        return match x {
            x if x < 2 * g => HTTOPLEFT,
            x if x >= wide - 2 * g => HTTOPRIGHT,
            _ => HTTOP,
        };
    }
    let Some((spot @ Spot::Part(_, Slot::Header), x, y)) = part_at(w, x, y) else {
        return HTCLIENT;
    };
    with_stage(|s| {
        // A press there is to put the menu away.
        if s.has_popups() {
            return HTCLIENT;
        }
        match s.ui(spot) {
            // Windows shows where the window could go, over this one.
            Some(u) if u.window_button(x, y) == Some(Act::Zoom) => HTMAXBUTTON,
            Some(u) if u.blank(x, y) => HTCAPTION,
            _ => HTCLIENT,
        }
    })
}

/// Hears of the pointer leaving, and lets go of the part it was on before.
fn hover(hwnd: HWND, spot: Spot, how: u32) {
    let was = APP.with(|a| a.hot.replace(Some(spot)));
    if was == Some(spot) {
        return;
    }
    if let Some(was) = was {
        staged(|s| s.left(was));
    }
    let mut t = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: how,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: a structure that says its own size.
    unsafe { TrackMouseEvent(&mut t) };
}
fn left() {
    if let Some(was) = APP.with(|a| a.hot.take()) {
        staged(|s| s.left(was));
    }
}

fn set_cursor(spot: Spot, x: f64) {
    let name = match with_stage(|s| s.cursor(spot, x)) {
        CursorIcon::ColResize => IDC_SIZEWE,
        CursorIcon::Text => IDC_IBEAM,
        _ => IDC_ARROW,
    };
    // SAFETY: a cursor every Windows has.
    unsafe { SetCursor(LoadCursorW(null_mut(), name)) };
}

fn blit(id: u64, dc: HDC) {
    APP.with(|a| {
        for (spot, p) in a.pieces.borrow().iter() {
            let Spot::Part(of, _) = spot else { continue };
            let (true, Some(c)) = (*of == id && p.hwnd.is_null(), &p.canvas) else {
                continue;
            };
            let (w, h) = (c.width as i32, c.height as i32);
            // SAFETY: two contexts of this thread, and a bitmap of this size.
            unsafe { BitBlt(dc, p.at.left, p.at.top, w, h, c.dc(), 0, 0, SRCCOPY) };
        }
    });
}

fn do_act(id: u64, act: Act) {
    let Some(w) = win(id) else { return };
    let command = match act {
        Act::Close => return dispatch::window(w.state.id, WindowEvent::CloseRequested),
        Act::Minimize => Command::Minimized(true),
        Act::Zoom => Command::Maximized(!w.state.now().maximized),
        Act::Move => {
            // SAFETY: a window of this thread.
            unsafe {
                ReleaseCapture();
                take_hold(w.outer);
            }
            return;
        }
        Act::Sidebar | Act::Inspector => return,
    };
    let _ = obey(&w, command);
}

// Menus and alerts.

/// The display a place is on, and what its taskbar leaves of it.
pub(super) fn screen_at(x: i32, y: i32) -> (HMONITOR, MONITORINFO) {
    // SAFETY: a structure that says its own size.
    unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut i: MONITORINFO = zeroed();
        i.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut i);
        (m, i)
    }
}

fn open_popup(depth: usize, over: Spot, under: Area, size: (f64, f64), beside: bool) {
    let Some(((px, py), owner)) = origin(over) else {
        return;
    };
    let spot = Spot::Popup(depth);
    let k = with_stage(|s| s.ui(spot).map_or(1.0, |u| u.scale));
    let n = |v: f64| (v * k).round() as i32;
    let (ux, uy, uw, uh) = (n(under.x), n(under.y), n(under.width), n(under.height));
    let (w, h, e) = (n(size.0), n(size.1), n(POPUP_EDGE));
    let (mut x, mut y) = if beside {
        (px + ux + uw - e, py + uy - e)
    } else {
        (px + ux - e, py + uy + uh - e)
    };
    // On the display it is on, or the other way.
    let m = screen_at(px + ux, py + uy).1.rcWork;
    if x + w - e > m.right {
        x = if beside {
            px + ux - w + e
        } else {
            m.right - w + e
        };
    }
    if y + h - e > m.bottom {
        y = if beside {
            m.bottom - h + e
        } else {
            py + uy - h + e
        };
    }
    (x, y) = (x.max(m.left - e), y.max(m.top - e));
    let more = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
    if let Some(hwnd) = open_piece(spot, [x, y, w, h], more, owner) {
        paint(spot);
        // SAFETY: a window of this thread.
        unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    }
}

fn open_alert(id: u64, over: Option<u64>, size: (f64, f64)) {
    let spot = Spot::Alert(id);
    let over = over.and_then(win);
    let (area, k) = match &over {
        Some(w) => (rect_of(w.outer), w.state.now().scale),
        None => {
            let (m, i) = screen_at(0, 0);
            (i.rcWork, scale_of(m))
        }
    };
    with_stage(|s| s.rescale(spot, k));
    let (w, h) = ((size.0 * k).round() as i32, (size.1 * k).round() as i32);
    let x = area.left + (area.right - area.left - w) / 2;
    let y = area.top + (area.bottom - area.top - h) / 3;
    let m = screen_at(x + w / 2, y + h / 2).1.rcWork;
    let (x, y) = (x.max(m.left), y.max(m.top));
    let owner = over.as_ref().map_or(null_mut(), |w| w.outer);
    let more = if over.is_some() { 0 } else { WS_EX_APPWINDOW };
    let Some(hwnd) = open_piece(spot, [x, y, w, h], more, owner) else {
        return;
    };
    paint(spot);
    enable();
    // SAFETY: a window of this thread.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
    }
}

/// A window an alert is over takes nothing until it is answered.
fn enable() {
    for w in wins() {
        let free = with_stage(|s| s.blocked(w.state.id.0).is_none());
        // SAFETY: a window of this thread.
        unsafe { EnableWindow(w.outer, i32::from(free)) };
    }
}

fn close_alert(id: u64) {
    // Before it goes, or another program comes to the front.
    enable();
    let back = origin(Spot::Alert(id))
        .map(|o| o.1)
        .filter(|o| !o.is_null());
    let back = back.or_else(|| focused().and_then(win).map(|w| w.outer));
    drop_piece(Spot::Alert(id));
    if let Some(w) = back {
        // SAFETY: a window of this thread.
        unsafe { SetForegroundWindow(w) };
    }
}

unsafe extern "system" fn piece_procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the window is this thread's, and the message as Windows gave it.
    unsafe {
        if let Some(spot) = spot_of(hwnd)
            && let Some(r) = piece_message(hwnd, spot, msg, wp, lp)
        {
            return r;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

unsafe fn piece_message(
    hwnd: HWND,
    spot: Spot,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> Option<LRESULT> {
    let k = with_stage(|s| s.ui(spot).map_or(1.0, |u| u.scale));
    let at = |(x, y): (i32, i32)| (f64::from(x) / k, f64::from(y) / k);
    let alert = match spot {
        Spot::Alert(id) => Some(id),
        _ => None,
    };
    let of = match spot {
        Spot::Part(id, _) => win(id),
        _ => None,
    };
    // SAFETY: as in `message`.
    unsafe {
        match msg {
            WM_MOUSEACTIVATE if alert.is_none() => {
                if let Some(w) = of {
                    SetForegroundWindow(w.outer);
                }
                return Some(MA_NOACTIVATE as LRESULT);
            }
            WM_NCHITTEST => {
                if of.is_some_and(|w| top_edge(&w, lp)) {
                    return Some(HTTRANSPARENT as LRESULT);
                }
                let (c, p) = (corner(hwnd), point(lp));
                let (x, y) = at((p.0 - c.0, p.1 - c.1));
                let blank = with_stage(|s| s.ui(spot).is_some_and(|u| u.blank(x, y)));
                let hold = alert.is_some() && blank;
                return Some(if hold { HTCAPTION } else { HTCLIENT } as LRESULT);
            }
            WM_SETCURSOR if (lp as u16) as u32 == HTCLIENT => {
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                ScreenToClient(hwnd, &mut p);
                set_cursor(spot, f64::from(p.x) / k);
                return Some(1);
            }
            WM_MOUSEMOVE => {
                let (x, y) = at(point(lp));
                hover(hwnd, spot, TME_LEAVE);
                staged(|s| s.moved(spot, x, y));
            }
            WM_MOUSELEAVE => left(),
            WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let (x, y) = at(point(lp));
                let down = msg == WM_LBUTTONDOWN;
                if down {
                    SetCapture(hwnd);
                } else {
                    ReleaseCapture();
                }
                staged(|s| s.button(spot, x, y, down));
                if let Some(w) = of {
                    input_method(&w);
                }
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN => staged(|s| s.close(0)),
            WM_MOUSEWHEEL => {
                let n = f64::from((wp >> 16) as u16 as i16) / f64::from(WHEEL_DELTA);
                staged(|s| s.scrolled(spot, -n * 40.0));
            }
            WM_CLOSE => staged(|s| alert.map_or_else(Vec::new, |id| s.give_up(id))),
            WM_ACTIVATE if wp as u16 == 0 => {
                staged(|s| s.close(0));
                return None;
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP if alert.is_some() => {
                let e = APP.with(|a| read_key(hwnd, &a.held, msg, wp, lp));
                let e = match e {
                    Ok(e) => e,
                    Err(r) => return r,
                };
                let held = held_now();
                staged(|s| s.key(None, alert, &e, held).unwrap_or_default());
                // Alt+F4 is as Escape.
                return (msg != WM_SYSKEYDOWN).then_some(0);
            }
            WM_CHAR => {
                let c = char::from_u32(wp as u32).filter(|c| !c.is_control())?;
                staged(|s| s.put(None, alert, &c.to_string()));
            }
            _ => return None,
        }
    }
    Some(0)
}

// Keys.

pub(super) fn types(w: &Win) -> bool {
    with_stage(|s| s.types(w.state.id.0))
}

/// Whether the key was for a menu or a field, and not the program.
pub(super) fn key(w: &Win, e: &KeyEvent) -> bool {
    let id = w.state.id.0;
    dispatch::hold(|| {
        let asks = with_stage(|s| {
            let alert = s.blocked(id);
            s.key(Some(id), alert, e, held_now())
        });
        let taken = asks.is_some();
        do_asks(asks.unwrap_or_default());
        taken
    })
}

/// The same for text that is no key's.
pub(super) fn put(w: &Win, text: &str) -> bool {
    let to = types(w);
    if to {
        staged(|s| s.put(Some(w.state.id.0), None, text));
    }
    to
}

/// Whether a press on the contents was only for a menu to go.
pub(super) fn pressed_contents(w: &Win) -> bool {
    let id = w.state.id.0;
    let only = dispatch::hold(|| {
        let (only, asks) = with_stage(|s| s.pressed_contents(id));
        do_asks(asks);
        only
    });
    input_method(w);
    only
}

/// On while the program, or a field of a bar, is being typed in.
pub(super) fn input_method(w: &Win) {
    let how = if w.ime.get() || types(w) {
        IACE_DEFAULT
    } else {
        IACE_CHILDREN
    };
    // SAFETY: a window of this thread.
    unsafe { ImmAssociateContextEx(w.hwnd, null_mut(), how) };
}

// Looks.

/// What it is besides its style.
pub(super) fn extended(l: &Looks) -> u32 {
    let mut all = match l.kind {
        Kind::Window => WS_EX_APPWINDOW,
        Kind::NonActivating => WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        _ => WS_EX_TOOLWINDOW,
    };
    if matches!(
        l.level,
        Level::Floating | Level::Status | Level::ScreenSaver
    ) {
        all |= WS_EX_TOPMOST;
    }
    if l.opacity < 1.0 || l.click_through {
        all |= WS_EX_LAYERED;
    }
    if l.click_through {
        all |= WS_EX_TRANSPARENT;
    }
    all
}

/// Whether Windows blurs what is behind it.
pub(super) fn blurred(l: &Looks) -> bool {
    desktop::blurs()
        && matches!(
            l.backdrop,
            Some(Backdrop::Material(_) | Backdrop::Glass { .. })
        )
}

fn attribute(hwnd: HWND, which: i32, value: i32) {
    // SAFETY: a number, of its size. A Windows without it says no.
    unsafe {
        let size = size_of::<i32>() as u32;
        DwmSetWindowAttribute(hwnd, which as _, (&raw const value).cast(), size);
    }
}
const CORNERS: i32 = 33;
const MATERIAL: i32 = 38;

pub(super) fn set_looks(w: &Win, l: Looks) -> Result<(), Error> {
    if w.looks.borrow().kind != l.kind {
        return Err(Error::new("a window's kind is chosen when it opens"));
    }
    let id = w.state.id.0;
    apply_looks(w, &l, false);
    let theme = l.theme.unwrap_or_else(system_theme);
    dark_frame(w.outer, theme);
    w.state.themed(theme);
    staged(|s| s.set_looks(id, l));
    Ok(())
}

pub(super) fn apply_looks(w: &Win, l: &Looks, new: bool) {
    let o = w.outer;
    // SAFETY: a window of this thread, and structures of ours.
    unsafe {
        if !new {
            let old = GetWindowLongPtrW(o, GWL_EXSTYLE) as u32;
            let ours = WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let wanted = old & !ours | extended(l) & ours;
            if wanted != old {
                SetWindowLongPtrW(o, GWL_EXSTYLE, wanted as _);
            }
        }
        let was = w.looks.borrow().level;
        if !new && was != l.level || l.level != Level::Normal {
            let to = match l.level {
                Level::Desktop => HWND_BOTTOM,
                Level::Normal => HWND_NOTOPMOST,
                _ => HWND_TOPMOST,
            };
            let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            SetWindowPos(o, to, 0, 0, 0, 0, how);
        }
        let hidden = if l.hidden_from_capture {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        if !new || l.hidden_from_capture {
            SetWindowDisplayAffinity(o, hidden);
        }
        let blur = blurred(l);
        let material = match l.backdrop {
            _ if !blur => 1,
            Some(Backdrop::Material(m)) => match m {
                Material::TitleBar | Material::HeaderView | Material::Sidebar => 4,
                Material::Selection
                | Material::Menu
                | Material::Popover
                | Material::Hud
                | Material::ToolTip => 3,
                _ => 2,
            },
            _ => 3,
        };
        if blur || !new {
            attribute(o, MATERIAL, material);
            let m = if blur { -1 } else { 0 };
            let all = MARGINS {
                cxLeftWidth: m,
                cxRightWidth: m,
                cyTopHeight: m,
                cyBottomHeight: m,
            };
            DwmExtendFrameIntoClientArea(o, &all);
            if !blur && w.state.now().transparent {
                super::see_through(o);
            }
        }
    }
    *w.looks.borrow_mut() = l.clone();
    set_opacity(w, l.opacity);
    cut(w);
    w.state
        .redraw
        .store(true, std::sync::atomic::Ordering::Release);
}

fn set_opacity(w: &Win, opacity: f64) {
    let a = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    // SAFETY: a window of this thread.
    unsafe {
        let old = GetWindowLongPtrW(w.outer, GWL_EXSTYLE) as u32;
        if old & WS_EX_LAYERED == 0 {
            if a == 255 {
                return;
            }
            SetWindowLongPtrW(w.outer, GWL_EXSTYLE, (old | WS_EX_LAYERED) as _);
        }
        if a == 255 && !w.looks.borrow().click_through {
            // For the blur to come back, which one that is layered has not.
            SetWindowLongPtrW(w.outer, GWL_EXSTYLE, (old & !WS_EX_LAYERED) as _);
            InvalidateRect(w.outer, null(), 0);
        } else {
            const NO_COLOR: COLORREF = 0;
            SetLayeredWindowAttributes(w.outer, NO_COLOR, a, LWA_ALPHA);
        }
        InvalidateRect(w.hwnd, null(), 0);
    }
    // A bar over the contents is a window of its own.
    APP.with(|all| {
        let all = all.pieces.borrow();
        let p = all.get(&Spot::Part(w.state.id.0, Slot::Header));
        if let Some(Piece {
            hwnd,
            canvas: Some(c),
            ..
        }) = p
            && !hwnd.is_null()
        {
            layer(*hwnd, c, opacity);
        }
    });
}

/// What is below the program's picture, for it to be see-through over: the
/// looks' colour, or nothing. Where Windows has no blur to put there, as in a
/// window that is faded, a plain one.
pub(super) fn ground(w: &Win) {
    let l = w.looks.borrow();
    let faded = l.opacity < 1.0;
    let clear = w.state.now().transparent;
    let c = match l.backdrop {
        Some(Backdrop::Color(c)) => c,
        Some(Backdrop::Clear) | None if clear => [0.0; 4],
        Some(Backdrop::Clear) | None => return,
        _ if blurred(&l) && !faded => [0.0; 4],
        _ => {
            let dark = l.theme.or_else(desktop::theme) == Some(Theme::Dark);
            let v = if dark { 0.125 } else { 0.95 };
            [v, v, v, 1.0]
        }
    };
    let a = c[3].clamp(0.0, 1.0);
    let n = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0).round() as u32;
    let pixel = ((a * 255.0).round() as u32) << 24 | n(c[0]) << 16 | n(c[1]) << 8 | n(c[2]);
    let size = client_size(w.hwnd);
    let (width, height) = (size.width as i32, size.height as i32);
    // SAFETY: a window of this thread, and a picture of the one pixel said.
    unsafe {
        let mut of: BITMAPINFO = zeroed();
        of.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        of.bmiHeader.biWidth = 1;
        of.bmiHeader.biHeight = 1;
        of.bmiHeader.biPlanes = 1;
        of.bmiHeader.biBitCount = 32;
        let dc = GetDC(w.hwnd);
        // As `FillRect`, but with its alpha.
        StretchDIBits(
            dc,
            0,
            0,
            width,
            height,
            0,
            0,
            1,
            1,
            (&raw const pixel).cast(),
            &of,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        ReleaseDC(w.hwnd, dc);
    }
}

/// Cuts the window to its shape.
pub(super) fn cut(w: &Win) {
    let l = w.looks.borrow();
    let r = rect_of(w.outer);
    let size = (f64::from(r.right - r.left), f64::from(r.bottom - r.top));
    let radius = l.corner_radius * w.state.now().scale;
    // Windows 11 rounds them itself, smoothly and with a shadow, by this much.
    let own = desktop::build() >= 22000 && l.corner_radius <= 10.0;
    if l.corner_radius > 0.0 && l.shape.is_none() && own {
        attribute(w.outer, CORNERS, if l.corner_radius > 5.0 { 2 } else { 3 });
    }
    let shape = l.shape.clone().or_else(|| {
        (l.corner_radius > 0.0 && !own)
            .then(|| Shape::rounded((radius / size.0).min(0.5), (radius / size.1).min(0.5)))
    });
    if shape.is_none() && !w.cut.get() {
        return;
    }
    w.cut.set(shape.is_some());
    // SAFETY: points of ours; the region is the window's from then on.
    unsafe {
        let region = shape.map_or(null_mut(), |s| {
            let p = s.outline().into_iter().map(|p| POINT {
                x: (p.0 * size.0).round() as i32,
                y: (p.1 * size.1).round() as i32,
            });
            let p: Vec<POINT> = p.collect();
            CreatePolygonRgn(p.as_ptr(), p.len() as i32, WINDING)
        });
        SetWindowRgn(w.outer, region, 1);
    }
}

/// Holds a window that is being resized to what its looks say. Whether they
/// say anything.
pub(super) fn held_to(w: &Win, edge: u32, r: &mut RECT) -> bool {
    let (ratio, step) = {
        let l = w.looks.borrow();
        (l.aspect_ratio, l.resize_step)
    };
    if ratio.is_none() && step.is_none() {
        return false;
    }
    let (ex, ey) = whole(w, PhysicalSize::new(0, 0));
    let (mut x, mut y) = (
        f64::from(r.right - r.left - ex),
        f64::from(r.bottom - r.top - ey),
    );
    if let Some(s) = step {
        let k = w.state.now().scale;
        let to = |v: f64, by: f64| {
            if by > 0.0 {
                (v / by).round().max(1.0) * by
            } else {
                v
            }
        };
        (x, y) = (to(x, s.width * k), to(y, s.height * k));
    }
    if let Some((a, b)) = ratio.filter(|r| r.0 > 0.0 && r.1 > 0.0) {
        if matches!(edge, WMSZ_TOP | WMSZ_BOTTOM) {
            x = y * a / b;
        } else {
            y = x * b / a;
        }
    }
    let (x, y) = (x.round() as i32 + ex, y.round() as i32 + ey);
    if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
        r.left = r.right - x;
    } else {
        r.right = r.left + x;
    }
    if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
        r.top = r.bottom - y;
    } else {
        r.bottom = r.top + y;
    }
    true
}

// Displays.

pub(super) fn scale_of(m: HMONITOR) -> f64 {
    let (mut x, mut y) = (96, 96);
    // SAFETY: numbers of ours.
    unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    f64::from(x.max(96)) / 96.0
}

fn screens() -> Vec<(HMONITOR, MONITORINFOEXW)> {
    unsafe extern "system" fn one(m: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> i32 {
        // SAFETY: the list given below, and a structure that says its size.
        unsafe {
            let mut i: MONITORINFOEXW = zeroed();
            i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, (&raw mut i).cast()) != 0 {
                (*(all as *mut Vec<(HMONITOR, MONITORINFOEXW)>)).push((m, i));
            }
        }
        1
    }
    let mut all: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();
    // SAFETY: the list outlives the call.
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(one), (&raw mut all) as LPARAM);
    }
    // The one with the taskbar first.
    all.sort_by_key(|(_, i)| i.monitorInfo.dwFlags & 1 == 0);
    all
}

/// `\\.\DISPLAY2` is 2.
fn number(i: &MONITORINFOEXW) -> u32 {
    let name = text(&i.szDevice);
    let n = name.trim_start_matches(|c: char| !c.is_ascii_digit());
    n.parse().unwrap_or(0)
}
fn text(s: &[u16]) -> String {
    let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

pub(crate) fn displays() -> Vec<Display> {
    let one = |(m, i): (HMONITOR, MONITORINFOEXW)| {
        let k = scale_of(m);
        let area = |r: RECT| {
            let n = |v: i32| f64::from(v) / k;
            Area::new(
                n(r.left),
                n(r.top),
                n(r.right - r.left),
                n(r.bottom - r.top),
            )
        };
        // SAFETY: structures that say their own size.
        let (name, hz) = unsafe {
            let mut d: DISPLAY_DEVICEW = zeroed();
            d.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            EnumDisplayDevicesW(i.szDevice.as_ptr(), 0, &mut d, 0);
            let mut mode: DEVMODEW = zeroed();
            mode.dmSize = size_of::<DEVMODEW>() as u16;
            EnumDisplaySettingsW(i.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode);
            (text(&d.DeviceString), mode.dmDisplayFrequency)
        };
        Display {
            id: number(&i),
            name,
            area: area(i.monitorInfo.rcMonitor),
            free: area(i.monitorInfo.rcWork),
            scale: k,
            refresh_rate: if hz > 1 { hz as f32 } else { 0.0 },
            headroom: 1.0,
            beside_notch: None,
        }
    };
    screens().into_iter().map(one).collect()
}

/// Windows has no windows that are tabs of one.
pub(crate) fn tabs(_: WindowId) -> Vec<WindowId> {
    Vec::new()
}

/// The display its looks ask for.
pub(super) fn display_of(w: &Win) -> Option<RECT> {
    let id = w.looks.borrow().display?;
    let all = screens();
    let m = all.iter().find(|m| number(&m.1) == id)?;
    Some(m.1.monitorInfo.rcMonitor)
}
pub(super) fn to_display(w: &Win) {
    let Some(d) = display_of(w) else { return };
    let r = rect_of(w.outer);
    let (ow, oh) = (r.right - r.left, r.bottom - r.top);
    let x = d.left + (d.right - d.left - ow) / 2;
    let y = d.top + (d.bottom - d.top - oh) / 2;
    put_at(w, [x, y, ow, oh].map(f64::from));
}

// Where it is.

/// What of a window is not seen: the borders it is resized by.
fn unseen(w: &Win) -> [f64; 4] {
    let r = rect_of(w.outer);
    // SAFETY: a rectangle of ours, of its size.
    let s = unsafe {
        let mut s: RECT = zeroed();
        let size = size_of::<RECT>() as u32;
        let p = (&raw mut s).cast();
        if DwmGetWindowAttribute(w.outer, DWMWA_EXTENDED_FRAME_BOUNDS as _, p, size) != 0 {
            return [0.0; 4];
        }
        s
    };
    if s.right <= s.left {
        return [0.0; 4];
    }
    [
        s.left - r.left,
        s.top - r.top,
        r.right - s.right,
        r.bottom - s.bottom,
    ]
    .map(f64::from)
}

fn place(w: &Win, place: Place) -> [f64; 4] {
    use Place as P;
    let r = rect_of(w.outer);
    let m = monitor(w.outer).map(|m| m.monitorInfo);
    let (all, free) = m.map_or((r, r), |m| (m.rcMonitor, m.rcWork));
    let of = |r: RECT| [r.left, r.top, r.right - r.left, r.bottom - r.top].map(f64::from);
    let [fx, fy, fw, fh] = of(free);
    let part = |a: f64, b: f64, c: f64, d: f64| [fx + fw * a, fy + fh * b, fw * c, fh * d];
    let third = 1.0 / 3.0;
    let to = match place {
        P::Fill => part(0.0, 0.0, 1.0, 1.0),
        P::Left => part(0.0, 0.0, 0.5, 1.0),
        P::Right => part(0.5, 0.0, 0.5, 1.0),
        P::Top => part(0.0, 0.0, 1.0, 0.5),
        P::Bottom => part(0.0, 0.5, 1.0, 0.5),
        P::TopLeft => part(0.0, 0.0, 0.5, 0.5),
        P::TopRight => part(0.5, 0.0, 0.5, 0.5),
        P::BottomLeft => part(0.0, 0.5, 0.5, 0.5),
        P::BottomRight => part(0.5, 0.5, 0.5, 0.5),
        P::LeftThird => part(0.0, 0.0, third, 1.0),
        P::MiddleThird => part(third, 0.0, third, 1.0),
        P::RightThird => part(2.0 * third, 0.0, third, 1.0),
        P::Cover => of(all),
        P::Center | P::LeftOfNotch | P::RightOfNotch => {
            let [_, _, w, h] = of(r);
            return [fx + (fw - w) / 2.0, fy + (fh - h) / 2.0, w, h];
        }
    };
    let [l, t, r, b] = unseen(w);
    [to[0] - l, to[1] - t, to[2] + l + r, to[3] + t + b]
}

fn put_at(w: &Win, [x, y, width, height]: [f64; 4]) {
    let n = |v: f64| v.round() as i32;
    let how = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let outer = w.outer;
    // SAFETY: a window of this thread.
    unsafe {
        let (w, h) = (n(width).max(1), n(height).max(1));
        SetWindowPos(outer, null_mut(), n(x), n(y), w, h, how);
    }
}

fn go(w: &Win, to: [f64; 4], opacity: Option<f64>, time: Duration) {
    // SAFETY: a window of this thread.
    unsafe {
        if IsZoomed(w.outer) != 0 {
            ShowWindow(w.outer, SW_RESTORE);
        }
    }
    let r = rect_of(w.outer);
    let now = w.looks.borrow().opacity;
    if let Some(o) = opacity {
        w.looks.borrow_mut().opacity = o;
    }
    let m = Moving {
        id: w.state.id.0,
        from: [r.left, r.top, r.right - r.left, r.bottom - r.top].map(f64::from),
        to,
        opacity: opacity.map(|o| (now, o)),
        began: Instant::now(),
        time,
    };
    APP.with(|a| {
        let mut all = a.moving.borrow_mut();
        all.retain(|o| o.id != m.id);
        all.push(m);
    });
    step();
}

/// Each that moves goes a little on.
fn step() {
    let all = APP.with(|a| std::mem::take(&mut *a.moving.borrow_mut()));
    for m in all {
        let Some(w) = win(m.id) else { continue };
        let t = if m.time.is_zero() {
            1.0
        } else {
            (m.began.elapsed().as_secs_f64() / m.time.as_secs_f64()).min(1.0)
        };
        // Slow, fast, slow.
        let e = t * t * (3.0 - 2.0 * t);
        let between = |a: f64, b: f64| a + (b - a) * e;
        if m.from != m.to {
            put_at(&w, std::array::from_fn(|i| between(m.from[i], m.to[i])));
        }
        if let Some((a, b)) = m.opacity {
            set_opacity(&w, between(a, b));
        }
        if t < 1.0 {
            APP.with(|a| a.moving.borrow_mut().push(m));
        }
    }
}

/// When something next moves by itself.
pub(super) fn deadline() -> Option<Instant> {
    let moving = APP.with(|a| !a.moving.borrow().is_empty());
    let soon = moving.then(|| Instant::now() + Duration::from_millis(8));
    [
        with_stage(Stage::deadline),
        soon,
        desktop::taskbar::deadline(),
    ]
    .into_iter()
    .flatten()
    .min()
}
pub(super) fn tick() {
    if with_stage(|s| s.deadline()).is_some() {
        staged(Stage::tick);
    }
    if APP.with(|a| !a.moving.borrow().is_empty()) {
        dispatch::hold(step);
    }
    desktop::taskbar::tick();
}

/// What of a window's the desktop is asked for.
pub(super) fn window_command(c: AppCommand) {
    use AppCommand as C;
    match c {
        C::Place(id, to, time) => {
            if let Some(w) = win(id.0) {
                go(&w, place(&w, to), None, time);
            }
        }
        C::Animate(id, to, time) => {
            let Some(w) = win(id.0) else { return };
            let k = w.state.now().scale;
            let r = rect_of(w.outer);
            let (x, y) = to
                .position
                .map_or((f64::from(r.left), f64::from(r.top)), |p| {
                    (p.x * k, p.y * k)
                });
            let size = to.size.map(|s| whole(&w, s.to_physical(k)));
            let size = size.unwrap_or((r.right - r.left, r.bottom - r.top));
            let to_ = [x, y, f64::from(size.0), f64::from(size.1)];
            go(&w, to_, to.opacity, time);
        }
        C::Attach(parent, child, on) => {
            let Some(c) = win(child.0) else { return };
            let p = win(parent.0).filter(|_| on);
            APP.with(|a| {
                let mut all = a.attached.borrow_mut();
                all.retain(|a| a.1 != child.0);
                if p.is_some() {
                    all.push((parent.0, child.0));
                }
            });
            own(&c, p.as_deref());
        }
        C::Popover(content, over, at, edge) => bubble(content.0, over.0, at, edge),
        C::ClosePopover(id) => end_bubble(id.0),
        C::DragOut(id, items, picture) => drag_out(id, items, picture),
        C::Share(id, items, at) => menu_over(id.0, desktop::payload::share(items), at),
        C::Selection(_) => {}
        C::AddTab(..) | C::Tab(..) => log::debug!("windows are no tabs here"),
        _ => {}
    }
}

fn own(w: &Win, by: Option<&Win>) {
    let by = by.map_or(null_mut(), |p| p.outer);
    // SAFETY: windows of this thread.
    unsafe { SetWindowLongPtrW(w.outer, GWLP_HWNDPARENT, by as _) };
}

fn menu_over(id: u64, lines: Vec<desktop::ui::Line>, at: Area) {
    let Some(w) = win(id) else { return };
    let dark = desktop::theme() == Some(Theme::Dark);
    let k = w.state.now().scale;
    staged(|s| s.popup(Spot::Contents(id), lines, at, k, dark));
}

fn drag_out(id: WindowId, items: Vec<Item>, picture: Option<crate::desktop::Icon>) {
    let Some(w) = win(id.0) else { return };
    // SAFETY: a window of this thread.
    unsafe { ReleaseCapture() };
    w.buttons.set(0);
    dispatch::window(
        id,
        WindowEvent::MouseInput {
            state: crate::event::ElementState::Released,
            button: crate::event::MouseButton::Left,
        },
    );
    let taken = desktop::payload::drag(w.hwnd, items, picture);
    dispatch::send(Event::Desktop(DesktopEvent::DragEnded {
        window_id: id,
        taken,
    }));
}

fn bubble(id: u64, over: u64, at: Area, edge: Edge) {
    let Some(w) = win(id) else { return };
    let k = w.state.now().scale;
    let over = win(over);
    own(&w, over.as_deref());
    let size = client_size(w.hwnd);
    staged(|s| s.change(id, Frame::bare));
    // SAFETY: a window of this thread, for it all.
    unsafe {
        let style = GetWindowLongPtrW(w.outer, GWL_STYLE) as u32;
        let bar = WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        restyle(w.outer, style & !bar | WS_POPUP);
        let more = GetWindowLongPtrW(w.outer, GWL_EXSTYLE) as u32;
        let more = more & !WS_EX_APPWINDOW | WS_EX_TOOLWINDOW;
        SetWindowLongPtrW(w.outer, GWL_EXSTYLE, more as _);
        attribute(w.outer, CORNERS, 2);
        let (cw, ch) = whole(&w, size);
        let (ox, oy) = over.map_or((0, 0), |o| corner(o.hwnd));
        let n = |v: f64| (v * k).round() as i32;
        let (ax, ay, aw, ah) = (n(at.x) + ox, n(at.y) + oy, n(at.width), n(at.height));
        let gap = n(6.0);
        let middle = (ax + (aw - cw) / 2, ay + (ah - ch) / 2);
        let m = screen_at(ax, ay).1.rcWork;
        let (mut x, mut y) = match edge {
            Edge::Left => (ax - cw - gap, middle.1),
            Edge::Right => (ax + aw + gap, middle.1),
            Edge::Top => (middle.0, ay - ch - gap),
            // The taskbar is at the bottom: above it, then.
            Edge::Below if ay + ah + gap + ch > m.bottom => (middle.0, ay - ch - gap),
            Edge::Below => (middle.0, ay + ah + gap),
        };
        x = x.clamp(m.left, (m.right - cw).max(m.left));
        y = y.clamp(m.top, (m.bottom - ch).max(m.top));
        APP.with(|a| {
            let mut all = a.bubbles.borrow_mut();
            all.retain(|b| *b != id);
            all.push(id);
        });
        SetWindowPos(w.outer, HWND_TOPMOST, x, y, cw, ch, SWP_SHOWWINDOW);
        SetForegroundWindow(w.outer);
    }
}

fn end_bubble(id: u64) {
    let was = APP.with(|a| {
        let mut all = a.bubbles.borrow_mut();
        let n = all.len();
        all.retain(|b| *b != id);
        all.len() < n
    });
    if was && let Some(w) = win(id) {
        APP.with(|a| a.went.set(Some((id, Instant::now()))));
        // SAFETY: a window of this thread.
        unsafe { ShowWindow(w.outer, SW_HIDE) };
        dispatch::send(Event::Desktop(DesktopEvent::PopoverClosed(WindowId(id))));
    }
}

/// A status item's window, under its picture; or away with it. The press that
/// asks for it has put it away already, by being elsewhere.
pub(super) fn turn_bubble(id: WindowId, at: Area) {
    let just = |(w, t): (u64, Instant)| w == id.0 && t.elapsed() < Duration::from_millis(400);
    if APP.with(|a| a.bubbles.borrow().contains(&id.0)) {
        end_bubble(id.0);
    } else if !APP.with(|a| a.went.take()).is_some_and(just) {
        bubble(id.0, 0, at, Edge::Below);
    }
}

/// Those that hold on to it go with it.
pub(super) fn carry(w: &Win, to: PhysicalPosition<i32>) {
    let Some(from) = w.state.now().position else {
        return;
    };
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    if (dx, dy) == (0, 0) {
        return;
    }
    for c in held_by(w.state.id.0) {
        let r = rect_of(c.outer);
        let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        // SAFETY: a window of this thread.
        unsafe { SetWindowPos(c.outer, null_mut(), r.left + dx, r.top + dy, 0, 0, how) };
    }
}
fn held_by(id: u64) -> Vec<Rc<Win>> {
    let all: Vec<u64> = APP.with(|a| {
        let all = a.attached.borrow();
        all.iter().filter(|a| a.0 == id).map(|a| a.1).collect()
    });
    all.into_iter().filter_map(win).collect()
}

/// It is about to close: Windows would take those it owns with it.
pub(super) fn let_go(w: &Win) {
    for other in wins() {
        // SAFETY: windows of this thread.
        if unsafe { GetWindow(other.outer, GW_OWNER) } == w.outer {
            own(&other, None);
        }
    }
}

pub(super) fn gone(w: &Win) {
    let id = w.state.id.0;
    APP.with(|a| {
        a.attached.borrow_mut().retain(|x| x.0 != id && x.1 != id);
        a.bubbles.borrow_mut().retain(|b| *b != id);
        a.moving.borrow_mut().retain(|m| m.id != id);
    });
    let mine: Vec<Spot> = APP.with(|a| {
        let all = a.pieces.borrow();
        let mine = all
            .keys()
            .filter(|s| matches!(s, Spot::Part(of, _) if *of == id));
        mine.copied().collect()
    });
    mine.into_iter().for_each(drop_piece);
    staged(|s| s.remove(id));
    enable();
    a11y::gone(w.state.id);
}

// Told to others, and by them.

pub(super) fn read_out(w: &Win) {
    a11y::window(w.state.id, &w.title.borrow());
}

/// A screen reader presses what is in a bar.
pub(super) fn press(w: WindowId, bar: usize, id: &str) {
    staged(|s| s.press(w.0, bar, id));
}

/// A colour was picked for a control, or for whoever asked.
pub(super) fn colored(id: &str, value: Value) {
    staged(|s| s.told(id, &value));
    dispatch::send(Event::Desktop(DesktopEvent::Control {
        id: id.into(),
        value,
    }));
}

pub(super) fn alert(a: Alert, over: Option<WindowId>) {
    let k = over
        .and_then(|w| win(w.0))
        .map_or(1.0, |w| w.state.now().scale);
    staged(|s| s.ask(a, over.map(|w| w.0), k));
}

pub(super) fn come_forward() {
    if let Some(w) = focused().and_then(win) {
        let _ = obey(&w, Command::Focus);
    }
}

/// Started again while it runs.
pub(super) fn reopen() {
    come_forward();
    let has_visible_windows = !dispatch::windows().is_empty();
    dispatch::send(Event::Reopen {
        has_visible_windows,
    });
}

/// What the menus' own lines do, to the window that has the keys.
pub(super) fn role(r: Role) {
    if r == Role::Quit {
        return desktop::quit();
    }
    let id = focused();
    if r == Role::About {
        let a = Alert::new("", desktop::app::name()).buttons(["OK"]);
        return alert(a, id.map(WindowId));
    }
    let Some(w) = id.and_then(win) else { return };
    let now = *w.state.now();
    let command = match r {
        Role::CloseWindow => {
            return dispatch::window(w.state.id, WindowEvent::CloseRequested);
        }
        Role::ToggleSidebar => return staged(|s| s.toggle(w.state.id.0, Act::Sidebar)),
        Role::Minimize => Command::Minimized(true),
        Role::Zoom => Command::Maximized(!now.maximized),
        Role::FullScreen => Command::Fullscreen(!now.fullscreen),
        _ => return,
    };
    let _ = obey(&w, command);
}

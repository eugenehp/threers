//! The windows of a [`Stage`] on X11. The window manager draws the title bar
//! here; below it a window of ours holds the program's own, with the bars
//! and panes around it. Menus are windows the manager leaves alone. And what
//! else X11 lets a program do: be placed, be cut out, be dragged out of.

use std::cell::Cell;
use std::ffi::{c_int, c_long, c_uint, c_ulong, CString};
use std::mem::zeroed;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use x11_dl::xfixes::Xlib as XFixes;
use x11_dl::xinput2::*;
use x11_dl::xlib::{self, *};

use super::super::desktop::payload::Payload;
use super::super::desktop::{self, a11y, Act};
use super::super::stage::{Ask, Spot, POPUP_EDGE};
use super::{Win, X11};
use crate::desktop::{
    AppCommand, Area, DesktopEvent, Display as Screen, Edge, Icon, Kind, Level, Looks, Place,
    Shape, Shortcut, Spaces, TitleBar,
};
use crate::dpi::{PhysicalPosition, PhysicalSize};
use crate::event::{ElementState, Event, MouseButton, WindowEvent};
use crate::{dispatch, WindowId};

/// A surface of the stage.
pub(super) struct Piece {
    pub(super) window: xlib::Window,
    gc: GC,
    visual: *mut Visual,
    depth: c_int,
}

/// On its way from one place to another.
pub(super) struct Moving {
    id: u64,
    from: [f64; 4],
    to: [f64; 4],
    opacity: Option<(f64, f64)>,
    began: Instant,
    time: Duration,
}

/// Dragged out of a window.
pub(super) struct Dragged {
    id: u64,
    what: Arc<Payload>,
    /// The window under the pointer, if it takes such things.
    over: xlib::Window,
    takes: bool,
    dropped: Option<Instant>,
}

/// What a popover was shown over, to hide it by.
pub(super) struct Bubble {
    id: u64,
    had_focus: Cell<bool>,
}

fn whole(a: Area, k: f64) -> (c_int, c_int, c_uint, c_uint) {
    let n = |v: f64| (v * k).round() as c_int;
    let (x, y) = (n(a.x), n(a.y));
    // Each edge rounded by itself: neighbours touch.
    let (r, b) = (n(a.x + a.width), n(a.y + a.height));
    (x, y, (r - x).max(1) as c_uint, (b - y).max(1) as c_uint)
}

// SAFETY, for them all: as in `x11.rs`.
impl X11 {
    pub(super) fn do_asks(&self, asks: Vec<Ask>) {
        for a in asks {
            match a {
                Ask::Paint(spot) => self.paint(spot),
                Ask::Layout(id) => self.lay_out(id),
                Ask::Popup {
                    depth,
                    over,
                    under,
                    size,
                    beside,
                } => self.open_popup(depth, over, under, size, beside),
                Ask::Close(depth) => self.close_popups(depth),
                Ask::Act(id, act) => self.act(id, act),
                Ask::Alert { id, over, size } => self.open_alert(id, over, size),
                Ask::CloseAlert(id) => self.drop_piece(Spot::Alert(id)),
                Ask::Copy(text) => self.own(self.atoms.CLIPBOARD, Some(Payload::text(&text))),
                Ask::Paste => unsafe {
                    let a = &self.atoms;
                    let w = self.helper();
                    (self.x.XConvertSelection)(
                        self.d,
                        a.CLIPBOARD,
                        a.UTF8,
                        a.CLIPBOARD,
                        w,
                        CurrentTime,
                    );
                },
            }
        }
        unsafe { (self.x.XFlush)(self.d) };
    }

    /// Changes the stage, and does what it asks for.
    pub(super) fn staged(&self, f: impl FnOnce(&mut super::Stage) -> Vec<Ask>) {
        let asks = f(&mut self.stage.borrow_mut());
        self.do_asks(asks);
    }

    fn paint(&self, spot: Spot) {
        let c = self.stage.borrow_mut().draw(spot);
        let pieces = self.pieces.borrow();
        let (Some(c), Some(p)) = (c, pieces.get(&spot)) else {
            return;
        };
        let mut pixels = c.pixels().to_vec();
        unsafe {
            let image = (self.x.XCreateImage)(
                self.d,
                p.visual,
                p.depth as c_uint,
                ZPixmap,
                0,
                pixels.as_mut_ptr().cast(),
                c.width,
                c.height,
                32,
                c.width as c_int * 4,
            );
            if image.is_null() {
                return;
            }
            (self.x.XPutImage)(self.d, p.window, p.gc, image, 0, 0, 0, 0, c.width, c.height);
            // The pixels are Rust's: only the image goes.
            (*image).data = null_mut();
            (self.x.XFree)(image.cast());
        }
    }

    /// With alpha if there is such a visual and something draws by it.
    unsafe fn clear_visual(&self) -> Option<(*mut Visual, c_int)> {
        unsafe {
            let name = CString::new(format!("_NET_WM_CM_S{}", self.screen)).ok()?;
            let a = (self.x.XInternAtom)(self.d, name.as_ptr(), 0);
            if (self.x.XGetSelectionOwner)(self.d, a) == 0 {
                return None;
            }
            let mut info: XVisualInfo = zeroed();
            ((self.x.XMatchVisualInfo)(self.d, self.screen, 32, TrueColor, &mut info) != 0)
                .then_some((info.visual, info.depth))
        }
    }

    unsafe fn piece(
        &self,
        spot: Spot,
        parent: xlib::Window,
        at: (c_int, c_int, c_uint, c_uint),
        (visual, depth): (*mut Visual, c_int),
        alone: bool,
    ) -> xlib::Window {
        unsafe {
            let mut set: XSetWindowAttributes = zeroed();
            set.colormap = (self.x.XCreateColormap)(self.d, self.root, visual, AllocNone);
            set.event_mask = ExposureMask;
            if alone {
                set.event_mask |= KeyPressMask | KeyReleaseMask | FocusChangeMask;
            }
            set.override_redirect = c_int::from(matches!(spot, Spot::Popup(_)));
            let what = CWColormap | CWEventMask | CWBorderPixel | CWOverrideRedirect;
            let window = (self.x.XCreateWindow)(
                self.d,
                parent,
                at.0,
                at.1,
                at.2,
                at.3,
                0,
                depth,
                InputOutput as c_uint,
                visual,
                what,
                &mut set,
            );
            self.select(window, XIAllMasterDevices, &super::POINTER);
            let gc = (self.x.XCreateGC)(self.d, window, 0, null_mut());
            let p = Piece {
                window,
                gc,
                visual,
                depth,
            };
            self.pieces.borrow_mut().insert(spot, p);
            window
        }
    }

    pub(super) fn drop_piece(&self, spot: Spot) {
        if let Some(p) = self.pieces.borrow_mut().remove(&spot) {
            unsafe {
                (self.x.XFreeGC)(self.d, p.gc);
                (self.x.XDestroyWindow)(self.d, p.window);
            }
        }
    }

    pub(super) fn spot(&self, window: xlib::Window) -> Option<Spot> {
        let p = self.pieces.borrow();
        p.iter().find(|p| p.1.window == window).map(|p| *p.0)
    }

    /// Puts a frame's parts around its contents, for an outer window of this
    /// size.
    pub(super) fn arrange(&self, w: &Win, outer: (u32, u32)) {
        let id = w.state.id.0;
        let k = self.scale;
        let n = |v: i32| (f64::from(v) * k).round() as i32;
        let (l, t, r, b) = w.insets.get();
        let inner = (
            (outer.0 as i32 - n(l) - n(r)).max(1),
            (outer.1 as i32 - n(t) - n(b)).max(1),
        );
        unsafe {
            (self.x.XMoveResizeWindow)(
                self.d,
                w.window,
                n(l),
                n(t),
                inner.0 as c_uint,
                inner.1 as c_uint,
            );
        }
        let parts: Vec<_> = {
            let mut stage = self.stage.borrow_mut();
            let Some(f) = stage.frame(id) else { return };
            let logical = |v: i32| (f64::from(v) / k).round() as i32;
            f.place((logical(inner.0), logical(inner.1)), k);
            f.parts.iter().map(|p| (p.slot, p.at)).collect()
        };
        let gone: Vec<Spot> = {
            let p = self.pieces.borrow();
            let old = p.keys().filter(|s| {
                matches!(s, Spot::Part(of, slot) if *of == id && !parts.iter().any(|p| p.0 == *slot))
            });
            old.copied().collect()
        };
        for s in gone {
            self.drop_piece(s);
        }
        for (slot, at) in parts {
            let spot = Spot::Part(id, slot);
            let at = Area::new(
                at.x + f64::from(l),
                at.y + f64::from(t),
                at.width,
                at.height,
            );
            let at = whole(at, k);
            let old = self.pieces.borrow().get(&spot).map(|p| p.window);
            unsafe {
                match old {
                    Some(p) => {
                        (self.x.XMoveResizeWindow)(self.d, p, at.0, at.1, at.2, at.3);
                    }
                    None => {
                        let p = self.piece(spot, w.outer, at, w.visual, false);
                        (self.x.XMapRaised)(self.d, p);
                    }
                }
            }
            self.paint(spot);
        }
        w.state
            .resized(PhysicalSize::new(inner.0 as u32, inner.1 as u32));
        self.stage.borrow().tell_reader(id);
    }

    fn size_of(&self, window: xlib::Window) -> (i32, i32, u32, u32) {
        unsafe {
            let (mut root, mut x, mut y, mut w, mut h, mut b, mut d) = (0, 0, 0, 0, 0, 0, 0);
            (self.x.XGetGeometry)(
                self.d, window, &mut root, &mut x, &mut y, &mut w, &mut h, &mut b, &mut d,
            );
            let mut child = 0;
            (self.x.XTranslateCoordinates)(
                self.d, window, self.root, 0, 0, &mut x, &mut y, &mut child,
            );
            (x, y, w, h)
        }
    }

    fn lay_out(&self, id: u64) {
        let Some(w) = self.by_id(id) else { return };
        if w.outer == w.window {
            return;
        }
        if let Some(f) = self.stage.borrow_mut().frame(id) {
            w.insets.set(f.insets());
        }
        unsafe { self.hints(&w) };
        let (_, _, ow, oh) = self.size_of(w.outer);
        self.arrange(&w, (ow, oh));
    }

    fn act(&self, id: u64, act: Act) {
        let Some(w) = self.by_id(id) else { return };
        let a = &self.atoms;
        let maximized = w.state.now().maximized;
        unsafe {
            match act {
                Act::Close => dispatch::window(w.state.id, WindowEvent::CloseRequested),
                Act::Minimize => {
                    (self.x.XIconifyWindow)(self.d, w.outer, self.screen);
                }
                Act::Zoom => self.wish(w.outer, !maximized, a.MAX_X, a.MAX_Y),
                Act::Move => self.move_by_pointer(w.outer),
                Act::Sidebar | Act::Inspector => {}
            }
        }
    }

    // Menus.

    /// Has every press come here while a menu is open.
    unsafe fn hold_pointer(&self, window: xlib::Window, on: bool) {
        unsafe {
            let mut n = 0;
            let all = (self.xi.XIQueryDevice)(self.d, XIAllMasterDevices, &mut n);
            for i in 0..n as usize * usize::from(!all.is_null()) {
                let dev = &*all.add(i);
                if dev._use != XIMasterPointer {
                    continue;
                }
                (self.xi.XIUngrabDevice)(self.d, dev.deviceid, CurrentTime);
                if on {
                    let mut mask = super::mask_of(&super::POINTER);
                    let mut m = XIEventMask {
                        deviceid: dev.deviceid,
                        mask_len: 4,
                        mask: mask.as_mut_ptr(),
                    };
                    (self.xi.XIGrabDevice)(
                        self.d,
                        dev.deviceid,
                        window,
                        CurrentTime,
                        0,
                        GrabModeAsync,
                        GrabModeAsync,
                        1,
                        &mut m,
                    );
                }
            }
            if !all.is_null() {
                (self.xi.XIFreeDeviceInfo)(all);
            }
        }
    }

    fn open_popup(&self, depth: usize, over: Spot, under: Area, size: (f64, f64), beside: bool) {
        let parent = match over {
            Spot::Contents(id) => self.by_id(id).map(|w| w.window),
            _ => self.pieces.borrow().get(&over).map(|p| p.window),
        };
        let Some(parent) = parent else { return };
        let k = self.scale;
        let (px, py, ..) = self.size_of(parent);
        let (ux, uy, uw, uh) = whole(under, k);
        let e = (POPUP_EDGE * k).round() as i32;
        let (w, h) = ((size.0 * k).round() as i32, (size.1 * k).round() as i32);
        let (mut x, mut y) = if beside {
            (px + ux + uw as i32 - e, py + uy - e)
        } else {
            (px + ux - e, py + uy + uh as i32 - e)
        };
        // On the display it is on, or the other way.
        let middle = (px + ux, py + uy);
        if let Some((mx, my, mw, mh)) = self.monitor_at(middle) {
            if x + w - e > mx + mw {
                x = if beside {
                    px + ux - w + e
                } else {
                    mx + mw - w + e
                };
            }
            if y + h - e > my + mh {
                y = if beside {
                    my + mh - h + e
                } else {
                    py + uy - h + e
                };
            }
            (x, y) = (x.max(mx - e), y.max(my - e));
        }
        let spot = Spot::Popup(depth);
        unsafe {
            let visual = self.clear_visual().unwrap_or_else(|| self.plain_visual());
            let window = self.piece(spot, self.root, (x, y, w as u32, h as u32), visual, false);
            let a = &self.atoms;
            self.set_longs(window, a.TYPE, XA_ATOM, &[a.TYPE_MENU]);
            (self.x.XMapRaised)(self.d, window);
            self.hold_pointer(window, true);
        }
        self.paint(spot);
    }

    fn close_popups(&self, depth: usize) {
        for n in (depth..16).rev() {
            self.drop_piece(Spot::Popup(n));
        }
        let left = depth.checked_sub(1).and_then(|n| {
            let p = self.pieces.borrow();
            p.get(&Spot::Popup(n)).map(|p| p.window)
        });
        unsafe { self.hold_pointer(left.unwrap_or(self.root), left.is_some()) };
    }

    pub(super) fn plain_visual(&self) -> (*mut Visual, c_int) {
        unsafe {
            (
                (self.x.XDefaultVisual)(self.d, self.screen),
                (self.x.XDefaultDepth)(self.d, self.screen),
            )
        }
    }

    fn open_alert(&self, id: u64, over: Option<u64>, size: (f64, f64)) {
        let k = self.scale;
        let spot = Spot::Alert(id);
        self.stage.borrow_mut().rescale(spot, k);
        let over = over.and_then(|w| self.by_id(w));
        let (w, h) = ((size.0 * k).round() as i32, (size.1 * k).round() as i32);
        let area = match &over {
            Some(w) => self.size_of(w.outer),
            None => self
                .monitor_at((0, 0))
                .map_or((0, 0, 800, 600), |m| (m.0, m.1, m.2 as u32, m.3 as u32)),
        };
        let x = area.0 + (area.2 as i32 - w) / 2;
        let y = area.1 + (area.3 as i32 - h) / 3;
        unsafe {
            let visual = self.clear_visual().unwrap_or_else(|| self.plain_visual());
            let at = (x.max(0), y.max(0), w as u32, h as u32);
            let window = self.piece(spot, self.root, at, visual, true);
            let a = &self.atoms;
            self.set_longs(window, a.TYPE, XA_ATOM, &[a.TYPE_DIALOG]);
            self.set_longs(window, a.STATE, XA_ATOM, &[a.MODAL]);
            self.set_longs(window, a.MOTIF, a.MOTIF, &[2, 0, 0, 0, 0]);
            let mut protocols = [a.WM_DELETE_WINDOW, a.PING];
            (self.x.XSetWMProtocols)(self.d, window, protocols.as_mut_ptr(), 2);
            self.set_text(window, &desktop::app::name());
            self.set_class(window, &desktop::app::id());
            let mut hints: XSizeHints = zeroed();
            hints.flags = PMinSize | PMaxSize | PPosition;
            (hints.min_width, hints.min_height) = (w, h);
            (hints.max_width, hints.max_height) = (w, h);
            (self.x.XSetWMNormalHints)(self.d, window, &mut hints);
            if let Some(o) = over {
                (self.x.XSetTransientForHint)(self.d, window, o.outer);
            }
            (self.x.XMapRaised)(self.d, window);
        }
        self.paint(spot);
    }

    // The pointer on one of these. What it says whether it was for it.

    pub(super) fn on_piece(&self, spot: Spot, kind: c_int, e: &XIDeviceEvent) {
        let k = self.scale;
        let (x, y) = (e.event_x / k, e.event_y / k);
        let down = kind == XI_ButtonPress;
        match kind {
            XI_Motion => {
                let wheel = self.wheels(e);
                self.staged(|s| s.moved(spot, x, y));
                if wheel.1 != 0.0 {
                    self.staged(|s| s.scrolled(spot, -wheel.1 * 40.0));
                }
                let icon = self.stage.borrow_mut().cursor(spot, x);
                let c = self.cursor(Some(icon));
                if let Some(p) = self.pieces.borrow().get(&spot) {
                    unsafe { (self.x.XDefineCursor)(self.d, p.window, c) };
                }
            }
            XI_ButtonPress | XI_ButtonRelease if e.detail == 1 => {
                // All the presses come to the menu while it holds the
                // pointer: one beside it puts it away.
                if let Spot::Popup(n) = spot {
                    let (w, h) = {
                        let p = self.pieces.borrow();
                        let Some(p) = p.get(&Spot::Popup(n)) else {
                            return;
                        };
                        let (_, _, w, h) = self.size_of(p.window);
                        (f64::from(w), f64::from(h))
                    };
                    let outside =
                        e.event_x < 0.0 || e.event_y < 0.0 || e.event_x >= w || e.event_y >= h;
                    if outside {
                        if down {
                            self.staged(|s| s.close(0));
                        }
                        return;
                    }
                }
                if let Spot::Part(w, _) = spot
                    && self.stage.borrow().blocked(w).is_some()
                {
                    return;
                }
                self.staged(|s| s.button(spot, x, y, down));
            }
            XI_ButtonPress if matches!(e.detail, 4 | 5) && e.flags & (1 << 16) == 0 => {
                let by = if e.detail == 4 { -40.0 } else { 40.0 };
                self.staged(|s| s.scrolled(spot, by));
            }
            XI_ButtonPress if matches!(e.detail, 2 | 3) => self.staged(|s| s.close(0)),
            _ => {}
        }
    }

    // Displays.

    fn monitors(&self) -> Vec<(Atom, [i32; 4])> {
        let Some(r) = &self.xrandr else {
            return Vec::new();
        };
        unsafe {
            let mut n = 0;
            let all = (r.XRRGetMonitors)(self.d, self.root, 1, &mut n);
            if all.is_null() {
                return Vec::new();
            }
            let out = (0..n.max(0) as usize).map(|i| {
                let m = &*all.add(i);
                (m.name, [m.x, m.y, m.width, m.height])
            });
            let out = out.collect();
            (r.XRRFreeMonitors)(all);
            out
        }
    }
    fn monitor_at(&self, (x, y): (i32, i32)) -> Option<(i32, i32, i32, i32)> {
        let all = self.monitors();
        let inside = |m: &&(Atom, [i32; 4])| {
            let [mx, my, w, h] = m.1;
            x >= mx && y >= my && x < mx + w && y < my + h
        };
        let m = all.iter().find(inside).or(all.first())?;
        Some((m.1[0], m.1[1], m.1[2], m.1[3]))
    }

    /// Without the desktop's bars, as far as it says.
    fn free(&self, [x, y, w, h]: [i32; 4]) -> [i32; 4] {
        let (_, bytes) = unsafe { self.property(self.root, self.atoms.WORKAREA) };
        let (longs, _) = bytes.as_chunks();
        let v: Vec<i32> = longs
            .iter()
            .take(4)
            .map(|b| c_long::from_ne_bytes(*b) as i32)
            .collect();
        let [fx, fy, fw, fh] = v[..] else {
            return [x, y, w, h];
        };
        let (l, t) = (x.max(fx), y.max(fy));
        let (r, b) = ((x + w).min(fx + fw), (y + h).min(fy + fh));
        if r > l && b > t {
            [l, t, r - l, b - t]
        } else {
            [x, y, w, h]
        }
    }

    pub(super) fn screens(&self) -> Vec<Screen> {
        let k = self.scale;
        let area = |a: [i32; 4]| {
            let [x, y, w, h] = a.map(|v| f64::from(v) / k);
            Area::new(x, y, w, h)
        };
        let hz = self.refresh_rate().unwrap_or(0.0);
        let one = |(name, at): (Atom, [i32; 4])| Screen {
            id: name as u32,
            name: unsafe { self.atom_name(name) },
            area: area(at),
            free: area(self.free(at)),
            scale: k,
            refresh_rate: hz,
            headroom: 1.0,
            beside_notch: None,
        };
        self.monitors().into_iter().map(one).collect()
    }

    unsafe fn atom_name(&self, a: Atom) -> String {
        unsafe {
            let s = (self.x.XGetAtomName)(self.d, a);
            if s.is_null() {
                return String::new();
            }
            let out = std::ffi::CStr::from_ptr(s).to_string_lossy().into_owned();
            (self.x.XFree)(s.cast());
            out
        }
    }

    // Looks.

    /// What of them is no part's. `new`: the window is not shown yet.
    pub(super) fn apply_looks(&self, w: &Win, l: &Looks, new: bool) {
        let a = &self.atoms;
        let o = w.outer;
        unsafe {
            self.set_opacity(o, l.opacity);
            let on = [
                (
                    a.ABOVE,
                    matches!(
                        l.level,
                        Level::Floating | Level::Status | Level::ScreenSaver
                    ),
                ),
                (a.BELOW, l.level == Level::Desktop),
                (a.STICKY, matches!(l.spaces, Spaces::All | Spaces::Fixed)),
                (a.SKIP_TASKBAR, l.kind != Kind::Window),
                (a.SKIP_PAGER, l.kind != Kind::Window),
            ];
            if new {
                let mut all: Vec<c_ulong> = on.iter().filter(|s| s.1).map(|s| s.0).collect();
                let (_, before) = self.property(o, a.STATE);
                let (longs, _) = before.as_chunks();
                all.extend(longs.iter().map(|b| c_ulong::from_ne_bytes(*b)));
                if !all.is_empty() {
                    self.set_longs(o, a.STATE, XA_ATOM, &all);
                }
                let kind = match l.kind {
                    Kind::Window => a.TYPE_NORMAL,
                    _ => a.TYPE_UTILITY,
                };
                self.set_longs(o, a.TYPE, XA_ATOM, &[kind]);
                if l.kind == Kind::NonActivating {
                    let mut h: XWMHints = zeroed();
                    h.flags = InputHint;
                    (self.x.XSetWMHints)(self.d, o, &mut h);
                }
            } else {
                for (state, on) in on {
                    self.wish(o, on, state, 0);
                }
            }
            if l.title_bar == TitleBar::Hidden {
                self.set_longs(o, a.MOTIF, a.MOTIF, &[2, 0, 0, 0, 0]);
            }
            *w.looks.borrow_mut() = l.clone();
            self.hints(w);
            self.cut(w);
        }
        w.state
            .redraw
            .store(true, std::sync::atomic::Ordering::Release);
    }

    unsafe fn set_opacity(&self, w: xlib::Window, opacity: f64) {
        let a = self.atoms.OPACITY;
        unsafe {
            if opacity >= 1.0 {
                (self.x.XDeleteProperty)(self.d, w, a);
            } else {
                let v = (opacity.max(0.0) * f64::from(u32::MAX)) as c_ulong;
                self.set_longs(w, a, XA_CARDINAL, &[v]);
            }
        }
    }

    /// Cuts the window to its shape, and lets presses through if it is to.
    pub(super) unsafe fn cut(&self, w: &Win) {
        let l = w.looks.borrow();
        let shape = l.shape.clone().or_else(|| {
            (l.corner_radius > 0.0).then(|| {
                let (_, _, ow, oh) = self.size_of(w.outer);
                let (ow, oh) = (f64::from(ow), f64::from(oh));
                let r = l.corner_radius * self.scale;
                let (rx, ry) = ((r / ow).min(0.5), (r / oh).min(0.5));
                Shape::rounded(rx, ry)
            })
        });
        // SAFETY: a library that is there or not, as the others.
        let Ok(f) = XFixes::open() else { return };
        const BOUNDING: c_int = 0;
        const INPUT: c_int = 2;
        unsafe {
            if shape.is_some() || w.cut.get() {
                w.cut.set(shape.is_some());
                let region = shape.map_or(0, |s| {
                    let (_, _, ow, oh) = self.size_of(w.outer);
                    let mut rows = rows(&s, ow, oh);
                    (f.XFixesCreateRegion)(self.d, rows.as_mut_ptr(), rows.len() as c_int)
                });
                (f.XFixesSetWindowShapeRegion)(self.d, w.outer, BOUNDING, 0, 0, region);
                if region != 0 {
                    (f.XFixesDestroyRegion)(self.d, region);
                }
            }
            let region = if l.click_through {
                (f.XFixesCreateRegion)(self.d, null_mut(), 0)
            } else {
                0
            };
            (f.XFixesSetWindowShapeRegion)(self.d, w.outer, INPUT, 0, 0, region);
            if region != 0 {
                (f.XFixesDestroyRegion)(self.d, region);
            }
        }
    }

    pub(super) fn put_icon(&self, w: xlib::Window, icon: Option<&Icon>) {
        let mut all: Vec<c_ulong> = Vec::new();
        if let Some(p) = icon.and_then(|i| desktop::draw::picture(i, 256)) {
            for size in [256, 48, 16] {
                let Some(p) = p.fit(size) else { continue };
                all.extend([c_ulong::from(p.width), c_ulong::from(p.height)]);
                let argb = |c: &[u8]| u32::from_be_bytes([c[3], c[0], c[1], c[2]]);
                all.extend(p.rgba.chunks_exact(4).map(|c| c_ulong::from(argb(c))));
            }
        }
        unsafe {
            if all.is_empty() {
                (self.x.XDeleteProperty)(self.d, w, self.atoms.ICON);
            } else {
                self.set_longs(w, self.atoms.ICON, XA_CARDINAL, &all);
            }
        }
    }

    // Where it is.

    /// What the manager's own frame takes around it.
    fn manager_frame(&self, w: xlib::Window) -> [i32; 4] {
        let (_, bytes) = unsafe { self.property(w, self.atoms.EXTENTS) };
        let (longs, _) = bytes.as_chunks();
        let v: Vec<i32> = longs
            .iter()
            .take(4)
            .map(|b| c_long::from_ne_bytes(*b) as i32)
            .collect();
        v.try_into().unwrap_or([0; 4])
    }

    fn place(&self, w: &Win, place: Place) -> [f64; 4] {
        use Place as P;
        let (x, y, ow, oh) = self.size_of(w.outer);
        let here = (x + ow as i32 / 2, y + oh as i32 / 2);
        let m = self.monitor_at(here).unwrap_or((0, 0, 1, 1));
        let all = [m.0, m.1, m.2, m.3];
        let [fx, fy, fw, fh] = self.free(all).map(f64::from);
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
            P::Cover => all.map(f64::from),
            P::Center | P::LeftOfNotch | P::RightOfNotch => {
                let (w, h) = (f64::from(ow), f64::from(oh));
                return [fx + (fw - w) / 2.0, fy + (fh - h) / 2.0, w, h];
            }
        };
        let [l, r, t, b] = self.manager_frame(w.outer).map(f64::from);
        [to[0] + l, to[1] + t, to[2] - l - r, to[3] - t - b]
    }

    fn put(&self, w: &Win, [x, y, width, height]: [f64; 4]) {
        unsafe {
            (self.x.XMoveResizeWindow)(
                self.d,
                w.outer,
                x.round() as c_int,
                y.round() as c_int,
                width.round().max(1.0) as c_uint,
                height.round().max(1.0) as c_uint,
            );
        }
    }

    fn go(&self, w: &Win, to: [f64; 4], opacity: Option<f64>, time: Duration) {
        let (x, y, ow, oh) = self.size_of(w.outer);
        let now = w.looks.borrow().opacity;
        if let Some(o) = opacity {
            w.looks.borrow_mut().opacity = o;
        }
        let m = Moving {
            id: w.state.id.0,
            from: [f64::from(x), f64::from(y), f64::from(ow), f64::from(oh)],
            to,
            opacity: opacity.map(|o| (now, o)),
            began: Instant::now(),
            time,
        };
        let mut all = self.moving.borrow_mut();
        all.retain(|o| o.id != m.id);
        all.push(m);
        drop(all);
        self.step();
    }

    /// Each that moves goes a little on.
    pub(super) fn step(&self) {
        let all = std::mem::take(&mut *self.moving.borrow_mut());
        for m in all {
            let Some(w) = self.by_id(m.id) else { continue };
            let t = if m.time.is_zero() {
                1.0
            } else {
                (m.began.elapsed().as_secs_f64() / m.time.as_secs_f64()).min(1.0)
            };
            // Slow, fast, slow.
            let e = t * t * (3.0 - 2.0 * t);
            let between = |a: f64, b: f64| a + (b - a) * e;
            if m.from != m.to {
                self.put(&w, std::array::from_fn(|i| between(m.from[i], m.to[i])));
            }
            if let Some((a, b)) = m.opacity {
                unsafe { self.set_opacity(w.outer, between(a, b)) };
            }
            if t < 1.0 {
                self.moving.borrow_mut().push(m);
            }
        }
        unsafe { (self.x.XFlush)(self.d) };
    }

    pub(super) fn obey_app(&self, c: AppCommand) {
        use AppCommand as C;
        match c {
            C::Place(id, place, time) => {
                if let Some(w) = self.by_id(id.0) {
                    let to = self.place(&w, place);
                    self.go(&w, to, None, time);
                }
            }
            C::Animate(id, to, time) => {
                let Some(w) = self.by_id(id.0) else { return };
                let k = self.scale;
                let (x, y, ow, oh) = self.size_of(w.outer);
                let (l, t, r, b) = w.insets.get();
                let (px, py) = to
                    .position
                    .map_or((f64::from(x), f64::from(y)), |p| (p.x * k, p.y * k));
                let (pw, ph) = to.size.map_or((f64::from(ow), f64::from(oh)), |s| {
                    (
                        (s.width + f64::from(l + r)) * k,
                        (s.height + f64::from(t + b)) * k,
                    )
                });
                self.go(&w, [px, py, pw, ph], to.opacity, time);
            }
            C::Attach(parent, child, on) => {
                let Some(c) = self.by_id(child.0) else { return };
                let mut all = self.attached.borrow_mut();
                all.retain(|a| a.1 != child.0);
                let p = self.by_id(parent.0).filter(|_| on);
                if p.is_some() {
                    all.push((parent.0, child.0));
                }
                let to = p.map_or(0, |p| p.outer);
                unsafe { (self.x.XSetTransientForHint)(self.d, c.outer, to) };
            }
            C::Popover(content, over, at, edge) => self.bubble(content.0, over.0, at, edge),
            C::ClosePopover(id) => self.end_bubble(id.0),
            C::DragOut(id, items, _) => self.drag_out(id.0, items),
            C::Share(id, items, at) => {
                let lines = desktop::payload::share(items);
                self.menu_over(id.0, lines, at);
            }
            C::Fonts(family, size) => {
                if let Some(id) = self.last_focused() {
                    let lines = desktop::payload::fonts(&family, size);
                    self.menu_over(id, lines, Area::new(12.0, 0.0, 1.0, 1.0));
                }
            }
            C::Selection(text) => self.own(XA_PRIMARY, text.map(|t| Payload::text(&t))),
            C::AddTab(..) | C::Tab(..) => log::debug!("windows are no tabs here"),
            _ => {}
        }
        unsafe { (self.x.XFlush)(self.d) };
    }

    fn menu_over(&self, id: u64, lines: Vec<desktop::ui::Line>, at: Area) {
        let dark = desktop::theme() == Some(crate::Theme::Dark);
        self.staged(|s| s.popup(Spot::Contents(id), lines, at, self.scale, dark));
    }

    fn bubble(&self, id: u64, over: u64, at: Area, edge: Edge) {
        let Some(w) = self.by_id(id) else { return };
        let k = self.scale;
        let (_, _, cw, ch) = self.size_of(w.outer);
        let (ox, oy) = match self.by_id(over) {
            Some(o) => {
                unsafe { (self.x.XSetTransientForHint)(self.d, w.outer, o.outer) };
                let p = self.size_of(o.window);
                (p.0, p.1)
            }
            None => (0, 0),
        };
        let (ax, ay, aw, ah) = whole(at, k);
        let (ax, ay, aw, ah) = (ax + ox, ay + oy, aw as i32, ah as i32);
        let (cw, ch) = (cw as i32, ch as i32);
        let middle = (ax + (aw - cw) / 2, ay + (ah - ch) / 2);
        let (mut x, mut y) = match edge {
            Edge::Left => (ax - cw, middle.1),
            Edge::Right => (ax + aw, middle.1),
            Edge::Top => (middle.0, ay - ch),
            Edge::Below => (middle.0, ay + ah),
        };
        if let Some((mx, my, mw, mh)) = self.monitor_at((ax, ay)) {
            x = x.clamp(mx, (mx + mw - cw).max(mx));
            y = y.clamp(my, (my + mh - ch).max(my));
        }
        unsafe {
            let a = &self.atoms;
            self.set_longs(w.outer, a.MOTIF, a.MOTIF, &[2, 0, 0, 0, 0]);
            self.set_longs(
                w.outer,
                a.STATE,
                XA_ATOM,
                &[a.SKIP_TASKBAR, a.SKIP_PAGER, a.ABOVE],
            );
            let mut h: XSizeHints = zeroed();
            h.flags = PPosition | USPosition;
            (self.x.XSetWMNormalHints)(self.d, w.outer, &mut h);
            (self.x.XMoveWindow)(self.d, w.outer, x, y);
            (self.x.XMapRaised)(self.d, w.outer);
            (self.x.XMoveWindow)(self.d, w.outer, x, y);
            let data = [1, CurrentTime as c_long, 0, 0, 0];
            self.send(self.root, w.outer, a.ACTIVE, data);
        }
        self.bubbles.borrow_mut().retain(|b| b.id != id);
        self.bubbles.borrow_mut().push(Bubble {
            id,
            had_focus: Cell::new(false),
        });
    }

    fn end_bubble(&self, id: u64) {
        let before = self.bubbles.borrow().len();
        self.bubbles.borrow_mut().retain(|b| b.id != id);
        if self.bubbles.borrow().len() < before
            && let Some(w) = self.by_id(id)
        {
            unsafe { (self.x.XUnmapWindow)(self.d, w.outer) };
            dispatch::send(Event::Desktop(DesktopEvent::PopoverClosed(WindowId(id))));
        }
    }

    /// A popover goes when another window has the keys.
    pub(super) fn bubble_focus(&self, id: u64, on: bool) {
        let ends = {
            let all = self.bubbles.borrow();
            let b = all.iter().find(|b| b.id == id);
            b.is_some_and(|b| b.had_focus.replace(on) && !on)
        };
        if ends {
            self.end_bubble(id);
        }
    }

    // Selections: the clipboard, what is marked, and what is dragged.

    /// A window that is never shown, for what has to have one.
    fn helper(&self) -> xlib::Window {
        if self.helper.get() == 0 {
            let w =
                unsafe { (self.x.XCreateSimpleWindow)(self.d, self.root, -1, -1, 1, 1, 0, 0, 0) };
            self.helper.set(w);
        }
        self.helper.get()
    }

    pub(super) fn own(&self, selection: Atom, what: Option<Arc<Payload>>) {
        let owner = if what.is_some() { self.helper() } else { 0 };
        let mut all = self.owned.borrow_mut();
        let had = all.iter().any(|o| o.0 == selection);
        all.retain(|o| o.0 != selection);
        if what.is_some() || had {
            unsafe { (self.x.XSetSelectionOwner)(self.d, selection, owner, CurrentTime) };
        }
        all.extend(what.map(|w| (selection, w)));
    }

    pub(super) unsafe fn asked_for(&self, e: &XSelectionRequestEvent) {
        let what = {
            let all = self.owned.borrow();
            all.iter().find(|o| o.0 == e.selection).map(|o| o.1.clone())
        };
        let a = &self.atoms;
        // Old programs name none.
        let to = if e.property == 0 {
            e.target
        } else {
            e.property
        };
        let mut done = 0;
        unsafe {
            if let Some(what) = what {
                let name = self.atom_name(e.target);
                if e.target == a.TARGETS {
                    let mut all = vec![a.TARGETS];
                    for k in what.kinds() {
                        let k = CString::new(k).unwrap_or_default();
                        all.push((self.x.XInternAtom)(self.d, k.as_ptr(), 0));
                    }
                    self.set_longs(e.requestor, to, XA_ATOM, &all);
                    done = to;
                } else if what.kinds().contains(&&*name) {
                    let data = what.data(&name);
                    (self.x.XChangeProperty)(
                        self.d,
                        e.requestor,
                        to,
                        e.target,
                        8,
                        PropModeReplace,
                        data.as_ptr(),
                        data.len() as c_int,
                    );
                    done = to;
                }
            }
            let mut r: XEvent = zeroed();
            r.selection = XSelectionEvent {
                type_: SelectionNotify,
                serial: 0,
                send_event: 1,
                display: self.d,
                requestor: e.requestor,
                selection: e.selection,
                target: e.target,
                property: done,
                time: e.time,
            };
            (self.x.XSendEvent)(self.d, e.requestor, 0, 0, &mut r);
        }
    }

    fn drag_out(&self, id: u64, items: Vec<crate::desktop::Item>) {
        let Some(w) = self.by_id(id) else { return };
        let what = Payload::new(items);
        self.own(self.atoms.DND_SELECTION, Some(what.clone()));
        *self.out.borrow_mut() = Some(Dragged {
            id,
            what,
            over: 0,
            takes: false,
            dropped: None,
        });
        unsafe { self.hold_pointer(w.window, true) };
        dispatch::window(
            w.state.id,
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
            },
        );
    }

    /// The window at a place on the desktop that takes what is dropped.
    unsafe fn taker(&self, x: c_int, y: c_int) -> xlib::Window {
        let mut w = self.root;
        for _ in 0..16 {
            let (mut cx, mut cy, mut child) = (0, 0, 0);
            unsafe {
                (self.x.XTranslateCoordinates)(
                    self.d, self.root, w, x, y, &mut cx, &mut cy, &mut child,
                );
                if child == 0 {
                    return 0;
                }
                if !self.property(child, self.atoms.DND_AWARE).1.is_empty() {
                    return child;
                }
            }
            w = child;
        }
        0
    }

    /// The pointer moved, or let go, while something is dragged out. Whether
    /// that was so.
    pub(super) unsafe fn drag_on(&self, kind: c_int, e: &XIDeviceEvent) -> bool {
        let mut out = self.out.borrow_mut();
        let Some(o) = out.as_mut().filter(|o| o.dropped.is_none()) else {
            return false;
        };
        let a = &self.atoms;
        let me = self.helper() as c_long;
        let (x, y) = (e.root_x as c_int, e.root_y as c_int);
        unsafe {
            match kind {
                XI_Motion => {
                    let over = self.taker(x, y);
                    if over != o.over {
                        if o.over != 0 {
                            self.send(o.over, o.over, a.DND_LEAVE, [me, 0, 0, 0, 0]);
                        }
                        o.over = over;
                        o.takes = false;
                        if over != 0 {
                            let kinds = o.what.kinds();
                            let mut atoms: Vec<c_ulong> = kinds
                                .iter()
                                .map(|k| {
                                    let k = CString::new(*k).unwrap_or_default();
                                    (self.x.XInternAtom)(self.d, k.as_ptr(), 0)
                                })
                                .collect();
                            let more = c_long::from(atoms.len() > 3);
                            self.set_longs(me as xlib::Window, a.DND_TYPES, XA_ATOM, &atoms);
                            atoms.resize(3, 0);
                            let t = |i: usize| atoms[i] as c_long;
                            let data = [me, (5 << 24) | more, t(0), t(1), t(2)];
                            self.send(over, over, a.DND_ENTER, data);
                        }
                    }
                    if over != 0 {
                        let at = (c_long::from(x) << 16) | c_long::from(y);
                        let data = [me, 0, at, e.time as c_long, a.DND_COPY as c_long];
                        self.send(over, over, a.DND_POSITION, data);
                    }
                    true
                }
                XI_ButtonRelease => {
                    self.hold_pointer(self.root, false);
                    if o.over != 0 && o.takes {
                        let data = [me, 0, e.time as c_long, 0, 0];
                        self.send(o.over, o.over, a.DND_DROP, data);
                        o.dropped = Some(Instant::now());
                    } else {
                        if o.over != 0 {
                            self.send(o.over, o.over, a.DND_LEAVE, [me, 0, 0, 0, 0]);
                        }
                        let window_id = WindowId(o.id);
                        *out = None;
                        let taken = false;
                        dispatch::send(Event::Desktop(DesktopEvent::DragEnded {
                            window_id,
                            taken,
                        }));
                    }
                    true
                }
                _ => true,
            }
        }
    }

    /// What the window it is over says of it.
    pub(super) fn drag_answer(&self, kind: Atom, yes: bool) {
        let mut out = self.out.borrow_mut();
        let Some(o) = out.as_mut() else { return };
        if kind == self.atoms.DND_STATUS {
            o.takes = yes;
        } else {
            let window_id = WindowId(o.id);
            *out = None;
            dispatch::send(Event::Desktop(DesktopEvent::DragEnded {
                window_id,
                taken: yes,
            }));
        }
    }

    // Keys from wherever the user is.

    /// `false`: not here. On a Wayland desktop X11 hears of no keys but its
    /// own programs'.
    pub(super) fn grab_key(&self, id: &str, keys: Option<&Shortcut>) -> bool {
        if super::super::set("WAYLAND_DISPLAY") {
            return false;
        }
        let mut all = self.global.borrow_mut();
        let locks = [0, LockMask, Mod2Mask, LockMask | Mod2Mask];
        unsafe {
            if let Some(i) = all.iter().position(|g| g.0 == id) {
                let (_, code, mask) = all.remove(i);
                for l in locks {
                    (self.x.XUngrabKey)(self.d, code, mask | l, self.root);
                }
            }
            let Some(k) = keys else { return true };
            let sym = match k.key {
                '\r' => 0xff0d,
                '\t' => 0xff09,
                '\u{1b}' => 0xff1b,
                '\u{8}' => 0xff08,
                '\u{f728}' => 0xffff,
                '\u{f700}' => 0xff52,
                '\u{f701}' => 0xff54,
                '\u{f702}' => 0xff51,
                '\u{f703}' => 0xff53,
                f @ '\u{f704}'..='\u{f717}' => 0xffbe + f as c_ulong - 0xf704,
                c if (c as u32) < 0x100 => c as c_ulong,
                c => 0x0100_0000 + c as c_ulong,
            };
            let code = c_int::from((self.x.XKeysymToKeycode)(self.d, sym));
            let mut mask = 0;
            for (on, bit) in [
                (k.command, ControlMask),
                (k.option, Mod1Mask),
                (k.shift, ShiftMask),
                (k.control, Mod4Mask),
            ] {
                if on {
                    mask |= bit;
                }
            }
            for l in locks {
                (self.x.XGrabKey)(
                    self.d,
                    code,
                    mask | l,
                    self.root,
                    0,
                    GrabModeAsync,
                    GrabModeAsync,
                );
            }
            (self.x.XFlush)(self.d);
            all.push((id.into(), code, mask));
        }
        true
    }

    pub(super) fn global_key(&self, e: &XKeyEvent) {
        let held = e.state & (ControlMask | Mod1Mask | ShiftMask | Mod4Mask);
        let all = self.global.borrow();
        let code = e.keycode as c_int;
        if let Some(g) = all.iter().find(|g| g.1 == code && g.2 == held) {
            dispatch::send(Event::MenuCommand(g.0.clone()));
        }
    }

    // Told to others.

    pub(super) fn read_out(&self, w: &Win) {
        let (_, _, ow, oh) = self.size_of(w.outer);
        let k = self.scale;
        let size = (f64::from(ow) / k, f64::from(oh) / k);
        a11y::window(w.state.id, &w.title.borrow(), w.state.now().focused, size);
    }

    pub(super) fn carry(&self, w: &Win, to: PhysicalPosition<i32>) {
        let Some(from) = w.state.now().position else {
            return;
        };
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        if (dx, dy) == (0, 0) {
            return;
        }
        let all: Vec<u64> = {
            let a = self.attached.borrow();
            a.iter()
                .filter(|a| a.0 == w.state.id.0)
                .map(|a| a.1)
                .collect()
        };
        for c in all.into_iter().filter_map(|c| self.by_id(c)) {
            let (x, y, ow, oh) = self.size_of(c.outer);
            let at = [x + dx, y + dy, ow as i32, oh as i32];
            self.put(&c, at.map(f64::from));
        }
    }

    pub(super) fn by_id(&self, id: u64) -> Option<Rc<Win>> {
        self.windows.borrow().get(&id).cloned()
    }
}

/// A shape as the server takes it: a rectangle for each run of each row.
fn rows(s: &Shape, w: u32, h: u32) -> Vec<XRectangle> {
    let points = s.outline();
    let (fw, fh) = (f64::from(w), f64::from(h));
    let mut out = Vec::new();
    for y in 0..h {
        let at = (f64::from(y) + 0.5) / fh;
        let mut xs: Vec<f64> = Vec::new();
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            if (a.1 <= at) != (b.1 <= at) {
                xs.push((a.0 + (at - a.1) / (b.1 - a.1) * (b.0 - a.0)) * fw);
            }
        }
        xs.sort_by(f64::total_cmp);
        for p in xs.chunks_exact(2) {
            let (a, b) = (p[0].round().clamp(0.0, fw), p[1].round().clamp(0.0, fw));
            if b > a {
                out.push(XRectangle {
                    x: a as i16,
                    y: y as i16,
                    width: (b - a) as u16,
                    height: 1,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_is_rows() {
        let area = |r: &[XRectangle]| r.iter().map(|r| u32::from(r.width)).sum::<u32>();
        let round = rows(&Shape::Ellipse, 200, 100);
        let real = std::f64::consts::PI * 100.0 * 50.0;
        assert!((f64::from(area(&round)) - real).abs() < real * 0.01);
        // Two towers and the gap between them.
        let u = [
            (0.0, 0.0),
            (0.3, 0.0),
            (0.3, 0.5),
            (0.7, 0.5),
            (0.7, 0.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
        ];
        let r = rows(&Shape::Polygon(u.to_vec()), 100, 100);
        assert_eq!(r.iter().filter(|r| r.y == 10).count(), 2);
        assert_eq!(r.iter().filter(|r| r.y == 90).count(), 1);
        assert_eq!(area(&r), 50 * 60 + 50 * 100);
    }
}

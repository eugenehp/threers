//! The surfaces of a [`Stage`]: a window's bars and panes around its own as
//! subsurfaces, menus as `xdg_popup`s, alerts as small windows; and what goes
//! from one program to another: the clipboard, things dragged out.

use std::io::Write;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{
    wl_buffer, wl_data_device_manager::DndAction, wl_data_source, wl_shm, wl_shm_pool,
    wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::wp::alpha_modifier::v1::client::{
    wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1, wp_alpha_modifier_v1::WpAlphaModifierV1,
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    zwp_primary_selection_device_v1::{self, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
    zwp_primary_selection_source_v1::{self, ZwpPrimarySelectionSourceV1},
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};
use wayland_protocols::xdg::dialog::v1::client::{
    xdg_dialog_v1::XdgDialogV1, xdg_wm_dialog_v1::XdgWmDialogV1,
};
use wayland_protocols::xdg::foreign::zv2::client::{
    zxdg_exported_v2::{self, ZxdgExportedV2},
    zxdg_exporter_v2::ZxdgExporterV2,
};
use wayland_protocols::xdg::shell::client::{
    xdg_popup::{self, XdgPopup},
    xdg_positioner::{Anchor, ConstraintAdjustment, Gravity, XdgPositioner},
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, ResizeEdge, XdgToplevel},
};
use wayland_protocols::xdg::toplevel_icon::v1::client::{
    xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1, xdg_toplevel_icon_v1::XdgToplevelIconV1,
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};

use super::super::desktop::payload::Payload;
use super::super::desktop::{self, Act};
use super::super::stage::{Ask, Slot, Spot, POPUP_EDGE};
use super::super::Parent;
use super::{App, Output, Shell, Shown, Win};
use crate::desktop::{Area, DesktopEvent, Display, Icon, Looks};
use crate::event::{ElementState, Event, MouseButton, WindowEvent};
use crate::{dispatch, CursorIcon, WindowId};

/// What of the newer protocols is used here only.
#[derive(Default)]
pub(super) struct Extras {
    pub(super) subs: Option<wl_subcompositor::WlSubcompositor>,
    pub(super) foreign: Option<ZxdgExporterV2>,
    pub(super) dialogs: Option<XdgWmDialogV1>,
    pub(super) icons: Option<XdgToplevelIconManagerV1>,
    pub(super) alpha: Option<WpAlphaModifierV1>,
    pub(super) outputs: Option<ZxdgOutputManagerV1>,
    pub(super) primary: Option<ZwpPrimarySelectionDeviceManagerV1>,
    pub(super) activation: Option<XdgActivationV1>,
}

/// Which surface of ours it is, kept with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Where {
    Spot(Spot),
    /// Around a window: its shadow, and what it is resized by. Top, right,
    /// bottom, left.
    Edge(u64, u8),
    /// A picture under the pointer.
    Picture,
}

/// The shadow's width, all of which can be dragged.
const EDGE: i32 = 12;

enum Role {
    Sub(wl_subsurface::WlSubsurface),
    Popup(XdgSurface, XdgPopup),
    Window(XdgSurface, XdgToplevel, Option<XdgDialogV1>),
}

pub(super) struct Piece {
    surface: wl_surface::WlSurface,
    role: Role,
    viewport: Option<WpViewport>,
    alpha: Option<WpAlphaModifierSurfaceV1>,
    size: (i32, i32),
}

impl Drop for Piece {
    fn drop(&mut self) {
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        if let Some(a) = &self.alpha {
            a.destroy();
        }
        match &self.role {
            Role::Sub(s) => {
                // GNOME leaves one on the screen that is only destroyed.
                s.set_desync();
                self.surface.attach(None, 0, 0);
                self.surface.commit();
                s.destroy();
            }
            Role::Popup(x, p) => {
                p.destroy();
                x.destroy();
            }
            Role::Window(x, t, d) => {
                if let Some(d) = d {
                    d.destroy();
                }
                t.destroy();
                x.destroy();
            }
        }
        self.surface.destroy();
    }
}

/// A buffer that is destroyed once it has been shown.
pub(super) struct Shot;

fn whole(a: Area) -> (i32, i32, i32, i32) {
    let n = |v: f64| v.round() as i32;
    (n(a.x), n(a.y), n(a.width).max(1), n(a.height).max(1))
}

/// A parent's shadow on the desktop, as dark at a place as it is near to the
/// window.
fn shadow(edge: u8, w: i32, h: i32, active: bool) -> Vec<u8> {
    let (bw, bh) = edge_size(edge, w, h);
    // Of this strip's corner, from the window's.
    let (ox, oy) = edge_at(edge, w, h);
    let mut out = Vec::with_capacity((bw * bh * 4) as usize);
    let strength = if active { 0.30 } else { 0.18 };
    let r = 12.0;
    for y in 0..bh {
        for x in 0..bw {
            let (px, py) = (f64::from(x + ox) + 0.5, f64::from(y + oy) + 0.5);
            // How far from the window, its corners round.
            let dx = (r - px).max(px - (f64::from(w) - r)).max(0.0);
            let dy = (r - py).max(py - (f64::from(h) - r)).max(0.0);
            let d = (dx.hypot(dy) - r).max(0.0) / f64::from(EDGE);
            let a = strength * (1.0 - d).max(0.0).powi(2);
            out.extend([0, 0, 0, (a * 255.0) as u8]);
        }
    }
    out
}
fn edge_size(edge: u8, w: i32, h: i32) -> (i32, i32) {
    match edge {
        0 | 2 => (w + 2 * EDGE, EDGE),
        _ => (EDGE, h),
    }
}
fn edge_at(edge: u8, w: i32, h: i32) -> (i32, i32) {
    match edge {
        0 => (-EDGE, -EDGE),
        1 => (w, 0),
        2 => (-EDGE, h),
        _ => (-EDGE, 0),
    }
}

fn multiplier(opacity: f64) -> u32 {
    (opacity.clamp(0.0, 1.0) * f64::from(u32::MAX)) as u32
}

/// Which way a place on an edge resizes the window.
pub(super) fn resize_of(edge: u8, x: f64, y: f64, (w, h): (i32, i32)) -> (ResizeEdge, CursorIcon) {
    use {CursorIcon as C, ResizeEdge as R};
    const CORNER: f64 = 20.0;
    let (w, h) = (f64::from(w), f64::from(h));
    let (left, right, top, bottom) = match edge {
        0 => (x < CORNER, x > w - CORNER, true, false),
        2 => (x < CORNER, x > w - CORNER, false, true),
        1 => (false, true, y < CORNER / 2.0, y > h - CORNER / 2.0),
        _ => (true, false, y < CORNER / 2.0, y > h - CORNER / 2.0),
    };
    match (left, right, top, bottom) {
        (true, _, true, _) => (R::TopLeft, C::NwResize),
        (_, true, true, _) => (R::TopRight, C::NeResize),
        (true, _, _, true) => (R::BottomLeft, C::SwResize),
        (_, true, _, true) => (R::BottomRight, C::SeResize),
        (true, ..) => (R::Left, C::WResize),
        (_, true, ..) => (R::Right, C::EResize),
        (_, _, true, _) => (R::Top, C::NResize),
        _ => (R::Bottom, C::SResize),
    }
}

impl App {
    /// The desktop waits for it to say so, its pointer busy until then.
    pub(super) fn has_started(&self, w: &Win) {
        if let Some(a) = &self.extras.activation
            && let Some(word) = desktop::app::take_token()
        {
            a.activate(word, w.top());
        }
    }

    /// With the word the desktop gave for it; or else one asked for, which
    /// goes by what the user did last: it may only say that the window waits.
    pub(super) fn come_forward(&self, w: &Win) {
        let Some(a) = &self.extras.activation else {
            return;
        };
        if let Some(word) = desktop::app::take_token() {
            return a.activate(word, w.top());
        }
        let ask = a.get_activation_token(&self.qh, w.state.id.0);
        if let Some((_, seat)) = &self.seat {
            ask.set_serial(self.pressed, seat);
        }
        ask.set_app_id(desktop::app::id());
        let from = self.last_focused.and_then(|id| self.windows.get(&id));
        ask.set_surface(from.map_or(w.top(), |f| f.top()));
        ask.commit();
    }

    /// Pixels, as cairo and the compositor have them, for one showing.
    pub(super) fn buffer(&self, pixels: &[u8], w: i32, h: i32) -> Option<wl_buffer::WlBuffer> {
        let shm = self.globals.shm.as_ref()?;
        // SAFETY: a new descriptor, owned from here on.
        let file = unsafe {
            let fd = libc::memfd_create(c"threers".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return None;
            }
            OwnedFd::from_raw_fd(fd)
        };
        let mut file = std::fs::File::from(file);
        file.write_all(pixels).ok()?;
        let pool = shm.create_pool(file.as_fd(), pixels.len() as i32, &self.qh, ());
        let format = wl_shm::Format::Argb8888;
        let b = pool.create_buffer(0, w, h, w * 4, format, &self.qh, Shot);
        pool.destroy();
        Some(b)
    }

    fn surface(&self, at: Where) -> (wl_surface::WlSurface, Option<WpViewport>) {
        let s = self.globals.compositor.create_surface(&self.qh, at);
        let v = self.globals.viewporter.as_ref();
        let v = v.map(|v| v.get_viewport(&s, &self.qh, ()));
        (s, v)
    }

    fn show(&self, p: &Piece, pixels: &[u8], w: i32, h: i32, scale: f64) {
        let Some(b) = self.buffer(pixels, w, h) else {
            return;
        };
        if let Some(v) = &p.viewport {
            v.set_destination(p.size.0, p.size.1);
        } else if p.surface.version() >= 3 {
            p.surface.set_buffer_scale(scale.max(1.0) as i32);
        }
        p.surface.attach(Some(&b), 0, 0);
        p.surface.damage(0, 0, i32::MAX, i32::MAX);
        p.surface.commit();
    }

    /// `alone`: at once, and not with the contents' next frame.
    fn paint(&mut self, spot: Spot, alone: bool) {
        let Some(p) = self.pieces.get(&Where::Spot(spot)) else {
            return;
        };
        if let Role::Sub(s) = &p.role {
            if alone {
                s.set_desync();
            } else {
                s.set_sync();
            }
        }
        if let Some(c) = self.stage.draw(spot) {
            let scale = f64::from(c.width) / f64::from(p.size.0);
            self.show(p, c.pixels(), c.width as i32, c.height as i32, scale);
        }
    }

    /// The window's whole frame, around contents of the size they have.
    pub(super) fn dress(&mut self, id: u64) {
        let Some(w) = self.windows.get(&id).cloned() else {
            return;
        };
        let Some(subs) = self.extras.subs.clone() else {
            return;
        };
        let inner = w.logical.get();
        let (l, t, r, b) = w.insets.get();
        // Where the contents are in what the pieces are put in.
        let (cx, cy) = w.base.as_ref().map_or((0, 0), |_| (l, t));
        let Some(f) = self.stage.frame(id) else {
            return;
        };
        f.place(inner, w.scale());
        let parts: Vec<(Slot, Area)> = f.parts.iter().map(|p| (p.slot, p.at)).collect();
        let plain = f.maximized || f.fullscreen;
        let opacity = w.opacity.get();
        let (active, resizable) = (f.active, w.resizable.get());
        self.pieces.retain(|at, _| match at {
            Where::Spot(Spot::Part(of, slot)) => *of != id || parts.iter().any(|p| p.0 == *slot),
            Where::Edge(of, _) => *of != id || !plain,
            _ => true,
        });
        let qh = self.qh.clone();
        let alphas = self.extras.alpha.clone();
        let fade = |p: &mut Piece| {
            if let Some(m) = &alphas
                && (opacity < 1.0 || p.alpha.is_some())
            {
                let a = p
                    .alpha
                    .get_or_insert_with(|| m.get_surface(&p.surface, &qh, ()));
                a.set_multiplier(multiplier(opacity));
            }
        };
        for (slot, at) in parts {
            let spot = Spot::Part(id, slot);
            let (x, y, pw, ph) = whole(at);
            let key = Where::Spot(spot);
            if !self.pieces.contains_key(&key) {
                self.sub(&subs, &w, key);
            }
            if let Some(p) = self.pieces.get_mut(&key) {
                p.size = (pw, ph);
                fade(p);
                if let Role::Sub(s) = &p.role {
                    s.set_position(cx + x, cy + y);
                }
            }
            self.paint(spot, false);
        }
        if !plain && w.edges {
            let (gw, gh) = (inner.0 + l + r, inner.1 + t + b);
            for n in 0..4 {
                let key = Where::Edge(id, n);
                if !self.pieces.contains_key(&key) {
                    self.sub(&subs, &w, key);
                }
                let size = edge_size(n, gw, gh);
                let (x, y) = edge_at(n, gw, gh);
                let Some(p) = self.pieces.get_mut(&key) else {
                    continue;
                };
                p.size = size;
                fade(p);
                if let Role::Sub(s) = &p.role {
                    s.set_sync();
                    s.set_position(cx + x - l, cy + y - t);
                    s.place_below(&w.surface);
                }
                if resizable {
                    p.surface.set_input_region(None);
                } else {
                    let none = self.globals.compositor.create_region(&self.qh, ());
                    p.surface.set_input_region(Some(&none));
                    none.destroy();
                }
                if let Some(p) = self.pieces.get(&key) {
                    self.show(p, &shadow(n, gw, gh, active), size.0, size.1, 1.0);
                }
            }
        }
        if let Some(b) = &w.base {
            b.changed.set(true);
        }
        self.stage.tell_reader(id);
    }

    fn sub(&mut self, subs: &wl_subcompositor::WlSubcompositor, w: &Win, at: Where) {
        let (surface, viewport) = self.surface(at);
        // Not the contents' if it can be helped: those wait for the renderer's
        // turn, and GNOME stops showing a window whose bars wait with them.
        let sub = subs.get_subsurface(&surface, w.top(), &self.qh, ());
        let role = Role::Sub(sub);
        let piece = Piece {
            surface,
            role,
            viewport,
            alpha: None,
            size: (1, 1),
        };
        self.pieces.insert(at, piece);
    }

    /// The frame's parts are others: the window stays as large, and its
    /// contents give or take.
    pub(super) fn lay_out(&mut self, id: u64) {
        let Some(w) = self.windows.get(&id).cloned() else {
            return;
        };
        let Some(f) = self.stage.frame(id) else {
            return;
        };
        let (old, new) = (w.insets.get(), f.insets());
        if old != new {
            w.insets.set(new);
            let give = (old.0 + old.2 - new.0 - new.2, old.1 + old.3 - new.1 - new.3);
            let to = |c: &std::cell::Cell<(i32, i32)>| {
                let (x, y) = c.get();
                c.set(((x + give.0).max(1), (y + give.1).max(1)));
            };
            to(&w.logical);
            to(&w.restored);
            w.limits();
        }
        w.apply();
        self.dress(id);
    }

    /// Before the window goes by what the compositor says it is.
    pub(super) fn frame_shown(&mut self, w: &Win, shown: Shown) {
        let id = w.state.id.0;
        self.stage.change(id, |f| {
            f.active = shown.active;
            f.maximized = shown.maximized;
            f.fullscreen = shown.fullscreen;
        });
        if let Some(f) = self.stage.frame(id) {
            w.insets.set(f.insets());
        }
    }

    pub(super) fn do_asks(&mut self, asks: Vec<Ask>) {
        for a in asks {
            match a {
                Ask::Paint(spot) => self.paint(spot, true),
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
                Ask::CloseAlert(id) => {
                    self.pieces.remove(&Where::Spot(Spot::Alert(id)));
                    self.forget(Spot::Alert(id));
                }
                Ask::Copy(text) => self.copy(Payload::text(&text)),
                Ask::Paste => self.paste(),
            }
        }
    }

    /// The pointer and the keys are on it no longer.
    fn forget(&mut self, spot: Spot) {
        if let Some(p) = &mut self.pointer
            && p.at.is_some_and(|a| a.0 == Where::Spot(spot))
        {
            p.at = None;
        }
        if self.keys_on == Some(spot) {
            self.keys_on = None;
        }
    }

    fn close_popups(&mut self, depth: usize) {
        // The topmost first, or it is an error.
        for n in (depth..16).rev() {
            if self.pieces.remove(&Where::Spot(Spot::Popup(n))).is_some() {
                self.forget(Spot::Popup(n));
            }
        }
    }

    fn act(&mut self, id: u64, act: Act) {
        let Some(w) = self.windows.get(&id).cloned() else {
            return;
        };
        let Some(Shell::Plain { toplevel, .. }) = w.shell.get() else {
            return;
        };
        let shown = w.shown.get();
        match act {
            Act::Close => w.tell(WindowEvent::CloseRequested),
            Act::Minimize => toplevel.set_minimized(),
            Act::Zoom if !w.resizable.get() => {}
            Act::Zoom if shown.maximized => toplevel.unset_maximized(),
            Act::Zoom => toplevel.set_maximized(),
            Act::Move => {
                if let Some((_, seat)) = &self.seat {
                    toplevel._move(seat, self.pressed);
                }
            }
            Act::Sidebar | Act::Inspector => {}
        }
    }

    fn open_popup(
        &mut self,
        depth: usize,
        over: Spot,
        under: Area,
        size: (f64, f64),
        beside: bool,
    ) {
        // From the corner of its parent as the compositor knows it.
        let of_window = |this: &mut Self, id: u64, at: (f64, f64)| {
            let w = this.windows.get(&id)?.clone();
            let (l, t, ..) = w.insets.get();
            match w.shell.get()? {
                Shell::Plain { surface, .. } => {
                    Some((surface.clone(), at.0 + f64::from(l), at.1 + f64::from(t)))
                }
                // Its own object, and where it says the contents are.
                Shell::Framed(f) => {
                    let (x, (fx, fy)) = f.parent((0, 0));
                    let of = XdgSurface::interface();
                    // SAFETY: a live `xdg_surface`, as long as the frame is.
                    let x = unsafe { ObjectId::from_ptr(of, x.cast()) }.ok()?;
                    let conn = Connection::from_backend(w.surface.backend().upgrade()?);
                    let x = XdgSurface::from_id(&conn, x).ok()?;
                    Some((x, at.0 + f64::from(fx), at.1 + f64::from(fy)))
                }
            }
        };
        let parent = match over {
            Spot::Part(id, slot) => {
                let f = self.stage.frame(id);
                let at = f.and_then(|f| f.parts.iter().find(|p| p.slot == slot));
                let at = at.map(|p| (p.at.x, p.at.y));
                at.and_then(|at| of_window(self, id, at))
            }
            Spot::Contents(id) => of_window(self, id, (0.0, 0.0)),
            Spot::Popup(_) | Spot::Alert(_) => match self.pieces.get(&Where::Spot(over)) {
                Some(Piece {
                    role: Role::Popup(x, _),
                    ..
                }) => Some((x.clone(), -POPUP_EDGE, -POPUP_EDGE)),
                Some(Piece {
                    role: Role::Window(x, ..),
                    ..
                }) => Some((x.clone(), 0.0, 0.0)),
                _ => None,
            },
        };
        let Some((parent, dx, dy)) = parent else {
            log::warn!("there is no window for a menu to be on");
            let asks = self.stage.close(depth);
            return self.do_asks(asks);
        };
        let qh = self.qh.clone();
        let at = Area::new(under.x + dx, under.y + dy, under.width, under.height);
        let (x, y, w, h) = whole(at);
        let (pw, ph) = (size.0 as i32, size.1 as i32);
        let e = POPUP_EDGE as i32;
        let place = self.globals.shell.create_positioner(&qh, ());
        place.set_size((pw - 2 * e).max(1), (ph - 2 * e).max(1));
        place.set_anchor_rect(x, y, w, h);
        place.set_gravity(Gravity::BottomRight);
        place.set_anchor(if beside {
            Anchor::TopRight
        } else {
            Anchor::BottomLeft
        });
        place.set_constraint_adjustment(if beside {
            ConstraintAdjustment::FlipX | ConstraintAdjustment::SlideY
        } else {
            ConstraintAdjustment::FlipY
                | ConstraintAdjustment::SlideX
                | ConstraintAdjustment::SlideY
        });
        let key = Where::Spot(Spot::Popup(depth));
        let (surface, viewport) = self.surface(key);
        let xdg = self.globals.shell.get_xdg_surface(&surface, &qh, key);
        let popup = xdg.get_popup(Some(&parent), &place, &qh, depth);
        xdg.set_window_geometry(e, e, (pw - 2 * e).max(1), (ph - 2 * e).max(1));
        place.destroy();
        if let Some((_, seat)) = &self.seat {
            popup.grab(seat, self.pressed);
        }
        surface.commit();
        let piece = Piece {
            surface,
            role: Role::Popup(xdg, popup),
            viewport,
            alpha: None,
            size: (pw, ph),
        };
        self.pieces.insert(key, piece);
    }

    fn open_alert(&mut self, id: u64, over: Option<u64>, size: (f64, f64)) {
        let qh = self.qh.clone();
        let spot = Spot::Alert(id);
        let key = Where::Spot(spot);
        let (surface, viewport) = self.surface(key);
        let xdg = self.globals.shell.get_xdg_surface(&surface, &qh, key);
        let top = xdg.get_toplevel(&qh, key);
        let size = (size.0 as i32, size.1 as i32);
        top.set_title(desktop::app::name());
        top.set_app_id(desktop::app::id());
        top.set_min_size(size.0, size.1);
        top.set_max_size(size.0, size.1);
        xdg.set_window_geometry(0, 0, size.0, size.1);
        let over = over.and_then(|w| self.windows.get(&w).cloned());
        let scale = match &over {
            Some(w) => w.scale(),
            None => self.most_scale(),
        };
        if let Some(Shell::Plain { toplevel, .. }) = over.as_ref().and_then(|w| w.shell.get()) {
            top.set_parent(Some(toplevel));
        }
        let dialog = self.extras.dialogs.as_ref().map(|d| {
            let d = d.get_xdg_dialog(&top, &qh, ());
            d.set_modal();
            d
        });
        self.stage.rescale(spot, scale);
        surface.commit();
        let piece = Piece {
            surface,
            role: Role::Window(xdg, top, dialog),
            viewport,
            alpha: None,
            size,
        };
        self.pieces.insert(key, piece);
    }

    pub(super) fn most_scale(&self) -> f64 {
        let all = self.windows.values().map(|w| w.scale());
        let some = all.fold(0.0, f64::max);
        if some > 0.0 {
            return some;
        }
        let of = |o: &wayland_client::protocol::wl_output::WlOutput| {
            Some(o.data::<Output>()?.scale.load(Ordering::Relaxed))
        };
        f64::from(self.outputs.iter().filter_map(of).max().unwrap_or(1).max(1))
    }

    // The pointer over one of these.

    pub(super) fn at_moved(&mut self, x: f64, y: f64) {
        let Some(p) = &mut self.pointer else { return };
        let Some((at, place)) = &mut p.at else { return };
        *place = (x, y);
        if let Where::Spot(spot) = *at {
            let asks = self.stage.moved(spot, x, y);
            self.do_asks(asks);
        }
        self.show_cursor();
    }

    pub(super) fn at_button(&mut self, button: MouseButton, state: ElementState) {
        let Some((at, (x, y))) = self.pointer.as_ref().and_then(|p| p.at) else {
            return;
        };
        let down = state == ElementState::Pressed;
        if button != MouseButton::Left {
            if down {
                let menu = self.stage.has_popups();
                let asks = self.stage.close(0);
                self.do_asks(asks);
                // The compositor's own, for the window.
                if let Where::Spot(Spot::Part(id, Slot::Header)) = at
                    && button == MouseButton::Right
                    && !menu
                    && self.stage.blocked(id).is_none()
                    && let Some(w) = self.windows.get(&id)
                    && let (Some(Shell::Plain { toplevel, .. }), Some((_, seat))) =
                        (w.shell.get(), &self.seat)
                {
                    let (cx, cy) = w.corner();
                    toplevel.show_window_menu(seat, self.pressed, x as i32 + cx, y as i32 + cy);
                }
            }
            return;
        }
        match at {
            Where::Spot(spot) => {
                if let Spot::Part(w, _) = spot
                    && self.stage.blocked(w).is_some()
                {
                    return;
                }
                let asks = self.stage.button(spot, x, y, down);
                self.do_asks(asks);
            }
            Where::Edge(id, n) if down => {
                let Some(w) = self.windows.get(&id) else {
                    return;
                };
                let size = self.pieces.get(&at).map_or((1, 1), |p| p.size);
                if let (Some(Shell::Plain { toplevel, .. }), Some((_, seat))) =
                    (w.shell.get(), &self.seat)
                {
                    toplevel.resize(seat, self.pressed, resize_of(n, x, y, size).0);
                }
            }
            _ => {}
        }
    }

    pub(super) fn at_cursor(&mut self, at: Where, (x, y): (f64, f64)) -> CursorIcon {
        match at {
            Where::Spot(spot) => self.stage.cursor(spot, x),
            Where::Edge(..) => {
                let size = self.pieces.get(&at).map_or((1, 1), |p| p.size);
                match at {
                    Where::Edge(_, n) => resize_of(n, x, y, size).1,
                    _ => CursorIcon::Default,
                }
            }
            Where::Picture => CursorIcon::Default,
        }
    }

    // The clipboard, the selection, and dragging out.

    fn source(
        &self,
        what: &Arc<Payload>,
        drag: Option<u64>,
    ) -> Option<wl_data_source::WlDataSource> {
        let data = Given {
            what: what.clone(),
            drag,
        };
        let s = self
            .globals
            .data
            .as_ref()?
            .create_data_source(&self.qh, data);
        for k in what.kinds() {
            s.offer(k.into());
        }
        Some(s)
    }

    pub(super) fn copy(&mut self, what: Arc<Payload>) {
        if let (Some(d), Some(s)) = (&self.data_device, self.source(&what, None)) {
            d.set_selection(Some(&s), self.pressed);
        }
    }

    pub(super) fn select(&mut self, what: Option<Arc<Payload>>) {
        let (Some(m), Some(d)) = (&self.extras.primary, &self.primary) else {
            return;
        };
        let source = what.map(|p| {
            let s = m.create_source(&self.qh, p.clone());
            for k in p.kinds() {
                s.offer(k.into());
            }
            s
        });
        d.set_selection(source.as_ref(), self.pressed);
    }

    fn paste(&mut self) {
        let Some((offer, kinds)) = &self.clipboard else {
            return;
        };
        let text = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
        let Some(kind) = text.into_iter().find(|t| kinds.iter().any(|k| k == t)) else {
            return;
        };
        let Some((read, write)) = super::pipe() else {
            return;
        };
        offer.receive(kind.into(), write.as_fd());
        drop(write);
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let file = std::fs::File::from(read);
            let _ = std::io::Read::read_to_end(&mut std::io::Read::take(file, 16 << 20), &mut text);
            let text = String::from_utf8_lossy(&text).into_owned();
            desktop::run(move || super::super::pasted(&text));
        });
    }

    pub(super) fn drag_out(&mut self, id: u64, what: &Arc<Payload>, picture: Option<Icon>) {
        let Some(w) = self.windows.get(&id).cloned() else {
            return;
        };
        let (Some(d), Some(s)) = (self.data_device.clone(), self.source(what, Some(id))) else {
            return;
        };
        if s.version() >= 3 {
            s.set_actions(DndAction::Copy);
        }
        let scale = w.scale();
        let size = (64.0 * scale).round() as u32;
        let p = picture.and_then(|i| desktop::draw::picture(&i, size)?.fit(size));
        let icon = p.map(|p| (self.surface(Where::Picture), p));
        let under = icon.as_ref().map(|i| &i.0 .0);
        d.start_drag(Some(&s), &w.surface, under, self.pressed);
        if let Some(((surface, viewport), p)) = icon {
            let to = |a: u8, k: u8| (u16::from(a) * u16::from(k) / 255) as u8;
            let argb: Vec<u8> = p
                .rgba
                .chunks_exact(4)
                .flat_map(|c| [to(c[2], c[3]), to(c[1], c[3]), to(c[0], c[3]), c[3]])
                .collect();
            if let Some(b) = self.buffer(&argb, p.width as i32, p.height as i32) {
                if let Some(v) = &viewport {
                    v.set_destination(64, 64);
                }
                surface.attach(Some(&b), 0, 0);
                surface.damage(0, 0, i32::MAX, i32::MAX);
                surface.commit();
            }
            self.dragged = Some((surface, viewport));
        }
        // The release goes to whoever it is let go over.
        w.tell(WindowEvent::MouseInput {
            state: ElementState::Released,
            button: MouseButton::Left,
        });
    }

    fn drag_over(&mut self, window: u64, taken: bool) {
        if let Some((s, v)) = self.dragged.take() {
            if let Some(v) = v {
                v.destroy();
            }
            s.destroy();
        }
        let window_id = WindowId(window);
        dispatch::send(Event::Desktop(DesktopEvent::DragEnded { window_id, taken }));
    }

    // Names, pictures, displays.

    pub(super) fn parent(&mut self, over: Option<u64>, then: Parent) {
        let w = over.and_then(|id| self.windows.get(&id).cloned());
        let (Some(w), Some(e)) = (w, &self.extras.foreign) else {
            return then(String::new());
        };
        if let Some((_, Some(name))) = &*w.exported.borrow() {
            return then(name.clone());
        }
        let id = w.state.id.0;
        w.exported
            .borrow_mut()
            .get_or_insert_with(|| (e.export_toplevel(w.top(), &self.qh, id), None));
        self.parents.push((id, then));
    }

    pub(super) fn set_icon(&mut self, icon: Option<&Icon>) {
        let Some(m) = self.extras.icons.clone() else {
            return;
        };
        let new = icon.and_then(|i| {
            let p = desktop::draw::picture(i, 256)?.fit(256)?;
            let to = |a: u8, k: u8| (u16::from(a) * u16::from(k) / 255) as u8;
            let argb: Vec<u8> = p
                .rgba
                .chunks_exact(4)
                .flat_map(|c| [to(c[2], c[3]), to(c[1], c[3]), to(c[0], c[3]), c[3]])
                .collect();
            let n = p.width as i32;
            // It may be read for as long as the icon is there: kept.
            let b = self.buffer(&argb, n, n)?;
            let i = m.create_icon(&self.qh, ());
            i.add_buffer(&b, 1);
            Some(i)
        });
        for w in self.windows.values() {
            if let Some(Shell::Plain { toplevel, .. }) = w.shell.get() {
                m.set_icon(toplevel, new.as_ref());
            }
        }
        if let Some(i) = new {
            i.destroy();
        }
    }

    /// What of a window's looks is no part's.
    pub(super) fn apply_looks(&mut self, w: &Win, l: &Looks) {
        let qh = self.qh.clone();
        let c = &self.globals.compositor;
        if l.click_through {
            let none = c.create_region(&qh, ());
            w.surface.set_input_region(Some(&none));
            none.destroy();
        } else {
            w.surface.set_input_region(None);
        }
        if let Some(m) = &self.extras.alpha
            && (l.opacity < 1.0 || w.alpha.borrow().is_some())
        {
            let mut a = w.alpha.borrow_mut();
            let a = a.get_or_insert_with(|| m.get_surface(&w.surface, &qh, ()));
            a.set_multiplier(multiplier(l.opacity));
        }
        if self.extras.alpha.is_none() && l.opacity < w.opacity.get() {
            log::warn!("this compositor can make no window see-through as a whole");
        }
        // Each surface has its own.
        if w.opacity.replace(l.opacity) != l.opacity && self.stage.frame(w.state.id.0).is_some() {
            self.dress(w.state.id.0);
        }
        w.max
            .set(l.max_size.map(|s| (s.width as i32, s.height as i32)));
        w.limits();
        w.state.redraw.store(true, Ordering::Release);
    }

    pub(super) fn displays(&self) -> Vec<Display> {
        let one = |o: &wayland_client::protocol::wl_output::WlOutput| {
            let d = o.data::<Output>()?;
            let at = d.at.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let scale = f64::from(d.scale.load(Ordering::Relaxed).max(1));
            let (pw, ph) = (f64::from(at.pixels.0), f64::from(at.pixels.1));
            let size = at.logical.map_or((pw / scale, ph / scale), |s| {
                (f64::from(s.0), f64::from(s.1))
            });
            let area = Area::new(f64::from(at.place.0), f64::from(at.place.1), size.0, size.1);
            Some(Display {
                id: d.name,
                name: at.name,
                area,
                // What its bars take is not told.
                free: area,
                // With fractions, where the size says so.
                scale: if size.0 > 0.0 { pw / size.0 } else { scale },
                refresh_rate: d.millihertz.load(Ordering::Relaxed) as f32 / 1000.0,
                headroom: 1.0,
                beside_notch: None,
            })
        };
        self.outputs.iter().filter_map(one).collect()
    }
}

/// Where a display is, and how large.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct At {
    pub(super) name: String,
    pub(super) place: (i32, i32),
    pub(super) pixels: (i32, i32),
    pub(super) logical: Option<(i32, i32)>,
}

/// What a source gives, and the window it was dragged out of.
pub(super) struct Given {
    what: Arc<Payload>,
    drag: Option<u64>,
}

/// On a thread: the other program reads when it likes, and a promise may take
/// long to write.
fn give(what: &Arc<Payload>, kind: String, to: OwnedFd) {
    let what = what.clone();
    std::thread::spawn(move || {
        let _ = std::fs::File::from(to).write_all(&what.data(&kind));
    });
}

impl Dispatch<wl_data_source::WlDataSource, Given> for App {
    fn event(
        app: &mut Self,
        source: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        given: &Given,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_data_source::Event as E;
        match event {
            E::Send { mime_type, fd } => give(&given.what, mime_type, fd),
            E::Cancelled => {
                source.destroy();
                if let Some(w) = given.drag {
                    app.drag_over(w, false);
                }
            }
            E::DndFinished => {
                source.destroy();
                if let Some(w) = given.drag {
                    app.drag_over(w, true);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Arc<Payload>> for App {
    fn event(
        _: &mut Self,
        source: &ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        what: &Arc<Payload>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_primary_selection_source_v1::Event as E;
        match event {
            E::Send { mime_type, fd } => give(what, mime_type, fd),
            E::Cancelled => source.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Others' selections are not read.
        if let zwp_primary_selection_device_v1::Event::Selection { id: Some(offer) } = event {
            offer.destroy();
        }
    }
    wayland_client::event_created_child!(App, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (ZwpPrimarySelectionOfferV1, ()),
    ]);
}

impl Dispatch<wl_buffer::WlBuffer, Shot> for App {
    fn event(
        _: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &Shot,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            buffer.destroy();
        }
    }
}

impl Dispatch<XdgSurface, Where> for App {
    fn event(
        app: &mut Self,
        surface: &XdgSurface,
        event: xdg_surface::Event,
        at: &Where,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            if let Where::Spot(spot) = at {
                app.paint(*spot, true);
            }
        }
    }
}

impl Dispatch<XdgPopup, usize> for App {
    fn event(
        app: &mut Self,
        _: &XdgPopup,
        event: xdg_popup::Event,
        depth: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_popup::Event::PopupDone = event {
            let asks = app.stage.close(*depth);
            app.do_asks(asks);
        }
    }
}

impl Dispatch<XdgToplevel, Where> for App {
    fn event(
        app: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        at: &Where,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (xdg_toplevel::Event::Close, Where::Spot(Spot::Alert(id))) = (event, at) {
            let asks = app.stage.give_up(*id);
            app.do_asks(asks);
        }
    }
}

impl Dispatch<ZxdgExportedV2, u64> for App {
    fn event(
        app: &mut Self,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zxdg_exported_v2::Event::Handle { handle } = event else {
            return;
        };
        let name = format!("wayland:{handle}");
        if let Some(w) = app.windows.get(id)
            && let Some(e) = &mut *w.exported.borrow_mut()
        {
            e.1 = Some(name.clone());
        }
        let (now, later) = std::mem::take(&mut app.parents)
            .into_iter()
            .partition(|p| p.0 == *id);
        app.parents = later;
        let now: Vec<(u64, Parent)> = now;
        for (_, then) in now {
            then(name.clone());
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for App {
    fn event(
        app: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        of: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zxdg_output_v1::Event as E;
        let all = app.outputs.iter().filter_map(|o| o.data::<Output>());
        let Some(d) = all.into_iter().find(|d| d.name == *of) else {
            return;
        };
        let mut at = d.at.lock().unwrap_or_else(|e| e.into_inner());
        match event {
            E::LogicalPosition { x, y } => at.place = (x, y),
            E::LogicalSize { width, height } => at.logical = Some((width, height)),
            E::Name { name } => at.name = name,
            _ => {}
        }
    }
}

delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
delegate_noop!(App: wl_subcompositor::WlSubcompositor);
delegate_noop!(App: wl_subsurface::WlSubsurface);
delegate_noop!(App: XdgPositioner);
delegate_noop!(App: XdgActivationV1);
delegate_noop!(App: XdgWmDialogV1);

/// The word for a window of ours to come forward, asked for by it.
impl Dispatch<XdgActivationTokenV1, u64> for App {
    fn event(
        app: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token: word } = event {
            if let (Some(a), Some(w)) = (&app.extras.activation, app.windows.get(id)) {
                a.activate(word, w.top());
            }
            token.destroy();
        }
    }
}
delegate_noop!(App: XdgDialogV1);
delegate_noop!(App: ZxdgExporterV2);
delegate_noop!(App: ignore XdgToplevelIconManagerV1);
delegate_noop!(App: XdgToplevelIconV1);
delegate_noop!(App: WpAlphaModifierV1);
delegate_noop!(App: WpAlphaModifierSurfaceV1);
delegate_noop!(App: ZxdgOutputManagerV1);
delegate_noop!(App: ZwpPrimarySelectionDeviceManagerV1);
delegate_noop!(App: ignore ZwpPrimarySelectionOfferV1);

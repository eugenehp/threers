//! Drawing with the libraries every Linux desktop draws with: cairo, pango,
//! librsvg and gdk-pixbuf. None is linked. Without the first two there are
//! no panes, bars and menus; without the others, fewer pictures.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_long, c_uchar, c_uint, c_void, CString};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

pub(in super::super) use super::pixels::{Frames, Pixels};
use crate::desktop::{Icon, IconFrom};

type P = *mut c_void;

/// The functions of a library, by their names and the types its headers
/// give them.
macro_rules! library {
    ($lib:ident, $file:literal: $($name:ident($($arg:ty),*) $(-> $ret:ty)?;)+) => {
        #[derive(Clone, Copy)]
        struct $lib { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)+ }
        impl $lib {
            fn open() -> Option<Self> {
                // SAFETY: a library's start-up code, and functions by the
                // names and types its header gives. It is never closed.
                unsafe {
                    let lib = libc::dlopen($file.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL);
                    if lib.is_null() {
                        log::debug!("no {:?}", $file);
                        return None;
                    }
                    Some(Self { $($name: {
                        let f = libc::dlsym(lib, concat!(stringify!($name), "\0").as_ptr().cast());
                        if f.is_null() {
                            log::debug!("no {}", stringify!($name));
                            return None;
                        }
                        std::mem::transmute::<P, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(f)
                    },)+ })
                }
            }
        }
    };
}

library! { Cairo, c"libcairo.so.2":
    cairo_image_surface_create(c_int, c_int, c_int) -> P;
    cairo_image_surface_create_from_png_stream(unsafe extern "C" fn(P, *mut c_uchar, c_uint) -> c_int, P) -> P;
    cairo_image_surface_get_width(P) -> c_int;
    cairo_image_surface_get_height(P) -> c_int;
    cairo_image_surface_get_stride(P) -> c_int;
    cairo_image_surface_get_data(P) -> *mut u8;
    cairo_surface_status(P) -> c_int;
    cairo_surface_flush(P);
    cairo_surface_mark_dirty(P);
    cairo_surface_destroy(P);
    cairo_create(P) -> P;
    cairo_destroy(P);
    cairo_save(P);
    cairo_restore(P);
    cairo_translate(P, f64, f64);
    cairo_scale(P, f64, f64);
    cairo_rotate(P, f64);
    cairo_new_sub_path(P);
    cairo_close_path(P);
    cairo_move_to(P, f64, f64);
    cairo_line_to(P, f64, f64);
    cairo_rectangle(P, f64, f64, f64, f64);
    cairo_arc(P, f64, f64, f64, f64, f64);
    cairo_fill(P);
    cairo_stroke(P);
    cairo_clip(P);
    cairo_set_line_width(P, f64);
    cairo_set_line_cap(P, c_int);
    cairo_set_operator(P, c_int);
    cairo_set_source_rgba(P, f64, f64, f64, f64);
    cairo_set_source_surface(P, P, f64, f64);
    cairo_mask_surface(P, P, f64, f64);
    cairo_paint(P);
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Extents {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
}

library! { Pango, c"libpangocairo-1.0.so.0":
    pango_cairo_create_layout(P) -> P;
    pango_cairo_show_layout(P, P);
    pango_font_description_from_string(*const c_char) -> P;
    pango_font_description_free(P);
    pango_font_description_set_weight(P, c_int);
    pango_font_description_get_size(P) -> c_int;
    pango_font_description_set_size(P, c_int);
    pango_layout_set_font_description(P, P);
    pango_layout_set_text(P, *const c_char, c_int);
    pango_layout_set_width(P, c_int);
    pango_layout_set_ellipsize(P, c_int);
    pango_layout_set_single_paragraph_mode(P, c_int);
    pango_layout_get_pixel_extents(P, *mut Extents, *mut Extents);
    pango_layout_index_to_pos(P, c_int, *mut Extents);
    pango_layout_xy_to_index(P, c_int, c_int, *mut c_int, *mut c_int) -> c_int;
    g_object_unref(P);
}

#[repr(C)]
struct Viewport {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

library! { Rsvg, c"librsvg-2.so.2":
    rsvg_handle_new_from_data(*const u8, usize, *mut P) -> P;
    rsvg_handle_render_document(P, P, *const Viewport, *mut P) -> c_int;
    g_object_unref(P);
}

library! { Pixbuf, c"libgdk_pixbuf-2.0.so.0":
    gdk_pixbuf_loader_new() -> P;
    gdk_pixbuf_loader_write(P, *const u8, usize, *mut P) -> c_int;
    gdk_pixbuf_loader_close(P, *mut P) -> c_int;
    gdk_pixbuf_loader_get_animation(P) -> P;
    gdk_pixbuf_animation_is_static_image(P) -> c_int;
    gdk_pixbuf_animation_get_static_image(P) -> P;
    gdk_pixbuf_animation_get_iter(P, *const [c_long; 2]) -> P;
    gdk_pixbuf_animation_iter_get_delay_time(P) -> c_int;
    gdk_pixbuf_animation_iter_get_pixbuf(P) -> P;
    gdk_pixbuf_animation_iter_advance(P, *const [c_long; 2]) -> c_int;
    gdk_pixbuf_get_width(P) -> c_int;
    gdk_pixbuf_get_height(P) -> c_int;
    gdk_pixbuf_get_rowstride(P) -> c_int;
    gdk_pixbuf_get_n_channels(P) -> c_int;
    gdk_pixbuf_get_pixels(P) -> *const u8;
    g_object_unref(P);
}

fn cairo() -> Option<Cairo> {
    static C: OnceLock<Option<Cairo>> = OnceLock::new();
    *C.get_or_init(Cairo::open)
}
fn pango() -> Option<Pango> {
    static C: OnceLock<Option<Pango>> = OnceLock::new();
    *C.get_or_init(Pango::open)
}
fn rsvg() -> Option<Rsvg> {
    static C: OnceLock<Option<Rsvg>> = OnceLock::new();
    *C.get_or_init(Rsvg::open)
}
fn pixbuf() -> Option<Pixbuf> {
    static C: OnceLock<Option<Pixbuf>> = OnceLock::new();
    *C.get_or_init(Pixbuf::open)
}

/// Whether anything can be drawn.
pub(in super::super) fn can() -> bool {
    cairo().is_some() && pango().is_some()
}

const PANGO: f64 = 1024.0;

pub(super) type Rgba = [f64; 4];

/// Pixels, and what draws on them. Lengths are logical, `scale` pixels each.
pub(in super::super) struct Canvas {
    c: Cairo,
    p: Pango,
    surface: P,
    cr: P,
    pub(in super::super) width: u32,
    pub(in super::super) height: u32,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: ours, and used no more.
        unsafe {
            (self.c.cairo_destroy)(self.cr);
            (self.c.cairo_surface_destroy)(self.surface);
        }
    }
}

/// How a line of text is to be.
#[derive(Clone, Copy, Default)]
pub(super) struct Style {
    pub(super) bold: bool,
    /// Of the usual size; 0 is 1.
    pub(super) size: f64,
}

// SAFETY, for all of it: cairo and pango are given objects of theirs made
// here, on this thread, and freed where they are made or in `drop`.
impl Canvas {
    pub(in super::super) fn new(width: u32, height: u32, scale: f64) -> Option<Self> {
        let (c, p) = (cairo()?, pango()?);
        let (width, height) = (width.clamp(1, 16384), height.clamp(1, 16384));
        unsafe {
            let surface = (c.cairo_image_surface_create)(0, width as c_int, height as c_int);
            if (c.cairo_surface_status)(surface) != 0 {
                (c.cairo_surface_destroy)(surface);
                return None;
            }
            let cr = (c.cairo_create)(surface);
            (c.cairo_scale)(cr, scale, scale);
            Some(Self {
                c,
                p,
                surface,
                cr,
                width,
                height,
            })
        }
    }

    /// Premultiplied, blue first, a row after another with nothing between:
    /// what a Wayland buffer and an X image are.
    pub(in super::super) fn pixels(&self) -> &[u8] {
        // At four bytes a pixel cairo's rows have no padding.
        unsafe {
            (self.c.cairo_surface_flush)(self.surface);
            let data = (self.c.cairo_image_surface_get_data)(self.surface);
            std::slice::from_raw_parts(data, self.width as usize * self.height as usize * 4)
        }
    }

    pub(super) fn saved(&self, draw: impl FnOnce()) {
        unsafe {
            (self.c.cairo_save)(self.cr);
            draw();
            (self.c.cairo_restore)(self.cr);
        }
    }
    pub(super) fn translate(&self, x: f64, y: f64) {
        unsafe { (self.c.cairo_translate)(self.cr, x, y) }
    }
    pub(super) fn clip(&self, x: f64, y: f64, w: f64, h: f64) {
        unsafe {
            (self.c.cairo_rectangle)(self.cr, x, y, w, h);
            (self.c.cairo_clip)(self.cr);
        }
    }
    fn color(&self, c: Rgba) {
        unsafe { (self.c.cairo_set_source_rgba)(self.cr, c[0], c[1], c[2], c[3]) }
    }
    /// Everything, in place of what was there.
    pub(super) fn clear(&self, c: Rgba) {
        self.color(c);
        unsafe {
            (self.c.cairo_set_operator)(self.cr, 1);
            (self.c.cairo_paint)(self.cr);
            (self.c.cairo_set_operator)(self.cr, 2);
        }
    }
    pub(super) fn fill(&self, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
        self.color(c);
        unsafe {
            (self.c.cairo_rectangle)(self.cr, x, y, w, h);
            (self.c.cairo_fill)(self.cr);
        }
    }
    fn round(&self, x: f64, y: f64, w: f64, h: f64, r: [f64; 4]) {
        let most = w.min(h).max(0.0) / 2.0;
        let quarter = std::f64::consts::FRAC_PI_2;
        let corners = [
            (x + w, y, -1.0, 1.0, r[1], -1.0),
            (x + w, y + h, -1.0, -1.0, r[2], 0.0),
            (x, y + h, 1.0, -1.0, r[3], 1.0),
            (x, y, 1.0, 1.0, r[0], 2.0),
        ];
        unsafe {
            (self.c.cairo_new_sub_path)(self.cr);
            for (cx, cy, sx, sy, r, from) in corners {
                let r = r.min(most);
                let a = from * quarter;
                (self.c.cairo_arc)(self.cr, cx + sx * r, cy + sy * r, r, a, a + quarter);
            }
            (self.c.cairo_close_path)(self.cr);
        }
    }
    pub(super) fn fill_round(&self, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba) {
        self.fill_corners(x, y, w, h, [r; 4], c);
    }
    /// Radii from the top left, clockwise.
    pub(super) fn fill_corners(&self, x: f64, y: f64, w: f64, h: f64, r: [f64; 4], c: Rgba) {
        self.round(x, y, w, h, r);
        self.color(c);
        unsafe { (self.c.cairo_fill)(self.cr) }
    }
    pub(super) fn line_round(&self, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba) {
        self.round(x + 0.5, y + 0.5, w - 1.0, h - 1.0, [r; 4]);
        self.color(c);
        unsafe {
            (self.c.cairo_set_line_width)(self.cr, 1.0);
            (self.c.cairo_stroke)(self.cr);
        }
    }
    /// A stroke through points, with round ends.
    pub(super) fn line(&self, points: &[(f64, f64)], width: f64, c: Rgba) {
        self.color(c);
        unsafe {
            (self.c.cairo_set_line_width)(self.cr, width);
            (self.c.cairo_set_line_cap)(self.cr, 1);
            for (i, p) in points.iter().enumerate() {
                let to = if i == 0 {
                    self.c.cairo_move_to
                } else {
                    self.c.cairo_line_to
                };
                to(self.cr, p.0, p.1);
            }
            (self.c.cairo_stroke)(self.cr);
        }
    }

    fn with_layout<R>(
        &self,
        text: &str,
        style: Style,
        width: Option<f64>,
        wrap: bool,
        f: impl FnOnce(P) -> R,
    ) -> R {
        let (p, text) = (self.p, text.replace('\0', ""));
        unsafe {
            let layout = (p.pango_cairo_create_layout)(self.cr);
            let font = CString::new(font()).unwrap_or_default();
            let d = (p.pango_font_description_from_string)(font.as_ptr());
            if style.bold {
                (p.pango_font_description_set_weight)(d, 700);
            }
            if style.size > 0.0 {
                let size = f64::from((p.pango_font_description_get_size)(d)) * style.size;
                (p.pango_font_description_set_size)(d, size as c_int);
            }
            (p.pango_layout_set_font_description)(layout, d);
            (p.pango_font_description_free)(d);
            (p.pango_layout_set_text)(layout, text.as_ptr().cast(), text.len() as c_int);
            if !wrap {
                (p.pango_layout_set_single_paragraph_mode)(layout, 1);
            }
            if let Some(w) = width {
                (p.pango_layout_set_width)(layout, (w.max(0.0) * PANGO) as c_int);
                if !wrap {
                    (p.pango_layout_set_ellipsize)(layout, 3);
                }
            }
            let r = f(layout);
            (p.g_object_unref)(layout);
            r
        }
    }

    /// How wide and high it is, in one line unless it may wrap at a width.
    pub(super) fn measure(&self, text: &str, style: Style, wrap: Option<f64>) -> (f64, f64) {
        self.with_layout(text, style, wrap, wrap.is_some(), |l| {
            let mut e = Extents::default();
            unsafe { (self.p.pango_layout_get_pixel_extents)(l, null_mut(), &mut e) };
            (f64::from(e.width), f64::from(e.height))
        })
    }

    /// From its top left. Longer than `width`, it ends in “…” or wraps.
    pub(super) fn text(
        &self,
        text: &str,
        style: Style,
        at: (f64, f64),
        width: Option<f64>,
        wrap: bool,
        c: Rgba,
    ) {
        self.color(c);
        self.with_layout(text, style, width, wrap, |l| unsafe {
            (self.c.cairo_move_to)(self.cr, at.0, at.1);
            (self.p.pango_cairo_show_layout)(self.cr, l);
        });
    }

    /// Where a byte of a line is.
    pub(super) fn x_of(&self, text: &str, byte: usize) -> f64 {
        self.with_layout(text, Style::default(), None, false, |l| {
            let mut e = Extents::default();
            unsafe { (self.p.pango_layout_index_to_pos)(l, byte as c_int, &mut e) };
            f64::from(e.x) / PANGO
        })
    }

    /// The byte a place in a line is at.
    pub(super) fn byte_at(&self, text: &str, x: f64) -> usize {
        let at = self.with_layout(text, Style::default(), None, false, |l| {
            let (mut index, mut after) = (0, 0);
            let x = (x.max(0.0) * PANGO) as c_int;
            unsafe { (self.p.pango_layout_xy_to_index)(l, x, 1, &mut index, &mut after) };
            let index = (index.max(0) as usize).min(text.len());
            // `after` is in letters.
            text.get(index..)
                .into_iter()
                .flat_map(str::chars)
                .take(after.max(0) as usize)
                .fold(index, |i, c| i + c.len_utf8())
        });
        at.min(text.len())
    }

    /// A picture in a square, all of it in one colour if asked.
    pub(super) fn image(&self, of: &Pixels, x: f64, y: f64, size: f64, tint: Option<Rgba>) {
        let Some(s) = of.surface(self.c) else { return };
        let k = size / f64::from(of.width.max(of.height));
        self.saved(|| unsafe {
            let (w, h) = (f64::from(of.width) * k, f64::from(of.height) * k);
            (self.c.cairo_translate)(self.cr, x + (size - w) / 2.0, y + (size - h) / 2.0);
            (self.c.cairo_scale)(self.cr, k, k);
            match tint {
                Some(c) => {
                    self.color(c);
                    (self.c.cairo_mask_surface)(self.cr, s, 0.0, 0.0);
                }
                None => {
                    (self.c.cairo_set_source_surface)(self.cr, s, 0.0, 0.0);
                    (self.c.cairo_paint)(self.cr);
                }
            }
        });
        unsafe { (self.c.cairo_surface_destroy)(s) };
    }

    pub(super) fn turned(&self, x: f64, y: f64, angle: f64, draw: impl FnOnce()) {
        self.saved(|| {
            unsafe {
                (self.c.cairo_translate)(self.cr, x, y);
                (self.c.cairo_rotate)(self.cr, angle);
                (self.c.cairo_translate)(self.cr, -x, -y);
            }
            draw();
        });
    }
}

impl Pixels {
    fn surface(&self, c: Cairo) -> Option<P> {
        unsafe {
            let s = (c.cairo_image_surface_create)(0, self.width as c_int, self.height as c_int);
            if (c.cairo_surface_status)(s) != 0 {
                (c.cairo_surface_destroy)(s);
                return None;
            }
            (c.cairo_surface_flush)(s);
            let n = self.width as usize * self.height as usize * 4;
            let to = std::slice::from_raw_parts_mut((c.cairo_image_surface_get_data)(s), n);
            for (to, p) in to.chunks_exact_mut(4).zip(self.rgba.chunks_exact(4)) {
                let by = |c: u8| ((u32::from(c) * u32::from(p[3]) + 127) / 255) as u8;
                to.copy_from_slice(&[by(p[2]), by(p[1]), by(p[0]), p[3]]);
            }
            (c.cairo_surface_mark_dirty)(s);
            Some(s)
        }
    }

    /// The same in a square of this many pixels.
    pub(in super::super) fn fit(&self, size: u32) -> Option<Self> {
        if (self.width, self.height) == (size, size) {
            return Some(self.clone());
        }
        let c = Canvas::new(size, size, 1.0)?;
        // By halves first: cairo looks at few of a big picture's pixels.
        let mut from = self.clone();
        while from.width.max(from.height) >= size * 2 && from.width.min(from.height) > 1 {
            from = from.half();
        }
        c.image(&from, 0.0, 0.0, f64::from(size), None);
        Some(Self::of_bgra(size, size, size as usize * 4, c.pixels()))
    }
}

fn read_png(data: &[u8]) -> Option<Pixels> {
    struct From<'a>(&'a [u8]);
    unsafe extern "C" fn read(from: P, to: *mut c_uchar, n: c_uint) -> c_int {
        // SAFETY: the `From` below, and room for `n`.
        let (from, n) = unsafe { (&mut *from.cast::<From<'_>>(), n as usize) };
        let Some((now, rest)) = from.0.split_at_checked(n) else {
            return 10;
        };
        unsafe { std::ptr::copy_nonoverlapping(now.as_ptr(), to, n) };
        from.0 = rest;
        0
    }
    let c = cairo()?;
    let mut from = From(data);
    // SAFETY: as for `Canvas`. Its format may have no alpha, which cairo
    // leaves undefined: those are painted onto one that has.
    unsafe {
        let s = (c.cairo_image_surface_create_from_png_stream)(read, (&raw mut from).cast());
        let ok = (c.cairo_surface_status)(s) == 0;
        let (w, h) = (
            (c.cairo_image_surface_get_width)(s),
            (c.cairo_image_surface_get_height)(s),
        );
        let canvas = (ok && w > 0 && h > 0)
            .then(|| Canvas::new(w as u32, h as u32, 1.0))
            .flatten();
        if let Some(canvas) = &canvas {
            (c.cairo_set_source_surface)(canvas.cr, s, 0.0, 0.0);
            (c.cairo_paint)(canvas.cr);
        }
        (c.cairo_surface_destroy)(s);
        let canvas = canvas?;
        Some(Pixels::of_bgra(
            canvas.width,
            canvas.height,
            (c.cairo_image_surface_get_stride)(canvas.surface) as usize,
            canvas.pixels(),
        ))
    }
}

fn read_svg(data: &[u8], size: u32) -> Option<Pixels> {
    let r = rsvg()?;
    let canvas = Canvas::new(size, size, 1.0)?;
    // SAFETY: bytes that outlive the handle, which is freed here.
    unsafe {
        let mut e = null_mut();
        let h = (r.rsvg_handle_new_from_data)(data.as_ptr(), data.len(), &mut e);
        if h.is_null() {
            return None;
        }
        let v = Viewport {
            x: 0.0,
            y: 0.0,
            width: size.into(),
            height: size.into(),
        };
        let ok = (r.rsvg_handle_render_document)(h, canvas.cr, &v, &mut e);
        (r.g_object_unref)(h);
        if ok == 0 {
            return None;
        }
    }
    Some(Pixels::of_bgra(
        size,
        size,
        size as usize * 4,
        canvas.pixels(),
    ))
}

/// JPEG, GIF, and whatever else the desktop has loaders for.
fn read_any(data: &[u8]) -> Option<Frames> {
    let g = pixbuf()?;
    // SAFETY: the library's own objects, by its rules: what `get` gives is
    // its owner's.
    unsafe {
        let take = |p: P| -> Option<Pixels> {
            if p.is_null() {
                return None;
            }
            let (w, h) = ((g.gdk_pixbuf_get_width)(p), (g.gdk_pixbuf_get_height)(p));
            let (row, n) = (
                (g.gdk_pixbuf_get_rowstride)(p) as usize,
                (g.gdk_pixbuf_get_n_channels)(p) as usize,
            );
            let data = (g.gdk_pixbuf_get_pixels)(p);
            let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
            for y in 0..h as usize {
                let line = std::slice::from_raw_parts(data.add(y * row), w as usize * n);
                for p in line.chunks_exact(n) {
                    rgba.extend([p[0], p[1], p[2], if n == 4 { p[3] } else { 255 }]);
                }
            }
            Some(Pixels {
                width: w as u32,
                height: h as u32,
                rgba: rgba.into(),
            })
        };
        let loader = (g.gdk_pixbuf_loader_new)();
        let mut e = null_mut();
        let wrote = (g.gdk_pixbuf_loader_write)(loader, data.as_ptr(), data.len(), &mut e) != 0;
        let closed = (g.gdk_pixbuf_loader_close)(loader, null_mut()) != 0;
        let a = (g.gdk_pixbuf_loader_get_animation)(loader);
        let mut frames = Frames::new();
        if wrote && closed && !a.is_null() {
            if (g.gdk_pixbuf_animation_is_static_image)(a) != 0 {
                let one = take((g.gdk_pixbuf_animation_get_static_image)(a));
                frames.extend(one.map(|p| (p, Duration::ZERO)));
            } else {
                let mut now: [c_long; 2] = [0, 0];
                let first = [0, 0];
                let i = (g.gdk_pixbuf_animation_get_iter)(a, &first);
                // Once round: it goes on for ever, and does not say how many.
                while frames.len() < 256 {
                    let ms = (g.gdk_pixbuf_animation_iter_get_delay_time)(i);
                    let Some(p) = take((g.gdk_pixbuf_animation_iter_get_pixbuf)(i)) else {
                        break;
                    };
                    if frames.len() > 1 && frames[0].0 == p {
                        break;
                    }
                    let every = Duration::from_millis(ms.max(10) as u64);
                    frames.push((p, every));
                    if ms < 0 {
                        break;
                    }
                    let us = now[1] + every.as_micros() as c_long;
                    now = [now[0] + us / 1_000_000, us % 1_000_000];
                    (g.gdk_pixbuf_animation_iter_advance)(i, &now);
                }
                (g.g_object_unref)(i);
            }
        }
        (g.g_object_unref)(loader);
        (!frames.is_empty()).then_some(frames)
    }
}

fn read(data: &[u8], size: u32) -> Option<Frames> {
    let still = |p| vec![(p, Duration::ZERO)];
    if data.starts_with(b"\x89PNG") {
        return read_png(data).map(still);
    }
    let start = String::from_utf8_lossy(&data[..data.len().min(512)]).into_owned();
    if start.contains("<svg") || start.contains("<?xml") {
        return read_svg(data, size).map(still);
    }
    read_any(data)
}

/// An [`Icon`]'s pixels, big enough to be shown `size` pixels big. A name's
/// are kept.
pub(in super::super) fn frames(icon: &Icon, size: u32) -> Option<Frames> {
    match &icon.from {
        IconFrom::Rgba {
            width,
            height,
            pixels,
        } => Some(vec![(
            Pixels {
                width: *width,
                height: *height,
                rgba: pixels.clone(),
            },
            Duration::ZERO,
        )]),
        IconFrom::Bytes(b) => read(b, size),
        IconFrom::File(p) => read(&std::fs::read(p).ok()?, size),
        IconFrom::Named(n) | IconFrom::Symbol(n) => {
            type Kept = HashMap<(String, u32), Option<Pixels>>;
            thread_local!(static KEPT: RefCell<Kept> = RefCell::default());
            let key = (n.clone(), size);
            let kept = KEPT.with(|k| k.borrow().get(&key).cloned());
            let p = kept.unwrap_or_else(|| {
                let p = find(n).and_then(|f| read(&std::fs::read(f).ok()?, size));
                let p = p.and_then(|f| f.into_iter().next()).map(|f| f.0);
                KEPT.with(|k| k.borrow_mut().insert(key, p.clone()));
                p
            });
            p.map(|p| vec![(p, Duration::ZERO)])
        }
        IconFrom::Frames { frames: all, every } => {
            let all = all.iter().filter_map(|i| picture(i, size));
            let all: Frames = all.map(|p| (p, *every)).collect();
            (!all.is_empty()).then_some(all)
        }
    }
}

pub(in super::super) fn picture(icon: &Icon, size: u32) -> Option<Pixels> {
    frames(icon, size)?.into_iter().next().map(|f| f.0)
}

/// Whether it is a shape, to be drawn in the colour of the text round it.
pub(super) fn is_shape(icon: &Icon) -> bool {
    icon.colors.is_empty()
        && (icon.template
            || match &icon.from {
                IconFrom::Symbol(n) => {
                    find(n).is_some_and(|f| f.to_string_lossy().contains("symbolic"))
                }
                _ => false,
            })
}

/// What the desktop's themes call some of Apple's symbols, so that a program
/// need not have two names for each.
const NAMES: &[(&str, &str)] = &[
    ("arrow.clockwise", "view-refresh"),
    ("arrow.down", "go-down"),
    ("arrow.down.circle", "folder-download"),
    ("arrow.left", "go-previous"),
    ("arrow.right", "go-next"),
    ("arrow.triangle.2.circlepath", "emblem-synchronizing"),
    ("arrow.up", "go-up"),
    ("arrow.up.left.and.arrow.down.right", "view-fullscreen"),
    ("arrow.uturn.backward", "edit-undo"),
    ("arrow.uturn.forward", "edit-redo"),
    ("backward.end", "media-skip-backward"),
    ("bell", "preferences-system-notifications"),
    ("bookmark", "user-bookmarks"),
    ("calendar", "x-office-calendar"),
    ("camera", "camera-photo"),
    ("checkmark", "object-select"),
    ("chevron.down", "pan-down"),
    ("chevron.left", "go-previous"),
    ("chevron.right", "go-next"),
    ("chevron.up", "pan-up"),
    ("circle", "radio"),
    ("circle.fill", "media-record"),
    ("cube", "package-x-generic"),
    ("doc", "text-x-generic"),
    ("doc.on.doc", "edit-copy"),
    ("ellipsis", "view-more"),
    ("envelope", "mail-unread"),
    ("exclamationmark.triangle", "dialog-warning"),
    ("eye", "view-reveal"),
    ("eye.slash", "view-conceal"),
    ("folder", "folder"),
    ("forward.end", "media-skip-forward"),
    ("gear", "emblem-system"),
    ("gearshape", "emblem-system"),
    ("heart", "emote-love"),
    ("house", "go-home"),
    ("info.circle", "dialog-information"),
    ("line.3.horizontal", "open-menu"),
    ("link", "insert-link"),
    ("list.bullet", "view-list"),
    ("location", "find-location"),
    ("lock", "system-lock-screen"),
    ("magnifyingglass", "system-search"),
    ("minus", "list-remove"),
    ("mic", "audio-input-microphone"),
    ("moon", "weather-clear-night"),
    ("paintbrush", "applications-graphics"),
    ("pause", "media-playback-pause"),
    ("pencil", "document-edit"),
    ("person", "avatar-default"),
    ("photo", "image-x-generic"),
    ("play", "media-playback-start"),
    ("plus", "list-add"),
    ("power", "system-shutdown"),
    ("printer", "printer"),
    ("questionmark.circle", "help-browser"),
    ("scissors", "edit-cut"),
    ("scribble.variable", "document-edit"),
    ("sidebar.left", "sidebar-show"),
    ("sidebar.right", "sidebar-show-right"),
    ("slider.horizontal.3", "preferences-other"),
    ("speaker.slash", "audio-volume-muted"),
    ("speaker.wave.2", "audio-volume-high"),
    ("square.and.arrow.down", "document-save"),
    ("square.and.arrow.up", "emblem-shared"),
    ("square.grid.2x2", "view-app-grid"),
    ("star", "non-starred"),
    ("star.fill", "starred"),
    ("stop", "media-playback-stop"),
    ("sun.max", "weather-clear"),
    ("trash", "user-trash"),
    ("video", "camera-video"),
    ("wifi", "network-wireless"),
    ("xmark", "window-close"),
];

/// The name a theme may have for a symbol: its own, if it is one of a theme's.
pub(super) fn theme_name(symbol: &str) -> String {
    let plain = symbol.trim_end_matches(".fill");
    NAMES
        .iter()
        .find(|n| n.0 == symbol)
        .or_else(|| NAMES.iter().find(|n| n.0 == plain))
        .map_or_else(|| symbol.to_owned(), |n| n.1.to_owned())
}

fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let own = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let own = own.or_else(|| home.map(|h| h.join(".local/share")));
    let all = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    let all = if all.is_empty() {
        "/usr/local/share:/usr/share".into()
    } else {
        all
    };
    own.into_iter()
        .chain(all.split(':').map(PathBuf::from))
        .collect()
}

type Files = HashMap<String, (i32, PathBuf)>;

/// The pictures of the user's icon theme and of those it is based on, each
/// name's best.
fn theme() -> Rc<Files> {
    thread_local!(static THEME: RefCell<Option<(String, Rc<Files>)>> = const { RefCell::new(None) });
    fn walk(dir: &Path, depth: u32, rank: i32, all: &mut Files) {
        let Ok(list) = std::fs::read_dir(dir) else {
            return;
        };
        for e in list.flatten() {
            let path = e.path();
            if path.is_dir() {
                if depth < 4 {
                    walk(&path, depth + 1, rank, all);
                }
                continue;
            }
            let (Some(name), Some(kind)) = (path.file_stem(), path.extension()) else {
                continue;
            };
            // A drawing is any size; else the bigger the better.
            let size = if kind == "svg" {
                999
            } else if kind == "png" {
                let digits = |s: &std::ffi::OsStr| {
                    let s = s.to_string_lossy().into_owned();
                    let n: String = s.chars().take_while(char::is_ascii_digit).collect();
                    n.parse::<i32>().ok()
                };
                path.iter().filter_map(digits).next().unwrap_or(16).min(512)
            } else {
                continue;
            };
            let best = all
                .entry(name.to_string_lossy().into_owned())
                .or_insert((i32::MIN, PathBuf::new()));
            if rank + size > best.0 {
                *best = (rank + size, path);
            }
        }
    }
    let name = super::setting("org.gnome.desktop.interface", "icon-theme");
    let name = name
        .as_ref()
        .and_then(|v| v.str())
        .unwrap_or("Adwaita")
        .to_owned();
    if let Some((of, t)) = THEME.with(|t| t.borrow().clone())
        && of == name
    {
        return t;
    }
    let mut all = Files::new();
    let dirs: Vec<_> = data_dirs().iter().map(|d| d.join("icons")).collect();
    let mut order = vec![name.clone()];
    let mut i = 0;
    while i < order.len() && i < 12 {
        for d in &dirs {
            let d = d.join(&order[i]);
            let index = std::fs::read_to_string(d.join("index.theme")).unwrap_or_default();
            for l in index.lines().filter_map(|l| l.strip_prefix("Inherits=")) {
                for n in l.split(',').map(|n| n.trim().to_owned()) {
                    if !order.contains(&n) {
                        order.push(n);
                    }
                }
            }
            walk(&d, 0, -1000 * i as i32, &mut all);
        }
        i += 1;
    }
    for (i, n) in ["Adwaita", "breeze", "hicolor"].iter().enumerate() {
        if !order.iter().any(|o| o == n) {
            for d in &dirs {
                walk(&d.join(n), 0, -100_000 * (i as i32 + 1), &mut all);
            }
        }
    }
    for d in data_dirs() {
        walk(&d.join("pixmaps"), 3, -1_000_000, &mut all);
    }
    let all = Rc::new(all);
    THEME.with(|t| *t.borrow_mut() = Some((name, all.clone())));
    all
}

fn find(name: &str) -> Option<PathBuf> {
    let all = theme();
    let n = theme_name(name);
    let try_ = |n: &str| all.get(n).map(|f| f.1.clone());
    try_(&format!("{n}-symbolic")).or_else(|| try_(&n))
}

/// A symbol's name for a bar to draw it by: in one colour, if the theme has it
/// so, as the bar's own are.
pub(super) fn bar_name(symbol: &str) -> String {
    let file = find(symbol);
    let stem = file.as_deref().and_then(Path::file_stem);
    stem.map_or_else(|| theme_name(symbol), |s| s.to_string_lossy().into_owned())
}

/// The desktop's font, as pango has it: `Cantarell 11`.
fn font() -> String {
    let set = super::setting("org.gnome.desktop.interface", "font-name");
    let set = set.as_ref().and_then(|v| v.str()).map(str::to_owned);
    set.unwrap_or_else(|| "Sans 10".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_go_there_and_back() {
        if !can() {
            eprintln!("skipped: no cairo");
            return;
        }
        let rgba: Vec<u8> = (0..16u8)
            .flat_map(|i| [i * 16, 255 - i * 16, 40, if i < 8 { 255 } else { 0 }])
            .collect();
        let back = read(&super::super::pixels::png(4, 4, &rgba), 4)
            .unwrap()
            .remove(0)
            .0;
        assert_eq!((back.width, back.height), (4, 4));
        assert_eq!(back.rgba[..32], rgba[..32]);
        // What cannot be seen has no colour.
        assert!(back.rgba[32..].iter().all(|b| *b == 0));
        assert_eq!(back.fit(64).unwrap().width, 64);
        for broken in [&b"\x89PNG\r\n\x1a\nxx"[..], b"", b"<svg", b"GIF89a"] {
            assert!(read(broken, 16).is_none());
        }
    }
}

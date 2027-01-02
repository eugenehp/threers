//! Drawing with GDI+, which every Windows has, onto pixels that keep their
//! alpha. Symbols are letters of the system's icon font.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::Duration;

use windows::core::Interface;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows_sys::Win32::Graphics::GdiPlus::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use super::super::wide;
pub(in super::super) use super::pixels::{Frames, Pixels};
use crate::desktop::{Icon, IconFrom};

/// Premultiplied, and not.
const PARGB: i32 = 0xE200B;
const ARGB: i32 = 0x26200A;
/// World units: what a font and a picture are measured in here.
const PIXEL: Unit = 2;
const WORLD: Unit = 0;

/// Whether anything can be drawn.
pub(in super::super) fn can() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 0,
        };
        let mut token = 0;
        // SAFETY: filled in as asked for; it is never shut down.
        unsafe { GdiplusStartup(&mut token, &input, null_mut()) == 0 }
    })
}

pub(super) type Rgba = [f64; 4];

fn argb(c: Rgba) -> u32 {
    let b = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    b(c[3]) << 24 | b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])
}

/// Pixels, and what draws on them. Lengths are logical, `scale` pixels each.
pub(in super::super) struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
    image: *mut GpBitmap,
    g: *mut GpGraphics,
    pub(in super::super) width: u32,
    pub(in super::super) height: u32,
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: ours, and used no more.
        unsafe {
            GdipDeleteGraphics(self.g);
            GdipDisposeImage(self.image.cast());
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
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

/// A bitmap of this many pixels, its first row on top, and where they are.
unsafe fn dib(width: u32, height: u32) -> Option<(HBITMAP, *mut u8)> {
    // SAFETY: a header that says its own size, and a pointer of ours.
    unsafe {
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..zeroed()
        };
        let mut bits = null_mut();
        let b = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        (!b.is_null()).then_some((b, bits.cast()))
    }
}

const SIZE: f32 = 14.0;

/// A font by its name, kept for the program's life.
fn font(name: &'static str, size: f32, bold: bool) -> *const GpFont {
    type Kept = HashMap<(&'static str, u32, bool), *mut GpFont>;
    thread_local!(static KEPT: RefCell<Kept> = RefCell::default());
    KEPT.with(|k| {
        *k.borrow_mut()
            .entry((name, size.to_bits(), bold))
            .or_insert_with(|| {
                let (mut family, mut f) = (null_mut(), null_mut());
                let style = if bold { FontStyleBold } else { 0 };
                // SAFETY: a name that ends in nul, and pointers of ours.
                unsafe {
                    let n = wide(name);
                    if GdipCreateFontFamilyFromName(n.as_ptr(), null_mut(), &mut family) == 0 {
                        GdipCreateFont(family, size, style, PIXEL, &mut f);
                        GdipDeleteFontFamily(family);
                    }
                }
                f
            })
    })
}

fn text_font(style: Style) -> *const GpFont {
    let size = SIZE
        * if style.size > 0.0 {
            style.size as f32
        } else {
            1.0
        };
    let name = if style.bold {
        "Segoe UI Semibold"
    } else {
        "Segoe UI"
    };
    let f = font(name, size, false);
    if f.is_null() {
        font("Arial", size, style.bold)
    } else {
        f
    }
}

// SAFETY, for all of it: GDI+ is given objects of its own made here, on this
// thread, and freed where they are made or in `drop`.
impl Canvas {
    pub(in super::super) fn new(width: u32, height: u32, scale: f64) -> Option<Self> {
        if !can() {
            return None;
        }
        let (width, height) = (width.clamp(1, 16384), height.clamp(1, 16384));
        unsafe {
            let (bitmap, bits) = dib(width, height)?;
            let dc = CreateCompatibleDC(null_mut());
            let before = SelectObject(dc, bitmap);
            let (mut image, mut g) = (null_mut(), null_mut());
            let (w, h) = (width as i32, height as i32);
            GdipCreateBitmapFromScan0(w, h, w * 4, PARGB, bits, &mut image);
            GdipGetImageGraphicsContext(image.cast(), &mut g);
            let c = Self {
                dc,
                bitmap,
                before,
                bits,
                image,
                g,
                width,
                height,
            };
            if c.g.is_null() {
                return None;
            }
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            GdipScaleWorldTransform(g, scale as f32, scale as f32, 0);
            Some(c)
        }
    }

    /// To copy it from.
    pub(in super::super) fn dc(&self) -> HDC {
        unsafe { GdipFlush(self.g, 1) };
        self.dc
    }

    /// Premultiplied, blue first, a row after another with nothing between.
    pub(in super::super) fn pixels(&self) -> &[u8] {
        unsafe {
            GdipFlush(self.g, 1);
            std::slice::from_raw_parts(self.bits, self.width as usize * self.height as usize * 4)
        }
    }

    pub(super) fn saved(&self, draw: impl FnOnce()) {
        let mut state = 0;
        unsafe { GdipSaveGraphics(self.g, &mut state) };
        draw();
        unsafe { GdipRestoreGraphics(self.g, state) };
    }
    pub(super) fn translate(&self, x: f64, y: f64) {
        unsafe { GdipTranslateWorldTransform(self.g, x as f32, y as f32, 0) };
    }
    pub(super) fn clip(&self, x: f64, y: f64, w: f64, h: f64) {
        unsafe {
            GdipSetClipRect(
                self.g,
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                CombineModeIntersect,
            )
        };
    }
    fn brush(&self, c: Rgba, f: impl FnOnce(*mut GpBrush)) {
        let mut b = null_mut();
        unsafe {
            GdipCreateSolidFill(argb(c), &mut b);
            f(b.cast());
            GdipDeleteBrush(b.cast());
        }
    }
    fn pen(&self, c: Rgba, width: f64, f: impl FnOnce(*mut GpPen)) {
        let mut p = null_mut();
        unsafe {
            GdipCreatePen1(argb(c), width as f32, WORLD, &mut p);
            GdipSetPenStartCap(p, LineCapRound);
            GdipSetPenEndCap(p, LineCapRound);
            GdipSetPenLineJoin(p, LineJoinRound);
            f(p);
            GdipDeletePen(p);
        }
    }
    /// Everything, in place of what was there.
    pub(super) fn clear(&self, c: Rgba) {
        unsafe { GdipGraphicsClear(self.g, argb(c)) };
    }
    pub(super) fn fill(&self, x: f64, y: f64, w: f64, h: f64, c: Rgba) {
        self.brush(c, |b| unsafe {
            GdipFillRectangle(self.g, b, x as f32, y as f32, w as f32, h as f32);
        });
    }
    fn round(&self, x: f64, y: f64, w: f64, h: f64, r: [f64; 4], f: impl FnOnce(*mut GpPath)) {
        let most = w.min(h).max(0.0) / 2.0;
        let corners = [
            (x, y, 0.0, 0.0, r[0], 180.0),
            (x + w, y, 1.0, 0.0, r[1], 270.0),
            (x + w, y + h, 1.0, 1.0, r[2], 0.0),
            (x, y + h, 0.0, 1.0, r[3], 90.0),
        ];
        unsafe {
            let mut p = null_mut();
            GdipCreatePath(FillModeAlternate, &mut p);
            for (cx, cy, sx, sy, r, from) in corners {
                // It draws no arc of nothing.
                let d = 2.0 * r.min(most).max(0.001);
                let (x, y) = ((cx - sx * d) as f32, (cy - sy * d) as f32);
                GdipAddPathArc(p, x, y, d as f32, d as f32, from, 90.0);
            }
            GdipClosePathFigure(p);
            f(p);
            GdipDeletePath(p);
        }
    }
    pub(super) fn fill_round(&self, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba) {
        self.fill_corners(x, y, w, h, [r; 4], c);
    }
    /// Radii from the top left, clockwise.
    pub(super) fn fill_corners(&self, x: f64, y: f64, w: f64, h: f64, r: [f64; 4], c: Rgba) {
        if r == [0.0; 4] {
            return self.fill(x, y, w, h, c);
        }
        self.round(x, y, w, h, r, |p| {
            self.brush(c, |b| unsafe {
                GdipFillPath(self.g, b, p);
            });
        });
    }
    pub(super) fn line_round(&self, x: f64, y: f64, w: f64, h: f64, r: f64, c: Rgba) {
        self.round(x + 0.5, y + 0.5, w - 1.0, h - 1.0, [r; 4], |p| {
            self.pen(c, 1.0, |pen| unsafe {
                GdipDrawPath(self.g, pen, p);
            });
        });
    }
    /// A stroke through points, with round ends.
    pub(super) fn line(&self, points: &[(f64, f64)], width: f64, c: Rgba) {
        let all: Vec<PointF> = points
            .iter()
            .map(|p| PointF {
                X: p.0 as f32,
                Y: p.1 as f32,
            })
            .collect();
        self.pen(c, width, |pen| unsafe {
            GdipDrawLines(self.g, pen, all.as_ptr(), all.len() as i32);
        });
    }

    fn with_format<R>(
        &self,
        wrap: bool,
        cut: bool,
        f: impl FnOnce(*const GpStringFormat) -> R,
    ) -> R {
        const FIT_BLACK_BOX: i32 = 0x4;
        const TRAILING_SPACES: i32 = 0x800;
        const NO_WRAP: i32 = 0x1000;
        const NO_CLIP: i32 = 0x4000;
        let (mut usual, mut own) = (null_mut(), null_mut());
        unsafe {
            GdipStringFormatGetGenericTypographic(&mut usual);
            GdipCloneStringFormat(usual, &mut own);
            let flags = FIT_BLACK_BOX | TRAILING_SPACES | NO_CLIP | if wrap { 0 } else { NO_WRAP };
            GdipSetStringFormatFlags(own, flags);
            let trim = if cut {
                StringTrimmingEllipsisCharacter
            } else {
                StringTrimmingNone
            };
            GdipSetStringFormatTrimming(own, trim);
            let r = f(own);
            GdipDeleteStringFormat(own);
            r
        }
    }

    /// How wide and high it is, in one line unless it may wrap at a width.
    pub(super) fn measure(&self, text: &str, style: Style, wrap: Option<f64>) -> (f64, f64) {
        let empty = text.is_empty();
        let t: Vec<u16> = if empty { "A" } else { text }.encode_utf16().collect();
        let room = RectF {
            X: 0.0,
            Y: 0.0,
            Width: wrap.map_or(1e6, |w| w.max(1.0) as f32),
            Height: 1e6,
        };
        let size = self.with_format(wrap.is_some(), false, |f| unsafe {
            let mut out: RectF = zeroed();
            GdipMeasureString(
                self.g,
                t.as_ptr(),
                t.len() as i32,
                text_font(style),
                &room,
                f,
                &mut out,
                null_mut(),
                null_mut(),
            );
            (f64::from(out.Width), f64::from(out.Height))
        });
        (if empty { 0.0 } else { size.0 }, size.1)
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
        let t: Vec<u16> = text.encode_utf16().collect();
        if t.is_empty() {
            return;
        }
        let long = self.measure(text, style, None).0;
        // A hair's breadth is not worth a letter.
        let cut = !wrap && width.is_some_and(|w| long > w + 1.0);
        let room = RectF {
            X: at.0 as f32,
            Y: at.1 as f32,
            Width: width
                .filter(|_| wrap || cut)
                .map_or(1e6, |w| w.max(1.0) as f32),
            Height: if wrap {
                1e6
            } else {
                self.measure("A", style, None).1 as f32 + 1.0
            },
        };
        self.with_format(wrap, cut, |f| {
            self.brush(c, |b| unsafe {
                GdipDrawString(
                    self.g,
                    t.as_ptr(),
                    t.len() as i32,
                    text_font(style),
                    &room,
                    f,
                    b,
                );
            });
        });
    }

    /// Where a byte of a line is.
    pub(super) fn x_of(&self, text: &str, byte: usize) -> f64 {
        let before = text.get(..byte).unwrap_or(text);
        self.measure(before, Style::default(), None).0
    }

    /// The byte a place in a line is at.
    pub(super) fn byte_at(&self, text: &str, x: f64) -> usize {
        let ends = text.char_indices().map(|c| c.0).chain([text.len()]);
        let all: Vec<(usize, f64)> = ends.map(|i| (i, self.x_of(text, i))).collect();
        let near =
            |a: &&(usize, f64), b: &&(usize, f64)| (a.1 - x).abs().total_cmp(&(b.1 - x).abs());
        all.iter().min_by(near).map_or(0, |b| b.0)
    }

    /// A picture in a square, all of it in one colour if asked.
    pub(super) fn image(&self, of: &Pixels, x: f64, y: f64, size: f64, tint: Option<Rgba>) {
        let mut data = Vec::with_capacity(of.rgba.len());
        for p in of.rgba.as_chunks::<4>().0 {
            let (rgb, a) = match tint {
                Some(c) => (
                    [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u32),
                    (f64::from(p[3]) * c[3]).round() as u32,
                ),
                None => ([p[0], p[1], p[2]].map(u32::from), u32::from(p[3])),
            };
            let by = |c: u32| ((c * a + 127) / 255) as u8;
            data.extend([by(rgb[2]), by(rgb[1]), by(rgb[0]), a as u8]);
        }
        let k = size / f64::from(of.width.max(of.height));
        let (w, h) = (f64::from(of.width) * k, f64::from(of.height) * k);
        let (x, y) = (x + (size - w) / 2.0, y + (size - h) / 2.0);
        unsafe {
            let (mut image, mut how) = (null_mut(), null_mut());
            let (iw, ih) = (of.width as i32, of.height as i32);
            GdipCreateBitmapFromScan0(iw, ih, iw * 4, PARGB, data.as_ptr(), &mut image);
            // Its edges are not mixed with the nothing beyond them.
            GdipCreateImageAttributes(&mut how);
            GdipSetImageAttributesWrapMode(how, WrapModeTileFlipXY, 0, 0);
            GdipDrawImageRectRect(
                self.g,
                image.cast(),
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                0.0,
                0.0,
                iw as f32,
                ih as f32,
                PIXEL,
                how,
                0,
                null_mut(),
            );
            GdipDisposeImageAttributes(how);
            GdipDisposeImage(image.cast());
        }
    }

    pub(super) fn turned(&self, x: f64, y: f64, angle: f64, draw: impl FnOnce()) {
        self.saved(|| {
            self.translate(x, y);
            unsafe { GdipRotateWorldTransform(self.g, angle.to_degrees() as f32, 0) };
            self.translate(-x, -y);
            draw();
        });
    }
}

impl Pixels {
    /// The same in a square of this many pixels.
    pub(in super::super) fn fit(&self, size: u32) -> Option<Self> {
        if (self.width, self.height) == (size, size) {
            return Some(self.clone());
        }
        let c = Canvas::new(size, size, 1.0)?;
        // By halves first: fewer of a big picture's pixels are looked at.
        let mut from = self.clone();
        while from.width.max(from.height) >= size * 2 && from.width.min(from.height) > 1 {
            from = from.half();
        }
        c.image(&from, 0.0, 0.0, f64::from(size), None);
        Some(Self::of_bgra(size, size, size as usize * 4, c.pixels()))
    }

    /// For the taskbar, a window or the corner by the clock. Whoever asks
    /// destroys it.
    pub(in super::super) fn icon(&self, size: u32) -> Option<HICON> {
        let p = self.fit(size)?;
        // SAFETY: bitmaps made and freed here; the icon has copies.
        unsafe {
            let (color, bits) = dib(size, size)?;
            let to = std::slice::from_raw_parts_mut(bits, p.rgba.len());
            for (to, p) in to
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(p.rgba.as_chunks::<4>().0)
            {
                *to = [p[2], p[1], p[0], p[3]];
            }
            let mask = CreateBitmap(size as i32, size as i32, 1, 1, null());
            let i = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            });
            DeleteObject(color);
            DeleteObject(mask);
            (!i.is_null()).then_some(i)
        }
    }

    /// A bitmap of it, its alpha multiplied in.
    pub(in super::super) fn bitmap(&self) -> Option<HBITMAP> {
        // SAFETY: as above.
        unsafe {
            let (b, bits) = dib(self.width, self.height)?;
            let to = std::slice::from_raw_parts_mut(bits, self.rgba.len());
            for (to, p) in to
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(self.rgba.as_chunks::<4>().0)
            {
                let by = |c: u8| ((u32::from(c) * u32::from(p[3]) + 127) / 255) as u8;
                *to = [by(p[2]), by(p[1]), by(p[0]), p[3]];
            }
            Some(b)
        }
    }
}

/// The largest picture of an `.ico`: GDI+ takes the first, and none that is
/// kept as a PNG.
fn largest(ico: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize, n: usize| {
        let b = ico.get(at..at + n)?;
        Some(b.iter().rev().fold(0usize, |v, b| v << 8 | usize::from(*b)))
    };
    let all = 0..number(4, 2)?;
    // Its width, where 0 is 256, and then its colours.
    let best = all.map(|i| 6 + i * 16).max_by_key(|e| {
        let side = number(*e, 1).unwrap_or(1);
        (if side == 0 { 256 } else { side }, number(e + 6, 2))
    })?;
    let (size, at) = (number(best + 8, 4)?, number(best + 12, 4)?);
    let one = ico.get(at..at.checked_add(size)?)?;
    if one.starts_with(b"\x89PNG") {
        return Some(one.into());
    }
    let mut alone = vec![0, 0, 1, 0, 1, 0];
    alone.extend(ico.get(best..best + 12)?);
    alone.extend(22u32.to_le_bytes());
    alone.extend(one);
    Some(alone)
}

/// PNG, JPEG, GIF, BMP, ICO and TIFF.
fn read(data: &[u8]) -> Option<Frames> {
    let alone = data.starts_with(&[0, 0, 1, 0]).then(|| largest(data));
    let data = match &alone {
        Some(a) => a.as_ref()?,
        None => data,
    };
    if !can() || data.is_empty() {
        return None;
    }
    // SAFETY: a stream that outlives the picture read from it, and buffers of
    // the sizes asked for.
    unsafe {
        let stream = SHCreateMemStream(Some(data))?;
        let mut image = null_mut();
        if GdipCreateBitmapFromStream(stream.as_raw(), &mut image) != 0 {
            return None;
        }
        let (mut w, mut h, mut n) = (0, 0, 0);
        GdipGetImageWidth(image.cast(), &mut w);
        GdipGetImageHeight(image.cast(), &mut h);
        if GdipImageGetFrameCount(image.cast(), &FrameDimensionTime, &mut n) != 0 {
            n = 1;
        }
        // How long each stays, in hundredths of a second.
        const DELAYS: u32 = 0x5100;
        let mut size = 0;
        let mut delays: Vec<u32> = Vec::new();
        if n > 1 && GdipGetPropertyItemSize(image.cast(), DELAYS, &mut size) == 0 {
            let mut room = vec![0usize; size as usize / size_of::<usize>() + 1];
            let item = room.as_mut_ptr().cast::<PropertyItem>();
            if GdipGetPropertyItem(image.cast(), DELAYS, size, item) == 0 {
                let (p, n) = ((*item).value.cast::<u32>(), (*item).length as usize / 4);
                delays = (0..n).map(|i| p.add(i).read_unaligned()).collect();
            }
        }
        let mut all = Frames::new();
        for i in 0..n.clamp(1, 256) {
            if n > 1 {
                GdipImageSelectActiveFrame(image.cast(), &FrameDimensionTime, i);
            }
            let mut d: BitmapData = zeroed();
            if GdipBitmapLockBits(image, null(), ImageLockModeRead as u32, ARGB, &mut d) != 0 {
                break;
            }
            let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
            for y in 0..h as isize {
                let row = d.Scan0.cast::<u8>().offset(y * d.Stride as isize);
                let row = std::slice::from_raw_parts(row, w as usize * 4);
                rgba.extend(
                    row.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|p| [p[2], p[1], p[0], p[3]]),
                );
            }
            GdipBitmapUnlockBits(image, &mut d);
            let every = if n > 1 {
                // None said is a tenth of a second, as browsers have it.
                let cs = delays.get(i as usize).copied().filter(|d| *d > 1);
                Duration::from_millis(u64::from(cs.unwrap_or(10)) * 10)
            } else {
                Duration::ZERO
            };
            let p = Pixels {
                width: w,
                height: h,
                rgba: rgba.into(),
            };
            all.push((p, every));
        }
        GdipDisposeImage(image.cast());
        (!all.is_empty()).then_some(all)
    }
}

/// An [`Icon`]'s pixels, big enough to be shown `size` pixels big. A name's
/// are kept.
pub(in super::super) fn frames(icon: &Icon, size: u32) -> Option<Frames> {
    let still = |p| vec![(p, Duration::ZERO)];
    match &icon.from {
        IconFrom::Rgba {
            width,
            height,
            pixels,
        } => Some(still(Pixels {
            width: *width,
            height: *height,
            rgba: pixels.clone(),
        })),
        IconFrom::Bytes(b) => read(b),
        IconFrom::File(p) => read(&std::fs::read(p).ok()?),
        // Beside the program.
        IconFrom::Named(n) => {
            let dir = std::env::current_exe().ok()?;
            let dir = dir.parent()?;
            let all = ["", ".png", ".ico", ".gif", ".jpg"].map(|e| dir.join(format!("{n}{e}")));
            let data = all.iter().find_map(|p| std::fs::read(p).ok())?;
            read(&data)
        }
        IconFrom::Symbol(n) => {
            type Kept = HashMap<(char, u32), Option<Pixels>>;
            thread_local!(static KEPT: RefCell<Kept> = RefCell::default());
            let g = glyph(n)?;
            let kept = KEPT.with(|k| k.borrow().get(&(g, size)).cloned());
            kept.unwrap_or_else(|| {
                let p = letter(g, size);
                KEPT.with(|k| k.borrow_mut().insert((g, size), p.clone()));
                p
            })
            .map(still)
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

/// One as it is shown outside a window of ours, where nobody colours it: a
/// shape is dark on a light bar, and light on a dark one.
pub(super) fn colored(icon: &Icon, size: u32, dark: bool) -> Option<Frames> {
    let all = frames(icon, size)?;
    let tint = match icon.colors.first() {
        Some(c) => c.map(|v| f64::from(v) / 255.0),
        None if is_shape(icon) => [[0.1, 0.1, 0.1, 1.0], [1.0; 4]][usize::from(dark)],
        None => return Some(all),
    };
    let one = |(p, every): (Pixels, Duration)| {
        let c = Canvas::new(size, size, 1.0)?;
        c.image(&p, 0.0, 0.0, f64::from(size), Some(tint));
        let p = Pixels::of_bgra(size, size, size as usize * 4, c.pixels());
        Some((p, every))
    };
    all.into_iter().map(one).collect()
}

/// Whether it is a shape, to be drawn in the colour of the text round it.
pub(super) fn is_shape(icon: &Icon) -> bool {
    icon.colors.is_empty() && (icon.template || matches!(icon.from, IconFrom::Symbol(_)))
}

/// A letter of the icon font, black.
fn letter(g: char, size: u32) -> Option<Pixels> {
    // Windows 11's, and 10's.
    let fonts = ["Segoe Fluent Icons", "Segoe MDL2 Assets"];
    let f = fonts.map(|n| font(n, size as f32, false));
    let f = f.into_iter().find(|f| !f.is_null())?;
    let c = Canvas::new(size, size, 1.0)?;
    let mut buf = [0u16; 2];
    let t = g.encode_utf16(&mut buf);
    let room = RectF {
        X: 0.0,
        Y: 0.0,
        Width: size as f32 * 2.0,
        Height: size as f32 * 2.0,
    };
    c.with_format(false, false, |how| {
        c.brush([0.0, 0.0, 0.0, 1.0], |b| unsafe {
            GdipSetTextRenderingHint(c.g, TextRenderingHintAntiAlias);
            GdipDrawString(c.g, t.as_ptr(), t.len() as i32, f, &room, how, b);
        });
    });
    let p = Pixels::of_bgra(size, size, size as usize * 4, c.pixels());
    p.rgba.iter().any(|b| *b != 0).then_some(p)
}

/// Which letter is which of Apple's symbols. One of the font's own may be
/// named by itself, as `"\u{E768}"`.
const NAMES: &[(&str, u16)] = &[
    ("arrow.clockwise", 0xE72C),
    ("arrow.down", 0xE74B),
    ("arrow.down.circle", 0xE896),
    ("arrow.left", 0xE72B),
    ("arrow.right", 0xE72A),
    ("arrow.triangle.2.circlepath", 0xE895),
    ("arrow.up", 0xE74A),
    ("arrow.up.left.and.arrow.down.right", 0xE740),
    ("arrow.uturn.backward", 0xE7A7),
    ("arrow.uturn.forward", 0xE7A6),
    ("backward.end", 0xE892),
    ("bell", 0xEA8F),
    ("bookmark", 0xE8A4),
    ("calendar", 0xE787),
    ("camera", 0xE722),
    ("checkmark", 0xE73E),
    ("chevron.down", 0xE70D),
    ("chevron.left", 0xE76B),
    ("chevron.right", 0xE76C),
    ("chevron.up", 0xE70E),
    ("circle", 0xEA3A),
    ("circle.fill", 0xEA3B),
    ("cube", 0xF158),
    ("doc", 0xE8A5),
    ("doc.on.doc", 0xE8C8),
    ("ellipsis", 0xE712),
    ("envelope", 0xE715),
    ("exclamationmark.triangle", 0xE7BA),
    ("eye", 0xE890),
    ("eye.slash", 0xED1A),
    ("folder", 0xE8B7),
    ("forward.end", 0xE893),
    ("gear", 0xE713),
    ("gearshape", 0xE713),
    ("heart", 0xEB51),
    ("heart.fill", 0xEB52),
    ("house", 0xE80F),
    ("info.circle", 0xE946),
    ("line.3.horizontal", 0xE700),
    ("link", 0xE71B),
    ("list.bullet", 0xE8FD),
    ("location", 0xE81D),
    ("lock", 0xE72E),
    ("magnifyingglass", 0xE721),
    ("minus", 0xE738),
    ("mic", 0xE720),
    ("moon", 0xE708),
    ("paintbrush", 0xE790),
    ("pause", 0xE769),
    ("pencil", 0xE70F),
    ("person", 0xE77B),
    ("photo", 0xE8B9),
    ("play", 0xE768),
    ("plus", 0xE710),
    ("power", 0xE7E8),
    ("printer", 0xE749),
    ("questionmark.circle", 0xE897),
    ("scissors", 0xE8C6),
    ("scribble.variable", 0xE76D),
    ("sidebar.left", 0xE90C),
    ("sidebar.right", 0xE90D),
    ("slider.horizontal.3", 0xE9E9),
    ("speaker.slash", 0xE74F),
    ("speaker.wave.2", 0xE767),
    ("square.and.arrow.down", 0xE74E),
    ("square.and.arrow.up", 0xE72D),
    ("square.grid.2x2", 0xF0E2),
    ("star", 0xE734),
    ("star.fill", 0xE735),
    ("stop", 0xE71A),
    ("sun.max", 0xE706),
    ("trash", 0xE74D),
    ("video", 0xE714),
    ("wifi", 0xE701),
    ("xmark", 0xE711),
];

fn glyph(name: &str) -> Option<char> {
    let mut all = name.chars();
    if let (Some(c @ '\u{E000}'..='\u{F8FF}'), None) = (all.next(), all.next()) {
        return Some(c);
    }
    let plain = name.trim_end_matches(".fill");
    let of = |n: &str| NAMES.iter().find(|k| k.0 == n).map(|k| k.1);
    char::from_u32(of(name).or_else(|| of(plain))?.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_go_there_and_back() {
        let rgba: Vec<u8> = (0..16u8)
            .flat_map(|i| [i * 16, 255 - i * 16, 40, if i < 8 { 255 } else { 0 }])
            .collect();
        let back = read(&super::super::pixels::png(4, 4, &rgba))
            .unwrap()
            .remove(0)
            .0;
        assert_eq!((back.width, back.height), (4, 4));
        assert_eq!(back.rgba[..32], rgba[..32]);
        assert_eq!(back.fit(64).unwrap().width, 64);
        for broken in [&b"\x89PNG\r\n\x1a\nxx"[..], b"", b"<svg", b"GIF89a"] {
            assert!(read(broken).is_none());
        }
    }

    #[test]
    fn symbols_are_letters_the_font_has() {
        for (name, _) in NAMES {
            assert!(frames(&Icon::symbol(*name), 32).is_some(), "{name}");
        }
        assert!(frames(&"play.fill".into(), 16).is_some());
        assert!(frames(&"\u{E768}".into(), 16).is_some());
        assert!(frames(&"no.such.symbol".into(), 16).is_none());
    }

    #[test]
    fn a_place_in_a_line_is_a_letter() {
        let c = Canvas::new(1, 1, 1.0).unwrap();
        let t = "M4 日本 a ";
        for (i, _) in t.char_indices() {
            assert_eq!(c.byte_at(t, c.x_of(t, i)), i);
        }
        assert!(
            c.x_of(t, t.len()) > c.x_of(t, t.len() - 1),
            "a space is as wide as it is"
        );
        assert_eq!(c.byte_at(t, 1e5), t.len());
    }
}

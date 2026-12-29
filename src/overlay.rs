//! Immediate-mode 2D drawing over the 3D view — p5's `rect`, `circle`, `line`
//! and `text`, for HUDs, labels, axes, plots and debug read-outs.
//!
//! Every project reaches this point: the render is right and now something has
//! to be written on top of it. The frame counter, the name of the thing under
//! the cursor, a legend for the colour ramp, a box around the selection. None
//! of that is 3D, and doing it in 3D — a textured quad per glyph, billboarded,
//! depth-disabled, re-uploaded when the string changes — is a disproportionate
//! amount of machinery for a line of text.
//!
//! So this is a CPU canvas of straight RGBA8 that
//! [`Renderer::draw_overlay`](crate::Renderer::draw_overlay) composites over an
//! already-rendered frame, uploading only the rows that changed.
//! [`crate::sketch`] wires it up for you — clear, draw, composite, once per
//! frame.
//!
//! ```
//! use threers::overlay::Overlay;
//! use threers::prelude::*;
//!
//! let mut o = Overlay::new(320, 200);
//! o.fill_alpha(Color::BLACK, 0.5);
//! o.rect(8.0, 8.0, 140.0, 48.0);
//! o.no_fill();
//! o.stroke(Color::from_hex(0x33ff99));
//! o.stroke_weight(2.0);
//! o.circle(80.0, 120.0, 30.0);
//! o.line(8.0, 190.0, 312.0, 190.0);
//! assert!(o.touched());
//! assert_eq!(o.pixels().len(), 320 * 200 * 4);
//! ```
//!
//! # State, not arguments
//!
//! `fill`/`stroke`/`stroke_weight` are sticky, the way p5's are, so a run of
//! shapes in one style is a run of one-line calls. The alternative — colour and
//! width on every call — reads worse at the call site for the common case of
//! drawing twenty things the same way.
//!
//! # Two things it gets right that are easy to get wrong
//!
//! Edges are anti-aliased from a signed distance field rather than sampled:
//! each primitive is one distance function, coverage is `0.5 - d` clamped, and
//! every shape goes through the same rasteriser. One path to get right, and no
//! supersampling cost.
//!
//! Compositing happens in linear light. [`Color`] holds linear values and the
//! buffer holds sRGB bytes — what the GPU pass wants — so overlapping shapes
//! decode, mix and re-encode. Blending coverage in sRGB directly is the classic
//! source of dark fringes on anti-aliased edges and of muddy half-transparent
//! fills.

use crate::math::{Color, Vector2};
use crate::sdf::{self, d2};

/// The error function, to about 5e-4: Wallace's approximation, which the
/// GPU UI pass uses too.
pub(crate) fn erf_approx(x: f32) -> f32 {
    let (s, a) = (x.signum(), x.abs());
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    let t = t * t;
    s - s / (t * t)
}

/// How much of the pixel at `p` a rounded box `(x, y, width, height,
/// radius)` covers.
fn rounded_cover((x, y, w, h, r): (f32, f32, f32, f32, f32), p: (f32, f32)) -> f32 {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let dx = (p.0 - x - w / 2.0).abs() - (w / 2.0 - r);
    let dy = (p.1 - y - h / 2.0).abs() - (h / 2.0 - r);
    let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
    (0.5 - d).clamp(0.0, 1.0)
}

/// How much of a box shadow covers `point`: the rounded box `(x0, y0, x1,
/// y1)` with corner `radius`, blurred by `sigma`. Wallace's closed form; see
/// [`Overlay::shadow`].
pub(crate) fn shadow_coverage(
    b: (f32, f32, f32, f32),
    point: (f32, f32),
    sigma: f32,
    radius: f32,
) -> f32 {
    let (cx, cy) = ((b.0 + b.2) * 0.5, (b.1 + b.3) * 0.5);
    let (hx, hy) = ((b.2 - b.0) * 0.5, (b.3 - b.1) * 0.5);
    let corner = radius.clamp(0.0, hx.min(hy));
    let (px, py) = (point.0 - cx, point.1 - cy);
    let gaussian = |v: f32| (-(v * v) / (2.0 * sigma * sigma)).exp() / (2.506_628_3 * sigma);
    let row = |x: f32, y: f32| {
        let delta = (hy - corner - y.abs()).min(0.0);
        let curved = hx - corner + (corner * corner - delta * delta).max(0.0).sqrt();
        let k = std::f32::consts::FRAC_1_SQRT_2 / sigma;
        let lo = 0.5 + 0.5 * erf_approx((x - curved) * k);
        let hi = 0.5 + 0.5 * erf_approx((x + curved) * k);
        hi - lo
    };
    let (low, high) = (py - hy, py + hy);
    let start = (-3.0 * sigma).clamp(low, high);
    let end = (3.0 * sigma).clamp(low, high);
    let step = (end - start) / 4.0;
    let mut v = start + step * 0.5;
    let mut sum = 0.0;
    for _ in 0..4 {
        sum += row(px, py - v) * gaussian(v) * step;
        v += step;
    }
    sum.clamp(0.0, 1.0)
}

/// Distance from `(px, py)` to the wave `y + a·sin(k (x − x0))`, to first
/// order: the vertical gap over the curve's slope.
pub(crate) fn wave_distance(px: f32, py: f32, x0: f32, y: f32, a: f32, k: f32) -> f32 {
    let t = k * (px - x0);
    let dy = py - (y + a * t.sin());
    let slope = a * k * t.cos();
    dy.abs() / (1.0 + slope * slope).sqrt()
}

/// Distance to a wave between `x0` and `x1`, capped round at its ends.
fn wave_centre(px: f32, py: f32, x0: f32, x1: f32, y: f32, a: f32, k: f32) -> f32 {
    let x = px.clamp(x0, x1);
    wave_distance(x, py, x0, y, a, k) + (px - x).abs()
}

/// How much of the pixel centred at `(px, py)` a wave stroke `half` either
/// side covers, by the rule strokes use ([`sdf::coverage_stroke`] over the
/// pixel's footprint). The GPU UI pass computes the same.
#[allow(clippy::too_many_arguments)]
pub(crate) fn wave_coverage(
    px: f32,
    py: f32,
    x0: f32,
    x1: f32,
    y: f32,
    a: f32,
    k: f32,
    half: f32,
) -> f32 {
    const BAND: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let f = |x: f32, y2: f32| wave_centre(x, y2, x0, x1, y, a, k) - half;
    let d = f(px, py);
    if d >= BAND {
        return 0.0;
    }
    if d <= -BAND {
        return 1.0;
    }
    let e = 0.5;
    let gx = ((f(px + e, py) - d) / e)
        .abs()
        .max(((d - f(px - e, py)) / e).abs());
    let gy = ((f(px, py + e) - d) / e)
        .abs()
        .max(((d - f(px, py - e)) / e).abs());
    let w = sdf::footprint(Vector2::new(gx, gy));
    sdf::coverage_stroke(d + half, half, w)
}

/// Where see-through colours are mixed with what is under them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BlendSpace {
    /// In linear light: physically right, and edges anti-alias evenly; a
    /// 14 % wash shows as about a third of the way to its colour.
    #[default]
    Linear,
    /// On the sRGB-encoded values, as CSS and browsers mix: a design made
    /// for the web looks as it did there (a 14 % wash is 14 % of the way).
    Srgb,
}

/// The byte's value as `space` mixes it: linear light, or the encoded
/// value itself.
fn decode_table(space: BlendSpace) -> &'static [f32; 256] {
    match space {
        BlendSpace::Linear => srgb_decode_table(),
        BlendSpace::Srgb => {
            static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
            TABLE.get_or_init(|| std::array::from_fn(|i| i as f32 / 255.0))
        }
    }
}

/// A mixed value in `space` back to an sRGB-encoded byte.
fn encode_in(space: BlendSpace, v: f32) -> u8 {
    match space {
        BlendSpace::Linear => srgb_encode(v),
        BlendSpace::Srgb => (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    }
}

/// A linear colour as `space` mixes it.
fn colour_in(space: BlendSpace, linear: [f32; 3]) -> [f32; 3] {
    match space {
        BlendSpace::Linear => linear,
        BlendSpace::Srgb => linear.map(|c| srgb_encode(c) as f32 / 255.0),
    }
}

/// sRGB-encoded byte to linear float, for the 256 values a byte can hold.
fn srgb_decode_table() -> &'static [f32; 256] {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let s = i as f32 / 255.0;
            *v = if s <= 0.040_45 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
        }
        t
    })
}

/// Linear float to an sRGB-encoded byte, the same curve [`Color::to_hex`] uses.
///
/// By table rather than by `powf`, and *exactly* rather than approximately. The
/// answer is one of 256 bytes, so the question is not "what is the encoded
/// value" but "which byte does this round to" — and that is answered by the 255
/// linear values where the rounding changes over. Byte `b` is chosen when `v`
/// reaches `decode((b - 0.5) / 255)`; the thresholds rise, so finding `b` is a
/// search and not a transcendental function.
///
/// Worth the trouble because it is the inner loop of every overlapping shape —
/// a panel with text on it encodes three channels per pixel — and it measures
/// 2.29 ns a call against 6.00 ns for the curve
/// (`cargo test --release overlay::tests::the_encode_table_is_faster -- --ignored
/// --nocapture`). End to end the gain is smaller than that ratio suggests,
/// because the encode interleaves with the loads and stores around it rather
/// than serialising; two overlapping full-viewport fills measure ~9 ms either
/// way on a loaded machine, so this is a faster function and not a measured
/// frame-time win.
pub(crate) fn srgb_encode(v: f32) -> u8 {
    // Where `v`'s 1/4096th of the range starts is a byte found once; the few
    // thresholds past it within the bucket (two at most, near black where
    // they crowd) are stepped over. The same byte as the search below, from
    // a load and a compare or two.
    let (start, thresholds) = srgb_encode_buckets();
    let v = v.clamp(0.0, 1.0);
    // `v * 4096` is exact (a power of two), so `v` is in its bucket
    let mut b = start[((v * 4096.0) as usize).min(4095)] as usize;
    while b < 255 && v >= thresholds[b + 1] {
        b += 1;
    }
    b as u8
}

/// [`srgb_encode`]'s first byte of each 1/4096th of `0.0..=1.0`, and the
/// thresholds.
fn srgb_encode_buckets() -> (&'static [u8; 4096], &'static [f32; 256]) {
    static START: std::sync::OnceLock<[u8; 4096]> = std::sync::OnceLock::new();
    let start =
        START.get_or_init(|| std::array::from_fn(|i| srgb_encode_search(i as f32 / 4096.0)));
    (start, srgb_encode_thresholds())
}

/// The byte for `v` by searching the thresholds.
fn srgb_encode_search(v: f32) -> u8 {
    let thresholds = srgb_encode_thresholds();
    let v = v.clamp(0.0, 1.0);
    // Branchless binary search: eight steps, each committing one bit of the
    // largest index whose threshold `v` has reached. `b` ends at 255 at most,
    // so `probe` is always in range.
    let mut b = 0usize;
    let mut step = 128usize;
    while step > 0 {
        let probe = b + step;
        if v >= thresholds[probe] {
            b = probe;
        }
        step >>= 1;
    }
    b as u8
}

/// Linear to encoded byte by the curve itself. The table above is built from
/// this and replaces it everywhere else.
fn srgb_encode_by_curve(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// The linear value at which the encoded byte becomes `b`, for each `b`.
/// `[0]` is zero so the search always has somewhere to start.
///
/// Each threshold is the *smallest `f32`* the curve encodes to `b` or above,
/// found by bisecting the curve over the bit patterns of `0.0..=1.0` — which
/// are ordered for non-negative floats, so bisecting them walks representable
/// values rather than a real interval. Inverting the formula analytically
/// instead, `decode((b - 0.5) / 255)`, is the obvious way and lands on the
/// wrong side of 14 of the 255 switchover points: the midpoint between two
/// bytes is exactly where `f32` rounding decides the answer, so the only way to
/// agree with the curve there is to ask it.
///
/// Built once, lazily, from about seven thousand `powf` calls.
fn srgb_encode_thresholds() -> &'static [f32; 256] {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (b, v) in t.iter_mut().enumerate().skip(1) {
            let (mut lo, mut hi) = (0u32, 1.0f32.to_bits());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if srgb_encode_by_curve(f32::from_bits(mid)) as usize >= b {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            *v = f32::from_bits(lo);
        }
        t
    })
}

/// A colour resolved for painting: linear for mixing, encoded for the fast
/// path, and an alpha.
#[derive(Debug, Clone, Copy)]
struct Paint {
    linear: [f32; 3],
    encoded: [u8; 3],
    alpha: f32,
}

impl Paint {
    fn new(color: Color, alpha: f32) -> Self {
        Self {
            linear: [color.r, color.g, color.b],
            encoded: [
                srgb_encode(color.r),
                srgb_encode(color.g),
                srgb_encode(color.b),
            ],
            alpha: alpha.clamp(0.0, 1.0),
        }
    }
}

/// A 2D canvas drawn on the CPU and composited over a rendered frame.
///
/// Coordinates are pixels from the top-left, matching the pointer position in
/// [`sketch::Frame`](crate::sketch::Frame) so a cursor read-out needs no
/// conversion. Fractional coordinates are honoured — edges are anti-aliased, so
/// a rectangle at `x = 10.5` lands half a pixel over.
pub struct Overlay {
    width: u32,
    height: u32,
    /// Straight (non-premultiplied) sRGB-encoded RGBA8, row-major from the
    /// top-left — exactly what the compositing pass uploads.
    pixels: Vec<u8>,
    /// Where see-through colours mix (see [`Overlay::set_blend_space`]).
    blend: BlendSpace,
    fill: Option<Paint>,
    stroke: Option<Paint>,
    stroke_weight: f32,
    text_size: f32,
    /// Whether anything has been drawn since the last [`Overlay::clear`]. Lets
    /// a caller skip the texture upload on a frame that drew nothing.
    touched: bool,
    /// Rows whose pixels differ from what the GPU was last given, as one band.
    /// Cleared only by [`Overlay::mark_uploaded`], so skipping a frame's
    /// composite does not lose track of what changed during it.
    dirty: Bands,
    /// The columns those rows differ in, as one span (`x0..x1`; empty while
    /// nothing is outstanding): a write that says where it was (`put_image_data`,
    /// a repainted rectangle) keeps the upload to it, anything else is the
    /// whole width.
    dirty_cols: (u32, u32),
    /// Where shapes and shadows may be drawn (`x0, y0, x1, y1`), if not
    /// the whole canvas: see [`Overlay::set_window`].
    window: Option<(u32, u32, u32, u32)>,
    /// What `fill_inside` has filled of the shape about to be painted.
    filled: Option<(u32, u32, u32, u32)>,
    /// Rows drawn on since the last [`Overlay::clear`] — which is the band the
    /// GPU will hold ink in once this frame is uploaded, and therefore the band
    /// the *next* clear has to mark dirty. Without it, erasing a panel would
    /// leave it on screen: the CPU buffer goes to zero and nothing tells the
    /// texture.
    content: Bands,
    #[cfg(feature = "captions")]
    painter: Option<crate::captions::CaptionPainter>,
    /// CSS weight for text (400 regular, 700 bold), and italic.
    #[cfg(feature = "captions")]
    text_weight: u16,
    #[cfg(feature = "captions")]
    text_italic: bool,
    /// Pixels after each character, for text from now on.
    text_letter_spacing: f32,
    /// The painter's face in the other styles used, so switching back and
    /// forth keeps each one's glyph cache.
    #[cfg(feature = "captions")]
    other_weights: std::collections::HashMap<(u16, bool), crate::captions::CaptionFont>,
}

impl Overlay {
    /// A transparent canvas of `width × height` pixels.
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Self {
            width,
            height,
            pixels: vec![0; width as usize * height as usize * 4],
            blend: BlendSpace::Linear,
            fill: Some(Paint::new(Color::WHITE, 1.0)),
            stroke: None,
            stroke_weight: 1.0,
            text_size: 16.0,
            touched: false,
            dirty: Bands::default(),
            dirty_cols: (u32::MAX, 0),
            window: None,
            filled: None,
            content: Bands::default(),
            #[cfg(feature = "captions")]
            painter: None,
            #[cfg(feature = "captions")]
            text_weight: 400,
            #[cfg(feature = "captions")]
            text_italic: false,
            text_letter_spacing: 0.0,
            #[cfg(feature = "captions")]
            other_weights: std::collections::HashMap::new(),
        }
    }

    /// Draws shapes, shadows and text only into the pixels `x0..x1 × y0..y1`
    /// (all of them again with `None`), as if the canvas ended there: each pixel
    /// is worked out by itself, so those inside come out as they would
    /// have. For painting one rectangle of a larger picture: a box that
    /// reaches it is filled there, not whole.
    pub fn set_window(&mut self, window: Option<(u32, u32, u32, u32)>) {
        self.window = window;
    }

    /// The [`set_window`](Self::set_window) window (for the UI's painter).
    #[cfg(feature = "ui")]
    pub(crate) fn window(&self) -> Option<(u32, u32, u32, u32)> {
        self.window
    }

    /// The [`set_window`](Self::set_window) window, or the whole canvas.
    #[cfg(feature = "ui")]
    pub(crate) fn window_or_all(&self) -> (u32, u32, u32, u32) {
        self.windowed((0, 0, self.width, self.height))
    }

    /// Trades text painters (their fonts, and the glyphs drawn so far) with
    /// `other`: for a canvas made for a moment, whose text would else start
    /// from nothing.
    #[cfg(all(feature = "captions", feature = "ui"))]
    pub(crate) fn swap_text(&mut self, other: &mut Self) {
        std::mem::swap(&mut self.painter, &mut other.painter);
        std::mem::swap(&mut self.other_weights, &mut other.other_weights);
        std::mem::swap(&mut self.text_weight, &mut other.text_weight);
        std::mem::swap(&mut self.text_italic, &mut other.text_italic);
    }

    /// The pixel span `lo..hi` across and down, cut to the window.
    fn windowed(&self, (lo_x, lo_y, hi_x, hi_y): (u32, u32, u32, u32)) -> (u32, u32, u32, u32) {
        match self.window {
            Some((x0, y0, x1, y1)) => (lo_x.max(x0), lo_y.max(y0), hi_x.min(x1), hi_y.min(y1)),
            None => (lo_x, lo_y, hi_x, hi_y),
        }
    }

    /// Resize, discarding the contents. A no-op if the size is unchanged, so
    /// calling it every frame from a resize handler costs nothing.
    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if width == self.width && height == self.height {
            return;
        }
        self.width = width;
        self.height = height;
        self.pixels = vec![0; width as usize * height as usize * 4];
        self.touched = false;
        // A new size means a new texture on the other side, which is uploaded
        // whole, so there is nothing outstanding to describe.
        self.dirty = Bands::default();
        self.content = Bands::default();
    }

    /// Erase everything back to transparent.
    pub fn clear(&mut self) {
        // Only the rows something was drawn on: every write marks its rows, so
        // the rest are zero already. A HUD with a panel at the top and a map at
        // the bottom then clears those, not the screen.
        let stride = self.width as usize * 4;
        for &(a, b) in &self.content.0 {
            let (a, b) = (a.min(self.height) as usize, b.min(self.height) as usize);
            self.pixels[a * stride..b * stride].fill(0);
        }
        self.touched = false;
        // (their columns not kept: the whole width)
        if !self.content.0.is_empty() {
            self.dirty_cols = (0, self.width);
        }
        // Rows that had ink have none now. The CPU buffer knows; the texture
        // does not, so they stay dirty until something uploads the zeroes.
        //
        // `dirty` only — not through `mark_rows`, which would put them back
        // into `content` as well. Doing that kept every row ever drawn on in
        // `content` for the life of the overlay, so a band that touched the
        // bottom of the canvas once stayed full height forever.
        for (a, b) in std::mem::take(&mut self.content).0 {
            self.dirty.add(a, b);
        }
    }

    /// Rows that have changed since the last [`Overlay::mark_uploaded`], as a
    /// half-open range, or `None` if the texture is already current.
    ///
    /// One band rather than a set of rectangles: a read-out is one region, rows
    /// are contiguous in the buffer so a band is a contiguous upload with no
    /// stride to get wrong, and tracking anything finer costs more bookkeeping
    /// than the upload it would save.
    ///
    /// [`Renderer::draw_overlay`](crate::Renderer::draw_overlay) uses this and
    /// calls [`mark_uploaded`](Overlay::mark_uploaded) itself, which is the
    /// reason to prefer it over doing the two by hand.
    pub fn dirty_rows(&self) -> Option<(u32, u32)> {
        let first = self.dirty.0.first()?.0;
        let end = self.dirty.0.last()?.1;
        Some((first.min(self.height), end.min(self.height))).filter(|(a, b)| a < b)
    }

    /// The same rows as separate bands, top to bottom, with what lies between
    /// them left out: a panel at the top and another at the bottom are two
    /// small uploads rather than one of the whole screen. Bands closer than a
    /// few rows are joined, as two uploads cost more than the rows between.
    pub fn dirty_bands(&self) -> Vec<(u32, u32)> {
        self.dirty
            .0
            .iter()
            .map(|&(a, b)| (a.min(self.height), b.min(self.height)))
            .filter(|(a, b)| a < b)
            .collect()
    }

    /// Say that the texture now matches the buffer.
    pub fn mark_uploaded(&mut self) {
        self.dirty = Bands::default();
        self.dirty_cols = (u32::MAX, 0);
    }

    /// The columns the [`dirty_bands`](Self::dirty_bands) differ in, `x0..x1`
    /// (the whole width when not known).
    pub fn dirty_columns(&self) -> (u32, u32) {
        let (a, b) = (
            self.dirty_cols.0.min(self.width),
            self.dirty_cols.1.min(self.width),
        );
        if a < b {
            (a, b)
        } else {
            (0, self.width)
        }
    }

    /// Record that `y0..y1` was drawn on: outstanding for the texture, and part
    /// of this frame's ink.
    fn mark_rows(&mut self, y0: u32, y1: u32) {
        self.mark_rect(0, self.width, y0, y1);
    }

    /// [`mark_rows`](Self::mark_rows), the columns `x0..x1` alone changed.
    fn mark_rect(&mut self, x0: u32, x1: u32, y0: u32, y1: u32) {
        if y0 >= y1 || x0 >= x1 {
            return;
        }
        self.dirty.add(y0, y1);
        self.content.add(y0, y1);
        self.dirty_cols = (self.dirty_cols.0.min(x0), self.dirty_cols.1.max(x1));
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The raw buffer: straight-alpha sRGB RGBA8, row-major from the top-left.
    ///
    /// For compositing, [`Renderer::draw_overlay`](crate::Renderer::draw_overlay)
    /// takes the whole overlay and uploads only what changed;
    /// [`draw_overlay_rgba8`](crate::Renderer::draw_overlay_rgba8) takes these
    /// bytes and uploads all of them.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Copy a `width × height` image — straight-alpha sRGB RGBA8, row-major
    /// from the top-left, as [`pixels`](Self::pixels) — onto the canvas with
    /// its top-left corner at `(x, y)`, replacing what is there rather than
    /// blending, as a canvas's `putImageData` does. Clipped to the canvas.
    /// A frame from a CPU renderer, presented on either backend through
    /// `WindowRenderer::render_frame`.
    ///
    /// # Panics
    ///
    /// If `rgba` is shorter than `width × height × 4` bytes.
    pub fn put_image_data(&mut self, x: i32, y: i32, width: u32, height: u32, rgba: &[u8]) {
        assert!(
            rgba.len() >= width as usize * height as usize * 4,
            "put_image_data: too few bytes"
        );
        let x0 = x.max(0);
        let x1 = (x + width as i32).min(self.width as i32);
        let y0 = y.max(0);
        let y1 = (y + height as i32).min(self.height as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let row = (x1 - x0) as usize * 4;
        for dy in y0..y1 {
            let src = ((dy - y) as usize * width as usize + (x0 - x) as usize) * 4;
            let dst = (dy as usize * self.width as usize + x0 as usize) * 4;
            self.pixels[dst..dst + row].copy_from_slice(&rgba[src..src + row]);
        }
        self.touched = true;
        self.mark_rect(x0 as u32, x1 as u32, y0 as u32, y1 as u32);
    }

    /// Move the `width × height` pixels at `(sx, sy)` to `(dx, dy)` in
    /// place (the source and destination may overlap), as a canvas's
    /// `drawImage` of itself: a terminal scrolled by a line moves what it
    /// has and paints the new line alone. Clipped to the canvas (both ends).
    pub fn copy_rect(&mut self, sx: i32, sy: i32, width: u32, height: u32, dx: i32, dy: i32) {
        let (cw, ch) = (self.width as i32, self.height as i32);
        // what of the rect lies on the canvas at both ends
        let left = (-sx).max(-dx).max(0);
        let top = (-sy).max(-dy).max(0);
        let right = (width as i32).min(cw - sx).min(cw - dx);
        let bottom = (height as i32).min(ch - sy).min(ch - dy);
        if left >= right || top >= bottom {
            return;
        }
        let row = (right - left) as usize * 4;
        let at = |x: i32, y: i32| (y as usize * self.width as usize + x as usize) * 4;
        // bottom up when moving down, so no row is read after it's written
        let rows: Box<dyn Iterator<Item = i32>> = if dy > sy {
            Box::new((top..bottom).rev())
        } else {
            Box::new(top..bottom)
        };
        for r in rows {
            let from = at(sx + left, sy + r);
            self.pixels
                .copy_within(from..from + row, at(dx + left, dy + r));
        }
        self.touched = true;
        self.mark_rect(
            (dx + left) as u32,
            (dx + right) as u32,
            (dy + top) as u32,
            (dy + bottom) as u32,
        );
    }

    /// Whether anything has been drawn since the last [`Overlay::clear`].
    pub fn touched(&self) -> bool {
        self.touched
    }

    /// Fill subsequent shapes with `color`, opaque.
    pub fn fill(&mut self, color: Color) {
        self.fill = Some(Paint::new(color, 1.0));
    }

    /// Fill subsequent shapes with `color` at `alpha` (`0.0`–`1.0`).
    pub fn fill_alpha(&mut self, color: Color, alpha: f32) {
        self.fill = Some(Paint::new(color, alpha));
    }

    /// Draw subsequent shapes unfilled.
    pub fn no_fill(&mut self) {
        self.fill = None;
    }

    /// Outline subsequent shapes in `color`, opaque.
    pub fn stroke(&mut self, color: Color) {
        self.stroke = Some(Paint::new(color, 1.0));
    }

    /// Outline subsequent shapes in `color` at `alpha` (`0.0`–`1.0`).
    pub fn stroke_alpha(&mut self, color: Color, alpha: f32) {
        self.stroke = Some(Paint::new(color, alpha));
    }

    /// Draw subsequent shapes without an outline.
    pub fn no_stroke(&mut self) {
        self.stroke = None;
    }

    /// Outline width in pixels, centred on the shape's edge.
    pub fn stroke_weight(&mut self, pixels: f32) {
        self.stroke_weight = pixels.max(0.0);
    }

    /// Draw text in `font` from now on, instead of the UI face
    /// ([`CaptionFont::ui`](crate::captions::CaptionFont::ui): SF Compact on
    /// macOS, SF Pro on iOS, the bitmap face elsewhere).
    #[cfg(feature = "captions")]
    pub fn set_font(&mut self, font: crate::captions::CaptionFont) {
        self.painter = Some(crate::captions::CaptionPainter::with_font(font));
        self.other_weights.clear();
    }

    /// CSS weight for text from now on — 400 regular, 700 bold.
    ///
    /// Returns whether the face can draw it: a TrueType face always can —
    /// a variable font (SF Compact, or any
    /// [`CaptionFont::from_ttf_bytes`](crate::captions::CaptionFont::from_ttf_bytes)
    /// of one) at that weight, a static one with a synthetic bold (see
    /// [`CaptionFont::styled`](crate::captions::CaptionFont::styled)). The
    /// bitmap face returns `false` for anything but 400, leaving the caller
    /// to fake it if it must.
    #[cfg(feature = "captions")]
    pub fn text_weight(&mut self, weight: u16) -> bool {
        self.text_weight = weight.clamp(1, 1000);
        self.apply_text_style()
    }

    /// Take text's optical sizes in points, `scale` pixels each; see
    /// [`CaptionFont::set_optical_scale`](crate::captions::CaptionFont::set_optical_scale).
    #[cfg(feature = "captions")]
    pub fn text_optical_scale(&mut self, scale: f32) {
        let painter = self
            .painter
            .get_or_insert_with(crate::captions::CaptionPainter::new);
        painter.font.set_optical_scale(scale);
        for f in self.other_weights.values_mut() {
            f.set_optical_scale(scale);
        }
    }

    /// Italic text from now on, or upright: the family's italic where it
    /// has one, else slanted. Returns whether the face can (not the bitmap
    /// face).
    #[cfg(feature = "captions")]
    pub fn text_italic(&mut self, italic: bool) -> bool {
        self.text_italic = italic;
        self.apply_text_style()
    }

    /// Put the painter's face in the current weight and italic; whether it
    /// got there.
    #[cfg(feature = "captions")]
    fn apply_text_style(&mut self) -> bool {
        let want = (self.text_weight, self.text_italic);
        let painter = self
            .painter
            .get_or_insert_with(crate::captions::CaptionPainter::new);
        let Some(have) = painter.font.style() else {
            return want == (400, false);
        };
        if have == want {
            return true;
        }
        let next = match self.other_weights.remove(&want) {
            Some(f) => f,
            None => match painter.font.styled(want.0, want.1) {
                Some(f) => f,
                None => return false,
            },
        };
        let previous = std::mem::replace(&mut painter.font, next);
        self.other_weights.insert(have, previous);
        true
    }

    /// Type size in pixels for [`Overlay::text`].
    pub fn text_size(&mut self, pixels: f32) {
        self.text_size = pixels.max(1.0);
    }

    /// Mix see-through colours in `space` from now on: linear light (the
    /// default) or the encoded values, as CSS does.
    pub fn set_blend_space(&mut self, space: BlendSpace) {
        self.blend = space;
    }

    /// Where see-through colours mix.
    pub fn blend_space(&self) -> BlendSpace {
        self.blend
    }

    /// Pixels between characters for text from now on (CSS's
    /// `letter-spacing`; 0, the font's own spacing).
    pub fn text_letter_spacing(&mut self, pixels: f32) {
        self.text_letter_spacing = pixels;
    }

    /// An image — `image_width × image_height` RGBA8, sRGB-encoded, straight
    /// alpha — scaled to the rectangle at `(x, y)`, `width × height`, at
    /// `alpha`, and drawn only inside `clip` (`x0, y0, x1, y1`) when given.
    ///
    /// Sampled bilinearly in linear light with premultiplied alpha, so a
    /// transparent edge does not bleed its colour, and composited as the
    /// shapes are. Its edges are anti-aliased as [`rect`](Self::rect)'s
    /// are, so an image and a rectangle in the same box meet exactly. Fill
    /// and stroke play no part.
    #[allow(clippy::too_many_arguments)]
    pub fn image(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        rgba: &[u8],
        image_width: u32,
        image_height: u32,
        alpha: f32,
        clip: Option<(f32, f32, f32, f32)>,
    ) {
        self.image_from(
            x,
            y,
            width,
            height,
            rgba,
            image_width,
            image_height,
            alpha,
            clip,
            None,
        );
    }

    /// [`image`](Self::image), its inside copied from `kept` where that's
    /// given: the same opaque image drawn to this size at this fraction of a
    /// pixel (`Overlay::image` on its own canvas), and where on this one the
    /// canvas's corner is.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn image_from(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        rgba: &[u8],
        image_width: u32,
        image_height: u32,
        alpha: f32,
        clip: Option<(f32, f32, f32, f32)>,
        kept: Option<(&Overlay, i32, i32)>,
    ) {
        let (iw, ih) = (image_width as usize, image_height as usize);
        if width <= 0.0
            || height <= 0.0
            || iw == 0
            || ih == 0
            || rgba.len() < iw * ih * 4
            || alpha <= 0.0
        {
            return;
        }
        let (cx0, cy0, cx1, cy1) =
            clip.unwrap_or((0.0, 0.0, self.width as f32, self.height as f32));
        let (x0, y0) = (x.max(cx0).max(0.0), y.max(cy0).max(0.0));
        let (x1, y1) = (
            (x + width).min(cx1).min(self.width as f32),
            (y + height).min(cy1).min(self.height as f32),
        );
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let space = self.blend;
        let table = decode_table(space);
        // A texel, decoded and premultiplied.
        let texel = |tx: usize, ty: usize| -> [f32; 4] {
            let i = (ty * iw + tx) * 4;
            let a = rgba[i + 3] as f32 / 255.0;
            [
                table[rgba[i] as usize] * a,
                table[rgba[i + 1] as usize] * a,
                table[rgba[i + 2] as usize] * a,
                a,
            ]
        };
        // The drawn region's field, and coverage by the rule `paint` uses.
        let (hx, hy) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
        let (mx, my) = (x0 + hx, y0 + hy);
        let field =
            |px: f32, py: f32| d2::rect(Vector2::new(px - mx, py - my), Vector2::new(hx, hy));
        const BAND: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let coverage = |cx: f32, cy: f32| {
            let d = field(cx, cy);
            if d >= BAND {
                0.0
            } else if d <= -BAND {
                1.0
            } else {
                let gx = (field(cx + 0.5, cy) - d) / 0.5;
                let gy = (field(cx, cy + 0.5) - d) / 0.5;
                sdf::coverage_edge(d, sdf::footprint(Vector2::new(gx, gy)))
            }
        };
        // A pixel either side: anti-aliasing reaches just past the edge, as
        // `paint` pads its box.
        let (py0, py1) = (
            (y0 - 1.0).floor().max(0.0) as u32,
            (y1.ceil() as u32 + 1).min(self.height),
        );
        let (px0, px1) = (
            (x0 - 1.0).floor().max(0.0) as u32,
            (x1.ceil() as u32 + 1).min(self.width),
        );
        self.mark_rows(py0, py1);
        // Wholly covered and opaque, nothing under it shows: its pixels are
        // written, not mixed, a large one's by several threads. (A picture
        // zoomed with the fingers is drawn whole at each step.)
        let (ix0, iy0) = ((x0 + 1.5).ceil() as u32, (y0 + 1.5).ceil() as u32);
        let (ix1, iy1) = (
            (x1 - 1.5).floor().max(0.0) as u32,
            (y1 - 1.5).floor().max(0.0) as u32,
        );
        let solid = alpha >= 1.0
            && ix1 > ix0
            && iy1 > iy0
            && (kept.is_some()
                || rgba[..iw * ih * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p[3] == 255));
        let kept = kept.filter(|(k, kx, ky)| {
            ix0 as i32 >= *kx
                && iy0 as i32 >= *ky
                && ix1 as i32 - kx <= k.width as i32
                && iy1 as i32 - ky <= k.height as i32
        });
        if let (true, Some((k, kx, ky))) = (solid, kept) {
            let (stride, n) = (self.width as usize * 4, (ix1 - ix0) as usize * 4);
            for py in iy0..iy1 {
                let from =
                    ((py as i32 - ky) as usize * k.width as usize + (ix0 as i32 - kx) as usize) * 4;
                let to = py as usize * stride + ix0 as usize * 4;
                self.pixels[to..to + n].copy_from_slice(&k.pixels[from..from + n]);
            }
            self.touched = true;
        } else if solid {
            // Where each column's samples are: the same in every row.
            let cols: Vec<(usize, usize, f32)> = (ix0..ix1)
                .map(|px| {
                    let u = ((px as f32 + 0.5 - x) / width * iw as f32 - 0.5)
                        .clamp(0.0, (iw - 1) as f32);
                    let t = u.floor() as usize;
                    (t * 4, (t + 1).min(iw - 1) * 4, u - u.floor())
                })
                .collect();
            let encode = |v: f32| encode_in(space, v);
            let row = |py: u32, out: &mut [u8]| {
                let v =
                    ((py as f32 + 0.5 - y) / height * ih as f32 - 0.5).clamp(0.0, (ih - 1) as f32);
                let (ty0, fy) = (v.floor() as usize, v - v.floor());
                let ty1 = (ty0 + 1).min(ih - 1);
                let (r0, r1) = (
                    &rgba[ty0 * iw * 4..][..iw * 4],
                    &rgba[ty1 * iw * 4..][..iw * 4],
                );
                for (dst, &(i0, i1, fx)) in out.as_chunks_mut::<4>().0.iter_mut().zip(&cols) {
                    for k in 0..3 {
                        let (a, b) = (table[r0[i0 + k] as usize], table[r0[i1 + k] as usize]);
                        let (c, d) = (table[r1[i0 + k] as usize], table[r1[i1 + k] as usize]);
                        let top = a + (b - a) * fx;
                        let bottom = c + (d - c) * fx;
                        dst[k] = encode(top + (bottom - top) * fy);
                    }
                    dst[3] = 255;
                }
            };
            let stride = self.width as usize * 4;
            let (from, to) = (ix0 as usize * 4, ix1 as usize * 4);
            let rows = (iy1 - iy0) as usize;
            let body = &mut self.pixels[iy0 as usize * stride..iy1 as usize * stride];
            let most = if cfg!(target_arch = "wasm32") || rows * cols.len() < 200_000 {
                1
            } else {
                std::thread::available_parallelism()
                    .map_or(1, |n| n.get())
                    .min(4)
            };
            let each = rows.div_ceil(most);
            if most <= 1 {
                for (k, r) in body.chunks_exact_mut(stride).enumerate() {
                    row(iy0 + k as u32, &mut r[from..to]);
                }
            } else {
                std::thread::scope(|s| {
                    for (n, part) in body.chunks_mut(each * stride).enumerate() {
                        let row = &row;
                        #[allow(clippy::disallowed_methods, reason = "one thread on wasm32")]
                        s.spawn(move || {
                            for (k, r) in part.chunks_exact_mut(stride).enumerate() {
                                row(iy0 + (n * each + k) as u32, &mut r[from..to]);
                            }
                        });
                    }
                });
            }
            self.touched = true;
        }
        for py in py0..py1 {
            // Texel coordinates of this row's pixel centres.
            let v = ((py as f32 + 0.5 - y) / height * ih as f32 - 0.5).clamp(0.0, (ih - 1) as f32);
            let (ty0, fy) = (v.floor() as usize, v - v.floor());
            let ty1 = (ty0 + 1).min(ih - 1);
            let inner = solid && py >= iy0 && py < iy1;
            let mut next = px0;
            while next < px1 {
                let px = next;
                next += 1;
                // (those above: done)
                if inner && px == ix0 {
                    next = ix1;
                    continue;
                }
                let cover = coverage(px as f32 + 0.5, py as f32 + 0.5);
                if cover <= 0.0 {
                    continue;
                }
                let u =
                    ((px as f32 + 0.5 - x) / width * iw as f32 - 0.5).clamp(0.0, (iw - 1) as f32);
                let (tx0, fx) = (u.floor() as usize, u - u.floor());
                let tx1 = (tx0 + 1).min(iw - 1);
                let (a, b, c, d) = (
                    texel(tx0, ty0),
                    texel(tx1, ty0),
                    texel(tx0, ty1),
                    texel(tx1, ty1),
                );
                let mix = |k: usize| {
                    let top = a[k] + (b[k] - a[k]) * fx;
                    let bottom = c[k] + (d[k] - c[k]) * fx;
                    top + (bottom - top) * fy
                };
                let sample_a = mix(3);
                let src_a = sample_a * alpha * cover;
                if src_a <= 0.0 {
                    continue;
                }
                let lin = [0, 1, 2].map(|k| {
                    if sample_a > 0.0 {
                        mix(k) / sample_a
                    } else {
                        0.0
                    }
                });
                let i = (py as usize * self.width as usize + px as usize) * 4;
                let dst = &mut self.pixels[i..i + 4];
                let da = dst[3] as f32 / 255.0;
                let out_a = src_a + da * (1.0 - src_a);
                for k in 0..3 {
                    let under = table[dst[k] as usize];
                    dst[k] =
                        encode_in(space, (lin[k] * src_a + under * da * (1.0 - src_a)) / out_a);
                }
                dst[3] = (out_a * 255.0 + 0.5) as u8;
                self.touched = true;
            }
        }
    }

    /// Composites linear `color` at `alpha` into pixel `i` (a byte index).
    fn blend_linear(&mut self, i: usize, color: [f32; 3], alpha: f32) {
        let space = self.blend;
        let table = decode_table(space);
        let color = colour_in(space, color);
        let dst = &mut self.pixels[i..i + 4];
        let da = dst[3] as f32 / 255.0;
        let out_a = alpha + da * (1.0 - alpha);
        if out_a <= 0.0 {
            return;
        }
        for k in 0..3 {
            let under = table[dst[k] as usize];
            dst[k] = encode_in(
                space,
                (color[k] * alpha + under * da * (1.0 - alpha)) / out_a,
            );
        }
        dst[3] = (out_a * 255.0 + 0.5) as u8;
        self.touched = true;
    }

    /// A box shadow: the rounded rectangle at `(x, y)`, `width × height`,
    /// corners `radius`, blurred by a Gaussian of standard deviation
    /// `sigma` (CSS's blur radius halved), in the fill colour.
    ///
    /// Evaluated in closed form per pixel (after Evan Wallace): the blur across a row of the rounded box is an error
    /// function, and down the column four Gaussian-weighted samples. No
    /// blur pass, and the GPU UI pass computes the same thing. A `sigma`
    /// under half a pixel is a sharp rounded rectangle.
    pub fn shadow(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32, sigma: f32) {
        self.shadow_around(x, y, width, height, radius, sigma, None);
    }

    /// [`shadow`](Self::shadow) with none of it in `hole`: a rounded box's
    /// `(x, y, width, height, radius)`.
    #[allow(clippy::too_many_arguments)]
    pub fn shadow_around(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        sigma: f32,
        hole: Option<(f32, f32, f32, f32, f32)>,
    ) {
        let Some(paint) = self.fill else { return };
        if width <= 0.0 || height <= 0.0 || paint.alpha <= 0.0 {
            return;
        }
        if sigma < 0.5 && hole.is_none() {
            let stroke = self.stroke.take();
            self.rounded_rect(x, y, width, height, radius);
            self.stroke = stroke;
            return;
        }
        let sigma = sigma.max(0.5);
        let reach = 3.0 * sigma;
        let (px0, py0) = (
            (x - reach).floor().max(0.0) as u32,
            (y - reach).floor().max(0.0) as u32,
        );
        let px1 = ((x + width + reach).ceil().max(0.0) as u32).min(self.width);
        let py1 = ((y + height + reach).ceil().max(0.0) as u32).min(self.height);
        let (px0, py0, px1, py1) = self.windowed((px0, py0, px1, py1));
        if px0 >= px1 || py0 >= py1 {
            return;
        }
        self.mark_rows(py0, py1);
        for py in py0..py1 {
            for px in px0..px1 {
                let a = shadow_coverage(
                    (x, y, x + width, y + height),
                    (px as f32 + 0.5, py as f32 + 0.5),
                    sigma,
                    radius,
                ) * paint.alpha
                    * hole.map_or(1.0, |h| {
                        1.0 - rounded_cover(h, (px as f32 + 0.5, py as f32 + 0.5))
                    });
                if a > 1.0 / 512.0 {
                    let i = (py as usize * self.width as usize + px as usize) * 4;
                    self.blend_linear(i, paint.linear, a);
                }
            }
        }
    }

    /// A wavy line, as under a misspelt word: from `x0` to `x1` along `y`,
    /// rising and falling `amplitude` pixels every `period` pixels, in the
    /// stroke colour and weight.
    ///
    /// Every pixel near it is evaluated (no tiles skipped): the distance to
    /// a wave is only approximate, too steep near its crests for skipping
    /// a tile by its centre to be safe.
    pub fn wavy_line(&mut self, x0: f32, y: f32, x1: f32, amplitude: f32, period: f32) {
        let Some(paint) = self.stroke else { return };
        let half = self.stroke_weight * 0.5;
        let (a, k) = (amplitude, std::f32::consts::TAU / period.max(1e-3));
        let reach = a + 2.0 * half + 1.0;
        let (px0, py0) = (
            (x0 - reach).floor().max(0.0) as u32,
            (y - reach).floor().max(0.0) as u32,
        );
        let px1 = ((x1 + reach).ceil().max(0.0) as u32).min(self.width);
        let py1 = ((y + reach).ceil().max(0.0) as u32).min(self.height);
        if px0 >= px1 || py0 >= py1 || paint.alpha <= 0.0 {
            return;
        }
        self.mark_rows(py0, py1);
        for py in py0..py1 {
            for px in px0..px1 {
                let c = wave_coverage(px as f32 + 0.5, py as f32 + 0.5, x0, x1, y, a, k, half);
                if c > 0.0 {
                    let i = (py as usize * self.width as usize + px as usize) * 4;
                    self.blend_linear(i, paint.linear, paint.alpha * c);
                }
            }
        }
    }

    /// An axis-aligned rectangle with its top-left corner at `(x, y)`.
    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.rounded_rect(x, y, width, height, 0.0);
    }

    /// A rectangle with corners rounded by `radius` pixels.
    pub fn rounded_rect(&mut self, x: f32, y: f32, width: f32, height: f32, radius: f32) {
        let (hx, hy) = (width * 0.5, height * 0.5);
        let (cx, cy) = (x + hx, y + hy);
        let r = radius.clamp(0.0, hx.abs().min(hy.abs()));
        let half = Vector2::new(hx.abs(), hy.abs());
        let sdf = move |px: f32, py: f32| d2::round_rect(Vector2::new(px - cx, py - cy), half, r);
        self.fill_inside(
            cx - hx.abs(),
            cy - hy.abs(),
            cx + hx.abs(),
            cy + hy.abs(),
            r,
        );
        self.shape(
            cx - hx.abs(),
            cy - hy.abs(),
            cx + hx.abs(),
            cy + hy.abs(),
            sdf,
        );
    }

    /// A rectangle with corners rounded by `radius` pixels, cut to the
    /// rectangle `clip` (`[x, y, width, height]`): the part inside it, its
    /// own corners still round.
    #[allow(clippy::too_many_arguments)]
    pub fn rounded_rect_clipped(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: f32,
        clip: [f32; 4],
    ) {
        let (hx, hy) = (width.abs() * 0.5, height.abs() * 0.5);
        let (cx, cy) = (x.min(x + width) + hx, y.min(y + height) + hy);
        let r = radius.clamp(0.0, hx.min(hy));
        let half = Vector2::new(hx, hy);
        let (chx, chy) = (clip[2].abs() * 0.5, clip[3].abs() * 0.5);
        let (ccx, ccy) = (clip[0] + chx, clip[1] + chy);
        let clip_half = Vector2::new(chx, chy);
        // inside both: the farther of the two distances
        let sdf = move |px: f32, py: f32| {
            d2::round_rect(Vector2::new(px - cx, py - cy), half, r)
                .max(d2::rect(Vector2::new(px - ccx, py - ccy), clip_half))
        };
        let (x0, y0) = ((cx - hx).max(ccx - chx), (cy - hy).max(ccy - chy));
        let (x1, y1) = ((cx + hx).min(ccx + chx), (cy + hy).min(ccy + chy));
        if x1 > x0 && y1 > y0 {
            self.shape(x0, y0, x1, y1, sdf);
        }
    }

    /// A circle of `radius` centred on `(cx, cy)`.
    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32) {
        self.ellipse(cx, cy, radius, radius);
    }

    /// An axis-aligned ellipse centred on `(cx, cy)`.
    ///
    /// The distance field is the cheap radial approximation, exact for a circle
    /// and slightly off for a very eccentric ellipse — where it shows up as
    /// anti-aliasing a fraction of a pixel soft on the flatter sides, not as a
    /// misplaced edge.
    pub fn ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32) {
        let (rx, ry) = (rx.abs().max(1e-6), ry.abs().max(1e-6));
        let sdf = move |px: f32, py: f32| {
            let (dx, dy) = ((px - cx) / rx, (py - cy) / ry);
            ((dx * dx + dy * dy).sqrt() - 1.0) * rx.min(ry)
        };
        self.shape(cx - rx, cy - ry, cx + rx, cy + ry, sdf);
    }

    /// A line from `(x0, y0)` to `(x1, y1)`, in the stroke colour and width.
    ///
    /// Unlike the closed shapes this has no inside, so it ignores the fill and
    /// draws nothing when there is no stroke. A weight under a pixel draws a
    /// line of that weight — fainter, not wider — that keeps its weight as it
    /// moves between pixels.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let (a, b) = (Vector2::new(x0, y0), Vector2::new(x1, y1));
        let half = self.stroke_weight * 0.5;
        self.stroke_centre(
            x0.min(x1),
            y0.min(y1),
            x0.max(x1),
            y0.max(y1),
            half,
            |px, py| d2::segment(Vector2::new(px, py), a, b),
        );
    }

    /// A connected run of line segments, open — the last point is not joined
    /// back to the first. The shape for a plot or an axis.
    ///
    /// Drawn as one stroke, so the joints are covered once: segments drawn
    /// one by one blend their shared end pixels twice, which leaves a dark
    /// bead at every vertex of a thin or translucent line.
    pub fn polyline(&mut self, points: &[Vector2]) {
        if points.len() < 2 {
            return;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in points {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        let half = self.stroke_weight * 0.5;
        if points.len() < 9 {
            self.stroke_centre(x0, y0, x1, y1, half, |px, py| {
                let p = Vector2::new(px, py);
                points
                    .windows(2)
                    .map(|w| d2::segment(p, w[0], w[1]))
                    .fold(f32::MAX, f32::min)
            });
            return;
        }
        // Every pixel against every segment is the whole bounding box times the
        // whole line: a map outline of a hundred and fifty points took two
        // milliseconds. So the segments are filed by the tiles they come near,
        // and a pixel looks only at its tile's. Far from any, the distance is
        // just "far", which is all the coverage needs to know.
        const TILE: f32 = 8.0;
        let pad = half + 3.0;
        let (gx, gy) = (x0 - pad, y0 - pad);
        let cols = ((x1 - x0 + 2.0 * pad) / TILE) as usize + 1;
        let rows = ((y1 - y0 + 2.0 * pad) / TILE) as usize + 1;
        let mut tiles: Vec<Vec<u32>> = vec![Vec::new(); cols * rows];
        for (i, w) in points.windows(2).enumerate() {
            let tile = |v: f32, origin: f32, most: usize| {
                (((v - origin) / TILE).max(0.0) as usize).min(most - 1)
            };
            let (c0, c1) = (
                tile(w[0].x.min(w[1].x) - pad, gx, cols),
                tile(w[0].x.max(w[1].x) + pad, gx, cols),
            );
            let (r0, r1) = (
                tile(w[0].y.min(w[1].y) - pad, gy, rows),
                tile(w[0].y.max(w[1].y) + pad, gy, rows),
            );
            for r in r0..=r1 {
                for c in c0..=c1 {
                    tiles[r * cols + c].push(i as u32);
                }
            }
        }
        let far = pad * 4.0;
        self.stroke_centre(x0, y0, x1, y1, half, |px, py| {
            let (c, r) = ((px - gx) / TILE, (py - gy) / TILE);
            if c < 0.0 || r < 0.0 || c >= cols as f32 || r >= rows as f32 {
                return far;
            }
            let p = Vector2::new(px, py);
            tiles[r as usize * cols + c as usize]
                .iter()
                .map(|&i| d2::segment(p, points[i as usize], points[i as usize + 1]))
                .fold(far, f32::min)
        });
    }

    /// A closed polygon, filled and stroked. Winding does not matter.
    ///
    /// Hand it a [`voronoi_cells`](crate::math::voronoi_cells) cell or a
    /// [`convex_hull`](crate::math::convex_hull) outline directly.
    pub fn polygon(&mut self, points: &[Vector2]) {
        if points.len() < 3 {
            // Two points are a line and one is nothing; neither has an inside,
            // and silently drawing half of what was asked for would be worse.
            if points.len() == 2 {
                self.line(points[0].x, points[0].y, points[1].x, points[1].y);
            }
            return;
        }
        let (mut x0, mut y0) = (f32::MAX, f32::MAX);
        let (mut x1, mut y1) = (f32::MIN, f32::MIN);
        for p in points {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        if points.len() >= 48 {
            return self.polygon_of_many(points, (x0, y0, x1, y1));
        }
        // Borrowed, not copied into the closure: `shape` does not outlive this
        // call, and a `move` here was an allocation per polygon per frame.
        self.shape(x0, y0, x1, y1, |px, py| {
            d2::polygon(Vector2::new(px, py), points)
        });
    }

    /// [`polygon`](Self::polygon) with many edges (a chart's area): each
    /// pixel measures only the edges near it, filed by tile as
    /// [`polyline`](Self::polyline)'s are, and is in or out by the crossings
    /// of its row, found once. Far from any edge the distance is just "far".
    fn polygon_of_many(&mut self, points: &[Vector2], (x0, y0, x1, y1): (f32, f32, f32, f32)) {
        const TILE: f32 = 8.0;
        let half = if self.stroke.is_some() {
            self.stroke_weight * 0.5
        } else {
            0.0
        };
        let n = points.len();
        // (no less than a tile across, so one sample settles a whole tile)
        let pad = half + 8.0;
        let (gx, gy) = (x0 - pad, y0 - pad);
        let cols = ((x1 - x0 + 2.0 * pad) / TILE) as usize + 1;
        let rows = ((y1 - y0 + 2.0 * pad) / TILE) as usize + 1;
        let mut tiles: Vec<Vec<u32>> = vec![Vec::new(); cols * rows];
        let tile = |v: f32, origin: f32, most: usize| {
            (((v - origin) / TILE).max(0.0) as usize).min(most - 1)
        };
        for i in 0..n {
            let (a, b) = (points[i], points[(i + 1) % n]);
            let (c0, c1) = (
                tile(a.x.min(b.x) - pad, gx, cols),
                tile(a.x.max(b.x) + pad, gx, cols),
            );
            let (r0, r1) = (
                tile(a.y.min(b.y) - pad, gy, rows),
                tile(a.y.max(b.y) + pad, gy, rows),
            );
            for r in r0..=r1 {
                for c in c0..=c1 {
                    tiles[r * cols + c].push(i as u32);
                }
            }
        }
        // Where a row is crossed, left to right: found once for each height
        // measured at, the pixels' middles and half way between them.
        let crossed = |py: f32| {
            let mut at: Vec<f32> = (0..n)
                .filter_map(|i| {
                    let (a, b) = (points[i], points[(i + 1) % n]);
                    ((a.y > py) != (b.y > py)).then(|| a.x + (py - a.y) / (b.y - a.y) * (b.x - a.x))
                })
                .collect();
            at.sort_by(f32::total_cmp);
            at
        };
        let (_, top, _, bottom) = self.windowed((0, 0, self.width, self.height));
        let first = ((y0 - pad).max(top as f32) * 2.0) as usize;
        let last = ((y1 + pad).min(bottom as f32).max(0.0) * 2.0) as usize + 1;
        let crossings: Vec<Vec<f32>> = (first..=last).map(|k| crossed(k as f32 * 0.5)).collect();
        let inside = |px: f32, py: f32| {
            let odd = |at: &[f32]| at.partition_point(|x| *x <= px) % 2 == 1;
            match crossings.get(((py * 2.0) as usize).wrapping_sub(first)) {
                Some(at) => odd(at),
                None => odd(&crossed(py)),
            }
        };
        self.shape_wide(x0, y0, x1, y1, |px, py| {
            let (c, r) = ((px - gx) / TILE, (py - gy) / TILE);
            let mut d = pad;
            if c >= 0.0 && r >= 0.0 && c < cols as f32 && r < rows as f32 {
                let p = Vector2::new(px, py);
                for &i in &tiles[r as usize * cols + c as usize] {
                    d = d.min(d2::segment(
                        p,
                        points[i as usize],
                        points[(i as usize + 1) % n],
                    ));
                }
            }
            if inside(px, py) {
                -d
            } else {
                d
            }
        });
    }

    /// Any signed distance field, filled and stroked in the current style —
    /// the rasteriser behind `rect`, `circle` and `polygon`, opened up.
    ///
    /// `sdf` takes a pixel position and returns the distance to the edge in
    /// pixels, negative inside; build it from [`crate::sdf`]. Only the box
    /// `(x0, y0)`–`(x1, y1)` is evaluated, so it has to contain the shape (the
    /// stroke's padding is added for you). The field may underestimate the
    /// distance — smooth unions do — but must never overestimate it: whole
    /// tiles are skipped on the strength of one sample.
    ///
    /// ```
    /// use threers::math::{Color, Vector2};
    /// use threers::overlay::Overlay;
    /// use threers::sdf::{self, d2};
    ///
    /// let mut o = Overlay::new(64, 64);
    /// o.fill(Color::WHITE);
    /// // Two discs melted into one blob.
    /// o.distance_field(0.0, 0.0, 64.0, 64.0, |p| {
    ///     let a = d2::circle(p - Vector2::new(22.0, 32.0), 12.0);
    ///     let b = d2::circle(p - Vector2::new(42.0, 32.0), 12.0);
    ///     sdf::smooth_union(a, b, 8.0)
    /// });
    /// assert!(o.touched());
    /// ```
    pub fn distance_field<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, sdf: F)
    where
        F: Fn(Vector2) -> f32,
    {
        self.shape(x0, y0, x1, y1, |px, py| sdf(Vector2::new(px, py)));
    }

    /// A stroke around any centre line, in the stroke colour at the stroke
    /// weight — what `line` and `polyline` are, opened up.
    ///
    /// `centre` takes a pixel position and returns the unsigned distance to
    /// the line, in pixels: a curve, a spiral, the union of many segments
    /// (`min` of their [`d2::segment`]s). Only the box is evaluated; the
    /// stroke's padding is added for you.
    ///
    /// Thin strokes are where this differs from drawing the stroke as a
    /// [`distance_field`](Self::distance_field): the coverage is the share of
    /// each pixel the stroke really covers, so a 0.3-pixel hairline draws as a
    /// faint line one pixel wide rather than a dark one two pixels wide, and
    /// it does not shimmer or bead as it crosses pixels at an angle.
    ///
    /// ```
    /// use threers::math::{Color, Vector2};
    /// use threers::overlay::Overlay;
    ///
    /// let mut o = Overlay::new(64, 64);
    /// o.stroke(Color::WHITE);
    /// o.stroke_weight(0.4);
    /// // a hairline circle
    /// o.stroke_field(0.0, 0.0, 64.0, 64.0, |p| ((p - Vector2::new(32.0, 32.0)).length() - 20.0).abs());
    /// assert!(o.touched());
    /// ```
    pub fn stroke_field<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, centre: F)
    where
        F: Fn(Vector2) -> f32,
    {
        let half = self.stroke_weight * 0.5;
        self.stroke_centre(x0, y0, x1, y1, half, |px, py| centre(Vector2::new(px, py)));
    }

    /// [`stroke_field`](Self::stroke_field) with a width that varies along the
    /// line: `field` returns the distance to the centre line and the stroke's
    /// half-width there — a brush mark, a tapering strand (the radius
    /// [`d2::tapered_capsule_radius`] reports). The stroke weight is not used.
    /// The distance minus the half-width must not overestimate the distance
    /// to the stroke's edge, and the box must hold the whole stroke, its
    /// widest point included.
    pub fn stroke_field_with_width<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, field: F)
    where
        F: Fn(Vector2) -> (f32, f32),
    {
        let Some(paint) = self.stroke else {
            return;
        };
        self.paint(x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0, &paint, |px, py| {
            let (u, half) = field(Vector2::new(px, py));
            (u - half, half.max(0.0))
        });
    }

    /// A string with its top-left corner at `(x, y)`, in the fill colour at the
    /// current [`text_size`](Overlay::text_size).
    ///
    /// A stroke, if set, becomes an outline around the glyphs — which is what
    /// makes small text readable over a busy render, and the reason this takes
    /// the stroke at all.
    ///
    /// Returns whether anything was drawn: `false` for an empty string or one
    /// placed entirely off-canvas.
    #[cfg(feature = "captions")]
    pub fn text(&mut self, x: f32, y: f32, text: &str) -> bool {
        self.draw_text(x, y, text, crate::captions::CaptionAlign::Left)
    }

    /// A string with its **right** edge at `x`, and its top at `y`.
    ///
    /// What a numeric read-out wants: the digits grow leftwards from a fixed
    /// edge instead of pushing the rest of the line around as the value
    /// changes. The alternative at the call site is
    /// [`measure_text`](Overlay::measure_text) and a subtraction, which is what
    /// this does and what every HUD ends up writing twice.
    #[cfg(feature = "captions")]
    pub fn text_right(&mut self, x: f32, y: f32, text: &str) -> bool {
        self.draw_text(x, y, text, crate::captions::CaptionAlign::Right)
    }

    /// A string centred horizontally on `x`, with its top at `y`.
    #[cfg(feature = "captions")]
    pub fn text_centered(&mut self, x: f32, y: f32, text: &str) -> bool {
        self.draw_text(x, y, text, crate::captions::CaptionAlign::Center)
    }

    /// A string turned by `quarter_turns` × 90° counter-clockwise (1: read
    /// from the bottom up, as a chart's vertical axis label), the rotated
    /// block's top-left corner at `(x, y)`.
    ///
    /// Drawn as [`text`](Overlay::text) draws it, then turned and laid over
    /// the canvas (source-over), so the style, font and outline are the same.
    /// Returns whether anything was drawn.
    #[cfg(feature = "captions")]
    pub fn text_rotated(&mut self, x: f32, y: f32, text: &str, quarter_turns: i32) -> bool {
        let q = quarter_turns.rem_euclid(4);
        if q == 0 {
            return self.text(x, y, text);
        }
        let (tw, th) = self.measure_text(text);
        // with a margin for the outline
        let (w, h) = (tw.ceil() as u32 + 4, th.ceil() as u32 + 4);
        if w > self.width || h > self.height {
            return false;
        }
        // drawn upright in a corner of the canvas cleared for it, taken out,
        // and the corner put back as it was
        let (cw, row) = (self.width as usize, w as usize * 4);
        let saved: Vec<u8> = (0..h as usize)
            .flat_map(|r| self.pixels[r * cw * 4..r * cw * 4 + row].to_vec())
            .collect();
        for r in 0..h as usize {
            self.pixels[r * cw * 4..r * cw * 4 + row].fill(0);
        }
        let (touched, dirty, content) = (self.touched, self.dirty.clone(), self.content.clone());
        let drawn = self.text(2.0, 2.0, text);
        let upright: Vec<u8> = (0..h as usize)
            .flat_map(|r| self.pixels[r * cw * 4..r * cw * 4 + row].to_vec())
            .collect();
        for r in 0..h as usize {
            self.pixels[r * cw * 4..r * cw * 4 + row]
                .copy_from_slice(&saved[r * row..(r + 1) * row]);
        }
        (self.touched, self.dirty, self.content) = (touched, dirty, content);
        if !drawn {
            return false;
        }
        // turned: (u, v) upright to (i, j) on the canvas
        let (rw, rh) = if q % 2 == 1 { (h, w) } else { (w, h) };
        let (x0, y0) = (x.round() as i32, y.round() as i32);
        let mut any = false;
        for j in 0..rh {
            for i in 0..rw {
                let (u, v) = match q {
                    1 => (w - 1 - j, i),
                    2 => (w - 1 - i, h - 1 - j),
                    _ => (j, h - 1 - i),
                };
                let s = &upright[(v as usize * w as usize + u as usize) * 4..][..4];
                let sa = s[3] as f32 / 255.0;
                let (px, py) = (x0 + i as i32, y0 + j as i32);
                if sa == 0.0
                    || px < 0
                    || py < 0
                    || px >= self.width as i32
                    || py >= self.height as i32
                {
                    continue;
                }
                let d = &mut self.pixels[(py as usize * cw + px as usize) * 4..][..4];
                let da = d[3] as f32 / 255.0;
                let oa = sa + da * (1.0 - sa);
                for c in 0..3 {
                    d[c] = ((s[c] as f32 * sa + d[c] as f32 * da * (1.0 - sa)) / oa).round() as u8;
                }
                d[3] = (oa * 255.0).round() as u8;
                any = true;
            }
        }
        if any {
            self.touched = true;
            self.mark_rows(
                y0.max(0) as u32,
                ((y0 + rh as i32).max(0) as u32).min(self.height),
            );
        }
        any
    }

    /// The one implementation behind [`text`](Overlay::text),
    /// [`text_right`](Overlay::text_right) and
    /// [`text_centered`](Overlay::text_centered).
    ///
    /// `set_style` then draw, rather than a helper handing back a styled
    /// painter: the draw needs `self.painter` and `self.pixels` borrowed mutably
    /// at once, which the compiler allows for two fields of `self` named in the
    /// same body and not for a method that borrows all of it.
    #[cfg(feature = "captions")]
    fn draw_text(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        align: crate::captions::CaptionAlign,
    ) -> bool {
        use crate::captions::CaptionAlign;
        // inside a window: none of it outside (text is drawn by its own
        // painter, so what falls outside is put back as it was)
        let kept = match self.window {
            Some((wx0, wy0, wx1, wy1)) => {
                // Measured as the painter will lay it out from this anchor:
                // `measure_text` wraps at the caption width instead, and a line
                // that fits there but not here comes out wider than the box,
                // past the window (with a wider font, on Linux).
                let (tw, th) = self.measure_text_at(text, x, align);
                let left = match align {
                    CaptionAlign::Left => x,
                    CaptionAlign::Right => x - tw,
                    CaptionAlign::Center => x - tw * 0.5,
                };
                // a little round the box: glyphs overhang their advance
                let m = th.max(4.0);
                // and a block that would overhang the bottom is slid up
                let top = y.min(self.height as f32 - th);
                let (bx0, by0) = (
                    (left - m).floor().max(0.0) as u32,
                    (top - m).floor().max(0.0) as u32,
                );
                let (bx1, by1) = (
                    ((left + tw + m).ceil().max(0.0) as u32).min(self.width),
                    ((y + th * 2.0 + m).ceil().max(0.0) as u32).min(self.height),
                );
                if bx1 <= wx0 || bx0 >= wx1 || by1 <= wy0 || by0 >= wy1 {
                    return false;
                }
                if bx0 >= wx0 && by0 >= wy0 && bx1 <= wx1 && by1 <= wy1 {
                    None
                } else {
                    let mut saved = Vec::with_capacity(((bx1 - bx0) * (by1 - by0) * 4) as usize);
                    for row in by0..by1 {
                        let a = ((row * self.width + bx0) * 4) as usize;
                        let b = ((row * self.width + bx1) * 4) as usize;
                        saved.extend_from_slice(&self.pixels[a..b]);
                    }
                    Some((bx0, by0, bx1, by1, saved, (wx0, wy0, wx1, wy1)))
                }
            }
            None => None,
        };
        let style = self.text_style();
        let (w, h) = (self.width, self.height);
        self.apply_text_style();
        let painter = self
            .painter
            .get_or_insert_with(crate::captions::CaptionPainter::new);
        painter.set_style(style);
        let pixels = &mut self.pixels;
        let drawn = match align {
            CaptionAlign::Left => painter.draw_text_at(pixels, w, h, x, y, text),
            CaptionAlign::Right => painter.draw_text_at_right(pixels, w, h, x, y, text),
            CaptionAlign::Center => painter.draw_text_at_center(pixels, w, h, x, y, text),
        };
        // Asked, not guessed: the painter re-wraps against the space left of
        // the anchor and slides the block up off the bottom edge, so the rows a
        // string lands on are not `y..y + measured height`.
        let rows = painter.last_rows();
        if let Some((bx0, by0, bx1, by1, saved, (wx0, wy0, wx1, wy1))) = kept {
            let span = (bx1 - bx0) as usize * 4;
            for row in by0..by1 {
                let inside_row = row >= wy0 && row < wy1;
                for col in bx0..bx1 {
                    if inside_row && col >= wx0 && col < wx1 {
                        continue;
                    }
                    let at = ((row * self.width + col) * 4) as usize;
                    let from = (row - by0) as usize * span + (col - bx0) as usize * 4;
                    self.pixels[at..at + 4].copy_from_slice(&saved[from..from + 4]);
                }
            }
        }
        self.touched |= drawn;
        if let Some((y0, y1)) = rows {
            self.mark_rows(y0, y1);
        }
        drawn
    }

    /// The size `text` is drawn at from an anchor at `x` (see
    /// `CaptionPainter::measure_at`).
    #[cfg(feature = "captions")]
    fn measure_text_at(
        &mut self,
        text: &str,
        x: f32,
        align: crate::captions::CaptionAlign,
    ) -> (f32, f32) {
        let style = self.text_style();
        let w = self.width;
        self.apply_text_style();
        let painter = self
            .painter
            .get_or_insert_with(crate::captions::CaptionPainter::new);
        painter.set_style(style);
        painter.measure_at(text, w, x, align)
    }

    /// Width and height of `text` in pixels, without drawing it — for
    /// right-aligning a read-out or sizing a box behind a label.
    #[cfg(feature = "captions")]
    pub fn measure_text(&mut self, text: &str) -> (f32, f32) {
        let style = self.text_style();
        let w = self.width;
        self.apply_text_style();
        let painter = self
            .painter
            .get_or_insert_with(crate::captions::CaptionPainter::new);
        painter.set_style(style);
        let laid = painter.measure(text, w);
        (laid.width, laid.height)
    }

    /// The size of `text` as one line, however wide: `measure_text`
    /// (Self::measure_text) lays it out as a caption, which wraps it inside
    /// the frame's safe width — a UI's line of text wider than that came out
    /// narrower than it is drawn (so mis-wrapped and mis-centred).
    #[cfg(feature = "captions")]
    pub fn measure_line(&mut self, text: &str) -> (f32, f32) {
        let style = self.text_style();
        self.apply_text_style();
        let painter = self
            .painter
            .get_or_insert_with(crate::captions::CaptionPainter::new);
        painter.set_style(style);
        painter.measure_size(text, 1 << 24)
    }

    /// The current fill, stroke and type size as a caption style. Text with no
    /// fill set would be invisible rather than absent, so it falls back to
    /// white — `no_fill` is about shapes, and a `text` call is an instruction to
    /// draw something.
    #[cfg(feature = "captions")]
    fn text_style(&self) -> crate::captions::CaptionStyle {
        let rgba = |p: &Paint| {
            [
                p.encoded[0],
                p.encoded[1],
                p.encoded[2],
                (p.alpha * 255.0 + 0.5) as u8,
            ]
        };
        let fill = self.fill.unwrap_or_else(|| Paint::new(Color::WHITE, 1.0));
        crate::captions::CaptionStyle {
            font_size: self.text_size,
            color: rgba(&fill),
            // No box and no shadow: this is a drawing primitive, and anything
            // behind the text is a `rect` the caller can place themselves.
            background: [0, 0, 0, 0],
            shadow_color: [0, 0, 0, 0],
            outline_color: self.stroke.as_ref().map_or([0, 0, 0, 0], rgba),
            outline_width: match self.stroke {
                Some(_) => self.stroke_weight * 0.5,
                None => 0.0,
            },
            padding: 0.0,
            margin: 0.0,
            letter_spacing: self.text_letter_spacing,
            ..Default::default()
        }
    }

    /// Fill then stroke one distance field — the shared body of every closed
    /// primitive. `sdf` is negative inside, in pixels.
    fn shape<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, sdf: F)
    where
        F: Fn(f32, f32) -> f32,
    {
        if let Some(paint) = self.fill {
            self.paint(x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0, &paint, |px, py| {
                (sdf(px, py), f32::INFINITY)
            });
        }
        if let Some(paint) = self.stroke {
            let half = self.stroke_weight * 0.5;
            // The outline is a stroke whose centre line is the edge: the
            // distance to it is the field folded about zero.
            let pad = half + 1.0;
            self.paint(x0 - pad, y0 - pad, x1 + pad, y1 + pad, &paint, |px, py| {
                (sdf(px, py).abs() - half, half)
            });
        }
    }

    /// A stroke `half` either side of a centre line, in the stroke colour.
    /// `centre` is the unsigned distance to the line.
    fn stroke_centre<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, half: f32, centre: F)
    where
        F: Fn(f32, f32) -> f32,
    {
        let Some(paint) = self.stroke else {
            return;
        };
        let pad = half + 1.0;
        self.paint(x0 - pad, y0 - pad, x1 + pad, y1 + pad, &paint, |px, py| {
            (centre(px, py) - half, half)
        });
    }

    /// [`shape`](Self::shape) of a field dear to measure: see
    /// [`paint_wide`](Self::paint_wide).
    fn shape_wide<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, sdf: F)
    where
        F: Fn(f32, f32) -> f32 + Sync,
    {
        if let Some(paint) = self.fill {
            self.paint_wide(x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0, &paint, |px, py| {
                (sdf(px, py), f32::INFINITY)
            });
        }
        if let Some(paint) = self.stroke {
            let half = self.stroke_weight * 0.5;
            let pad = half + 1.0;
            self.paint_wide(x0 - pad, y0 - pad, x1 + pad, y1 + pad, &paint, |px, py| {
                (sdf(px, py).abs() - half, half)
            });
        }
    }

    /// The inside of a rectangle with corners of radius `r`, between its
    /// corners' rows, a pixel and more from its edges: where an opaque fill
    /// covers wholly, written a row at a time (a panel of a window is most of
    /// what a UI paints). What's filled so the next `paint` passes over.
    fn fill_inside(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let Some(paint) = self.fill.filter(|p| p.alpha >= 1.0) else {
            return;
        };
        let up = |v: f32| v.ceil().max(0.0) as u32;
        let down = |v: f32| v.floor().max(0.0) as u32;
        let (ix0, iy0) = (up(x0 + 1.0), up(y0 + r + 1.0));
        let (ix1, iy1) = (
            down(x1 - 1.0).min(self.width),
            down(y1 - r - 1.0).min(self.height),
        );
        let (ix0, iy0, ix1, iy1) = self.windowed((ix0, iy0, ix1, iy1));
        // (a small one's tiles cost as little)
        if ix1 <= ix0 + 64 || iy1 <= iy0 + 16 {
            return;
        }
        let px = [paint.encoded[0], paint.encoded[1], paint.encoded[2], 255];
        self.mark_rows(iy0, iy1);
        for py in iy0..iy1 {
            let row = (py as usize * self.width as usize + ix0 as usize) * 4;
            let (pixels, _) = self.pixels[row..row + (ix1 - ix0) as usize * 4].as_chunks_mut::<4>();
            pixels.fill(px);
        }
        self.touched = true;
        self.filled = Some((ix0, iy0, ix1, iy1));
    }

    /// Rasterise one field over a bounding box.
    ///
    /// `field` gives, at a pixel centre, the distance outside the shape's edge
    /// (negative inside) and the half-width of the stroke the shape is —
    /// `f32::INFINITY` for a filled shape, which has an edge and no centre
    /// line. A stroke's coverage is the box-filtered share of the pixel it
    /// covers ([`sdf::coverage_stroke`]), which is what keeps a line thinner
    /// than a pixel at its own weight instead of drawing it dark and two
    /// pixels wide.
    fn paint<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, paint: &Paint, field: F)
    where
        F: Fn(f32, f32) -> (f32, f32),
    {
        let Some((filled, b)) = self.painted(x0, y0, x1, y1, paint) else {
            return;
        };
        let (space, width) = (self.blend, self.width as usize);
        let rows = &mut self.pixels[b.1 as usize * width * 4..b.3 as usize * width * 4];
        self.touched |= paint_band(rows, width, space, paint, filled, b, &field);
    }

    /// [`paint`](Self::paint) of a field dear to measure, over the cores when
    /// it is large (`parallel`). The bands are whole tiles, so the picture is
    /// the same to the byte.
    fn paint_wide<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, paint: &Paint, field: F)
    where
        F: Fn(f32, f32) -> (f32, f32) + Sync,
    {
        #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
        {
            use rayon::prelude::*;
            /// Rows in a band (tiles are 8), and the pixels worth splitting.
            const BAND_ROWS: u32 = 32;
            const WORTH: u32 = 40_000;
            let Some((filled, b)) = self.painted(x0, y0, x1, y1, paint) else {
                return;
            };
            let (space, width) = (self.blend, self.width as usize);
            let rows = &mut self.pixels[b.1 as usize * width * 4..b.3 as usize * width * 4];
            self.touched |= if (b.2 - b.0) * (b.3 - b.1) < WORTH {
                paint_band(rows, width, space, paint, filled, b, &field)
            } else {
                rows.par_chunks_mut(BAND_ROWS as usize * width * 4)
                    .enumerate()
                    .map(|(i, rows)| {
                        let y = b.1 + i as u32 * BAND_ROWS;
                        let band = (b.0, y, b.2, (y + BAND_ROWS).min(b.3));
                        paint_band(rows, width, space, paint, filled, band, &field)
                    })
                    .reduce(|| false, |a, b| a | b)
            };
        }
        #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
        self.paint(x0, y0, x1, y1, paint, field);
    }

    /// What painting in a box starts with: the part `fill_inside` has done and
    /// the pixels to walk, which are marked; nothing if there are none.
    #[allow(clippy::type_complexity)]
    fn painted(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        paint: &Paint,
    ) -> Option<(Option<(u32, u32, u32, u32)>, (u32, u32, u32, u32))> {
        let filled = self.filled.take();
        if paint.alpha <= 0.0 {
            return None;
        }
        let lo_x = x0.floor().max(0.0) as u32;
        let lo_y = y0.floor().max(0.0) as u32;
        let hi_x = (x1.ceil().max(0.0) as u32 + 1).min(self.width);
        let hi_y = (y1.ceil().max(0.0) as u32 + 1).min(self.height);
        let (lo_x, lo_y, hi_x, hi_y) = self.windowed((lo_x, lo_y, hi_x, hi_y));
        if lo_x >= hi_x || lo_y >= hi_y {
            return None;
        }
        // Once per primitive, from its bounding box, rather than per pixel in
        // the loop below. Conservative by at most a row of coverage either side
        // of the shape, which is a row of upload and not a wrong picture.
        self.mark_rows(lo_y, hi_y);
        Some((filled, (lo_x, lo_y, hi_x, hi_y)))
    }
}

/// Grow a row band to cover `y0..y1`.
/// Row ranges, half-open, sorted and apart from each other.
#[derive(Debug, Clone, Default, PartialEq)]
struct Bands(Vec<(u32, u32)>);

impl Bands {
    /// Rows closer than this are one band: an upload has a cost of its own.
    const JOIN: u32 = 16;
    /// More bands than this become fewer, joining the closest, so a frame of
    /// scattered text does not turn into hundreds of uploads.
    const MOST: usize = 8;

    fn add(&mut self, y0: u32, y1: u32) {
        if y0 >= y1 {
            return;
        }
        let (mut a, mut b) = (y0, y1);
        let mut kept = Vec::with_capacity(self.0.len() + 1);
        for &(c, d) in &self.0 {
            if d + Self::JOIN < a || b + Self::JOIN < c {
                kept.push((c, d));
            } else {
                a = a.min(c);
                b = b.max(d);
            }
        }
        kept.push((a, b));
        kept.sort_unstable();
        while kept.len() > Self::MOST {
            let closest = (1..kept.len())
                .min_by_key(|&i| kept[i].0 - kept[i - 1].1)
                .unwrap();
            kept[closest - 1].1 = kept[closest].1;
            kept.remove(closest);
        }
        self.0 = kept;
    }
}

/// What [`Overlay::paint`] paints, of one band of rows: `pixels` are whole rows
/// of `width` from `lo_y`. Whether it put anything down.
#[allow(clippy::too_many_arguments)]
fn paint_band<F>(
    pixels: &mut [u8],
    width: usize,
    space: BlendSpace,
    paint: &Paint,
    filled: Option<(u32, u32, u32, u32)>,
    (lo_x, lo_y, hi_x, hi_y): (u32, u32, u32, u32),
    field: &F,
) -> bool
where
    F: Fn(f32, f32) -> (f32, f32),
{
    let mut touched = false;
    let table = decode_table(space);
    let colour = colour_in(space, paint.linear);
    // How far either side of an edge a pixel can be partly covered: half
    // the widest footprint a pixel has across an edge, at 45 degrees.
    const BAND: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let outer = |px: f32, py: f32| field(px, py).0;
    // Walked in tiles so whole tiles can be settled from one evaluation.
    // A signed distance field is 1-Lipschitz — moving a pixel changes it by
    // at most a pixel — so if the centre of a tile is further than the
    // tile's own radius from the edge, every sample in it is on the same
    // side and none of them needs evaluating. Coverage ramps over
    // `d` in `-BAND..BAND`, so that is the margin to clear.
    //
    // This is most of the cost of a large shape. `polygon` measures the
    // distance to every edge at every pixel, and a Voronoi cell covering an
    // eighth of a 1000x640 view is 80,000 pixels of which perhaps 3,000 are
    // near an edge. Eight such cells, filled and stroked, with the Delaunay
    // edges over the top: 96 ms a frame before tiling, 5 ms after. A
    // read-out and a gradient legend — which is what most frames draw — is
    // 183 us either way, so this costs nothing in the common case.
    const TILE: u32 = 8;
    for ty in (lo_y..hi_y).step_by(TILE as usize) {
        let ty1 = (ty + TILE).min(hi_y);
        for tx in (lo_x..hi_x).step_by(TILE as usize) {
            let tx1 = (tx + TILE).min(hi_x);
            if filled.is_some_and(|(x0, y0, x1, y1)| tx >= x0 && tx1 <= x1 && ty >= y0 && ty1 <= y1)
            {
                continue; // done (`fill_inside`)
            }
            // Furthest a sample centre in this tile can be from its middle.
            // The tile may be clipped, so this is measured and not assumed.
            let rx = (tx1 - tx) as f32 * 0.5 - 0.5;
            let ry = (ty1 - ty) as f32 * 0.5 - 0.5;
            let radius = (rx * rx + ry * ry).sqrt();
            let middle = outer((tx + tx1) as f32 * 0.5, (ty + ty1) as f32 * 0.5);
            if middle - radius >= BAND {
                continue; // wholly outside
            }
            // Wholly inside, so every sample is fully covered and the
            // field never has to be asked again. A stroke thinner than
            // the band never gets here: its outer distance is at least
            // minus its half-width.
            let solid = middle + radius <= -BAND;

            // Opaque over anything: every pixel of a solid tile becomes the
            // paint's own encoded colour, whatever was under it, so the
            // blend (two transfer functions a channel) can be skipped and
            // the tile written as rows of one colour. Panels painted over
            // panels — the common case in a UI — are mostly this.
            if solid && paint.alpha >= 1.0 {
                let px = [paint.encoded[0], paint.encoded[1], paint.encoded[2], 255];
                for py in ty..ty1 {
                    let row = ((py - lo_y) as usize * width + tx as usize) * 4;
                    let (run, _) = pixels[row..row + (tx1 - tx) as usize * 4].as_chunks_mut::<4>();
                    run.fill(px);
                }
                touched = true;
                continue;
            }

            for py in ty..ty1 {
                let row = (py - lo_y) as usize * width;
                for px in tx..tx1 {
                    let alpha = if solid {
                        paint.alpha
                    } else {
                        let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
                        let (d, half) = field(cx, cy);
                        let coverage = if d >= BAND {
                            0.0
                        } else if d <= -BAND {
                            1.0
                        } else {
                            // In the band: how wide the pixel is across the
                            // edge here sets how wide the ramp is. Forward
                            // differences for an edge. A stroke's distance is
                            // folded about its centre line, and a step across
                            // that crease shortens the difference on its
                            // axis — so per axis the larger of the forward
                            // and backward one, which a crease cannot shorten
                            // both of.
                            let e = 0.5;
                            let mut gx = (outer(cx + e, cy) - d) / e;
                            let mut gy = (outer(cx, cy + e) - d) / e;
                            if half.is_finite() {
                                gx = gx.abs().max(((d - outer(cx - e, cy)) / e).abs());
                                gy = gy.abs().max(((d - outer(cx, cy - e)) / e).abs());
                            }
                            let w = sdf::footprint(Vector2::new(gx, gy));
                            if half.is_finite() {
                                sdf::coverage_stroke(d + half, half, w)
                            } else {
                                sdf::coverage_edge(d, w)
                            }
                        };
                        if coverage <= 0.0 {
                            continue;
                        }
                        paint.alpha * coverage
                    };
                    let i = (row + px as usize) * 4;
                    let dst = &mut pixels[i..i + 4];
                    let da = dst[3] as f32 / 255.0;
                    if da <= 0.0 {
                        // Nothing underneath, so there is nothing to mix
                        // with and the encoded colour goes straight down.
                        // The common case on a cleared canvas, and it skips
                        // both transfer functions.
                        dst[0] = paint.encoded[0];
                        dst[1] = paint.encoded[1];
                        dst[2] = paint.encoded[2];
                        dst[3] = (alpha * 255.0 + 0.5) as u8;
                    } else {
                        let out_a = alpha + da * (1.0 - alpha);
                        for c in 0..3 {
                            let under = table[dst[c] as usize];
                            let mixed = (colour[c] * alpha + under * da * (1.0 - alpha)) / out_a;
                            dst[c] = encode_in(space, mixed);
                        }
                        dst[3] = (out_a * 255.0 + 0.5) as u8;
                    }
                    touched = true;
                }
            }
        }
    }
    touched
}

#[cfg(test)]
mod tests {

    /// A panel filled a row at a time is the one its field paints.
    #[test]
    fn a_rounded_rect_filled_inside_is_the_same_picture() {
        for (x, y, w, h, r) in [
            (10.0, 10.0, 300.0, 200.0, 12.0),
            (3.4, 7.7, 211.3, 120.6, 20.0),
            (-20.0, -15.0, 400.0, 300.0, 0.0),
            (5.5, 5.5, 90.0, 30.0, 15.0),
        ] {
            for stroke in [false, true] {
                let blank = || {
                    let mut a = Overlay::new(320, 240);
                    a.fill(Color::from_srgb([0.2, 0.4, 0.7]));
                    if stroke {
                        a.stroke(Color::WHITE);
                        a.stroke_weight(6.0);
                    } else {
                        a.no_stroke();
                    }
                    a
                };
                let (mut a, mut b) = (blank(), blank());
                a.rounded_rect(x, y, w, h, r);
                let (hx, hy) = (w * 0.5, h * 0.5);
                let (cx, cy) = (x + hx, y + hy);
                let half = Vector2::new(hx, hy);
                b.shape(x, y, x + w, y + h, |px, py| {
                    d2::round_rect(Vector2::new(px - cx, py - cy), half, r)
                });
                assert!(a.pixels() == b.pixels(), "{x} {y} {w} {h} {r} {stroke}");
            }
        }
    }

    #[test]
    fn copy_rect_moves_pixels_in_place_and_clips() {
        let mut o = Overlay::new(4, 4);
        // rows coloured by their index
        for y in 0..4u8 {
            o.put_image_data(0, y as i32, 4, 1, &[y * 10, 0, 0, 255].repeat(4));
        }
        o.mark_uploaded();
        // up a row (a terminal scrolling): rows 1..4 to 0..3
        o.copy_rect(0, 1, 4, 3, 0, 0);
        let red = |o: &Overlay, y: usize| o.pixels()[y * 16];
        assert_eq!(
            [red(&o, 0), red(&o, 1), red(&o, 2), red(&o, 3)],
            [10, 20, 30, 30]
        );
        assert_eq!(o.dirty_rows(), Some((0, 3)));
        // down a row, overlapping
        o.copy_rect(0, 0, 4, 3, 0, 1);
        assert_eq!(
            [red(&o, 0), red(&o, 1), red(&o, 2), red(&o, 3)],
            [10, 10, 20, 30]
        );
        // half off the canvas, either end: clipped, not a panic
        o.copy_rect(-2, -2, 100, 100, 1, 1);
        o.copy_rect(3, 3, 5, 5, -10, -10);
        o.copy_rect(0, 0, 4, 4, 10, 10);
    }
    /// An opaque fill over existing pixels takes the fast path: the same
    /// bytes the blend gives, and the edges still anti-aliased.
    #[test]
    fn opaque_fill_over_paint_matches_the_blend() {
        let mut fast = Overlay::new(64, 64);
        fast.fill(Color::new(0.2, 0.4, 0.8));
        fast.rect(0.0, 0.0, 64.0, 64.0);
        fast.fill(Color::new(0.9, 0.3, 0.1));
        fast.rect(10.3, 10.3, 40.0, 40.0);
        // the same picture, the second fill a hair under opaque (the blend)
        let mut slow = Overlay::new(64, 64);
        slow.fill(Color::new(0.2, 0.4, 0.8));
        slow.rect(0.0, 0.0, 64.0, 64.0);
        slow.fill_alpha(Color::new(0.9, 0.3, 0.1), 0.99999);
        slow.rect(10.3, 10.3, 40.0, 40.0);
        let diff = fast
            .pixels()
            .iter()
            .zip(slow.pixels())
            .map(|(a, b)| (*a as i32 - *b as i32).abs())
            .max()
            .unwrap();
        assert!(diff <= 1, "max difference {diff}");
        // the middle is the fill's colour exactly, the edge a mix
        let at = |x: usize, y: usize| &fast.pixels()[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
        assert_eq!(at(30, 30)[3], 255);
        assert_ne!(at(10, 30), at(30, 30));
    }

    use super::*;

    #[cfg(feature = "captions")]
    #[test]
    fn text_stops_at_the_window() {
        let mut o = Overlay::new(240, 60);
        o.text_size(18.0);
        o.fill(Color::WHITE);
        o.set_window(Some((0, 0, 60, 60)));
        assert!(o.text(4.0, 10.0, "A long line of text"));
        o.set_window(None);
        let px = o.pixels();
        let lit = |x0: u32, x1: u32| {
            (0..60u32).any(|y| (x0..x1).any(|x| px[((y * 240 + x) * 4 + 3) as usize] > 0))
        };
        assert!(lit(0, 60), "nothing drawn inside");
        assert!(!lit(60, 240), "drawn past the window");
        // wholly outside: nothing at all
        o.set_window(Some((0, 0, 60, 60)));
        assert!(!o.text(120.0, 10.0, "Far away"));
    }

    /// The case `text_stops_at_the_window` met only on Linux's wider font,
    /// made on purpose: a line too wide for the caption width (80% of the
    /// overlay) and narrow enough for the space from its anchor, so the two
    /// measures disagree whatever the font.
    #[cfg(feature = "captions")]
    #[test]
    fn a_window_holds_a_line_measure_text_would_wrap() {
        const W: u32 = 800;
        let mut o = Overlay::new(W, 80);
        o.text_size(16.0);
        o.fill(Color::WHITE);
        let left = crate::captions::CaptionAlign::Left;
        let (_, one_line) = o.measure_text("m");
        // As long as one line from the anchor allows: well past the caption
        // width, so `measure_text` wraps it.
        let mut line = String::from("m");
        while o.measure_text_at(&format!("{line} m"), 4.0, left).1 <= one_line * 1.5 {
            line.push_str(" m");
        }
        let (w, _) = o.measure_text_at(&line, 4.0, left);
        let (mw, mh) = o.measure_text(&line);
        // What the window's box used to be: the measured width and a margin of
        // its height. The line drawn must reach past it, or this proves nothing.
        assert!(
            w > mw + mh.max(4.0) + 8.0,
            "drawn {w} wide, measured {mw} + {mh}"
        );
        o.set_window(Some((0, 0, 100, 80)));
        assert!(o.text(4.0, 10.0, &line));
        o.set_window(None);
        let px = o.pixels();
        let lit = (0..80u32).any(|y| (100..W).any(|x| px[((y * W + x) * 4 + 3) as usize] > 0));
        assert!(!lit, "drawn past the window");
    }

    #[cfg(feature = "captions")]
    #[test]
    fn rotated_text_is_tall_and_leaves_the_rest() {
        let mut o = Overlay::new(200, 200);
        o.fill(Color::WHITE);
        o.text_size(16.0);
        let (tw, _) = o.measure_text("Voltage");
        assert!(o.text_rotated(10.0, 20.0, "Voltage", 1));
        // ink only inside the turned block: narrow and tall
        let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
        for y in 0..200 {
            for x in 0..200 {
                if o.pixels()[(y * 200 + x) as usize * 4 + 3] > 0 {
                    (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
                }
            }
        }
        assert!(x0 >= 10 && y0 >= 20, "inside the block: {x0},{y0}");
        assert!(
            y1 - y0 > x1 - x0,
            "taller than wide: {}x{}",
            x1 - x0,
            y1 - y0
        );
        assert!((y1 - y0) as f32 >= tw * 0.8, "as tall as the text is long");
        // the corner used to draw it upright put back (transparent)
        assert_eq!(o.pixels()[3], 0);
    }

    #[test]
    fn put_image_data_copies_clipped_and_marks_the_rows() {
        let mut o = Overlay::new(4, 3);
        o.mark_uploaded();
        // A 2 × 2 image hanging off the right edge at (3, 1): one column lands.
        let img = [
            10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160,
        ];
        o.put_image_data(3, 1, 2, 2, &img);
        assert!(o.touched());
        assert_eq!(o.dirty_rows(), Some((1, 3)));
        assert_eq!(at(&o, 3, 1), [10, 20, 30, 40]);
        assert_eq!(at(&o, 3, 2), [90, 100, 110, 120]);
        assert_eq!(at(&o, 2, 1), [0, 0, 0, 0]);
        // Replaces rather than blends: transparent pixels erase.
        o.put_image_data(3, 1, 1, 1, &[0, 0, 0, 0]);
        assert_eq!(at(&o, 3, 1), [0, 0, 0, 0]);
        // Wholly outside: nothing.
        o.put_image_data(-5, 0, 2, 2, &img);
        assert_eq!(at(&o, 0, 0), [0, 0, 0, 0]);
    }

    /// Straight-alpha RGBA at a pixel.
    fn at(o: &Overlay, x: u32, y: u32) -> [u8; 4] {
        let (w, _) = o.size();
        let i = (y as usize * w as usize + x as usize) * 4;
        let p = o.pixels();
        [p[i], p[i + 1], p[i + 2], p[i + 3]]
    }

    /// The table has to give the same byte as the curve it replaces, not a
    /// close one — every pixel of every overlapping shape goes through it, and
    /// an off-by-one would be a banding artefact nobody could trace back here.
    /// Swept finely enough to land either side of all 255 switchover points.
    #[test]
    fn the_encode_table_matches_the_curve_it_replaces() {
        let mut differing = Vec::new();
        const STEPS: u32 = 200_000;
        for i in 0..=STEPS {
            let v = i as f32 / STEPS as f32;
            if srgb_encode(v) != srgb_encode_by_curve(v) {
                differing.push(v);
            }
        }
        // Then every switchover and the representable value either side of it,
        // which is where the two can actually disagree and which a sweep of any
        // density will mostly step over.
        for &t in srgb_encode_thresholds().iter() {
            for v in [
                f32::from_bits(t.to_bits().saturating_sub(1)),
                t,
                f32::from_bits(t.to_bits() + 1),
            ] {
                if srgb_encode(v) != srgb_encode_by_curve(v) {
                    differing.push(v);
                }
            }
        }
        assert!(
            differing.is_empty(),
            "{} values encode differently, e.g. {:?} -> {} by table, {} by curve",
            differing.len(),
            differing[0],
            srgb_encode(differing[0]),
            srgb_encode_by_curve(differing[0])
        );
        // And the ends, which a sweep can miss.
        assert_eq!(srgb_encode(0.0), 0);
        assert_eq!(srgb_encode(1.0), 255);
        assert_eq!(srgb_encode(-5.0), 0, "clamped");
        assert_eq!(srgb_encode(5.0), 255, "clamped");
        // Round trip against the decode table, which is the other half of the
        // pair: every byte must encode back to itself.
        let decode = srgb_decode_table();
        for b in 0..=255u8 {
            assert_eq!(
                srgb_encode(decode[b as usize]),
                b,
                "byte {b} did not survive decode then encode"
            );
        }
    }

    /// Where the 2.29 ns against 6.00 ns in [`srgb_encode`]'s own docs comes
    /// from. Ignored by default rather than asserted: the ratio is stable but
    /// the absolute numbers are not, and a timing assertion in a test suite
    /// fails for reasons that have nothing to do with the code.
    #[test]
    #[ignore]
    fn the_encode_table_is_faster_than_the_curve() {
        let vals: Vec<f32> = (0..1 << 16)
            .map(|i| (i as f32) / ((1 << 16) as f32))
            .collect();
        let reps = 200;
        for (label, f) in [
            ("table", srgb_encode as fn(f32) -> u8),
            ("curve", srgb_encode_by_curve as fn(f32) -> u8),
        ] {
            let mut best = f64::MAX;
            for _ in 0..7 {
                let t = std::time::Instant::now();
                let mut acc = 0u64;
                for _ in 0..reps {
                    for &v in &vals {
                        acc += f(v) as u64;
                    }
                }
                let ns = t.elapsed().as_secs_f64() * 1e9 / (reps * vals.len()) as f64;
                best = best.min(ns);
                std::hint::black_box(acc);
            }
            eprintln!("{label}: {best:.2} ns/call");
        }
    }

    #[test]
    fn a_new_overlay_is_transparent_and_untouched() {
        let o = Overlay::new(8, 4);
        assert_eq!(o.size(), (8, 4));
        assert_eq!(o.pixels().len(), 8 * 4 * 4);
        assert!(o.pixels().iter().all(|&b| b == 0));
        assert!(!o.touched());
    }

    #[test]
    fn a_filled_rect_is_opaque_inside_and_untouched_outside() {
        let mut o = Overlay::new(32, 32);
        o.fill(Color::WHITE);
        o.no_stroke();
        o.rect(8.0, 8.0, 16.0, 16.0);
        assert!(o.touched());
        assert_eq!(at(&o, 16, 16), [255, 255, 255, 255], "centre");
        assert_eq!(at(&o, 2, 2), [0, 0, 0, 0], "outside stays clear");
        assert_eq!(at(&o, 30, 30), [0, 0, 0, 0], "outside stays clear");
    }

    /// The reason the rasteriser is a distance field: a half-pixel offset has
    /// to land as half coverage, not as a snapped edge.
    #[test]
    fn edges_are_anti_aliased_rather_than_snapped() {
        let mut o = Overlay::new(16, 16);
        o.fill(Color::WHITE);
        o.no_stroke();
        // Left edge exactly through the centre of column 4.
        o.rect(4.5, 0.0, 8.0, 16.0);
        let a = at(&o, 4, 8)[3];
        assert!(
            (a as i32 - 128).abs() <= 4,
            "an edge through a pixel centre should be about half covered, got {a}"
        );
        assert_eq!(at(&o, 6, 8)[3], 255, "well inside");
        assert_eq!(at(&o, 2, 8)[3], 0, "well outside");
    }

    /// Alpha has to be straight (non-premultiplied) and the colour has to
    /// survive at low alpha, because the compositing pass assumes both.
    #[test]
    fn alpha_is_straight_so_colour_survives_transparency() {
        let mut o = Overlay::new(8, 8);
        o.no_stroke();
        o.fill_alpha(Color::WHITE, 0.25);
        o.rect(0.0, 0.0, 8.0, 8.0);
        let p = at(&o, 4, 4);
        assert_eq!(
            [p[0], p[1], p[2]],
            [255, 255, 255],
            "colour not premultiplied"
        );
        assert!(
            (p[3] as i32 - 64).abs() <= 2,
            "alpha {} should be ~64",
            p[3]
        );
    }

    /// Overlapping half-transparent fills must mix in linear light. Two 50%
    /// mid-greys over each other land on a different byte in each space, so
    /// this distinguishes them rather than just asserting the implementation.
    #[test]
    fn overlapping_fills_mix_in_linear_light() {
        let mut o = Overlay::new(8, 8);
        o.no_stroke();
        o.fill_alpha(Color::WHITE, 0.5);
        o.rect(0.0, 0.0, 8.0, 8.0);
        let under = at(&o, 4, 4);
        o.fill_alpha(Color::BLACK, 0.5);
        o.rect(0.0, 0.0, 8.0, 8.0);
        let got = at(&o, 4, 4);

        // The first layer's alpha is already a byte by the time the second one
        // reads it, and 0.5 rounds up to 128/255, so the stack lands a shade
        // above three quarters. Derived from what is actually in the buffer
        // rather than from the nominal halves, or this is off by one.
        let da = under[3] as f32 / 255.0;
        let out_a = 0.5 + da * 0.5;
        assert_eq!(got[3], (out_a * 255.0 + 0.5) as u8, "two 50% layers stack");

        // Black at 0.5 over white at `da`, mixed in linear light.
        let want = srgb_encode((0.0 * 0.5 + 1.0 * da * 0.5) / out_a);
        assert_eq!(got[0], want, "linear mix");
        // And it is not the answer sRGB-space blending would give, so the
        // assertion above is testing the space and not just the arithmetic.
        let naive = (0.0 * 0.5 + under[0] as f32 * da * 0.5) / out_a;
        assert!(
            (got[0] as f32 - naive).abs() > 8.0,
            "linear {} should differ from the sRGB-space mix {naive:.1}",
            got[0]
        );
    }

    #[test]
    fn a_circle_is_round_and_centred() {
        let mut o = Overlay::new(64, 64);
        o.fill(Color::WHITE);
        o.no_stroke();
        o.circle(32.0, 32.0, 20.0);
        assert_eq!(at(&o, 32, 32)[3], 255, "centre");
        for (x, y) in [(32u32, 14u32), (32, 50), (14, 32), (50, 32)] {
            assert_eq!(at(&o, x, y)[3], 255, "inside at ({x}, {y})");
        }
        for (x, y) in [(32u32, 8u32), (32, 56), (8, 32), (56, 32), (16, 16)] {
            assert_eq!(at(&o, x, y)[3], 0, "outside at ({x}, {y})");
        }
        // Area, as a check that the radius is a radius and not a diameter.
        let covered: f32 = o.pixels().chunks(4).map(|p| p[3] as f32 / 255.0).sum();
        let want = std::f32::consts::PI * 20.0 * 20.0;
        assert!(
            (covered - want).abs() < want * 0.02,
            "covered {covered:.1} against pi*r^2 = {want:.1}"
        );
    }

    #[test]
    fn an_unfilled_shape_draws_only_its_outline() {
        let mut o = Overlay::new(64, 64);
        o.no_fill();
        o.stroke(Color::WHITE);
        o.stroke_weight(4.0);
        o.circle(32.0, 32.0, 20.0);
        assert_eq!(at(&o, 32, 32)[3], 0, "the middle stays clear");
        assert_eq!(at(&o, 32, 12)[3], 255, "on the ring");
        assert_eq!(at(&o, 32, 2)[3], 0, "outside the ring");
        // A ring of width w at radius r has area 2*pi*r*w.
        let covered: f32 = o.pixels().chunks(4).map(|p| p[3] as f32 / 255.0).sum();
        let want = std::f32::consts::TAU * 20.0 * 4.0;
        assert!(
            (covered - want).abs() < want * 0.05,
            "covered {covered:.1} against 2*pi*r*w = {want:.1}"
        );
    }

    #[test]
    fn a_line_needs_a_stroke_and_ignores_the_fill() {
        let mut o = Overlay::new(32, 32);
        o.fill(Color::WHITE);
        o.no_stroke();
        o.line(2.0, 16.0, 30.0, 16.0);
        assert!(!o.touched(), "no stroke means no line");

        o.stroke(Color::WHITE);
        o.stroke_weight(2.0);
        o.line(2.0, 16.0, 30.0, 16.0);
        assert!(o.touched());
        assert_eq!(at(&o, 16, 16)[3], 255, "on the line");
        assert_eq!(at(&o, 16, 24)[3], 0, "off the line");
    }

    /// Alpha across column `x`, as coverage.
    fn column(o: &Overlay, x: u32) -> Vec<f32> {
        (0..o.size().1)
            .map(|y| at(o, x, y)[3] as f32 / 255.0)
            .collect()
    }

    /// A line thinner than a pixel draws at its own weight: its alpha peaks at
    /// its width and sums across it to its width, wherever it falls between
    /// pixel centres. The edge rule it replaced drew a 0.4-pixel line at 0.9
    /// alpha over two pixels — more than twice its ink.
    #[test]
    fn a_hairline_keeps_its_weight_between_pixels() {
        for k in 0..8 {
            let y = 16.0 + k as f32 / 8.0;
            let mut o = Overlay::new(32, 32);
            o.stroke(Color::WHITE);
            o.stroke_weight(0.4);
            o.line(2.0, y, 30.0, y);
            let col = column(&o, 16);
            let total: f32 = col.iter().sum();
            let peak = col.iter().cloned().fold(0.0, f32::max);
            assert!(
                (total - 0.4).abs() < 0.02,
                "at y {y}: {total} of ink for a 0.4 line"
            );
            assert!(peak <= 0.41, "at y {y}: peak {peak}");
        }
    }

    /// Along a thin diagonal the ink per column stays even: no beads where the
    /// line passes close to pixel centres and gaps where it does not.
    #[test]
    fn a_thin_diagonal_does_not_bead() {
        let mut o = Overlay::new(64, 64);
        o.stroke(Color::WHITE);
        o.stroke_weight(0.6);
        o.line(4.0, 4.3, 60.0, 60.3);
        let sums: Vec<f32> = (10..54).map(|x| column(&o, x).iter().sum()).collect();
        let mean = sums.iter().sum::<f32>() / sums.len() as f32;
        let spread = sums.iter().map(|s| (s - mean).abs()).fold(0.0, f32::max);
        // a 0.6-wide line at 45 degrees crosses each column over 0.6·√2
        assert!(
            (mean - 0.6 * std::f32::consts::SQRT_2).abs() < 0.03,
            "mean ink per column {mean}"
        );
        assert!(
            spread < 0.03,
            "ink per column varies by {spread} along the line"
        );
    }

    /// A translucent polyline covers its joints once: drawn segment by
    /// segment, the shared end pixels were blended twice and showed as beads.
    #[test]
    fn a_polyline_covers_its_joints_once() {
        let mut o = Overlay::new(48, 48);
        o.stroke_alpha(Color::WHITE, 0.5);
        o.stroke_weight(3.0);
        let pts = [
            Vector2::new(4.0, 24.0),
            Vector2::new(24.0, 24.0),
            Vector2::new(44.0, 24.0),
        ];
        o.polyline(&pts);
        let joint = at(&o, 24, 24)[3];
        let along = at(&o, 14, 24)[3];
        assert_eq!(joint, along, "the joint is no darker than the run");
        assert!((along as i32 - 128).abs() <= 1, "{along}");
    }

    #[test]
    fn a_polygon_fills_its_inside_whichever_way_it_is_wound() {
        let square = [
            Vector2::new(8.0, 8.0),
            Vector2::new(24.0, 8.0),
            Vector2::new(24.0, 24.0),
            Vector2::new(8.0, 24.0),
        ];
        let mut reversed: Vec<Vector2> = square.to_vec();
        reversed.reverse();
        for pts in [square.to_vec(), reversed] {
            let mut o = Overlay::new(32, 32);
            o.fill(Color::WHITE);
            o.no_stroke();
            o.polygon(&pts);
            assert_eq!(at(&o, 16, 16)[3], 255, "inside");
            assert_eq!(at(&o, 2, 2)[3], 0, "outside");
            let covered: f32 = o.pixels().chunks(4).map(|p| p[3] as f32 / 255.0).sum();
            assert!(
                (covered - 256.0).abs() < 8.0,
                "a 16x16 square should cover ~256 px, got {covered:.1}"
            );
        }
    }

    /// A concave polygon is where a winding-sign distance field and a crossing
    /// count disagree, so the notch has to come out empty.
    #[test]
    fn a_concave_polygon_keeps_its_notch_empty() {
        // An L, 20x20 with a 10x10 bite out of the bottom-right.
        let l = [
            Vector2::new(4.0, 4.0),
            Vector2::new(24.0, 4.0),
            Vector2::new(24.0, 14.0),
            Vector2::new(14.0, 14.0),
            Vector2::new(14.0, 24.0),
            Vector2::new(4.0, 24.0),
        ];
        let mut o = Overlay::new(32, 32);
        o.fill(Color::WHITE);
        o.no_stroke();
        o.polygon(&l);
        assert_eq!(at(&o, 8, 8)[3], 255, "the top-left arm");
        assert_eq!(at(&o, 20, 8)[3], 255, "the top-right arm");
        assert_eq!(at(&o, 8, 20)[3], 255, "the bottom-left arm");
        assert_eq!(at(&o, 20, 20)[3], 0, "the notch stays empty");
        let covered: f32 = o.pixels().chunks(4).map(|p| p[3] as f32 / 255.0).sum();
        assert!(
            (covered - 300.0).abs() < 10.0,
            "20x20 less 10x10 is 300 px, got {covered:.1}"
        );
    }

    #[test]
    fn drawing_off_canvas_is_clipped_rather_than_a_panic() {
        let mut o = Overlay::new(16, 16);
        o.fill(Color::WHITE);
        o.stroke(Color::BLACK);
        o.rect(-100.0, -100.0, 40.0, 40.0);
        o.rect(1e6, 1e6, 10.0, 10.0);
        o.circle(-5.0, 8.0, 4.0);
        o.line(-50.0, -50.0, 500.0, 500.0);
        o.polygon(&[
            Vector2::new(-10.0, -10.0),
            Vector2::new(-20.0, -10.0),
            Vector2::new(-15.0, -20.0),
        ]);
        // Negative and zero sizes have no inside and must not wrap around.
        o.rect(4.0, 4.0, 0.0, 8.0);
        o.rect(4.0, 4.0, -8.0, -8.0);
        o.circle(8.0, 8.0, 0.0);
        o.polygon(&[Vector2::new(1.0, 1.0)]);
        assert_eq!(o.pixels().len(), 16 * 16 * 4);
    }

    /// The upload band has to describe the difference between the buffer and
    /// the texture, which is not the same as "what this frame drew": erasing a
    /// panel changes rows without drawing on them.
    /// A long polyline drawn tile by tile is the picture every segment at
    /// every pixel gives.
    #[test]
    fn a_long_polyline_draws_as_the_slow_way_does() {
        let points: Vec<Vector2> = (0..=60)
            .map(|i| {
                let a = i as f32 / 60.0 * std::f32::consts::TAU;
                Vector2::new(
                    60.0 + 40.0 * a.cos() + (i % 3) as f32,
                    60.0 + 30.0 * a.sin(),
                )
            })
            .collect();
        let draw = |o: &mut Overlay| {
            o.no_fill();
            o.stroke(Color::WHITE);
            o.stroke_weight(3.0);
        };
        let mut fast = Overlay::new(128, 128);
        draw(&mut fast);
        fast.polyline(&points);
        let mut slow = Overlay::new(128, 128);
        draw(&mut slow);
        slow.stroke_centre(0.0, 0.0, 128.0, 128.0, 1.5, |px, py| {
            let p = Vector2::new(px, py);
            points
                .windows(2)
                .map(|w| d2::segment(p, w[0], w[1]))
                .fold(f32::MAX, f32::min)
        });
        let differ = fast
            .pixels()
            .iter()
            .zip(slow.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differ, 0);
        assert!(fast.pixels().iter().any(|&p| p > 0));
    }

    /// A rectangle put in (a repainted part of a UI) keeps the upload to its
    /// columns; drawing that does not say where widens it to the whole row.
    #[test]
    fn put_pixels_are_uploaded_only_where_they_went() {
        let mut o = Overlay::new(200, 100);
        o.put_image_data(30, 10, 40, 20, &vec![255; 40 * 20 * 4]);
        assert_eq!(o.dirty_columns(), (30, 70));
        o.put_image_data(120, 50, 10, 10, &vec![255; 10 * 10 * 4]);
        assert_eq!(o.dirty_columns(), (30, 130), "both, as one span");
        o.mark_uploaded();
        o.no_stroke();
        o.rect(5.0, 5.0, 5.0, 5.0);
        assert_eq!(o.dirty_columns(), (0, 200), "a shape: the whole width");
    }

    /// A panel at the top and one at the bottom are two bands, and clearing
    /// zeroes their rows and nothing else.
    #[test]
    fn far_apart_drawing_is_two_bands_and_clearing_is_only_theirs() {
        let mut o = Overlay::new(64, 400);
        o.no_stroke();
        o.rect(0.0, 10.0, 20.0, 20.0);
        o.rect(0.0, 350.0, 20.0, 20.0);
        let bands = o.dirty_bands();
        assert_eq!(bands.len(), 2, "{bands:?}");
        let upload: u32 = bands.iter().map(|(a, b)| b - a).sum();
        assert!(upload < 60, "{bands:?}");
        assert_eq!(
            o.dirty_rows().map(|(a, b)| (a <= 10, b >= 370)),
            Some((true, true))
        );
        o.mark_uploaded();
        o.clear();
        assert!(o.pixels().iter().all(|&p| p == 0));
        assert_eq!(
            o.dirty_bands(),
            bands,
            "the cleared rows still have to reach the texture"
        );
        // Rows near each other join, and a scatter of many stays a few.
        let mut o = Overlay::new(64, 4000);
        for i in 0..40 {
            o.rect(0.0, i as f32 * 90.0, 5.0, 5.0);
        }
        assert!(o.dirty_bands().len() <= 8);
        o.rect(0.0, 3990.0, 5.0, 5.0);
        let rows: u32 = o.dirty_bands().iter().map(|(a, b)| b - a).sum();
        assert!(rows < 4000);
    }

    #[test]
    fn the_dirty_band_tracks_what_the_texture_is_missing() {
        let mut o = Overlay::new(64, 200);
        assert_eq!(o.dirty_rows(), None, "nothing has happened yet");

        o.no_stroke();
        o.fill(Color::WHITE);
        o.rect(0.0, 20.0, 64.0, 20.0);
        let (a, b) = o.dirty_rows().expect("the rect is outstanding");
        assert!(a <= 20 && b >= 40, "rows {a}..{b} should cover 20..40");
        assert!(b - a < 30, "rows {a}..{b} is far more than the rect");

        o.mark_uploaded();
        assert_eq!(o.dirty_rows(), None, "acknowledged");

        // Erasing is a change. Without this the panel would stay on screen: the
        // buffer goes to zero and nothing would tell the texture.
        o.clear();
        let (a, b) = o.dirty_rows().expect("the cleared rows are outstanding");
        assert!(
            a <= 20 && b >= 40,
            "rows {a}..{b} should still cover 20..40"
        );

        // Drawing somewhere else unions with it, because both bands differ from
        // the texture.
        o.rect(0.0, 150.0, 64.0, 20.0);
        let (a, b) = o.dirty_rows().expect("both");
        assert!(a <= 20 && b >= 170, "rows {a}..{b} should span 20..170");

        o.mark_uploaded();
        o.clear();
        let (a, b) = o.dirty_rows().expect("the second rect's rows");
        assert!(
            a >= 140 && b >= 170,
            "rows {a}..{b} should be the second rect only — the first was \
             already erased and acknowledged"
        );

        // A frame that draws nothing leaves the erase outstanding rather than
        // dropping it, so skipping a composite cannot lose it.
        o.clear();
        assert!(o.dirty_rows().is_some(), "still outstanding");
    }

    /// A stroke outlines text, as `text` says it does. The positioned-line
    /// path used to zero the outline, so a stroked label came out bare.
    #[cfg(feature = "captions")]
    #[test]
    fn a_stroke_outlines_text() {
        let red = |stroke: bool| {
            let mut o = Overlay::new(240, 48);
            o.set_font(crate::captions::CaptionFont::builtin());
            o.text_size(20.0);
            o.fill(Color::WHITE);
            if stroke {
                o.stroke(Color::new(1.0, 0.0, 0.0));
                o.stroke_weight(3.0);
            }
            assert!(o.text(8.0, 8.0, "Outlined"));
            o.pixels()
                .chunks(4)
                .filter(|p| p[3] > 128 && p[0] > 200 && p[1] < 60)
                .count()
        };
        assert_eq!(red(false), 0);
        assert!(red(true) > 100, "only {} outline pixels", red(true));
    }

    /// A variable face draws bold as its bold instance: heavier than the
    /// regular, and no wider than the font's own bold advances make it —
    /// not the regular struck twice. Skipped without SF Compact.
    #[cfg(all(feature = "captions", target_os = "macos"))]
    #[test]
    fn bold_is_the_fonts_bold() {
        let Some(font) = crate::captions::CaptionFont::try_sf_compact() else {
            return;
        };
        let ink = |weight: u16| {
            let mut o = Overlay::new(400, 48);
            o.set_font(
                font.with_weight(400)
                    .unwrap_or_else(|| crate::captions::CaptionFont::try_sf_compact().unwrap()),
            );
            o.text_size(18.0);
            o.fill(Color::WHITE);
            assert!(o.text_weight(weight), "the face has weight {weight}");
            assert!(o.text(4.0, 8.0, "Hamburgefonstiv"));
            let alpha: f32 = o.pixels().chunks(4).map(|p| p[3] as f32 / 255.0).sum();
            (alpha, o.measure_text("Hamburgefonstiv").0)
        };
        let (regular, regular_width) = ink(400);
        let (bold, bold_width) = ink(700);
        assert!(
            bold > regular * 1.3,
            "bold ink {bold} against regular {regular}"
        );
        assert!(
            bold_width > regular_width,
            "bold is set wider by its own advances"
        );
        // And back: the regular face again, from the overlay's cache.
        assert_eq!(ink(400).0, regular);
    }

    /// Italic is a style of its own, and leaning: the ink's top rows sit
    /// right of where the upright's do, its bottom rows about where they
    /// did. The bitmap face has none to give.
    #[cfg(feature = "captions")]
    #[test]
    fn italic_text_leans() {
        let centre = |italic: bool, rows: std::ops::Range<u32>| -> f32 {
            let mut o = Overlay::new(240, 48);
            o.set_font(
                crate::captions::CaptionFont::from_ttf_bytes(include_bytes!(
                    "openscad/DejaVuSans.ttf"
                ))
                .unwrap(),
            );
            o.text_size(24.0);
            o.fill(Color::WHITE);
            assert!(o.text_italic(italic));
            assert!(o.text(8.0, 8.0, "llll"));
            let (mut sum, mut w) = (0.0f32, 0.0f32);
            for (i, p) in o.pixels().chunks(4).enumerate() {
                let (x, y) = ((i % 240) as u32, (i / 240) as u32);
                if rows.contains(&y) {
                    sum += x as f32 * p[3] as f32;
                    w += p[3] as f32;
                }
            }
            sum / w
        };
        let (top, foot) = (10..16, 26..30);
        let lean = centre(true, top.clone()) - centre(false, top);
        assert!(lean > 2.0, "top rows moved {lean}");
        assert!((centre(true, foot.clone()) - centre(false, foot)).abs() < 1.5);
        let mut bitmap = Overlay::new(40, 20);
        bitmap.set_font(crate::captions::CaptionFont::builtin());
        assert!(!bitmap.text_italic(true));
    }

    /// Text is drawn by the caption painter straight into the buffer, so the
    /// overlay has to ask it which rows it used rather than guess.
    #[cfg(feature = "captions")]
    #[test]
    fn text_marks_the_rows_it_actually_landed_on() {
        let mut o = Overlay::new(300, 200);
        o.text_size(20.0);
        o.fill(Color::WHITE);
        assert!(o.text(10.0, 80.0, "a label"));
        let (a, b) = o.dirty_rows().expect("the text is outstanding");
        // Found by scanning the buffer, which is the ground truth.
        let (mut first, mut last) = (u32::MAX, 0u32);
        for (i, px) in o.pixels().chunks(4).enumerate() {
            if px[3] > 0 {
                let row = i as u32 / 300;
                first = first.min(row);
                last = last.max(row);
            }
        }
        assert!(first != u32::MAX, "no ink");
        assert!(
            a <= first && b > last,
            "band {a}..{b} should contain the ink, which is in {first}..={last}"
        );
        assert!(b - a < 60, "band {a}..{b} is much wider than the line");
    }

    #[test]
    fn clear_and_resize_reset_the_canvas() {
        let mut o = Overlay::new(16, 16);
        o.fill(Color::WHITE);
        o.rect(0.0, 0.0, 16.0, 16.0);
        assert!(o.touched());
        o.clear();
        assert!(!o.touched());
        assert!(o.pixels().iter().all(|&b| b == 0));

        o.rect(0.0, 0.0, 16.0, 16.0);
        o.resize(8, 32);
        assert_eq!(o.size(), (8, 32));
        assert_eq!(o.pixels().len(), 8 * 32 * 4);
        assert!(o.pixels().iter().all(|&b| b == 0));
        assert!(!o.touched());

        // Same size is a no-op and keeps the contents.
        o.fill(Color::WHITE);
        o.rect(0.0, 0.0, 8.0, 32.0);
        o.resize(8, 32);
        assert!(o.touched(), "resizing to the same size should not clear");
    }

    /// Each alignment has to put the ink somewhere different, and in the right
    /// direction. Measured as the horizontal centre of mass of the ink, which
    /// needs no assumption about the font.
    #[cfg(feature = "captions")]
    #[test]
    fn text_alignment_moves_the_ink_the_right_way() {
        let centre_of_ink = |o: &Overlay| {
            let (w, _) = o.size();
            let (mut sum, mut weight) = (0.0f64, 0.0f64);
            for (i, px) in o.pixels().chunks(4).enumerate() {
                let a = px[3] as f64;
                if a > 0.0 {
                    sum += (i % w as usize) as f64 * a;
                    weight += a;
                }
            }
            assert!(weight > 0.0, "no ink");
            sum / weight
        };
        let draw = |f: &dyn Fn(&mut Overlay) -> bool| {
            let mut o = Overlay::new(400, 48);
            o.text_size(20.0);
            o.fill(Color::WHITE);
            assert!(f(&mut o));
            centre_of_ink(&o)
        };
        let anchor = 200.0f32;
        let left = draw(&|o| o.text(anchor, 8.0, "measure me"));
        let centre = draw(&|o| o.text_centered(anchor, 8.0, "measure me"));
        let right = draw(&|o| o.text_right(anchor, 8.0, "measure me"));

        assert!(
            right < centre && centre < left,
            "right {right:.1} should sit left of centred {centre:.1}, which sits \
             left of left-aligned {left:.1}"
        );
        // Left-aligned starts at the anchor, right-aligned ends at it, and
        // centred straddles it — so the centred one is about the midpoint of
        // the other two.
        assert!(
            ((left + right) * 0.5 - centre).abs() < 6.0,
            "centred {centre:.1} should be near the midpoint of {left:.1} and {right:.1}"
        );
        let anchor = anchor as f64;
        assert!(
            centre > anchor - 60.0 && centre < anchor + 60.0,
            "centred {centre:.1}"
        );
    }

    #[cfg(feature = "captions")]
    #[test]
    fn text_marks_ink_and_measures_without_drawing() {
        let mut o = Overlay::new(256, 64);
        o.text_size(24.0);
        o.fill(Color::WHITE);
        let (w, h) = o.measure_text("Frame 120");
        assert!(w > 0.0 && h > 0.0, "measured {w}x{h}");
        assert!(!o.touched(), "measuring must not draw");

        assert!(o.text(8.0, 8.0, "Frame 120"));
        assert!(o.touched());
        let ink: usize = o.pixels().chunks(4).filter(|p| p[3] > 0).count();
        assert!(ink > 20, "only {ink} pixels of ink");

        // An empty string is not an error and leaves no ink.
        let mut blank = Overlay::new(64, 32);
        assert!(!blank.text(0.0, 0.0, "   "));
        assert!(!blank.touched());
    }

    /// Painted over the cores, a large shape is the picture one core paints,
    /// over what was there and inside a window too.
    #[test]
    fn a_wide_shape_is_as_painted_by_one_core() {
        let mut points: Vec<Vector2> = (0..200)
            .map(|i| {
                Vector2::new(
                    10.0 + i as f32 * 3.0,
                    150.0 + 90.0 * (i as f32 * 0.21).sin(),
                )
            })
            .collect();
        points.push(Vector2::new(607.0, 390.0));
        points.push(Vector2::new(10.0, 390.0));
        for window in [None, Some((33, 41, 590, 377))] {
            let draw = |wide: bool| {
                let mut o = Overlay::new(640, 400);
                o.fill(crate::math::Color::new(0.2, 0.4, 0.1));
                o.rect(0.0, 0.0, 300.0, 400.0);
                o.window = window;
                o.fill_alpha(crate::math::Color::WHITE, 0.5);
                o.stroke_alpha(crate::math::Color::WHITE, 0.7);
                o.stroke_weight(3.0);
                let field = |x: f32, y: f32| d2::polygon(Vector2::new(x, y), &points);
                if wide {
                    o.shape_wide(10.0, 60.0, 607.0, 390.0, field);
                } else {
                    o.shape(10.0, 60.0, 607.0, 390.0, field);
                }
                (o.pixels().to_vec(), o.touched())
            };
            assert!(draw(true) == draw(false), "{window:?}");
        }
    }

    /// What painting a chart's area takes, with and without `parallel`.
    #[test]
    #[ignore = "a timing"]
    fn time_of_a_chart_area() {
        let mut points: Vec<Vector2> = (0..240)
            .map(|i| Vector2::new(i as f32 * 8.0, 200.0 + 150.0 * (i as f32 * 0.4).sin()))
            .collect();
        points.push(Vector2::new(1912.0, 600.0));
        points.push(Vector2::new(0.0, 600.0));
        let mut o = Overlay::new(1920, 640);
        o.no_stroke();
        o.fill_alpha(crate::math::Color::WHITE, 0.3);
        let mut best = f64::MAX;
        for _ in 0..30 {
            let t = std::time::Instant::now();
            o.polygon(&points);
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("chart area: {best:.2} ms");
    }

    /// A polygon of many edges is the picture measuring every edge gives.
    #[test]
    fn a_polygon_of_many_edges_is_as_measured_whole() {
        let mut points: Vec<Vector2> = (0..120)
            .map(|i| {
                Vector2::new(
                    8.0 + i as f32 * 1.5,
                    40.0 + 25.0 * ((i * 37 % 19) as f32 / 9.5 - 1.0),
                )
            })
            .collect();
        points.push(Vector2::new(190.0, 90.0));
        points.push(Vector2::new(8.0, 90.0));
        for stroked in [false, true] {
            let draw = |many: bool| {
                let mut o = Overlay::new(200, 100);
                o.fill_alpha(crate::math::Color::WHITE, 0.5);
                if stroked {
                    o.stroke_alpha(crate::math::Color::WHITE, 1.0);
                    o.stroke_weight(3.0);
                } else {
                    o.no_stroke();
                }
                if many {
                    o.polygon(&points);
                } else {
                    o.distance_field(8.0, 10.0, 190.0, 90.0, |p| d2::polygon(p, &points));
                }
                o.pixels().to_vec()
            };
            let far = draw(true)
                .iter()
                .zip(draw(false))
                .map(|(a, b)| a.abs_diff(b))
                .max();
            assert!(far <= Some(1), "{stroked}: {far:?}");
        }
    }
}

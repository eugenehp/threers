//! Layered images: Photoshop's `.psd` and its large form, `.psb`.
//!
//! [`parse_psd`] reads the layers of a file — each with its name, place,
//! opacity, visibility, blend mode, pixels and mask — and the one flat
//! picture that image editors keep beside them.
//! [`write_psd`](crate::exporters::write_psd) writes the same, and
//! [`write_psb`](crate::exporters::write_psb) the large form. RGB, CMYK and
//! greyscale files of 8 or 16 bits a channel are read, raw, run-length or
//! zip compressed; 16 bits become 8, and CMYK becomes RGB by its inks alone,
//! with no colour profile. Lab, indexed and bitmap files are read too, and
//! files of 32 bits, whose light becomes colours as a screen shows them.
//!
//! A mask may be painted or drawn as an outline; either way it is given as
//! a painted one, and both together as one. An adjustment layer — levels,
//! curves, invert and the rest — is a layer with no pixels and a
//! [`PsdAdjustment`], which works out five kinds and keeps the others as
//! the file has them. A layer filled with one colour, which is what a drawn
//! shape is, holds no pixels either: it is given them. Layer effects, smart
//! objects, text, gradient and pattern fills are not worked out: such a
//! layer is the pixels the file holds for it, and a layer with neither
//! pixels nor an adjustment (an empty group) is left out. Blurred mask
//! edges are read sharp, and layers clipped to the one below are not
//! clipped.

use super::deflate::{inflate_zlib, inflate_zlib_stream};

mod extra;
use crate::brush::LayerBlend;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdError(pub String);

impl std::fmt::Display for PsdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "psd: {}", self.0)
    }
}
impl std::error::Error for PsdError {}

/// One layer of a [`Psd`].
#[derive(Debug, Clone, PartialEq)]
pub struct PsdLayer {
    pub name: String,
    /// The groups it is in, the outermost first.
    pub group: Vec<String>,
    /// Where its pixels start in the image; they may reach outside it.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// 0 to 1, with that of the groups it is in.
    pub opacity: f32,
    /// Shown, and every group it is in too.
    pub visible: bool,
    /// A mode there is no [`LayerBlend`] for is read as normal.
    pub blend: LayerBlend,
    /// RGBA, rows from the top, not premultiplied: `width × height` pixels.
    pub rgba: Vec<u8>,
    /// What hides parts of it, if anything does: a mask that was painted,
    /// one that was drawn as an outline, or the two together.
    pub mask: Option<PsdMask>,
    /// For a layer that changes what is under it and has no picture of its
    /// own: what it does. A layer that is one colour all over has this too
    /// (`SoCo`), with the pixels that makes.
    pub adjustment: Option<PsdAdjustment>,
}

/// What an adjustment or fill layer does, as the file says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsdAdjustment {
    /// The four letters of its kind in the file: `levl`, `curv`, `nvrt`.
    pub key: [u8; 4],
    /// What the file says of it, as it is there.
    pub data: Vec<u8>,
}

impl PsdAdjustment {
    /// Its kind in words.
    pub fn name(&self) -> &'static str {
        let known = extra::ADJUSTMENTS.iter().find(|a| *a.0 == self.key);
        known.map_or("adjustment", |a| a.1)
    }

    /// Makes the change to RGBA pixels, so much of it (0 to 1) and only
    /// where `shows` says, a number a pixel from 0 to 255, if that is
    /// given. Invert, threshold, posterize, levels and curves are worked
    /// out; for any other kind nothing is changed and this says `false`.
    pub fn apply(&self, rgba: &mut [u8], amount: f32, shows: Option<&[u8]>) -> bool {
        let Some(change) = extra::change(&self.key, &self.data) else {
            return false;
        };
        let amount = (amount.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        for (i, p) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let share = amount * u32::from(shows.map_or(255, |m| m[i]));
            if share == 0 {
                continue;
            }
            let to = change.of([p[0], p[1], p[2]]);
            for (c, to) in p[..3].iter_mut().zip(to) {
                let mixed = u32::from(*c) * (65_025 - share) + u32::from(to) * share;
                *c = ((mixed + 32_512) / 65_025) as u8;
            }
        }
        true
    }
}

/// A layer's mask: how much of the layer shows at each place, which the
/// layer's own pixels do not say.
#[derive(Debug, Clone, PartialEq)]
pub struct PsdMask {
    /// Where its pixels start in the image, whatever the layer's own place.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// How much shows where the mask has no pixels: 0 none, 255 all.
    pub outside: u8,
    /// Kept but not used: the layer shows as if it had none.
    pub disabled: bool,
    /// One number a pixel, rows from the top: 0 hides, 255 shows.
    pub pixels: Vec<u8>,
}

impl PsdMask {
    /// How much shows at a place of the image, 0 to 255.
    pub fn at(&self, x: i32, y: i32) -> u8 {
        let (mx, my) = (
            i64::from(x) - i64::from(self.left),
            i64::from(y) - i64::from(self.top),
        );
        let inside =
            mx >= 0 && my >= 0 && mx < i64::from(self.width) && my < i64::from(self.height);
        if inside {
            let i = (my * i64::from(self.width) + mx) as usize;
            self.pixels.get(i).copied().unwrap_or(self.outside)
        } else {
            self.outside
        }
    }

    /// This mask and another as one: each place shows as much of what this
    /// shows as the other does.
    pub fn with(&self, other: &PsdMask) -> PsdMask {
        let of = |a: u8, b: u8| ((u32::from(a) * u32::from(b) + 127) / 255) as u8;
        // Over the box that holds both.
        let (l, t) = (self.left.min(other.left), self.top.min(other.top));
        let right = |m: &PsdMask| i64::from(m.left) + i64::from(m.width);
        let bottom = |m: &PsdMask| i64::from(m.top) + i64::from(m.height);
        let w = (right(self).max(right(other)) - i64::from(l)) as u32;
        let h = (bottom(self).max(bottom(other)) - i64::from(t)) as u32;
        let mut pixels = Vec::with_capacity(w as usize * h as usize);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                pixels.push(of(self.at(l + x, t + y), other.at(l + x, t + y)));
            }
        }
        PsdMask {
            left: l,
            top: t,
            width: w,
            height: h,
            outside: of(self.outside, other.outside),
            disabled: self.disabled && other.disabled,
            pixels,
        }
    }

    /// The mask on an image `width` by `height`, one number a pixel.
    pub fn spread(&self, width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height as i32 {
            out.extend((0..width as i32).map(|x| self.at(x, y)));
        }
        out
    }
}

impl PsdLayer {
    /// Its pixels with what its mask hides made clear; as they are if it
    /// has no mask or the mask is disabled.
    pub fn masked(&self) -> std::borrow::Cow<'_, [u8]> {
        let Some(mask) = self.mask.as_ref().filter(|m| !m.disabled) else {
            return std::borrow::Cow::Borrowed(&self.rgba);
        };
        let mut out = self.rgba.clone();
        let w = self.width.max(1) as usize;
        for (i, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((i % w) as i32 + self.left, (i / w) as i32 + self.top);
            let shows = u32::from(mask.at(x, y));
            p[3] = ((u32::from(p[3]) * shows + 127) / 255) as u8;
        }
        std::borrow::Cow::Owned(out)
    }

    /// Its pixels on an image `width` by `height`: clear where it has none,
    /// and without what lies outside. Not masked: see
    /// [`masked_spread`](Self::masked_spread).
    pub fn spread(&self, width: u32, height: u32) -> Vec<u8> {
        self.spread_of(&self.rgba, width, height)
    }

    /// [`spread`](Self::spread), with what the mask hides made clear.
    pub fn masked_spread(&self, width: u32, height: u32) -> Vec<u8> {
        self.spread_of(&self.masked(), width, height)
    }

    fn spread_of(&self, rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
        let (w, h) = (width as i64, height as i64);
        let mut out = vec![0u8; (w * h * 4) as usize];
        for y in 0..i64::from(self.height) {
            let to_y = y + i64::from(self.top);
            if to_y < 0 || to_y >= h {
                continue;
            }
            let x0 = (-i64::from(self.left)).max(0);
            let x1 = (w - i64::from(self.left)).min(i64::from(self.width));
            if x1 <= x0 {
                continue;
            }
            let from = ((y * i64::from(self.width) + x0) * 4) as usize;
            let to = ((to_y * w + x0 + i64::from(self.left)) * 4) as usize;
            let n = ((x1 - x0) * 4) as usize;
            out[to..to + n].copy_from_slice(&rgba[from..from + n]);
        }
        out
    }
}

/// A layered image.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Psd {
    pub width: u32,
    pub height: u32,
    /// The bottom one first.
    pub layers: Vec<PsdLayer>,
    /// The one picture the file keeps of all its layers, RGBA from the top,
    /// if it has one.
    pub composite: Option<Vec<u8>>,
}

/// A blend mode's four letters in a file.
pub(crate) const BLEND_KEYS: [(LayerBlend, &[u8; 4]); 16] = [
    (LayerBlend::Normal, b"norm"),
    (LayerBlend::Multiply, b"mul "),
    (LayerBlend::Screen, b"scrn"),
    (LayerBlend::Overlay, b"over"),
    (LayerBlend::Darken, b"dark"),
    (LayerBlend::Lighten, b"lite"),
    (LayerBlend::ColorDodge, b"div "),
    (LayerBlend::ColorBurn, b"idiv"),
    (LayerBlend::HardLight, b"hLit"),
    (LayerBlend::SoftLight, b"sLit"),
    (LayerBlend::Difference, b"diff"),
    (LayerBlend::Exclusion, b"smud"),
    (LayerBlend::Add, b"lddg"),
    (LayerBlend::Subtract, b"fsub"),
    (LayerBlend::LinearBurn, b"lbrn"),
    (LayerBlend::Divide, b"fdiv"),
];

/// The most pixels an image or a layer may have: a file that says more is
/// refused before anything is set aside for it.
const MOST_PIXELS: u64 = 1 << 28;

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], PsdError> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.data.len());
        let end = end.ok_or_else(|| PsdError("the file ends early".into()))?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8, PsdError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PsdError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Result<i16, PsdError> {
        Ok(self.u16()? as i16)
    }

    fn u32(&mut self) -> Result<u32, PsdError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i32(&mut self) -> Result<i32, PsdError> {
        Ok(self.u32()? as i32)
    }

    /// A length: four bytes, or eight in a large document.
    fn len(&mut self, large: bool) -> Result<usize, PsdError> {
        if !large {
            return Ok(self.u32()? as usize);
        }
        let b = self.take(8)?;
        let n = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        usize::try_from(n).map_err(|_| PsdError("a part is larger than can be read".into()))
    }

    /// A row's packed length: two bytes, or four in a large document.
    fn row(&mut self, large: bool) -> Result<usize, PsdError> {
        if large {
            Ok(self.u32()? as usize)
        } else {
            Ok(usize::from(self.u16()?))
        }
    }

    /// A part of so many bytes, as its own reader.
    fn part(&mut self, n: usize) -> Result<Reader<'a>, PsdError> {
        Ok(Reader {
            data: self.take(n)?,
            at: 0,
        })
    }

    fn left(&self) -> usize {
        self.data.len() - self.at
    }
}

/// PackBits: a count and then that many bytes, or one byte so many times.
fn unpack_bits(from: &[u8], out: &mut Vec<u8>, want: usize) -> Result<(), PsdError> {
    let end = out.len() + want;
    let mut i = 0;
    while out.len() < end && i < from.len() {
        let n = from[i] as i8;
        i += 1;
        if n >= 0 {
            let n = (n as usize + 1).min(end - out.len());
            let run = from.get(i..i + n);
            out.extend_from_slice(run.ok_or_else(|| PsdError("a run ends early".into()))?);
            i += n;
        } else if n != -128 {
            let n = (1 - n as isize) as usize;
            let b = *from
                .get(i)
                .ok_or_else(|| PsdError("a run ends early".into()))?;
            i += 1;
            out.resize(out.len() + n.min(end - out.len()), b);
        }
    }
    // A row that is short is clear to its end.
    out.resize(end, 0);
    Ok(())
}

/// One channel's values as bytes, `w × h` of them.
fn channel(
    r: &mut Reader,
    w: usize,
    h: usize,
    depth: u16,
    compression: u16,
    // For run lengths that were all read ahead of the data.
    counts: Option<&[usize]>,
    large: bool,
    // Whether its numbers are light as it is, to be made as it looks: the
    // colours of a file of 32 bits.
    light: bool,
) -> Result<Vec<u8>, PsdError> {
    // A row of one bit a pixel is whole bytes.
    let wide = match depth {
        1 => w.div_ceil(8),
        _ => w * usize::from(depth / 8),
    };
    // No packing makes more of its bytes than this: a size the data cannot
    // fill is a broken file, and is refused before anything is set aside.
    let most = match compression {
        0 => 1,
        1 => 128,
        _ => 1100,
    };
    if (wide as u64 * h as u64) > (r.left() as u64 + 16) * most {
        return Err(PsdError("a channel is larger than its data".into()));
    }
    let raw = match compression {
        0 => r.take(wide * h)?.to_vec(),
        1 => {
            let own: Vec<usize>;
            let counts = match counts {
                Some(c) => c,
                None => {
                    own = (0..h).map(|_| r.row(large)).collect::<Result<_, _>>()?;
                    &own
                }
            };
            let mut out = Vec::with_capacity(wide * h);
            for &n in counts {
                unpack_bits(r.take(n)?, &mut out, wide)?;
            }
            out
        }
        2 | 3 => {
            let rest = r.take(r.left())?;
            let mut out = inflate_zlib(rest)
                .map_err(|e| PsdError(format!("a zipped channel is broken: {e:?}")))?;
            out.resize(wide * h, 0);
            if compression == 3 {
                // Each value is what it differs by from the one before it in
                // its row.
                for row in out.chunks_exact_mut(wide.max(1)) {
                    if depth == 32 {
                        // Byte by byte, and the bytes of a row sorted by
                        // their place in the number: all the first, then
                        // all the second.
                        for i in 1..row.len() {
                            row[i] = row[i].wrapping_add(row[i - 1]);
                        }
                        let sorted = row.to_vec();
                        for (i, four) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                            for (k, b) in four.iter_mut().enumerate() {
                                *b = sorted[k * w + i];
                            }
                        }
                    } else if depth == 16 {
                        for i in (2..row.len().saturating_sub(1)).step_by(2) {
                            let was = u16::from_be_bytes([row[i - 2], row[i - 1]]);
                            let d = u16::from_be_bytes([row[i], row[i + 1]]);
                            row[i..i + 2].copy_from_slice(&was.wrapping_add(d).to_be_bytes());
                        }
                    } else {
                        for i in 1..row.len() {
                            row[i] = row[i].wrapping_add(row[i - 1]);
                        }
                    }
                }
            }
            out
        }
        other => return Err(PsdError(format!("compression {other} is not known"))),
    };
    Ok(match depth {
        // A bit that is set is black.
        1 => (0..w * h)
            .map(|i| {
                let byte = raw[(i / w) * wide + (i % w) / 8];
                if byte & (0x80 >> ((i % w) % 8)) != 0 {
                    0
                } else {
                    255
                }
            })
            .collect(),
        16 => raw.as_chunks::<2>().0.iter().map(|b| b[0]).collect(),
        32 => raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| {
                let v = f32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                let v = if light { as_seen(v) } else { v };
                // No number at all is nothing.
                (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            })
            .collect(),
        _ => raw,
    })
}

/// How bright light of so much looks, 0 to 1: sRGB's curve.
fn as_seen(light: f32) -> f32 {
    if light.is_nan() || light <= 0.0 {
        0.0
    } else if light <= 0.003_130_8 {
        12.92 * light
    } else {
        1.055 * light.min(1.0).powf(1.0 / 2.4) - 0.055
    }
}

/// How a file's channels make a colour.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Gray,
    Rgb,
    Cmyk,
    Lab,
    /// One number a pixel, which of a list of colours it is.
    Indexed,
    /// Up to three inks and no black.
    Inks,
}

impl Mode {
    /// How many channels are colour.
    fn colours(self) -> usize {
        match self {
            Mode::Gray | Mode::Indexed => 1,
            Mode::Rgb | Mode::Lab | Mode::Inks => 3,
            Mode::Cmyk => 4,
        }
    }
}

/// A file's way with colour.
struct Look {
    mode: Mode,
    depth: u16,
    /// The image's width and height.
    size: [u32; 2],
    /// For [`Mode::Indexed`]: all the reds, then the greens, then the blues.
    palette: Vec<u8>,
}

impl Look {
    /// Pixel `i` as RGBA, from the colour planes and how clear it is.
    fn rgba(&self, colour: &[&[u8]], alpha: Option<&[u8]>, i: usize) -> [u8; 4] {
        let c = |k: usize| colour.get(k).map_or(0, |p| p[i]);
        let a = alpha.map_or(255, |p| p[i]);
        match self.mode {
            Mode::Gray => [c(0), c(0), c(0), a],
            Mode::Rgb => [c(0), c(1), c(2), a],
            // What is left unprinted of each; an ink that is not there
            // prints nothing.
            Mode::Inks => {
                let left = |k: usize| colour.get(k).map_or(255, |p| p[i]);
                [left(0), left(1), left(2), a]
            }
            // Kept as what is left unprinted: 255 is no ink. Black takes
            // its share of each of the others.
            Mode::Cmyk => {
                let k = u32::from(colour.get(3).map_or(255, |p| p[i]));
                let ink = |k2: usize| ((u32::from(c(k2)) * k + 127) / 255) as u8;
                [ink(0), ink(1), ink(2), a]
            }
            Mode::Lab => {
                let [r, g, b] = lab_to_rgb(c(0), c(1), c(2));
                [r, g, b, a]
            }
            Mode::Indexed => {
                let n = self.palette.len() / 3;
                let k = usize::from(c(0));
                let of = |part: usize| self.palette.get(part * n + k).copied().unwrap_or(0);
                [of(0), of(1), of(2), a]
            }
        }
    }
}

/// A Lab colour as a file keeps it — lightness over 0 to 255, and the two
/// colour axes about 128 — as sRGB.
fn lab_to_rgb(l: u8, a: u8, b: u8) -> [u8; 3] {
    let fy = (f32::from(l) * (100.0 / 255.0) + 16.0) / 116.0;
    let fx = fy + (f32::from(a) - 128.0) / 500.0;
    let fz = fy - (f32::from(b) - 128.0) / 200.0;
    let back = |t: f32| {
        if t > 6.0 / 29.0 {
            t * t * t
        } else {
            3.0 * (6.0f32 / 29.0).powi(2) * (t - 4.0 / 29.0)
        }
    };
    // Under the light Lab is told by (D50), and from there to sRGB's.
    let (x, y, z) = (0.964_22 * back(fx), back(fy), 0.825_21 * back(fz));
    let light = [
        3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z,
        -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z,
        0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
    ];
    light.map(|v| (as_seen(v).clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// A layer as the file lists it, before its pixels.
struct Record {
    rect: [i32; 4],
    /// Each channel's id and how many bytes it has.
    channels: Vec<(i16, usize)>,
    blend: LayerBlend,
    opacity: u8,
    hidden: bool,
    name: String,
    /// 1 or 2 for a group's top, 3 for its bottom.
    section: u32,
    /// The mask's place, what is outside it, and whether it is disabled.
    mask: Option<([i32; 4], u8, bool)>,
    /// The place of the mask as it was painted, what is outside it and
    /// whether it is disabled: kept apart by files whose mask is their
    /// working of that and an outline into one.
    both: Option<([i32; 4], u8, bool)>,
    /// Whether the mask is the file's working of what it has, an outline
    /// or that and a painted mask, and not one as it was painted.
    mask_drawn: bool,
    /// How much the painted mask and the outline hide at most, 255 all.
    density: [u8; 2],
    outline: Option<extra::Outline>,
    adjustment: Option<PsdAdjustment>,
}

/// The blocks whose length is eight bytes in a large document.
const LONG_BLOCKS: [&[u8; 4]; 13] = [
    b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2",
    b"FEid", b"FXid", b"PxSD",
];

fn record(r: &mut Reader, large: bool) -> Result<Record, PsdError> {
    let rect = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
    let count = r.u16()?;
    let mut channels = Vec::new();
    for _ in 0..count {
        channels.push((r.i16()?, r.len(large)?));
    }
    if r.take(4)? != b"8BIM" {
        return Err(PsdError("a layer has no blend mode".into()));
    }
    let key = r.take(4)?;
    let blend = BLEND_KEYS
        .iter()
        .find(|k| k.1 == key)
        .map_or(LayerBlend::Normal, |k| k.0);
    let opacity = r.u8()?;
    let _clipping = r.u8()?;
    let flags = r.u8()?;
    r.u8()?;
    let extra = r.u32()? as usize;
    let mut e = r.part(extra)?;
    let mask_len = e.u32()? as usize;
    let mut m = e.part(mask_len)?;
    let mut mask = None;
    let mut both = None;
    let mut mask_drawn = false;
    let mut density = [255u8; 2];
    if mask_len >= 18 {
        let mut at = [m.i32()?, m.i32()?, m.i32()?, m.i32()?];
        let outside = m.u8()?;
        let mask_flags = m.u8()?;
        // Given from the layer's corner and not the image's.
        if mask_flags & 1 != 0 {
            at = [
                at[0] + rect[0],
                at[1] + rect[1],
                at[2] + rect[0],
                at[3] + rect[1],
            ];
        }
        mask = Some((at, outside, mask_flags & 2 != 0));
        mask_drawn = mask_flags & 8 != 0;
        // The mask as it was painted is told of only where the layer has a
        // channel of it; the length does not say, for what softens the
        // masks can make a short record long.
        if mask_len >= 36 && channels.iter().any(|c| c.0 == -3) {
            let off = m.u8()? & 2 != 0;
            let outside = m.u8()?;
            both = Some(([m.i32()?, m.i32()?, m.i32()?, m.i32()?], outside, off));
        }
        // What softens the masks: which numbers follow, then those.
        if mask_flags & 16 != 0 && m.left() >= 1 {
            let which = m.u8()?;
            for bit in 0..4 {
                if which & (1 << bit) == 0 {
                    continue;
                }
                if bit % 2 == 0 {
                    density[bit / 2] = m.u8()?;
                } else {
                    // How far an edge is blurred, which is not done.
                    m.take(8)?;
                }
            }
        }
    }
    let ranges = e.u32()? as usize;
    e.take(ranges)?;
    // The name with its length before it, to a multiple of four.
    let n = usize::from(e.u8()?);
    // One byte a letter; some writers put UTF-8 there instead.
    let short = e.take(n)?;
    let mut name = match std::str::from_utf8(short) {
        Ok(s) => s.to_string(),
        Err(_) => short.iter().map(|&b| char::from(b)).collect(),
    };
    e.take((4 - (n + 1) % 4) % 4)?;
    let mut section = 0;
    let mut outline = None;
    let mut adjustment = None;
    while e.left() >= 12 {
        let sign = e.take(4)?;
        if sign != b"8BIM" && sign != b"8B64" {
            break;
        }
        let key = e.take(4)?;
        let long = large && LONG_BLOCKS.iter().any(|k| *k == key);
        let len = e.len(long)?;
        let mut block = e.part(len.min(e.left()))?;
        match key {
            b"luni" => {
                let chars = block.u32()? as usize;
                let units: Vec<u16> = (0..chars).map_while(|_| block.u16().ok()).collect();
                let text = String::from_utf16_lossy(&units);
                name = text.trim_end_matches('\0').to_string();
            }
            b"lsct" | b"lsdk" => section = block.u32()?,
            b"vmsk" | b"vsms" => outline = extra::outline(&mut block).ok(),
            k if extra::ADJUSTMENTS.iter().any(|a| a.0 == k) => {
                adjustment = Some(PsdAdjustment {
                    key: [k[0], k[1], k[2], k[3]],
                    data: block.data.to_vec(),
                });
            }
            _ => {}
        }
        // Blocks are of even length, though some writers count the odd one.
        if len % 2 == 1 && e.left() > 0 && e.data[e.at] == 0 {
            e.take(1)?;
        }
    }
    Ok(Record {
        rect,
        channels,
        blend,
        opacity,
        hidden: flags & 2 != 0,
        name,
        section,
        mask,
        both,
        mask_drawn,
        density,
        outline,
        adjustment,
    })
}

/// The layers of a layer-info part.
///
/// With them, whether the flat picture's first channel past its colours is
/// how clear it is (a count below zero says so), and whether there were
/// any layers listed at all.
fn layers(
    r: &mut Reader,
    look: &Look,
    large: bool,
) -> Result<(Vec<PsdLayer>, bool, bool), PsdError> {
    let (depth, mode) = (look.depth, look.mode);
    if r.left() < 2 {
        return Ok((Vec::new(), false, false));
    }
    let listed = r.i16()?;
    let count = listed.unsigned_abs() as usize;
    let records: Vec<Record> = (0..count)
        .map(|_| record(r, large))
        .collect::<Result<_, _>>()?;
    // Where each open group starts among the layers found: a group's bottom
    // comes first and its top, with its name, last.
    let mut open: Vec<usize> = Vec::new();
    let mut found: Vec<PsdLayer> = Vec::new();
    let size = |rect: [i32; 4]| {
        let [top, left, bottom, right] = rect;
        (
            (i64::from(right) - i64::from(left)).max(0) as usize,
            (i64::from(bottom) - i64::from(top)).max(0) as usize,
        )
    };
    for rec in &records {
        let [top, left, ..] = rec.rect;
        let (w, h) = size(rec.rect);
        let (mw, mh) = rec.mask.map_or((0, 0), |m| size(m.0));
        if w as u64 * h as u64 > MOST_PIXELS || mw as u64 * mh as u64 > MOST_PIXELS {
            return Err(PsdError(format!("layer {:?} is too large", rec.name)));
        }
        let (bw, bh) = rec.both.map_or((0, 0), |b| size(b.0));
        if bw as u64 * bh as u64 > MOST_PIXELS {
            return Err(PsdError(format!("layer {:?} is too large", rec.name)));
        }
        // The colours, then how clear it is, then its mask, then its mask
        // and its outline in one.
        let mut planes: [Option<Vec<u8>>; 7] = [None, None, None, None, None, None, None];
        for &(id, len) in &rec.channels {
            let mut c = r.part(len)?;
            let (slot, cw, ch) = match id {
                0..=3 if (id as usize) < mode.colours() => (id as usize, w, h),
                -1 => (4, w, h),
                -2 => (5, mw, mh),
                -3 => (6, bw, bh),
                // Channels that are no colour.
                _ => continue,
            };
            if cw * ch == 0 || len < 2 {
                continue;
            }
            let compression = c.u16()?;
            planes[slot] = Some(channel(
                &mut c,
                cw,
                ch,
                depth,
                compression,
                None,
                large,
                slot < 4,
            )?);
        }
        match rec.section {
            3 => {
                open.push(found.len());
                continue;
            }
            1 | 2 => {
                // Its layers are those since its bottom.
                let from = open.pop().unwrap_or(0);
                for l in &mut found[from..] {
                    l.group.insert(0, rec.name.clone());
                    l.opacity *= f32::from(rec.opacity) / 255.0;
                    l.visible &= !rec.hidden;
                }
                continue;
            }
            _ => {}
        }
        let pictured = w * h > 0 && planes[0].is_some();
        if !pictured && rec.adjustment.is_none() {
            continue;
        }
        // A layer that only changes what is under it has no pixels.
        let (w, h) = if pictured { (w, h) } else { (0, 0) };
        let colour: Vec<&[u8]> = planes[..mode.colours()]
            .iter()
            .map_while(|p| p.as_deref())
            .collect();
        let mut rgba = Vec::with_capacity(w * h * 4);
        for i in 0..w * h {
            rgba.extend(look.rgba(&colour, planes[4].as_deref(), i));
        }
        let outline = rec.outline.as_ref().filter(|o| !o.shapes.is_empty());
        let stored = match (rec.mask, planes[5].take()) {
            (Some((at, outside, disabled)), Some(pixels)) => Some(PsdMask {
                left: at[1],
                top: at[0],
                width: mw as u32,
                height: mh as u32,
                outside,
                disabled,
                pixels,
            }),
            _ => None,
        };
        let real = match (rec.both, planes[6].take()) {
            (Some((at, outside, disabled)), Some(pixels)) => Some(PsdMask {
                left: at[1],
                top: at[0],
                width: bw as u32,
                height: bh as u32,
                outside,
                disabled,
                pixels,
            }),
            _ => None,
        };
        // The outline, drawn here: over the layer's own pixels, or for a
        // layer with none over the whole image.
        let draw = |o: &extra::Outline| {
            let (ol, ot, ow, oh) = if pictured {
                (left, top, w, h)
            } else {
                o.reach(look.size)
            };
            PsdMask {
                left: ol,
                top: ot,
                width: ow as u32,
                height: oh as u32,
                outside: if o.invert { 255 } else { 0 },
                disabled: o.disabled,
                pixels: o.drawn(ol, ot, ow, oh, look.size),
            }
        };
        let [soft, soft_outline] = rec.density;
        // The painted mask and the outline, each as strong as it is, and
        // then the two at once.
        let mut parts: [Option<PsdMask>; 2] = [None, None];
        match (stored, real, rec.mask_drawn) {
            // The file's own working of the two into one, which is right
            // as long as neither is weakened.
            (Some(m), Some(_), true) if soft == 255 && soft_outline == 255 => parts[0] = Some(m),
            (_, Some(r), true) => {
                parts = [
                    Some(thin(r, soft)),
                    outline.map(|o| thin(draw(o), soft_outline)),
                ];
            }
            // Its drawing of an outline alone.
            (Some(mut m), None, true) => {
                m.disabled = outline.map_or(m.disabled, |o| o.disabled);
                parts[1] = Some(thin(
                    m,
                    if outline.is_some() {
                        soft_outline
                    } else {
                        soft
                    },
                ));
            }
            // A mask as it was painted, and an outline the file has not
            // drawn.
            (m, _, _) => {
                parts = [
                    m.map(|m| thin(m, soft)),
                    outline.map(|o| thin(draw(o), soft_outline)),
                ];
            }
        }
        let mask = match parts {
            [Some(a), Some(b)] if !a.disabled && !b.disabled => Some(a.with(&b)),
            [Some(a), Some(b)] => Some(if a.disabled { b } else { a }),
            [a, b] => a.or(b),
        };
        // A layer that is one colour all over holds no pixels: they are
        // made here, as far as its mask shows any of them.
        let fill = rec.adjustment.as_ref().filter(|_| !pictured);
        let fill = fill.and_then(|a| extra::fill(&a.key, &a.data));
        let (mut left, mut top, mut w, mut h) = (left, top, w, h);
        if let Some(colour) = fill {
            let (iw, ih) = (i64::from(look.size[0]), i64::from(look.size[1]));
            let mut sides = [0, 0, iw, ih];
            if let Some(m) = mask.as_ref().filter(|m| m.outside == 0 && !m.disabled) {
                let (l, t) = (i64::from(m.left), i64::from(m.top));
                let (r, b) = (l + i64::from(m.width), t + i64::from(m.height));
                sides = [
                    l.clamp(0, iw),
                    t.clamp(0, ih),
                    r.clamp(0, iw),
                    b.clamp(0, ih),
                ];
            }
            (left, top) = (sides[0] as i32, sides[1] as i32);
            (w, h) = (
                (sides[2] - sides[0]) as usize,
                (sides[3] - sides[1]) as usize,
            );
            rgba = [colour[0], colour[1], colour[2], 255].repeat(w * h);
        }
        found.push(PsdLayer {
            name: rec.name.clone(),
            group: Vec::new(),
            left,
            top,
            width: w as u32,
            height: h as u32,
            opacity: f32::from(rec.opacity) / 255.0,
            visible: !rec.hidden,
            blend: rec.blend,
            rgba,
            mask,
            adjustment: rec.adjustment.clone(),
        });
    }
    Ok((found, listed < 0, listed != 0))
}

/// A mask that hides less than all: `density` of 255 is its full strength.
fn thin(mut mask: PsdMask, density: u8) -> PsdMask {
    if density < 255 {
        let d = u32::from(density);
        let of = |v: u8| (255 - (u32::from(255 - v) * d + 127) / 255) as u8;
        mask.pixels.iter_mut().for_each(|v| *v = of(*v));
        mask.outside = of(mask.outside);
    }
    mask
}

/// Reads a `.psd` or `.psb` file.
///
/// # Errors
/// If it is not one, is of a kind that is not read (see the
/// [module](self)), or is broken.
pub fn parse_psd(data: &[u8]) -> Result<Psd, PsdError> {
    let mut r = Reader { data, at: 0 };
    if r.take(4).ok() != Some(b"8BPS") {
        return Err(PsdError("not a psd file".into()));
    }
    let large = match r.u16()? {
        1 => false,
        2 => true,
        v => return Err(PsdError(format!("version {v} is not known"))),
    };
    r.take(6)?;
    let channels = usize::from(r.u16()?);
    let (height, width) = (r.u32()?, r.u32()?);
    let depth = r.u16()?;
    let mode_number = r.u16()?;
    let mode = mode_number;
    let mode = match mode {
        // Black and white, a bit a pixel; grey; and grey printed in inks.
        0 | 1 | 8 => Mode::Gray,
        2 => Mode::Indexed,
        3 => Mode::Rgb,
        4 => Mode::Cmyk,
        // Inks with no names: the first three as cyan, magenta and yellow,
        // which is how they are shown.
        7 => Mode::Inks,
        9 => Mode::Lab,
        m => return Err(PsdError(format!("colour mode {m} is not read"))),
    };
    if ![1, 8, 16, 32].contains(&depth) || (depth == 1) != (mode_number == 0) {
        return Err(PsdError(format!("{depth} bits a channel are not read")));
    }
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MOST_PIXELS {
        return Err(PsdError(format!(
            "an image {width} by {height} is not read"
        )));
    }
    // The colours of an indexed file; nothing, or what is not read, in
    // others.
    let colour = r.u32()? as usize;
    let palette = r.take(colour)?;
    let look = Look {
        mode,
        depth,
        size: [width, height],
        palette: if mode == Mode::Indexed {
            palette.to_vec()
        } else {
            Vec::new()
        },
    };
    let resources = r.u32()? as usize;
    let mut res = r.part(resources)?;
    // What each channel past the colours is, if the file says: 0 for how
    // clear the picture is, another number for a selection or an ink.
    let mut extras: Option<Vec<u32>> = None;
    let mut inks: Option<Vec<bool>> = None;
    while res.left() >= 12 && res.take(4)? == b"8BIM" {
        let id = res.u16()?;
        // A name with its length, to an even count of bytes with it.
        let n = usize::from(res.u8()?);
        res.take((n + 1).div_ceil(2) * 2 - 1)?;
        let len = res.u32()? as usize;
        let mut block = res.part(len.min(res.left()))?;
        if id == 1053 {
            extras = Some((0..len / 4).map_while(|_| block.u32().ok()).collect());
        }
        // How each of those channels is shown: thirteen bytes each, the
        // last of them 2 for an ink.
        if id == 1077 && len >= 4 {
            block.take(4)?;
            let kinds = (0..(len - 4) / 13).map_while(|_| block.take(13).ok());
            inks = Some(kinds.map(|c| c[12] == 2).collect());
        }
        if len % 2 == 1 && res.left() > 0 {
            res.take(1)?;
        }
    }

    let all = r.len(large)?;
    let mut section = r.part(all)?;
    let mut found = Vec::new();
    // Whether the flat picture says how clear it is, and whether the file
    // lists layers.
    let (mut clear, mut listed) = (false, false);
    if section.left() >= 4 {
        let len = section.len(large)?;
        let mut info = section.part(len)?;
        let (all, below_zero, any) = layers(&mut info, &look, large)?;
        (found, clear, listed) = (all, below_zero, any);
        // What every layer shares, and then more blocks: files of 16 bits
        // keep their layers in one of those.
        if section.left() >= 4 {
            let global = section.u32()? as usize;
            section.take(global.min(section.left()))?;
        }
        while section.left() >= 12 {
            let sign = section.take(4)?;
            if sign != b"8BIM" && sign != b"8B64" {
                break;
            }
            let key = section.take(4)?;
            let long = large && LONG_BLOCKS.iter().any(|k| *k == key);
            if long && section.left() < 8 {
                break;
            }
            let len = section.len(long)?;
            let mut block = section.part(len.min(section.left()))?;
            let layered = key == b"Lr16" || key == b"Lr32" || key == b"Layr";
            if layered && found.is_empty() {
                let (all, below_zero, any) = layers(&mut block, &look, large)?;
                found = all;
                clear |= below_zero;
                listed |= any;
            }
            // A note that the flat picture was saved with how clear it is.
            if key == b"Mtrn" || key == b"Mt16" || key == b"Mt32" {
                clear = true;
            }
            let pad = (4 - len % 4) % 4;
            section.take(pad.min(section.left()))?;
        }
    }

    // The one picture: every channel's rows, one channel after another.
    let (w, h) = (width as usize, height as usize);
    let mut composite = None;
    if r.left() >= 2 {
        let compression = r.u16()?;
        // Inks are as many as there are channels, and none of those says
        // how clear the picture is.
        let colours = match mode {
            Mode::Inks => channels.min(3),
            _ => mode.colours(),
        };
        let kept = match mode {
            Mode::Inks => colours,
            _ => channels.min(colours + 1),
        };
        let counts: Vec<usize> = if compression == 1 {
            (0..channels * h)
                .map(|_| r.row(large))
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        let mut planes = Vec::new();
        let zipped = compression == 2 || compression == 3;
        if zipped {
            planes = zipped_planes(&r.data[r.at..], w, h, kept, depth, compression);
        }
        for c in 0..if zipped { 0 } else { kept } {
            let rows = (compression == 1).then(|| &counts[c * h..(c + 1) * h]);
            match channel(&mut r, w, h, depth, compression, rows, large, c < colours) {
                Ok(p) => planes.push(p),
                // A flat picture that is not all there is left out; the
                // layers are still what they are.
                Err(_) => break,
            }
        }
        if planes.len() >= colours {
            let colour: Vec<&[u8]> = planes[..colours].iter().map(Vec::as_slice).collect();
            // A channel past the colours is how clear the picture is, if the
            // file says so or has no layers; else it is a channel somebody
            // saved, a selection or an ink, and the picture is not clear
            // anywhere.
            let named = extras
                .as_ref()
                .is_some_and(|e| !e.is_empty() && e.iter().all(|x| *x > 0))
                || inks.as_ref().is_some_and(|k| k.first() == Some(&true));
            let alpha = planes
                .get(colours)
                .map(Vec::as_slice)
                .filter(|_| clear || (!listed && !named));
            let mut rgba = Vec::with_capacity(w * h * 4);
            for i in 0..w * h {
                let mut p = look.rgba(&colour, alpha, i);
                // A picture that is clear in places is kept over white:
                // taken off it, the colours are the picture's own.
                let a = i32::from(p[3]);
                if a > 0 && a < 255 {
                    for c in &mut p[..3] {
                        let own = (i32::from(*c) + a - 255) * 255 / a;
                        *c = own.clamp(0, 255) as u8;
                    }
                }
                rgba.extend(p);
            }
            composite = Some(rgba);
        }
    }
    Ok(Psd {
        width,
        height,
        layers: found,
        composite,
    })
}

/// The flat picture's channels where it is zipped: all of them in one
/// stream, as the format has it, or a stream each, as one writer has it.
/// None if neither holds them.
fn zipped_planes(
    data: &[u8],
    w: usize,
    h: usize,
    count: usize,
    depth: u16,
    compression: u16,
) -> Vec<Vec<u8>> {
    let wide = w * usize::from(depth / 8);
    let Some(each) = wide.checked_mul(h).filter(|n| *n > 0) else {
        return Vec::new();
    };
    let Ok((first, used)) = inflate_zlib_stream(data) else {
        return Vec::new();
    };
    let plane = |bytes: &[u8]| {
        let mut r = Reader { data: bytes, at: 0 };
        channel(&mut r, w, h, depth, compression, None, false, true).ok()
    };
    if first.len() >= each.saturating_mul(count) {
        // One stream. Differences, if that is how it is packed, run along
        // rows, so a channel after another is as one taller.
        let mut r = Reader { data, at: 0 };
        let all = channel(&mut r, w, h * count, depth, compression, None, false, true);
        return all.map_or_else(
            |_| Vec::new(),
            |all| all.chunks_exact(w * h).map(<[u8]>::to_vec).collect(),
        );
    }
    let mut planes = Vec::new();
    let mut at = 0;
    for c in 0..count {
        let stream = if c == 0 {
            Some(used)
        } else {
            inflate_zlib_stream(&data[at..]).ok().map(|s| s.1)
        };
        let Some(used) = stream else { break };
        match plane(&data[at..at + used]) {
            Some(p) => planes.push(p),
            None => break,
        }
        at += used;
        if at >= data.len() {
            break;
        }
    }
    planes
}

#[cfg(test)]
mod tests;

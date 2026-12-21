//! Images (§8.9): samples of any depth in any colour space (JPEG's through
//! zune-jpeg), turned to RGBA; stencil masks, soft masks and colour-key
//! masks as alpha; and an image drawn through the CTM's unit square,
//! averaged down where it's shown smaller and smoothed where larger.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::color::{space, Space};
use crate::document::Document;
use crate::filter;
use crate::object::{Dict, Obj, Ref};
use crate::raster::{self, Clip, Matrix, Paint, Pixmap};

/// Pixels, RGBA (straight alpha), rows from the top. A stencil's colour is
/// the fill's: only its alpha is its own.
#[derive(Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub stencil: bool,
}

/// The most pixels an image's source is decoded from (its samples held
/// whole while they're turned to colour), and the most it's kept at: one
/// larger is averaged down further, shown a little softer, not refused.
const MOST_SOURCE: usize = 1 << 29;
const MOST_KEPT: usize = if cfg!(test) { 1 << 12 } else { 1 << 26 };

fn jpeg(data: &[u8]) -> Result<(usize, usize, usize, Vec<u8>), String> {
    use zune_jpeg::zune_core::{
        bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions,
    };
    let mut probe = zune_jpeg::JpegDecoder::new(ZCursor::new(data));
    probe.decode_headers().map_err(|e| format!("jpeg: {e:?}"))?;
    if let Some((w, h)) = probe.dimensions()
        && w * h > MOST_SOURCE
    {
        return Err(format!("a {w}×{h} JPEG"));
    }
    let comps = probe.input_colorspace().map_or(3, |c| c.num_components());
    // (Adobe's YCCK, as Photoshop writes CMYK: zune-jpeg doesn't turn it to CMYK, so its components are read as they are)
    let ycck = probe.input_colorspace() == Some(ColorSpace::YCCK);
    let out = match comps {
        _ if ycck => ColorSpace::YCCK,
        1 => ColorSpace::Luma,
        4 => ColorSpace::CMYK,
        _ => ColorSpace::RGB,
    };
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(out)
        .set_max_width(1 << 16)
        .set_max_height(1 << 16);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    let mut px = d.decode().map_err(|e| format!("jpeg: {e:?}"))?;
    if ycck {
        // CMYK as libjpeg gives it: the YCC turned to RGB, inverted; K as stored
        for p in px.as_chunks_mut::<4>().0 {
            let (y, cb, cr) = (p[0] as f32, p[1] as f32 - 128.0, p[2] as f32 - 128.0);
            let inv = |v: f32| 255 - v.round().clamp(0.0, 255.0) as u8;
            [p[0], p[1], p[2]] = [
                inv(y + 1.402 * cr),
                inv(y - 0.344_136 * cb - 0.714_136 * cr),
                inv(y + 1.772 * cb),
            ];
        }
    }
    let info = d.info().ok_or("jpeg: no header")?;
    let (w, h) = (info.width as usize, info.height as usize);
    let n = px.len().checked_div(w * h).unwrap_or(0);
    if n == 0 {
        return Err("jpeg: empty".into());
    }
    Ok((w, h, n, px))
}

/// Unpacks a row of `bpc`-bit samples (`out.len()` of them).
fn unpack(row: &[u8], bpc: usize, out: &mut [u16]) {
    match bpc {
        8 => {
            for (d, s) in out.iter_mut().zip(row) {
                *d = *s as u16;
            }
        }
        16 => {
            for (d, s) in out.iter_mut().zip(row.as_chunks::<2>().0) {
                *d = u16::from_be_bytes(*s);
            }
        }
        _ => {
            let mask = (1u16 << bpc) - 1;
            for (i, d) in out.iter_mut().enumerate() {
                let bit = i * bpc;
                let Some(&byte) = row.get(bit / 8) else { break };
                *d = (byte as u16 >> (8 - bpc - bit % 8)) & mask;
            }
        }
    }
}

/// RGBA rows, averaged down by a whole factor each way as they come (as
/// [`reduced`] does it: colour weighted by alpha).
struct Shrinking {
    w: usize,
    h: usize,
    f: usize,
    y: usize,
    sum: Vec<u64>,
    out: Vec<u8>,
}

impl Shrinking {
    fn new(w: usize, h: usize, f: usize) -> Shrinking {
        let f = f.max(1);
        let sum = if f > 1 {
            vec![0; w.div_ceil(f) * 4]
        } else {
            Vec::new()
        };
        Shrinking {
            w,
            h,
            f,
            y: 0,
            sum,
            out: Vec::with_capacity(w.div_ceil(f) * h.div_ceil(f) * 4),
        }
    }

    fn row(&mut self, rgba: &[u8]) {
        let f = self.f;
        self.y += 1;
        if f == 1 {
            self.out.extend_from_slice(rgba);
            return;
        }
        for (x, p) in rgba.as_chunks::<4>().0.iter().enumerate() {
            let s = &mut self.sum[x / f * 4..][..4];
            let a = p[3] as u64;
            s[0] += p[0] as u64 * a;
            s[1] += p[1] as u64 * a;
            s[2] += p[2] as u64 * a;
            s[3] += a;
        }
        if self.y.is_multiple_of(f) || self.y == self.h {
            let rows = (self.y - 1) % f + 1;
            for (ox, s) in self.sum.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let n = (rows * (ox * f..((ox + 1) * f).min(self.w)).len()) as u64;
                let c = |v: u64| v.checked_div(s[3]).map_or(0, |q| q as u8);
                self.out
                    .extend([c(s[0]), c(s[1]), c(s[2]), (s[3] / n.max(1)) as u8]);
                s.fill(0);
            }
        }
    }

    fn image(self, stencil: bool) -> Image {
        Image {
            width: self.w.div_ceil(self.f),
            height: self.h.div_ceil(self.f),
            rgba: self.out,
            stencil,
        }
    }
}

/// An image's width and height, as its dictionary gives them.
pub fn size(doc: &Document, dict: &Dict) -> (usize, usize) {
    let get = |k: &str, short: &str| {
        dict.get(k)
            .or_else(|| dict.get(short))
            .map(|o| doc.resolve(o))
            .unwrap_or(Obj::Null)
    };
    (
        get("Width", "W").as_i64().unwrap_or(0).max(0) as usize,
        get("Height", "H").as_i64().unwrap_or(0).max(0) as usize,
    )
}

/// An image stream (or inline image) as pixels, averaged down `shrink`
/// times each way (1: as it is), or more where it'd be kept larger than
/// [`MOST_KEPT`]. `named`: the resources' colour spaces.
pub fn load(
    doc: &Document,
    dict: &Dict,
    raw: &[u8],
    named: &dyn Fn(&str) -> Option<Obj>,
    depth: u32,
    shrink: usize,
) -> Result<Image, String> {
    let get = |k: &str, short: &str| {
        dict.get(k)
            .or_else(|| dict.get(short))
            .map(|o| doc.resolve(o))
            .unwrap_or(Obj::Null)
    };
    let (w, h) = size(doc, dict);
    if w == 0 || h == 0 {
        return Err("an empty image".into());
    }
    if w.saturating_mul(h) > MOST_SOURCE {
        return Err(format!("a {w}×{h} image"));
    }
    let shrink = shrink
        .max(1)
        .max(((w * h) as f64 / MOST_KEPT as f64).sqrt().ceil() as usize);
    let mask = get("ImageMask", "IM").as_bool().unwrap_or(false);
    let mut decoded = filter::decode(dict, raw, &|o| doc.resolve(o))?;
    // fax and JBIG2: as 1-bit samples, which the rest reads as any
    match decoded.codec.as_ref().map(|c| c.0.as_str()) {
        Some("CCITTFaxDecode") => {
            let p = decoded.codec.take().unwrap().1;
            decoded.data = crate::codecs::ccitt(&decoded.data, &p, w, h)?;
        }
        Some("JBIG2Decode") => {
            let p = decoded.codec.take().unwrap().1;
            let globals = match p.get("JBIG2Globals") {
                Some(Obj::Stream(g)) => Some(doc.stream_bytes(g)),
                _ => None,
            };
            decoded.data = crate::codecs::jbig2(&decoded.data, globals.as_deref())?.2;
        }
        _ => {}
    }
    let decode = doc.numbers(&get("Decode", "D"));
    let mut img = if mask {
        // a sample of 0 is painted (Decode [0 1]); [1 0] the other way
        let paint_zero = !(decode.len() >= 2 && decode[0] > decode[1]);
        let row_bytes = w.div_ceil(8);
        let (mut s, mut rgba, mut out) = (
            vec![0u16; w],
            vec![0u8; w * 4],
            Shrinking::new(w, h, shrink),
        );
        for y in 0..h {
            let d = &decoded.data;
            unpack(
                &d[(y * row_bytes).min(d.len())..((y + 1) * row_bytes).min(d.len())],
                1,
                &mut s,
            );
            for (o, &v) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(&s) {
                o[3] = if (v == 0) == paint_zero { 255 } else { 0 };
            }
            out.row(&rgba);
        }
        out.image(true)
    } else {
        let cs_obj = get("ColorSpace", "CS");
        let cs = match &cs_obj {
            Obj::Null => Space::Gray,
            o => space(doc, o, named, 0),
        };
        match decoded.codec.as_ref().map(|c| c.0.as_str()) {
            Some("DCTDecode") => {
                let (mut jw, mut jh, n, mut px) = jpeg(&decoded.data)?;
                // averaged as it's decoded, not kept whole as RGBA
                let f = shrink.max(((jw * jh) as f64 / MOST_KEPT as f64).sqrt().ceil() as usize);
                if f >= 2 {
                    (jw, jh, px) = averaged(&px, jw, jh, n, f);
                }
                let invert = n == 4 && decode.len() >= 2 && decode[0] > decode[1]
                    || n == 4 && is_adobe(&decoded.data);
                let mut rgba = Vec::with_capacity(jw * jh * 4);
                for p in px.chunks_exact(n) {
                    match n {
                        1 => rgba.extend([p[0], p[0], p[0], 255]),
                        4 => {
                            let k = |v: u8| if invert { 255 - v } else { v } as f64 / 255.0;
                            let c = Space::Cmyk.rgb(&[k(p[0]), k(p[1]), k(p[2]), k(p[3])]);
                            rgba.extend([c[0], c[1], c[2], 255]);
                        }
                        _ => rgba.extend([p[0], p[1], p[2], 255]),
                    }
                }
                Image {
                    width: jw,
                    height: jh,
                    rgba,
                    stencil: false,
                }
            }
            Some("JPXDecode") => {
                let (jw, jh, n, alpha, px) = crate::codecs::jpx(&decoded.data)?;
                let colors = if alpha { n - 1 } else { n };
                // the dictionary's space where it has one that fits, else the image's own
                let sp = match &cs_obj {
                    Obj::Null => None,
                    _ => Some(cs.clone()).filter(|c| c.n() == colors),
                }
                .unwrap_or(match colors {
                    1 => Space::Gray,
                    4 => Space::Cmyk,
                    _ => Space::Rgb,
                });
                let keep_alpha =
                    alpha && get("SMaskInData", "SMaskInData").as_i64().unwrap_or(1) != 0;
                let mut cache: std::collections::HashMap<Vec<u8>, [u8; 3]> =
                    std::collections::HashMap::new();
                let f = shrink.max(((jw * jh) as f64 / MOST_KEPT as f64).sqrt().ceil() as usize);
                let (mut rgba, mut out) = (vec![0u8; jw * 4], Shrinking::new(jw, jh, f));
                for row in px.chunks_exact(jw * n) {
                    for (o, p) in rgba
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(row.chunks_exact(n))
                    {
                        let c = match (&sp, colors) {
                            (Space::Gray, 1) => [p[0]; 3],
                            (Space::Rgb, 3) => [p[0], p[1], p[2]],
                            _ => {
                                let key = p[..colors].to_vec();
                                *cache.entry(key).or_insert_with(|| {
                                    sp.rgb(
                                        &p[..colors]
                                            .iter()
                                            .map(|&v| v as f64 / 255.0)
                                            .collect::<Vec<_>>(),
                                    )
                                })
                            }
                        };
                        o.copy_from_slice(&[
                            c[0],
                            c[1],
                            c[2],
                            if keep_alpha { p[n - 1] } else { 255 },
                        ]);
                    }
                    out.row(&rgba);
                }
                out.image(false)
            }
            Some(other) => return Err(format!("{other} images")),
            None => {
                let bpc = get("BitsPerComponent", "BPC")
                    .as_i64()
                    .unwrap_or(8)
                    .clamp(1, 16) as usize;
                let n = cs.n().max(1);
                let max = ((1u32 << bpc) - 1) as f64;
                let ranges: Vec<(f64, f64)> = if decode.len() >= 2 * n {
                    decode.chunks(2).map(|c| (c[0], c[1])).collect()
                } else {
                    cs.decode_default(bpc as u32)
                };
                // each sample's colour, from a table where one component says it
                let lut: Vec<[u8; 3]> = if n == 1 {
                    (0..=max as usize)
                        .map(|v| {
                            cs.rgb(&[ranges[0].0 + v as f64 * (ranges[0].1 - ranges[0].0) / max])
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let plain_rgb =
                    bpc == 8 && matches!(cs, Space::Rgb) && ranges.iter().all(|r| *r == (0.0, 1.0));
                let mut cache: std::collections::HashMap<Vec<u16>, [u8; 3]> =
                    std::collections::HashMap::new();
                let mut comps = vec![0.0; n];
                // a colour key: samples in its ranges unpainted
                let key: Vec<u16> = match get("Mask", "Mask") {
                    Obj::Array(key) => key
                        .iter()
                        .filter_map(|o| doc.resolve(o).as_i64())
                        .map(|v| v as u16)
                        .collect(),
                    _ => Vec::new(),
                };
                let keyed = key.len() >= 2 * n;
                let row_bytes = (w * n * bpc).div_ceil(8);
                let (mut s, mut rgba, mut out) = (
                    vec![0u16; w * n],
                    vec![0u8; w * 4],
                    Shrinking::new(w, h, shrink),
                );
                for y in 0..h {
                    let d = &decoded.data;
                    s.fill(0);
                    unpack(
                        &d[(y * row_bytes).min(d.len())..((y + 1) * row_bytes).min(d.len())],
                        bpc,
                        &mut s,
                    );
                    for (o, p) in rgba
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(s.chunks_exact(n))
                    {
                        let c = if n == 1 {
                            lut[(p[0] as usize).min(lut.len() - 1)]
                        } else if plain_rgb {
                            [p[0] as u8, p[1] as u8, p[2] as u8]
                        } else if cache.len() < 65536 || cache.contains_key(p) {
                            *cache.entry(p.to_vec()).or_insert_with(|| {
                                for k in 0..n {
                                    comps[k] = ranges[k].0
                                        + p[k] as f64 * (ranges[k].1 - ranges[k].0) / max;
                                }
                                cs.rgb(&comps)
                            })
                        } else {
                            for k in 0..n {
                                comps[k] =
                                    ranges[k].0 + p[k] as f64 * (ranges[k].1 - ranges[k].0) / max;
                            }
                            cs.rgb(&comps)
                        };
                        let hidden =
                            keyed && (0..n).all(|c| p[c] >= key[2 * c] && p[c] <= key[2 * c + 1]);
                        o.copy_from_slice(&[c[0], c[1], c[2], if hidden { 0 } else { 255 }]);
                    }
                    out.row(&rgba);
                }
                out.image(false)
            }
        }
    };
    // soft masks and stencil masks: alpha, at the size the image is kept (the
    // mask read at about that size too)
    if depth < 2 {
        let alpha_from = |m: &Image, img: &mut Image| {
            for y in 0..img.height {
                let my = y * m.height / img.height;
                for x in 0..img.width {
                    let mx = x * m.width / img.width;
                    let a = if m.stencil {
                        m.rgba[(my * m.width + mx) * 4 + 3]
                    } else {
                        m.rgba[(my * m.width + mx) * 4]
                    };
                    let i = (y * img.width + x) * 4 + 3;
                    img.rgba[i] = (img.rgba[i] as u32 * a as u32 / 255) as u8;
                }
            }
        };
        let m = match (get("SMask", "SMask"), get("Mask", "Mask")) {
            (Obj::Stream(s), _) | (_, Obj::Stream(s)) => Some(s),
            _ => None,
        };
        if let Some(s) = m {
            let (mw, mh) = size(doc, &s.dict);
            let f = factor(mw, mh, (img.width as f64, img.height as f64));
            if let Ok(m) = load(doc, &s.dict, &s.data, named, depth + 1, f) {
                alpha_from(&m, &mut img);
            }
        }
    }
    Ok(img)
}

/// `n`-component samples averaged down by a whole factor each way.
fn averaged(px: &[u8], w: usize, h: usize, n: usize, f: usize) -> (usize, usize, Vec<u8>) {
    let (ow, oh) = (w.div_ceil(f), h.div_ceil(f));
    let mut out = vec![0u8; ow * oh * n];
    let mut sum = vec![0u32; ow * n];
    for oy in 0..oh {
        sum.fill(0);
        let rows = (oy * f..((oy + 1) * f).min(h)).len();
        for y in oy * f..oy * f + rows {
            for (x, p) in px[y * w * n..(y + 1) * w * n].chunks_exact(n).enumerate() {
                for (s, &v) in sum[x / f * n..][..n].iter_mut().zip(p) {
                    *s += v as u32;
                }
            }
        }
        for ox in 0..ow {
            let count = (rows * (ox * f..((ox + 1) * f).min(w)).len()) as u32;
            for k in 0..n {
                out[(oy * ow + ox) * n + k] = ((sum[ox * n + k] + count / 2) / count) as u8;
            }
        }
    }
    (ow, oh, out)
}

/// The size, in pixels, of the CTM's unit square's sides (as an image is
/// shown: width, height).
pub fn shown(ctm: &Matrix) -> (f64, f64) {
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)].map(|(x, y)| raster::apply(ctm, x, y));
    let side = |c: (f64, f64)| ((c.0 - corners[0].0).powi(2) + (c.1 - corners[0].1).powi(2)).sqrt();
    (side(corners[1]), side(corners[2]))
}

/// The whole factor a `w`×`h` image shown at `shown` is averaged down by.
pub fn factor(w: usize, h: usize, shown: (f64, f64)) -> usize {
    ((w as f64 / shown.0.max(1.0))
        .min(h as f64 / shown.1.max(1.0))
        .floor() as usize)
        .max(1)
}

/// Whether a JPEG has Adobe's marker (its CMYK stored inverted).
fn is_adobe(b: &[u8]) -> bool {
    crate::object::find(&b[..b.len().min(4096)], b"Adobe").is_some()
}

/// Images read, shared by every page drawn, and every thread drawing: each
/// at the factors it's been averaged down by. Past [`Cache::BUDGET`] bytes
/// the least lately used are let go of.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<Ref, Vec<Cached>>,
    bytes: usize,
    clock: u64,
}

struct Cached {
    shrink: usize,
    img: Option<Arc<Image>>,
    used: u64,
}

impl Cache {
    const BUDGET: usize = 384 << 20;

    /// The image `r` as read at the factor nearest under `shrink` (its
    /// own, or a failure at just that factor), if it has been.
    fn get(&mut self, r: Ref, shrink: usize) -> Option<(Option<Arc<Image>>, usize)> {
        self.clock += 1;
        let clock = self.clock;
        let c = self
            .entries
            .get_mut(&r)?
            .iter_mut()
            .filter(|c| c.shrink <= shrink && (c.img.is_some() || c.shrink == shrink))
            .max_by_key(|c| c.shrink)?;
        c.used = clock;
        Some((c.img.clone(), c.shrink))
    }

    fn put(&mut self, r: Ref, shrink: usize, img: Option<Arc<Image>>) {
        self.clock += 1;
        let size = img.as_ref().map_or(0, |i| i.rgba.len());
        let list = self.entries.entry(r).or_default();
        if let Some(c) = list.iter_mut().find(|c| c.shrink == shrink) {
            self.bytes -= c.img.as_ref().map_or(0, |i| i.rgba.len());
            (c.img, c.used) = (img, self.clock);
        } else {
            list.push(Cached {
                shrink,
                img,
                used: self.clock,
            });
        }
        self.bytes += size;
        // (the one just read kept)
        while self.bytes > Self::BUDGET {
            let oldest = self
                .entries
                .iter()
                .flat_map(|(r, l)| l.iter().map(move |c| (c.used, *r, c.shrink)))
                .filter(|c| c.0 != self.clock)
                .min_by_key(|c| c.0);
            let Some((_, r, shrink)) = oldest else { break };
            let list = self.entries.get_mut(&r).unwrap();
            let i = list.iter().position(|c| c.shrink == shrink).unwrap();
            self.bytes -= list.swap_remove(i).img.map_or(0, |i| i.rgba.len());
            if list.is_empty() {
                self.entries.remove(&r);
            }
        }
    }
}

/// Image `r` averaged down `shrink` times each way: from `cache` (from one
/// read finer, averaged further, where that's quicker than reading it), or
/// `read` there.
pub fn cached(
    cache: &Mutex<Cache>,
    r: Ref,
    shrink: usize,
    read: impl FnOnce() -> Option<Image>,
) -> Option<Arc<Image>> {
    let have = cache.lock().unwrap().get(r, shrink);
    match have {
        Some((Some(img), s)) if shrink / s >= 2 => {
            let k = shrink / s;
            let small = Arc::new(reduced(&img, k));
            cache.lock().unwrap().put(r, s * k, Some(small.clone()));
            Some(small)
        }
        // (a little finer than asked: drawn from as it is)
        Some((img, _)) => img,
        None => {
            let img = read().map(Arc::new);
            cache.lock().unwrap().put(r, shrink, img.clone());
            img
        }
    }
}

/// An image averaged down by a whole factor each way.
fn reduced(img: &Image, f: usize) -> Image {
    let mut out = Shrinking::new(img.width, img.height, f);
    for row in img.rgba.chunks_exact(img.width * 4) {
        out.row(row);
    }
    out.image(img.stencil)
}

/// `img` drawn into the CTM's unit square (`ctm`: image space's unit to
/// device), within `clip`; a stencil in `fill`.
pub fn draw(
    pix: &mut Pixmap,
    img: &Image,
    ctm: &Matrix,
    clip: &Clip,
    alpha: f32,
    fill: Option<&Paint>,
) {
    let corners =
        [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| raster::apply(ctm, x, y));
    let Some(inv) = raster::invert(ctm) else {
        return;
    };
    // its size on the page: shown smaller by a factor of 2 or more, averaged first
    let (dw, dh) = shown(ctm);
    let f = factor(img.width, img.height, (dw, dh));
    let small;
    let img = if f >= 2 {
        small = reduced(img, f);
        &small
    } else {
        img
    };
    let (w, h) = (img.width, img.height);
    // (a few pixels each enlarged a lot: kept sharp, as a QR code or pixel art)
    let smooth = !(dw / w as f64 > 4.0 && w <= 256 && h <= 256 && !img.stencil);
    let mask = raster::coverage(
        &[corners.to_vec()],
        false,
        clip.bounds.intersect(&pix.bounds()),
    );
    // upright (as most are): where each column and row samples found once
    if inv[1] == 0.0 && inv[2] == 0.0 && !img.stencil && pix.blend == raster::Blend::Normal {
        return upright(pix, img, &inv, &mask, clip, alpha, smooth);
    }
    let px = |x: isize, y: isize| -> &[u8] {
        let (x, y) = (
            x.clamp(0, w as isize - 1) as usize,
            y.clamp(0, h as isize - 1) as usize,
        );
        &img.rgba[(y * w + x) * 4..][..4]
    };
    let fill_rgb = |x: i32, y: i32| -> Option<[u8; 4]> {
        match fill {
            Some(Paint::Solid(c)) => Some([c[0], c[1], c[2], 255]),
            Some(Paint::Each(f)) => f(x, y),
            None => Some([0, 0, 0, 255]),
        }
    };
    let sample = move |x: i32, y: i32| -> Option<[u8; 4]> {
        let (u, v) = raster::apply(&inv, x as f64 + 0.5, y as f64 + 0.5);
        let (sx, sy) = (
            u.clamp(0.0, 1.0) * w as f64,
            (1.0 - v.clamp(0.0, 1.0)) * h as f64,
        );
        let mut out = if smooth {
            let (fx, fy) = (sx - 0.5, sy - 0.5);
            let (x0, y0) = (fx.floor() as isize, fy.floor() as isize);
            let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
            let (a, b, c, d) = (
                px(x0, y0),
                px(x0 + 1, y0),
                px(x0, y0 + 1),
                px(x0 + 1, y0 + 1),
            );
            let mut o = [0u8; 4];
            for k in 0..4 {
                let top = a[k] as f64 * (1.0 - tx) + b[k] as f64 * tx;
                let bot = c[k] as f64 * (1.0 - tx) + d[k] as f64 * tx;
                o[k] = (top * (1.0 - ty) + bot * ty + 0.5) as u8;
            }
            o
        } else {
            let p = px(sx as isize, sy as isize);
            [p[0], p[1], p[2], p[3]]
        };
        if img.stencil {
            let c = fill_rgb(x, y)?;
            out = [c[0], c[1], c[2], (out[3] as u32 * c[3] as u32 / 255) as u8];
        }
        Some(out)
    };
    pix.paint(&mask, clip, &Paint::Each(&sample), alpha);
}

/// [`draw`]'s painting, for an image `inv` turns neither way (so a column
/// of pixels samples one column of it, and a row one row): the same
/// samples and the same mixing, each column's and row's place found once.
fn upright(
    pix: &mut Pixmap,
    img: &Image,
    inv: &Matrix,
    mask: &raster::Mask,
    clip: &Clip,
    alpha: f32,
    smooth: bool,
) {
    let b = mask.bounds.intersect(&clip.bounds).intersect(&pix.bounds());
    if b.is_empty() || alpha <= 0.0 {
        return;
    }
    let (w, h) = (img.width, img.height);
    // each column's (or row's) two samples and how far between; nearest:
    // the one, twice
    let places =
        |from: i32, to: i32, at: &dyn Fn(f64) -> f64, n: usize| -> Vec<(usize, usize, f64)> {
            let last = n as isize - 1;
            (from..to)
                .map(|i| {
                    let s = at(i as f64 + 0.5);
                    if smooth {
                        let f = s - 0.5;
                        let i0 = f.floor() as isize;
                        (
                            (i0.clamp(0, last)) as usize,
                            ((i0 + 1).clamp(0, last)) as usize,
                            f - i0 as f64,
                        )
                    } else {
                        let i0 = (s as isize).clamp(0, last) as usize;
                        (i0, i0, 0.0)
                    }
                })
                .collect()
        };
    // (as `raster::apply` has them, less the terms that are zeros)
    let cols = places(
        b.x0,
        b.x1,
        &|x| (inv[0] * x + inv[4]).clamp(0.0, 1.0) * w as f64,
        w,
    );
    let rows = places(
        b.y0,
        b.y1,
        &|y| (1.0 - (inv[3] * y + inv[5]).clamp(0.0, 1.0)) * h as f64,
        h,
    );
    let k = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
    let mw = (mask.bounds.x1 - mask.bounds.x0) as usize;
    let pw = pix.width as usize;
    for (y, &(y0, y1, ty)) in (b.y0..b.y1).zip(&rows) {
        let (r0, r1) = (
            &img.rgba[y0 * w * 4..][..w * 4],
            &img.rgba[y1 * w * 4..][..w * 4],
        );
        let m = &mask.alpha[(y - mask.bounds.y0) as usize * mw..][..mw];
        let out = &mut pix.data[y as usize * pw * 4..][..pw * 4];
        for (x, &(x0, x1, tx)) in (b.x0..b.x1).zip(&cols) {
            let mut a = m[(x - mask.bounds.x0) as usize] as u32;
            if a == 0 {
                continue;
            }
            if let Some(cm) = &clip.mask {
                a = a * cm.at(x, y) as u32 / 255;
                if a == 0 {
                    continue;
                }
            }
            let (pa, pb, pc, pd) = (
                &r0[x0 * 4..][..4],
                &r0[x1 * 4..][..4],
                &r1[x0 * 4..][..4],
                &r1[x1 * 4..][..4],
            );
            let mut o = [0u8; 4];
            if smooth {
                for c in 0..4 {
                    let top = pa[c] as f64 * (1.0 - tx) + pb[c] as f64 * tx;
                    let bot = pc[c] as f64 * (1.0 - tx) + pd[c] as f64 * tx;
                    o[c] = (top * (1.0 - ty) + bot * ty + 0.5) as u8;
                }
            } else {
                o.copy_from_slice(pa);
            }
            let a = a * o[3] as u32 / 255 * k / 256;
            if a == 0 {
                continue;
            }
            let d = &mut out[x as usize * 4..][..4];
            for c in 0..3 {
                d[c] = ((d[c] as u32 * (255 - a) + o[c] as u32 * a + 127) / 255) as u8;
            }
            d[3] = ((d[3] as u32 * (255 - a) + 255 * a + 127) / 255) as u8;
        }
    }
}

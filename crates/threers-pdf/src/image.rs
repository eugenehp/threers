//! Images (§8.9): samples of any depth in any colour space (JPEG's through
//! zune-jpeg), turned to RGBA; stencil masks, soft masks and colour-key
//! masks as alpha; and an image drawn through the CTM's unit square,
//! averaged down where it's shown smaller and smoothed where larger.

use crate::color::{Space, space};
use crate::document::Document;
use crate::filter;
use crate::object::{Dict, Obj};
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

/// The most pixels an image is read at.
const MOST: usize = 50_000_000;

fn jpeg(data: &[u8]) -> Result<(usize, usize, usize, Vec<u8>), String> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let mut probe = zune_jpeg::JpegDecoder::new(ZCursor::new(data));
    probe.decode_headers().map_err(|e| format!("jpeg: {e:?}"))?;
    let comps = probe.input_colorspace().map_or(3, |c| c.num_components());
    let out = match comps {
        1 => ColorSpace::Luma,
        4 => ColorSpace::CMYK,
        _ => ColorSpace::RGB,
    };
    let options = DecoderOptions::default().jpeg_set_out_colorspace(out).set_max_width(1 << 16).set_max_height(1 << 16);
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    let px = d.decode().map_err(|e| format!("jpeg: {e:?}"))?;
    let info = d.info().ok_or("jpeg: no header")?;
    let (w, h) = (info.width as usize, info.height as usize);
    let n = if w * h > 0 { px.len() / (w * h) } else { 0 };
    if n == 0 {
        return Err("jpeg: empty".into());
    }
    Ok((w, h, n, px))
}

/// Unpacks `bpc`-bit samples: `n` a pixel, rows padded to bytes.
fn samples(data: &[u8], w: usize, h: usize, n: usize, bpc: usize) -> Vec<u16> {
    let mut out = vec![0u16; w * h * n];
    let row_bytes = (w * n * bpc).div_ceil(8);
    for y in 0..h {
        let row = &data[(y * row_bytes).min(data.len())..((y + 1) * row_bytes).min(data.len())];
        let o = &mut out[y * w * n..(y + 1) * w * n];
        match bpc {
            8 => {
                for (d, s) in o.iter_mut().zip(row) {
                    *d = *s as u16;
                }
            }
            16 => {
                for (d, s) in o.iter_mut().zip(row.chunks_exact(2)) {
                    *d = u16::from_be_bytes([s[0], s[1]]);
                }
            }
            _ => {
                let mask = (1u16 << bpc) - 1;
                for (i, d) in o.iter_mut().enumerate() {
                    let bit = i * bpc;
                    let Some(&byte) = row.get(bit / 8) else { break };
                    *d = (byte as u16 >> (8 - bpc - bit % 8)) & mask;
                }
            }
        }
    }
    out
}

/// An image stream (or inline image) as pixels. `named`: the resources'
/// colour spaces.
pub fn load(doc: &Document, dict: &Dict, raw: &[u8], named: &dyn Fn(&str) -> Option<Obj>, depth: u32) -> Result<Image, String> {
    let get = |k: &str, short: &str| dict.get(k).or_else(|| dict.get(short)).map(|o| doc.resolve(o)).unwrap_or(Obj::Null);
    let (w, h) = (get("Width", "W").as_i64().unwrap_or(0).max(0) as usize, get("Height", "H").as_i64().unwrap_or(0).max(0) as usize);
    if w == 0 || h == 0 {
        return Err("an empty image".into());
    }
    if w * h > MOST {
        return Err(format!("a {w}×{h} image"));
    }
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
        let s = samples(&decoded.data, w, h, 1, 1);
        // a sample of 0 is painted (Decode [0 1]); [1 0] the other way
        let paint_zero = !(decode.len() >= 2 && decode[0] > decode[1]);
        let rgba = s.iter().flat_map(|&v| [0, 0, 0, if (v == 0) == paint_zero { 255 } else { 0 }]).collect();
        Image { width: w, height: h, rgba, stencil: true }
    } else {
        let cs_obj = get("ColorSpace", "CS");
        let cs = match &cs_obj {
            Obj::Null => Space::Gray,
            o => space(doc, o, named, 0),
        };
        match decoded.codec.as_ref().map(|c| c.0.as_str()) {
            Some("DCTDecode") => {
                let (jw, jh, n, px) = jpeg(&decoded.data)?;
                let invert = n == 4 && decode.len() >= 2 && decode[0] > decode[1] || n == 4 && is_adobe(&decoded.data);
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
                Image { width: jw, height: jh, rgba, stencil: false }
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
                let keep_alpha = alpha && get("SMaskInData", "SMaskInData").as_i64().unwrap_or(1) != 0;
                let mut cache: std::collections::HashMap<Vec<u8>, [u8; 3]> = std::collections::HashMap::new();
                let mut rgba = Vec::with_capacity(jw * jh * 4);
                for p in px.chunks_exact(n) {
                    let c = match (&sp, colors) {
                        (Space::Gray, 1) => [p[0]; 3],
                        (Space::Rgb, 3) => [p[0], p[1], p[2]],
                        _ => {
                            let key = p[..colors].to_vec();
                            *cache.entry(key).or_insert_with(|| sp.rgb(&p[..colors].iter().map(|&v| v as f64 / 255.0).collect::<Vec<_>>()))
                        }
                    };
                    rgba.extend([c[0], c[1], c[2], if keep_alpha { p[n - 1] } else { 255 }]);
                }
                Image { width: jw, height: jh, rgba, stencil: false }
            }
            Some(other) => return Err(format!("{other} images")),
            None => {
                let bpc = get("BitsPerComponent", "BPC").as_i64().unwrap_or(8).clamp(1, 16) as usize;
                let n = cs.n().max(1);
                let s = samples(&decoded.data, w, h, n, bpc);
                let max = ((1u32 << bpc) - 1) as f64;
                let ranges: Vec<(f64, f64)> = if decode.len() >= 2 * n { decode.chunks(2).map(|c| (c[0], c[1])).collect() } else { cs.decode_default(bpc as u32) };
                // each sample's colour, from a table where one component says it
                let rgba: Vec<u8> = if n == 1 {
                    let lut: Vec<[u8; 3]> = (0..=max as usize).map(|v| cs.rgb(&[ranges[0].0 + v as f64 * (ranges[0].1 - ranges[0].0) / max])).collect();
                    s.iter().flat_map(|&v| {
                        let c = lut[(v as usize).min(lut.len() - 1)];
                        [c[0], c[1], c[2], 255]
                    }).collect()
                } else if bpc == 8 && matches!(cs, Space::Rgb) && ranges.iter().all(|r| *r == (0.0, 1.0)) {
                    s.chunks_exact(3).flat_map(|p| [p[0] as u8, p[1] as u8, p[2] as u8, 255]).collect()
                } else {
                    let mut cache: std::collections::HashMap<Vec<u16>, [u8; 3]> = std::collections::HashMap::new();
                    let mut comps = vec![0.0; n];
                    s.chunks_exact(n).flat_map(|p| {
                        let c = if cache.len() < 65536 || cache.contains_key(p) {
                            *cache.entry(p.to_vec()).or_insert_with(|| {
                                for k in 0..n {
                                    comps[k] = ranges[k].0 + p[k] as f64 * (ranges[k].1 - ranges[k].0) / max;
                                }
                                cs.rgb(&comps)
                            })
                        } else {
                            for k in 0..n {
                                comps[k] = ranges[k].0 + p[k] as f64 * (ranges[k].1 - ranges[k].0) / max;
                            }
                            cs.rgb(&comps)
                        };
                        [c[0], c[1], c[2], 255]
                    }).collect()
                };
                let mut img = Image { width: w, height: h, rgba, stencil: false };
                // a colour key: samples in its ranges unpainted
                if let Obj::Array(key) = get("Mask", "Mask") {
                    let k: Vec<u16> = key.iter().filter_map(|o| doc.resolve(o).as_i64()).map(|v| v as u16).collect();
                    if k.len() >= 2 * n {
                        for (i, p) in s.chunks_exact(n).enumerate() {
                            if (0..n).all(|c| p[c] >= k[2 * c] && p[c] <= k[2 * c + 1]) {
                                img.rgba[i * 4 + 3] = 0;
                            }
                        }
                    }
                }
                img
            }
        }
    };
    // soft masks and stencil masks: alpha, at the image's size
    if depth < 2 {
        let alpha_from = |m: &Image, invert: bool, img: &mut Image| {
            for y in 0..img.height {
                let my = y * m.height / img.height;
                for x in 0..img.width {
                    let mx = x * m.width / img.width;
                    let a = if m.stencil { m.rgba[(my * m.width + mx) * 4 + 3] } else { m.rgba[(my * m.width + mx) * 4] };
                    let a = if invert { 255 - a } else { a };
                    let i = (y * img.width + x) * 4 + 3;
                    img.rgba[i] = (img.rgba[i] as u32 * a as u32 / 255) as u8;
                }
            }
        };
        if let Obj::Stream(s) = get("SMask", "SMask") {
            if let Ok(m) = load(doc, &s.dict, &s.data, named, depth + 1) {
                alpha_from(&m, false, &mut img);
            }
        } else if let Obj::Stream(s) = get("Mask", "Mask") {
            if let Ok(m) = load(doc, &s.dict, &s.data, named, depth + 1) {
                alpha_from(&m, false, &mut img);
            }
        }
    }
    Ok(img)
}

/// Whether a JPEG has Adobe's marker (its CMYK stored inverted).
fn is_adobe(b: &[u8]) -> bool {
    crate::object::find(&b[..b.len().min(4096)], b"Adobe").is_some()
}

/// An image averaged down by a whole factor each way.
fn reduced(img: &Image, f: usize) -> Image {
    let (w, h) = (img.width.div_ceil(f), img.height.div_ceil(f));
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            let mut n = 0;
            for sy in y * f..((y + 1) * f).min(img.height) {
                for sx in x * f..((x + 1) * f).min(img.width) {
                    let p = &img.rgba[(sy * img.width + sx) * 4..][..4];
                    let a = p[3] as u32;
                    for c in 0..3 {
                        sum[c] += p[c] as u32 * a;
                    }
                    sum[3] += a;
                    n += 1;
                }
            }
            let o = &mut rgba[(y * w + x) * 4..][..4];
            for c in 0..3 {
                o[c] = if sum[3] > 0 { (sum[c] / sum[3]) as u8 } else { 0 };
            }
            o[3] = (sum[3] / n.max(1)) as u8;
        }
    }
    Image { width: w, height: h, rgba, stencil: img.stencil }
}

/// `img` drawn into the CTM's unit square (`ctm`: image space's unit to
/// device), within `clip`; a stencil in `fill`.
pub fn draw(pix: &mut Pixmap, img: &Image, ctm: &Matrix, clip: &Clip, alpha: f32, fill: Option<&Paint>) {
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| raster::apply(ctm, x, y));
    let Some(inv) = raster::invert(ctm) else { return };
    // its size on the page: shown smaller by a factor of 2 or more, averaged first
    let dw = ((corners[1].0 - corners[0].0).powi(2) + (corners[1].1 - corners[0].1).powi(2)).sqrt();
    let dh = ((corners[3].0 - corners[0].0).powi(2) + (corners[3].1 - corners[0].1).powi(2)).sqrt();
    let f = ((img.width as f64 / dw.max(1.0)).min(img.height as f64 / dh.max(1.0)).floor() as usize).max(1);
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
    let mask = raster::coverage(&[corners.to_vec()], false, clip.bounds.intersect(&pix.bounds()));
    let px = |x: isize, y: isize| -> &[u8] {
        let (x, y) = (x.clamp(0, w as isize - 1) as usize, y.clamp(0, h as isize - 1) as usize);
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
        let (sx, sy) = (u.clamp(0.0, 1.0) * w as f64, (1.0 - v.clamp(0.0, 1.0)) * h as f64);
        let mut out = if smooth {
            let (fx, fy) = (sx - 0.5, sy - 0.5);
            let (x0, y0) = (fx.floor() as isize, fy.floor() as isize);
            let (tx, ty) = (fx - x0 as f64, fy - y0 as f64);
            let (a, b, c, d) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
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

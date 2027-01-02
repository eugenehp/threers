//! What a layer has beside its pixels: a mask drawn as an outline, and the
//! changes an adjustment layer makes to what is under it.

use super::{PsdError, Reader};

/// A mask kept as an outline: curves, closed, that are joined, cut out of
/// or crossed with each other in turn.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Outline {
    /// The other way round: what is inside is hidden.
    pub invert: bool,
    pub disabled: bool,
    /// Starts from everything, for the first shape to cut from.
    pub all: bool,
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shape {
    /// 0 what is in one and not both, 1 joined, 2 cut out, 3 what is in
    /// both.
    pub how: i16,
    /// Each knot: the handle before it, the knot and the handle after it,
    /// `(x, y)` each, as shares of the image's width and height.
    pub knots: Vec<[[f64; 2]; 3]>,
}

/// An outline from a `vmsk` or `vsms` block.
pub(super) fn outline(block: &mut Reader) -> Result<Outline, PsdError> {
    let _version = block.u32()?;
    let flags = block.u32()?;
    let mut out = Outline {
        invert: flags & 1 != 0,
        disabled: flags & 4 != 0,
        ..Outline::default()
    };
    // Records of twenty-six bytes each: what kind, then what it says.
    while block.left() >= 26 {
        let mut rec = block.part(26)?;
        let kind = rec.u16()?;
        match kind {
            // A shape starts, of so many knots.
            0 | 3 => {
                let _knots = rec.u16()?;
                let how = rec.i16()?;
                out.shapes.push(Shape {
                    how,
                    knots: Vec::new(),
                });
            }
            1 | 2 | 4 | 5 => {
                let mut knot = [[0.0; 2]; 3];
                for p in &mut knot {
                    // Down, then across, in 2²⁴ths.
                    let y = f64::from(rec.i32()?) / 16_777_216.0;
                    let x = f64::from(rec.i32()?) / 16_777_216.0;
                    *p = [x, y];
                }
                if let Some(shape) = out.shapes.last_mut() {
                    shape.knots.push(knot);
                }
            }
            8 => out.all = rec.u16()? != 0,
            _ => {}
        }
    }
    Ok(out)
}

/// The colour of a layer that is one colour all over, from its `SoCo`
/// block: red, green and blue, or inks or a grey made into those.
pub(super) fn fill(key: &[u8; 4], data: &[u8]) -> Option<[u8; 3]> {
    if key != b"SoCo" {
        return None;
    }
    // A number of the block by its name, which its kind follows.
    let number = |name: &[u8; 4]| -> Option<f64> {
        let mut tag = name.to_vec();
        tag.extend(b"doub");
        let at = data.windows(8).position(|w| w == tag.as_slice())? + 8;
        let bytes: [u8; 8] = data.get(at..at + 8)?.try_into().ok()?;
        Some(f64::from_be_bytes(bytes))
    };
    let byte = |v: f64| v.clamp(0.0, 255.0).round() as u8;
    if let (Some(r), Some(g), Some(b)) = (number(b"Rd  "), number(b"Grn "), number(b"Bl  ")) {
        return Some([byte(r), byte(g), byte(b)]);
    }
    // Inks, in hundredths.
    if let (Some(c), Some(m), Some(y), Some(k)) = (
        number(b"Cyn "),
        number(b"Mgnt"),
        number(b"Ylw "),
        number(b"Blck"),
    ) {
        let left = |ink: f64| byte(255.0 * (1.0 - ink / 100.0) * (1.0 - k / 100.0));
        return Some([left(c), left(m), left(y)]);
    }
    let grey = byte(255.0 * (1.0 - number(b"Gry ")? / 100.0));
    Some([grey; 3])
}

/// How many rows and columns a pixel is tried at.
const FINE: usize = 8;

impl Outline {
    /// The box of an image of this `size` that the outline can show
    /// anything in: left, top, width and height.
    pub fn reach(&self, size: [u32; 2]) -> (i32, i32, usize, usize) {
        let (iw, ih) = (f64::from(size[0]), f64::from(size[1]));
        let whole = (0, 0, size[0] as usize, size[1] as usize);
        // Cut out of everything, or the other way round, it may show
        // anywhere.
        if self.all || self.invert {
            return whole;
        }
        let mut sides = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for p in self.shapes.iter().flat_map(|s| s.knots.iter().flatten()) {
            let (x, y) = (p[0] * iw, p[1] * ih);
            sides = [
                sides[0].min(x),
                sides[1].min(y),
                sides[2].max(x),
                sides[3].max(y),
            ];
        }
        if !sides.iter().all(|v| v.is_finite()) || sides[0] > sides[2] {
            return whole;
        }
        let l = sides[0].floor().clamp(0.0, iw);
        let t = sides[1].floor().clamp(0.0, ih);
        let r = sides[2].ceil().clamp(l, iw);
        let b = sides[3].ceil().clamp(t, ih);
        (l as i32, t as i32, (r - l) as usize, (b - t) as usize)
    }

    /// How much shows in each pixel of the box at `(left, top)`, `w` by `h`,
    /// of an image `width` by `height`: 0 to 255, rows from the top.
    pub fn drawn(&self, left: i32, top: i32, w: usize, h: usize, size: [u32; 2]) -> Vec<u8> {
        // Each shape as straight pieces, in pixels of the image.
        let (iw, ih) = (f64::from(size[0]), f64::from(size[1]));
        let shapes: Vec<(i16, Vec<[[f64; 2]; 2]>)> = self
            .shapes
            .iter()
            .map(|s| {
                let mut pieces = Vec::new();
                let n = s.knots.len();
                for i in 0..n {
                    let (a, b) = (&s.knots[i], &s.knots[(i + 1) % n]);
                    let p = [a[1], a[2], b[0], b[1]].map(|q| [q[0] * iw, q[1] * ih]);
                    let span = (0..3)
                        .map(|k| (p[k + 1][0] - p[k][0]).hypot(p[k + 1][1] - p[k][1]))
                        .sum::<f64>();
                    let steps = ((span / 2.0).ceil() as usize).clamp(1, 256);
                    let at = |t: f64| {
                        let u = 1.0 - t;
                        let mix = |k: usize| {
                            u * u * u * p[0][k]
                                + 3.0 * u * u * t * p[1][k]
                                + 3.0 * u * t * t * p[2][k]
                                + t * t * t * p[3][k]
                        };
                        [mix(0), mix(1)]
                    };
                    let mut from = p[0];
                    for k in 1..=steps {
                        let to = if k == steps {
                            p[3]
                        } else {
                            at(k as f64 / steps as f64)
                        };
                        pieces.push([from, to]);
                        from = to;
                    }
                }
                (s.how, pieces)
            })
            .collect();
        let mut out = vec![0u8; w * h];
        let fine = FINE as f64;
        let mut row = vec![0u64; w];
        let mut one = vec![0u64; w];
        let mut cuts: Vec<f64> = Vec::new();
        for y in 0..h {
            let start = if self.all { u64::MAX } else { 0 };
            row.fill(start);
            for (how, pieces) in &shapes {
                one.fill(0);
                for sy in 0..FINE {
                    let at = f64::from(top) + y as f64 + (sy as f64 + 0.5) / fine;
                    cuts.clear();
                    for [a, b] in pieces {
                        if (a[1] <= at) != (b[1] <= at) {
                            cuts.push(a[0] + (at - a[1]) / (b[1] - a[1]) * (b[0] - a[0]));
                        }
                    }
                    cuts.sort_by(f64::total_cmp);
                    // Inside from each odd cut to the next.
                    for pair in cuts.as_chunks::<2>().0 {
                        // The tries whose middles lie between the two.
                        let from = ((pair[0] - f64::from(left)) * fine - 0.5).ceil().max(0.0);
                        let to = ((pair[1] - f64::from(left)) * fine - 0.5).ceil();
                        let to = to.min((w * FINE) as f64);
                        let (from, to) = (from as usize, to.max(0.0) as usize);
                        for s in from..to {
                            one[s / FINE] |= 1u64 << (sy * FINE + s % FINE);
                        }
                    }
                }
                for (all, this) in row.iter_mut().zip(&one) {
                    *all = match how {
                        0 => *all ^ this,
                        2 => *all & !this,
                        3 => *all & this,
                        _ => *all | this,
                    };
                }
            }
            for (x, bits) in row.iter().enumerate() {
                let shown = (bits.count_ones() * 255 + 32) / 64;
                out[y * w + x] = if self.invert {
                    255 - shown as u8
                } else {
                    shown as u8
                };
            }
        }
        out
    }
}

/// What an adjustment does to a colour, where that is known: a table for
/// each of red, green and blue, and what the three are first made into.
pub(super) enum Change {
    /// Each channel by its own table.
    Tables(Box<[[u8; 256]; 3]>),
    /// Black or white by how bright it is: from this brightness up, white.
    Threshold(u16),
}

impl Change {
    pub fn of(&self, p: [u8; 3]) -> [u8; 3] {
        match self {
            Change::Tables(t) => [
                t[0][usize::from(p[0])],
                t[1][usize::from(p[1])],
                t[2][usize::from(p[2])],
            ],
            Change::Threshold(level) => {
                // As bright as it looks: green most, blue least.
                let bright =
                    (u32::from(p[0]) * 77 + u32::from(p[1]) * 151 + u32::from(p[2]) * 28 + 128)
                        >> 8;
                if bright >= u32::from(*level) {
                    [255; 3]
                } else {
                    [0; 3]
                }
            }
        }
    }
}

fn same() -> [u8; 256] {
    std::array::from_fn(|i| i as u8)
}

/// The change an adjustment block makes, if it is one of those that are
/// worked out: invert, threshold, posterize, levels and curves.
pub(super) fn change(key: &[u8; 4], data: &[u8]) -> Option<Change> {
    let mut r = Reader { data, at: 0 };
    match key {
        b"nvrt" => {
            let t: [u8; 256] = std::array::from_fn(|i| 255 - i as u8);
            Some(Change::Tables(Box::new([t; 3])))
        }
        b"thrs" => Some(Change::Threshold(r.u16().ok()?)),
        b"post" => {
            let levels = u32::from(r.u16().ok()?).clamp(2, 255);
            let t: [u8; 256] = std::array::from_fn(|i| {
                let step = i as u32 * levels / 256;
                ((step * 255 + (levels - 1) / 2) / (levels - 1)) as u8
            });
            Some(Change::Tables(Box::new([t; 3])))
        }
        b"levl" => {
            if r.u16().ok()? != 2 {
                return None;
            }
            // All three together first, then red, green and blue.
            let mut records = [[0u16; 5]; 4];
            for rec in &mut records {
                for v in rec.iter_mut() {
                    *v = r.u16().ok()?;
                }
            }
            let table = |rec: &[u16; 5]| -> [u8; 256] {
                let [lo, hi, out_lo, out_hi, gamma] = rec.map(f32::from);
                let gamma = (gamma / 100.0).clamp(0.1, 9.99);
                std::array::from_fn(|i| {
                    let x = ((i as f32 - lo) / (hi - lo).max(1.0)).clamp(0.0, 1.0);
                    let x = x.powf(1.0 / gamma);
                    (out_lo + x * (out_hi - out_lo)).clamp(0.0, 255.0).round() as u8
                })
            };
            let all = table(&records[0]);
            let mut tables = [same(); 3];
            for (c, t) in tables.iter_mut().enumerate() {
                let own = table(&records[c + 1]);
                *t = std::array::from_fn(|i| all[usize::from(own[i])]);
            }
            Some(Change::Tables(Box::new(tables)))
        }
        b"curv" => {
            let mapped = r.u8().ok()? != 0;
            let version = r.u16().ok()?;
            let which = r.u32().ok()?;
            // The channels that have a curve: a bit each, or just how many.
            let channels: Vec<usize> = match version {
                1 => (0..32).filter(|b| which & (1 << b) != 0).collect(),
                4 => (0..which.min(32) as usize).collect(),
                _ => return None,
            };
            let mut curves = [same(); 4];
            for c in channels {
                let table: [u8; 256] = if mapped {
                    let t = r.take(256).ok()?;
                    std::array::from_fn(|i| t[i])
                } else {
                    let count = usize::from(r.u16().ok()?);
                    let mut points = Vec::with_capacity(count);
                    for _ in 0..count {
                        // What comes out, then what goes in.
                        let out = f32::from(r.u16().ok()?);
                        let into = f32::from(r.u16().ok()?);
                        points.push((into, out));
                    }
                    through(&points)?
                };
                if c < 4 {
                    curves[c] = table;
                }
            }
            // All three together is the first; it is applied last.
            let mut tables = [same(); 3];
            for (c, t) in tables.iter_mut().enumerate() {
                *t = std::array::from_fn(|i| curves[0][usize::from(curves[c + 1][i])]);
            }
            Some(Change::Tables(Box::new(tables)))
        }
        _ => None,
    }
}

/// A smooth curve through points, as a table: a spline that bends no more
/// than it must, level past its ends.
fn through(points: &[(f32, f32)]) -> Option<[u8; 256]> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    p.dedup_by(|a, b| a.0 == b.0);
    let n = p.len();
    if n < 2 {
        return None;
    }
    // The bend at each point, none at the ends.
    let mut bend = vec![0.0f32; n];
    let mut u = vec![0.0f32; n];
    for i in 1..n - 1 {
        let sig = (p[i].0 - p[i - 1].0) / (p[i + 1].0 - p[i - 1].0);
        let q = sig * bend[i - 1] + 2.0;
        bend[i] = (sig - 1.0) / q;
        let slope = (p[i + 1].1 - p[i].1) / (p[i + 1].0 - p[i].0)
            - (p[i].1 - p[i - 1].1) / (p[i].0 - p[i - 1].0);
        u[i] = (6.0 * slope / (p[i + 1].0 - p[i - 1].0) - sig * u[i - 1]) / q;
    }
    for i in (0..n - 1).rev() {
        bend[i] = bend[i] * bend[i + 1] + u[i];
    }
    Some(std::array::from_fn(|x| {
        let x = x as f32;
        if x <= p[0].0 {
            return p[0].1.clamp(0.0, 255.0).round() as u8;
        }
        if x >= p[n - 1].0 {
            return p[n - 1].1.clamp(0.0, 255.0).round() as u8;
        }
        let k = p.iter().rposition(|q| q.0 <= x).unwrap_or(0).min(n - 2);
        let h = p[k + 1].0 - p[k].0;
        let (a, b) = ((p[k + 1].0 - x) / h, (x - p[k].0) / h);
        let y = a * p[k].1
            + b * p[k + 1].1
            + ((a * a * a - a) * bend[k] + (b * b * b - b) * bend[k + 1]) * h * h / 6.0;
        y.clamp(0.0, 255.0).round() as u8
    }))
}

/// The blocks that make a layer an adjustment or a fill and not a picture.
pub(super) const ADJUSTMENTS: [(&[u8; 4], &str); 20] = [
    (b"brit", "brightness and contrast"),
    (b"levl", "levels"),
    (b"curv", "curves"),
    (b"expA", "exposure"),
    (b"vibA", "vibrance"),
    (b"hue ", "hue and saturation"),
    (b"hue2", "hue and saturation"),
    (b"blnc", "colour balance"),
    (b"blwh", "black and white"),
    (b"phfl", "photo filter"),
    (b"mixr", "channel mixer"),
    (b"clrL", "colour lookup"),
    (b"nvrt", "invert"),
    (b"post", "posterize"),
    (b"thrs", "threshold"),
    (b"grdm", "gradient map"),
    (b"selc", "selective colour"),
    (b"SoCo", "solid colour"),
    (b"GdFl", "gradient fill"),
    (b"PtFl", "pattern fill"),
];

//! Shadings (§8.7.4.5): function-based, axial and radial ones evaluated
//! for each pixel (their colours along `t` looked up in a table), and
//! triangle meshes (free-form and lattice) filled by interpolating their
//! corners' colours. Coons and tensor patches are drawn as their corners'
//! quadrilaterals.

use crate::color::{space, Function, Space};
use crate::document::Document;
use crate::object::{Dict, Obj};
use crate::raster::{self, Matrix};

/// A mesh triangle: three corners, each a point and its colour.
pub type Triangle = [(f64, f64, [u8; 3]); 3];

pub struct Shading {
    kind: Kind,
    pub space: Space,
    pub background: Option<[u8; 3]>,
    /// The shading's own box (its space), where it has one.
    pub bbox: Option<[f64; 4]>,
}

enum Kind {
    Func {
        domain: [f64; 4],
        matrix: Matrix,
        f: Function,
    },
    Axial {
        c: [f64; 4],
        extend: [bool; 2],
        lut: Vec<[u8; 3]>,
    },
    Radial {
        c: [f64; 6],
        extend: [bool; 2],
        lut: Vec<[u8; 3]>,
    },
    /// Triangles: their corners and the corners' colours.
    Mesh(Vec<Triangle>),
}

const LUT: usize = 1024;

fn color_of(space: &Space, f: Option<&Function>, input: &[f64]) -> [u8; 3] {
    match f {
        Some(f) => space.rgb(&f.eval(input)),
        None => space.rgb(input),
    }
}

impl Shading {
    pub fn load(doc: &Document, o: &Obj, named: &dyn Fn(&str) -> Option<Obj>) -> Option<Shading> {
        let o = doc.resolve(o);
        let d = o.as_dict()?.clone();
        let sp = space(doc, &doc.get(&d, "ColorSpace"), named, 0);
        let f = d
            .get("Function")
            .and_then(|f| crate::color::function(doc, f));
        let nums = |k: &str| doc.numbers(&doc.get(&d, k));
        let background = Some(nums("Background"))
            .filter(|b| b.len() >= sp.n() && !b.is_empty())
            .map(|b| sp.rgb(&b));
        let bbox = Some(nums("BBox")).filter(|b| b.len() == 4).map(|b| {
            [
                b[0].min(b[2]),
                b[1].min(b[3]),
                b[0].max(b[2]),
                b[1].max(b[3]),
            ]
        });
        let ext = match doc.get(&d, "Extend") {
            Obj::Array(a) => [
                a.first().and_then(Obj::as_bool).unwrap_or(false),
                a.get(1).and_then(Obj::as_bool).unwrap_or(false),
            ],
            _ => [false, false],
        };
        let dom = nums("Domain");
        let t = if dom.len() >= 2 {
            [dom[0], dom[1]]
        } else {
            [0.0, 1.0]
        };
        let lut = |f: &Option<Function>| -> Vec<[u8; 3]> {
            (0..LUT)
                .map(|i| {
                    color_of(
                        &sp,
                        f.as_ref(),
                        &[t[0] + (t[1] - t[0]) * i as f64 / (LUT - 1) as f64],
                    )
                })
                .collect()
        };
        let kind = match doc.get(&d, "ShadingType").as_i64()? {
            1 => {
                let m = nums("Matrix");
                Kind::Func {
                    domain: if dom.len() >= 4 {
                        [dom[0], dom[1], dom[2], dom[3]]
                    } else {
                        [0.0, 1.0, 0.0, 1.0]
                    },
                    matrix: if m.len() == 6 {
                        [m[0], m[1], m[2], m[3], m[4], m[5]]
                    } else {
                        raster::IDENTITY
                    },
                    f: f?,
                }
            }
            2 => {
                let c = nums("Coords");
                (c.len() >= 4).then_some(())?;
                Kind::Axial {
                    c: [c[0], c[1], c[2], c[3]],
                    extend: ext,
                    lut: lut(&f),
                }
            }
            3 => {
                let c = nums("Coords");
                (c.len() >= 6).then_some(())?;
                Kind::Radial {
                    c: [c[0], c[1], c[2], c[3], c[4], c[5]],
                    extend: ext,
                    lut: lut(&f),
                }
            }
            4..=7 => {
                let Obj::Stream(s) = &o else { return None };
                Kind::Mesh(mesh(doc, &d, &doc.stream_bytes(s), &sp, f.as_ref())?)
            }
            _ => return None,
        };
        Some(Shading {
            kind,
            space: sp,
            background,
            bbox,
        })
    }

    /// The colour at a point of the shading's space; `None` outside it.
    pub fn at(&self, x: f64, y: f64) -> Option<[u8; 3]> {
        let pick = |lut: &[[u8; 3]], s: f64| {
            lut[((s.clamp(0.0, 1.0)) * (LUT - 1) as f64).round() as usize]
        };
        match &self.kind {
            Kind::Func { domain, matrix, f } => {
                let inv = raster::invert(matrix)?;
                let (u, v) = raster::apply(&inv, x, y);
                if u < domain[0] || u > domain[1] || v < domain[2] || v > domain[3] {
                    return None;
                }
                Some(self.space.rgb(&f.eval(&[u, v])))
            }
            Kind::Axial { c, extend, lut, .. } => {
                let (dx, dy) = (c[2] - c[0], c[3] - c[1]);
                let len = dx * dx + dy * dy;
                let s = if len == 0.0 {
                    0.0
                } else {
                    ((x - c[0]) * dx + (y - c[1]) * dy) / len
                };
                if (s < 0.0 && !extend[0]) || (s > 1.0 && !extend[1]) {
                    return None;
                }
                Some(pick(lut, s))
            }
            Kind::Radial { c, extend, lut, .. } => {
                let (x0, y0, r0, x1, y1, r1) = (c[0], c[1], c[2], c[3], c[4], c[5]);
                // the largest s with a circle of it through the point, r(s) ≥ 0
                let (cdx, cdy, dr) = (x1 - x0, y1 - y0, r1 - r0);
                let (pdx, pdy) = (x - x0, y - y0);
                let a = cdx * cdx + cdy * cdy - dr * dr;
                let b = pdx * cdx + pdy * cdy + r0 * dr;
                let cc = pdx * pdx + pdy * pdy - r0 * r0;
                let roots: Vec<f64> = if a.abs() < 1e-9 {
                    if b.abs() < 1e-12 {
                        vec![]
                    } else {
                        vec![cc / (2.0 * b)]
                    }
                } else {
                    let disc = b * b - a * cc;
                    if disc < 0.0 {
                        vec![]
                    } else {
                        let sq = disc.sqrt();
                        vec![(b + sq) / a, (b - sq) / a]
                    }
                };
                let mut best: Option<f64> = None;
                for s in roots {
                    if r0 + s * dr < 0.0 {
                        continue;
                    }
                    let ok = (0.0..=1.0).contains(&s)
                        || (s < 0.0 && extend[0])
                        || (s > 1.0 && extend[1]);
                    if ok && best.is_none_or(|b| s > b) {
                        best = Some(s);
                    }
                }
                best.map(|s| pick(lut, s))
            }
            Kind::Mesh(_) => None,
        }
    }

    /// A mesh's triangles, where it's one.
    pub fn triangles(&self) -> Option<&[Triangle]> {
        match &self.kind {
            Kind::Mesh(t) => Some(t),
            _ => None,
        }
    }
}

struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: u32) -> Option<u64> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = v << 1 | ((byte >> (7 - self.at % 8)) & 1) as u64;
            self.at += 1;
        }
        Some(v)
    }

    fn align(&mut self) {
        self.at = self.at.div_ceil(8) * 8;
    }
}

fn mesh(
    doc: &Document,
    d: &Dict,
    data: &[u8],
    sp: &Space,
    f: Option<&Function>,
) -> Option<Vec<Triangle>> {
    let kind = doc.get(d, "ShadingType").as_i64()?;
    let bpc = doc
        .get(d, "BitsPerCoordinate")
        .as_i64()
        .unwrap_or(16)
        .clamp(1, 32) as u32;
    let bpcomp = doc
        .get(d, "BitsPerComponent")
        .as_i64()
        .unwrap_or(8)
        .clamp(1, 16) as u32;
    let bpf = doc.get(d, "BitsPerFlag").as_i64().unwrap_or(8).clamp(1, 8) as u32;
    let decode = doc.numbers(&doc.get(d, "Decode"));
    let ncomp = if f.is_some() { 1 } else { sp.n() };
    if decode.len() < 4 + 2 * ncomp {
        return None;
    }
    let mut bits = Bits { b: data, at: 0 };
    let scale = |v: u64, bits_n: u32, lo: f64, hi: f64| {
        lo + v as f64 * (hi - lo) / (((1u64 << bits_n) - 1) as f64)
    };
    let vertex = |bits: &mut Bits, with_color: bool| -> Option<(f64, f64, [u8; 3])> {
        let x = scale(bits.read(bpc)?, bpc, decode[0], decode[1]);
        let y = scale(bits.read(bpc)?, bpc, decode[2], decode[3]);
        let mut c = Vec::with_capacity(ncomp);
        if with_color {
            for k in 0..ncomp {
                c.push(scale(
                    bits.read(bpcomp)?,
                    bpcomp,
                    decode[4 + 2 * k],
                    decode[5 + 2 * k],
                ));
            }
        }
        Some((
            x,
            y,
            if with_color {
                color_of(sp, f, &c)
            } else {
                [0; 3]
            },
        ))
    };
    let mut out: Vec<Triangle> = Vec::new();
    match kind {
        4 => {
            // a new triangle (flag 0), or one sharing the last's edge bc (1) or ac (2)
            let mut last: Option<Triangle> = None;
            while out.len() < 500_000 {
                let Some(flag) = bits.read(bpf) else { break };
                let Some(v) = vertex(&mut bits, true) else {
                    break;
                };
                bits.align();
                let t = match (flag, last) {
                    (1, Some(l)) => [l[1], l[2], v],
                    (2, Some(l)) => [l[0], l[2], v],
                    _ => {
                        let Some(v2) = bits.read(bpf).and_then(|_| vertex(&mut bits, true)) else {
                            break;
                        };
                        bits.align();
                        let Some(v3) = bits.read(bpf).and_then(|_| vertex(&mut bits, true)) else {
                            break;
                        };
                        bits.align();
                        [v, v2, v3]
                    }
                };
                out.push(t);
                last = Some(t);
            }
        }
        5 => {
            let per = doc.get(d, "VerticesPerRow").as_i64().unwrap_or(2).max(2) as usize;
            let mut rows: Vec<Vec<(f64, f64, [u8; 3])>> = Vec::new();
            'r: loop {
                let mut row = Vec::with_capacity(per);
                for _ in 0..per {
                    match vertex(&mut bits, true) {
                        Some(v) => row.push(v),
                        None => break 'r,
                    }
                }
                rows.push(row);
                if rows.len() > 10_000 {
                    break;
                }
            }
            for w in rows.windows(2) {
                for i in 0..per - 1 {
                    out.push([w[0][i], w[0][i + 1], w[1][i]]);
                    out.push([w[0][i + 1], w[1][i + 1], w[1][i]]);
                }
            }
        }
        _ => {
            // patches: their four corners, as two triangles (the colours at the corners)
            let n = if kind == 6 { 12 } else { 16 };
            let mut prev: Option<Vec<(f64, f64)>> = None;
            let mut prev_c: Option<Vec<[u8; 3]>> = None;
            while out.len() < 500_000 {
                let Some(flag) = bits.read(bpf) else { break };
                let (np, nc) = if flag == 0 { (n, 4) } else { (n - 4, 2) };
                let mut pts = Vec::with_capacity(n);
                for _ in 0..np {
                    let (Some(x), Some(y)) = (bits.read(bpc), bits.read(bpc)) else {
                        break;
                    };
                    pts.push((
                        scale(x, bpc, decode[0], decode[1]),
                        scale(y, bpc, decode[2], decode[3]),
                    ));
                }
                let mut cols = Vec::with_capacity(4);
                for _ in 0..nc {
                    let mut c = Vec::with_capacity(ncomp);
                    for k in 0..ncomp {
                        c.push(scale(
                            bits.read(bpcomp).unwrap_or(0),
                            bpcomp,
                            decode[4 + 2 * k],
                            decode[5 + 2 * k],
                        ));
                    }
                    cols.push(color_of(sp, f, &c));
                }
                bits.align();
                if pts.len() < np {
                    break;
                }
                let (pts, cols) = if flag == 0 {
                    (pts, cols)
                } else {
                    let (Some(pp), Some(pc)) = (&prev, &prev_c) else {
                        break;
                    };
                    // the edge shared: the previous patch's, by the flag
                    let (e, ec): (Vec<(f64, f64)>, [[u8; 3]; 2]) = match flag {
                        1 => (pp[3..7].to_vec(), [pc[1], pc[2]]),
                        2 => (pp[6..10].to_vec(), [pc[2], pc[3]]),
                        _ => (vec![pp[9], pp[10], pp[11], pp[0]], [pc[3], pc[0]]),
                    };
                    let mut all = e;
                    all.extend(pts);
                    (all, vec![ec[0], ec[1], cols[0], cols[1]])
                };
                if pts.len() >= 12 && cols.len() >= 4 {
                    let corner = |i: usize, c: [u8; 3]| (pts[i].0, pts[i].1, c);
                    let (p0, p1, p2, p3) = (
                        corner(0, cols[0]),
                        corner(3, cols[1]),
                        corner(6, cols[2]),
                        corner(9, cols[3]),
                    );
                    out.push([p0, p1, p2]);
                    out.push([p0, p2, p3]);
                }
                prev = Some(pts);
                prev_c = Some(cols);
            }
        }
    }
    Some(out)
}

/// Gouraud: a triangle's colour at a point (its corners' weighted), or
/// `None` outside it.
pub fn in_triangle(t: &Triangle, x: f64, y: f64) -> Option<[u8; 3]> {
    let (a, b, c) = (t[0], t[1], t[2]);
    let det = (b.1 - c.1) * (a.0 - c.0) + (c.0 - b.0) * (a.1 - c.1);
    if det.abs() < 1e-12 {
        return None;
    }
    let l1 = ((b.1 - c.1) * (x - c.0) + (c.0 - b.0) * (y - c.1)) / det;
    let l2 = ((c.1 - a.1) * (x - c.0) + (a.0 - c.0) * (y - c.1)) / det;
    let l3 = 1.0 - l1 - l2;
    let e = -1e-6;
    if l1 < e || l2 < e || l3 < e {
        return None;
    }
    let mut o = [0u8; 3];
    for k in 0..3 {
        o[k] =
            (a.2[k] as f64 * l1 + b.2[k] as f64 * l2 + c.2[k] as f64 * l3).clamp(0.0, 255.0) as u8;
    }
    Some(o)
}

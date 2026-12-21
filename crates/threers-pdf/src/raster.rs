//! Paths drawn into pixels: flattened, filled anti-aliased by the non-zero
//! or even-odd rule into a coverage mask, clipped, and painted; strokes
//! turned into the polygons that fill them (joins, caps, dashes).

use std::sync::Arc;

/// An affine matrix `[a b c d e f]`: `x' = a x + c y + e`, `y' = b x + d y + f`.
pub type Matrix = [f64; 6];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `m` then `n`.
pub fn mul(m: &Matrix, n: &Matrix) -> Matrix {
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
        m[4] * n[0] + m[5] * n[2] + n[4],
        m[4] * n[1] + m[5] * n[3] + n[5],
    ]
}

pub fn invert(m: &Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

pub fn apply(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// How much `m` scales lengths (its larger singular value, about).
pub fn scale_of(m: &Matrix) -> f64 {
    let sx = (m[0] * m[0] + m[1] * m[1]).sqrt();
    let sy = (m[2] * m[2] + m[3] * m[3]).sqrt();
    sx.max(sy)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

/// A path's pieces, as built.
#[derive(Clone, Debug, Default)]
pub struct Path {
    pub segs: Vec<Seg>,
}

impl Path {
    pub fn transformed(&self, m: &Matrix) -> Path {
        let t = |x, y| apply(m, x, y);
        Path {
            segs: self
                .segs
                .iter()
                .map(|s| match *s {
                    Seg::Move(x, y) => {
                        let p = t(x, y);
                        Seg::Move(p.0, p.1)
                    }
                    Seg::Line(x, y) => {
                        let p = t(x, y);
                        Seg::Line(p.0, p.1)
                    }
                    Seg::Cubic(a, b, c, d, e, f) => {
                        let (p, q, r) = (t(a, b), t(c, d), t(e, f));
                        Seg::Cubic(p.0, p.1, q.0, q.1, r.0, r.1)
                    }
                    Seg::Close => Seg::Close,
                })
                .collect(),
        }
    }

    /// Polylines, curves cut `tol` from the curve at most; each with
    /// whether it was closed.
    pub fn flatten(&self, tol: f64) -> Vec<(Vec<(f64, f64)>, bool)> {
        let mut out: Vec<(Vec<(f64, f64)>, bool)> = Vec::new();
        let mut cur: Vec<(f64, f64)> = Vec::new();
        let mut at = (0.0, 0.0);
        let mut start = (0.0, 0.0);
        let flush =
            |cur: &mut Vec<(f64, f64)>, out: &mut Vec<(Vec<(f64, f64)>, bool)>, closed: bool| {
                if !cur.is_empty() {
                    out.push((std::mem::take(cur), closed));
                }
            };
        for s in &self.segs {
            match *s {
                Seg::Move(x, y) => {
                    flush(&mut cur, &mut out, false);
                    at = (x, y);
                    start = at;
                    cur.push(at);
                }
                Seg::Line(x, y) => {
                    if cur.is_empty() {
                        cur.push(at);
                    }
                    at = (x, y);
                    cur.push(at);
                }
                Seg::Cubic(x1, y1, x2, y2, x3, y3) => {
                    if cur.is_empty() {
                        cur.push(at);
                    }
                    let (x0, y0) = at;
                    let d = ((x1 - x0).abs()
                        + (y1 - y0).abs()
                        + (x2 - x1).abs()
                        + (y2 - y1).abs()
                        + (x3 - x2).abs()
                        + (y3 - y2).abs())
                    .max(0.0);
                    let n = ((d / tol.max(1e-6)).sqrt() * 0.6).ceil().clamp(1.0, 256.0) as usize;
                    for i in 1..=n {
                        let t = i as f64 / n as f64;
                        let u = 1.0 - t;
                        let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        cur.push((
                            a * x0 + b * x1 + c * x2 + e * x3,
                            a * y0 + b * y1 + c * y2 + e * y3,
                        ));
                    }
                    at = (x3, y3);
                }
                Seg::Close => {
                    if !cur.is_empty() {
                        flush(&mut cur, &mut out, true);
                    }
                    at = start;
                    cur.push(at);
                }
            }
        }
        // (a lone point after a close isn't a subpath)
        if cur.len() > 1 {
            flush(&mut cur, &mut out, false);
        }
        out
    }
}

/// A rectangle of pixels: `x0..x1`, `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Bounds {
    pub fn intersect(&self, o: &Bounds) -> Bounds {
        Bounds {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn of(pts: impl Iterator<Item = (f64, f64)>) -> Bounds {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for (x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        if x0 > x1 {
            return Bounds {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            };
        }
        let c = |v: f64| v.clamp(-1e7, 1e7);
        Bounds {
            x0: c(x0).floor() as i32,
            y0: c(y0).floor() as i32,
            x1: c(x1).ceil() as i32 + 1,
            y1: c(y1).ceil() as i32 + 1,
        }
    }
}

/// Coverage, 0–255, over `bounds`.
#[derive(Clone, Debug)]
pub struct Mask {
    pub bounds: Bounds,
    pub alpha: Vec<u8>,
}

impl Mask {
    pub fn at(&self, x: i32, y: i32) -> u8 {
        let b = &self.bounds;
        if x < b.x0 || y < b.y0 || x >= b.x1 || y >= b.y1 {
            return 0;
        }
        self.alpha[((y - b.y0) * (b.x1 - b.x0) + (x - b.x0)) as usize]
    }
}

/// What a clip leaves: a rectangle, and within it a mask where it isn't one.
#[derive(Clone, Debug)]
pub struct Clip {
    pub bounds: Bounds,
    pub mask: Option<Arc<Mask>>,
}

/// Polygons filled into coverage over `area` (empty where they miss it).
pub fn coverage(polys: &[Vec<(f64, f64)>], even_odd: bool, area: Bounds) -> Mask {
    let b = Bounds::of(polys.iter().flatten().copied()).intersect(&area);
    if b.is_empty() {
        return Mask {
            bounds: Bounds {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            },
            alpha: Vec::new(),
        };
    }
    let (w, h) = ((b.x1 - b.x0) as usize, (b.y1 - b.y0) as usize);
    let alpha = if even_odd {
        even_odd_fill(polys, b, w, h)
    } else {
        non_zero_fill(polys, b, w, h)
    };
    Mask { bounds: b, alpha }
}

/// Signed area accumulated (exact anti-aliasing), as fonts are filled.
fn non_zero_fill(polys: &[Vec<(f64, f64)>], b: Bounds, w: usize, h: usize) -> Vec<u8> {
    let contours: Vec<Vec<(f32, f32)>> = polys
        .iter()
        .filter(|p| p.len() > 2)
        .map(|p| p.iter().map(|&(x, y)| (x as f32, y as f32)).collect())
        .collect();
    let mut acc = Vec::new();
    threers_font::raster::accumulate(&contours, b.x0 as f32, b.y0 as f32, w, h, &mut acc);
    let mut alpha = vec![0u8; w * h];
    for (row, out) in alpha.chunks_exact_mut(w).enumerate() {
        let mut sum = 0.0f32;
        for (col, a) in out.iter_mut().enumerate() {
            sum += acc[row * (w + 2) + col];
            *a = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
        }
    }
    alpha
}

/// Crossings on sub-scanlines, each span's ends covered in part.
fn even_odd_fill(polys: &[Vec<(f64, f64)>], b: Bounds, w: usize, h: usize) -> Vec<u8> {
    const SUB: usize = 5;
    let mut edges: Vec<(f64, f64, f64, f64)> = Vec::new();
    for p in polys.iter().filter(|p| p.len() > 2) {
        for i in 0..p.len() {
            let (a, c) = (p[i], p[(i + 1) % p.len()]);
            if a.1 != c.1 {
                let (a, c) = if a.1 < c.1 { (a, c) } else { (c, a) };
                edges.push((
                    a.0 - b.x0 as f64,
                    a.1 - b.y0 as f64,
                    c.0 - b.x0 as f64,
                    c.1 - b.y0 as f64,
                ));
            }
        }
    }
    edges.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut cov = vec![0.0f32; w + 1];
    let mut alpha = vec![0u8; w * h];
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut xs: Vec<f64> = Vec::new();
    for row in 0..h {
        cov.iter_mut().for_each(|c| *c = 0.0);
        for s in 0..SUB {
            let y = row as f64 + (s as f64 + 0.5) / SUB as f64;
            while next < edges.len() && edges[next].1 <= y {
                active.push(next);
                next += 1;
            }
            active.retain(|&e| edges[e].3 > y);
            xs.clear();
            for &e in &active {
                let (x0, y0, x1, y1) = edges[e];
                if y >= y0 {
                    xs.push(x0 + (y - y0) * (x1 - x0) / (y1 - y0));
                }
            }
            xs.sort_by(f64::total_cmp);
            for pair in xs.as_chunks::<2>().0 {
                span(
                    &mut cov,
                    pair[0].clamp(0.0, w as f64),
                    pair[1].clamp(0.0, w as f64),
                    1.0 / SUB as f32,
                );
            }
        }
        for (x, a) in alpha[row * w..(row + 1) * w].iter_mut().enumerate() {
            *a = (cov[x].min(1.0) * 255.0 + 0.5) as u8;
        }
    }
    alpha
}

fn span(cov: &mut [f32], xa: f64, xb: f64, k: f32) {
    if xb <= xa {
        return;
    }
    let (ia, ib) = (xa.floor() as usize, xb.floor() as usize);
    if ia == ib {
        if ia < cov.len() {
            cov[ia] += (xb - xa) as f32 * k;
        }
        return;
    }
    cov[ia] += (ia as f64 + 1.0 - xa) as f32 * k;
    let n = cov.len();
    for c in &mut cov[ia + 1..ib.min(n)] {
        *c += k;
    }
    if ib < cov.len() {
        cov[ib] += (xb - ib as f64) as f32 * k;
    }
}

/// How lines end and meet (§8.4.3).
#[derive(Clone, Debug)]
pub struct StrokeStyle {
    pub width: f64,
    pub cap: u8,
    pub join: u8,
    pub miter: f64,
    pub dash: Arc<Vec<f64>>,
    pub phase: f64,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        StrokeStyle {
            width: 1.0,
            cap: 0,
            join: 0,
            miter: 10.0,
            dash: Arc::new(Vec::new()),
            phase: 0.0,
        }
    }
}

/// Polylines cut by a dash pattern.
fn dashed(
    lines: Vec<(Vec<(f64, f64)>, bool)>,
    dash: &[f64],
    phase: f64,
) -> Vec<(Vec<(f64, f64)>, bool)> {
    let total: f64 = dash.iter().sum();
    if dash.is_empty() || total <= 0.0 || dash.iter().any(|d| *d < 0.0) {
        return lines;
    }
    let mut out = Vec::new();
    for (mut pts, closed) in lines {
        if closed && pts.len() > 1 && pts.first() != pts.last() {
            pts.push(pts[0]);
        }
        // where in the pattern the line starts
        let mut k = 0;
        let mut left = dash[0];
        let mut ph = phase.rem_euclid(total);
        while ph > 0.0 {
            if ph >= left {
                ph -= left;
                k = (k + 1) % dash.len();
                left = dash[k];
            } else {
                left -= ph;
                ph = 0.0;
            }
        }
        let mut on = k % 2 == 0;
        let mut cur: Vec<(f64, f64)> = if on { vec![pts[0]] } else { Vec::new() };
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
            let mut t = 0.0;
            while len - t > left {
                t += left;
                let p = (a.0 + (b.0 - a.0) * t / len, a.1 + (b.1 - a.1) * t / len);
                if on {
                    cur.push(p);
                    out.push((std::mem::take(&mut cur), false));
                } else {
                    cur = vec![p];
                }
                on = !on;
                k = (k + 1) % dash.len();
                left = dash[k];
                // (a pattern of zeros would never end)
                if out.len() > 200_000 {
                    return out;
                }
            }
            left -= len - t;
            if on {
                cur.push(b);
            }
        }
        if on && cur.len() > 1 {
            out.push((cur, false));
        }
    }
    out
}

fn oriented(mut p: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let area: f64 = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum();
    if area < 0.0 {
        p.reverse();
    }
    p
}

fn circle(c: (f64, f64), r: f64, tol: f64) -> Vec<(f64, f64)> {
    let n = ((std::f64::consts::PI
        / (1.0 - tol / r.max(tol * 2.0))
            .clamp(-1.0, 1.0)
            .acos()
            .max(0.05))
    .ceil() as usize)
        .clamp(8, 128);
    (0..n)
        .map(|i| {
            let a = i as f64 * std::f64::consts::TAU / n as f64;
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        })
        .collect()
}

/// The polygons a stroke of `lines` fills (each turned the same way, so
/// the non-zero rule unites them). In the lines' own space; `tol` there.
pub fn stroke_polys(
    lines: Vec<(Vec<(f64, f64)>, bool)>,
    s: &StrokeStyle,
    tol: f64,
) -> Vec<Vec<(f64, f64)>> {
    let lines = dashed(lines, &s.dash, s.phase);
    let hw = s.width / 2.0;
    let mut out = Vec::new();
    for (mut pts, closed) in lines {
        pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        if closed && pts.len() > 2 && pts.first() == pts.last() {
            pts.pop();
        }
        if pts.len() == 1 {
            // a dot: round or square caps draw it
            match s.cap {
                1 => out.push(oriented(circle(pts[0], hw, tol))),
                2 => {
                    let (x, y) = pts[0];
                    out.push(oriented(vec![
                        (x - hw, y - hw),
                        (x + hw, y - hw),
                        (x + hw, y + hw),
                        (x - hw, y + hw),
                    ]));
                }
                _ => {}
            }
            continue;
        }
        let n = pts.len();
        let segs = if closed { n } else { n - 1 };
        let dir = |i: usize| {
            let (a, b) = (pts[i % n], pts[(i + 1) % n]);
            let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2))
                .sqrt()
                .max(1e-12);
            ((b.0 - a.0) / l, (b.1 - a.1) / l)
        };
        for i in 0..segs {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let d = dir(i);
            let nrm = (-d.1 * hw, d.0 * hw);
            let (mut a, mut b) = (a, b);
            if !closed && s.cap == 2 {
                if i == 0 {
                    a = (a.0 - d.0 * hw, a.1 - d.1 * hw);
                }
                if i == segs - 1 {
                    b = (b.0 + d.0 * hw, b.1 + d.1 * hw);
                }
            }
            out.push(oriented(vec![
                (a.0 + nrm.0, a.1 + nrm.1),
                (b.0 + nrm.0, b.1 + nrm.1),
                (b.0 - nrm.0, b.1 - nrm.1),
                (a.0 - nrm.0, a.1 - nrm.1),
            ]));
        }
        // the joins
        let joints: Vec<usize> = if closed {
            (0..n).collect()
        } else {
            (1..n - 1).collect()
        };
        for j in joints {
            let p = pts[j];
            let (d0, d1) = (dir((j + n - 1) % n), dir(j));
            let cross = d0.0 * d1.1 - d0.1 * d1.0;
            if cross.abs() < 1e-9 && d0.0 * d1.0 + d0.1 * d1.1 > 0.0 {
                continue;
            }
            match s.join {
                1 => out.push(oriented(circle(p, hw, tol))),
                j_ => {
                    // the outer side's corners
                    let sgn = if cross > 0.0 { -1.0 } else { 1.0 };
                    let n0 = (-d0.1 * hw * sgn, d0.0 * hw * sgn);
                    let n1 = (-d1.1 * hw * sgn, d1.0 * hw * sgn);
                    let (a, b) = ((p.0 + n0.0, p.1 + n0.1), (p.0 + n1.0, p.1 + n1.1));
                    let cos = (d0.0 * d1.0 + d0.1 * d1.1).clamp(-1.0, 1.0);
                    let half = ((1.0 - cos) / 2.0).sqrt().max(1e-9);
                    let ratio = 1.0 / ((1.0 + cos) / 2.0).sqrt().max(1e-9);
                    if j_ == 0 && ratio <= s.miter && half > 1e-6 {
                        // the miter's tip: along the bisector
                        let bis = (n0.0 + n1.0, n0.1 + n1.1);
                        let bl = (bis.0 * bis.0 + bis.1 * bis.1).sqrt().max(1e-12);
                        let tip = (p.0 + bis.0 / bl * hw * ratio, p.1 + bis.1 / bl * hw * ratio);
                        out.push(oriented(vec![p, a, tip, b]));
                    } else {
                        out.push(oriented(vec![p, a, b]));
                    }
                }
            }
        }
        if !closed && s.cap == 1 {
            out.push(oriented(circle(pts[0], hw, tol)));
            out.push(oriented(circle(pts[n - 1], hw, tol)));
        }
    }
    out
}

/// What's painted: a colour, or a colour for each pixel (a shading, a
/// pattern's tile, an image).
pub enum Paint<'a> {
    Solid([u8; 3]),
    Each(&'a dyn Fn(i32, i32) -> Option<[u8; 4]>),
}

/// RGBA pixels, rows from the top, alpha premultiplied: a page's opaque
/// over white, a pattern's tile clear to begin with.
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// How what's painted mixes with what's there (§11.3.5).
    pub blend: Blend,
}

/// The blend modes (§11.3.5): separable, then not.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl Blend {
    pub fn named(n: &str) -> Blend {
        match n {
            "Multiply" => Blend::Multiply,
            "Screen" => Blend::Screen,
            "Overlay" => Blend::Overlay,
            "Darken" => Blend::Darken,
            "Lighten" => Blend::Lighten,
            "ColorDodge" => Blend::ColorDodge,
            "ColorBurn" => Blend::ColorBurn,
            "HardLight" => Blend::HardLight,
            "SoftLight" => Blend::SoftLight,
            "Difference" => Blend::Difference,
            "Exclusion" => Blend::Exclusion,
            "Hue" => Blend::Hue,
            "Saturation" => Blend::Saturation,
            "Color" => Blend::Color,
            "Luminosity" => Blend::Luminosity,
            _ => Blend::Normal,
        }
    }

    fn separable(self, b: f32, s: f32) -> f32 {
        let hard = |b: f32, s: f32| {
            if s <= 0.5 {
                b * 2.0 * s
            } else {
                let s2 = 2.0 * s - 1.0;
                b + s2 - b * s2
            }
        };
        match self {
            Blend::Multiply => b * s,
            Blend::Screen => b + s - b * s,
            Blend::Overlay => hard(s, b),
            Blend::Darken => b.min(s),
            Blend::Lighten => b.max(s),
            Blend::ColorDodge => {
                if b == 0.0 {
                    0.0
                } else if s >= 1.0 {
                    1.0
                } else {
                    (b / (1.0 - s)).min(1.0)
                }
            }
            Blend::ColorBurn => {
                if b >= 1.0 {
                    1.0
                } else if s <= 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - b) / s).min(1.0)
                }
            }
            Blend::HardLight => hard(b, s),
            Blend::SoftLight => {
                if s <= 0.5 {
                    b - (1.0 - 2.0 * s) * b * (1.0 - b)
                } else {
                    let d = if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    };
                    b + (2.0 * s - 1.0) * (d - b)
                }
            }
            Blend::Difference => (b - s).abs(),
            Blend::Exclusion => b + s - 2.0 * b * s,
            _ => s,
        }
    }

    /// The blended colour of backdrop `b` and source `s` (0–1 each).
    fn mix(self, b: [f32; 3], s: [f32; 3]) -> [f32; 3] {
        let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        let clip = |c: [f32; 3]| {
            let l = lum(c);
            let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            c.map(|v| {
                let mut v = v;
                if n < 0.0 {
                    v = l + (v - l) * l / (l - n);
                }
                if x > 1.0 {
                    v = l + (v - l) * (1.0 - l) / (x - l);
                }
                v
            })
        };
        let set_lum = |c: [f32; 3], l: f32| {
            let d = l - lum(c);
            clip(c.map(|v| v + d))
        };
        let sat = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let set_sat = |c: [f32; 3], s: f32| {
            let (mut idx, mut out) = ([0usize, 1, 2], [0.0f32; 3]);
            idx.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
            let (mn, md, mx) = (idx[0], idx[1], idx[2]);
            if c[mx] > c[mn] {
                out[md] = (c[md] - c[mn]) * s / (c[mx] - c[mn]);
                out[mx] = s;
            }
            out
        };
        match self {
            Blend::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
            Blend::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
            Blend::Color => set_lum(s, lum(b)),
            Blend::Luminosity => set_lum(b, lum(s)),
            m => [
                m.separable(b[0], s[0]),
                m.separable(b[1], s[1]),
                m.separable(b[2], s[2]),
            ],
        }
    }
}

impl Pixmap {
    pub fn new(width: u32, height: u32) -> Pixmap {
        Pixmap {
            width,
            height,
            data: vec![255; width as usize * height as usize * 4],
            blend: Blend::Normal,
        }
    }

    pub fn clear(width: u32, height: u32) -> Pixmap {
        Pixmap {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
            blend: Blend::Normal,
        }
    }

    pub fn bounds(&self) -> Bounds {
        Bounds {
            x0: 0,
            y0: 0,
            x1: self.width as i32,
            y1: self.height as i32,
        }
    }

    /// `mask` painted with `paint` at `alpha` (0–1), within `clip`.
    pub fn paint(&mut self, mask: &Mask, clip: &Clip, paint: &Paint, alpha: f32) {
        let b = mask
            .bounds
            .intersect(&clip.bounds)
            .intersect(&self.bounds());
        if b.is_empty() || alpha <= 0.0 {
            return;
        }
        let mw = (mask.bounds.x1 - mask.bounds.x0) as usize;
        let k = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
        for y in b.y0..b.y1 {
            let row = ((y - mask.bounds.y0) as usize) * mw;
            for x in b.x0..b.x1 {
                let mut a = mask.alpha[row + (x - mask.bounds.x0) as usize] as u32;
                if a == 0 {
                    continue;
                }
                if let Some(m) = &clip.mask {
                    a = a * m.at(x, y) as u32 / 255;
                    if a == 0 {
                        continue;
                    }
                }
                let (c, ca) = match paint {
                    Paint::Solid(c) => (*c, 255u32),
                    Paint::Each(f) => match f(x, y) {
                        Some(p) => ([p[0], p[1], p[2]], p[3] as u32),
                        None => continue,
                    },
                };
                let a = a * ca / 255 * k / 256;
                if a == 0 {
                    continue;
                }
                let i = (y as usize * self.width as usize + x as usize) * 4;
                let d = &mut self.data[i..i + 4];
                // blended with what's there, as much as it's there
                let c = if self.blend != Blend::Normal && d[3] > 0 {
                    let ab = d[3] as f32 / 255.0;
                    let b = [0, 1, 2].map(|k| (d[k] as f32 / 255.0 / ab).min(1.0));
                    let s = c.map(|v| v as f32 / 255.0);
                    let m = self.blend.mix(b, s);
                    [0, 1, 2].map(|k| {
                        (((1.0 - ab) * s[k] + ab * m[k].clamp(0.0, 1.0)) * 255.0 + 0.5) as u8
                    })
                } else {
                    c
                };
                for ch in 0..3 {
                    d[ch] = ((d[ch] as u32 * (255 - a) + c[ch] as u32 * a + 127) / 255) as u8;
                }
                d[3] = ((d[3] as u32 * (255 - a) + 255 * a + 127) / 255) as u8;
            }
        }
    }
}

/// A clip narrowed by a mask (a soft mask's coverage).
pub fn clip_by_mask(clip: &Clip, m: &Mask) -> Clip {
    let b = clip.bounds.intersect(&m.bounds);
    if b.is_empty() {
        return Clip {
            bounds: Bounds {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            },
            mask: None,
        };
    }
    let w = (b.x1 - b.x0) as usize;
    let mut alpha = vec![0u8; w * (b.y1 - b.y0) as usize];
    for y in b.y0..b.y1 {
        for x in b.x0..b.x1 {
            let c = clip.mask.as_ref().map_or(255, |c| c.at(x, y)) as u32;
            alpha[(y - b.y0) as usize * w + (x - b.x0) as usize] =
                (c * m.at(x, y) as u32 / 255) as u8;
        }
    }
    Clip {
        bounds: b,
        mask: Some(Arc::new(Mask { bounds: b, alpha })),
    }
}

/// A clip narrowed by more polygons.
pub fn clip_with(clip: &Clip, polys: &[Vec<(f64, f64)>], even_odd: bool) -> Clip {
    // an axis-aligned rectangle, on whole pixels near enough: the bounds alone
    if polys.len() == 1
        && clip.mask.is_none()
        && let Some(r) = rectangle(&polys[0])
    {
        let b = Bounds {
            x0: r.0.round() as i32,
            y0: r.1.round() as i32,
            x1: r.2.round() as i32,
            y1: r.3.round() as i32,
        };
        return Clip {
            bounds: clip.bounds.intersect(&b),
            mask: None,
        };
    }
    let m = coverage(polys, even_odd, clip.bounds);
    let mut alpha = m.alpha;
    if let Some(old) = &clip.mask {
        let w = (m.bounds.x1 - m.bounds.x0) as usize;
        for y in m.bounds.y0..m.bounds.y1 {
            for x in m.bounds.x0..m.bounds.x1 {
                let i = (y - m.bounds.y0) as usize * w + (x - m.bounds.x0) as usize;
                alpha[i] = (alpha[i] as u32 * old.at(x, y) as u32 / 255) as u8;
            }
        }
    }
    let bounds = if m.bounds.is_empty() {
        Bounds {
            x0: 0,
            y0: 0,
            x1: 0,
            y1: 0,
        }
    } else {
        m.bounds
    };
    Clip {
        bounds,
        mask: Some(Arc::new(Mask { bounds, alpha })),
    }
}

fn rectangle(p: &[(f64, f64)]) -> Option<(f64, f64, f64, f64)> {
    let mut p = p.to_vec();
    if p.len() == 5 && p[0] == p[4] {
        p.pop();
    }
    if p.len() != 4 {
        return None;
    }
    let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let ok = (near(p[0].0, p[1].0)
        && near(p[1].1, p[2].1)
        && near(p[2].0, p[3].0)
        && near(p[3].1, p[0].1))
        || (near(p[0].1, p[1].1)
            && near(p[1].0, p[2].0)
            && near(p[2].1, p[3].1)
            && near(p[3].0, p[0].0));
    if !ok {
        return None;
    }
    let b = Bounds::of(p.iter().copied());
    let (x0, y0) = p
        .iter()
        .fold((f64::MAX, f64::MAX), |a, q| (a.0.min(q.0), a.1.min(q.1)));
    let (x1, y1) = p
        .iter()
        .fold((f64::MIN, f64::MIN), |a, q| (a.0.max(q.0), a.1.max(q.1)));
    let _ = b;
    Some((x0, y0, x1, y1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_with_a_hole_by_either_rule() {
        let outer = vec![(2.0, 2.0), (18.0, 2.0), (18.0, 18.0), (2.0, 18.0)];
        let inner = vec![(6.0, 6.0), (14.0, 6.0), (14.0, 14.0), (6.0, 14.0)];
        let area = Bounds {
            x0: 0,
            y0: 0,
            x1: 20,
            y1: 20,
        };
        let eo = coverage(&[outer.clone(), inner.clone()], true, area);
        assert_eq!((eo.at(3, 3), eo.at(10, 10)), (255, 0));
        // turned the same way: the non-zero rule fills the hole
        let nz = coverage(&[outer, inner], false, area);
        assert_eq!((nz.at(3, 3), nz.at(10, 10)), (255, 255));
    }

    #[test]
    fn a_stroke_covers_its_width_and_a_dash_its_gaps_not() {
        let s = StrokeStyle {
            width: 4.0,
            ..Default::default()
        };
        let polys = stroke_polys(vec![(vec![(0.0, 10.0), (40.0, 10.0)], false)], &s, 0.1);
        let m = coverage(
            &polys,
            false,
            Bounds {
                x0: 0,
                y0: 0,
                x1: 50,
                y1: 20,
            },
        );
        assert_eq!((m.at(20, 9), m.at(20, 13)), (255, 0));
        let d = StrokeStyle {
            width: 4.0,
            dash: Arc::new(vec![10.0, 10.0]),
            ..Default::default()
        };
        let polys = stroke_polys(vec![(vec![(0.0, 10.0), (40.0, 10.0)], false)], &d, 0.1);
        let m = coverage(
            &polys,
            false,
            Bounds {
                x0: 0,
                y0: 0,
                x1: 50,
                y1: 20,
            },
        );
        assert_eq!((m.at(5, 10), m.at(15, 10), m.at(25, 10)), (255, 0, 255));
    }
}

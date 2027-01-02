//! Text in a sketch.

use super::sketch::{CurveId, PointId, Sketch};
use crate::loaders::TtfFont;

type V2 = [f64; 2];

/// How text in a sketch looks.
#[derive(Clone, Copy)]
pub struct Lettering<'a> {
    /// Units to the em: capitals are about 0.7 of it.
    pub size: f64,
    /// Where its first line starts.
    pub at: V2,
    /// Which way it runs, in radians from x.
    pub angle: f64,
    /// `None` is DejaVu Sans, which threers carries.
    pub font: Option<&'a TtfFont>,
    /// How far its curves, which become arcs, may be from the font's.
    pub tolerance: f64,
}

impl Lettering<'_> {
    pub fn new(size: f64, at: V2) -> Self {
        Lettering {
            size,
            at,
            angle: 0.0,
            font: None,
            tolerance: 2e-3 * size,
        }
    }
}

impl Sketch {
    /// Draws the outlines of text, in lines and arcs: to raise from a face or
    /// to cut into it, extrude the sketch. Gives their curves.
    ///
    /// ```
    /// use threers::brep::Body;
    /// use threers::cad::{Combine, Feature, Frame, History, Lettering, Sketch};
    /// use threers::Params;
    ///
    /// let mut h = History::new(1e-2);
    /// let body = Box::new(Body::cuboid([40.0, 20.0, 4.0]));
    /// h.add("plate", Feature::Solid { body, combine: Combine::Add });
    /// let mut s = Sketch::new();
    /// s.text("CO", &Lettering::new(12.0, [-9.0, -4.0]));
    /// let s = h.add("name", Feature::sketch(s, Frame::XY.offset(2.0)));
    /// // Half a unit into the top, which is at z = 2.
    /// h.add("engraved", Feature::cut(s, -0.5, 1.0));
    /// let part = h.rebuild(&Params::new())?;
    /// assert!(part.body.faces().len() > 20);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn text(&mut self, text: &str, look: &Lettering) -> Vec<CurveId> {
        let bundled = look.font.is_none().then(crate::exporters::fonts::bundled);
        let Some(font) = look.font.or(bundled.as_ref().map(|f| &f.ttf)) else {
            return Vec::new();
        };
        let k = look.size / font.units_per_em.max(1) as f64;
        let down = (font.ascender as f64 - font.descender as f64 + font.line_gap as f64) * k;
        let (sin, cos) = look.angle.sin_cos();
        let mut out = Vec::new();
        let mut pen = [0.0, 0.0];
        let mut before = None;
        for c in text.chars() {
            if c == '\n' {
                pen = [0.0, pen[1] - down];
                before = None;
                continue;
            }
            let Some(g) = font.glyph_id(c) else { continue };
            pen[0] += before.map_or(0.0, |b| font.kern(b, g) as f64) * k;
            let on = |p: crate::math::Vector2| {
                let q = [pen[0] + p.x as f64 * k, pen[1] + p.y as f64 * k];
                [
                    look.at[0] + q[0] * cos - q[1] * sin,
                    look.at[1] + q[0] * sin + q[1] * cos,
                ]
            };
            // Each outline's pieces, and where it ends, as its first point.
            let mut rings: Vec<Vec<(V2, Option<V2>, V2)>> = Vec::new();
            for (new, a, b, c) in font.outline_segments(g) {
                if new || rings.is_empty() {
                    rings.push(Vec::new());
                }
                if let Some(r) = rings.last_mut() {
                    r.push((on(a), b.map(on), on(c)));
                }
            }
            for ring in rings {
                self.outline(&ring, look.tolerance, &mut out);
            }
            pen[0] += font.advance(g) as f64 * k;
            before = Some(g);
        }
        out
    }

    fn outline(&mut self, ring: &[(V2, Option<V2>, V2)], within: f64, out: &mut Vec<CurveId>) {
        let mut runs: Vec<Run> = Vec::new();
        for &(a, b, c) in ring {
            match b {
                Some(b) => arcs(a, b, c, within.max(1e-9), 0, &mut runs),
                None if apart(a, c) > 1e-12 => runs.push(Run::Line(c)),
                None => {}
            }
        }
        // Closed by a line if the font left that out.
        let Some(start) = ring.first().map(|r| r.0) else {
            return;
        };
        let end = |r: &Run| match r {
            Run::Line(p) | Run::Arc { to: p, .. } => *p,
        };
        let size = ring.iter().map(|r| apart(r.0, start)).fold(0.0, f64::max);
        if runs
            .last()
            .is_some_and(|r| apart(end(r), start) > 1e-7 * size)
        {
            runs.push(Run::Line(start));
        }
        if runs.len() < 2 {
            return;
        }
        let first = self.point(start);
        let mut from = first;
        let n = runs.len();
        for (i, r) in runs.into_iter().enumerate() {
            let to: PointId = match i + 1 == n {
                true => first,
                false => self.point(end(&r)),
            };
            out.push(match r {
                Run::Line(_) => self.line(from, to),
                Run::Arc { center, left, .. } => {
                    let center = self.point(center);
                    match left {
                        true => self.arc(center, from, to),
                        false => self.arc(center, to, from),
                    }
                }
            });
            from = to;
        }
    }
}

enum Run {
    Line(V2),
    /// Turning left or right.
    Arc {
        center: V2,
        to: V2,
        left: bool,
    },
}

fn apart(a: V2, b: V2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn minus(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: V2, b: V2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: V2, b: V2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// A quadratic curve as pairs of arcs that run on into one another.
fn arcs(a: V2, b: V2, c: V2, within: f64, deep: usize, out: &mut Vec<Run>) {
    let (u, v) = (minus(b, a), minus(c, b));
    let (lu, lv) = (dot(u, u).sqrt(), dot(v, v).sqrt());
    let long = apart(a, c);
    // As good as straight.
    if lu < 1e-12 || lv < 1e-12 || cross(u, v).abs() / long.max(1e-300) < 0.5 * within {
        out.push(Run::Line(c));
        return;
    }
    let (s, t) = ([u[0] / lu, u[1] / lu], [v[0] / lv, v[1] / lv]);
    // The arcs meet halfway along a line that touches both.
    let w = minus(c, a);
    let sum = [s[0] + t[0], s[1] + t[1]];
    let q = 2.0 * (1.0 - dot(s, t));
    let d = match q.abs() < 1e-12 {
        true => dot(w, w) / (4.0 * dot(w, t)),
        false => {
            let m = dot(w, sum);
            (-m + (m * m + q * dot(w, w)).sqrt()) / q
        }
    };
    let j = [
        0.5 * (a[0] + c[0] + d * (s[0] - t[0])),
        0.5 * (a[1] + c[1] + d * (s[1] - t[1])),
    ];
    let center = |p: V2, way: V2, to: V2| {
        let (n, e) = ([-way[1], way[0]], minus(to, p));
        let k = dot(e, e) / (2.0 * dot(n, e));
        k.is_finite()
            .then(|| ([p[0] + n[0] * k, p[1] + n[1] * k], k))
    };
    let both = center(a, s, j).zip(center(c, t, j));
    let good = both.is_some_and(|((o, r), (p, q))| {
        d > 0.0
            && r * q > 0.0
            && (1..16).all(|i| {
                let t = i as f64 / 16.0;
                let (x, y, z) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
                let at = [0, 1].map(|k| x * a[k] + y * b[k] + z * c[k]);
                let off = (apart(at, o) - r.abs()).abs();
                off.min((apart(at, p) - q.abs()).abs()) <= within
            })
    });
    if let (true, Some(((o, r), (p, _)))) = (good, both) {
        let left = r > 0.0;
        out.push(Run::Arc {
            center: o,
            to: j,
            left,
        });
        out.push(Run::Arc {
            center: p,
            to: c,
            left,
        });
        return;
    }
    if deep > 12 {
        out.push(Run::Line(c));
        return;
    }
    let mid = |p: V2, q: V2| [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
    let (p, q) = (mid(a, b), mid(b, c));
    let m = mid(p, q);
    arcs(a, p, m, within, deep + 1, out);
    arcs(m, q, c, within, deep + 1, out);
}

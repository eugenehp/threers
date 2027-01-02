//! Everything to be drawn, as points.

use super::{Color, Drawing, Entity, Shape};
use std::f64::consts::TAU;

type V3 = [f64; 3];

/// A line to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    /// In [`Drawing::layers`].
    pub layer: usize,
    pub color: [u8; 3],
    /// Its first point again at the end where it is closed.
    pub points: Vec<V3>,
}

/// Where a block is put.
#[derive(Clone, Copy)]
struct Place {
    axes: [V3; 3],
    at: V3,
}

impl Place {
    fn way(&self, v: V3) -> V3 {
        [0, 1, 2].map(|k| (0..3).map(|i| self.axes[i][k] * v[i]).sum())
    }

    fn on(&self, p: V3) -> V3 {
        let q = self.way(p);
        [0, 1, 2].map(|k| q[k] + self.at[k])
    }
}

impl Drawing {
    /// Each line of model space that is not hidden, blocks and dimensions put
    /// in place, to within `tolerance`. Text, solids and lines without an end
    /// are not among them; of hatches there are the outlines.
    pub fn strokes(&self, tolerance: f64) -> Vec<Stroke> {
        let whole = Place {
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            at: [0.0; 3],
        };
        let mut out = Vec::new();
        for e in &self.entities {
            self.draw(e, &whole, [255; 3], e.layer, tolerance, 0, &mut out);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        e: &Entity,
        place: &Place,
        block: [u8; 3],
        over: usize,
        tolerance: f64,
        deep: usize,
        out: &mut Vec<Stroke>,
    ) {
        // What is on layer 0 of a block is on the layer that the block is on.
        let own = self.layers.get(e.layer);
        let layer = if deep > 0 && own.is_some_and(|l| l.name == "0") {
            over
        } else {
            e.layer
        };
        if !e.visible || self.layers.get(layer).is_some_and(|l| !l.visible) || deep > 16 {
            return;
        }
        let color = match e.color {
            Color::Rgb(c) => c,
            Color::ByLayer => self.layers.get(layer).map_or([255; 3], |l| l.color),
            Color::ByBlock => block,
        };
        let inner = |b: usize, place: Place, out: &mut Vec<Stroke>| {
            for e in self.blocks.get(b).map_or(&[][..], |b| &b.entities) {
                // A million is more than anyone draws, and blocks in blocks
                // are soon that many.
                if out.len() < 1_000_000 {
                    self.draw(e, &place, color, layer, tolerance, deep + 1, out);
                }
            }
        };
        match &e.shape {
            Shape::Insert {
                block,
                axes,
                at,
                grid,
            } => {
                let base = self.blocks.get(*block).map_or([0.0; 3], |b| b.base);
                let unit = |v: V3| {
                    let l = v.iter().map(|x| x * x).sum::<f64>().sqrt();
                    v.map(|x| if l > 0.0 { x / l } else { 0.0 })
                };
                let (x, y) = (unit(axes[0]), unit(axes[1]));
                for (i, j) in (0..grid.0).flat_map(|i| (0..grid.1).map(move |j| (i, j))) {
                    let (i, j) = (f64::from(i) * grid.2[0], f64::from(j) * grid.2[1]);
                    let at = [0, 1, 2].map(|k| at[k] + x[k] * i + y[k] * j);
                    let own = Place { axes: *axes, at };
                    let at = place.on(own.on(base.map(|x| -x)));
                    let axes = axes.map(|a| place.way(a));
                    inner(*block, Place { axes, at }, out);
                }
            }
            Shape::Dimension { block: Some(b), .. } => inner(*b, *place, out),
            Shape::Hatch { outlines, .. } => {
                for s in outlines.iter().flatten() {
                    push(s, place, layer, color, tolerance, out);
                }
            }
            s => push(s, place, layer, color, tolerance, out),
        }
    }
}

fn push(
    s: &Shape,
    place: &Place,
    layer: usize,
    color: [u8; 3],
    tolerance: f64,
    out: &mut Vec<Stroke>,
) {
    let mut add = |points: Vec<V3>| {
        if points.len() > 1 {
            out.push(Stroke {
                layer,
                color,
                points: points.into_iter().map(|p| place.on(p)).collect(),
            });
        }
    };
    // What is drawn bigger has to be finer.
    let size = (place.axes.iter())
        .map(|a| a.iter().map(|x| x * x).sum::<f64>().sqrt())
        .fold(0.0, f64::max);
    let tolerance = (tolerance / size.max(1e-12)).max(1e-12);
    match s {
        Shape::Mesh { points, faces } => {
            for f in faces {
                let ring = f.iter().chain(&f[..1]).map(|&i| points[i]);
                add(ring.collect());
            }
        }
        s => add(s.points(tolerance)),
    }
}

/// How many pieces an arc takes to be within a tolerance.
fn pieces(radius: f64, sweep: f64, tolerance: f64) -> usize {
    let step = if tolerance < radius {
        2.0 * (1.0 - tolerance / radius).acos()
    } else {
        1.0
    };
    ((sweep.abs() / step.clamp(1e-3, 0.8)).ceil() as usize).max(1)
}

impl Shape {
    /// The points along a line or curve, to within `tolerance`; none for what
    /// is not one line.
    pub fn points(&self, tolerance: f64) -> Vec<V3> {
        match self {
            Shape::Line(a, b) => vec![*a, *b],
            Shape::Face(p) => p.iter().chain(&p[..1]).copied().collect(),
            Shape::Ellipse {
                center,
                major,
                minor,
                start,
                end,
            } => {
                let r = major
                    .iter()
                    .chain(minor)
                    .map(|x| x.abs())
                    .fold(0.0, f64::max);
                let n = pieces(r * 1.5, end - start, tolerance);
                (0..=n)
                    .map(|i| start + (end - start) * i as f64 / n as f64)
                    .map(|t| [0, 1, 2].map(|k| center[k] + major[k] * t.cos() + minor[k] * t.sin()))
                    .collect()
            }
            Shape::Polyline {
                points,
                bulges,
                up,
                closed,
            } => {
                let n = points.len();
                let mut out = Vec::new();
                for i in 0..if *closed { n } else { n.saturating_sub(1) } {
                    let (a, b) = (points[i], points[(i + 1) % n]);
                    out.push(a);
                    let bulge = bulges.get(i).copied().unwrap_or(0.0);
                    if bulge != 0.0 {
                        bend(a, b, bulge, *up, tolerance, &mut out);
                    }
                }
                out.extend(if *closed {
                    points.first()
                } else {
                    points.last()
                });
                out
            }
            Shape::Spline {
                degree,
                knots,
                control,
                weights,
            } => along(*degree, knots, control, weights, tolerance),
            _ => Vec::new(),
        }
    }
}

/// The points between two on the arc that a bulge says.
fn bend(a: V3, b: V3, bulge: f64, up: V3, tolerance: f64, out: &mut Vec<V3>) {
    let d = [0, 1, 2].map(|k| b[k] - a[k]);
    let side = [
        d[1] * up[2] - d[2] * up[1],
        d[2] * up[0] - d[0] * up[2],
        d[0] * up[1] - d[1] * up[0],
    ];
    let chord = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    let sweep = 4.0 * bulge.atan();
    let radius = chord / (2.0 * (sweep / 2.0).sin().abs().max(1e-12));
    let n = pieces(radius, sweep.min(TAU), tolerance);
    // By its half angle: along the chord, and to the side.
    for i in 1..n {
        let t = sweep * (i as f64 / n as f64 - 0.5);
        let half = sweep / 2.0;
        let along = 0.5 + 0.5 * t.sin() / half.sin();
        let out_by = 0.5 * (t.cos() - half.cos()) / half.sin();
        out.push([0, 1, 2].map(|k| a[k] + d[k] * along + side[k] * out_by));
    }
}

/// A point of a NURBS curve, by halving between control points.
fn at(degree: usize, knots: &[f64], control: &[V3], weights: &[f64], t: f64) -> V3 {
    let n = control.len();
    let mut span = degree;
    while span + 1 < n && knots[span + 1] <= t {
        span += 1;
    }
    let mut d: Vec<[f64; 4]> = (0..=degree)
        .map(|j| {
            let i = span - degree + j;
            let w = weights.get(i).copied().unwrap_or(1.0);
            let p = control[i];
            [p[0] * w, p[1] * w, p[2] * w, w]
        })
        .collect();
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let (a, b) = (knots[span - degree + j], knots[span + 1 + j - r]);
            let s = if b > a { (t - a) / (b - a) } else { 0.0 };
            d[j] = [0, 1, 2, 3].map(|k| d[j - 1][k] * (1.0 - s) + d[j][k] * s);
        }
    }
    let p = d[degree];
    [p[0] / p[3], p[1] / p[3], p[2] / p[3]]
}

fn along(degree: usize, knots: &[f64], control: &[V3], weights: &[f64], tolerance: f64) -> Vec<V3> {
    if control.len() <= degree || knots.len() != control.len() + degree + 1 {
        return Vec::new();
    }
    let at = |t: f64| at(degree, knots, control, weights, t);
    let mut out = vec![at(knots[degree])];
    let ends = &knots[degree..=control.len()];
    for w in ends.windows(2).filter(|w| w[1] > w[0]) {
        let mut todo = vec![(w[0], w[1], 0)];
        while let Some((a, b, deep)) = todo.pop() {
            let (p, q) = (at(a), at(b));
            let off = [0.25, 0.5, 0.75].iter().any(|s| {
                let m = at(a + (b - a) * s);
                let d = [0, 1, 2].map(|k| q[k] - p[k]);
                let c = [0, 1, 2].map(|k| m[k] - p[k]);
                let l = d.iter().map(|x| x * x).sum::<f64>().max(f64::MIN_POSITIVE);
                let t = (0..3).map(|k| c[k] * d[k]).sum::<f64>() / l;
                let gap = (0..3).map(|k| (c[k] - d[k] * t).powi(2)).sum::<f64>();
                gap > tolerance * tolerance
            });
            if off && deep < 12 {
                let m = 0.5 * (a + b);
                todo.push((m, b, deep + 1));
                todo.push((a, m, deep + 1));
            } else {
                out.push(q);
            }
        }
    }
    out
}

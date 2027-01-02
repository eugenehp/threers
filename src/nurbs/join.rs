//! Surfaces joined smoothly: one filled in between two ([`blend`]), one
//! changed to meet another ([`match_edge`]), and how well two meet
//! ([`joint`]).
//!
//! Both are exact. Across an edge, a surface's position and derivatives are
//! curves along it on the surface's own knots, homogeneous ones too, so the
//! rows of control points they ask for can be written down rather than fitted.

use super::basis::{ders_basis_funcs, find_span};
use super::curve::NurbsCurve;
use super::knot::{distinct_knots, elevate_degree_keeping_knots, insert_knot, refine};
use super::surface::NurbsSurface;
use super::{v3, NurbsError, V3, V4};

/// One of a surface's four edges: where u or v is least or most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    ULow,
    UHigh,
    VLow,
    VHigh,
}

/// How smoothly two surfaces meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Continuity {
    /// No gap.
    Position,
    /// No crease either.
    Tangent,
    /// The same curvature on both sides, so reflections run on without a kink.
    Curvature,
}

/// How to [`blend`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendOptions {
    /// At the first surface, and at the second.
    pub continuity: [Continuity; 2],
    /// How far the blend carries on the way each surface was going: 1 is
    /// even, more is fuller.
    pub bulge: [f64; 2],
    /// Runs the second edge the other way than the one that does not twist.
    pub flip: bool,
}

impl Default for BlendOptions {
    fn default() -> Self {
        Self {
            continuity: [Continuity::Curvature; 2],
            bulge: [1.0; 2],
            flip: false,
        }
    }
}

type Row = Vec<V4>;

/// The rows of control points across a side, the one on it first, and along
/// it; with the knots across, starting at the side, and along.
struct Turned {
    rows: Vec<Row>,
    across: Vec<f64>,
    degree: usize,
    along: Vec<f64>,
    along_degree: usize,
}

fn turned_knots(k: &[f64], back: bool) -> Vec<f64> {
    if !back {
        return k.to_vec();
    }
    let sum = k[0] + k[k.len() - 1];
    k.iter().rev().map(|v| sum - v).collect()
}

fn turn(s: &NurbsSurface, side: Side) -> Turned {
    let (n_u, n_v) = (s.n_u(), s.n_v());
    let at = |i: usize, j: usize| s.homogeneous()[i * n_v + j];
    let back = matches!(side, Side::UHigh | Side::VHigh);
    let of_u = matches!(side, Side::ULow | Side::UHigh);
    let (n, m) = if of_u { (n_u, n_v) } else { (n_v, n_u) };
    let rows = (0..n).map(|i| {
        let i = if back { n - 1 - i } else { i };
        (0..m)
            .map(|j| if of_u { at(i, j) } else { at(j, i) })
            .collect()
    });
    let (u, v) = ((s.knots_u(), s.degree_u()), (s.knots_v(), s.degree_v()));
    let (a, b) = if of_u { (u, v) } else { (v, u) };
    Turned {
        rows: rows.collect(),
        across: turned_knots(a.0, back),
        degree: a.1,
        along: b.0.to_vec(),
        along_degree: b.1,
    }
}

impl Turned {
    /// Back to a surface that has it at `side`.
    fn surface(&self, side: Side) -> Result<NurbsSurface, NurbsError> {
        let back = matches!(side, Side::UHigh | Side::VHigh);
        let (n, m) = (self.rows.len(), self.rows[0].len());
        let across = turned_knots(&self.across, back);
        let row = |i: usize| &self.rows[if back { n - 1 - i } else { i }];
        let along = self.along.clone();
        if matches!(side, Side::ULow | Side::UHigh) {
            let control = (0..n).flat_map(|i| row(i).iter().copied()).collect();
            let (p, q) = (self.degree, self.along_degree);
            NurbsSurface::from_homogeneous(p, q, across, along, n, m, control)
        } else {
            let control = (0..m).flat_map(|j| (0..n).map(move |i| (i, j)));
            let control = control.map(|(i, j)| row(i)[j]).collect();
            let (p, q) = (self.along_degree, self.degree);
            NurbsSurface::from_homogeneous(p, q, along, across, m, n, control)
        }
    }

    /// The derivatives across the side, as curves along it: how the rows
    /// weigh into each, 0 to 2.
    fn weights(&self) -> Vec<Vec<f64>> {
        let u = self.across[self.degree];
        let span = find_span(self.degree, self.rows.len(), &self.across, u);
        let ders = ders_basis_funcs(span, u, self.degree, 2, &self.across);
        let first = span - self.degree;
        ders.into_iter()
            .map(|d| {
                let mut w = vec![0.0; first];
                w.extend(d);
                w
            })
            .collect()
    }

    fn derivative(&self, k: usize) -> Row {
        let w = &self.weights()[k];
        (0..self.rows[0].len())
            .map(|j| {
                let own = w.iter().zip(&self.rows);
                own.fold([0.0; 4], |a, (w, r)| plus(a, r[j], *w))
            })
            .collect()
    }

    /// Run the other way along.
    fn reverse(&mut self) {
        self.rows.iter_mut().for_each(|r| r.reverse());
        self.along = turned_knots(&self.along, true);
    }

    fn ends(&self) -> [V3; 2] {
        let edge = self.derivative(0);
        let p = |h: V4| super::project(h);
        // Clamped or not, from the curve itself.
        match NurbsCurve::from_homogeneous(self.along_degree, self.along.clone(), edge.clone()) {
            Ok(c) => [c.point(c.domain().0), c.point(c.domain().1)],
            Err(_) => [p(edge[0]), p(edge[edge.len() - 1])],
        }
    }
}

fn plus(a: V4, b: V4, by: f64) -> V4 {
    [0, 1, 2, 3].map(|k| a[k] + b[k] * by)
}

/// Whether running the second backwards keeps the two from crossing.
fn crossed(a: &Turned, b: &Turned) -> bool {
    let ([p, q], [r, s]) = (a.ends(), b.ends());
    let straight = v3::dist(p, r) + v3::dist(q, s);
    let turned = v3::dist(p, s) + v3::dist(q, r);
    turned < straight - 1e-12 * (turned + straight)
}

/// The rows of two sets, along knots of their own from 0 to 1.
struct Along {
    rows: Vec<Row>,
    degree: usize,
    knots: Vec<f64>,
}

impl Along {
    fn new(t: &Turned, rows: Vec<Row>) -> Along {
        let k = &t.along;
        let (from, to) = (k[t.along_degree], k[k.len() - 1 - t.along_degree]);
        let unit = |k: &f64| (k - from) / (to - from);
        Along {
            rows,
            degree: t.along_degree,
            knots: k.iter().map(unit).collect(),
        }
    }

    /// Every row changed as a curve, all alike. A derivative's weights can be
    /// anything, which a curve's cannot, so they are lifted over 0 first.
    fn each(&mut self, f: &dyn Fn(&NurbsCurve) -> NurbsCurve) -> Result<(), NurbsError> {
        let (mut degree, mut knots) = (self.degree, Vec::new());
        for r in &mut self.rows {
            let least = r.iter().map(|p| p[3]).fold(f64::MAX, f64::min);
            let lift = if least > 0.0 { 0.0 } else { 1.0 - least };
            let own = r.iter().map(|p| [p[0], p[1], p[2], p[3] + lift]).collect();
            let c = NurbsCurve::from_homogeneous(self.degree, self.knots.clone(), own)?;
            let c = f(&c);
            let own = c.homogeneous().iter();
            *r = own.map(|p| [p[0], p[1], p[2], p[3] - lift]).collect();
            (degree, knots) = (c.degree(), c.knots().to_vec());
        }
        (self.degree, self.knots) = (degree, knots);
        Ok(())
    }

    fn elevate(&mut self, to: usize) -> Result<(), NurbsError> {
        let by = to - self.degree;
        if by > 0 {
            self.each(&|c| elevate_degree_keeping_knots(c, by))?;
        }
        Ok(())
    }
}

/// Two sets of rows brought to one degree and one set of knots.
fn alike(a: &mut Along, b: &mut Along) -> Result<(), NurbsError> {
    let degree = a.degree.max(b.degree);
    a.elevate(degree)?;
    b.elevate(degree)?;
    // Knots a rounding apart are one.
    for k in &mut b.knots {
        if let Some(own) = a.knots.iter().find(|o| (**o - *k).abs() < 1e-12) {
            *k = *own;
        }
    }
    let (of_a, of_b) = (distinct_knots(&a.knots), distinct_knots(&b.knots));
    let missing = |from: &[(f64, usize)], to: &[(f64, usize)]| -> Vec<f64> {
        let each = from.iter().flat_map(|(k, n)| {
            let have = to.iter().find(|o| o.0 == *k).map_or(0, |o| o.1);
            std::iter::repeat_n(*k, n.saturating_sub(have))
        });
        each.collect()
    };
    let (for_a, for_b) = (missing(&of_b, &of_a), missing(&of_a, &of_b));
    a.each(&|c| refine(c, &for_a))?;
    b.each(&|c| refine(c, &for_b))?;
    if a.knots != b.knots {
        return Err(NurbsError::Incompatible("the edges' knots do not agree"));
    }
    Ok(())
}

fn mean_weight(r: &Row) -> f64 {
    r.iter().map(|p| p[3]).sum::<f64>() / r.len() as f64
}

/// How fast the surface leaves an edge there, on the whole.
fn speed(edge: &Row, leaving: &Row) -> f64 {
    let each = edge.iter().zip(leaving).map(|(p, d)| {
        let at = super::project(*p);
        v3::norm([0, 1, 2].map(|k| (d[k] - at[k] * d[3]) / p[3]))
    });
    each.sum::<f64>() / edge.len() as f64
}

/// A surface between two edges, meeting each as smoothly as asked. Its
/// [`Side::ULow`] is on the first and its [`Side::UHigh`] on the second.
///
/// ```
/// use threers::nurbs::{blend, joint, BlendOptions, Side};
/// use threers::nurbs::construct::cylinder;
///
/// // A smooth transition from one pipe to another off to the side.
/// let a = cylinder([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 2.0);
/// let b = cylinder([1.5, 0.0, 5.0], [0.0, 0.0, 1.0], 0.6, 2.0);
/// let between = blend(&a, Side::VHigh, &b, Side::VLow, &BlendOptions::default())?;
/// let met = joint(&a, Side::VHigh, &between, Side::ULow);
/// assert!(met.gap < 1e-9 && met.angle < 1e-6 && met.curvature < 1e-6);
/// # Ok::<(), threers::nurbs::NurbsError>(())
/// ```
pub fn blend(
    a: &NurbsSurface,
    side_a: Side,
    b: &NurbsSurface,
    side_b: Side,
    options: &BlendOptions,
) -> Result<NurbsSurface, NurbsError> {
    let (ta, mut tb) = (turn(a, side_a), turn(b, side_b));
    if crossed(&ta, &tb) != options.flip {
        tb.reverse();
    }
    let ends = |t: &Turned| vec![t.derivative(0), t.derivative(1), t.derivative(2)];
    let (mut first, mut second) = (Along::new(&ta, ends(&ta)), Along::new(&tb, ends(&tb)));
    alike(&mut first, &mut second)?;
    let (ra, mut rb) = (first.rows, second.rows);
    let (along_degree, along) = (first.degree, first.knots);
    // One size of weight at both ends.
    let k = mean_weight(&ra[0]) / mean_weight(&rb[0]);
    for p in rb.iter_mut().flatten() {
        *p = p.map(|c| c * k);
    }
    let gap = ra[0].iter().zip(&rb[0]);
    let gap = gap.map(|(p, q)| v3::dist(super::project(*p), super::project(*q)));
    let gap = gap.sum::<f64>() / ra[0].len() as f64;
    let orders = options.continuity.map(|c| c as usize);
    let n = orders[0] + orders[1] + 1;
    // From each edge in: the surface's own derivatives, away from it.
    let from = |r: &[Row], order: usize, bulge: f64| -> Vec<Row> {
        let s = speed(&r[0], &r[1]);
        let pace = if s > 0.0 { -bulge * gap / s } else { 0.0 };
        let mut out = vec![r[0].clone()];
        for i in 0..r[0].len() * usize::from(order > 0) {
            if i == 0 {
                out.push(Vec::new());
            }
            out[1].push(plus(r[0][i], r[1][i], pace / n as f64));
        }
        if order > 1 {
            let second = pace * pace / (n * (n - 1)) as f64;
            let row = (0..r[0].len()).map(|i| {
                let on = plus([0.0; 4], out[1][i], 2.0);
                plus(plus(on, r[0][i], -1.0), r[2][i], second)
            });
            out.push(row.collect());
        }
        out
    };
    let mut rows = from(&ra, orders[0], options.bulge[0]);
    let mut others = from(&rb, orders[1], options.bulge[1]);
    others.reverse();
    rows.extend(others);
    let mut across = vec![0.0; n + 1];
    across.extend(vec![1.0; n + 1]);
    Turned {
        rows,
        across,
        degree: n,
        along,
        along_degree,
    }
    .surface(Side::ULow)
}

/// `s` with one side changed to lie on another surface's and carry on from it
/// as smoothly as asked.
///
/// Rows of control points near the side move, and the opposite side stays:
/// where there are too few rows for both, more are put in first, which does
/// not change the shape.
pub fn match_edge(
    s: &NurbsSurface,
    side: Side,
    to: &NurbsSurface,
    to_side: Side,
    continuity: Continuity,
) -> Result<NurbsSurface, NurbsError> {
    let (mut own, mut other) = (turn(s, side), turn(to, to_side));
    if crossed(&own, &other) {
        other.reverse();
    }
    let order = continuity as usize;
    widen(&mut own, order)?;
    let ends = vec![
        other.derivative(0),
        other.derivative(1),
        other.derivative(2),
    ];
    let mut mine = Along::new(&own, own.rows.clone());
    let mut others = Along::new(&other, ends);
    alike(&mut mine, &mut others)?;
    let (mut rows, target) = (mine.rows, others.rows);
    own.along = mine.knots;
    own.along_degree = mine.degree;
    own.rows = rows.clone();
    let weights = own.weights();
    let k = mean_weight(&rows[0]) / mean_weight(&target[0]);
    // At its own pace, going away from the other.
    let (before, there) = (own.derivative(1), speed(&target[0], &target[1]));
    let pace = speed(&own.derivative(0), &before);
    let pace = if there > 0.0 { -pace / there } else { 0.0 };
    let m = rows[0].len();
    for d in 0..=order {
        let by = k * pace.powi(d as i32);
        let w = &weights[d];
        for j in 0..m {
            // What the rows before it leave for this one to make up.
            let mut left = target[d][j].map(|c| c * by);
            for i in 0..d {
                left = plus(left, rows[i][j], -w[i]);
            }
            rows[d][j] = left.map(|c| c / w[d]);
        }
    }
    own.rows = rows;
    own.surface(side)
}

/// Enough rows, and a side that starts on the first of them, to move
/// `order + 1` and leave as many at the far side.
fn widen(t: &mut Turned, order: usize) -> Result<(), NurbsError> {
    let m = t.rows[0].len();
    let mut columns: Vec<NurbsCurve> = (0..m)
        .map(|j| {
            let own = t.rows.iter().map(|r| r[j]).collect();
            NurbsCurve::from_homogeneous(t.degree, t.across.clone(), own)
        })
        .collect::<Result<_, _>>()?;
    if t.degree < order.max(1) + 1 {
        let by = order.max(1) + 1 - t.degree;
        columns = columns
            .iter()
            .map(|c| elevate_degree_keeping_knots(c, by))
            .collect();
    }
    let (from, to) = columns[0].domain();
    let p = columns[0].degree();
    if columns[0].knots()[0] != from || columns[0].knots()[columns[0].knots().len() - 1] != to {
        return Err(NurbsError::Incompatible(
            "the surface does not start at its control points",
        ));
    }
    let mut parts = 1;
    while columns[0].n_control() < 2 * (order + 1) {
        parts *= 2;
        for i in 1..parts {
            let u = from + (to - from) * i as f64 / parts as f64;
            columns = columns.iter().map(|c| insert_knot(c, u, 1)).collect();
        }
    }
    t.degree = p;
    t.across = columns[0].knots().to_vec();
    let n = columns[0].n_control();
    t.rows = (0..n)
        .map(|i| columns.iter().map(|c| c.homogeneous()[i]).collect())
        .collect();
    Ok(())
}

/// How well two surfaces meet, at the worst place along the join.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Joint {
    /// How far apart they are.
    pub gap: f64,
    /// Between their tangent planes, in radians.
    pub angle: f64,
    /// Between their curvatures across the join, 1 over a radius.
    pub curvature: f64,
}

/// Measures how two edges meet, place by place along them.
pub fn joint(a: &NurbsSurface, side_a: Side, b: &NurbsSurface, side_b: Side) -> Joint {
    let reversed = crossed(&turn(a, side_a), &turn(b, side_b));
    let mut worst = Joint::default();
    let n = 100;
    for i in 0..=n {
        let t = i as f64 / n as f64;
        let s = if reversed { 1.0 - t } else { t };
        let (p, q) = (at(a, side_a, t), at(b, side_b, s));
        worst.gap = worst.gap.max(v3::dist(p.0, q.0));
        let (Some((n, along, k)), Some((m, _, _))) = (bend(&p, None), bend(&q, None)) else {
            continue;
        };
        // Which side is out does not matter to how they meet.
        let c = v3::dot(n, m);
        let angle = v3::norm(v3::cross(n, m)).atan2(c.abs());
        worst.angle = worst.angle.max(angle);
        if let Some((_, _, l)) = bend(&q, Some(along)) {
            let l = if c < 0.0 { -l } else { l };
            worst.curvature = worst.curvature.max((k - l).abs());
        }
    }
    worst
}

/// The point, derivatives along and across, and the three second ones.
type Local = (V3, [V3; 2], [V3; 3]);

fn at(s: &NurbsSurface, side: Side, t: f64) -> Local {
    let ((u0, u1), (v0, v1)) = (s.domain_u(), s.domain_v());
    let (u, v) = (u0 + (u1 - u0) * t, v0 + (v1 - v0) * t);
    let (u, v, of_u) = match side {
        Side::ULow => (u0, v, true),
        Side::UHigh => (u1, v, true),
        Side::VLow => (u, v0, false),
        Side::VHigh => (u, v1, false),
    };
    let d = s.derivatives(u, v, 2);
    if of_u {
        (d[0][0], [d[0][1], d[1][0]], [d[0][2], d[1][1], d[2][0]])
    } else {
        (d[0][0], [d[1][0], d[0][1]], [d[2][0], d[1][1], d[0][2]])
    }
}

/// The normal, the way along the edge, and the curvature square to that way.
fn bend((_, [e, f], [ee, ef, ff]): &Local, way: Option<V3>) -> Option<(V3, V3, f64)> {
    let n = v3::normalize(v3::cross(*e, *f))?;
    let along = match way {
        Some(w) => w,
        None => v3::normalize(*e)?,
    };
    let across = v3::cross(n, along);
    // `across` in terms of the two derivatives.
    let (a, b, c) = (v3::dot(*e, *e), v3::dot(*e, *f), v3::dot(*f, *f));
    let (p, q) = (v3::dot(across, *e), v3::dot(across, *f));
    let det = a * c - b * b;
    if det <= 1e-24 * a * c {
        return None;
    }
    let (x, y) = ((p * c - q * b) / det, (q * a - p * b) / det);
    let d = |v: &V3| v3::dot(*v, n);
    let k = d(ee) * x * x + 2.0 * d(ef) * x * y + d(ff) * y * y;
    Some((n, along, k / (a * x * x + 2.0 * b * x * y + c * y * y)))
}

#[cfg(test)]
mod tests {
    use super::super::construct::{cylinder, interpolate, loft, plane, sphere, torus};
    use super::*;

    const SIDES: [Side; 4] = [Side::ULow, Side::UHigh, Side::VLow, Side::VHigh];

    fn sheet(z: f64, bend: f64, x: f64) -> NurbsSurface {
        let rows: Vec<NurbsCurve> = (0..5)
            .map(|i| {
                let p: Vec<V3> = (0..6)
                    .map(|j| {
                        let (s, t) = (i as f64, j as f64);
                        [x + s, t, z + bend * (0.7 * s + 0.2 * t).sin()]
                    })
                    .collect();
                interpolate(&p, false).unwrap().0
            })
            .collect();
        loft(&rows, 3).unwrap()
    }

    #[test]
    fn blends_meet_as_asked_from_any_side() {
        let (a, b) = (sheet(0.0, 0.4, 0.0), sheet(3.0, -0.3, 9.0));
        for sa in SIDES {
            for sb in SIDES {
                for c in [
                    Continuity::Position,
                    Continuity::Tangent,
                    Continuity::Curvature,
                ] {
                    let o = BlendOptions {
                        continuity: [c, Continuity::Tangent],
                        ..Default::default()
                    };
                    let s = blend(&a, sa, &b, sb, &o).unwrap();
                    let (p, q) = (
                        joint(&a, sa, &s, Side::ULow),
                        joint(&s, Side::UHigh, &b, sb),
                    );
                    assert!(p.gap < 1e-9 && q.gap < 1e-9, "{sa:?} {sb:?} {p:?} {q:?}");
                    assert!(q.angle < 1e-7, "{q:?}");
                    assert_eq!(p.angle < 1e-7, c >= Continuity::Tangent, "{c:?} {p:?}");
                    assert_eq!(
                        p.curvature < 1e-6,
                        c == Continuity::Curvature,
                        "{c:?} {p:?}"
                    );
                }
            }
        }
        // Carried on, not doubled back: a flat one between flat ones.
        let (a, b) = (
            plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane([3.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        );
        let s = blend(&a, Side::UHigh, &b, Side::ULow, &BlendOptions::default()).unwrap();
        for i in 0..=10 {
            let p = s.point(i as f64 / 10.0, 0.5);
            assert!(
                p[0] >= 1.0 - 1e-12 && p[0] <= 3.0 + 1e-12 && p[2] == 0.0,
                "{p:?}"
            );
        }
    }

    #[test]
    fn rational_ones_blend_exactly_too() {
        let ball = sphere([0.0, 0.0, 6.0], 1.0);
        let ring = torus([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 3.0, 1.0);
        let pipe = cylinder([0.0; 3], [0.0, 0.0, 1.0], 1.0, 3.0);
        // Cut open, so that it has an edge that is not a pole.
        let half = |s: &NurbsSurface, side| {
            let mut t = turn(s, side);
            let (lo, hi) = (t.across[t.degree], t.across[t.rows.len()]);
            let columns: Vec<NurbsCurve> = (0..t.rows[0].len())
                .map(|j| {
                    let own = t.rows.iter().map(|r| r[j]).collect();
                    let c = NurbsCurve::from_homogeneous(t.degree, t.across.clone(), own).unwrap();
                    super::super::knot::split(&c, lo + 0.4 * (hi - lo))
                        .unwrap()
                        .1
                })
                .collect();
            t.across = columns[0].knots().to_vec();
            t.rows = (0..columns[0].n_control())
                .map(|i| columns.iter().map(|c| c.homogeneous()[i]).collect())
                .collect();
            t.surface(side).unwrap()
        };
        for s in [half(&ball, Side::VLow), half(&ring, Side::VLow)] {
            let b = blend(&pipe, Side::VHigh, &s, Side::VLow, &BlendOptions::default()).unwrap();
            let (p, q) = (
                joint(&pipe, Side::VHigh, &b, Side::ULow),
                joint(&b, Side::UHigh, &s, Side::VLow),
            );
            for j in [p, q] {
                assert!(
                    j.gap < 1e-9 && j.angle < 1e-6 && j.curvature < 1e-6,
                    "{j:?}"
                );
            }
        }
    }

    #[test]
    fn a_matched_side_moves_and_the_far_one_stays() {
        let flat = plane([5.0, 0.0, 0.7], [3.0, 0.0, 0.0], [0.0, 5.0, 0.0]);
        let curved = sheet(0.7, 0.2, 5.0);
        let to = sheet(0.0, 0.4, 0.0);
        for s in [&flat, &curved] {
            for c in [
                Continuity::Position,
                Continuity::Tangent,
                Continuity::Curvature,
            ] {
                let m = match_edge(s, Side::ULow, &to, Side::UHigh, c).unwrap();
                let j = joint(&to, Side::UHigh, &m, Side::ULow);
                assert!(j.gap < 1e-9, "{j:?}");
                assert_eq!(j.angle < 1e-7, c >= Continuity::Tangent, "{c:?} {j:?}");
                assert_eq!(
                    j.curvature < 1e-6,
                    c == Continuity::Curvature,
                    "{c:?} {j:?}"
                );
                let far = joint(&m, Side::UHigh, s, Side::UHigh);
                assert!(far.gap < 1e-9 && far.angle < 1e-7, "{far:?}");
                // Going on from it, not back over it.
                let ((u0, u1), (v0, v1)) = (m.domain_u(), m.domain_v());
                let p = m.point(u0 + 0.05 * (u1 - u0), 0.5 * (v0 + v1));
                assert!(p[0] > to.point(to.domain_u().1, 0.5)[0], "{p:?}");
            }
        }
        // One that already matches stays as it is.
        let m = match_edge(&to, Side::VLow, &to, Side::VLow, Continuity::Position).unwrap();
        assert!(joint(&m, Side::UHigh, &to, Side::UHigh).gap < 1e-9);
    }
}

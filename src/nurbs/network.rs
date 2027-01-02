//! One surface through a net of curves that cross ([`network`]).

use super::basis::{basis_funcs, find_span};
use super::curve::NurbsCurve;
use super::surface::NurbsSurface;
use super::{v3, V3};

/// Why curves are no net.
#[derive(Debug, Clone, PartialEq)]
pub enum NetworkError {
    /// It takes two each way.
    TooFew,
    /// The curves of these numbers, one of each way, come no nearer than this.
    Apart { u: usize, v: usize, by: f64 },
    /// This curve, of the first set or else the second, crosses the others in
    /// another order than its neighbours do, or two at one place.
    Order { first: bool, curve: usize },
    /// This is how near a surface came: a curve has a corner, say.
    Far(f64),
}

impl std::fmt::Display for NetworkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetworkError::TooFew => write!(f, "a net takes two curves each way"),
            NetworkError::Apart { u, v, by } => {
                write!(f, "curves {u} and {v} do not cross: they are {by} apart")
            }
            NetworkError::Order { first, curve } => {
                let set = if *first { "first" } else { "second" };
                write!(f, "curve {curve} of the {set} crosses in another order")
            }
            NetworkError::Far(by) => write!(f, "the surface would be {by} off the curves"),
        }
    }
}
impl std::error::Error for NetworkError {}

/// Splines through values at given places: how much each value counts
/// anywhere between.
pub(super) struct Through {
    degree: usize,
    knots: Vec<f64>,
    /// The basis at the places, turned about.
    inverse: Vec<Vec<f64>>,
}

impl Through {
    pub(super) fn new(at: &[f64]) -> Option<Through> {
        let n = at.len();
        let degree = 3.min(n - 1);
        let mut knots = vec![at[0]; degree + 1];
        for j in 1..n - degree {
            knots.push(at[j..j + degree].iter().sum::<f64>() / degree as f64);
        }
        knots.extend(vec![at[n - 1]; degree + 1]);
        let mut a: Vec<Vec<f64>> = at
            .iter()
            .enumerate()
            .map(|(i, &t)| {
                let mut row = basis(degree, n, &knots, t);
                row.extend((0..n).map(|j| if i == j { 1.0 } else { 0.0 }));
                row
            })
            .collect();
        for c in 0..n {
            let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
            if a[p][c].abs() < 1e-14 {
                return None;
            }
            a.swap(c, p);
            let by = 1.0 / a[c][c];
            a[c].iter_mut().for_each(|v| *v *= by);
            let own = a[c].clone();
            for (i, row) in a.iter_mut().enumerate() {
                let by = row[c];
                if i != c && by != 0.0 {
                    row.iter_mut().zip(&own).for_each(|(v, o)| *v -= by * o);
                }
            }
        }
        Some(Through {
            degree,
            knots,
            inverse: a.into_iter().map(|r| r[n..].to_vec()).collect(),
        })
    }

    /// How much each value counts at `t`.
    pub(super) fn shares(&self, t: f64) -> Vec<f64> {
        let n = self.inverse.len();
        let b = basis(self.degree, n, &self.knots, t);
        let mut out = vec![0.0; n];
        for (b, row) in b.iter().zip(&self.inverse).filter(|b| *b.0 != 0.0) {
            out.iter_mut().zip(row).for_each(|(o, r)| *o += b * r);
        }
        out
    }
}

fn basis(degree: usize, n: usize, knots: &[f64], t: f64) -> Vec<f64> {
    let span = find_span(degree, n, knots, t);
    let mut row = vec![0.0; n];
    for (k, b) in basis_funcs(span, t, degree, knots).into_iter().enumerate() {
        row[span - degree + k] = b;
    }
    row
}

fn sum(shares: &[f64], p: impl Iterator<Item = V3>) -> V3 {
    let each = shares.iter().zip(p);
    each.fold([0.0; 3], |a, (s, p)| v3::add(a, v3::scale(p, *s)))
}

/// Where two curves come nearest, as parameters, and how near.
pub(super) fn nearest(a: &NurbsCurve, b: &NurbsCurve) -> (f64, f64, f64) {
    let (da, db) = (a.domain(), b.domain());
    let n = 48;
    let on = |d: (f64, f64), i: usize| d.0 + (d.1 - d.0) * i as f64 / n as f64;
    let pa: Vec<V3> = (0..=n).map(|i| a.point(on(da, i))).collect();
    let pb: Vec<V3> = (0..=n).map(|i| b.point(on(db, i))).collect();
    let mut starts: Vec<(f64, usize, usize)> = Vec::new();
    for (i, p) in pa.iter().enumerate() {
        for (j, q) in pb.iter().enumerate() {
            starts.push((v3::dist(*p, *q), i, j));
        }
    }
    starts.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut best = (0.0, 0.0, f64::MAX);
    for &(_, i, j) in starts.iter().take(6) {
        let (mut s, mut t) = (on(da, i), on(db, j));
        let mut far = v3::dist(a.point(s), b.point(t));
        for _ in 0..60 {
            let (x, y) = (a.derivatives(s, 1), b.derivatives(t, 1));
            let d = v3::sub(y[0], x[0]);
            let (e, f, g) = (
                v3::dot(x[1], x[1]),
                v3::dot(x[1], y[1]),
                v3::dot(y[1], y[1]),
            );
            let det = e * g - f * f;
            if det <= 1e-14 * e * g {
                break;
            }
            let (p, q) = (v3::dot(x[1], d), v3::dot(y[1], d));
            let step = ((p * g - q * f) / det, (p * f - q * e) / det);
            let mut by = 1.0;
            let next = loop {
                let to = (
                    (s + step.0 * by).clamp(da.0, da.1),
                    (t + step.1 * by).clamp(db.0, db.1),
                );
                let there = v3::dist(a.point(to.0), b.point(to.1));
                if there < far || by < 1e-3 {
                    break (to, there);
                }
                by *= 0.5;
            };
            if next.1 >= far {
                break;
            }
            ((s, t), far) = next;
        }
        if far < best.2 {
            best = (s, t, far);
        }
    }
    best
}

/// Goes from the shared parameters to a curve's own, without turning back.
pub(super) struct Pace {
    at: Vec<f64>,
    to: Vec<f64>,
    smooth: Option<Through>,
}

impl Pace {
    /// One that may turn back, or stay.
    pub(super) fn steady(at: &[f64], to: Vec<f64>) -> Pace {
        Pace {
            at: at.to_vec(),
            smooth: Through::new(at),
            to,
        }
    }

    pub(super) fn new(at: &[f64], to: Vec<f64>) -> Pace {
        let mut p = Pace {
            at: at.to_vec(),
            smooth: Through::new(at),
            to,
        };
        let up = (p.to[p.to.len() - 1] - p.to[0]).signum();
        let steps = |p: &Pace| {
            (0..=200)
                .map(|i| p.on(i as f64 / 200.0))
                .collect::<Vec<_>>()
        };
        if steps(&p).windows(2).any(|w| (w[1] - w[0]) * up <= 0.0) {
            p.smooth = None;
        }
        p
    }

    pub(super) fn on(&self, t: f64) -> f64 {
        let (lo, hi) =
            (self.to.iter()).fold((f64::MAX, f64::MIN), |m, v| (m.0.min(*v), m.1.max(*v)));
        if let Some(s) = &self.smooth {
            let v: f64 = s.shares(t).iter().zip(&self.to).map(|(a, b)| a * b).sum();
            return v.clamp(lo, hi);
        }
        // Cubics between with slopes that keep them from turning back.
        let n = self.at.len();
        let i = self.at.partition_point(|a| *a <= t).clamp(1, n - 1) - 1;
        let rise = |i: usize| (self.to[i + 1] - self.to[i]) / (self.at[i + 1] - self.at[i]);
        let slope = |i: usize| {
            if i == 0 || i == n - 1 {
                return rise(i.min(n - 2));
            }
            let (a, b) = (rise(i - 1), rise(i));
            2.0 * a * b / (a + b)
        };
        let h = self.at[i + 1] - self.at[i];
        let x = ((t - self.at[i]) / h).clamp(0.0, 1.0);
        let (x2, x3) = (x * x, x * x * x);
        self.to[i] * (2.0 * x3 - 3.0 * x2 + 1.0)
            + h * slope(i) * (x3 - 2.0 * x2 + x)
            + self.to[i + 1] * (3.0 * x2 - 2.0 * x3)
            + h * slope(i + 1) * (x3 - x2)
    }
}

/// A surface through every curve of two sets, each of the first crossing each
/// of the second, to within `tolerance`.
///
/// The curves can be given in any order and run either way, and may go on past
/// the outermost crossings, where the surface ends. `us` run along the
/// surface's u.
///
/// ```
/// use threers::nurbs::{construct::interpolate, network};
///
/// // A dome's worth of curves both ways.
/// let height = |x: f64, y: f64| 1.0 - 0.2 * (x * x + y * y);
/// let line = |f: &dyn Fn(f64) -> [f64; 3]| {
///     let p: Vec<_> = (0..9).map(|i| f(i as f64 / 4.0 - 1.0)).collect();
///     interpolate(&p, false).unwrap().0
/// };
/// let us = [-1.0, 0.2, 1.0].map(|y| line(&|x| [x, y, height(x, y)]));
/// let vs = [-1.0, -0.3, 0.5, 1.0].map(|x| line(&|y| [x, y, height(x, y)]));
/// let dome = network(&us, &vs, 1e-3)?;
/// let p = dome.point(0.4, 0.6);
/// assert!((p[2] - height(p[0], p[1])).abs() < 1e-2);
/// # Ok::<(), threers::nurbs::NetworkError>(())
/// ```
pub fn network(
    us: &[NurbsCurve],
    vs: &[NurbsCurve],
    tolerance: f64,
) -> Result<NurbsSurface, NetworkError> {
    if us.len() < 2 || vs.len() < 2 {
        return Err(NetworkError::TooFew);
    }
    // Where each crosses each: `cross[j][i]` is on curve j of `us` and i of
    // `vs`.
    let mut cross: Vec<Vec<(f64, f64)>> = Vec::new();
    for (j, a) in us.iter().enumerate() {
        let mut row = Vec::new();
        for (i, b) in vs.iter().enumerate() {
            let (s, t, by) = nearest(a, b);
            if by > tolerance || by.is_nan() {
                return Err(NetworkError::Apart { u: j, v: i, by });
            }
            row.push((s, t));
        }
        cross.push(row);
    }
    let order = |v: Vec<f64>| {
        let mut o: Vec<usize> = (0..v.len()).collect();
        o.sort_by(|&a, &b| v[a].total_cmp(&v[b]));
        o
    };
    let along: Vec<usize> = order(cross[0].iter().map(|c| c.0).collect());
    let up: Vec<usize> = order(cross.iter().map(|r| r[along[0]].1).collect());
    let steady = |v: &[f64]| {
        let up = v[1] > v[0];
        v.windows(2).all(|w| w[0] != w[1] && (w[1] > w[0]) == up)
    };
    let on_u: Vec<Vec<f64>> = up
        .iter()
        .map(|&j| along.iter().map(|&i| cross[j][i].0).collect())
        .collect();
    let on_v: Vec<Vec<f64>> = along
        .iter()
        .map(|&i| up.iter().map(|&j| cross[j][i].1).collect())
        .collect();
    for (set, number, first) in [(&on_u, &up, true), (&on_v, &along, false)] {
        if let Some(k) = set.iter().position(|v| !steady(v)) {
            return Err(NetworkError::Order {
                first,
                curve: number[k],
            });
        }
    }
    let us: Vec<&NurbsCurve> = up.iter().map(|&j| &us[j]).collect();
    let vs: Vec<&NurbsCurve> = along.iter().map(|&i| &vs[i]).collect();
    // The shared parameters: how far along the crossings are, on the whole.
    let shared = |curves: &[&NurbsCurve], on: &[Vec<f64>]| {
        let mut mean = vec![0.0; on[0].len()];
        for (c, own) in curves.iter().zip(on) {
            let mut far = vec![0.0];
            for w in own.windows(2) {
                let p: Vec<V3> = (0..=16)
                    .map(|k| c.point(w[0] + (w[1] - w[0]) * k as f64 / 16.0))
                    .collect();
                let l: f64 = p.windows(2).map(|q| v3::dist(q[0], q[1])).sum();
                far.push(far[far.len() - 1] + l);
            }
            let whole = far[far.len() - 1].max(f64::MIN_POSITIVE);
            mean.iter_mut().zip(&far).for_each(|(m, f)| *m += f / whole);
        }
        // Curves that come together at a point have no say in it.
        let n = mean[mean.len() - 1];
        mean.iter_mut().for_each(|m| *m /= n);
        mean
    };
    let (u, v) = (shared(&us, &on_u), shared(&vs, &on_v));
    let apart = |u: &[f64]| u.windows(2).all(|w| w[1] - w[0] > 1e-9);
    if !apart(&u) || !apart(&v) {
        return Err(NetworkError::Order {
            first: true,
            curve: 0,
        });
    }
    let paces = |at: &[f64], on: Vec<Vec<f64>>| -> Vec<Pace> {
        on.into_iter().map(|to| Pace::new(at, to)).collect()
    };
    let (pace_u, pace_v) = (paces(&u, on_u), paces(&v, on_v));
    let bad = || NetworkError::Far(f64::INFINITY);
    let (share_u, share_v) = (
        Through::new(&u).ok_or_else(bad)?,
        Through::new(&v).ok_or_else(bad)?,
    );
    // Gordon's: through the one set, and the other, less what both have.
    let grid: Vec<Vec<V3>> = us
        .iter()
        .zip(&pace_u)
        .map(|(c, p)| u.iter().map(|&t| c.point(p.on(t))).collect())
        .collect();
    let mut worst = f64::INFINITY;
    let mut parts = 4;
    while parts <= 64 {
        let (at_u, at_v) = (between(&u, parts), between(&v, parts));
        if at_u.len().max(at_v.len()) > 400 {
            break;
        }
        let (su, sv): (Vec<_>, Vec<_>) = (
            at_u.iter().map(|&t| share_u.shares(t)).collect(),
            at_v.iter().map(|&t| share_v.shares(t)).collect(),
        );
        let of_u: Vec<Vec<V3>> = us
            .iter()
            .zip(&pace_u)
            .map(|(c, p)| at_u.iter().map(|&t| c.point(p.on(t))).collect())
            .collect();
        let of_v: Vec<Vec<V3>> = vs
            .iter()
            .zip(&pace_v)
            .map(|(c, p)| at_v.iter().map(|&t| c.point(p.on(t))).collect())
            .collect();
        let points: Vec<Vec<V3>> = (0..at_u.len())
            .map(|a| {
                (0..at_v.len())
                    .map(|b| {
                        let first = sum(&sv[b], of_u.iter().map(|c| c[a]));
                        let second = sum(&su[a], of_v.iter().map(|c| c[b]));
                        let rows = grid.iter().map(|r| sum(&su[a], r.iter().copied()));
                        v3::sub(v3::add(first, second), sum(&sv[b], rows))
                    })
                    .collect()
            })
            .collect();
        let s = fitted(&at_u, &at_v, &points).ok_or_else(bad)?;
        // As far off as it is, half way between where it was made to fit.
        worst = 0.0f64;
        for (c, (p, &t)) in us.iter().zip(pace_u.iter().zip(&v)) {
            for w in at_u.windows(2) {
                let m = 0.5 * (w[0] + w[1]);
                worst = worst.max(v3::dist(s.point(m, t), c.point(p.on(m))));
            }
        }
        for (c, (p, &t)) in vs.iter().zip(pace_v.iter().zip(&u)) {
            for w in at_v.windows(2) {
                let m = 0.5 * (w[0] + w[1]);
                worst = worst.max(v3::dist(s.point(t, m), c.point(p.on(m))));
            }
        }
        // Where two crossing curves miss each other it goes between.
        if worst <= tolerance {
            return Ok(s);
        }
        parts *= 2;
    }
    Err(NetworkError::Far(worst))
}

/// The places and others evenly between them.
pub(super) fn between(at: &[f64], parts: usize) -> Vec<f64> {
    let mut out: Vec<f64> = at
        .windows(2)
        .flat_map(|w| (0..parts).map(move |k| w[0] + (w[1] - w[0]) * k as f64 / parts as f64))
        .collect();
    out.push(at[at.len() - 1]);
    out
}

/// The spline surface through a grid of points.
pub(super) fn fitted(at_u: &[f64], at_v: &[f64], points: &[Vec<V3>]) -> Option<NurbsSurface> {
    let (a, b) = (Through::new(at_u)?, Through::new(at_v)?);
    let across: Vec<Vec<V3>> = points
        .iter()
        .map(|r| {
            b.inverse
                .iter()
                .map(|s| sum(s, r.iter().copied()))
                .collect()
        })
        .collect();
    let control: Vec<V3> = a
        .inverse
        .iter()
        .flat_map(|s| {
            let across = &across;
            (0..at_v.len()).map(move |j| sum(s, across.iter().map(|r| r[j])))
        })
        .collect();
    let (n, m) = (at_u.len(), at_v.len());
    NurbsSurface::new(a.degree, b.degree, a.knots, b.knots, n, m, &control, None).ok()
}

#[cfg(test)]
mod tests {
    use super::super::construct::{arc, interpolate, line};
    use super::*;

    fn through(f: impl Fn(f64) -> V3) -> NurbsCurve {
        let p: Vec<V3> = (0..21).map(|i| f(i as f64 / 20.0)).collect();
        interpolate(&p, false).unwrap().0
    }

    fn off(s: &NurbsSurface, c: &NurbsCurve, from: f64, to: f64) -> f64 {
        // The nearest of a fine grid, brought nearer.
        (0..=20)
            .map(|i| {
                let (a, b) = c.domain();
                let p = c.point(a + (b - a) * (from + (to - from) * i as f64 / 20.0));
                let mut best = (f64::MAX, 0.5, 0.5);
                let mut step = 0.5;
                while step > 1e-7 {
                    let (_, u, v) = best;
                    for x in -8..=8 {
                        for y in -8..=8 {
                            let u = (u + step * x as f64 / 8.0).clamp(0.0, 1.0);
                            let v = (v + step * y as f64 / 8.0).clamp(0.0, 1.0);
                            let d = v3::dist(s.point(u, v), p);
                            if d < best.0 {
                                best = (d, u, v);
                            }
                        }
                    }
                    step *= 0.4;
                }
                best.0
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn it_goes_through_every_curve() {
        let z = |x: f64, y: f64| (1.3 * x).sin() * 0.4 + 0.3 * (y * y - x * y);
        // Uneven, out of order, one backwards, some past the ends.
        let us: Vec<NurbsCurve> = [2.0, 0.0, 0.7]
            .iter()
            .enumerate()
            .map(|(k, &y)| {
                through(move |t| {
                    let t = if k == 1 { 1.0 - t } else { t };
                    let x = -0.2 + 3.4 * t * (0.7 + 0.3 * t);
                    [x, y, z(x, y)]
                })
            })
            .collect();
        let vs: Vec<NurbsCurve> = [3.0, 0.0, 1.1, 2.4]
            .iter()
            .map(|&x| through(move |t| [x, 2.2 * t - 0.1, z(x, 2.2 * t - 0.1)]))
            .collect();
        let s = network(&us, &vs, 1e-3).unwrap();
        for c in us.iter().chain(&vs) {
            assert!(off(&s, c, 0.1, 0.9) < 1.5e-3);
        }
        for i in 0..100 {
            let p = s.point((i % 10) as f64 / 9.0, (i / 10) as f64 / 9.0);
            assert!((p[2] - z(p[0], p[1])).abs() < 0.05, "{p:?}");
        }
    }

    #[test]
    fn arcs_and_lines_make_a_vault() {
        let arcs = [0.0, 2.0, 5.0].map(|y| {
            arc(
                [0.0, y, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                2.0,
                0.3,
                2.8,
            )
        });
        let on = |a: f64| [2.0 * a.cos(), 0.0, 2.0 * a.sin()];
        let lines = [0.3, 1.5, 2.8].map(|a: f64| {
            let p = on(a);
            line(p, [p[0], 5.0, p[2]])
        });
        let s = network(&arcs, &lines, 1e-4).unwrap();
        for i in 0..100 {
            let p = s.point((i % 10) as f64 / 9.0, (i / 10) as f64 / 9.0);
            assert!((p[0].hypot(p[2]) - 2.0).abs() < 1e-3, "{p:?}");
        }
    }

    #[test]
    fn what_is_no_net_is_refused() {
        let l = |a, b| line(a, b);
        let us = [
            l([0.0, 0.0, 0.0], [3.0, 0.0, 0.0]),
            l([0.0, 1.0, 0.0], [3.0, 1.0, 0.0]),
        ];
        let v = |x: f64, z: f64| l([x, 0.0, z], [x, 1.0, z]);
        assert_eq!(
            network(&us[..1], &[v(0.0, 0.0)], 1e-3),
            Err(NetworkError::TooFew)
        );
        let apart = network(&us, &[v(0.0, 0.0), v(3.0, 0.5)], 1e-3);
        assert!(
            matches!(apart, Err(NetworkError::Apart { u: 0, v: 1, by }) if (by - 0.5).abs() < 1e-9)
        );
        // Two that change places on the way.
        let x = [
            v(0.0, 0.0),
            l([1.0, 0.0, 0.0], [2.0, 1.0, 0.0]),
            l([2.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        ];
        assert!(matches!(
            network(&us, &x, 1e-3),
            Err(NetworkError::Order { .. })
        ));
        assert!(network(&us, &[v(3.0, 0.0), v(0.0, 0.0)], 1e-6).is_ok());
    }
}

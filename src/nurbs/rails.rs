//! Surfaces led by curves: a profile swept along two rails, and a loft that
//! also goes through guide curves.

use super::construct::loft_at;
use super::network::{between, fitted, nearest, Pace, Through};
use super::{v3, NurbsCurve, NurbsSurface, V3, V4};

/// Why no surface goes along some rails or guides.
#[derive(Debug, Clone, PartialEq)]
pub enum RailError {
    /// A sweep needs a profile, a guided loft two sections and a guide.
    TooFew,
    /// A profile, section or guide, by its number, is this far from meeting
    /// what it has to meet.
    Apart { curve: usize, by: f64 },
    /// Two profiles or sections are in one place, or the guides come to them in
    /// different orders.
    Order { curve: usize },
    /// The rails touch, or run across the line between them, this share of the
    /// way along.
    Together { at: f64 },
    /// The profiles cannot be brought to one form.
    Form(super::NurbsError),
    /// The nearest surface found is this far off. A crease in a rail, section
    /// or guide does it: split the curves there.
    Far(f64),
}

impl std::fmt::Display for RailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RailError::TooFew => write!(f, "there are too few curves"),
            RailError::Apart { curve, by } => {
                write!(f, "curve {curve} misses one it has to meet by {by}")
            }
            RailError::Order { curve } => write!(f, "curve {curve} is not in order"),
            RailError::Together { at } => {
                write!(
                    f,
                    "the rails leave no room for a profile {at} of the way along"
                )
            }
            RailError::Form(e) => write!(f, "{e}"),
            RailError::Far(by) => write!(f, "the nearest surface found is {by} off"),
        }
    }
}
impl std::error::Error for RailError {}

/// How a profile is carried along two rails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Height {
    /// As wide as the rails are apart, and as much higher.
    #[default]
    Scaled,
    /// As wide as the rails are apart, and as high as it was.
    Kept,
}

/// Goes from shares of a curve's length to its parameters.
struct ByLength {
    far: Vec<f64>,
    at: Vec<f64>,
}

impl ByLength {
    fn new(c: &NurbsCurve) -> ByLength {
        let n = 2048;
        let at: Vec<f64> = (0..=n).map(|i| c.param_at(i as f64 / n as f64)).collect();
        let mut far = vec![0.0];
        for w in at.windows(2) {
            far.push(far[far.len() - 1] + v3::dist(c.point(w[0]), c.point(w[1])));
        }
        let whole = far[n].max(f64::MIN_POSITIVE);
        far.iter_mut().for_each(|f| *f /= whole);
        ByLength { far, at }
    }

    fn go(from: &[f64], to: &[f64], x: f64) -> f64 {
        let i = from.partition_point(|f| *f <= x).clamp(1, from.len() - 1);
        let w = from[i] - from[i - 1];
        let t = if w > 0.0 { (x - from[i - 1]) / w } else { 0.0 };
        to[i - 1] + (to[i] - to[i - 1]) * t.clamp(0.0, 1.0)
    }

    fn param(&self, share: f64) -> f64 {
        ByLength::go(&self.far, &self.at, share)
    }

    fn share(&self, param: f64) -> f64 {
        ByLength::go(&self.at, &self.far, param)
    }
}

/// The axes of a profile between two rails: from the one to the other, as long
/// as that is, up, and on.
fn frame(a: &NurbsCurve, b: &NurbsCurve, at: (f64, f64)) -> Option<(V3, [V3; 3], f64)> {
    let (p, q) = (a.point(at.0), b.point(at.1));
    let wide = v3::dist(p, q);
    let x = v3::normalize(v3::sub(q, p))?;
    let on = v3::add(a.tangent(at.0)?, b.tangent(at.1)?);
    let z = v3::sub(on, v3::scale(x, v3::dot(on, x)));
    if v3::norm(z) < 1e-6 {
        return None;
    }
    let z = v3::normalize(z)?;
    Some((p, [x, v3::cross(z, x), z], wide))
}

/// A surface from a profile, or several, going along two rails at once.
///
/// Each profile starts on the first rail and ends on the second, to within
/// `tolerance`. Between them it turns with the rails, which are followed by
/// shares of their lengths, and is as wide as they are apart. `u` runs along
/// the profiles and `v` along the rails. One profile goes the whole way;
/// several are gone through in turn.
///
/// ```
/// use threers::nurbs::{construct, sweep_two, Height};
///
/// // An arch between two rails that spread.
/// let arch = construct::arc([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 0.0, 3.141592653589793);
/// let left = construct::line([-1.0, 0.0, 0.0], [-2.0, 6.0, 0.0]);
/// let right = construct::line([1.0, 0.0, 0.0], [2.0, 6.0, 0.0]);
/// let hood = sweep_two(&[arch], &left, &right, Height::Scaled, 1e-4)?;
/// assert!((hood.point(0.5, 1.0)[2] - 2.0).abs() < 1e-3);
/// # Ok::<(), threers::nurbs::RailError>(())
/// ```
pub fn sweep_two(
    profiles: &[NurbsCurve],
    first: &NurbsCurve,
    second: &NurbsCurve,
    height: Height,
    tolerance: f64,
) -> Result<NurbsSurface, RailError> {
    if profiles.is_empty() {
        return Err(RailError::TooFew);
    }
    let (la, lb) = (ByLength::new(first), ByLength::new(second));
    let params = |t: f64| (la.param(t), lb.param(t));
    let frame_at = |t: f64| frame(first, second, params(t)).ok_or(RailError::Together { at: t });
    // Each profile in the axes of where it is.
    let forms = super::construct::unify(profiles).map_err(RailError::Form)?;
    let mut local: Vec<(f64, NurbsCurve)> = Vec::new();
    for (i, c) in forms.iter().enumerate() {
        let (from, to) = (c.point(c.domain().0), c.point(c.domain().1));
        // Where its start is on the rail, by length.
        let mut t = {
            let n = 400;
            let off = |k: &usize| v3::dist(first.point(la.param(*k as f64 / n as f64)), from);
            let k = (0..=n).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap();
            let mut at = la.param(k as f64 / n as f64);
            let d = first.domain();
            for _ in 0..30 {
                let g = first.derivatives(at, 1);
                let l = v3::dot(g[1], g[1]);
                if l <= 0.0 {
                    break;
                }
                at = (at + v3::dot(v3::sub(from, g[0]), g[1]) / l).clamp(d.0, d.1);
            }
            la.share(at)
        };
        if !(1e-7..=1.0 - 1e-7).contains(&t) {
            t = t.round();
        }
        let by = v3::dist(first.point(params(t).0), from);
        let by = by.max(v3::dist(second.point(params(t).1), to));
        if !(by <= tolerance) {
            return Err(RailError::Apart { curve: i, by });
        }
        let (o, axes, wide) = frame_at(t)?;
        let up = match height {
            Height::Scaled => wide,
            Height::Kept => 1.0,
        };
        let cw: Vec<V4> = (c.homogeneous().iter())
            .map(|h| {
                let d = v3::sub(super::project(*h), o);
                let p = axes.map(|a| v3::dot(d, a));
                let p = [p[0] / wide, p[1] / up, p[2] / up].map(|x| x * h[3]);
                [p[0], p[1], p[2], h[3]]
            })
            .collect();
        let c = NurbsCurve::from_homogeneous(c.degree(), c.knots().to_vec(), cw);
        local.push((t, c.map_err(RailError::Form)?));
    }
    let mut order: Vec<usize> = (0..local.len()).collect();
    order.sort_by(|a, b| local[*a].0.total_cmp(&local[*b].0));
    for w in order.windows(2) {
        if local[w[1]].0 - local[w[0]].0 < 1e-6 {
            return Err(RailError::Order { curve: w[1] });
        }
    }
    let own: Vec<f64> = order.iter().map(|&i| local[i].0).collect();
    let share = if own.len() > 1 {
        Some(Through::new(&own).ok_or(RailError::Far(f64::INFINITY))?)
    } else {
        None
    };
    // The profile at any place, exactly.
    let section = |t: f64| -> Result<NurbsCurve, RailError> {
        let (o, axes, wide) = frame_at(t)?;
        let up = match height {
            Height::Scaled => wide,
            Height::Kept => 1.0,
        };
        let s = match &share {
            Some(s) => s.shares(t.clamp(own[0], own[own.len() - 1])),
            None => vec![1.0],
        };
        let base = &local[order[0]].1;
        let cw = (0..base.n_control())
            .map(|k| {
                let mut h = [0.0; 4];
                for (s, &i) in s.iter().zip(&order) {
                    let c = local[i].1.homogeneous()[k];
                    (0..4).for_each(|e| h[e] += s * c[e]);
                }
                let p = [h[0] * wide, h[1] * up, h[2] * up];
                let at = (0..3).fold(v3::scale(o, h[3]), |q, a| {
                    v3::add(q, v3::scale(axes[a], p[a]))
                });
                [at[0], at[1], at[2], h[3]]
            })
            .collect();
        NurbsCurve::from_homogeneous(base.degree(), base.knots().to_vec(), cw)
            .map_err(RailError::Form)
    };
    let mut stops = own.clone();
    stops.extend([0.0, 1.0]);
    stops.sort_by(f64::total_cmp);
    stops.dedup_by(|a, b| *a - *b < 1e-6);
    let mut worst = f64::INFINITY;
    let mut parts = 2;
    while parts * (stops.len() - 1) <= 256 {
        let at = between(&stops, parts);
        let sections: Vec<NurbsCurve> = at.iter().map(|&t| section(t)).collect::<Result<_, _>>()?;
        let s = loft_at(&sections, &at, 3).map_err(RailError::Form)?;
        worst = 0.0;
        for w in at.windows(2) {
            for x in [0.25, 0.5, 0.75] {
                let t = w[0] + (w[1] - w[0]) * x;
                let c = section(t)?;
                for k in 0..=16 {
                    let u = s.param_at(k as f64 / 16.0, 0.0).0;
                    worst = f64::max(worst, v3::dist(s.point(u, t), c.point(u)));
                }
            }
        }
        if worst <= tolerance {
            return Ok(s);
        }
        parts *= 2;
    }
    Err(RailError::Far(worst))
}

/// A loft through sections that is also led by guide curves across them.
///
/// Each guide meets every section, in the same order, to within `tolerance`.
/// It can go on past the first and last. Without a guide this would be
/// [`loft`](super::loft); the guides then pull it over to themselves, each as
/// far as the next. `u` runs along the sections, `v` along the guides.
///
/// ```
/// use threers::nurbs::{construct, loft_guided};
///
/// let low = construct::line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
/// let high = construct::line([0.0, 0.0, 2.0], [1.0, 0.0, 2.0]);
/// // Bulges by half in the middle.
/// let guide = construct::interpolate(
///     &[[0.5, 0.0, 0.0], [0.5, 0.35, 0.5], [0.5, 0.5, 1.0], [0.5, 0.35, 1.5], [0.5, 0.0, 2.0]],
///     false,
/// )?.0;
/// let s = loft_guided(&[low, high], &[guide], 1e-3)?;
/// assert!((s.point(0.5, 0.5)[1] - 0.5).abs() < 1e-3);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn loft_guided(
    sections: &[NurbsCurve],
    guides: &[NurbsCurve],
    tolerance: f64,
) -> Result<NurbsSurface, RailError> {
    if sections.len() < 2 || guides.is_empty() {
        return Err(RailError::TooFew);
    }
    let unified = super::construct::unify(sections).map_err(RailError::Form)?;
    let (base, at) = super::loft_with_params(&unified, 3).map_err(RailError::Form)?;
    let du = base.domain_u();
    // Where each guide meets each section: on the section, and on itself.
    let mut meets: Vec<(Vec<f64>, Pace, Pace)> = Vec::new();
    for (i, g) in guides.iter().enumerate() {
        let (mut us, mut ts) = (Vec::new(), Vec::new());
        for c in &unified {
            let (u, t, by) = nearest(c, g);
            if !(by <= tolerance) {
                return Err(RailError::Apart { curve: i, by });
            }
            us.push(u);
            ts.push(t);
        }
        let up = ts[1] > ts[0];
        if ts.windows(2).any(|w| w[0] == w[1] || (w[1] > w[0]) != up) {
            return Err(RailError::Order { curve: i });
        }
        // Along a section it may stay where it is.
        meets.push((us.clone(), Pace::steady(&at, us), Pace::new(&at, ts)));
    }
    meets.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    for (i, w) in meets.windows(2).enumerate() {
        let near = 1e-6 * (du.1 - du.0);
        if w[0].0.iter().zip(&w[1].0).any(|(a, b)| b - a <= near) {
            return Err(RailError::Order { curve: i + 1 });
        }
    }
    // Sorted, `guides` no longer go with them.
    let owner: Vec<&NurbsCurve> = {
        let first = |g: &NurbsCurve| nearest(&unified[0], g).0;
        let mut o: Vec<&NurbsCurve> = guides.iter().collect();
        o.sort_by(|a, b| first(a).total_cmp(&first(b)));
        o
    };
    // Each guide's place, and how far the loft is off it, across one line.
    let offs = |v: f64| -> Vec<(f64, V3)> {
        (meets.iter().zip(&owner))
            .map(|((_, u, t), g)| {
                let u = u.on(v).clamp(du.0, du.1);
                (u, v3::sub(g.point(t.on(v)), base.point(u, v)))
            })
            .collect()
    };
    let target = |u: f64, v: f64, off: &[(f64, V3)]| v3::add(base.point(u, v), carried(off, u, du));
    let stops_u = base.breakpoints_u();
    let mut worst = f64::INFINITY;
    let mut parts = 4;
    while parts <= 64 {
        let (at_u, at_v) = (between(&stops_u, parts), between(&at, parts));
        if at_u.len().max(at_v.len()) > 400 {
            break;
        }
        let off: Vec<_> = at_v.iter().map(|&v| offs(v)).collect();
        let points: Vec<Vec<V3>> = (at_u.iter())
            .map(|&u| {
                (at_v.iter().zip(&off))
                    .map(|(&v, o)| target(u, v, o))
                    .collect()
            })
            .collect();
        let s = fitted(&at_u, &at_v, &points).ok_or(RailError::Far(f64::INFINITY))?;
        worst = 0.0f64;
        let mid = |a: &[f64]| -> Vec<f64> { a.windows(2).map(|w| 0.5 * (w[0] + w[1])).collect() };
        for &v in mid(&at_v).iter().chain(&at) {
            let o = offs(v);
            for &u in mid(&at_u).iter().chain(o.iter().map(|o| &o.0)) {
                worst = worst.max(v3::dist(s.point(u, v), target(u, v, &o)));
            }
        }
        if worst <= tolerance {
            return Ok(s);
        }
        parts *= 2;
    }
    Err(RailError::Far(worst))
}

/// What is between some values, smoothly, going on past the outermost as they
/// are.
fn carried(off: &[(f64, V3)], u: f64, d: (f64, f64)) -> V3 {
    let n = off.len();
    if u <= off[0].0 {
        return off[0].1;
    }
    if u >= off[n - 1].0 {
        return off[n - 1].1;
    }
    let i = off.partition_point(|o| o.0 <= u).clamp(1, n - 1) - 1;
    let rise = |i: usize| {
        let (a, b) = (off[i], off[i + 1]);
        v3::scale(v3::sub(b.1, a.1), 1.0 / (b.0 - a.0))
    };
    let edge = 1e-6 * (d.1 - d.0);
    let slope = |i: usize| match i {
        // Flat where it has to go on flat, and free at a section's end.
        0 if off[0].0 - d.0 > edge => [0.0; 3],
        0 => rise(0),
        i if i == n - 1 && d.1 - off[i].0 > edge => [0.0; 3],
        i if i == n - 1 => rise(n - 2),
        i => {
            let (a, b) = (off[i].0 - off[i - 1].0, off[i + 1].0 - off[i].0);
            let s = v3::add(v3::scale(rise(i - 1), b), v3::scale(rise(i), a));
            v3::scale(s, 1.0 / (a + b))
        }
    };
    let h = off[i + 1].0 - off[i].0;
    let x = (u - off[i].0) / h;
    let (x2, x3) = (x * x, x * x * x);
    [
        (off[i].1, 2.0 * x3 - 3.0 * x2 + 1.0),
        (slope(i), h * (x3 - 2.0 * x2 + x)),
        (off[i + 1].1, 3.0 * x2 - 2.0 * x3),
        (slope(i + 1), h * (x3 - x2)),
    ]
    .iter()
    .fold([0.0; 3], |s, (p, k)| v3::add(s, v3::scale(*p, *k)))
}

#[cfg(test)]
mod tests {
    use super::super::construct::{arc, interpolate, line};
    use super::*;
    use std::f64::consts::PI;

    fn through(f: impl Fn(f64) -> V3) -> NurbsCurve {
        let p: Vec<V3> = (0..41).map(|i| f(i as f64 / 40.0)).collect();
        interpolate(&p, false).unwrap().0
    }

    #[test]
    fn a_profile_follows_both_rails() {
        // Rails that bend, rise and spread.
        let a = through(|t| [-1.0 - t * t, 5.0 * t, t.sin()]);
        let b = through(|t| [1.0 + 0.5 * t, 5.0 * t, 0.3 * t * t]);
        let arch = arc([0.0; 3], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 1.0, 0.0, PI);
        let s = sweep_two(std::slice::from_ref(&arch), &a, &b, Height::Scaled, 1e-4).unwrap();
        for i in 0..=20 {
            let t = i as f64 / 20.0;
            for (u, rail) in [(s.domain_u().0, &a), (s.domain_u().1, &b)] {
                let p = s.point(u, t);
                let near = (0..=4000)
                    .map(|k| v3::dist(rail.point(rail.param_at(k as f64 / 4000.0)), p))
                    .fold(f64::MAX, f64::min);
                assert!(near < 2e-3, "{near}");
            }
        }
        // The profile it was given is in it.
        for i in 0..=10 {
            let u = s.param_at(i as f64 / 10.0, 0.0).0;
            assert!(v3::dist(s.point(u, 0.0), arch.point(u)) < 1e-9);
        }
        // As high as it was, or as much higher as it is wider.
        let c = line([-2.0, 4.0, 0.0], [-1.0, 0.0, 0.0]);
        assert!(matches!(
            sweep_two(std::slice::from_ref(&arch), &c, &b, Height::Scaled, 1e-4),
            Err(RailError::Apart { .. })
        ));
        let (l, r) = (
            line([-1.0, 0.0, 0.0], [-3.0, 9.0, 0.0]),
            line([1.0, 0.0, 0.0], [3.0, 9.0, 0.0]),
        );
        let s = sweep_two(&[arch], &l, &r, Height::Kept, 1e-4).unwrap();
        assert!((s.point(0.5, 1.0)[2] - 1.0).abs() < 1e-6);
        assert!(sweep_two(&[], &l, &r, Height::Kept, 1e-4).is_err());
    }

    #[test]
    fn several_profiles_are_gone_through() {
        let (a, b) = (
            line([0.0; 3], [0.0, 4.0, 0.0]),
            line([2.0, 0.0, 0.0], [2.0, 4.0, 0.0]),
        );
        let bump = |y: f64, h: f64| through(move |t| [2.0 * t, y, h * (PI * t).sin()]);
        let all = [bump(4.0, 0.2), bump(0.0, 0.5), bump(1.5, 1.5)];
        let s = sweep_two(&all, &a, &b, Height::Scaled, 1e-3).unwrap();
        for (v, h) in [(0.0, 0.5), (0.375, 1.5), (1.0, 0.2)] {
            assert!((s.point(0.5, v)[2] - h).abs() < 1e-3, "{v}");
        }
        let twice = [bump(0.0, 0.5), bump(0.0, 0.7)];
        assert_eq!(
            sweep_two(&twice, &a, &b, Height::Scaled, 1e-3).unwrap_err(),
            RailError::Order { curve: 1 }
        );
    }

    #[test]
    fn guides_pull_a_loft() {
        let low = arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0, 0.0, PI);
        let high = arc(
            [0.0, 0.0, 3.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            0.0,
            PI,
        );
        let way = |a: f64, out: f64| {
            through(move |t| {
                let r = 1.0 + out * (PI * t).sin();
                [r * a.cos(), r * a.sin(), 3.0 * t]
            })
        };
        let guides = [way(PI, 0.1), way(1.2, 0.4), way(0.0, 0.0)];
        let sections = [low.clone(), high];
        let s = loft_guided(&sections, &guides, 1e-3).unwrap();
        for g in &guides {
            for i in 0..=10 {
                let p = g.point(g.param_at(i as f64 / 10.0));
                let near = (0..=300)
                    .flat_map(|a| (0..=100).map(move |b| (a, b)))
                    .map(|(a, b)| {
                        let (u, v) = s.param_at(a as f64 / 300.0, b as f64 / 100.0);
                        v3::dist(s.point(u, v), p)
                    })
                    .fold(f64::MAX, f64::min);
                assert!(near < 0.02, "{near}");
            }
        }
        for i in 0..=10 {
            let u = s.param_at(i as f64 / 10.0, 0.0).0;
            assert!(v3::dist(s.point(u, 0.0), low.point(u)) < 1e-3);
        }
        let off = [line([0.0, 5.0, 0.0], [0.0, 5.0, 3.0])];
        assert!(matches!(
            loft_guided(&sections, &off, 1e-3),
            Err(RailError::Apart { curve: 0, .. })
        ));
    }
}

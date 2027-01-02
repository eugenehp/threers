//! A surface a constant distance from another.

use super::{v3, NurbsSurface, V3};

/// Why a surface has no offset.
#[derive(Debug, Clone, PartialEq)]
pub enum OffsetError {
    /// A distance or a tolerance that is none.
    Size(f64),
    /// It curves more tightly than the distance: at `at` its radius is this.
    TooTight { radius: f64, at: V3 },
    /// It has no one direction there: a point, or a crease.
    Creased(V3),
    /// Not within the tolerance with any sensible number of pieces.
    NotWithin(f64),
}

impl std::fmt::Display for OffsetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OffsetError::Size(s) => write!(f, "an offset cannot be of {s}"),
            OffsetError::TooTight { radius, at } => write!(
                f,
                "the surface has a radius of {radius:.4} at {at:.3?}, less than the offset"
            ),
            OffsetError::Creased(at) => write!(f, "the surface has a crease or a tip at {at:.3?}"),
            OffsetError::NotWithin(t) => write!(f, "the offset cannot be had within {t}"),
        }
    }
}
impl std::error::Error for OffsetError {}

/// A place on the offset with its derivatives.
#[derive(Clone, Copy)]
struct Jet {
    p: V3,
    u: V3,
    v: V3,
}

struct Source<'a> {
    s: &'a NurbsSurface,
    d: f64,
    /// The directions of sides that are one point: low u, high u, low v, high
    /// v.
    tips: [Option<V3>; 4],
    u: (f64, f64),
    v: (f64, f64),
}

fn unit(a: V3) -> Option<V3> {
    v3::normalize(a)
}

impl Source<'_> {
    /// At a place, as seen from the cell that `toward` is in.
    fn at(&self, u: f64, v: f64, toward: [f64; 2]) -> Result<Jet, OffsetError> {
        // A hair inside, so that the derivatives are that cell's own.
        let inside = |a: f64, b: f64, h: f64| a + (b - a).signum() * h.min((b - a).abs());
        let (hu, hv) = (1e-9 * (self.u.1 - self.u.0), 1e-9 * (self.v.1 - self.v.0));
        let p = self.s.point(u, v);
        let tip = [u == self.u.0, u == self.u.1, v == self.v.0, v == self.v.1];
        let tip = (0..4)
            .filter(|&k| tip[k])
            .find_map(|k| Some((k, self.tips[k]?)));
        let far = if tip.is_some() { 1e2 } else { 1.0 };
        let (iu, iv) = (
            inside(u, toward[0], hu * far),
            inside(v, toward[1], hv * far),
        );
        let d = self.s.derivatives_fixed(iu, iv, 2);
        let (su, sv) = (d[1][0], d[0][1]);
        let cross = v3::cross(su, sv);
        let l = v3::norm(cross);
        if l <= 1e-12 * v3::norm(su) * v3::norm(sv) || l < 1e-200 {
            return Err(OffsetError::Creased(p));
        }
        let n = v3::scale(cross, 1.0 / l);
        let along = |a: V3, b: V3| {
            let c = v3::add(a, b);
            v3::scale(v3::sub(c, v3::scale(n, v3::dot(c, n))), self.d / l)
        };
        let nu = along(v3::cross(d[2][0], sv), v3::cross(su, d[1][1]));
        let nv = along(v3::cross(d[1][1], sv), v3::cross(su, d[0][2]));
        let place = v3::add(p, v3::scale(tip.map_or(n, |t| t.1), self.d));
        let (mut ou, mut ov) = (v3::add(su, nu), v3::add(sv, nv));
        // Along a side that is one point it goes nowhere.
        match tip {
            Some((0 | 1, _)) => ov = [0.0; 3],
            Some(_) => ou = [0.0; 3],
            None => {}
        }
        // Past the centre of its tighter curve it would be turned over.
        let m = self.shrunk(&d, n);
        if m.0 <= 1e-3 {
            return Err(OffsetError::TooTight { radius: m.1, at: p });
        }
        Ok(Jet {
            p: place,
            u: ou,
            v: ov,
        })
    }

    /// The least of what becomes of a length on the surface, and the radius
    /// that is due to.
    fn shrunk(&self, d: &[[V3; 3]; 3], n: V3) -> (f64, f64) {
        let [most, least] = bends(d, n);
        let k = if self.d > 0.0 { least } else { most };
        (1.0 + self.d * k, 1.0 / k.abs().max(1e-300))
    }
}

/// The two principal curvatures, the larger first: positive where the surface
/// curves away from its normal, as a ball's does.
fn bends(d: &[[V3; 3]; 3], n: V3) -> [f64; 2] {
    let (su, sv) = (d[1][0], d[0][1]);
    let (e, f, g) = (v3::dot(su, su), v3::dot(su, sv), v3::dot(sv, sv));
    let second = [d[2][0], d[1][1], d[0][2]].map(|a| -v3::dot(a, n));
    let det = (e * g - f * f).max(f64::MIN_POSITIVE);
    let gauss = (second[0] * second[2] - second[1] * second[1]) / det;
    let mean = 0.5 * (e * second[2] - 2.0 * f * second[1] + g * second[0]) / det;
    let root = (mean * mean - gauss).max(0.0).sqrt();
    [mean + root, mean - root]
}

/// The surface `distance` from another along its normal, the other way where
/// that is negative, within `tolerance`.
///
/// It has the same parameters: its point at `(u, v)` is straight over the
/// other's. So sides that ran along each other still do.
///
/// ```
/// use threers::nurbs::{construct, offset};
///
/// let pipe = construct::cylinder([0.0; 3], [0.0, 0.0, 1.0], 2.0, 5.0);
/// let wider = offset(&pipe, 0.5, 1e-6)?;
/// let p = wider.point(0.3, 0.7);
/// assert!((p[0].hypot(p[1]) - 2.5).abs() < 1e-6);
/// // The other way there is no more than its radius.
/// assert!(offset(&pipe, -2.5, 1e-6).is_err());
/// # Ok::<(), threers::nurbs::OffsetError>(())
/// ```
pub fn offset(
    surface: &NurbsSurface,
    distance: f64,
    tolerance: f64,
) -> Result<NurbsSurface, OffsetError> {
    const MOST: usize = 400;
    if !distance.is_finite() {
        return Err(OffsetError::Size(distance));
    }
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return Err(OffsetError::Size(tolerance));
    }
    if distance == 0.0 {
        return Ok(surface.clone());
    }
    let (u, v) = (surface.domain_u(), surface.domain_v());
    let tips = tips(surface)?;
    let source = Source {
        s: surface,
        d: distance,
        tips,
        u,
        v,
    };
    let mut us = surface.breakpoints_u();
    let mut vs = surface.breakpoints_v();
    // What it turns by there parts the two sides of its offset; a fifth of the
    // tolerance is let pass.
    crease(surface, &us, &vs, 0.2 * tolerance / distance.abs())?;
    for _ in 0..14 {
        let cells = Cells::new(&source, &us, &vs)?;
        let (split_u, split_v) = cells.wanting(&source, 0.5 * tolerance)?;
        if split_u.is_empty() && split_v.is_empty() {
            return Ok(cells.surface(0.01 * tolerance));
        }
        us = halved(&us, &split_u);
        vs = halved(&vs, &split_v);
        if us.len() > MOST || vs.len() > MOST || us.len() * vs.len() > 40_000 {
            break;
        }
    }
    Err(OffsetError::NotWithin(tolerance))
}

fn halved(at: &[f64], split: &[usize]) -> Vec<f64> {
    let mut out = Vec::with_capacity(at.len() + split.len());
    for (i, &t) in at.iter().enumerate() {
        out.push(t);
        if split.binary_search(&i).is_ok() {
            out.push(0.5 * (t + at[i + 1]));
        }
    }
    out
}

/// The directions of the sides that are one point.
fn tips(s: &NurbsSurface) -> Result<[Option<V3>; 4], OffsetError> {
    let (du, dv) = (s.domain_u(), s.domain_v());
    let size = v3::dist(s.point(du.0, dv.0), s.point(du.1, dv.1))
        .max(v3::dist(s.point(du.1, dv.0), s.point(du.0, dv.1)));
    let mut out = [None; 4];
    for (k, out) in out.iter_mut().enumerate() {
        let on = |t: f64, back: f64| {
            let (lo, hi) = (back, 1.0 - back);
            let (a, b) = match k {
                0 => (lo, t),
                1 => (hi, t),
                2 => (t, lo),
                _ => (t, hi),
            };
            (du.0 + (du.1 - du.0) * a, dv.0 + (dv.1 - dv.0) * b)
        };
        let point = |t: f64, back: f64| {
            let (u, v) = on(t, back);
            s.point(u, v)
        };
        let first = point(0.0, 0.0);
        if (1..=8).any(|i| v3::dist(point(f64::from(i) / 8.0, 0.0), first) > 1e-9 * (1.0 + size)) {
            continue;
        }
        let normals: Option<Vec<V3>> = (0..=8)
            .map(|i| {
                let (u, v) = on(f64::from(i) / 8.0, 1e-5);
                s.normal(u, v)
            })
            .collect();
        let normals = normals.ok_or(OffsetError::Creased(first))?;
        let sum = normals.iter().fold([0.0; 3], |a, n| v3::add(a, *n));
        let n = unit(sum).ok_or(OffsetError::Creased(first))?;
        if normals.iter().any(|m| v3::dist(*m, n) > 1e-3) {
            return Err(OffsetError::Creased(first));
        }
        *out = Some(n);
    }
    Ok(out)
}

/// Refuses a surface that turns by more than `least` at one of its knots.
fn crease(s: &NurbsSurface, us: &[f64], vs: &[f64], least: f64) -> Result<(), OffsetError> {
    let across = |at: &[f64], along: &[f64], along_u: bool| {
        for w in at.windows(3) {
            let h = 1e-10 * (w[2] - w[1]).min(w[1] - w[0]);
            for t in along
                .windows(2)
                .flat_map(|t| [0.2, 0.5, 0.8].map(|k| t[0] + (t[1] - t[0]) * k))
            {
                let n = |c: f64| {
                    if along_u {
                        s.normal(c, t)
                    } else {
                        s.normal(t, c)
                    }
                };
                if let (Some(a), Some(b)) = (n(w[1] - h), n(w[1] + h))
                    && v3::dist(a, b) > least
                {
                    let at = if along_u {
                        s.point(w[1], t)
                    } else {
                        s.point(t, w[1])
                    };
                    return Err(OffsetError::Creased(at));
                }
            }
        }
        Ok(())
    };
    across(us, vs, true)?;
    across(vs, us, false)
}

/// Bicubic pieces, each by its 16 control points.
struct Cells {
    nu: usize,
    nv: usize,
    control: Vec<[[V3; 4]; 4]>,
    us: Vec<f64>,
    vs: Vec<f64>,
}

impl Cells {
    fn new(s: &Source, us: &[f64], vs: &[f64]) -> Result<Cells, OffsetError> {
        let (nu, nv) = (us.len() - 1, vs.len() - 1);
        let mut control = Vec::with_capacity(nu * nv);
        for i in 0..nu {
            for j in 0..nv {
                control.push(cell(s, [us[i], us[i + 1]], [vs[j], vs[j + 1]])?);
            }
        }
        Ok(Cells {
            nu,
            nv,
            control,
            us: us.to_vec(),
            vs: vs.to_vec(),
        })
    }

    /// The spans to halve for every piece to be within `tolerance`.
    fn wanting(&self, s: &Source, tolerance: f64) -> Result<(Vec<usize>, Vec<usize>), OffsetError> {
        let (mut su, mut sv) = (vec![false; self.nu], vec![false; self.nv]);
        for i in 0..self.nu {
            for j in 0..self.nv {
                let c = &self.control[i * self.nv + j];
                let (u, v) = ([self.us[i], self.us[i + 1]], [self.vs[j], self.vs[j + 1]]);
                let middle = [0.5 * (u[0] + u[1]), 0.5 * (v[0] + v[1])];
                let off = |a: f64, b: f64| -> Result<f64, OffsetError> {
                    let at = |r: [f64; 2], t: f64| r[0] + (r[1] - r[0]) * t;
                    let right = s.at(at(u, a), at(v, b), middle)?.p;
                    Ok(v3::dist(bezier(c, a, b), right))
                };
                const IN: [f64; 3] = [0.21, 0.5, 0.79];
                let (mut along_u, mut along_v, mut both): (f64, f64, f64) = (0.0, 0.0, 0.0);
                for a in IN {
                    along_u = along_u.max(off(a, 0.0)?).max(off(a, 1.0)?);
                    along_v = along_v.max(off(0.0, a)?).max(off(1.0, a)?);
                    for b in IN {
                        both = both.max(off(a, b)?);
                    }
                }
                let inside = both > tolerance && along_u <= tolerance && along_v <= tolerance;
                su[i] |= along_u > tolerance || inside;
                sv[j] |= along_v > tolerance || inside;
            }
        }
        let list = |s: Vec<bool>| (0..s.len()).filter(|&i| s[i]).collect();
        Ok((list(su), list(sv)))
    }

    /// All of them as one surface. Where two run on into each other the points
    /// they share are left out, one knot each.
    fn surface(&self, tolerance: f64) -> NurbsSurface {
        let (mu, mv) = (3 * self.nu + 1, 3 * self.nv + 1);
        let at = |a: usize, b: usize| {
            let (i, j) = ((a / 3).min(self.nu - 1), (b / 3).min(self.nv - 1));
            self.control[i * self.nv + j][a - 3 * i][b - 3 * j]
        };
        let kept = |cuts: &[f64], across: usize, at: &dyn Fn(usize, usize) -> V3| {
            let n = cuts.len() - 1;
            let mut rows = vec![0];
            let mut knots = vec![cuts[0]; 4];
            for i in 1..=n {
                rows.extend([3 * i - 2, 3 * i - 1]);
                if i == n {
                    break;
                }
                let (h, k) = (cuts[i] - cuts[i - 1], cuts[i + 1] - cuts[i]);
                let smooth = (0..across).all(|b| {
                    let (p, q) = (at(3 * i - 1, b), at(3 * i + 1, b));
                    let on = v3::add(p, v3::scale(v3::sub(q, p), h / (h + k)));
                    v3::dist(on, at(3 * i, b)) <= tolerance
                });
                knots.extend([cuts[i]; 2]);
                if !smooth {
                    rows.push(3 * i);
                    knots.push(cuts[i]);
                }
            }
            rows.push(3 * n);
            knots.extend([cuts[n]; 4]);
            (rows, knots)
        };
        let (rows, knots_u) = kept(&self.us, mv, &at);
        let (columns, knots_v) = kept(&self.vs, mu, &|b, a| at(a, b));
        let mut control = Vec::with_capacity(rows.len() * columns.len());
        for &a in &rows {
            for &b in &columns {
                let p = at(a, b);
                control.push([p[0], p[1], p[2], 1.0]);
            }
        }
        let (nu, nv) = (rows.len(), columns.len());
        NurbsSurface::from_homogeneous(3, 3, knots_u, knots_v, nu, nv, control)
            .expect("its own knots go with its own points")
    }
}

/// One piece, by its corners and how it leaves them.
fn cell(s: &Source, u: [f64; 2], v: [f64; 2]) -> Result<[[V3; 4]; 4], OffsetError> {
    let mut out = [[[0.0; 3]; 4]; 4];
    let middle = [0.5 * (u[0] + u[1]), 0.5 * (v[0] + v[1])];
    let (hu, hv) = (u[1] - u[0], v[1] - v[0]);
    for (a, &cu) in u.iter().enumerate() {
        for (b, &cv) in v.iter().enumerate() {
            let j = s.at(cu, cv, middle)?;
            // The twist, from how the way along u changes along v.
            let step = 1e-4 * hv * if b == 0 { 1.0 } else { -1.0 };
            let near = s.at(cu, cv + step, middle)?;
            let twist = v3::scale(v3::sub(near.u, j.u), 1.0 / step);
            let (gu, gv) = (
                hu / 3.0 * if a == 0 { 1.0 } else { -1.0 },
                hv / 3.0 * if b == 0 { 1.0 } else { -1.0 },
            );
            let (i0, i1) = if a == 0 { (0, 1) } else { (3, 2) };
            let (j0, j1) = if b == 0 { (0, 1) } else { (3, 2) };
            out[i0][j0] = j.p;
            out[i1][j0] = v3::add(j.p, v3::scale(j.u, gu));
            out[i0][j1] = v3::add(j.p, v3::scale(j.v, gv));
            out[i1][j1] = v3::add(
                v3::add(out[i1][j0], v3::scale(j.v, gv)),
                v3::scale(twist, gu * gv),
            );
        }
    }
    Ok(out)
}

fn bezier(c: &[[V3; 4]; 4], a: f64, b: f64) -> V3 {
    let basis = |t: f64| {
        let s = 1.0 - t;
        [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t]
    };
    let (x, y) = (basis(a), basis(b));
    let mut p = [0.0; 3];
    for i in 0..4 {
        for j in 0..4 {
            p = v3::add(p, v3::scale(c[i][j], x[i] * y[j]));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::super::construct::{self, cylinder, sphere, torus};
    use super::super::NurbsCurve;
    use super::*;

    fn places(s: &NurbsSurface) -> impl Iterator<Item = (f64, f64)> + '_ {
        (0..=17).flat_map(move |i| {
            (0..=17).map(move |j| s.param_at(f64::from(i) / 17.0, f64::from(j) / 17.0))
        })
    }

    /// Straight over the surface, at the distance, everywhere.
    fn check(s: &NurbsSurface, d: f64, tolerance: f64) -> NurbsSurface {
        let o = offset(s, d, tolerance).unwrap();
        assert_eq!(o.domain_u(), s.domain_u());
        for (u, v) in places(s) {
            let Some(n) = s.normal(u, v) else { continue };
            let right = v3::add(s.point(u, v), v3::scale(n, d));
            let off = v3::dist(o.point(u, v), right);
            assert!(off < 1.05 * tolerance, "{off} at {u} {v}");
        }
        o
    }

    fn wave() -> NurbsSurface {
        let row = |y: f64, k: f64| {
            let p: Vec<V3> = (0..7)
                .map(|i| {
                    let x = f64::from(i);
                    [x, y, k * (x * 1.1 + y).sin()]
                })
                .collect();
            let knots = super::super::uniform_clamped_knots(3, 7);
            NurbsCurve::new(3, knots, &p, None).unwrap()
        };
        let rows = [row(0.0, 0.5), row(1.5, 0.2), row(3.0, 0.6), row(4.0, 0.1)];
        construct::loft(&rows, 3).unwrap()
    }

    #[test]
    fn known_shapes_stay_themselves() {
        check(
            &cylinder([1.0, 2.0, 3.0], [0.0, 1.0, 1.0], 2.0, 5.0),
            0.5,
            1e-6,
        );
        check(&torus([0.0; 3], [0.0, 0.0, 1.0], 5.0, 1.0), -0.4, 1e-5);
        let ball = check(&sphere([0.0; 3], 2.0), 1.0, 1e-5);
        // Its poles are points yet.
        let (u, v) = (ball.domain_u(), ball.domain_v());
        for v in [v.0, v.1] {
            let far = v3::dist(ball.point(u.0, v), ball.point(0.3 * u.0 + 0.7 * u.1, v));
            assert!(far < 1e-12, "{far}");
        }
        let flat = construct::plane([0.0; 3], [3.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
        let o = check(&flat, 1.0, 1e-9);
        assert!((o.point(0.5, 0.5)[2] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn a_free_surface_both_ways_and_back() {
        let s = wave();
        for d in [0.3, -0.3] {
            let o = check(&s, d, 1e-5);
            // Offset back, it is where it was.
            let back = offset(&o, -d, 1e-5).unwrap();
            for (u, v) in places(&s) {
                assert!(v3::dist(back.point(u, v), s.point(u, v)) < 1e-3);
            }
        }
        assert_eq!(offset(&s, 0.0, 1e-5).unwrap(), s);
    }

    #[test]
    fn what_has_no_offset_says_why() {
        let pipe = cylinder([0.0; 3], [0.0, 0.0, 1.0], 2.0, 5.0);
        let e = offset(&pipe, -2.5, 1e-6).unwrap_err();
        assert!(matches!(e, OffsetError::TooTight { radius, .. } if (radius - 2.0).abs() < 1e-6));
        assert!(matches!(
            offset(&wave(), 50.0, 1e-4),
            Err(OffsetError::TooTight { .. })
        ));
        let cone = construct::cone([0.0; 3], [0.0, 0.0, 1.0], 1.0, 1.0);
        assert!(matches!(
            offset(&cone, 0.1, 1e-4),
            Err(OffsetError::Creased(_))
        ));
        let bent = NurbsCurve::new(
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            &[[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            None,
        );
        let bent = construct::extrude(&bent.unwrap(), [0.0, 0.0, 1.0]);
        assert!(matches!(
            offset(&bent, 0.1, 1e-4),
            Err(OffsetError::Creased(_))
        ));
        assert!(offset(&pipe, f64::NAN, 1e-4).is_err() && offset(&pipe, 1.0, 0.0).is_err());
    }
}

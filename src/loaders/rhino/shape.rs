//! Rhino's curves and surfaces, by their own parameters: a trim or an edge
//! says which part of one it is by those.

use super::{fail, RhinoError};
use crate::brep::Surface;
use crate::nurbs::{construct, v3, NurbsCurve, NurbsSurface, V3, V4};

/// A curve. In a surface's parameters it is flat, `z` 0.
#[derive(Debug, Clone, PartialEq)]
pub enum RhinoCurve {
    Line {
        from: V3,
        to: V3,
        domain: (f64, f64),
    },
    Polyline {
        points: Vec<V3>,
        /// The parameter at each point.
        params: Vec<f64>,
    },
    /// `center + radius (cos a x + sin a y)`, `a` across `angle` as the
    /// parameter goes across `domain`.
    Arc {
        center: V3,
        x: V3,
        y: V3,
        radius: f64,
        angle: (f64, f64),
        domain: (f64, f64),
    },
    Nurbs(NurbsCurve),
    /// One after another, each across its span of `params`.
    Joined {
        pieces: Vec<RhinoCurve>,
        params: Vec<f64>,
    },
}

fn across(t: f64, from: (f64, f64), to: (f64, f64)) -> f64 {
    let w = from.1 - from.0;
    if w == 0.0 {
        return to.0;
    }
    // The far end exactly, which `to.0 + (to.1 - to.0)` need not be.
    if t == from.1 {
        return to.1;
    }
    to.0 + (to.1 - to.0) * ((t - from.0) / w)
}

impl RhinoCurve {
    pub fn domain(&self) -> (f64, f64) {
        match self {
            Self::Line { domain, .. } | Self::Arc { domain, .. } => *domain,
            Self::Polyline { params, .. } | Self::Joined { params, .. } => {
                (params[0], params[params.len() - 1])
            }
            Self::Nurbs(c) => c.domain(),
        }
    }

    /// The point at a parameter, held to the domain.
    pub fn point(&self, t: f64) -> V3 {
        let d = self.domain();
        let t = t.clamp(d.0, d.1);
        match self {
            Self::Line { from, to, domain } => {
                let s = across(t, *domain, (0.0, 1.0));
                [0, 1, 2].map(|k| from[k] * (1.0 - s) + to[k] * s)
            }
            Self::Polyline { points, params } => {
                let i = params
                    .partition_point(|&p| p <= t)
                    .clamp(1, params.len() - 1)
                    - 1;
                let s = across(t, (params[i], params[i + 1]), (0.0, 1.0));
                [0, 1, 2].map(|k| points[i][k] * (1.0 - s) + points[i + 1][k] * s)
            }
            Self::Arc {
                center,
                x,
                y,
                radius,
                angle,
                domain,
            } => {
                let (s, c) = across(t, *domain, *angle).sin_cos();
                let r = v3::add(v3::scale(*x, radius * c), v3::scale(*y, radius * s));
                v3::add(*center, r)
            }
            Self::Nurbs(c) => c.point(t),
            Self::Joined { pieces, params } => {
                let i = params.partition_point(|&p| p <= t).clamp(1, pieces.len()) - 1;
                let own = across(t, (params[i], params[i + 1]), pieces[i].domain());
                pieces[i].point(own)
            }
        }
    }

    /// Whether it is straight between its [`breaks`](Self::breaks).
    fn straight(&self) -> bool {
        match self {
            Self::Line { .. } | Self::Polyline { .. } => true,
            Self::Arc { .. } => false,
            Self::Nurbs(c) => c.degree() == 1,
            Self::Joined { pieces, .. } => pieces.iter().all(Self::straight),
        }
    }

    /// Where it is not smooth, with its ends.
    fn breaks(&self) -> Vec<f64> {
        match self {
            Self::Line { domain, .. } | Self::Arc { domain, .. } => vec![domain.0, domain.1],
            Self::Polyline { params, .. } => params.clone(),
            Self::Nurbs(c) => c.breakpoints(),
            Self::Joined { pieces, params } => pieces
                .iter()
                .enumerate()
                .flat_map(|(i, p)| {
                    let (from, to) = (p.domain(), (params[i], params[i + 1]));
                    p.breaks().into_iter().map(move |t| across(t, from, to))
                })
                .collect(),
        }
    }

    /// Parameters across `range` such that straight lines between their
    /// points are within `tolerance` of the curve.
    pub fn sample(&self, range: (f64, f64), tolerance: f64) -> Vec<f64> {
        let (lo, hi) = range;
        let mut knots = vec![lo];
        let least = 1e-12 * (hi - lo).abs();
        for b in self.breaks() {
            if b > knots[knots.len() - 1] + least && b < hi - least {
                knots.push(b);
            }
        }
        knots.push(hi);
        if self.straight() {
            return knots;
        }
        let mut out = vec![lo];
        for w in knots.windows(2) {
            // Twice at least, for a curve may cross its chord half way.
            self.halve(w[0], w[1], tolerance, 0, &mut out);
        }
        out
    }

    fn halve(&self, a: f64, b: f64, tolerance: f64, depth: u32, out: &mut Vec<f64>) {
        let m = 0.5 * (a + b);
        let (p, q) = (self.point(a), self.point(b));
        let off = |t: f64| {
            let r = v3::sub(self.point(t), p);
            let d = v3::sub(q, p);
            let l = v3::dot(d, d);
            let s = if l > 0.0 { v3::dot(r, d) / l } else { 0.0 };
            v3::norm(v3::sub(r, v3::scale(d, s.clamp(0.0, 1.0))))
        };
        let far = || {
            [0.25, 0.5, 0.75]
                .iter()
                .any(|s| off(a + (b - a) * s) > tolerance)
        };
        if m > a && m < b && depth < 12 && (depth < 2 || far()) {
            self.halve(a, m, tolerance, depth + 1, out);
            self.halve(m, b, tolerance, depth + 1, out);
        } else {
            out.push(b);
        }
    }

    /// The curve as lines within `tolerance` of it.
    pub fn points(&self, tolerance: f64) -> Vec<V3> {
        self.sample(self.domain(), tolerance)
            .into_iter()
            .map(|t| self.point(t))
            .collect()
    }

    /// The curve as splines, exactly, one after another. Their parameters
    /// are their own.
    pub fn nurbs(&self) -> Vec<NurbsCurve> {
        match self {
            Self::Line { from, to, .. } => vec![construct::line(*from, *to)],
            Self::Polyline { points, .. } => points
                .windows(2)
                .filter(|w| w[0] != w[1])
                .map(|w| construct::line(w[0], w[1]))
                .collect(),
            Self::Arc {
                center,
                x,
                y,
                radius,
                angle,
                ..
            } => vec![construct::arc(*center, *x, *y, *radius, angle.0, angle.1)],
            Self::Nurbs(c) => vec![c.clone()],
            Self::Joined { pieces, .. } => pieces.iter().flat_map(Self::nurbs).collect(),
        }
    }

    /// Its smooth parts, one after another.
    pub(super) fn pieces(&self) -> Vec<RhinoCurve> {
        match self {
            Self::Polyline { points, params } => (0..points.len() - 1)
                .filter(|&i| points[i] != points[i + 1])
                .map(|i| Self::Line {
                    from: points[i],
                    to: points[i + 1],
                    domain: (params[i], params[i + 1]),
                })
                .collect(),
            Self::Joined { pieces, .. } => pieces.iter().flat_map(Self::pieces).collect(),
            other => vec![other.clone()],
        }
    }

    /// The curve with every point put through a rigid move.
    pub(super) fn placed(&self, point: &impl Fn(V3) -> V3) -> RhinoCurve {
        let zero = point([0.0; 3]);
        let way = |v: V3| v3::sub(point(v), zero);
        match self {
            Self::Line { from, to, domain } => Self::Line {
                from: point(*from),
                to: point(*to),
                domain: *domain,
            },
            Self::Polyline { points, params } => Self::Polyline {
                points: points.iter().map(|&p| point(p)).collect(),
                params: params.clone(),
            },
            Self::Arc {
                center,
                x,
                y,
                radius,
                angle,
                domain,
            } => Self::Arc {
                center: point(*center),
                x: way(*x),
                y: way(*y),
                radius: *radius,
                angle: *angle,
                domain: *domain,
            },
            Self::Nurbs(c) => {
                let moved = c.homogeneous().iter().map(|h| {
                    let p = point([h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
                    [p[0] * h[3], p[1] * h[3], p[2] * h[3], h[3]]
                });
                Self::Nurbs(NurbsCurve::from_homogeneous_unchecked(
                    c.degree(),
                    c.knots().to_vec(),
                    moved.collect(),
                ))
            }
            Self::Joined { pieces, params } => Self::Joined {
                pieces: pieces.iter().map(|p| p.placed(point)).collect(),
                params: params.clone(),
            },
        }
    }
}

/// A surface over two parameters.
#[derive(Debug, Clone, PartialEq)]
pub enum RhinoSurface {
    /// `origin + x s + y t`, `s` and `t` across `extents` as the parameters
    /// go across `domains`.
    Plane {
        origin: V3,
        x: V3,
        y: V3,
        domains: [(f64, f64); 2],
        extents: [(f64, f64); 2],
    },
    /// `curve` turned about `axis` through `from`, by `angle` as `u` goes
    /// across `turn`; `v` along the curve. `swapped`, `u` and `v` are the
    /// other way about.
    Revolution {
        from: V3,
        axis: V3,
        angle: (f64, f64),
        turn: (f64, f64),
        curve: Box<RhinoCurve>,
        swapped: bool,
    },
    /// `base + a(u) + b(v)`: one curve carried along another.
    Sum {
        base: V3,
        a: Box<RhinoCurve>,
        b: Box<RhinoCurve>,
    },
    Nurbs(Box<NurbsSurface>),
}

/// A surface as the solids here have it, and how to come near its
/// parameters from Rhino's: `at + by · p`, `p` swapped first if it says so.
pub(super) struct Laid {
    pub surface: Surface,
    pub swap: bool,
    pub by: [f64; 2],
    pub at: [f64; 2],
}

impl Laid {
    pub(super) fn near(&self, p: [f64; 2]) -> [f64; 2] {
        let p = if self.swap { [p[1], p[0]] } else { p };
        [0, 1].map(|k| self.at[k] + self.by[k] * p[k])
    }

    fn straight(surface: Surface) -> Self {
        Laid {
            surface,
            swap: false,
            by: [1.0; 2],
            at: [0.0; 2],
        }
    }

    /// From `from` in each of Rhino's parameters, swapped, onto `to`.
    fn onto(surface: Surface, swap: bool, from: [(f64, f64); 2], to: [(f64, f64); 2]) -> Self {
        let by = [0, 1].map(|k| (to[k].1 - to[k].0) / (from[k].1 - from[k].0));
        Laid {
            surface,
            swap,
            by,
            at: [0, 1].map(|k| to[k].0 - by[k] * from[k].0),
        }
    }
}

fn turned(p: V3, from: V3, axis: V3, angle: f64) -> V3 {
    let r = v3::sub(p, from);
    let h = v3::scale(axis, v3::dot(r, axis));
    let x = v3::sub(r, h);
    let (s, c) = angle.sin_cos();
    let round = v3::add(v3::scale(x, c), v3::scale(v3::cross(axis, x), s));
    v3::add(from, v3::add(h, round))
}

impl RhinoSurface {
    pub fn domains(&self) -> [(f64, f64); 2] {
        match self {
            Self::Plane { domains, .. } => *domains,
            Self::Revolution {
                turn,
                curve,
                swapped,
                ..
            } => {
                if *swapped {
                    [curve.domain(), *turn]
                } else {
                    [*turn, curve.domain()]
                }
            }
            Self::Sum { a, b, .. } => [a.domain(), b.domain()],
            Self::Nurbs(s) => [s.domain_u(), s.domain_v()],
        }
    }

    pub fn point(&self, u: f64, v: f64) -> V3 {
        match self {
            Self::Plane {
                origin,
                x,
                y,
                domains,
                extents,
            } => {
                let s = across(u, domains[0], extents[0]);
                let t = across(v, domains[1], extents[1]);
                v3::add(*origin, v3::add(v3::scale(*x, s), v3::scale(*y, t)))
            }
            Self::Revolution {
                from,
                axis,
                angle,
                turn,
                curve,
                swapped,
            } => {
                let (t, s) = if *swapped { (v, u) } else { (u, v) };
                turned(curve.point(s), *from, *axis, across(t, *turn, *angle))
            }
            Self::Sum { base, a, b } => v3::add(*base, v3::add(a.point(u), b.point(v))),
            Self::Nurbs(s) => s.point(u, v),
        }
    }

    /// The normal, `u` by `v`; `None` where there is none.
    pub fn normal(&self, u: f64, v: f64) -> Option<V3> {
        let d = self.domains();
        let along = |k: usize| {
            let t = [u, v][k];
            let h = 1e-5 * (d[k].1 - d[k].0);
            let (lo, hi) = ((t - h).max(d[k].0), (t + h).min(d[k].1));
            let at = |t: f64| {
                if k == 0 {
                    self.point(t, v)
                } else {
                    self.point(u, t)
                }
            };
            v3::scale(v3::sub(at(hi), at(lo)), 1.0 / (hi - lo))
        };
        let (a, b) = (along(0), along(1));
        let n = v3::cross(a, b);
        (v3::norm(n) > 1e-9 * v3::norm(a) * v3::norm(b)).then(|| v3::normalize(n))?
    }

    /// The surface as a spline, exactly, over its own domain: every point is
    /// on it, though not all at the same parameters.
    pub fn nurbs(&self) -> Result<NurbsSurface, RhinoError> {
        let to = self.domains();
        let made = match self {
            Self::Nurbs(s) => return Ok((**s).clone()),
            Self::Plane { x, y, extents, .. } => {
                let o = self.point(to[0].0, to[1].0);
                let w = |k: usize| extents[k].1 - extents[k].0;
                construct::plane(o, v3::scale(*x, w(0)), v3::scale(*y, w(1)))
            }
            Self::Revolution {
                from,
                axis,
                angle,
                curve,
                swapped,
                ..
            } => {
                let start = curve.placed(&|p| turned(p, *from, *axis, angle.0));
                let s = construct::revolve(&one(&start)?, *from, *axis, angle.1 - angle.0);
                // `revolve` has the curve along one of its parameters.
                let first = s.point(s.domain_u().1, s.domain_v().0);
                let end = start.point(start.domain().1);
                let along_u =
                    v3::dist(first, end) < v3::dist(s.point(s.domain_u().0, s.domain_v().1), end);
                if along_u == *swapped {
                    s
                } else {
                    transposed(&s)
                }
            }
            Self::Sum { base, a, b } => {
                let (a, b) = (one(a)?, one(b)?);
                let grid: Vec<V4> = a
                    .homogeneous()
                    .iter()
                    .flat_map(|p| {
                        b.homogeneous().iter().map(move |q| {
                            let w = p[3] * q[3];
                            let c = |k: usize| p[k] * q[3] + q[k] * p[3] + base[k] * w;
                            [c(0), c(1), c(2), w]
                        })
                    })
                    .collect();
                spline(
                    [a.degree(), b.degree()],
                    [a.knots().to_vec(), b.knots().to_vec()],
                    [a.n_control(), b.n_control()],
                    grid,
                )?
            }
        };
        let stretch = |k: &[f64], from: (f64, f64), to: (f64, f64)| -> Vec<f64> {
            k.iter().map(|&t| across(t, from, to)).collect()
        };
        spline(
            [made.degree_u(), made.degree_v()],
            [
                stretch(made.knots_u(), made.domain_u(), to[0]),
                stretch(made.knots_v(), made.domain_v(), to[1]),
            ],
            [made.n_u(), made.n_v()],
            made.homogeneous().to_vec(),
        )
    }

    /// The surface as a solid's: a plane, cylinder, cone, sphere or torus
    /// where it is one.
    pub(super) fn laid(&self) -> Result<Laid, RhinoError> {
        if let Some(l) = self.known() {
            return Ok(l);
        }
        let s = self.nurbs()?;
        // A flat patch is a plane.
        let (du, dv) = (s.domain_u(), s.domain_v());
        let (u, v) = (0.5 * (du.0 + du.1), 0.5 * (dv.0 + dv.1));
        if let Some(n) = s.normal(u, v) {
            let o = s.point(u, v);
            let grid = (0..s.n_u()).flat_map(|i| (0..s.n_v()).map(move |j| (i, j)));
            let (mut off, mut size): (f64, f64) = (0.0, 0.0);
            for (i, j) in grid {
                let d = v3::sub(s.control_point(i, j), o);
                off = off.max(v3::dot(d, n).abs());
                size = size.max(v3::norm(d));
            }
            if off <= 1e-10 * size {
                return Ok(Laid::straight(Surface::plane(o, n)));
            }
        }
        // Its parameters stretched to its size: what is laid out in them
        // then has its shape.
        let d = [du, dv];
        let long = [0, 1].map(|k| {
            let at = |t: f64, o: f64| {
                let o = d[1 - k].0 + (d[1 - k].1 - d[1 - k].0) * o;
                let t = d[k].0 + (d[k].1 - d[k].0) * t;
                if k == 0 {
                    s.point(t, o)
                } else {
                    s.point(o, t)
                }
            };
            let lines = [0.1, 0.5, 0.9].map(|o| {
                let step = |i: i32| v3::dist(at(i as f64 / 32.0, o), at((i + 1) as f64 / 32.0, o));
                (0..32).map(step).sum::<f64>()
            });
            lines.into_iter().fold(0.0, f64::max)
        });
        if long.iter().any(|&l| l <= 0.0 || !l.is_finite()) {
            return fail("a surface without a size");
        }
        let to = [(0.0, long[0]), (0.0, long[1])];
        let knots = |k: &[f64], i: usize| k.iter().map(|&t| across(t, d[i], to[i])).collect();
        let s = spline(
            [s.degree_u(), s.degree_v()],
            [knots(s.knots_u(), 0), knots(s.knots_v(), 1)],
            [s.n_u(), s.n_v()],
            s.homogeneous().to_vec(),
        )?;
        Ok(Laid::onto(Surface::Nurbs(Box::new(s)), false, d, to))
    }

    fn known(&self) -> Option<Laid> {
        use std::f64::consts::FRAC_PI_2;
        match self {
            Self::Plane { origin, x, y, .. } => {
                Some(Laid::straight(Surface::plane(*origin, v3::cross(*x, *y))))
            }
            Self::Revolution {
                from,
                axis,
                angle,
                turn,
                curve,
                swapped,
            } => {
                // A point's height along the axis and its way out from it.
                let split = |p: V3| {
                    let r = v3::sub(p, *from);
                    let h = v3::dot(r, *axis);
                    (h, v3::sub(r, v3::scale(*axis, h)))
                };
                let on = |h: f64| v3::add(*from, v3::scale(*axis, h));
                let near = |a: f64, b: f64, size: f64| (a - b).abs() <= 1e-9 * size;
                let given = [*turn, curve.domain()];
                match &**curve {
                    RhinoCurve::Line { from: a, to: b, .. } => {
                        let ((ha, ra), (hb, rb)) = (split(*a), split(*b));
                        let (la, lb) = (v3::norm(ra), v3::norm(rb));
                        let size = la + lb + (hb - ha).abs();
                        // Its ends out the same way, so that the line meets
                        // the axis or runs beside it.
                        let far = if la > lb { ra } else { rb };
                        let x = v3::normalize(far)?;
                        if v3::norm(v3::cross(ra, rb)) > 1e-9 * size * size
                            || v3::dot(ra, rb) < -1e-9 * size * size
                        {
                            return None;
                        }
                        if near(ha, hb, size) {
                            return Some(Laid::straight(Surface::plane(on(ha), *axis)));
                        }
                        if near(la, lb, size) {
                            let s = Surface::Cylinder {
                                origin: on(ha),
                                axis: *axis,
                                x_dir: x,
                                radius: la,
                            };
                            return Some(Laid::onto(s, *swapped, given, [*angle, (0.0, hb - ha)]));
                        }
                        // The apex, and the way it opens as the cone's axis:
                        // `u` turns the other way where that is against ours.
                        let apex = ha - la * (hb - ha) / (lb - la);
                        let opens = (hb - ha) * (lb - la) > 0.0;
                        let s = Surface::Cone {
                            apex: on(apex),
                            axis: if opens { *axis } else { v3::scale(*axis, -1.0) },
                            x_dir: x,
                            half_angle: ((lb - la) / (hb - ha)).abs().atan(),
                        };
                        let sign = if opens { 1.0 } else { -1.0 };
                        let to = [
                            (sign * angle.0, sign * angle.1),
                            (sign * (ha - apex), sign * (hb - apex)),
                        ];
                        Some(Laid::onto(s, *swapped, given, to))
                    }
                    RhinoCurve::Arc {
                        center,
                        x,
                        y,
                        radius,
                        angle: arc,
                        ..
                    } => {
                        let (h, out) = split(*center);
                        let size = radius + v3::norm(out);
                        // The arc lies in a plane with the axis.
                        let side = v3::cross(*x, *y);
                        if v3::dot(side, *axis).abs() > 1e-9
                            || v3::dot(side, out).abs() > 1e-9 * size
                        {
                            return None;
                        }
                        let major = v3::norm(out);
                        let ball = major <= 1e-9 * size;
                        // Out from the axis in that plane, on the arc's side.
                        let middle = curve.point(0.5 * (given[1].0 + given[1].1));
                        let x_dir = if ball {
                            v3::normalize(split(middle).1)?
                        } else {
                            v3::normalize(out)?
                        };
                        // The arc's angle as one from `x_dir` towards the axis.
                        let lean = v3::dot(*x, *axis).atan2(v3::dot(*x, x_dir));
                        let way = v3::dot(
                            *y,
                            v3::sub(v3::scale(*axis, lean.cos()), v3::scale(x_dir, lean.sin())),
                        );
                        let to = |a: f64| lean + way.signum() * a;
                        let mut across = (to(arc.0), to(arc.1));
                        let s = if ball {
                            // Half a circle at most, on one side of the axis.
                            let mid = 0.5 * (across.0 + across.1);
                            let whole = std::f64::consts::TAU;
                            let back = whole * (mid / whole).round();
                            across = (across.0 - back, across.1 - back);
                            if across.0.abs().max(across.1.abs()) > FRAC_PI_2 + 1e-9 {
                                return None;
                            }
                            Surface::Sphere {
                                center: on(h),
                                axis: *axis,
                                x_dir,
                                radius: *radius,
                            }
                        } else if major > *radius {
                            Surface::Torus {
                                center: on(h),
                                axis: *axis,
                                x_dir,
                                major,
                                minor: *radius,
                            }
                        } else {
                            return None;
                        };
                        Some(Laid::onto(s, *swapped, given, [*angle, across]))
                    }
                    _ => None,
                }
            }
            Self::Sum { base, a, b } => {
                let (line, arc, swap) = match (&**a, &**b) {
                    (l @ RhinoCurve::Line { .. }, c @ RhinoCurve::Arc { .. }) => (l, c, true),
                    (c @ RhinoCurve::Arc { .. }, l @ RhinoCurve::Line { .. }) => (l, c, false),
                    _ => return None,
                };
                let (
                    RhinoCurve::Line { from, to, .. },
                    RhinoCurve::Arc {
                        center,
                        x,
                        y,
                        radius,
                        angle,
                        ..
                    },
                ) = (line, arc)
                else {
                    return None;
                };
                let axis = v3::normalize(v3::cross(*x, *y))?;
                let way = v3::sub(*to, *from);
                let h = v3::dot(way, axis);
                if v3::norm(v3::sub(way, v3::scale(axis, h))) > 1e-9 * v3::norm(way) {
                    return None;
                }
                let s = Surface::Cylinder {
                    origin: v3::add(*base, v3::add(*center, *from)),
                    axis,
                    x_dir: *x,
                    radius: *radius,
                };
                let given = [arc.domain(), line.domain()];
                Some(Laid::onto(s, swap, given, [*angle, (0.0, h)]))
            }
            Self::Nurbs(_) => None,
        }
    }
}

/// A smooth curve as one spline.
fn one(c: &RhinoCurve) -> Result<NurbsCurve, RhinoError> {
    let mut all = c.nurbs();
    let Some(mut whole) = (!all.is_empty()).then(|| all.remove(0)) else {
        return fail("a curve of no length");
    };
    // End to end: the degrees made one, the knots run on, the shared point
    // written once.
    for next in all {
        let p = whole.degree().max(next.degree());
        let (a, b) = (
            crate::nurbs::knot::elevate_degree(&whole, p - whole.degree()),
            crate::nurbs::knot::elevate_degree(&next, p - next.degree()),
        );
        let (ea, sb) = (a.homogeneous()[a.n_control() - 1], b.homogeneous()[0]);
        let clamped = |k: &[f64]| k[0] == k[p] && k[k.len() - 1] == k[k.len() - 1 - p];
        if !clamped(a.knots()) || !clamped(b.knots()) {
            return fail("a joined curve of splines without ends");
        }
        let scale = ea[3] / sb[3];
        let shift = a.domain().1 - b.domain().0;
        let mut knots = a.knots()[..a.knots().len() - 1].to_vec();
        knots.extend(b.knots()[p + 1..].iter().map(|k| k + shift));
        let mut cw = a.homogeneous().to_vec();
        cw.extend(b.homogeneous()[1..].iter().map(|h| h.map(|c| c * scale)));
        whole = NurbsCurve::from_homogeneous(p, knots, cw)
            .map_err(|e| RhinoError(format!("a joined curve: {e:?}")))?;
    }
    Ok(whole)
}

pub(super) fn spline(
    degree: [usize; 2],
    knots: [Vec<f64>; 2],
    n: [usize; 2],
    control: Vec<V4>,
) -> Result<NurbsSurface, RhinoError> {
    let [ku, kv] = knots;
    NurbsSurface::from_homogeneous(degree[0], degree[1], ku, kv, n[0], n[1], control)
        .map_err(|e| RhinoError(format!("a spline surface: {e:?}")))
}

fn transposed(s: &NurbsSurface) -> NurbsSurface {
    let (nu, nv) = (s.n_u(), s.n_v());
    let grid = (0..nv)
        .flat_map(|j| (0..nu).map(move |i| s.homogeneous()[i * nv + j]))
        .collect();
    let knots = [s.knots_v().to_vec(), s.knots_u().to_vec()];
    spline([s.degree_v(), s.degree_u()], knots, [nv, nu], grid).unwrap_or_else(|_| s.clone())
}

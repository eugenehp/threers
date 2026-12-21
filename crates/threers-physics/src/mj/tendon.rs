//! Tendons (`mj_tendon` in `engine_core_smooth.c`): lengths, moments, and
//! the planar wrapping underneath (`engine_util_misc.c`) — around one
//! sphere or cylinder, along a chain of cylinders with no site between
//! them, off a spool the tendon winds on, and over frictional (capstan)
//! bends, which split a tendon into segments of their own tension.

use super::forward::{poly_force, x_poly_force};
use super::math::*;
use super::model::{GeomType, JointType, Model, Tendon, TensionRef, Trn, Wrap};
use super::{sleep, Data};
use std::f64::consts::PI;

type P2 = [f64; 2];

fn det2(p: P2, q: P2) -> f64 {
    p[0] * q[1] - p[1] * q[0]
}

fn dot2(p: P2, q: P2) -> f64 {
    p[0] * q[0] + p[1] * q[1]
}

/// The signed angle swept from `p` to `q` around the origin, in (−π, π].
fn winding_angle(p: P2, q: P2) -> f64 {
    det2(p, q).atan2(dot2(p, q))
}

/// `mju_normalize` of a 2-vector.
fn normalize2(v: P2) -> P2 {
    let n = dot2(v, v).sqrt();
    if n < MINVAL {
        [1.0, 0.0]
    } else {
        let inv = 1.0 / n;
        [v[0] * inv, v[1] * inv]
    }
}

/// `mju_round`: half away from zero, clamped to an int.
fn mju_round(x: f64) -> f64 {
    x.round().clamp(i32::MIN as f64, i32::MAX as f64)
}

// ---- one sphere or cylinder

fn is_intersect(p1: P2, p2: P2, p3: P2, p4: P2) -> bool {
    let u = [p2[0] - p1[0], p2[1] - p1[1]];
    let v = [p4[0] - p3[0], p4[1] - p3[1]];
    let det = v[1] * u[0] - v[0] * u[1];
    if det.abs() < MINVAL {
        return false;
    }
    let s = if det > 0.0 { 1.0 } else { -1.0 };
    let w = [p1[0] - p3[0], p1[1] - p3[1]];
    let d = [p2[0] - p4[0], p2[1] - p4[1]];
    let a0 = (v[0] * w[1] - v[1] * w[0]) * s;
    let a1 = (v[0] * d[1] - v[1] * d[0]) * s;
    let b0 = (u[0] * w[1] - u[1] * w[0]) * s;
    let b1 = (u[0] * d[1] - u[1] * d[0]) * s;
    a0 >= 0.0 && a1 < 0.0 && b0 >= 0.0 && b1 < 0.0
}

fn length_circle(p0: P2, p1: P2, ind: bool, radius: f64) -> f64 {
    let cross = det2(p1, p0);
    let mut angle = cross.abs().atan2(dot2(p0, p1));
    if angle > 1e-6 && ((cross > 0.0 && ind) || (cross < 0.0 && !ind)) {
        angle = 2.0 * PI - angle;
    }
    radius * angle
}

/// The octant of `atan2(y, x)`, when it has one (`winding_octant`).
fn winding_octant(y: f64, x: f64) -> Option<i32> {
    if y > 0.0 {
        if x >= 0.0 {
            return Some(if y <= x { 0 } else { 1 });
        } else if x < 0.0 {
            return Some(if y >= -x { 2 } else { 3 });
        }
    } else if y < 0.0 {
        if x >= 0.0 {
            return Some(if -y <= x { -1 } else { -2 });
        } else if x < 0.0 {
            return Some(if -y >= -x { -3 } else { -4 });
        }
    } else if y == 0.0 && x > 0.0 {
        return Some(0);
    }
    None
}

/// The winding of end0 → side → end1 around the centre, when the side site
/// makes the path wrap (`wrap_side_winding`).
fn wrap_side_winding(e0: P2, e1: P2, side: P2, clear: bool) -> Option<f64> {
    let (y1, x1) = (det2(e0, side), dot2(e0, side));
    let (y2, x2) = (det2(side, e1), dot2(side, e1));
    if clear {
        // A clear segment wraps only if it winds otherwise than the
        // polyline does; octants settle it without an arctangent.
        let (y3, x3) = (det2(e0, e1), dot2(e0, e1));
        let diff = match (
            winding_octant(y1, x1),
            winding_octant(y2, x2),
            winding_octant(y3, x3),
        ) {
            (Some(a), Some(b), Some(c)) => Some(a + b - c),
            _ => None,
        };
        if diff.is_some_and(|d| (-2..=1).contains(&d)) {
            return None;
        }
        let w = y1.atan2(x1) + y2.atan2(x2);
        if diff.is_none_or(|d| d < 6 && d > -7) && (w - y3.atan2(x3)).abs() < PI {
            return None;
        }
        return Some(w);
    }
    Some(y1.atan2(x1) + y2.atan2(x2))
}

/// The circle's two tangent points and the arc between them, negative
/// when the path does not touch it (`wrap_circle`).
fn wrap_circle(pnt: &mut [f64; 4], end: &[f64; 4], side: Option<P2>, radius: f64) -> f64 {
    let (e0, e1) = ([end[0], end[1]], [end[2], end[3]]);
    let sqlen0 = end[0] * end[0] + end[1] * end[1];
    let sqlen1 = end[2] * end[2] + end[3] * end[3];
    let sqrad = radius * radius;
    if sqlen0 < sqrad || sqlen1 < sqrad || radius < MINVAL {
        return -1.0;
    }
    let dif = [end[2] - end[0], end[3] - end[1]];
    let dd = dif[0] * dif[0] + dif[1] * dif[1];
    if dd < MINVAL {
        return -1.0;
    }
    let mut a = -(dif[0] * end[0] + dif[1] * end[1]) / dd;
    if a < 0.0 {
        a = 0.0;
    } else if a > 1.0 {
        a = 1.0;
    }
    let tmp = [a * dif[0] + end[0], a * dif[1] + end[1]];
    let clear = tmp[0] * tmp[0] + tmp[1] * tmp[1] > sqrad;
    let tangents = |sgn: f64, sqrt0: f64, sqrt1: f64| -> [P2; 2] {
        [
            [
                (end[0] * sqrad + sgn * radius * end[1] * sqrt0) / sqlen0,
                (end[1] * sqrad - sgn * radius * end[0] * sqrt0) / sqlen0,
            ],
            [
                (end[2] * sqrad - sgn * radius * end[3] * sqrt1) / sqlen1,
                (end[3] * sqrad + sgn * radius * end[2] * sqrt1) / sqlen1,
            ],
        ]
    };
    if let Some(side) = side {
        // The path winds as the polyline through the side point does.
        let Some(wside) = wrap_side_winding(e0, e1, side, clear) else {
            return -1.0;
        };
        let sqrt0 = (sqlen0 - sqrad).sqrt();
        let sqrt1 = (sqlen1 - sqrad).sqrt();
        let [t0, t1] = tangents(if wside > 0.0 { -1.0 } else { 1.0 }, sqrt0, sqrt1);
        *pnt = [t0[0], t0[1], t1[0], t1[1]];
        if is_intersect(e0, t0, e1, t1) {
            return -1.0;
        }
        let arc = wside - winding_angle(e0, t0) - winding_angle(t1, e1);
        return radius * arc.abs();
    }
    if clear {
        return -1.0;
    }
    let sqrt0 = (sqlen0 - sqrad).sqrt();
    let sqrt1 = (sqlen1 - sqrad).sqrt();
    let mut sol = [[[0.0; 2]; 2]; 2];
    let mut good = [0.0; 2];
    let mut isect = [false; 2];
    for i in 0..2 {
        sol[i] = tangents(if i == 0 { 1.0 } else { -1.0 }, sqrt0, sqrt1);
        let tx = sol[i][0][0] - sol[i][1][0];
        let ty = sol[i][0][1] - sol[i][1][1];
        good[i] = -(tx * tx + ty * ty);
        isect[i] = is_intersect(e0, sol[i][0], e1, sol[i][1]);
        if isect[i] {
            good[i] = -10000.0;
        }
    }
    let i = if good[0] > good[1] { 0 } else { 1 };
    if isect[i] {
        return -1.0;
    }
    *pnt = [sol[i][0][0], sol[i][0][1], sol[i][1][0], sol[i][1][1]];
    length_circle(sol[i][0], sol[i][1], i == 1, radius)
}

/// The path bent at one point inside the circle (`wrap_inside`): 0 when
/// it is, negative when the ends see each other.
fn wrap_inside(pnt: &mut [f64; 4], end: &[f64; 4], radius: f64) -> f64 {
    let (e0, e1) = ([end[0], end[1]], [end[2], end[3]]);
    let len0 = dot2(e0, e0).sqrt();
    let len1 = dot2(e1, e1).sqrt();
    let dif = [end[2] - end[0], end[3] - end[1]];
    let dd = dif[0] * dif[0] + dif[1] * dif[1];
    if len0 <= radius || len1 <= radius || radius < MINVAL || len0 < MINVAL || len1 < MINVAL {
        return -1.0;
    }
    if dd > MINVAL {
        let a = -(dif[0] * end[0] + dif[1] * end[1]) / dd;
        if a > 0.0 && a < 1.0 {
            let t = [end[0] + dif[0] * a, end[1] + dif[1] * a];
            if dot2(t, t).sqrt() <= radius {
                return -1.0;
            }
        }
    }
    // Should the iteration fail: the average.
    let avg = normalize2([(end[0] + end[2]) / 2.0, (end[1] + end[3]) / 2.0]);
    *pnt = [
        avg[0] * radius,
        avg[1] * radius,
        avg[0] * radius,
        avg[1] * radius,
    ];
    // asin(A z) + asin(B z) − 2 asin(z) + G = 0, by Newton on phi = asin z.
    let a = radius / len0;
    let b = radius / len1;
    let cos_g = (len0 * len0 + len1 * len1 - dd) / (2.0 * len0 * len1);
    if cos_g < -1.0 + MINVAL {
        return -1.0;
    } else if cos_g > 1.0 - MINVAL {
        return 0.0;
    }
    let g = cos_g.acos();
    let mut phi = PI / 2.0;
    let mut z = phi.sin();
    let mut f = (a * z).asin() + (b * z).asin() - 2.0 * phi + g;
    if f > 0.0 {
        return 0.0;
    }
    let mut iter = 0;
    while iter < 20 && f.abs() > 1e-6 {
        let df = phi.cos()
            * (a / f64::max(MINVAL, (1.0 - z * z * a * a).sqrt())
                + b / f64::max(MINVAL, (1.0 - z * z * b * b).sqrt()))
            - 2.0;
        if df > -MINVAL {
            return 0.0;
        }
        let phi1 = phi - f / df;
        if phi1 > phi {
            return 0.0;
        }
        phi = phi1;
        z = phi.sin();
        f = (a * z).asin() + (b * z).asin() - 2.0 * phi + g;
        if f > 1e-6 {
            return 0.0;
        }
        iter += 1;
    }
    if iter >= 20 {
        return 0.0;
    }
    let (vec, ang) = if end[0] * end[3] - end[1] * end[2] > 0.0 {
        (e0, phi - (a * z).asin())
    } else {
        (e1, phi - (b * z).asin())
    };
    let vec = normalize2(vec);
    pnt[0] = radius * (ang.cos() * vec[0] - ang.sin() * vec[1]);
    pnt[1] = radius * (ang.sin() * vec[0] + ang.cos() * vec[1]);
    pnt[2] = pnt[0];
    pnt[3] = pnt[1];
    0.0
}

/// The path from `x0` to `x1` around a sphere or a cylinder's axis
/// (`mju_wrapGeom`): its two tangent points, the length between them, and
/// the angle the path turns there (0 for an inside wrap's bounce).
fn wrap_geom(
    x0: V3,
    x1: V3,
    xpos: V3,
    xmat: &M3,
    radius: f64,
    cylinder: bool,
    side: Option<V3>,
) -> Option<([V3; 2], f64, f64)> {
    let p0 = mat_t_vec(xmat, sub(x0, xpos));
    let p1 = mat_t_vec(xmat, sub(x1, xpos));
    const MINSQ: f64 = MINVAL * MINVAL;
    if dot(p0, p0) < MINSQ || dot(p1, p1) < MINSQ {
        return None;
    }
    let (a0, a1) = if !cylinder {
        let mut a0 = p0;
        normalize(&mut a0);
        let mut nrm = cross(p0, p1);
        if normalize(&mut nrm) < MINVAL {
            let mut i = 0;
            if a0[1].abs() > a0[0].abs() && a0[1].abs() > a0[2].abs() {
                i = 1;
            }
            if a0[2].abs() > a0[0].abs() && a0[2].abs() > a0[1].abs() {
                i = 2;
            }
            let mut a1 = [1.0; 3];
            a1[i] = 0.0;
            nrm = cross(a0, a1);
            normalize(&mut nrm);
        }
        let mut a1 = cross(nrm, a0);
        normalize(&mut a1);
        (a0, a1)
    } else {
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
    };
    let dd = [dot(p0, a0), dot(p0, a1), dot(p1, a0), dot(p1, a1)];
    let mut pnt = [0.0; 4];
    let mut wlen = match side {
        Some(sp) => {
            let s = mat_t_vec(xmat, sub(sp, xpos));
            if radius > 0.0 && dot(s, s) < radius * radius {
                wrap_inside(&mut pnt, &dd, radius)
            } else {
                let v = normalize2([dot(s, a0), dot(s, a1)]);
                wrap_circle(&mut pnt, &dd, Some([v[0] * radius, v[1] * radius]), radius)
            }
        }
        None => wrap_circle(&mut pnt, &dd, None, radius),
    };
    if wlen < 0.0 {
        return None;
    }
    let mut res = [[0.0; 3]; 2];
    for i in 0..2 {
        res[i] = add(scl(a0, pnt[2 * i]), scl(a1, pnt[2 * i + 1]));
    }
    let mut theta = 0.0;
    if cylinder {
        let l =
            |p: V3, r: V3| ((p[0] - r[0]) * (p[0] - r[0]) + (p[1] - r[1]) * (p[1] - r[1])).sqrt();
        let (l0, l1) = (l(p0, res[0]), l(p1, res[1]));
        res[0][2] = p0[2] + (p1[2] - p0[2]) * l0 / (l0 + wlen + l1);
        res[1][2] = p0[2] + (p1[2] - p0[2]) * (l0 + wlen) / (l0 + wlen + l1);
        if wlen > 0.0 && radius > MINVAL {
            let tot = l0 + wlen + l1;
            let dz = p1[2] - p0[2];
            let adz = dz.abs();
            let cosg = if adz <= tot {
                let slope = dz / tot;
                1.0 / (1.0 + slope * slope).sqrt()
            } else {
                let ratio = tot / adz;
                ratio / (1.0 + ratio * ratio).sqrt()
            };
            theta = (wlen / radius) * cosg;
        }
        let h = (res[1][2] - res[0][2]).abs();
        wlen = (wlen * wlen + h * h).sqrt();
    } else if wlen > 0.0 && radius > MINVAL {
        theta = wlen / radius;
    }
    Some((
        [
            add(mat_vec(xmat, res[0]), xpos),
            add(mat_vec(xmat, res[1]), xpos),
        ],
        wlen,
        theta,
    ))
}

// ---- chains of circles

/// A planar chain (`WrapChain`): element 0 is the start point, or a start
/// circle of radius `r0` the path leaves with orientation `o0`; 1..=m the
/// circles; m + 1 the end point. The polyline passes through the start,
/// the side sites projected onto their circles, and the end.
struct Chain<'a> {
    m: usize,
    end: [P2; 2],
    center: &'a [P2],
    radius: &'a [f64],
    poly: Vec<P2>,
    /// Prefix sums of the polyline's winding around each centre.
    pre: Vec<Vec<f64>>,
    keep: Vec<bool>,
    orient: Vec<i32>,
    r0: f64,
    o0: i32,
}

/// What [`Chain::path`] works out of a path: per circle its two points and
/// arc angle where it is touched, each straight piece's direction, the
/// point the path leaves the start at, and its length.
struct Planar {
    pnt: Vec<[P2; 2]>,
    angle: Vec<f64>,
    active: Vec<bool>,
    dir: Vec<P2>,
    start: P2,
    len: f64,
}

fn sweep(c: P2, a: P2, b: P2) -> f64 {
    winding_angle([a[0] - c[0], a[1] - c[1]], [b[0] - c[0], b[1] - c[1]])
}

/// [`sweep`], an antiparallel tie broken to the side `o0`.
fn sweep_spool(c: P2, a: P2, b: P2, o0: i32) -> f64 {
    let p = [a[0] - c[0], a[1] - c[1]];
    let q = [b[0] - c[0], b[1] - c[1]];
    let cross = p[0] * q[1] - p[1] * q[0];
    let dot = p[0] * q[0] + p[1] * q[1];
    let mut ang = cross.atan2(dot);
    let tol = 128.0 * f64::EPSILON;
    if dot < 0.0 && cross.abs() <= tol * (-dot) {
        if o0 > 0 && ang < 0.0 {
            ang += 2.0 * PI;
        } else if o0 < 0 && ang > 0.0 {
            ang -= 2.0 * PI;
        }
    }
    ang
}

fn dist2d(a: P2, b: P2) -> f64 {
    ((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).sqrt()
}

/// Squared distance from `p` to the segment a–b.
fn seg_dist2(p: P2, a: P2, b: P2) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ap = [p[0] - a[0], p[1] - a[1]];
    let dd = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if dd > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / dd).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let e = [ap[0] - t * ab[0], ap[1] - t * ab[1]];
    e[0] * e[0] + e[1] * e[1]
}

const MAXVAL: f64 = 1e10;

impl Chain<'_> {
    fn center(&self, i: usize) -> P2 {
        if i == 0 {
            self.end[0]
        } else if i > self.m {
            self.end[1]
        } else {
            self.center[i - 1]
        }
    }

    fn radius(&self, i: usize) -> f64 {
        if i == 0 {
            self.r0
        } else if i > self.m {
            0.0
        } else {
            self.radius[i - 1]
        }
    }

    fn orient(&self, i: usize) -> i32 {
        if i == 0 {
            self.o0
        } else if i > self.m {
            0
        } else {
            self.orient[i - 1]
        }
    }

    /// The polyline's winding from element `i` to `j` around circle `k`.
    fn winding(&self, k: usize, i: usize, j: usize) -> f64 {
        self.pre[k - 1][j] - self.pre[k - 1][i]
    }

    /// The common tangent from `i` (left with orientation `oi`) to `j`
    /// (met with `oj`): its two points and unit direction; overlapping
    /// circles on opposite sides are pinched at a common point.
    fn tangent(&self, i: usize, oi: i32, j: usize, oj: i32) -> (P2, P2, P2) {
        let (ci, cj) = (self.center(i), self.center(j));
        let (ri, rj) = (self.radius(i), self.radius(j));
        let (fi, fj) = (oi as f64, oj as f64);
        let dif = [cj[0] - ci[0], cj[1] - ci[1]];
        let dist = (dif[0] * dif[0] + dif[1] * dif[1]).sqrt();
        let rho = fi * ri - fj * rj;
        let x = if dist > MINVAL {
            rho / dist
        } else if rho < 0.0 {
            -2.0
        } else {
            2.0
        };
        let phi = dif[1].atan2(dif[0]) + x.clamp(-1.0, 1.0).asin();
        let u = [phi.cos(), phi.sin()];
        let mut ti = [ci[0] + fi * ri * u[1], ci[1] - fi * ri * u[0]];
        let mut tj = [cj[0] + fj * rj * u[1], cj[1] - fj * rj * u[0]];
        if x.abs() >= 1.0 && oi * oj < 0 && ri > 0.0 && rj > 0.0 {
            let rsum = ri + rj;
            ti = [
                (rj * ci[0] + ri * cj[0]) / rsum,
                (rj * ci[1] + ri * cj[1]) / rsum,
            ];
            tj = ti;
        }
        (ti, tj, u)
    }

    /// Whether the straight piece i → j clears circle `k` and passes it on
    /// the polyline's side.
    fn check(&self, k: usize, i: usize, ti: P2, j: usize, tj: P2) -> bool {
        let ck = self.center(k);
        let rk = self.radius[k - 1];
        if seg_dist2(ck, ti, tj) < rk * rk {
            return false;
        }
        let w = sweep(ck, self.poly[i], ti) + sweep(ck, ti, tj) + sweep(ck, tj, self.poly[j]);
        (w - self.winding(k, i, j)).abs() < PI
    }

    /// The same against every touchable circle but its ends, or only those
    /// between them.
    fn valid(&self, i: usize, ti: P2, j: usize, tj: P2, all: bool) -> bool {
        (1..=self.m).all(|k| {
            !self.keep[k - 1]
                || k == i
                || k == j
                || (!all && (k < i || k > j))
                || self.check(k, i, ti, j, tj)
        })
    }

    /// The signed arc on circle `a`, entered from `h` and left for `b`.
    #[allow(clippy::too_many_arguments)]
    fn angle(&self, h: usize, th: P2, tin: P2, a: usize, tout: P2, tb: P2, b: usize) -> f64 {
        let ca = self.center(a);
        let rest = sweep(ca, self.poly[h], th)
            + sweep(ca, th, tin)
            + sweep(ca, tout, tb)
            + sweep(ca, tb, self.poly[b]);
        self.winding(a, h, b) - rest
    }

    fn lifted(&self, k: usize, i: usize, j: usize) -> bool {
        let (ti, tj, _) = self.tangent(i, self.orient(i), j, self.orient(j));
        self.check(k, i, ti, j, tj)
    }

    /// The two-chain funnel over the touchable circles with their local
    /// orientations (`chain_funnel`).
    fn funnel(&self) -> Vec<usize> {
        let mut elem = vec![0];
        // [left, right] and each one's head.
        let mut side: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        let mut head = [0usize; 2];
        for v in 1..=self.m + 1 {
            if v <= self.m && !self.keep[v - 1] {
                continue;
            }
            let (s, o) = if self.orient(v) >= 0 { (0, 1) } else { (1, 0) };
            while side[s].len() > head[s] {
                let n = side[s].len();
                let prev = if n - head[s] > 1 {
                    side[s][n - 2]
                } else {
                    elem[elem.len() - 1]
                };
                if !self.lifted(side[s][n - 1], prev, v) {
                    break;
                }
                side[s].pop();
            }
            if side[s].len() == head[s] {
                while side[o].len() > head[o]
                    && !self.lifted(side[o][head[o]], elem[elem.len() - 1], v)
                {
                    elem.push(side[o][head[o]]);
                    head[o] += 1;
                }
            }
            side[s].push(v);
        }
        elem.extend(&side[0][head[0]..]);
        elem
    }

    /// The shortest path through the valid tangent pieces between the start,
    /// both orientations of each touchable circle, and the end
    /// (`chain_dp`); empty when there is none.
    fn dp(&self, all: bool) -> Vec<(usize, i32)> {
        let m = self.m;
        let mut node = vec![(0usize, self.o0)];
        for k in 1..=m {
            if self.keep[k - 1] {
                node.push((k, 1));
                node.push((k, -1));
            }
        }
        node.push((m + 1, 0));
        let n = node.len();
        let mut valid = vec![false; n * n];
        let mut tan = vec![([0.0; 2], [0.0; 2]); n * n];
        let mut best = vec![MAXVAL; n * n];
        let mut arg: Vec<Option<usize>> = vec![None; n * n];
        for a in 0..n {
            for b in 0..n {
                if node[a].0 < node[b].0 {
                    let (ti, tj, _) = self.tangent(node[a].0, node[a].1, node[b].0, node[b].1);
                    tan[a * n + b] = (ti, tj);
                    valid[a * n + b] = self.valid(node[a].0, ti, node[b].0, tj, all);
                }
            }
        }
        for b in 1..n {
            if valid[b] {
                best[b] = dist2d(tan[b].0, tan[b].1);
            }
        }
        for a in 1..n - 1 {
            let ra = self.radius(node[a].0);
            for b in a + 1..n {
                let ab = a * n + b;
                if !valid[ab] {
                    continue;
                }
                let len = dist2d(tan[ab].0, tan[ab].1);
                for h in 0..a {
                    let ha = h * n + a;
                    if node[h].0 >= node[a].0 || best[ha] >= MAXVAL {
                        continue;
                    }
                    let alpha = self.angle(
                        node[h].0, tan[ha].0, tan[ha].1, node[a].0, tan[ab].0, tan[ab].1, node[b].0,
                    );
                    if node[a].1 as f64 * alpha < -MINVAL {
                        continue;
                    }
                    let cand = best[ha] + ra * alpha.abs() + len;
                    if cand < best[ab] {
                        best[ab] = cand;
                        arg[ab] = Some(h);
                    }
                }
            }
        }
        let mut last = None;
        let mut bestlen = MAXVAL;
        for a in 0..n - 1 {
            if best[a * n + n - 1] < bestlen {
                bestlen = best[a * n + n - 1];
                last = Some(a);
            }
        }
        if last.is_none() {
            return Vec::new();
        }
        let mut path = vec![(m + 1, 0)];
        let (mut a, mut b) = (last, n - 1);
        while let Some(x) = a {
            path.push(node[x]);
            a = arg[x * n + b];
            b = x;
        }
        path.reverse();
        path
    }

    /// A path's points, arcs, directions and length (`chain_path`), and
    /// whether every arc turns as its orientation says and every piece is
    /// valid.
    fn path(&self, path: &[(usize, i32)]) -> (Planar, bool) {
        let mut out = Planar {
            pnt: vec![[[0.0; 2]; 2]; self.m],
            angle: vec![0.0; self.m],
            active: vec![false; self.m],
            dir: vec![[0.0; 2]; path.len() - 1],
            start: [0.0; 2],
            len: 0.0,
        };
        let mut prev = ([0.0; 2], [0.0; 2]);
        let mut consistent = true;
        for q in 0..path.len() - 1 {
            let ((e0, o0), (e1, o1)) = (path[q], path[q + 1]);
            let (c0, c1, u) = self.tangent(e0, o0, e1, o1);
            out.dir[q] = u;
            out.len += dist2d(c0, c1);
            if q == 0 {
                out.start = c0;
            }
            if consistent && !self.valid(e0, c0, e1, c1, true) {
                consistent = false;
            }
            if q > 0 {
                let alpha = self.angle(path[q - 1].0, prev.0, prev.1, e0, c0, c1, e1);
                if o0 as f64 * alpha < -MINVAL {
                    consistent = false;
                }
                out.len += self.radius[e0 - 1] * alpha.abs();
                out.angle[e0 - 1] = alpha;
                out.active[e0 - 1] = true;
                out.pnt[e0 - 1] = [prev.1, c0];
            }
            prev = (c0, c1);
        }
        (out, consistent)
    }
}

/// The planar wrap over a chain of circles (`wrapChain`): `start` is the
/// centre of a start circle of radius `r0` (a point if 0), and the
/// polyline through the side sites starts at `poly0`.
#[allow(clippy::too_many_arguments)]
fn wrap_chain(
    end: [P2; 2],
    center: &[P2],
    radius: &[f64],
    side: &[P2],
    r0: f64,
    o0: i32,
    poly0: Option<P2>,
) -> Planar {
    let m = center.len();
    let mut poly = vec![poly0.unwrap_or(end[0])];
    for k in 0..m {
        let dif = normalize2([side[k][0] - center[k][0], side[k][1] - center[k][1]]);
        poly.push([
            center[k][0] + radius[k] * dif[0],
            center[k][1] + radius[k] * dif[1],
        ]);
    }
    poly.push(end[1]);
    let mut pre = Vec::with_capacity(m);
    let mut orient = Vec::with_capacity(m);
    for k in 0..m {
        let mut p = vec![0.0; m + 2];
        for q in 0..m + 1 {
            p[q + 1] = p[q]
                + if q == 0 && o0 != 0 {
                    sweep_spool(center[k], poly[0], poly[1], o0)
                } else {
                    sweep(center[k], poly[q], poly[q + 1])
                };
        }
        orient.push(if p[k + 2] - p[k] > 0.0 { 1 } else { -1 });
        pre.push(p);
    }
    // Touchable circles: no endpoint inside, not contained in another.
    let keep = (0..m)
        .map(|k| {
            let (ck, rk) = (center[k], radius[k]);
            rk >= MINVAL
                && dist2d(end[0], ck) >= rk
                && dist2d(end[1], ck) >= rk
                && !(0..m).any(|j| {
                    j != k && dist2d(ck, center[j]) + rk <= radius[j] && (rk < radius[j] || j < k)
                })
        })
        .collect();
    let c = Chain {
        m,
        end,
        center,
        radius,
        poly,
        pre,
        keep,
        orient,
        r0,
        o0: if r0 > 0.0 { o0 } else { 0 },
    };
    let oriented =
        |e: Vec<usize>| -> Vec<(usize, i32)> { e.into_iter().map(|i| (i, c.orient(i))).collect() };
    let (out, consistent) = c.path(&oriented(c.funnel()));
    if consistent {
        return out;
    }
    // The shortest valid path, against all circles or only those it passes.
    for all in [true, false] {
        let p = c.dp(all);
        if !p.is_empty() {
            return c.path(&p).0;
        }
    }
    // None: touch all circles.
    let mut e = vec![0];
    e.extend((1..=m).filter(|k| c.keep[k - 1]));
    e.push(m + 1);
    c.path(&oriented(e)).0
}

// ---- moments

/// Add to `out` (`nv` wide) the moment of the straight segment from `p0`
/// on body `b0` to `p1` on `b1`, along `dir` (`tendonSegment`): the two
/// bodies' dof chains down to their lowest common ancestor.
#[allow(clippy::too_many_arguments)]
fn segment(
    m: &Model,
    d: &Data,
    b0: usize,
    b1: usize,
    p0: V3,
    p1: V3,
    dir: V3,
    inv_div: f64,
    out: &mut [f64],
) {
    let tip = |b: usize| -> Option<usize> {
        let w = &m.bodies[m.bodies[b].weldid];
        (w.dofnum > 0).then(|| w.dofadr + w.dofnum - 1)
    };
    let (mut da0, mut da1) = (tip(b0), tip(b1));
    if da0 == da1 {
        return;
    }
    let off = |t: Option<usize>, p: V3, b: usize| {
        t.map_or([0.0; 3], |_| sub(p, d.subtree_com[m.bodies[b].rootid]))
    };
    let (off0, off1) = (off(da0, p0, b0), off(da1, p1, b1));
    let neg = [-dir[0], -dir[1], -dir[2]];
    let mut step = |da: usize, off: V3, dir: V3| {
        let c = &d.cdof[da];
        let x = cross([c[0], c[1], c[2]], off);
        let mut v = 0.0;
        v += (c[3] + x[0]) * dir[0];
        v += (c[4] + x[1]) * dir[1];
        v += (c[5] + x[2]) * dir[2];
        out[da] += if inv_div == 1.0 { v } else { inv_div * v };
        m.dofs[da].parent
    };
    while da0 != da1 {
        while da1 > da0 {
            da1 = step(da1.unwrap(), off1, dir);
        }
        while da0 > da1 {
            da0 = step(da0.unwrap(), off0, neg);
        }
    }
}

/// A straight segment's length and unit direction, its moment added when
/// the bodies can move apart (`tendonSegmentAdd`).
#[allow(clippy::too_many_arguments)]
fn segment_add(
    m: &Model,
    d: &Data,
    b0: usize,
    b1: usize,
    p0: V3,
    p1: V3,
    inv_div: f64,
    out: &mut [f64],
) -> (f64, V3) {
    let mut dif = sub(p1, p0);
    let len = normalize(&mut dif);
    if m.bodies[b0].weldid != m.bodies[b1].weldid {
        segment(m, d, b0, b1, p0, p1, dif, inv_div, out);
    }
    (len, dif)
}

/// The angle between two unit vectors.
fn unit_angle(u: V3, v: V3) -> f64 {
    2.0 * norm(sub(v, u)).atan2(norm(add(v, u)))
}

/// A frame whose z axis is the geom's, whatever its spin (`axisFrame`).
fn axis_frame(xmat: &M3) -> M3 {
    let mut f = [xmat[2], xmat[5], xmat[8], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    make_frame(&mut f);
    [f[3], f[6], f[0], f[4], f[7], f[1], f[5], f[8], f[2]]
}

/// Along a spool's hinge axis (1) or against it (−1) is its cylinder's.
fn spool_sign(m: &Model, d: &Data, geom: usize) -> f64 {
    let b = &m.bodies[m.geoms[geom].body];
    let axis = d.xaxis[b.jntadr + b.jntnum - 1];
    let mat = &d.geom_xmat[geom];
    if axis[0] * mat[2] + axis[1] * mat[5] + axis[2] * mat[8] < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// A spool's winding from its anchor to `reference` around the cylinder:
/// the branch nearest the one its hinge predicts (`mj_spoolChainWind`).
fn spool_wind(m: &Model, d: &Data, geom: usize, wind0: f64, anchor: P2, reference: P2) -> f64 {
    let b = &m.bodies[m.geoms[geom].body];
    let q = m.joints[b.jntadr + b.jntnum - 1].qposadr;
    let predicted = -spool_sign(m, d, geom) * (wind0 + (d.qpos[q] - m.qpos0[q]));
    let angle = winding_angle(anchor, reference);
    angle + 2.0 * PI * mju_round((predicted - angle) / (2.0 * PI))
}

/// A spool's winding constant: its winding angle at `qpos0` in its hinge's
/// sense, the branch nearest the turns asked for (`setSpool0`).
pub(crate) fn set_spool0(m: &mut Model, d: &Data) {
    for t in 0..m.tendons.len() {
        for w in 0..m.tendons[t].wraps.len() {
            let Wrap::Spool { geom, wind } = m.tendons[t].wraps[w] else {
                continue;
            };
            let xmat = &d.geom_xmat[geom];
            let local = |w: &Wrap| -> P2 {
                let x = match *w {
                    Wrap::Site(s) => d.site_xpos[s],
                    Wrap::Geom { geom, .. } | Wrap::Spool { geom, .. } => d.geom_xpos[geom],
                    _ => [0.0; 3],
                };
                let dif = sub(x, d.geom_xpos[geom]);
                [
                    xmat[0] * dif[0] + xmat[3] * dif[1] + xmat[6] * dif[2],
                    xmat[1] * dif[0] + xmat[4] * dif[1] + xmat[7] * dif[2],
                ]
            };
            let (p0, p1) = (
                local(&m.tendons[t].wraps[w - 1]),
                local(&m.tendons[t].wraps[w + 1]),
            );
            let angle = -spool_sign(m, d, geom) * det2(p0, p1).atan2(dot2(p0, p1));
            m.tendons[t].wraps[w] = Wrap::Spool {
                geom,
                wind: angle + 2.0 * PI * mju_round((wind - angle) / (2.0 * PI)),
            };
        }
    }
}

// ---- tendons

/// One tendon's results while its path is walked: its length, the moment
/// of each tension group (one, without capstan friction), each group's
/// length, and each bend's angle times its friction.
struct Walk {
    nv: usize,
    ncap: usize,
    len: f64,
    jgrp: Vec<f64>,
    grplen: Vec<f64>,
    beta: Vec<f64>,
    grp: usize,
    path: Vec<(V3, i32)>,
}

impl Walk {
    fn row(&mut self, g: usize) -> &mut [f64] {
        let nv = self.nv;
        &mut self.jgrp[g * nv..(g + 1) * nv]
    }
}

fn is_geom(w: Option<&Wrap>) -> bool {
    matches!(w, Some(Wrap::Geom { .. }))
}

/// A chain of consecutive cylinders from the site at `adr` to the next
/// site, possibly off a spool (`tendonChain`): the number of geoms, and
/// the directions the tendon leaves and arrives in.
fn chain(
    m: &Model,
    d: &Data,
    t: &Tendon,
    adr: usize,
    divisor: f64,
    w: &mut Walk,
) -> (usize, Option<V3>, Option<V3>) {
    let drum = match t.wraps[adr + 1] {
        Wrap::Spool { geom, wind } => Some((geom, wind)),
        _ => None,
    };
    let sp = drum.is_some() as usize;
    let mut idler = Vec::new();
    while let Some(Wrap::Geom { geom, side }) = t.wraps.get(adr + sp + idler.len() + 1) {
        idler.push((*geom, *side));
    }
    let n = idler.len();
    let (Wrap::Site(s0), Some(Wrap::Site(s1))) = (&t.wraps[adr], t.wraps.get(adr + sp + n + 1))
    else {
        return (n + sp, None, None);
    };
    let (site0, site1) = (d.site_xpos[*s0], d.site_xpos[*s1]);
    // The frame of the first cylinder, or the drum.
    let frame = drum.map_or_else(|| idler[0].0, |(g, _)| g);
    let xpos = d.geom_xpos[frame];
    let xmat = axis_frame(&d.geom_xmat[frame]);
    let local = |x: V3| mat_t_vec(&xmat, sub(x, xpos));
    let (p0, p1) = (local(site0), local(site1));
    let end = [[p0[0], p0[1]], [p1[0], p1[1]]];
    let flat = |v: V3| [v[0], v[1]];
    let center: Vec<P2> = idler
        .iter()
        .map(|g| flat(local(d.geom_xpos[g.0])))
        .collect();
    let radius: Vec<f64> = idler.iter().map(|g| m.geoms[g.0].size[0]).collect();
    let side: Vec<P2> = idler
        .iter()
        .map(|g| flat(local(g.1.map_or([0.0; 3], |s| d.site_xpos[s]))))
        .collect();

    // A spool is wound if the arc from where the tendon meets the drum to
    // where it leaves it runs the way it winds; else it is paid out.
    let r0 = m.geoms[frame].size[0];
    let mut wound = false;
    let mut o0 = 0;
    let (mut dentry, mut dexit) = ([0.0; 2], [0.0; 2]);
    let (mut darc, mut len0, mut len2) = (0.0f64, 0.0, 0.0);
    let mut planar = None;
    if let Some((geom, wind0)) = drum {
        let sqrad = r0 * r0;
        let sqlen0 = p0[0] * p0[0] + p0[1] * p0[1];
        let sqlen1 = p1[0] * p1[0] + p1[1] * p1[1];
        if sqlen0 >= MINVAL && r0 >= MINVAL && (n > 0 || sqlen1 >= sqrad) {
            let reference = if n > 0 { center[0] } else { end[1] };
            let wind = spool_wind(m, d, geom, wind0, end[0], reference);
            o0 = if wind > 0.0 { 1 } else { -1 };
            let fo = o0 as f64;
            let p = wrap_chain(
                [[0.0; 2], end[1]],
                &center,
                &radius,
                &side,
                r0,
                o0,
                Some([0.0; 2]),
            );
            dexit = p.start;
            if sqlen1 >= sqrad || p.active.iter().any(|a| *a) {
                if sqlen0 > sqrad {
                    let sqrt0 = (sqlen0 - sqrad).sqrt();
                    let inv = 1.0 / sqlen0;
                    dentry = [
                        (p0[0] * sqrad - fo * r0 * p0[1] * sqrt0) * inv,
                        (p0[1] * sqrad + fo * r0 * p0[0] * sqrt0) * inv,
                    ];
                } else {
                    let scale = r0 / sqlen0.sqrt();
                    dentry = [p0[0] * scale, p0[1] * scale];
                }
                darc = wind - winding_angle(end[0], dentry) - winding_angle(dexit, reference);
                wound = fo * darc > 0.0;
                let l0 = ((p0[0] - dentry[0]) * (p0[0] - dentry[0])
                    + (p0[1] - dentry[1]) * (p0[1] - dentry[1]))
                    .sqrt();
                len0 = l0 + r0 * darc.abs();
                len2 = len0 + p.len;
            }
            planar = Some(p);
        }
    }
    if !wound {
        // From the anchor; a paid out spool keeps the polyline from the
        // drum's centre, so the idlers' sides do not change at payout.
        let p = if drum.is_some() {
            wrap_chain(end, &center, &radius, &side, 0.0, o0, Some([0.0; 2]))
        } else {
            wrap_chain(end, &center, &radius, &side, 0.0, 0, None)
        };
        len2 = p.len;
        planar = Some(p);
    }
    let p = planar.unwrap();

    // Unroll the axial coordinate: linear in the planar length.
    let slope = if len2 > MINVAL {
        (p1[2] - p0[2]) / len2
    } else {
        0.0
    };
    let global = |q: P2, cum: f64| add(mat_vec(&xmat, [q[0], q[1], p0[2] + slope * cum]), xpos);
    // Points: position, body, geom.
    let mut pnt: Vec<(V3, usize, Option<usize>)> = vec![(site0, m.sites[*s0].body, None)];
    let (mut len, mut cum) = (0.0, 0.0);
    let mut prev = end[0];
    if wound {
        let step = [len0 - r0 * darc.abs(), r0 * darc.abs()];
        for (s, q) in step.into_iter().zip([dentry, dexit]) {
            cum += s;
            pnt.push((global(q, cum), m.geoms[frame].body, Some(frame)));
        }
        prev = dexit;
        len += step[1] * (1.0 + slope * slope).sqrt();
    }
    for k in 0..n {
        if !p.active[k] {
            continue;
        }
        let seg = [p.pnt[k][0][0] - prev[0], p.pnt[k][0][1] - prev[1]];
        let arc = radius[k] * p.angle[k].abs();
        let step = [(seg[0] * seg[0] + seg[1] * seg[1]).sqrt(), arc];
        for e in 0..2 {
            cum += step[e];
            let g = idler[k].0;
            pnt.push((global(p.pnt[k][e], cum), m.geoms[g].body, Some(g)));
        }
        prev = p.pnt[k][1];
        len += arc * (1.0 + slope * slope).sqrt();
    }
    pnt.push((site1, m.sites[*s1].body, None));
    let npnt = pnt.len();

    // Straight segments: lengths, moments between different bodies, and
    // the tension groups' lengths and the idlers' frictional bends.
    let cap = w.ncap > 0;
    let sec = if cap {
        (1.0 + slope * slope).sqrt()
    } else {
        0.0
    };
    let (mut dir_in, mut dir_out) = (None, None);
    let mut next_idler = 0;
    let frictional = |k: usize| t.capstan[adr + sp + 1 + k] > 0.0;
    for k in (0..npnt - 1).step_by(2) {
        let (a, b) = (pnt[k], pnt[k + 1]);
        let mut seg = sub(b.0, a.0);
        let seglen = normalize(&mut seg);
        len += seglen;
        if cap {
            w.grplen[w.grp] += seglen;
        }
        let end_seg = cap && npnt > 2 && ((!wound && k == 0) || k == npnt - 2);
        let seg_tol = if end_seg {
            let g = pnt[if k == 0 { 1 } else { k }].2.unwrap();
            f64::max(
                MINVAL,
                1e-13 * (m.geoms[g].size[0] + f64::max(norm(a.0), norm(b.0))),
            )
        } else {
            MINVAL
        };
        let mut valid = true;
        // Circles that touch or are pinched: the planar wrap's direction.
        if seglen < seg_tol && (a.1 != b.1 || end_seg) {
            // `dir` is read by its flat index, two numbers a piece.
            let q = if wound { k as isize - 2 } else { k as isize };
            if q < 0 {
                valid = false;
            } else {
                let dir = p.dir.get(q as usize / 2).copied().unwrap_or([0.0; 2]);
                let mut u = [dir[0], dir[1], slope];
                normalize(&mut u);
                seg = mat_vec(&xmat, u);
            }
        }
        if a.1 != b.1 && valid {
            let g = w.grp;
            segment(m, d, a.1, b.1, a.0, b.0, seg, 1.0 / divisor, w.row(g));
        }
        if !cap {
            continue;
        }
        if valid && (seglen >= MINVAL || end_seg) {
            if k == 0 {
                dir_in = Some(seg);
            }
            if k == npnt - 2 {
                dir_out = Some(seg);
            }
        }
        // Pass the idlers' bends, lifted ones included.
        if k == npnt - 2 {
            while next_idler < n {
                if w.grp < w.ncap && frictional(next_idler) {
                    w.grp += 1;
                }
                next_idler += 1;
            }
        } else if !(wound && k == 0) {
            while next_idler < n && !p.active[next_idler] {
                if w.grp < w.ncap && frictional(next_idler) {
                    w.grp += 1;
                }
                next_idler += 1;
            }
            if next_idler < n {
                let i = next_idler;
                next_idler += 1;
                let half = (radius[i] / 2.0) * p.angle[i].abs() * sec;
                w.grplen[w.grp] += half;
                if w.grp < w.ncap && frictional(i) {
                    w.beta[w.grp] = t.capstan[adr + sp + 1 + i] * p.angle[i].abs() / sec;
                    w.grp += 1;
                }
                w.grplen[w.grp] += half;
            }
        }
    }
    w.len += len / divisor;
    for q in &pnt[..npnt - 1] {
        w.path.push((q.0, q.2.map_or(-1, |g| g as i32)));
    }
    (n + sp, dir_in, dir_out)
}

/// One spatial tendon (`tendonSpatialImpl`).
fn spatial(m: &Model, d: &Data, t: &Tendon, w: &mut Walk) {
    let cap = w.ncap > 0;
    let n = t.wraps.len();
    let mut divisor = 1.0;
    let mut inv_div = 1.0;
    let mut prev_dir: Option<V3> = None;
    let mut j = 0;
    while j + 1 < n {
        if let Wrap::Pulley(div) = t.wraps[j] {
            divisor = div;
            inv_div = 1.0 / divisor;
            w.path.push(([0.0; 3], -2));
            j += 1;
            continue;
        }
        if matches!(t.wraps[j + 1], Wrap::Pulley(_)) {
            j += 1;
            continue;
        }
        let Wrap::Site(s0) = t.wraps[j] else {
            j += 1;
            continue;
        };
        // A frictional site starts a new tension group.
        let site_cap = (j > 0 && w.grp < w.ncap && t.capstan[j] > 0.0).then_some(w.grp);
        if site_cap.is_some() {
            w.grp += 1;
        }
        let last = |j: usize| j == n - 1 || matches!(t.wraps[j + 1], Wrap::Pulley(_));
        let (dir_in, dir_out);
        if matches!(t.wraps[j + 1], Wrap::Spool { .. })
            || (is_geom(t.wraps.get(j + 1)) && is_geom(t.wraps.get(j + 2)))
        {
            let ngeom;
            (ngeom, dir_in, dir_out) = chain(m, d, t, j, divisor, w);
            if let (Some(b), Some(p), Some(i)) = (site_cap, prev_dir, dir_in) {
                w.beta[b] = t.capstan[j] * unit_angle(p, i);
            }
            prev_dir = dir_out;
            j += ngeom + 1;
            if let (true, Some(Wrap::Site(s))) = (last(j), t.wraps.get(j)) {
                w.path.push((d.site_xpos[*s], -1));
            }
            continue;
        }
        // Site–site, or site–geom–site.
        let (site0, body0) = (d.site_xpos[s0], m.sites[s0].body);
        let geom = match t.wraps[j + 1] {
            Wrap::Geom { geom, side } => Some((geom, side)),
            _ => None,
        };
        let step = 1 + geom.is_some() as usize;
        let Some(Wrap::Site(s1)) = t.wraps.get(j + step) else {
            j += step;
            continue;
        };
        let (site1, body1) = (d.site_xpos[*s1], m.sites[*s1].body);
        let wrapped = geom.and_then(|(g, side)| {
            let x = &m.geoms[g];
            wrap_geom(
                site0,
                site1,
                d.geom_xpos[g],
                &d.geom_xmat[g],
                x.size[0],
                x.ty == GeomType::Cylinder,
                side.map(|s| d.site_xpos[s]),
            )
        });
        w.path.push((site0, -1));
        let grp_in = w.grp;
        let geom_bend = geom.is_some() && w.grp < w.ncap && t.capstan[j + 1] > 0.0;
        let over = |x: f64| if divisor == 1.0 { x } else { x / divisor };
        match (wrapped, geom) {
            (Some((wpnt, wlen, wrap_theta)), Some((g, _))) => {
                let bg = m.geoms[g].body;
                let grp_out = grp_in + geom_bend as usize;
                let (len0, din) =
                    segment_add(m, d, body0, bg, site0, wpnt[0], inv_div, w.row(grp_in));
                let (len1, dout) =
                    segment_add(m, d, bg, body1, wpnt[1], site1, inv_div, w.row(grp_out));
                let chunk = over(len0 + wlen + len1);
                w.len += chunk;
                w.path.push((wpnt[0], g as i32));
                w.path.push((wpnt[1], g as i32));
                dir_in = (len0 >= MINVAL).then_some(din);
                dir_out = (len1 >= MINVAL).then_some(dout);
                if cap {
                    if geom_bend {
                        let half = wlen / 2.0;
                        w.grplen[grp_in] += len0 + half;
                        w.grplen[grp_out] += half + len1;
                        // An inside wrap or a grazing tangent: the bounce.
                        let theta = if wlen == 0.0 {
                            match (dir_in, dir_out) {
                                (Some(a), Some(b)) => unit_angle(a, b),
                                _ => 0.0,
                            }
                        } else {
                            wrap_theta
                        };
                        w.beta[grp_in] = t.capstan[j + 1] * theta;
                        w.grp += 1;
                    } else {
                        w.grplen[grp_in] += chunk;
                    }
                }
            }
            _ => {
                let (len, dir) =
                    segment_add(m, d, body0, body1, site0, site1, inv_div, w.row(grp_in));
                let chunk = over(len);
                w.len += chunk;
                dir_in = (len >= MINVAL).then_some(dir);
                dir_out = dir_in;
                if cap {
                    w.grplen[grp_in] += chunk;
                    if geom_bend {
                        w.grp += 1;
                    }
                }
            }
        }
        if let (Some(b), Some(p), Some(i)) = (site_cap, prev_dir, dir_in) {
            w.beta[b] = t.capstan[j] * unit_angle(p, i);
        }
        prev_dir = dir_out;
        j += step;
        if last(j) {
            w.path.push((site1, -1));
        }
    }
}

/// Tendon lengths and Jacobians (`mj_tendon`); for one with frictional
/// bends also each bend's exponent, weight and slip Jacobian.
pub fn tendon(m: &Model, d: &mut Data) {
    let nv = m.nv;
    if m.tendons.is_empty() {
        return;
    }
    d.ten_length.fill(0.0);
    d.ten_j.fill(0.0);
    d.ten_jslip.fill(0.0);
    d.cap_beta.fill(0.0);
    d.cap_weight.fill(0.0);
    let sleep_filter = m.opt.sleep && d.ntree_awake < m.tree_dofadr.len();
    for (i, t) in m.tendons.iter().enumerate() {
        if sleep_filter && sleep::tendon(m, d, i) == sleep::State::Asleep {
            continue;
        }
        let jten = i * nv..(i + 1) * nv;
        if !t.spatial {
            for w in &t.wraps {
                if let Wrap::Joint { dof, qposadr, coef } = *w {
                    d.ten_length[i] += coef * d.qpos[qposadr];
                    d.ten_j[jten.start + dof] += coef;
                }
            }
            continue;
        }
        let ncap = t.capnum;
        let mut w = Walk {
            nv,
            ncap,
            len: 0.0,
            jgrp: vec![0.0; (ncap + 1) * nv],
            grplen: vec![0.0; ncap + 1],
            beta: vec![0.0; ncap],
            grp: 0,
            path: Vec::new(),
        };
        spatial(m, d, t, &mut w);
        d.ten_length[i] = w.len;
        d.ten_path[i] = w.path;
        if ncap == 0 {
            d.ten_j[jten].copy_from_slice(&w.jgrp);
            continue;
        }
        // Each group's share of the reference tension.
        let ngrp = ncap + 1;
        let mut wgrp = vec![0.0; ngrp];
        match t.tensionref {
            TensionRef::First => wgrp[0] = 1.0,
            TensionRef::Last => wgrp[ncap] = 1.0,
            TensionRef::Mean => {
                let mut tot = 0.0;
                for g in &w.grplen {
                    tot += g;
                }
                for g in 0..ngrp {
                    wgrp[g] = if tot > MINVAL {
                        w.grplen[g] / tot
                    } else {
                        1.0 / ngrp as f64
                    };
                }
            }
        }
        // Suffix sums: row b + 1 holds the groups past bend b.
        for b in (1..ncap).rev() {
            for k in 0..nv {
                w.jgrp[b * nv + k] += w.jgrp[(b + 1) * nv + k];
            }
        }
        for k in 0..nv {
            d.ten_j[jten.start + k] = w.jgrp[k] + w.jgrp[nv + k];
        }
        // Slip Jacobians: the tail's weight of the whole, less the tail.
        let mut tail = 0.0;
        for b in (0..ncap).rev() {
            tail += wgrp[b + 1];
            d.cap_beta[t.capadr + b] = w.beta[b];
            d.cap_weight[t.capadr + b] = tail;
            for k in 0..nv {
                d.ten_jslip[(t.capadr + b) * nv + k] =
                    tail * d.ten_j[jten.start + k] - w.jgrp[(b + 1) * nv + k];
            }
        }
    }
}

// ---- springs and dampers

/// The spring's rest lengths, the yielded ones if it yields
/// (`tendonLengthSpring`).
pub fn length_spring(m: &Model, d: &Data, t: usize) -> [f64; 2] {
    match m.tendons[t].plasticadr {
        Some(a) => [d.plastic[a], d.plastic[a + 1]],
        None => m.tendons[t].lengthspring,
    }
}

/// How far past its rest lengths the tendon is.
pub fn stretch(len: f64, [lo, hi]: [f64; 2]) -> f64 {
    if len > hi {
        len - hi
    } else if len < lo {
        len - lo
    } else {
        0.0
    }
}

/// The damper's magnitude and, its derivative; `None` when there is none
/// (`tendonDamperForce`).
fn damper(m: &Model, d: &Data, t: usize) -> Option<(f64, f64)> {
    let ten = &m.tendons[t];
    if !m.opt.damper || (ten.damping == 0.0 && ten.damping_poly == [0.0; 2]) {
        return None;
    }
    let v = d.ten_velocity[t];
    Some((
        v * poly_force(ten.damping, ten.damping_poly, v, true),
        x_poly_force(ten.damping, ten.damping_poly, v, true),
    ))
}

/// A cable's force along it, its spring's and damper's parts, and the
/// tension's derivatives by stretch and by speed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cable {
    pub frc: f64,
    pub spring: f64,
    pub damper: f64,
    pub dtdx: f64,
    pub dtdv: f64,
}

/// A spatial tendon resting anywhere in `[0, L]` only pulls: its damper
/// bends the spring's tension without ever pushing (`mj_tendonCable`).
pub fn cable(m: &Model, d: &Data, t: usize) -> Option<Cable> {
    let ten = &m.tendons[t];
    if !ten.spatial {
        return None;
    }
    let rest = length_spring(m, d, t);
    if rest[0] != 0.0 || !(rest[1] > 0.0) {
        return None;
    }
    let mut out = Cable::default();
    let x = d.ten_length[t] - rest[1];
    if x <= 0.0 || !m.opt.spring {
        return Some(out);
    }
    let s = x * poly_force(ten.stiffness, ten.stiffness_poly, x, false);
    if !(s > 0.0) {
        return Some(out);
    }
    let (dm, dd) = damper(m, d, t).unwrap_or((0.0, 0.0));
    const ZMAX: f64 = 1e8;
    let g = if dm > 0.0 { 2.0 } else { 1.0 };
    let ds = dm / s;
    let (tension, t_s, t_d, fd);
    if ds.abs() < ZMAX * g {
        let z = ds / g;
        let r2 = 1.0 / (1.0 + z * z);
        let r = r2.sqrt();
        let u = z * r;
        if dm > 0.0 {
            t_s = 1.0 + 2.0 * u * u * u;
            tension = s * (1.0 + 2.0 * u);
            fd = f64::max(-dm * r, -2.0 * s);
        } else {
            let a = r2 / (1.0 - u);
            t_s = a * (1.0 - u + u * u);
            tension = s * a;
            fd = if dm < 0.0 { f64::min(-dm * r, s) } else { 0.0 };
        }
        t_d = r2 * r;
    } else {
        t_s = if dm > 0.0 { 3.0 } else { 0.0 };
        tension = if t_s != 0.0 { t_s * s } else { 0.0 };
        t_d = 0.0;
        fd = if dm > 0.0 { -2.0 * s } else { s };
    }
    out.frc = -tension;
    out.spring = -s;
    out.damper = fd;
    if t_s != 0.0 {
        out.dtdx = t_s * x_poly_force(ten.stiffness, ten.stiffness_poly, x, false);
    }
    if t_d != 0.0 {
        out.dtdv = t_d * dd;
    }
    Some(out)
}

/// The spring's and damper's forces along the tendon
/// (`mj_tendonSpringDamper`).
pub fn spring_damper(m: &Model, d: &Data, t: usize) -> (f64, f64) {
    if let Some(c) = cable(m, d, t) {
        return (c.spring, c.damper);
    }
    let ten = &m.tendons[t];
    let mut fs = 0.0;
    if m.opt.spring && (ten.stiffness != 0.0 || ten.stiffness_poly != [0.0; 2]) {
        let x = stretch(d.ten_length[t], length_spring(m, d, t));
        fs = -x * poly_force(ten.stiffness, ten.stiffness_poly, x, false);
    }
    (fs, damper(m, d, t).map_or(0.0, |(dm, _)| -dm))
}

/// The smooth force along it, spring and damper (and, for a cable, with no
/// cancellation between them).
pub fn smooth_force(m: &Model, d: &Data, t: usize) -> f64 {
    match cable(m, d, t) {
        Some(c) => c.frc,
        None => {
            let (s, dm) = spring_damper(m, d, t);
            s + dm
        }
    }
}

/// Each frictional tendon's tension at the start of the step, what the
/// friction at its bends is scaled by (`mj_capstanRefreshTref`).
pub fn refresh_tref(m: &Model, d: &mut Data) {
    if m.ncap == 0 {
        return;
    }
    let filter = sleep::filtering(m, d);
    let asleep = |d: &Data, t: usize| filter && sleep::tendon(m, d, t) == sleep::State::Asleep;
    let mut f = vec![0.0; m.tendons.len()];
    if m.opt.actuation {
        for (a, act) in m.actuators.iter().enumerate() {
            let Trn::Tendon(t) = act.trn else { continue };
            if m.actuator_disabled(a) || m.tendons[t].capnum == 0 || asleep(d, t) {
                continue;
            }
            f[t] += d.actuator_force[act.outadr] * act.gear[0];
        }
    }
    for t in 0..m.tendons.len() {
        if m.tendons[t].capnum == 0 {
            continue;
        }
        if asleep(d, t) {
            f[t] = 0.0;
            continue;
        }
        let val = match cable(m, d, t) {
            Some(c) => -(f[t] + c.frc),
            None => {
                let (s, dm) = spring_damper(m, d, t);
                -(f[t] + s + dm)
            }
        };
        f[t] = if val > 0.0 && val.is_finite() {
            val
        } else {
            0.0
        };
    }
    d.ten_tref = f;
}

// ---- springs that yield

/// Where a joint's spring rests now: where it has yielded to, or
/// `qpos_spring`.
pub fn joint_spring<'a>(m: &'a Model, d: &'a Data, j: usize) -> &'a [f64] {
    let joint = &m.joints[j];
    match joint.plasticadr {
        Some(a) => &d.plastic[a..a + joint.ty.nq()],
        None => &m.qpos_spring[joint.qposadr..joint.qposadr + joint.ty.nq()],
    }
}

/// The yielding springs' rests before any yield (`mj_resetPlastic`).
pub fn reset_plastic(m: &Model) -> Vec<f64> {
    let mut p = vec![0.0; m.nplastic];
    for j in &m.joints {
        if let Some(a) = j.plasticadr {
            let n = j.ty.nq();
            p[a..a + n].copy_from_slice(&m.qpos_spring[j.qposadr..j.qposadr + n]);
        }
    }
    for t in &m.tendons {
        if let Some(a) = t.plasticadr {
            p[a..a + 2].copy_from_slice(&t.lengthspring);
        }
    }
    p
}

/// A keyframe's `plastic`: each joint's, tendon's and flex's rests it
/// gives whole; the rest keep their defaults.
pub(crate) fn plastic_from(m: &Model, d: &mut Data, key: &[f64]) {
    let whole = |a: usize, n: usize| {
        key.get(a..a + n)
            .filter(|v| v.first().is_some_and(|x| !x.is_nan()))
    };
    for j in &m.joints {
        if let Some(a) = j.plasticadr
            && let Some(v) = whole(a, j.ty.nq())
        {
            d.plastic[a..a + v.len()].copy_from_slice(v);
            if j.ty == JointType::Ball {
                let mut q = [v[0], v[1], v[2], v[3]];
                quat_normalize(&mut q);
                d.plastic[a..a + 4].copy_from_slice(&q);
            }
        }
    }
    for t in &m.tendons {
        if let Some(a) = t.plasticadr
            && let Some(v) = whole(a, 2)
        {
            d.plastic[a..a + 2].copy_from_slice(v);
        }
    }
    let mut a = m.nplastic;
    for s in &mut d.rod_state {
        if let Some(v) = whole(a, s.len()).filter(|v| !v.is_empty()) {
            s.copy_from_slice(v);
        }
        a += s.len();
    }
}

/// The joints' and tendons' part of `advanceFinish`: a spring stretched
/// past its yield by the step just taken drags its rest along. `qvel` is
/// the velocity the step moved with.
pub fn advance_plastic(m: &Model, d: &mut Data, qvel: &[f64]) {
    if m.nplastic == 0 || !m.opt.spring {
        return;
    }
    let filter = sleep::filtering(m, d);
    for j in &m.joints {
        let Some(a) = j.plasticadr else { continue };
        if filter && d.body_awake[j.body] != sleep::State::Awake {
            continue;
        }
        let y = f64::max(0.0, j.springyield);
        let p = j.qposadr;
        match j.ty {
            JointType::Slide | JointType::Hinge => {
                let x = d.qpos[p] - d.plastic[a];
                if x > y {
                    d.plastic[a] = d.qpos[p] - y;
                } else if x < -y {
                    d.plastic[a] = d.qpos[p] + y;
                }
            }
            JointType::Ball => {
                let mut q = [d.qpos[p], d.qpos[p + 1], d.qpos[p + 2], d.qpos[p + 3]];
                quat_normalize(&mut q);
                let mut s = [
                    d.plastic[a],
                    d.plastic[a + 1],
                    d.plastic[a + 2],
                    d.plastic[a + 3],
                ];
                let dif = sub_quat(q, s);
                let r = norm(dif);
                if r > y {
                    quat_integrate(&mut s, dif, (r - y) / r);
                    quat_normalize(&mut s);
                    d.plastic[a..a + 4].copy_from_slice(&s);
                }
            }
            JointType::Free => {}
        }
    }
    for (i, t) in m.tendons.iter().enumerate() {
        let Some(a) = t.plasticadr else { continue };
        if filter && sleep::tendon(m, d, i) != sleep::State::Awake {
            continue;
        }
        let y = f64::max(0.0, t.springyield);
        let next = if t.spatial {
            let ind = super::derivative::tendon_j_colind(m, i);
            let row: Vec<f64> = ind.iter().map(|&k| d.ten_j[i * m.nv + k]).collect();
            d.ten_length[i] + m.opt.timestep * mj_dot_sparse(&row, qvel, &ind)
        } else {
            let mut l = 0.0;
            for w in &t.wraps {
                if let Wrap::Joint { qposadr, coef, .. } = *w {
                    l += coef * d.qpos[qposadr];
                }
            }
            l
        };
        let [lo, hi] = [d.plastic[a], d.plastic[a + 1]];
        let x = stretch(next, [lo, hi]);
        if x > y {
            let delta = x - y;
            if lo != 0.0 || hi <= 0.0 {
                d.plastic[a] += delta;
            }
            d.plastic[a + 1] += delta;
        } else if x < -y {
            let delta = x + y;
            d.plastic[a] += delta;
            d.plastic[a + 1] += delta;
        }
    }
}

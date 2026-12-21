//! Which bodies and flexes may touch (`mj_broadphase`): a sweep along the
//! axis they are spread over the most, on boxes in the frame of their
//! covariance; and the oriented-box tests of the trees below them
//! (`mj_collideOBB`, `mj_collideTree`).

use super::math::*;
use super::model::*;
use super::setconst::{SAMEFRAME_BODY, SAMEFRAME_BODYROT, SAMEFRAME_INERTIA, SAMEFRAME_INERTIAROT};
use super::speculative::Sweep;
use super::Data;

/// `mjAAMM_EPS`: slack that keeps flush boxes from being pruned.
const AAMM_EPS: f64 = 1e-12;

const MAXVAL: f64 = 1e10;

fn geom_collidable(g: &Geom) -> bool {
    g.contype != 0 || g.conaffinity != 0
}

/// The sweep's frame (`mjSAPFrame`): its axes as rows; `None`, the world's.
type Frame = Option<M3>;

/// `projectSAP`.
fn project(frame: &Frame, v: V3) -> V3 {
    match frame {
        None => v,
        Some(f) => [0, 1, 2].map(|r| f[3 * r] * v[0] + f[3 * r + 1] * v[1] + f[3 * r + 2] * v[2]),
    }
}

fn mul_sym(s: &[f64; 6], v: V3) -> V3 {
    [
        s[0] * v[0] + s[1] * v[1] + s[2] * v[2],
        s[1] * v[0] + s[3] * v[1] + s[4] * v[2],
        s[2] * v[0] + s[4] * v[1] + s[5] * v[2],
    ]
}

/// The frame and the axis to sweep along (`makeSAPFrame`); `None` when
/// nothing but the world collides.
fn sap_frame(m: &Model, d: &Data) -> Option<(Frame, usize)> {
    let mut p0 = [0.0; 3];
    let mut sum = [0.0; 3];
    let mut s = [0.0; 6];
    let mut cnt = 0usize;
    let mut point = |p: V3| {
        if cnt == 0 {
            p0 = p;
        } else {
            let [dx, dy, dz] = sub(p, p0);
            sum[0] += dx;
            sum[1] += dy;
            sum[2] += dz;
            s[0] += dx * dx;
            s[1] += dx * dy;
            s[2] += dx * dz;
            s[3] += dy * dy;
            s[4] += dy * dz;
            s[5] += dz * dz;
        }
        cnt += 1;
    };
    for (i, g) in m.geoms.iter().enumerate() {
        if g.body != 0 && geom_collidable(g) {
            point(d.geom_xpos[i]);
        }
    }
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.contype == 0 && f.conaffinity == 0 {
            continue;
        }
        for (v, &b) in f.vertbody.iter().enumerate() {
            if b != 0 {
                point(d.flexvert_xpos[fi][v]);
            }
        }
    }
    if cnt == 0 {
        return None;
    }
    let inv = 1.0 / cnt as f64;
    let [mx, my, mz] = sum.map(|x| x * inv);
    let mut c = [
        (s[0] - sum[0] * mx).max(0.0),
        s[1] - sum[0] * my,
        s[2] - sum[0] * mz,
        (s[3] - sum[1] * my).max(0.0),
        s[4] - sum[1] * mz,
        (s[5] - sum[2] * mz).max(0.0),
    ];
    let dmax = c[0].max(c[3].max(c[5]));
    let off = c[1].abs().max(c[2].abs().max(c[4].abs()));
    let best = if c[0] >= c[3] && c[0] >= c[5] {
        0
    } else if c[3] >= c[5] {
        1
    } else {
        2
    };
    if dmax <= MINVAL || off <= 0.1 * dmax {
        return Some((None, best));
    }
    // The covariance's first axis by power iteration, then the second in
    // what is left of it.
    let scl = 1.0 / (c[0] + c[3] + c[5]);
    c = c.map(|x| x * scl);
    let mut e0 = match best {
        0 => [c[0], c[1], c[2]],
        1 => [c[1], c[3], c[4]],
        _ => [c[2], c[4], c[5]],
    };
    for _ in 0..3 {
        e0 = mul_sym(&c, e0);
    }
    if !(normalize(&mut e0) >= MINVAL) {
        return Some((None, best));
    }
    let lam0 = dot(e0, mul_sym(&c, e0));
    let defl = [
        c[0] - lam0 * e0[0] * e0[0],
        c[1] - lam0 * e0[0] * e0[1],
        c[2] - lam0 * e0[0] * e0[2],
        c[3] - lam0 * e0[1] * e0[1],
        c[4] - lam0 * e0[1] * e0[2],
        c[5] - lam0 * e0[2] * e0[2],
    ];
    let [ax, ay, az] = e0.map(f64::abs);
    let least = if ax <= ay && ax <= az {
        0
    } else if ay <= az {
        1
    } else {
        2
    };
    let mut u = [0.0; 3];
    u[least] = 1.0;
    u = add_scl(u, e0, -e0[least]);
    normalize(&mut u);
    let mut e1 = u;
    for _ in 0..2 {
        e1 = mul_sym(&defl, e1);
    }
    e1 = add_scl(e1, e0, -dot(e1, e0));
    if !(normalize(&mut e1) >= 1e-6) {
        e1 = u;
    }
    let e2 = cross(e0, e1);
    Some((
        Some([
            e0[0], e0[1], e0[2], e1[0], e1[1], e1[2], e2[0], e2[1], e2[2],
        ]),
        0,
    ))
}

/// `makeAAMM`: the box of one body (its geoms `geoms`) or flex in the
/// sweep's frame, its lower corner then its upper.
fn aamm(
    m: &Model,
    d: &Data,
    sweeps: &[Sweep],
    bf: usize,
    geoms: std::ops::Range<usize>,
    frame: &Frame,
) -> [f64; 6] {
    let mut lo = [0.0; 3];
    let mut hi = [0.0; 3];
    let wide = m.opt.override_contacts.then_some(m.opt.o_margin / 2.0);
    if bf < m.bodies.len() {
        let mut first = true;
        for g in geoms {
            let geom = &m.geoms[g];
            if !geom_collidable(geom) {
                continue;
            }
            let margin = (wide.unwrap_or(geom.margin) + geom.gap).max(0.0);
            let aabb = super::sdf::geom_aabb(m, g);
            let size = [aabb[3], aabb[4], aabb[5]];
            let (xpos, xmat) = (d.geom_xpos[g], &d.geom_xmat[g]);
            let r = geom.rbound;
            let sweep = sweeps.get(g).filter(|s| s.sweep > 0.0);
            let cen = project(frame, xpos);
            let centered = aabb[0] == 0.0 && aabb[1] == 0.0 && aabb[2] == 0.0;
            let (mut a, mut b) = (cen.map(|c| c - r), cen.map(|c| c + r));
            if !(centered && size.iter().all(|s| *s >= r)) {
                let mid = if centered {
                    cen
                } else {
                    project(frame, add(mat_vec(xmat, [aabb[0], aabb[1], aabb[2]]), xpos))
                };
                let axes = [0, 1, 2].map(|k| project(frame, [xmat[k], xmat[3 + k], xmat[6 + k]]));
                for j in 0..3 {
                    let mut half = axes[0][j].abs() * size[0]
                        + axes[1][j].abs() * size[1]
                        + axes[2][j].abs() * size[2];
                    if let Some(s) = sweep {
                        half += norm(s.dw) * r;
                    }
                    a[j] = a[j].max(mid[j] - half);
                    b[j] = b[j].min(mid[j] + half);
                }
            }
            if let Some(s) = sweep {
                let dx = project(frame, s.dx);
                for j in 0..3 {
                    a[j] += dx[j].min(0.0);
                    b[j] += dx[j].max(0.0);
                }
            }
            for j in 0..3 {
                a[j] -= margin;
                b[j] += margin;
                lo[j] = if first { a[j] } else { lo[j].min(a[j]) };
                hi[j] = if first { b[j] } else { hi[j].max(b[j]) };
            }
            first = false;
        }
    } else {
        let fi = bf - m.bodies.len();
        let f = &m.flexes[fi];
        for (i, &v) in d.flexvert_xpos[fi].iter().enumerate() {
            let p = project(frame, v);
            for j in 0..3 {
                lo[j] = if i == 0 { p[j] } else { lo[j].min(p[j]) };
                hi[j] = if i == 0 { p[j] } else { hi[j].max(p[j]) };
            }
        }
        let margin = (wide.unwrap_or(f.exact.margin) + f.exact.gap).max(0.0);
        let pad = match super::rod::box_size(f) {
            Some(b) => f.exact.radius.max((b[0] * b[0] + b[1] * b[1]).sqrt()),
            None => f.exact.radius,
        };
        let bound = pad + margin;
        for j in 0..3 {
            lo[j] -= bound;
            hi[j] += bound;
        }
    }
    for j in 0..3 {
        let tol = AAMM_EPS * (1.0 + lo[j].abs().max(hi[j].abs()));
        lo[j] -= tol;
        hi[j] += tol;
    }
    [lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]]
}

/// The pairs of bodies and flexes (flex f as `nbody + f`) that may touch,
/// the lower first, sorted. `geoms` is each body's range of geoms. The
/// filters by weld, parent, exclusion and sleep are the caller's.
pub(super) fn pairs(
    m: &Model,
    d: &Data,
    sweeps: &[Sweep],
    geoms: &dyn Fn(usize) -> std::ops::Range<usize>,
) -> Vec<(usize, usize)> {
    let nb = m.bodies.len();
    let collidable = |bf: usize| {
        if bf < nb {
            m.bodies[bf].contype != 0 || m.bodies[bf].conaffinity != 0
        } else {
            m.flexes[bf - nb].contype != 0 || m.flexes[bf - nb].conaffinity != 0
        }
    };
    // Bodies paired with everything (`alwaysColliding`): the world, and
    // those without dofs that have a plane.
    let always = |bf: usize| {
        bf < nb
            && ((bf == 0 && !geoms(0).is_empty())
                || (m.bodies[m.bodies[bf].weldid].dofnum == 0
                    && geoms(bf)
                        .any(|g| m.geoms[g].ty == GeomType::Plane && geom_collidable(&m.geoms[g]))))
    };
    let all: Vec<usize> = (0..nb + m.flexes.len())
        .filter(|&i| collidable(i))
        .collect();
    let (fixed, swept): (Vec<usize>, Vec<usize>) = all.iter().partition(|&&i| always(i));
    let mut out = Vec::new();
    for (i, &a) in fixed.iter().enumerate() {
        for &b in fixed[i + 1..].iter().chain(&swept) {
            out.push((a.min(b), a.max(b)));
        }
    }
    let swept: Vec<usize> = swept.into_iter().filter(|&i| i > 0).collect();
    if swept.len() > 1
        && let Some((frame, x)) = sap_frame(m, d)
    {
        let boxes: Vec<[f64; 6]> = swept
            .iter()
            .map(|&i| {
                aamm(
                    m,
                    d,
                    sweeps,
                    i,
                    if i < nb { geoms(i) } else { 0..0 },
                    &frame,
                )
            })
            .collect();
        // `mj_SAP`: the swept axis in single precision, the others exact.
        let [y, z] = [[1, 2], [0, 2], [0, 1]][x];
        let mut order: Vec<usize> = (0..swept.len()).collect();
        order.sort_by(|&i, &j| (boxes[i][x] as f32).total_cmp(&(boxes[j][x] as f32)));
        let mut active: Vec<usize> = Vec::new();
        for j in order {
            let b = &boxes[j];
            let x_min = b[x] as f32;
            if (b[3 + x] as f32) < x_min {
                continue;
            }
            active.retain(|&i| !((boxes[i][3 + x] as f32) < x_min));
            for &i in &active {
                let a = &boxes[i];
                if !(a[y] > b[3 + y] || b[y] > a[3 + y] || a[z] > b[3 + z] || b[z] > a[3 + z]) {
                    out.push((swept[i].min(swept[j]), swept[i].max(swept[j])));
                }
            }
            active.push(j);
        }
    }
    out.sort_unstable();
    out
}

/// Which of a box's half-sizes are infinite (a plane's).
fn infinite(a: &[f64; 6]) -> [bool; 3] {
    [a[3] >= MAXVAL, a[4] >= MAXVAL, a[5] >= MAXVAL]
}

fn any(a: [bool; 3]) -> bool {
    a[0] || a[1] || a[2]
}

fn all(a: [bool; 3]) -> bool {
    a[0] && a[1] && a[2]
}

/// Two frames' relation (`mjOBBFrame`): `R = R1ᵀ·R2`, `|R|` and the offset
/// between their origins in each.
pub(super) struct ObbFrame {
    r: M3,
    ar: M3,
    t1: V3,
    t2: V3,
}

impl ObbFrame {
    /// `initOBBFrame`; `None` for the world's frame.
    pub(super) fn new(one: (V3, &M3), two: Option<(V3, &M3)>) -> Self {
        let (p1, m1) = one;
        let mut r = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                r[3 * i + j] = match two {
                    Some((_, m2)) => m1[i] * m2[j] + m1[3 + i] * m2[3 + j] + m1[6 + i] * m2[6 + j],
                    None => m1[3 * j + i],
                };
            }
        }
        let dp = sub(two.map_or([0.0; 3], |t| t.0), p1);
        Self {
            r,
            ar: r.map(f64::abs),
            t1: mat_t_vec(m1, dp),
            t2: two.map_or(dp, |(_, m2)| mat_t_vec(m2, dp)),
        }
    }

    /// `sepOBBAxes1`: apart along one of box 1's faces' normals.
    fn apart1(&self, a1: &[f64; 6], a2: &[f64; 6], margin: f64) -> bool {
        let (r, ar) = (&self.r, &self.ar);
        (0..3).any(|i| {
            let rc2 = r[3 * i] * a2[0] + r[3 * i + 1] * a2[1] + r[3 * i + 2] * a2[2];
            let dist = (self.t1[i] + rc2) - a1[i];
            let rs2 = ar[3 * i] * a2[3] + ar[3 * i + 1] * a2[4] + ar[3 * i + 2] * a2[5];
            a1[3 + i] + rs2 + margin < dist.abs()
        })
    }

    /// `sepOBBAxes2`: apart along one of box 2's.
    fn apart2(&self, a1: &[f64; 6], a2: &[f64; 6], margin: f64) -> bool {
        let (r, ar) = (&self.r, &self.ar);
        (0..3).any(|i| {
            let rc1 = r[i] * a1[0] + r[3 + i] * a1[1] + r[6 + i] * a1[2];
            let dist = (self.t2[i] - rc1) + a2[i];
            let rs1 = ar[i] * a1[3] + ar[3 + i] * a1[4] + ar[6 + i] * a1[5];
            a2[3 + i] + rs1 + margin < dist.abs()
        })
    }

    /// `collideOBBFrame`.
    pub(super) fn overlap(&self, a1: &[f64; 6], a2: &[f64; 6], margin: f64) -> bool {
        let (i1, i2) = (infinite(a1), infinite(a2));
        if all(i1) || all(i2) {
            return true;
        }
        !(!any(i2) && self.apart1(a1, a2, margin)) && !(!any(i1) && self.apart2(a1, a2, margin))
    }
}

/// `collideOBBLeaf`: two geoms' boxes, `turn` their bodies' relation when
/// both geoms are turned as their bodies' inertia is.
fn leaf_overlap(
    a1: &[f64; 6],
    a2: &[f64; 6],
    one: (V3, &M3),
    two: (V3, &M3),
    margin: f64,
    turn: Option<&ObbFrame>,
) -> bool {
    let (i1, i2) = (infinite(a1), infinite(a2));
    if all(i1) || all(i2) || (any(i1) && any(i2)) {
        return true;
    }
    let mut f = ObbFrame::new(one, Some(two));
    if let Some(t) = turn {
        (f.r, f.ar) = (t.r, t.ar);
    }
    !(!any(i2) && f.apart1(a1, a2, margin)) && !(!any(i1) && f.apart2(a1, a2, margin))
}

/// `collideOBBAABB`: a geom's box against one along the world's axes.
pub(super) fn obb_aabb(a1: &[f64; 6], one: (V3, &M3), a2: &[f64; 6], margin: f64) -> bool {
    let (i1, i2) = (infinite(a1), infinite(a2));
    if all(i1) || all(i2) || (any(i1) && any(i2)) {
        return true;
    }
    let (p, x) = one;
    if !any(i2) {
        let dp = [a2[0] - p[0], a2[1] - p[1], a2[2] - p[2]];
        for i in 0..3 {
            let (m0, m1, m2) = (x[i], x[3 + i], x[6 + i]);
            let dist = (m0 * dp[0] + m1 * dp[1] + m2 * dp[2]) - a1[i];
            let rs2 = m0.abs() * a2[3] + m1.abs() * a2[4] + m2.abs() * a2[5];
            if a1[3 + i] + rs2 + margin < dist.abs() {
                return false;
            }
        }
    }
    if !any(i1) {
        for i in 0..3 {
            let row = &x[3 * i..3 * i + 3];
            let wc1 = p[i] + row[0] * a1[0] + row[1] * a1[1] + row[2] * a1[2];
            let rs1 = row[0].abs() * a1[3] + row[1].abs() * a1[4] + row[2].abs() * a1[5];
            if a2[3 + i] + rs1 + margin < (a2[i] - wc1).abs() {
                return false;
            }
        }
    }
    true
}

/// Two bodies' geoms that may touch, down both trees (`mj_collideTree`'s
/// body : body), sorted.
pub(super) fn tree_pairs(
    m: &Model,
    d: &Data,
    (b1, geoms1): (usize, std::ops::Range<usize>),
    (b2, geoms2): (usize, std::ops::Range<usize>),
) -> Vec<(usize, usize)> {
    let (t1, t2) = (&m.body_bvh[b1], &m.body_bvh[b2]);
    let most = |geoms: std::ops::Range<usize>| {
        geoms.fold(0.0f64, |x, g| {
            let g = &m.geoms[g];
            x.max(if m.opt.override_contacts {
                g.gap
            } else {
                g.margin + g.gap
            })
        })
    };
    let wide = if m.opt.override_contacts {
        m.opt.o_margin
    } else {
        0.0
    };
    let mid_margin = wide + most(geoms1) + most(geoms2);
    let body_same = |b: usize| {
        b == 0
            || m.body_sameframe
                .get(b)
                .is_some_and(|s| matches!(*s, SAMEFRAME_BODY | SAMEFRAME_BODYROT))
    };
    let same = |g: usize, b: usize| match m.geom_sameframe.get(g) {
        Some(&(SAMEFRAME_INERTIA | SAMEFRAME_INERTIAROT)) => true,
        Some(&(SAMEFRAME_BODY | SAMEFRAME_BODYROT)) => body_same(b),
        _ => false,
    };
    let apart = |g: &Geom, contype: u32, conaffinity: u32| {
        (g.contype & conaffinity) == 0 && (contype & g.conaffinity) == 0
    };
    let mut out = Vec::new();
    let mut frame: Option<ObbFrame> = None;
    let mut stack = vec![(0usize, 0usize)];
    while let Some((n1, n2)) = stack.pop() {
        let (c1, c2) = (t1.child[n1], t2.child[n2]);
        let (leaf1, leaf2) = (c1 == [-1, -1], c2 == [-1, -1]);
        if leaf1 && leaf2 {
            let (g1, g2) = (t1.nodeid[n1] as usize, t2.nodeid[n2] as usize);
            let (a, b) = (&m.geoms[g1], &m.geoms[g2]);
            if apart(a, b.contype, b.conaffinity) {
                continue;
            }
            let margin = if m.opt.override_contacts {
                m.opt.o_margin
            } else {
                a.margin + b.margin
            };
            let bound = margin + (a.gap + b.gap);
            if !super::collision::sphere_filter(m, d, &[], g1, g2, bound) {
                continue;
            }
            let round = |p: &Geom, s: &Geom| {
                matches!(p.ty, GeomType::Plane)
                    && matches!(s.ty, GeomType::Sphere)
                    && s.rbound > 0.0
            };
            let spheres = a.ty == GeomType::Sphere
                && b.ty == GeomType::Sphere
                && a.rbound > 0.0
                && b.rbound > 0.0;
            let turn = frame.as_ref().filter(|_| same(g1, b1) && same(g2, b2));
            if (bound >= 0.0 && (spheres || round(a, b) || round(b, a)))
                || leaf_overlap(
                    &super::sdf::geom_aabb(m, g1),
                    &super::sdf::geom_aabb(m, g2),
                    (d.geom_xpos[g1], &d.geom_xmat[g1]),
                    (d.geom_xpos[g2], &d.geom_xmat[g2]),
                    bound,
                    turn,
                )
            {
                out.push((g1, g2));
            }
            continue;
        }
        let cannot = |t: &super::sdf_build::Bvh, n: usize, b: usize| {
            apart(
                &m.geoms[t.nodeid[n] as usize],
                m.bodies[b].contype,
                m.bodies[b].conaffinity,
            )
        };
        if (leaf1 && cannot(t1, n1, b2)) || (leaf2 && cannot(t2, n2, b1)) {
            continue;
        }
        let (a1, a2) = (&t1.aabb[n1], &t2.aabb[n2]);
        if !all(infinite(a1)) && !all(infinite(a2)) {
            let f = frame.get_or_insert_with(|| {
                ObbFrame::new(
                    (d.xipos[b1], &d.ximat[b1]),
                    Some((d.xipos[b2], &d.ximat[b2])),
                )
            });
            if !f.overlap(a1, a2, mid_margin) {
                continue;
            }
        }
        let surface = |a: &[f64; 6]| a[3] * a[4] + a[4] * a[5] + a[5] * a[3];
        let first = if leaf1 != leaf2 {
            leaf2
        } else {
            surface(a1) > surface(a2)
        };
        for c in if first { c1 } else { c2 } {
            if c != -1 {
                stack.push(if first {
                    (c as usize, n2)
                } else {
                    (n1, c as usize)
                });
            }
        }
    }
    out.sort_unstable();
    out
}

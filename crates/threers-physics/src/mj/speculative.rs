//! Speculative contacts (the rigid half of `engine_collision_continuous.c`):
//! a geom that would cross another within the step is advanced along its
//! motion up to the impact, and the contact found there is added now.

use super::collision::{ccd_obj, contact_param_sides, Pre, Side};
use super::gjk::{self, Obj};
use super::math::*;
use super::model::*;
use super::Data;

/// The cap on the steps of the conservative advancement.
const MAXITER: usize = 16;

const MAXVAL: f64 = 1e10;

/// A geom's motion over the step (`mjcGeomSweep`): its centre's
/// displacement, its rotation vector, and a bound on how far any point of
/// its surface travels.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Sweep {
    pub(super) dx: V3,
    pub(super) dw: V3,
    pub(super) sweep: f64,
}

/// `mjc_GeomSupported`, less the signed-distance geoms no sweep takes.
fn supported(t: GeomType) -> bool {
    !matches!(t, GeomType::HField | GeomType::Sdf)
}

/// Every geom's step motion (`mjc_geomStepMotionAll`); empty when
/// speculative contacts are off.
pub(super) fn sweeps(m: &Model, d: &Data) -> Vec<Sweep> {
    if !(m.opt.speculative && m.opt.nativeccd) {
        return Vec::new();
    }
    let mut cvel = vec![[0.0f64; 6]; m.bodies.len()];
    for b in 1..m.bodies.len() {
        let body = &m.bodies[b];
        let mut c = cvel[body.parent];
        for j in body.dofadr..body.dofadr + body.dofnum {
            let qv = d.qvel[j];
            if qv != 0.0 {
                for k in 0..6 {
                    c[k] += d.cdof[j][k] * qv;
                }
            }
        }
        cvel[b] = c;
    }
    let t = m.opt.timestep;
    let paired: Vec<usize> = m.pairs.iter().flat_map(|p| [p.geom1, p.geom2]).collect();
    (0..m.geoms.len())
        .map(|g| {
            let geom = &m.geoms[g];
            if (geom.contype == 0 && geom.conaffinity == 0 && !paired.contains(&g))
                || m.bodies[geom.body].weldid == 0
                || geom.ty == GeomType::Plane
                || !supported(geom.ty)
            {
                return Sweep::default();
            }
            let c = cvel[geom.body];
            let w = [c[0], c[1], c[2]];
            let dif = sub(d.geom_xpos[g], d.subtree_com[m.bodies[geom.body].rootid]);
            let v = sub([c[3], c[4], c[5]], cross(dif, w));
            let dw = if geom.ty == GeomType::Sphere {
                [0.0; 3]
            } else {
                scl(w, t)
            };
            let dx = scl(v, t);
            Sweep {
                dx,
                dw,
                sweep: norm(dx) + norm(dw) * geom.rbound,
            }
        })
        .collect()
}

/// The smaller half-thickness of a pair's boxes (`pairMinSize`).
fn pair_min_size(m: &Model, g1: usize, g2: usize) -> f64 {
    let size = |g: usize| {
        let a = super::sdf::geom_aabb(m, g);
        a[3].min(a[4].min(a[5]))
    };
    if m.geoms[g1].ty == GeomType::Plane {
        size(g2)
    } else if m.geoms[g2].ty == GeomType::Plane {
        size(g1)
    } else {
        size(g1).min(size(g2))
    }
}

/// How far a geom travels when that is past `min_size`, else 0.
fn if_fast(s: &Sweep, min_size: f64) -> f64 {
    if s.sweep > 0.0 && s.sweep >= min_size {
        s.sweep
    } else {
        0.0
    }
}

/// Whether either geom of a pair crosses the pair's thickness in a step.
fn fast(m: &Model, sweeps: &[Sweep], g1: usize, g2: usize) -> bool {
    let min_size = pair_min_size(m, g1, g2);
    if_fast(&sweeps[g1], min_size) > 0.0 || if_fast(&sweeps[g2], min_size) > 0.0
}

/// Whether any geom of a pair of bodies crosses the thinnest of them in a
/// step (`bodyPairHasFastGeom`).
pub(super) fn bodies_fast(
    m: &Model,
    sweeps: &[Sweep],
    one: (usize, std::ops::Range<usize>),
    two: (usize, std::ops::Range<usize>),
) -> bool {
    if sweeps.is_empty() {
        return false;
    }
    let meets = |g: usize, b: usize| {
        let (g, b) = (&m.geoms[g], &m.bodies[b]);
        (g.contype & b.conaffinity) != 0 || (b.contype & g.conaffinity) != 0
    };
    let sides = [(one.1, two.0), (two.1, one.0)];
    let mut min_size = MAXVAL;
    for (geoms, other) in &sides {
        for g in geoms.clone().filter(|&g| meets(g, *other)) {
            if m.geoms[g].ty != GeomType::Plane && supported(m.geoms[g].ty) {
                let a = super::sdf::geom_aabb(m, g);
                min_size = min_size.min(a[3].min(a[4].min(a[5])));
            }
        }
    }
    min_size < MAXVAL
        && sides.iter().any(|(geoms, other)| {
            geoms
                .clone()
                .any(|g| meets(g, *other) && if_fast(&sweeps[g], min_size) > 0.0)
        })
}

/// The bounding-sphere test over the step's motion (`mj_filterSphere`):
/// whether the pair may touch, or `None` when neither geom is fast and the
/// test at rest decides.
pub(super) fn sphere_filter(
    m: &Model,
    d: &Data,
    sweeps: &[Sweep],
    g1: usize,
    g2: usize,
    margin: f64,
) -> Option<bool> {
    if sweeps.is_empty() {
        return None;
    }
    let min_size = pair_min_size(m, g1, g2);
    let s1 = if_fast(&sweeps[g1], min_size);
    let s2 = if_fast(&sweeps[g2], min_size);
    if s1 == 0.0 && s2 == 0.0 {
        return None;
    }
    let dx = |s: f64, g: usize| if s > 0.0 { sweeps[g].dx } else { [0.0; 3] };
    let (dx1, dx2) = (dx(s1, g1), dx(s2, g2));
    let (r1, r2) = (m.geoms[g1].rbound, m.geoms[g2].rbound);
    if r1 > 0.0 && r2 > 0.0 {
        let bound = r1 + r2 + margin;
        let diff = sub(d.geom_xpos[g2], d.geom_xpos[g1]);
        let v = sub(dx2, dx1);
        let vv = dot(v, v);
        let tau = if vv > MINVAL {
            (-dot(diff, v) / vv).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let closest = add_scl(diff, v, tau);
        return Some(dot(closest, closest) <= bound * bound);
    }
    let past = |plane: usize, g: usize, dx: V3, sweep: f64| {
        if m.geoms[plane].ty != GeomType::Plane || m.geoms[g].rbound <= 0.0 {
            return false;
        }
        let n = col(&d.geom_xmat[plane], 2);
        let mut dist = dot(sub(d.geom_xpos[g], d.geom_xpos[plane]), n);
        if sweep > 0.0 {
            dist = dist.min(dist + dot(n, dx));
        }
        dist > margin + m.geoms[g].rbound
    };
    Some(!(past(g1, g2, dx2, s2) || past(g2, g1, dx1, s1)))
}

/// The pair's speculative contacts, when its geoms are fast and no contact
/// found at rest is within the margin.
pub(super) fn contacts(
    m: &Model,
    d: &Data,
    sweeps: &[Sweep],
    g1: usize,
    g2: usize,
    margin: f64,
    found: &[Pre],
) -> Vec<Pre> {
    if sweeps.is_empty()
        || m.geoms[g1].ty == GeomType::HField
        || found.iter().any(|c| c.dist < margin)
        || !fast(m, sweeps, g1, g2)
    {
        return Vec::new();
    }
    advance(m, d, g1, g2, margin, &sweeps[g1], &sweeps[g2])
}

/// A sphere's or capsule's radius, left out of the shape GJK sees.
fn radius(o: &Obj) -> f64 {
    if matches!(o.ty, GeomType::Sphere | GeomType::Capsule) {
        o.size[0]
    } else {
        0.0
    }
}

/// A geom for the distance queries here: spheres and capsules shrunk to a
/// point and a segment.
fn core_obj<'a>(m: &'a Model, d: &Data, g: usize) -> Obj<'a> {
    let mut o = ccd_obj(m, d, g, 0.0);
    o.shrink();
    o
}

/// `advanceGeomPose`
fn advance_pose(o: &mut Obj, s: &Sweep, step: f64) {
    o.pos = add_scl(o.pos, s.dx, step);
    let wnorm = norm(s.dw);
    if wnorm * step < MINVAL {
        return;
    }
    let axis = scl(s.dw, 1.0 / wnorm);
    o.mat = mat_mul(&quat_to_mat(axis_angle_quat(axis, wnorm * step)), &o.mat);
}

/// The distance between two objects where they are, their nearest points
/// (started from those given) and the normal from the first to the second
/// (`evalGeomPairDist`).
fn pair_dist<'a>(
    m: &Model,
    o1: &mut Obj<'a>,
    o2: &mut Obj<'a>,
    distmax: f64,
    x1: &mut V3,
    x2: &mut V3,
) -> (f64, V3) {
    let (r1, r2) = (radius(o1), radius(o2));
    let cutoff = distmax + r1 + r2;
    if o1.ty == GeomType::Plane || o2.ty == GeomType::Plane {
        let first = o1.ty == GeomType::Plane;
        let (plane, other, r) = if first { (o1, o2, r2) } else { (o2, o1, r1) };
        let n = col(&plane.mat, 2);
        let s = other.support([-n[0], -n[1], -n[2]]);
        other.nsupp = 1;
        other.suppind[0] = other.vertindex;
        other.supp[0] = s;
        let x = add_scl(s, n, -r);
        let dist = dot(n, x) - dot(n, plane.pos);
        let on_plane = add_scl(x, n, -dist);
        (*x1, *x2) = if first { (on_plane, x) } else { (x, on_plane) };
        return (dist, scl(n, if first { 1.0 } else { -1.0 }));
    }
    let mut normal = [0.0, 0.0, 1.0];
    let dist = gjk::warm_distance(
        o1,
        o2,
        x1,
        x2,
        cutoff,
        m.opt.ccd_tolerance,
        m.opt.ccd_iterations,
    );
    if dist <= cutoff {
        let mut diff = sub(*x2, *x1);
        if normalize(&mut diff) > 0.0 {
            normal = diff;
        }
        *x1 = add_scl(*x1, normal, r1);
        *x2 = add_scl(*x2, normal, -r2);
    }
    (dist - (r1 + r2), normal)
}

/// The distance to give the contact, so that the constraint's reference
/// takes out the part of the closing speed left after the impact at
/// `t`, and the geoms land at the margin (`contactDist`).
fn contact_dist(
    m: &Model,
    g1: usize,
    g2: usize,
    ipair: Option<usize>,
    margin: f64,
    t: f64,
    closing: f64,
) -> f64 {
    let sol = if m.opt.override_contacts {
        m.opt.o_sol
    } else if let Some(i) = ipair {
        m.pairs[i].sol
    } else {
        contact_param_sides(m, &Side::geom(&m.geoms[g1]), &Side::geom(&m.geoms[g2])).2
    };
    let mut solref = sol.solref;
    if (solref[0] > 0.0) ^ (solref[1] > 0.0) {
        solref = [0.02, 1.0];
    }
    let dt = m.opt.timestep;
    let imp = sol.solimp[1].max(0.0001).min(0.9999);
    let mut delta = sol.solimp[2].max(1e-4);
    let metric = super::efm::is_metric(m);
    if dt > 0.0 {
        let (mut k0, mut b0);
        if solref[0] > 0.0 {
            let tau_ref = if m.opt.refsafe && !metric {
                solref[0].max(2.0 * dt)
            } else {
                solref[0].max(MINVAL)
            };
            let ratio = solref[1].max(MINVAL);
            k0 = (dt * dt) / (tau_ref * tau_ref * ratio * ratio).max(MINVAL);
            b0 = 2.0 * dt / tau_ref;
        } else {
            k0 = -solref[0] * dt * dt;
            b0 = -solref[1] * dt;
        }
        if metric {
            if m.opt.refsafe && solref[0] > 0.0 && k0 > imp {
                let excess = k0 / imp;
                let fmax = 0.9999 * (1.0 - imp) / (imp * (1.0 - 0.9999)).max(MINVAL);
                k0 = imp;
                b0 = (b0 / excess.sqrt()).min(imp * (fmax - 2.0).max(0.0));
            }
            if k0 > MINVAL {
                let rem = 1.0 - t - t * (b0 + k0);
                delta = (rem / k0) * closing;
            }
        } else if k0 > MINVAL {
            let rem = 1.0 - t - b0;
            delta = (rem / k0) * closing;
        }
    }
    margin - delta
}

/// The first explicit pair of two geoms.
fn explicit_pair(m: &Model, g1: usize, g2: usize) -> Option<usize> {
    m.pairs
        .iter()
        .position(|p| (p.geom1, p.geom2) == (g1, g2) || (p.geom1, p.geom2) == (g2, g1))
}

/// Whether the segment geom `g1` sweeps toward `g2` is blocked by another geom
/// it collides with and does not touch already (`isRayOccluded`).
fn ray_occluded(m: &Model, d: &Data, g1: usize, g2: usize, a: V3, b: V3) -> bool {
    let ab = sub(b, a);
    let len2 = dot(ab, ab);
    if len2 < MINVAL * MINVAL {
        return false;
    }
    const EPS: f64 = 1e-5;
    let pnt = add_scl(a, ab, EPS);
    let vec = scl(ab, 1.0 - 2.0 * EPS);
    let mid = add_scl(a, ab, 0.5);
    let half_len = len2.sqrt() / 2.0;
    let (b1, b2) = (m.geoms[g1].body, m.geoms[g2].body);
    let weld = |b: usize| m.bodies[b].weldid;
    let (weld1, weld2) = (weld(b1), weld(b2));
    let p1 = weld(m.bodies[weld1].parent);
    for g3 in 0..m.geoms.len() {
        let geom = &m.geoms[g3];
        if g3 == g1 || g3 == g2 || !supported(geom.ty) {
            continue;
        }
        if geom.rbound > 0.0 {
            let diff = sub(d.geom_xpos[g3], mid);
            let max_r = geom.rbound + half_len;
            if dot(diff, diff) > max_r * max_r {
                continue;
            }
        }
        let b3 = geom.body;
        let weld3 = weld(b3);
        if weld3 == weld1 || (weld3 == weld2 && weld2 != 0) {
            continue;
        }
        let p3 = weld(m.bodies[weld3].parent);
        let ipair = explicit_pair(m, g1, g3);
        let one = &m.geoms[g1];
        if ipair.is_none()
            && (((one.contype & geom.conaffinity) == 0 && (geom.contype & one.conaffinity) == 0)
                || m.excludes.contains(&(b1.min(b3), b1.max(b3)))
                || (m.opt.filterparent && weld1 != 0 && weld3 != 0 && (weld1 == p3 || weld3 == p1)))
        {
            continue;
        }
        let hit = if geom.ty == GeomType::Plane {
            let n = col(&d.geom_xmat[g3], 2);
            let da = dot(sub(a, d.geom_xpos[g3]), n);
            let db = da + dot(ab, n);
            da * db <= 0.0 && (da.abs() > EPS || db.abs() > EPS)
        } else {
            (0.0..=1.0).contains(&super::ray::geom(m, d, g3, pnt, vec).0)
        };
        if hit {
            let margin = if m.opt.override_contacts {
                m.opt.o_margin
            } else {
                ipair.map_or(one.margin + geom.margin, |i| m.pairs[i].margin)
            };
            if !within_margin(m, d, g1, g3, margin) {
                return true;
            }
        }
    }
    false
}

/// `isGeomPairWithinMargin`
fn within_margin(m: &Model, d: &Data, g1: usize, g2: usize, margin: f64) -> bool {
    if m.geoms[g1].ty == GeomType::Plane && m.geoms[g2].ty == GeomType::Plane {
        return false;
    }
    let (mut o1, mut o2) = (core_obj(m, d, g1), core_obj(m, d, g2));
    let tol = margin + m.opt.ccd_tolerance;
    let (mut x1, mut x2) = (o1.pos, o2.pos);
    pair_dist(m, &mut o1, &mut o2, tol, &mut x1, &mut x2).0 <= tol
}

/// Conservative advancement of two geoms over the step
/// (`mjc_advanceGeomPairWithSweep`): the contacts where they meet, placed
/// where the points that meet are now.
fn advance(
    m: &Model,
    d: &Data,
    g1: usize,
    g2: usize,
    margin: f64,
    sw1: &Sweep,
    sw2: &Sweep,
) -> Vec<Pre> {
    let none = Vec::new();
    let (t1, t2) = (m.geoms[g1].ty, m.geoms[g2].ty);
    if !supported(t1) || !supported(t2) || (t1 == GeomType::Plane && t2 == GeomType::Plane) {
        return none;
    }
    let (s1, s2) = (sw1.sweep, sw2.sweep);
    let sweep = s1 + s2;
    if sweep < MINVAL {
        return none;
    }
    let dx = sub(sw1.dx, sw2.dx);
    let rot_sweep = (s1 - norm(sw1.dx)) + (s2 - norm(sw2.dx));
    let (mut o1, mut o2) = (core_obj(m, d, g1), core_obj(m, d, g2));
    let (r1, r2) = (radius(&o1), radius(&o2));
    let distmax = sweep + margin;
    let (mut x1, mut x2) = (o1.pos, o2.pos);
    let (dist0, mut normal) = pair_dist(m, &mut o1, &mut o2, distmax, &mut x1, &mut x2);
    if dist0 <= margin || dist0 - margin > sweep {
        return none;
    }
    // Shrink the gap to 2% of itself, where GJK still gives points.
    let target = 0.02 * (dist0 - margin) + margin;
    let rel_tol = m.opt.ccd_tolerance.max((target - margin) / 2.0);
    let mut t = 0.0;
    let mut dist = dist0;
    for _ in 0..MAXITER {
        let clearance = dist - target;
        if clearance <= rel_tol {
            break;
        }
        let dir_sweep = dot(normal, dx) + rot_sweep;
        if dir_sweep <= MINVAL {
            return none;
        }
        let step = clearance / dir_sweep;
        t += step;
        if t >= 1.0 {
            return none;
        }
        // The nearest points move with their geoms, to start GJK again.
        let local1 = mat_t_vec(&o1.mat, sub(add_scl(x1, normal, -r1), o1.pos));
        let local2 = mat_t_vec(&o2.mat, sub(add_scl(x2, normal, r2), o2.pos));
        advance_pose(&mut o1, sw1, step);
        advance_pose(&mut o2, sw2, step);
        x1 = add(o1.pos, mat_vec(&o1.mat, local1));
        x2 = add(o2.pos, mat_vec(&o2.mat, local2));
        (dist, normal) = pair_dist(m, &mut o1, &mut o2, distmax, &mut x1, &mut x2);
        if dist - margin > (1.0 - t) * sweep {
            return none;
        }
    }

    // How fast the points close along the normal, at the impact and on
    // average.
    let dp1 = add(sw1.dx, cross(sw1.dw, sub(x1, o1.pos)));
    let dp2 = add(sw2.dx, cross(sw2.dw, sub(x2, o2.pos)));
    let vn = dot(normal, sub(dp1, dp2));
    let closing = vn.max((dist0 - dist) / t.max(MINVAL));
    if dist - target > rel_tol {
        if vn <= MINVAL || dist - margin > (1.0 - t) * vn {
            return none;
        }
        t += (dist - target) / vn;
    }
    if closing <= 0.0 {
        return none;
    }

    let mut nx = 1;
    let mut x1_all = [x1; 4];
    let mut x2_all = [x2; 4];
    let mut dist_all = [dist; 4];
    if t1 == GeomType::Plane || t2 == GeomType::Plane || m.opt.multiccd {
        let pad = 2.0 * dist.max(0.0) + (1.0 - t) * closing + m.opt.ccd_tolerance;
        o1.margin = pad;
        o2.margin = pad;
        x1_all[0] = add_scl(x1, normal, pad / 2.0);
        x2_all[0] = add_scl(x2, normal, -pad / 2.0);
        nx = gjk::multicontact(&o1, &o2, &mut x1_all, &mut x2_all, &mut dist_all, None, 4);
        for i in 0..nx {
            x1_all[i] = add_scl(x1_all[i], normal, -pad / 2.0);
            x2_all[i] = add_scl(x2_all[i], normal, pad / 2.0);
        }
    }
    let cdist = contact_dist(m, g1, g2, explicit_pair(m, g1, g2), margin, t, closing);
    let (w1, w2) = (s1 / sweep, s2 / sweep);
    let (g_fast, g_slow) = if s1 >= s2 { (g1, g2) } else { (g2, g1) };
    // A point of the advanced geom, where it is now (`pullbackGeomPoint`).
    let pullback = |x: V3, o: &Obj, g: usize| {
        let local = mat_t_vec(&o.mat, sub(x, o.pos));
        add(mat_vec(&d.geom_xmat[g], local), d.geom_xpos[g])
    };
    let mut con = Vec::new();
    for i in 0..nx {
        let (a, b) = (x1_all[i], x2_all[i]);
        let (a0, b0) = (pullback(a, &o1, g1), pullback(b, &o2, g2));
        if ray_occluded(m, d, g1, g2, a0, a)
            || ray_occluded(m, d, g2, g1, b0, b)
            || ray_occluded(m, d, g_fast, g_slow, a, b)
        {
            continue;
        }
        con.push(Pre {
            dist: cdist,
            pos: [
                w1 * a0[0] + w2 * b0[0],
                w1 * a0[1] + w2 * b0[1],
                w1 * a0[2] + w2 * b0[2],
            ],
            normal,
            tangent: [0.0; 3],
        });
    }
    con
}

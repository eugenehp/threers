//! MuJoCo's sensors (`engine_sensor.c`), read in its three stages — after
//! positions, after velocities, after the constraint solve — and the
//! post-constraint Newton-Euler pass the acceleration and force sensors
//! read (`mj_rnePostConstraint`).

use super::constraint::EfcType;
use super::math::*;
use super::model::*;
use super::smooth::{transform_force, transform_motion};
use super::{collision, Data};

fn frame(d: &Data, o: Obj) -> (V3, M3) {
    match o {
        Obj::Body(b) => (d.xipos[b], d.ximat[b]),
        Obj::XBody(b) => (d.xpos[b], d.xmat[b]),
        Obj::Geom(g) => (d.geom_xpos[g], d.geom_xmat[g]),
        Obj::Site(s) => (d.site_xpos[s], d.site_xmat[s]),
    }
}

fn quat(m: &Model, d: &Data, o: Obj) -> Q4 {
    match o {
        Obj::XBody(b) => d.xquat[b],
        Obj::Body(b) => quat_mul(d.xquat[b], m.bodies[b].iquat),
        Obj::Geom(g) => quat_mul(d.xquat[m.geoms[g].body], m.geoms[g].quat),
        Obj::Site(s) => quat_mul(d.xquat[m.sites[s].body], m.sites[s].quat),
    }
}

fn body_of(m: &Model, o: Obj) -> usize {
    match o {
        Obj::Body(b) | Obj::XBody(b) => b,
        Obj::Geom(g) => m.geoms[g].body,
        Obj::Site(s) => m.sites[s].body,
    }
}

/// An object's spatial velocity at its frame (`mj_objectVelocity`), in
/// its own axes when `local`.
pub fn object_velocity(m: &Model, d: &Data, o: Obj, local: bool) -> S6 {
    let b = body_of(m, o);
    if m.bodies[m.bodies[b].weldid].dofnum == 0 {
        return [0.0; 6];
    }
    let (pos, mat) = frame(d, o);
    transform_motion(
        &d.cvel[b],
        pos,
        d.subtree_com[m.bodies[b].rootid],
        local.then_some(&mat),
    )
}

pub fn object_acceleration(m: &Model, d: &Data, o: Obj, local: bool) -> S6 {
    let b = body_of(m, o);
    if m.bodies[m.bodies[b].weldid].dofnum == 0 {
        return [0.0; 6];
    }
    let (pos, mat) = frame(d, o);
    let com = d.subtree_com[m.bodies[b].rootid];
    let rot = local.then_some(&mat);
    let mut res = transform_motion(&d.cacc[b], pos, com, rot);
    let vel = transform_motion(&d.cvel[b], pos, com, rot);
    let c = cross([vel[0], vel[1], vel[2]], [vel[3], vel[4], vel[5]]);
    for k in 0..3 {
        res[3 + k] += c[k];
    }
    res
}

/// A contact's force and torque in its own frame (`mj_contactForce`).
pub fn contact_force(m: &Model, d: &Data, i: usize) -> S6 {
    let mut r = [0.0; 6];
    let c = &d.contacts[i];
    let Some(a) = c.efc_address else { return r };
    if m.opt.cone == Cone::Pyramidal && c.dim > 1 {
        r[0] = (0..2 * (c.dim - 1)).map(|k| d.efc_force[a + k]).sum();
        for k in 0..c.dim - 1 {
            r[k + 1] = (d.efc_force[a + 2 * k] - d.efc_force[a + 2 * k + 1]) * c.friction[k];
        }
    } else {
        r[..c.dim].copy_from_slice(&d.efc_force[a..a + c.dim]);
    }
    // The net force: the solver's push less the adhesive pull.
    r[0] -= c.adhesion;
    r
}

/// Body accelerations and the forces between bodies and their parents
/// (`mj_rnePostConstraint`).
pub fn rne_post_constraint(m: &Model, d: &mut Data) {
    let nb = m.bodies.len();
    d.cacc = vec![[0.0; 6]; nb];
    if m.opt.gravity_on {
        d.cacc[0] = [
            0.0,
            0.0,
            0.0,
            -m.opt.gravity[0],
            -m.opt.gravity[1],
            -m.opt.gravity[2],
        ];
    }
    let mut ext = vec![[0.0; 6]; nb];
    for i in 1..nb {
        let x = d.xfrc_applied[i];
        if x.iter().any(|v| *v != 0.0) {
            let c = [x[3], x[4], x[5], x[0], x[1], x[2]];
            let f = transform_force(&c, d.subtree_com[m.bodies[i].rootid], d.xipos[i], None);
            for k in 0..6 {
                ext[i][k] += f[k];
            }
        }
    }
    for i in 0..d.contacts.len() {
        if d.contacts[i].efc_address.is_none() {
            continue;
        }
        let lf = contact_force(m, d, i);
        let con = &d.contacts[i];
        // Contacts with a flex are left out (`mj_rnePostConstraint`).
        if con.flex.iter().any(|f| f.is_some()) {
            continue;
        }
        let t = mat_t_vec(&con.frame, [lf[3], lf[4], lf[5]]);
        let f = mat_t_vec(&con.frame, [lf[0], lf[1], lf[2]]);
        let cf = [t[0], t[1], t[2], f[0], f[1], f[2]];
        for (side, sign) in [(0, -1.0), (1, 1.0)] {
            let k = m.geoms[con.geom[side]].body;
            if k != 0 {
                let c = transform_force(&cf, d.subtree_com[m.bodies[k].rootid], con.pos, None);
                for j in 0..6 {
                    ext[k][j] += sign * c[j];
                }
            }
        }
    }
    let mut i = 0;
    while i < d.ne {
        let id = d.efc_id[i];
        let e = &m.equalities[id];
        match e.ty {
            EqType::Connect | EqType::Weld => {
                let weld = e.ty == EqType::Weld;
                let mut cf = [0.0; 6];
                cf[3..].copy_from_slice(&d.efc_force[i..i + 3]);
                if weld {
                    cf[..3].copy_from_slice(&d.efc_force[i + 3..i + 6]);
                }
                let objs = [
                    (e.obj1, 1.0, weld as usize),
                    (e.obj2.unwrap_or(0), -1.0, (!weld) as usize),
                ];
                for (obj, sign, which) in objs {
                    let k = if e.sites { m.sites[obj].body } else { obj };
                    if k == 0 {
                        continue;
                    }
                    let off = if e.sites {
                        m.sites[obj].pos
                    } else {
                        [
                            e.data[3 * which],
                            e.data[3 * which + 1],
                            e.data[3 * which + 2],
                        ]
                    };
                    let pos = add(mat_vec(&d.xmat[k], off), d.xpos[k]);
                    let c = transform_force(&cf, d.subtree_com[m.bodies[k].rootid], pos, None);
                    for j in 0..6 {
                        ext[k][j] += sign * c[j];
                    }
                }
                i += if weld { 6 } else { 3 };
            }
            _ => i += 1,
        }
    }
    let mut int = vec![[0.0; 6]; nb];
    for j in 1..nb {
        let b = &m.bodies[j];
        let mut a = d.cacc[b.parent];
        for k in 0..b.dofnum {
            let dof = b.dofadr + k;
            for c in 0..6 {
                a[c] += d.cdof_dot[dof][c] * d.qvel[dof] + d.cdof[dof][c] * d.qacc[dof];
            }
        }
        d.cacc[j] = a;
        let fb = mul_inert_vec(&d.cinert[j], &a);
        let iv = mul_inert_vec(&d.cinert[j], &d.cvel[j]);
        let cf = cross_force(&d.cvel[j], &iv);
        for c in 0..6 {
            int[j][c] = fb[c] + cf[c] - ext[j][c];
        }
    }
    for j in (1..nb).rev() {
        let p = m.bodies[j].parent;
        let v = int[j];
        for c in 0..6 {
            int[p][c] += v[c];
        }
    }
    d.cfrc_ext = ext;
    d.cfrc_int = int;
}

fn subtree_vel(m: &Model, d: &mut Data) {
    let nb = m.bodies.len();
    let mut vel = vec![[0.0; 6]; nb];
    let mut lin = vec![[0.0; 3]; nb];
    let mut ang = vec![[0.0; 3]; nb];
    for i in 0..nb {
        vel[i] = object_velocity(m, d, Obj::Body(i), false);
        lin[i] = scl([vel[i][3], vel[i][4], vel[i][5]], m.bodies[i].mass);
        let mut dv = mat_t_vec(&d.ximat[i], [vel[i][0], vel[i][1], vel[i][2]]);
        for k in 0..3 {
            dv[k] *= m.bodies[i].inertia[k];
        }
        ang[i] = mat_vec(&d.ximat[i], dv);
    }
    for i in (0..nb).rev() {
        if i > 0 {
            let p = m.bodies[i].parent;
            let l = lin[i];
            lin[p] = add(lin[p], l);
        }
        lin[i] = scl(lin[i], 1.0 / m.bodies[i].subtreemass.max(MINVAL));
    }
    for i in (1..nb).rev() {
        let p = m.bodies[i].parent;
        let dx = sub(d.xipos[i], d.subtree_com[i]);
        let dvv = sub([vel[i][3], vel[i][4], vel[i][5]], lin[i]);
        ang[i] = add(ang[i], cross(dx, scl(dvv, m.bodies[i].mass)));
        let a = ang[i];
        ang[p] = add(ang[p], a);
        let dx = sub(d.subtree_com[i], d.subtree_com[p]);
        let dv = scl(sub(lin[i], lin[p]), m.bodies[i].subtreemass);
        ang[p] = add(ang[p], cross(dx, dv));
    }
    d.subtree_linvel = lin;
    d.subtree_angmom = ang;
}

/// `mj_energyPos`: the potential energy, marked this step's.
pub fn energy_pos(m: &Model, d: &mut Data) {
    d.energy[0] = energy(m, d)[0];
    d.flg_energypos = true;
}

/// `mj_energyVel`: the kinetic energy, marked this step's.
pub fn energy_vel(m: &Model, d: &mut Data) {
    let mv = super::smooth::mul_m(m, d, &d.qvel);
    d.energy[1] = 0.5 * mj_dot(&mv, &d.qvel, m.nv);
    d.flg_energyvel = true;
}

/// Potential and kinetic energy (`mj_energyPos`, `mj_energyVel`).
pub fn energy(m: &Model, d: &Data) -> [f64; 2] {
    let mut pot = 0.0;
    if m.opt.gravity_on {
        for i in 1..m.bodies.len() {
            pot -= m.bodies[i].mass * dot(m.opt.gravity, d.xipos[i]);
        }
    }
    if m.opt.spring {
        // `mju_polyPotential`: the integral of the spring's polynomial.
        let potential = |k: f64, poly: [f64; 2], x: f64| -> f64 {
            let mut res = 0.5 * k * (x * x);
            let mut xpow = x;
            for (i, c) in poly.iter().enumerate() {
                xpow *= x;
                res += c / (i + 3) as f64 * (xpow * x);
            }
            res
        };
        for j in &m.joints {
            let (k, poly) = (j.stiffness, j.stiffness_poly);
            if k == 0.0 && poly == [0.0; 2] {
                continue;
            }
            let mut p = j.qposadr;
            match j.ty {
                JointType::Free | JointType::Ball => {
                    if j.ty == JointType::Free {
                        let dif = sub(
                            [d.qpos[p], d.qpos[p + 1], d.qpos[p + 2]],
                            [m.qpos_spring[p], m.qpos_spring[p + 1], m.qpos_spring[p + 2]],
                        );
                        pot += potential(k, poly, norm(dif));
                        p += 3;
                    }
                    let q = [d.qpos[p], d.qpos[p + 1], d.qpos[p + 2], d.qpos[p + 3]];
                    let s = [
                        m.qpos_spring[p],
                        m.qpos_spring[p + 1],
                        m.qpos_spring[p + 2],
                        m.qpos_spring[p + 3],
                    ];
                    pot += potential(k, poly, norm(sub_quat(q, s)));
                }
                _ => {
                    let x = d.qpos[p] - m.qpos_spring[p];
                    pot += potential(k, poly, x);
                }
            }
        }
        for (t, ten) in m.tendons.iter().enumerate() {
            let len = d.ten_length[t];
            let [lo, hi] = ten.lengthspring;
            let x = if len > hi {
                len - hi
            } else if len < lo {
                len - lo
            } else {
                0.0
            };
            pot += potential(ten.stiffness, ten.stiffness_poly, x);
        }
    }
    let mv = super::smooth::mul_m(m, d, &d.qvel);
    let kin = 0.5 * mj_dot(&mv, &d.qvel, m.nv);
    [pot, kin]
}

/// A ray from `p` along unit `v` against geom `g`: the distance, or none.
fn ray_geom(m: &Model, d: &Data, g: usize, p: V3, v: V3) -> Option<f64> {
    let geom = &m.geoms[g];
    let (gp, gm, s) = (d.geom_xpos[g], &d.geom_xmat[g], geom.size);
    let lp = mat_t_vec(gm, sub(p, gp));
    let lv = mat_t_vec(gm, v);
    let quad = |a: f64, b: f64, c: f64| -> Option<f64> {
        let det = b * b - a * c;
        if det < 0.0 || a < MINVAL {
            return None;
        }
        let sq = det.sqrt();
        let t1 = (-b - sq) / a;
        let t2 = (-b + sq) / a;
        if t1 >= 0.0 {
            Some(t1)
        } else if t2 >= 0.0 {
            Some(t2)
        } else {
            None
        }
    };
    match geom.ty {
        GeomType::Plane => {
            if lv[2] >= 0.0 || lp[2] < 0.0 {
                return None;
            }
            let t = -lp[2] / lv[2];
            let hit = add_scl(lp, lv, t);
            if (s[0] > 0.0 && hit[0].abs() > s[0]) || (s[1] > 0.0 && hit[1].abs() > s[1]) {
                return None;
            }
            Some(t)
        }
        GeomType::Sphere => quad(dot(lv, lv), dot(lp, lv), dot(lp, lp) - s[0] * s[0]),
        GeomType::Ellipsoid => {
            let sp = [lp[0] / s[0], lp[1] / s[1], lp[2] / s[2]];
            let sv = [lv[0] / s[0], lv[1] / s[1], lv[2] / s[2]];
            quad(dot(sv, sv), dot(sp, sv), dot(sp, sp) - 1.0)
        }
        GeomType::Box => {
            let (mut t0, mut t1) = (0.0f64, f64::MAX);
            for k in 0..3 {
                if lv[k].abs() < MINVAL {
                    if lp[k].abs() > s[k] {
                        return None;
                    }
                } else {
                    let a = (-s[k] - lp[k]) / lv[k];
                    let b = (s[k] - lp[k]) / lv[k];
                    t0 = t0.max(a.min(b));
                    t1 = t1.min(a.max(b));
                }
            }
            (t0 <= t1).then_some(t0)
        }
        GeomType::Cylinder | GeomType::Capsule => {
            let mut best: Option<f64> = None;
            let mut take = |t: Option<f64>| {
                if let Some(t) = t
                    && best.is_none_or(|b| t < b)
                {
                    best = Some(t);
                }
            };
            // The side.
            let a = lv[0] * lv[0] + lv[1] * lv[1];
            let b = lp[0] * lv[0] + lp[1] * lv[1];
            let c = lp[0] * lp[0] + lp[1] * lp[1] - s[0] * s[0];
            if let Some(t) = quad(a, b, c)
                && (lp[2] + t * lv[2]).abs() <= s[1]
            {
                take(Some(t));
            }
            if geom.ty == GeomType::Cylinder {
                for z in [-s[1], s[1]] {
                    if lv[2].abs() > MINVAL {
                        let t = (z - lp[2]) / lv[2];
                        let h = add_scl(lp, lv, t);
                        if t >= 0.0 && h[0] * h[0] + h[1] * h[1] <= s[0] * s[0] {
                            take(Some(t));
                        }
                    }
                }
            } else {
                for z in [-s[1], s[1]] {
                    let q = sub(lp, [0.0, 0.0, z]);
                    take(quad(dot(lv, lv), dot(q, lv), dot(q, q) - s[0] * s[0]));
                }
            }
            best
        }
        GeomType::Mesh | GeomType::Sdf => {
            // The hull's bounding sphere is all the vertices give without faces.
            quad(
                dot(lv, lv),
                dot(lp, lv),
                dot(lp, lp) - geom.rbound * geom.rbound,
            )
        }
        GeomType::HField => None,
    }
}

/// The nearest geom along a ray, skipping one body's (`mj_ray`).
pub fn ray(m: &Model, d: &Data, p: V3, v: V3, exclude_body: usize) -> f64 {
    let mut best = -1.0;
    for g in 0..m.geoms.len() {
        if m.geoms[g].body == exclude_body {
            continue;
        }
        if let Some(t) = ray_geom(m, d, g, p, v)
            && (best < 0.0 || t < best)
        {
            best = t;
        }
    }
    best
}

/// MuJoCo's `tactile` sensor: for each taxel (a mesh vertex placed by
/// `geom`), how deep it sits in any geom touching `geom`'s body, by that
/// geom's signed distance; and, when the mesh gives each taxel a frame
/// (a `wedge` or `plate`, or three normals per vertex), the speeds it
/// slides at along the frame's two tangents, summed over what it touches.
fn tactile(m: &Model, d: &Data, geom: usize, taxels: &[[f32; 3]], frames: Option<&[[f32; 3]]>, mquat: Q4) -> Vec<f64> {
    let n = taxels.len();
    let mut out = vec![0.0; 3 * n];
    let weld = |g: usize| m.bodies[m.geoms[g].body].weldid;
    let own = weld(geom);
    let mut others: Vec<usize> = Vec::new();
    for c in &d.contacts {
        let [g1, g2] = c.geom;
        if g1 == usize::MAX || g2 == usize::MAX {
            continue;
        }
        if weld(g1) == own && !others.contains(&g2) {
            others.push(g2);
        }
        if weld(g2) == own && !others.contains(&g1) {
            others.push(g1);
        }
    }
    if others.is_empty() {
        return out;
    }
    let (gpos, gmat) = (d.geom_xpos[geom], &d.geom_xmat[geom]);
    for (j, t) in taxels.iter().enumerate() {
        let xpos = add(mat_vec(gmat, t.map(f64::from)), gpos);
        for &g in &others {
            let lpos = mat_t_vec(&d.geom_xmat[g], sub(xpos, d.geom_xpos[g]));
            let Some(dist) = super::sdf::distance(m, g, lpos) else {
                continue;
            };
            let depth = dist.min(0.0);
            if depth == 0.0 {
                continue;
            }
            out[j] = out[j].max(-depth);
            if let Some(fr) = frames {
                let body = m.geoms[g].body;
                let vs = super::smooth::transform_motion(&d.cvel[own], xpos, d.subtree_com[m.bodies[own].rootid], None);
                let vo = super::smooth::transform_motion(&d.cvel[body], d.geom_xpos[g], d.subtree_com[m.bodies[body].rootid], None);
                let rel = [vs[3] - vo[3], vs[4] - vo[4], vs[5] - vo[5]];
                let t1 = rot_vec_quat(fr[3 * j + 1].map(f64::from), mquat);
                let t2 = rot_vec_quat(fr[3 * j + 2].map(f64::from), mquat);
                out[n + j] += dot(rel, t1).abs();
                out[2 * n + j] += dot(rel, t2).abs();
            }
        }
    }
    out
}

fn write(m: &Model, d: &mut Data, s: &Sensor, vals: &[f64]) {
    let mut out = vals.to_vec();
    out.resize(s.dim, 0.0);
    if s.cutoff > 0.0 {
        match s.ty {
            SensorType::Touch(_) | SensorType::Rangefinder(_) => {
                for x in out.iter_mut() {
                    *x = x.min(s.cutoff);
                }
            }
            SensorType::Contact { .. } => {}
            SensorType::FrameQuat(_)
            | SensorType::BallQuat(_)
            | SensorType::FrameAxis(..)
            | SensorType::GeomNormal(..)
            | SensorType::GeomFromTo(..) => {}
            _ => {
                for x in out.iter_mut() {
                    *x = x.clamp(-s.cutoff, s.cutoff);
                }
            }
        }
    }
    let _ = m;
    // A delayed sensor reports what it read `delay` ago; one read at an
    // interval holds its last reading between.
    if let Some(adr) = s.historyadr {
        let n = s.nsample;
        let len = 2 + n + n * s.dim;
        if s.delay > 0.0 {
            d.sensor_fresh[s.adr..s.adr + s.dim].copy_from_slice(&out);
            out = super::history::read(
                &d.history[adr..adr + len],
                n,
                s.dim,
                d.time - s.delay,
                s.interp,
            );
        } else if s.interval[0] > 0.0 && d.history[adr] + s.interval[0] > d.time {
            out = super::history::read(&d.history[adr..adr + len], n, s.dim, d.time, s.interp);
        }
    }
    d.sensordata[s.adr..s.adr + s.dim].copy_from_slice(&out);
}

fn limit_row(d: &Data, ty: EfcType, id: usize) -> Option<usize> {
    (d.ne + d.nf..d.efc_pos.len()).find(|&j| d.efc_type[j] == ty && d.efc_id[j] == id)
}

pub fn sensor_pos(m: &Model, d: &mut Data) {
    let filter = super::sleep::filtering(m, d);
    for s in m.sensors.iter().filter(|s| s.stage == Stage::Pos) {
        // A sleeping sensor keeps its last reading.
        if filter && super::sleep::sensor(m, d, s) == super::sleep::State::Asleep {
            continue;
        }
        let v: Vec<f64> = match &s.ty {
            SensorType::Magnetometer(site) => {
                mat_t_vec(&d.site_xmat[*site], m.opt.magnetic).to_vec()
            }
            SensorType::Rangefinder(site) => {
                let dir = col(&d.site_xmat[*site], 2);
                vec![ray(m, d, d.site_xpos[*site], dir, m.sites[*site].body)]
            }
            SensorType::JointPos(j) => vec![d.qpos[m.joints[*j].qposadr]],
            SensorType::TendonPos(t) => vec![d.ten_length[*t]],
            SensorType::ActuatorPos(a) => {
                let o = m.actuators[*a].outadr;
                d.actuator_length[o..o + m.actuators[*a].outnum].to_vec()
            }
            SensorType::BallQuat(j) => {
                let a = m.joints[*j].qposadr;
                let mut q = [d.qpos[a], d.qpos[a + 1], d.qpos[a + 2], d.qpos[a + 3]];
                quat_normalize(&mut q);
                q.to_vec()
            }
            SensorType::JointLimitPos(j) => vec![limit_row(d, EfcType::LimitJoint, *j)
                .map_or(0.0, |r| d.efc_pos[r] - d.efc_margin[r])],
            SensorType::TendonLimitPos(t) => vec![limit_row(d, EfcType::LimitTendon, *t)
                .map_or(0.0, |r| d.efc_pos[r] - d.efc_margin[r])],
            SensorType::FramePos(o) | SensorType::FrameAxis(o, _) => {
                let (p, r) = frame(d, *o);
                let axis = match s.ty {
                    SensorType::FrameAxis(_, k) => Some(k),
                    _ => None,
                };
                match s.reference {
                    None => match axis {
                        None => p.to_vec(),
                        Some(k) => col(&r, k).to_vec(),
                    },
                    Some(rf) => {
                        let (pr, rr) = frame(d, rf);
                        match axis {
                            None => mat_t_vec(&rr, sub(p, pr)).to_vec(),
                            Some(k) => mat_t_vec(&rr, col(&r, k)).to_vec(),
                        }
                    }
                }
            }
            SensorType::FrameQuat(o) => {
                let q = quat(m, d, *o);
                match s.reference {
                    None => q.to_vec(),
                    Some(rf) => quat_mul(quat_neg(quat(m, d, rf)), q).to_vec(),
                }
            }
            SensorType::SubtreeCom(b) => d.subtree_com[*b].to_vec(),
            SensorType::GeomDist(a, b, cutoff)
            | SensorType::GeomNormal(a, b, cutoff)
            | SensorType::GeomFromTo(a, b, cutoff) => {
                let mut dist = *cutoff;
                let mut fromto = [0.0; 6];
                for &g1 in a {
                    for &g2 in b {
                        let (dd, ft) = collision::geom_distance(m, d, g1, g2, *cutoff);
                        if dd < dist {
                            dist = dd;
                            fromto = ft;
                        }
                    }
                }
                match s.ty {
                    SensorType::GeomDist(..) => vec![dist],
                    SensorType::GeomNormal(..) => {
                        let mut n = [
                            fromto[3] - fromto[0],
                            fromto[4] - fromto[1],
                            fromto[5] - fromto[2],
                        ];
                        if n != [0.0; 3] {
                            normalize(&mut n);
                        }
                        n.to_vec()
                    }
                    _ => fromto.to_vec(),
                }
            }
            SensorType::CamProjection(site, cam) => {
                // `cam_project`: the focal length in pixels (in single
                // precision from a sensor size, as MuJoCo's floats give it).
                let c = &m.cameras[*cam];
                let res = c.resolution;
                let (fx, fy) = if c.sensorsize[0] != 0.0 && c.sensorsize[1] != 0.0 {
                    (
                        (c.intrinsic[0] / c.sensorsize[0] * res[0] as f32) as f64,
                        (c.intrinsic[1] / c.sensorsize[1] * res[1] as f32) as f64,
                    )
                } else {
                    let f = 0.5 / (c.fovy * std::f64::consts::PI / 360.0).tan() * res[1] as f64;
                    (f, f)
                };
                let rel = sub(d.site_xpos[*site], d.cam_xpos[*cam]);
                let p = mat_t_vec(&d.cam_xmat[*cam], rel);
                let mut denom = p[2];
                if denom.abs() < MINVAL {
                    denom = if denom < 0.0 { denom.min(-MINVAL) } else { denom.max(MINVAL) };
                }
                vec![
                    -fx * (p[0] / denom) + 0.5 * res[0] as f64,
                    fy * (p[1] / denom) + 0.5 * res[1] as f64,
                ]
            }
            SensorType::InsideSite(o, site) => {
                let p = match *o {
                    // A massless body that carries mass below (a flex's
                    // parent) is at its subtree's centre.
                    Obj::Body(b)
                        if b > 0
                            && m.bodies[b].mass < MINVAL
                            && m.bodies[b].subtreemass >= MINVAL =>
                    {
                        d.subtree_com[b]
                    }
                    Obj::Body(b) => d.xipos[b],
                    Obj::XBody(b) => d.xpos[b],
                    Obj::Geom(g) => d.geom_xpos[g],
                    Obj::Site(s) => d.site_xpos[s],
                };
                vec![if inside_site(m, d, *site, p) { 1.0 } else { 0.0 }]
            }
            SensorType::EnergyPotential => {
                if !d.flg_energypos {
                    energy_pos(m, d);
                }
                vec![d.energy[0]]
            }
            // MuJoCo reads it in the position stage too: before the
            // velocity stage, the last one worked out.
            SensorType::EnergyKinetic => {
                if !d.flg_energyvel {
                    energy_vel(m, d);
                }
                vec![d.energy[1]]
            }
            SensorType::Clock => vec![d.time],
            _ => continue,
        };
        write(m, d, s, &v);
    }
}

pub fn sensor_vel(m: &Model, d: &mut Data) {
    if m.sensors.iter().any(|s| {
        matches!(
            s.ty,
            SensorType::SubtreeLinVel(_) | SensorType::SubtreeAngMom(_)
        )
    }) {
        subtree_vel(m, d);
    }
    let filter = super::sleep::filtering(m, d);
    for s in m.sensors.iter().filter(|s| s.stage == Stage::Vel) {
        // A sleeping sensor keeps its last reading.
        if filter && super::sleep::sensor(m, d, s) == super::sleep::State::Asleep {
            continue;
        }
        let v: Vec<f64> = match &s.ty {
            SensorType::Velocimeter(site) => {
                let x = object_velocity(m, d, Obj::Site(*site), true);
                vec![x[3], x[4], x[5]]
            }
            SensorType::Gyro(site) => {
                let x = object_velocity(m, d, Obj::Site(*site), true);
                vec![x[0], x[1], x[2]]
            }
            SensorType::JointVel(j) => vec![d.qvel[m.joints[*j].dofadr]],
            SensorType::TendonVel(t) => vec![d.ten_velocity[*t]],
            SensorType::ActuatorVel(a) => {
                let o = m.actuators[*a].outadr;
                d.actuator_velocity[o..o + m.actuators[*a].outnum].to_vec()
            }
            SensorType::BallAngVel(j) => {
                let a = m.joints[*j].dofadr;
                d.qvel[a..a + 3].to_vec()
            }
            SensorType::JointLimitVel(j) => {
                vec![limit_row(d, EfcType::LimitJoint, *j).map_or(0.0, |r| d.efc_vel[r])]
            }
            SensorType::TendonLimitVel(t) => {
                vec![limit_row(d, EfcType::LimitTendon, *t).map_or(0.0, |r| d.efc_vel[r])]
            }
            SensorType::FrameLinVel(o) | SensorType::FrameAngVel(o) => {
                let mut x = object_velocity(m, d, *o, false);
                if let Some(rf) = s.reference {
                    let (p, _) = frame(d, *o);
                    let (pr, rr) = frame(d, rf);
                    let xr = object_velocity(m, d, rf, false);
                    let mut rel = [0.0; 6];
                    for k in 0..6 {
                        rel[k] = x[k] - xr[k];
                    }
                    let c = cross(sub(p, pr), [xr[0], xr[1], xr[2]]);
                    for k in 0..3 {
                        rel[3 + k] += c[k];
                    }
                    let a = mat_t_vec(&rr, [rel[0], rel[1], rel[2]]);
                    let l = mat_t_vec(&rr, [rel[3], rel[4], rel[5]]);
                    x = [a[0], a[1], a[2], l[0], l[1], l[2]];
                }
                if matches!(s.ty, SensorType::FrameLinVel(_)) {
                    vec![x[3], x[4], x[5]]
                } else {
                    vec![x[0], x[1], x[2]]
                }
            }
            SensorType::SubtreeLinVel(b) => d.subtree_linvel[*b].to_vec(),
            SensorType::SubtreeAngMom(b) => d.subtree_angmom[*b].to_vec(),
            SensorType::EnergyKinetic => {
                if !d.flg_energyvel {
                    energy_vel(m, d);
                }
                vec![d.energy[1]]
            }
            _ => continue,
        };
        write(m, d, s, &v);
    }
}

pub fn sensor_acc(m: &Model, d: &mut Data) {
    if m.sensors.iter().any(|s| {
        matches!(
            s.ty,
            SensorType::Accelerometer(_)
                | SensorType::Force(_)
                | SensorType::Torque(_)
                | SensorType::FrameLinAcc(_)
                | SensorType::FrameAngAcc(_)
        )
    }) {
        rne_post_constraint(m, d);
    }
    let filter = super::sleep::filtering(m, d);
    for s in m.sensors.iter().filter(|s| s.stage == Stage::Acc) {
        // A sleeping sensor keeps its last reading.
        if filter && super::sleep::sensor(m, d, s) == super::sleep::State::Asleep {
            continue;
        }
        let v: Vec<f64> = match &s.ty {
            SensorType::Contact {
                obj1,
                obj2,
                data,
                num,
                reduce,
            } => contact_sensor(m, d, *obj1, *obj2, data, *num, *reduce),
            SensorType::Tactile { geom, taxels, frames, quat } => {
                tactile(m, d, *geom, taxels, frames.as_deref().map(|v| v.as_slice()), *quat)
            }
            SensorType::Touch(site) => {
                let body = m.sites[*site].body;
                let mut total = 0.0;
                for i in 0..d.contacts.len() {
                    let con = &d.contacts[i];
                    let Some([b0, b1]) = con.bodies(m) else {
                        continue;
                    };
                    if con.efc_address.is_none() || (body != b0 && body != b1) {
                        continue;
                    }
                    let f = contact_force(m, d, i);
                    if f[0] <= 0.0 {
                        continue;
                    }
                    let mut r = scl([con.frame[0], con.frame[1], con.frame[2]], f[0]);
                    normalize(&mut r);
                    if body == b1 {
                        r = scl(r, -1.0);
                    }
                    // The contact counts when its ray meets the site's zone.
                    let local = mat_t_vec(&d.site_xmat[*site], sub(con.pos, d.site_xpos[*site]));
                    let lr = mat_t_vec(&d.site_xmat[*site], r);
                    let inside = m.sites[*site].zone.contains(threers::math::Vector3::new(
                        local[0] as f32,
                        local[1] as f32,
                        local[2] as f32,
                    ));
                    let hit = inside
                        || (0..200).any(|k| {
                            let p = add_scl(local, lr, k as f64 * 0.005);
                            m.sites[*site].zone.contains(threers::math::Vector3::new(
                                p[0] as f32,
                                p[1] as f32,
                                p[2] as f32,
                            ))
                        });
                    if hit {
                        total += f[0];
                    }
                }
                vec![total]
            }
            SensorType::Accelerometer(site) => {
                let x = object_acceleration(m, d, Obj::Site(*site), true);
                vec![x[3], x[4], x[5]]
            }
            SensorType::Force(site) | SensorType::Torque(site) => {
                let b = m.sites[*site].body;
                let x = transform_force(
                    &d.cfrc_int[b],
                    d.site_xpos[*site],
                    d.subtree_com[m.bodies[b].rootid],
                    Some(&d.site_xmat[*site]),
                );
                if matches!(s.ty, SensorType::Force(_)) {
                    vec![x[3], x[4], x[5]]
                } else {
                    vec![x[0], x[1], x[2]]
                }
            }
            SensorType::ActuatorFrc(a) => {
                let o = m.actuators[*a].outadr;
                d.actuator_force[o..o + m.actuators[*a].outnum].to_vec()
            }
            SensorType::JointActuatorFrc(j) => vec![d.qfrc_actuator[m.joints[*j].dofadr]],
            SensorType::TendonActuatorFrc(t) => {
                vec![m
                    .actuators
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| a.trn == Trn::Tendon(*t))
                    .map(|(_, a)| d.actuator_force[a.outadr])
                    .sum()]
            }
            SensorType::JointLimitFrc(j) => {
                vec![limit_row(d, EfcType::LimitJoint, *j).map_or(0.0, |r| d.efc_force[r])]
            }
            SensorType::TendonLimitFrc(t) => {
                vec![limit_row(d, EfcType::LimitTendon, *t).map_or(0.0, |r| d.efc_force[r])]
            }
            SensorType::FrameLinAcc(o) | SensorType::FrameAngAcc(o) => {
                let x = object_acceleration(m, d, *o, false);
                if matches!(s.ty, SensorType::FrameLinAcc(_)) {
                    vec![x[3], x[4], x[5]]
                } else {
                    vec![x[0], x[1], x[2]]
                }
            }
            SensorType::User => d.sensordata[s.adr..s.adr + s.dim].to_vec(),
            _ => continue,
        };
        write(m, d, s, &v);
    }
}

/// `mju_insideGeom` for a site's volume: whether `p` is strictly inside.
fn inside_site(m: &Model, d: &Data, site: usize, p: V3) -> bool {
    use threers::loaders::robot::SiteZone as Z;
    let f = super::model::f;
    let v = sub(p, d.site_xpos[site]);
    let l = mat_t_vec(&d.site_xmat[site], v);
    match m.sites[site].zone {
        Z::Sphere { radius } => dot(v, v) < f(radius) * f(radius),
        Z::Capsule {
            radius,
            half_length,
        } => {
            let (r, h) = (f(radius), f(half_length));
            let zc = l[2].clamp(-h, h);
            l[0] * l[0] + l[1] * l[1] + (l[2] - zc) * (l[2] - zc) < r * r
        }
        Z::Ellipsoid { radii } => {
            let s = [f(radii.x), f(radii.y), f(radii.z)];
            l[0] * l[0] / (s[0] * s[0]) + l[1] * l[1] / (s[1] * s[1]) + l[2] * l[2] / (s[2] * s[2])
                < 1.0
        }
        Z::Cylinder {
            radius,
            half_length,
        } => {
            let (r, h) = (f(radius), f(half_length));
            l[2].abs() < h && l[0] * l[0] + l[1] * l[1] < r * r
        }
        Z::Box { half_extents } => {
            let s = [f(half_extents.x), f(half_extents.y), f(half_extents.z)];
            l[0].abs() < s[0] && l[1].abs() < s[1] && l[2].abs() < s[2]
        }
    }
}

/// Whether a contact side (body, geom) is the sensor's object
/// (`checkMatch`); no object matches everything.
fn check_match(m: &Model, body: usize, geom: usize, o: Option<ContactObj>) -> bool {
    match o {
        None | Some(ContactObj::Site(_)) => true,
        Some(ContactObj::Geom(g)) => g == geom,
        Some(ContactObj::Body(b)) => b == body,
        Some(ContactObj::Subtree(root)) => {
            let mut b = body;
            while b > root {
                b = m.bodies[b].parent;
            }
            b == root
        }
    }
}

/// Whether contact `i` matches (`matchContact`): `Some(false)` as is,
/// `Some(true)` with its normal flipped.
fn match_contact(
    m: &Model,
    d: &Data,
    i: usize,
    o1: Option<ContactObj>,
    o2: Option<ContactObj>,
) -> Option<bool> {
    if o1.is_none() && o2.is_none() {
        return Some(false);
    }
    let c = &d.contacts[i];
    if let Some(ContactObj::Site(s)) = o1
        && !inside_site(m, d, s, c.pos)
    {
        return None;
    }
    let (g1, g2) = (c.geom[0], c.geom[1]);
    if g1 == usize::MAX || g2 == usize::MAX {
        return None;
    }
    let (b1, b2) = (m.geoms[g1].body, m.geoms[g2].body);
    let m11 = check_match(m, b1, g1, o1);
    let m12 = check_match(m, b2, g2, o1);
    let m21 = check_match(m, b1, g1, o2);
    let m22 = check_match(m, b2, g2, o2);
    if !m11 && !m12 {
        return None;
    }
    if !m21 && !m22 {
        return None;
    }
    if o1.is_some() && o2.is_some() {
        let regular = m11 && m22;
        let reverse = m12 && m21;
        if regular {
            return Some(false);
        }
        if reverse {
            return Some(true);
        }
        None
    } else if o1.is_some() {
        Some(!m11)
    } else {
        Some(!m22)
    }
}

/// MuJoCo's contact sensor.
fn contact_sensor(
    m: &Model,
    d: &Data,
    o1: Option<ContactObj>,
    o2: Option<ContactObj>,
    data: &[bool; 7],
    num: usize,
    reduce: u8,
) -> Vec<f64> {
    const SIZES: [usize; 7] = [1, 3, 3, 1, 3, 3, 3];
    let size: usize = (0..7).filter(|&k| data[k]).map(|k| SIZES[k]).sum();
    let mut out = vec![0.0; num * size];
    // Matches: (criterion, contact, flip).
    let mut found: Vec<(f64, usize, bool)> = Vec::new();
    for i in 0..d.contacts.len() {
        let Some(flip) = match_contact(m, d, i, o1, o2) else {
            continue;
        };
        let criterion = match reduce {
            1 => d.contacts[i].dist,
            2 => {
                let f = contact_force(m, d, i);
                -(f[0] * f[0] + f[1] * f[1] + f[2] * f[2])
            }
            _ => 0.0,
        };
        found.push((criterion, i, flip));
    }
    let nmatch = found.len();
    let nslot = num.min(nmatch);
    if reduce == 1 || reduce == 2 {
        found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    } else if reduce == 3 {
        // Net force: the force-weighted centroid and the total wrench there.
        let mut wrench = Vec::with_capacity(nmatch);
        for &(_, i, flip) in &found {
            let mut w = contact_force(m, d, i);
            if flip {
                for x in &mut w {
                    *x *= -1.0;
                }
            }
            wrench.push(w);
        }
        let mut point = [0.0; 3];
        let mut total = 0.0;
        for (k, &(_, i, _)) in found.iter().enumerate() {
            let w = wrench[k];
            let weight = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
            point = add_scl(point, d.contacts[i].pos, weight);
            total += weight;
        }
        point = scl(point, 1.0 / total.max(MINVAL));
        let (mut force, mut torque) = ([0.0; 3], [0.0; 3]);
        for (k, &(_, i, _)) in found.iter().enumerate() {
            let c = &d.contacts[i];
            let w = wrench[k];
            let fj = mat_t_vec(&c.frame, [w[0], w[1], w[2]]);
            let tj = mat_t_vec(&c.frame, [w[3], w[4], w[5]]);
            force = add(force, fj);
            torque = add(torque, tj);
            torque = add(torque, cross(sub(c.pos, point), fj));
        }
        let mut at = 0;
        for k in 0..7 {
            if !data[k] {
                continue;
            }
            match k {
                0 => out[at] = nmatch as f64,
                1 => out[at..at + 3].copy_from_slice(&force),
                2 => out[at..at + 3].copy_from_slice(&torque),
                3 => out[at] = 0.0,
                4 => out[at..at + 3].copy_from_slice(&point),
                5 => out[at] = 1.0,
                _ => out[at + 1] = 1.0,
            }
            at += SIZES[k];
        }
        return out;
    }
    let mut at = 0;
    for &(_, i, flip) in found.iter().take(nslot) {
        let c = &d.contacts[i];
        for k in 0..7 {
            if !data[k] {
                continue;
            }
            match k {
                0 => out[at] = nmatch as f64,
                1 | 2 => {
                    let f = contact_force(m, d, i);
                    let base = if k == 1 { 0 } else { 3 };
                    out[at..at + 3].copy_from_slice(&f[base..base + 3]);
                    if flip {
                        out[at + 2] *= -1.0;
                    }
                }
                3 => out[at] = c.dist,
                4 => out[at..at + 3].copy_from_slice(&c.pos),
                5 => {
                    for a in 0..3 {
                        out[at + a] = if flip { -c.frame[a] } else { c.frame[a] };
                    }
                }
                _ => {
                    for a in 0..3 {
                        out[at + a] = if flip {
                            -c.frame[3 + a]
                        } else {
                            c.frame[3 + a]
                        };
                    }
                }
            }
            at += SIZES[k];
        }
    }
    out
}

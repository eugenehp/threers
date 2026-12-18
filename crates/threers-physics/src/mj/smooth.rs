//! MuJoCo's smooth dynamics (`engine_core_smooth.c`): forward kinematics,
//! com-based frames, the mass matrix by composite rigid bodies, velocities,
//! recursive Newton-Euler, tendons and actuator transmissions, Jacobians.

use super::math::*;
use super::model::*;
use super::Data;

/// Bodies' world poses, then their inertial frames, geoms and sites
/// (`mj_kinematics`).
pub fn kinematics(m: &Model, d: &mut Data) {
    d.xpos[0] = [0.0; 3];
    d.xquat[0] = [1.0, 0.0, 0.0, 0.0];
    d.xmat[0] = quat_to_mat(d.xquat[0]);
    for i in 1..m.bodies.len() {
        let b = &m.bodies[i];
        let mut xpos;
        let mut xquat;
        if b.jntnum == 1 && m.joints[b.jntadr].ty == JointType::Free {
            let j = &m.joints[b.jntadr];
            let a = j.qposadr;
            xpos = [d.qpos[a], d.qpos[a + 1], d.qpos[a + 2]];
            xquat = [d.qpos[a + 3], d.qpos[a + 4], d.qpos[a + 5], d.qpos[a + 6]];
            quat_normalize(&mut xquat);
            d.xanchor[b.jntadr] = xpos;
            d.xaxis[b.jntadr] = j.axis;
        } else {
            let p = b.parent;
            let (bpos, bquat) = match b.mocapid {
                Some(k) => {
                    let mut q = d.mocap_quat[k];
                    quat_normalize(&mut q);
                    (d.mocap_pos[k], q)
                }
                None => (b.pos, b.quat),
            };
            if p != 0 {
                xpos = add(mat_vec(&d.xmat[p], bpos), d.xpos[p]);
                xquat = quat_mul(d.xquat[p], bquat);
            } else {
                xpos = bpos;
                xquat = bquat;
            }
            for jid in b.jntadr..b.jntadr + b.jntnum {
                let j = &m.joints[jid];
                let qadr = j.qposadr;
                let xaxis = rot_vec_quat(j.axis, xquat);
                let xanchor = add(rot_vec_quat(j.pos, xquat), xpos);
                match j.ty {
                    JointType::Slide => {
                        xpos = add_scl(xpos, xaxis, d.qpos[qadr] - m.qpos0[qadr]);
                    }
                    JointType::Ball | JointType::Hinge => {
                        let qloc = if j.ty == JointType::Ball {
                            let mut q = [
                                d.qpos[qadr],
                                d.qpos[qadr + 1],
                                d.qpos[qadr + 2],
                                d.qpos[qadr + 3],
                            ];
                            quat_normalize(&mut q);
                            q
                        } else {
                            axis_angle_quat(j.axis, d.qpos[qadr] - m.qpos0[qadr])
                        };
                        xquat = quat_mul(xquat, qloc);
                        let v = rot_vec_quat(j.pos, xquat);
                        xpos = sub(xanchor, v);
                    }
                    JointType::Free => unreachable!("a free joint shares its body"),
                }
                d.xanchor[jid] = xanchor;
                d.xaxis[jid] = xaxis;
            }
        }
        quat_normalize(&mut xquat);
        d.xquat[i] = xquat;
        d.xpos[i] = xpos;
        d.xmat[i] = quat_to_mat(xquat);
    }
    for i in 0..m.bodies.len() {
        let b = &m.bodies[i];
        let (p, r) = local_to_global(d, i, b.ipos, b.iquat);
        d.xipos[i] = p;
        d.ximat[i] = r;
    }
    for (g, geom) in m.geoms.iter().enumerate() {
        let (p, r) = local_to_global(d, geom.body, geom.pos, geom.quat);
        d.geom_xpos[g] = p;
        d.geom_xmat[g] = r;
    }
    for (s, site) in m.sites.iter().enumerate() {
        let (p, r) = local_to_global(d, site.body, site.pos, site.quat);
        d.site_xpos[s] = p;
        d.site_xmat[s] = r;
    }
}

/// Cameras' frames (`mj_camlight`): on their bodies, then tracking or
/// aimed by their mode; `fixed` leaves every one on its body (as
/// `mj_setConst` does).
pub fn camlight(m: &Model, d: &mut Data, fixed: bool) {
    let filter = super::sleep::filtering(m, d);
    for (i, c) in m.cameras.iter().enumerate() {
        let (id, id1) = (c.body, c.target);
        if filter
            && d.body_awake[id] != super::sleep::State::Awake
            && id1.is_none_or(|t| d.body_awake[t] != super::sleep::State::Awake)
        {
            continue;
        }
        let (p, r) = local_to_global(d, id, c.pos, c.quat);
        d.cam_xpos[i] = p;
        d.cam_xmat[i] = r;
        match if fixed { 0 } else { c.mode } {
            1 | 2 => {
                d.cam_xmat[i] = c.mat0;
                d.cam_xpos[i] = if c.mode == 1 {
                    add(d.xpos[id], c.pos0)
                } else {
                    add(d.subtree_com[id], c.poscom0)
                };
            }
            3 | 4 => {
                let Some(t) = id1 else { continue };
                let pos = if c.mode == 3 { d.xpos[t] } else { d.subtree_com[t] };
                let mut z = sub(d.cam_xpos[i], pos);
                normalize(&mut z);
                let mut x = cross([0.0, 0.0, 1.0], z);
                normalize(&mut x);
                let mut y = cross(z, x);
                normalize(&mut y);
                // Rows x, y, z of the transpose: columns of the frame.
                d.cam_xmat[i] = [x[0], y[0], z[0], x[1], y[1], z[1], x[2], y[2], z[2]];
            }
            _ => {}
        }
    }
}

/// A frame on a body (`mj_local2Global`); the product is not
/// renormalized, as MuJoCo leaves it.
fn local_to_global(d: &Data, body: usize, pos: V3, quat: Q4) -> (V3, M3) {
    let p = add(mat_vec(&d.xmat[body], pos), d.xpos[body]);
    let q = quat_mul(d.xquat[body], quat);
    (p, quat_to_mat(q))
}

/// Subtree centres of mass, com-based inertias and motion axes (`mj_comPos`).
pub fn com_pos(m: &Model, d: &mut Data) {
    let n = m.bodies.len();
    for i in 0..n {
        d.subtree_com[i] = scl(d.xipos[i], m.bodies[i].mass);
    }
    for i in (1..n).rev() {
        let p = m.bodies[i].parent;
        let c = d.subtree_com[i];
        d.subtree_com[p] = add(d.subtree_com[p], c);
    }
    for i in 0..n {
        let sm = m.bodies[i].subtreemass;
        d.subtree_com[i] = if sm < MINVAL {
            d.xipos[i]
        } else {
            scl(d.subtree_com[i], 1.0 / sm)
        };
    }
    d.cinert[0] = [0.0; 10];
    for i in 1..n {
        let b = &m.bodies[i];
        let off = sub(d.xipos[i], d.subtree_com[b.rootid]);
        d.cinert[i] = inert_com(b.inertia, &d.ximat[i], off, b.mass);
    }
    for i in 1..n {
        let b = &m.bodies[i];
        for jid in b.jntadr..b.jntadr + b.jntnum {
            let j = &m.joints[jid];
            let da = j.dofadr;
            let off = sub(d.subtree_com[b.rootid], d.xanchor[jid]);
            match j.ty {
                JointType::Free => {
                    for k in 0..3 {
                        let mut c = [0.0; 6];
                        c[3 + k] = 1.0;
                        d.cdof[da + k] = c;
                    }
                    for k in 0..3 {
                        d.cdof[da + 3 + k] = dof_com(col(&d.xmat[i], k), Some(off));
                    }
                }
                JointType::Ball => {
                    for k in 0..3 {
                        d.cdof[da + k] = dof_com(col(&d.xmat[i], k), Some(off));
                    }
                }
                JointType::Slide => d.cdof[da] = dof_com(d.xaxis[jid], None),
                JointType::Hinge => d.cdof[da] = dof_com(d.xaxis[jid], Some(off)),
            }
        }
    }
}

fn dof_com(axis: V3, offset: Option<V3>) -> S6 {
    match offset {
        Some(o) => {
            let c = cross(axis, o);
            [axis[0], axis[1], axis[2], c[0], c[1], c[2]]
        }
        None => [0.0, 0.0, 0.0, axis[0], axis[1], axis[2]],
    }
}

/// The mass matrix by composite rigid bodies, plus armature and tendon
/// armature (`mj_makeM`), and its Cholesky factor.
pub fn make_m(m: &Model, d: &mut Data) {
    let (nb, nv) = (m.bodies.len(), m.nv);
    let mut crb = d.cinert.clone();
    for i in (1..nb).rev() {
        let p = m.bodies[i].parent;
        if p > 0 {
            let c = crb[i];
            for k in 0..10 {
                crb[p][k] += c[k];
            }
        }
    }
    d.crb = crb;
    d.m.iter_mut().for_each(|x| *x = 0.0);
    for i in 0..nv {
        // A simple body's dofs keep their diagonal from `qpos0`.
        if m.body_simple[m.dofs[i].body] != 0
            && let Some(&m0) = m.dof_m0.get(i)
        {
            d.m[i * nv + i] = m0;
            continue;
        }
        d.m[i * nv + i] = m.dofs[i].armature;
        let buf = mul_inert_vec(&d.crb[m.dofs[i].body], &d.cdof[i]);
        let mut j = Some(i);
        while let Some(k) = j {
            let v = dot6(&d.cdof[k], &buf);
            d.m[i * nv + k] += v;
            if k != i {
                d.m[k * nv + i] += v;
            }
            j = m.dofs[k].parent;
        }
    }
    // Tendon armature: M += a · Jᵀ J.
    for (t, ten) in m.tendons.iter().enumerate() {
        if ten.armature == 0.0 {
            continue;
        }
        let row = &d.ten_j[t * nv..(t + 1) * nv];
        for a in 0..nv {
            if row[a] == 0.0 {
                continue;
            }
            for b in 0..nv {
                d.m[a * nv + b] += ten.armature * row[a] * row[b];
            }
        }
    }
    // Only MuJoCo's sparsity: a "simple" body's block is diagonal.
    for i in 0..nv {
        for j in 0..i {
            if !m.dof_ancestors[i].contains(&j) {
                d.m[i * nv + j] = 0.0;
                d.m[j * nv + i] = 0.0;
            }
        }
    }
    d.qld.copy_from_slice(&d.m);
    d.m_rows.clone_from(&m.dof_ancestors);
    factor_ld(&mut d.qld, &mut d.qld_diaginv, &m.dof_ancestors);
}

/// `x = M⁻¹ x`.
pub fn solve_m(m: &Model, d: &Data, x: &mut [f64]) {
    let _ = m;
    solve_ld(&d.qld, &d.qld_diaginv, &d.m_rows, x);
}

/// `M · v`, in `mju_mulSymVecSparse`'s order.
pub fn mul_m(m: &Model, d: &Data, v: &[f64]) -> Vec<f64> {
    let _ = m;
    mul_sym(&d.m, &d.m_rows, v)
}

/// A symmetric matrix of the mass matrix's sparsity times `v`.
pub fn mul_sym(mat: &[f64], rows: &[Vec<usize>], v: &[f64]) -> Vec<f64> {
    let nv = v.len();
    let mut res = vec![0.0; nv];
    for i in 0..nv {
        res[i] = mat[i * nv + i] * v[i];
        for &j in rows[i].iter().rev() {
            let val = mat[i * nv + j];
            res[i] += val * v[j];
            res[j] += val * v[i];
        }
    }
    res
}

/// Com-based body velocities and the motion axes' rates (`mj_comVel`).
pub fn com_vel(m: &Model, d: &mut Data) {
    d.cvel[0] = [0.0; 6];
    // Each joint's `cdof·qvel` is summed first, then added to the
    // velocity (`mju_mulDofVec`, `mju_addTo`).
    let add = |cvel: &mut S6, t: S6| {
        for c in 0..6 {
            cvel[c] += t[c];
        }
    };
    for i in 1..m.bodies.len() {
        let b = &m.bodies[i];
        let mut cvel = d.cvel[b.parent];
        let mut j = 0;
        while j < b.dofnum {
            let dof = b.dofadr + j;
            match m.joints[m.dofs[dof].jnt].ty {
                JointType::Free => {
                    for k in 0..3 {
                        d.cdof_dot[dof + k] = [0.0; 6];
                    }
                    add(&mut cvel, mul_dof_vec(&d.cdof, &d.qvel, dof, 3));
                    for k in 3..6 {
                        d.cdof_dot[dof + k] = cross_motion(&cvel, &d.cdof[dof + k]);
                    }
                    add(&mut cvel, mul_dof_vec(&d.cdof, &d.qvel, dof + 3, 3));
                    j += 6;
                }
                JointType::Ball => {
                    for k in 0..3 {
                        d.cdof_dot[dof + k] = cross_motion(&cvel, &d.cdof[dof + k]);
                    }
                    add(&mut cvel, mul_dof_vec(&d.cdof, &d.qvel, dof, 3));
                    j += 3;
                }
                _ => {
                    d.cdof_dot[dof] = cross_motion(&cvel, &d.cdof[dof]);
                    add(&mut cvel, mul_dof_vec(&d.cdof, &d.qvel, dof, 1));
                    j += 1;
                }
            }
        }
        d.cvel[i] = cvel;
    }
}

/// Recursive Newton-Euler: `M·qacc + c(q, v)` with `qacc` when `with_acc`,
/// else the bias forces alone (`mj_rne`).
pub fn rne(m: &Model, d: &Data, with_acc: bool) -> Vec<f64> {
    let nb = m.bodies.len();
    let mut cacc = vec![[0.0; 6]; nb];
    let mut cfrc = vec![[0.0; 6]; nb];
    if m.opt.gravity_on {
        cacc[0] = [
            0.0,
            0.0,
            0.0,
            -m.opt.gravity[0],
            -m.opt.gravity[1],
            -m.opt.gravity[2],
        ];
    }
    for i in 1..nb {
        let b = &m.bodies[i];
        // cacc = parent's + cdof_dot·qvel (+ cdof·qacc), each sum formed
        // first (`mju_mulDofVec`).
        let tmp = mul_dof_vec(&d.cdof_dot, &d.qvel, b.dofadr, b.dofnum);
        let mut a = [0.0; 6];
        for c in 0..6 {
            a[c] = cacc[b.parent][c] + tmp[c];
        }
        if with_acc {
            let tmp = mul_dof_vec(&d.cdof, &d.qacc, b.dofadr, b.dofnum);
            for c in 0..6 {
                a[c] += tmp[c];
            }
        }
        cacc[i] = a;
        let f = mul_inert_vec(&d.cinert[i], &a);
        let iv = mul_inert_vec(&d.cinert[i], &d.cvel[i]);
        let cf = cross_force(&d.cvel[i], &iv);
        for c in 0..6 {
            cfrc[i][c] = f[c] + cf[c];
        }
    }
    cfrc[0] = [0.0; 6];
    for i in (1..nb).rev() {
        let p = m.bodies[i].parent;
        if p != 0 {
            let c = cfrc[i];
            for k in 0..6 {
                cfrc[p][k] += c[k];
            }
        }
    }
    (0..m.nv)
        .map(|i| dot6(&d.cdof[i], &cfrc[m.dofs[i].body]))
        .collect()
}

/// `mju_mulDofVec`: `Σ dof_k · vec_k` over a body's dofs, zero entries
/// skipped as `mju_mulMatTVec` skips them.
pub fn mul_dof_vec(dof: &[S6], vec: &[f64], adr: usize, n: usize) -> S6 {
    let mut res = [0.0; 6];
    if n == 1 {
        for c in 0..6 {
            res[c] = dof[adr][c] * vec[adr];
        }
        return res;
    }
    for k in adr..adr + n {
        let t = vec[k];
        if t != 0.0 {
            for c in 0..6 {
                res[c] += dof[k][c] * t;
            }
        }
    }
    res
}

/// Translation and rotation Jacobians (`3 × nv` each, row-major) of a world
/// point on `body` (`mj_jac`).
pub fn jac(m: &Model, d: &Data, point: V3, body: usize) -> (Vec<f64>, Vec<f64>) {
    let nv = m.nv;
    let mut jp = vec![0.0; 3 * nv];
    let mut jr = vec![0.0; 3 * nv];
    let off = sub(point, d.subtree_com[m.bodies[body].rootid]);
    let w = m.bodies[body].weldid;
    let wb = &m.bodies[w];
    if wb.dofnum == 0 {
        return (jp, jr);
    }
    let mut i = Some(wb.dofadr + wb.dofnum - 1);
    while let Some(k) = i {
        let c = &d.cdof[k];
        let t = cross([c[0], c[1], c[2]], off);
        for r in 0..3 {
            jr[r * nv + k] = c[r];
            jp[r * nv + k] = c[3 + r] + t[r];
        }
        i = m.dofs[k].parent;
    }
    (jp, jr)
}

/// The Jacobians' time derivatives (`mj_jacDot`).
pub fn jac_dot(m: &Model, d: &Data, point: V3, body: usize) -> (Vec<f64>, Vec<f64>) {
    let nv = m.nv;
    let mut jp = vec![0.0; 3 * nv];
    let mut jr = vec![0.0; 3 * nv];
    let com = d.subtree_com[m.bodies[body].rootid];
    let off = sub(point, com);
    let pvel = transform_motion(&d.cvel[body], point, com, None);
    let w = m.bodies[body].weldid;
    let wb = &m.bodies[w];
    if wb.dofnum == 0 {
        return (jp, jr);
    }
    let mut i = Some(wb.dofadr + wb.dofnum - 1);
    while let Some(k) = i {
        let mut cd = d.cdof_dot[k];
        let c = &d.cdof[k];
        let j = &m.joints[m.dofs[k].jnt];
        let is_quat = j.ty == JointType::Ball || (j.ty == JointType::Free && k >= j.dofadr + 3);
        if is_quat {
            cd = cross_motion(&d.cvel[m.dofs[k].body], c);
        }
        let t1 = cross([cd[0], cd[1], cd[2]], off);
        let t2 = cross([c[0], c[1], c[2]], [pvel[3], pvel[4], pvel[5]]);
        for r in 0..3 {
            jr[r * nv + k] += cd[r];
            jp[r * nv + k] += cd[3 + r] + t1[r] + t2[r];
        }
        i = m.dofs[k].parent;
    }
    (jp, jr)
}

/// A motion vector moved from `oldpos` to `newpos`, then turned into a frame
/// whose axes are `rot`'s columns (`mju_transformSpatial`, motion).
pub fn transform_motion(v: &S6, newpos: V3, oldpos: V3, rot: Option<&M3>) -> S6 {
    let dif = sub(newpos, oldpos);
    let c = cross(dif, [v[0], v[1], v[2]]);
    let mut t = *v;
    t[3] -= c[0];
    t[4] -= c[1];
    t[5] -= c[2];
    match rot {
        Some(r) => {
            let a = mat_t_vec(r, [t[0], t[1], t[2]]);
            let l = mat_t_vec(r, [t[3], t[4], t[5]]);
            [a[0], a[1], a[2], l[0], l[1], l[2]]
        }
        None => t,
    }
}

/// A force vector moved likewise (`mju_transformSpatial`, force).
pub fn transform_force(v: &S6, newpos: V3, oldpos: V3, rot: Option<&M3>) -> S6 {
    let dif = sub(newpos, oldpos);
    let c = cross(dif, [v[3], v[4], v[5]]);
    let mut t = *v;
    t[0] -= c[0];
    t[1] -= c[1];
    t[2] -= c[2];
    match rot {
        Some(r) => {
            let a = mat_t_vec(r, [t[0], t[1], t[2]]);
            let l = mat_t_vec(r, [t[3], t[4], t[5]]);
            [a[0], a[1], a[2], l[0], l[1], l[2]]
        }
        None => t,
    }
}

/// A force and torque at a world point on `body`, as generalized forces
/// added to `target` (`mj_applyFT`).
pub fn apply_ft(
    m: &Model,
    d: &Data,
    force: V3,
    torque: V3,
    point: V3,
    body: usize,
    target: &mut [f64],
) {
    let nv = m.nv;
    let (jp, jr) = jac(m, d, point, body);
    for k in 0..nv {
        target[k] += (0..3)
            .map(|r| jp[r * nv + k] * force[r] + jr[r * nv + k] * torque[r])
            .sum::<f64>();
    }
}

/// Tendon lengths and Jacobians (`mj_tendon`), spatial ones wrapping
/// around spheres and cylinders.
pub fn tendon(m: &Model, d: &mut Data) {
    let nv = m.nv;
    for (i, t) in m.tendons.iter().enumerate() {
        let mut len = 0.0;
        let mut jrow = vec![0.0; nv];
        if !t.spatial {
            for w in &t.wraps {
                if let Wrap::Joint { dof, qposadr, coef } = *w {
                    len += coef * d.qpos[qposadr];
                    jrow[dof] += coef;
                }
            }
        } else {
            let mut divisor = 1.0;
            let n = t.wraps.len();
            let mut j = 0;
            while j + 1 < n {
                match (&t.wraps[j], &t.wraps[j + 1]) {
                    (Wrap::Pulley(div), _) => {
                        divisor = *div;
                        j += 1;
                        continue;
                    }
                    (_, Wrap::Pulley(_)) => {
                        j += 1;
                        continue;
                    }
                    _ => {}
                }
                let Wrap::Site(s0) = t.wraps[j] else {
                    j += 1;
                    continue;
                };
                let mut wpnt = vec![d.site_xpos[s0]];
                let mut wbody = vec![m.sites[s0].body];
                let mut wlen = -1.0;
                let mut step = 1;
                let mut s1 = None;
                if let Wrap::Geom { geom, side } = t.wraps[j + 1] {
                    step = 2;
                    if let Some(Wrap::Site(s)) = t.wraps.get(j + 2) {
                        s1 = Some(*s);
                        let g = &m.geoms[geom];
                        let cyl = g.ty == GeomType::Cylinder;
                        if let Some((p, l)) = wrap(
                            d.site_xpos[s0],
                            d.site_xpos[*s],
                            d.geom_xpos[geom],
                            &d.geom_xmat[geom],
                            g.size[0],
                            cyl,
                            side.map(|s| d.site_xpos[s]),
                        ) {
                            wlen = l;
                            wpnt.push(p[0]);
                            wpnt.push(p[1]);
                            wbody.push(g.body);
                            wbody.push(g.body);
                        }
                    }
                } else if let Wrap::Site(s) = t.wraps[j + 1] {
                    s1 = Some(s);
                }
                let Some(s1) = s1 else {
                    j += step;
                    continue;
                };
                wpnt.push(d.site_xpos[s1]);
                wbody.push(m.sites[s1].body);
                if wlen < 0.0 {
                    len += norm(sub(wpnt[1], wpnt[0])) / divisor;
                } else {
                    len += (norm(sub(wpnt[1], wpnt[0])) + wlen + norm(sub(wpnt[3], wpnt[2])))
                        / divisor;
                }
                for k in 0..wpnt.len() - 1 {
                    if wbody[k] != wbody[k + 1] {
                        let mut dif = sub(wpnt[k + 1], wpnt[k]);
                        normalize(&mut dif);
                        let (j1, _) = jac(m, d, wpnt[k], wbody[k]);
                        let (j2, _) = jac(m, d, wpnt[k + 1], wbody[k + 1]);
                        for c in 0..nv {
                            let v: f64 = (0..3)
                                .map(|r| (j2[r * nv + c] - j1[r * nv + c]) * dif[r])
                                .sum();
                            jrow[c] += v / divisor;
                        }
                    }
                }
                j += step;
            }
        }
        d.ten_length[i] = len;
        d.ten_j[i * nv..(i + 1) * nv].copy_from_slice(&jrow);
    }
}

/// MuJoCo's `mju_wrap`: the path from `x0` to `x1` around a sphere or a
/// cylinder's axis, as its two tangent points and the arc's length.
fn wrap(
    x0: V3,
    x1: V3,
    xpos: V3,
    xmat: &M3,
    radius: f64,
    cylinder: bool,
    side: Option<V3>,
) -> Option<([V3; 2], f64)> {
    let p0 = mat_t_vec(xmat, sub(x0, xpos));
    let p1 = mat_t_vec(xmat, sub(x1, xpos));
    if norm(p0) < MINVAL || norm(p1) < MINVAL {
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
    let mut s = [0.0; 3];
    let mut sd = None;
    if let Some(sp) = side {
        s = mat_t_vec(xmat, sub(sp, xpos));
        let mut v = [dot(s, a0), dot(s, a1)];
        let n = (v[0] * v[0] + v[1] * v[1]).sqrt();
        if n >= MINVAL {
            v = [v[0] / n * radius, v[1] / n * radius];
        } else {
            v = [radius, 0.0];
        }
        sd = Some(v);
    }
    let mut pnt = [0.0; 4];
    let mut wlen = if side.is_some() && norm(s) < radius {
        wrap_inside(&mut pnt, &dd, radius)
    } else {
        wrap_circle(&mut pnt, &dd, sd, radius)
    };
    if wlen < 0.0 {
        return None;
    }
    let mut res = [[0.0; 3]; 2];
    for i in 0..2 {
        res[i] = add(scl(a0, pnt[2 * i]), scl(a1, pnt[2 * i + 1]));
    }
    if cylinder {
        let l0 = ((p0[0] - res[0][0]).powi(2) + (p0[1] - res[0][1]).powi(2)).sqrt();
        let l1 = ((p1[0] - res[1][0]).powi(2) + (p1[1] - res[1][1]).powi(2)).sqrt();
        res[0][2] = p0[2] + (p1[2] - p0[2]) * l0 / (l0 + wlen + l1);
        res[1][2] = p0[2] + (p1[2] - p0[2]) * (l0 + wlen) / (l0 + wlen + l1);
        let h = (res[1][2] - res[0][2]).abs();
        wlen = (wlen * wlen + h * h).sqrt();
    }
    Some((
        [
            add(mat_vec(xmat, res[0]), xpos),
            add(mat_vec(xmat, res[1]), xpos),
        ],
        wlen,
    ))
}

fn is_intersect(p1: [f64; 2], p2: [f64; 2], p3: [f64; 2], p4: [f64; 2]) -> bool {
    let det = (p4[1] - p3[1]) * (p2[0] - p1[0]) - (p4[0] - p3[0]) * (p2[1] - p1[1]);
    if det.abs() < MINVAL {
        return false;
    }
    let a = ((p4[0] - p3[0]) * (p1[1] - p3[1]) - (p4[1] - p3[1]) * (p1[0] - p3[0])) / det;
    let b = ((p2[0] - p1[0]) * (p1[1] - p3[1]) - (p2[1] - p1[1]) * (p1[0] - p3[0])) / det;
    (0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b)
}

fn length_circle(p0: [f64; 2], p1: [f64; 2], ind: bool, radius: f64) -> f64 {
    let n = |p: [f64; 2]| {
        let l = (p[0] * p[0] + p[1] * p[1]).sqrt();
        if l < MINVAL {
            [1.0, 0.0]
        } else {
            [p[0] / l, p[1] / l]
        }
    };
    let (a, b) = (n(p0), n(p1));
    let mut angle = (a[0] * b[0] + a[1] * b[1]).clamp(-1.0, 1.0).acos();
    let c = p0[1] * p1[0] - p0[0] * p1[1];
    if (c > 0.0 && ind) || (c < 0.0 && !ind) {
        angle = 2.0 * std::f64::consts::PI - angle;
    }
    radius * angle
}

fn wrap_circle(pnt: &mut [f64; 4], end: &[f64; 4], side: Option<[f64; 2]>, radius: f64) -> f64 {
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
    let a = (-(dif[0] * end[0] + dif[1] * end[1]) / dd).clamp(0.0, 1.0);
    let tmp = [a * dif[0] + end[0], a * dif[1] + end[1]];
    if tmp[0] * tmp[0] + tmp[1] * tmp[1] > sqrad
        && side.is_none_or(|s| s[0] * tmp[0] + s[1] * tmp[1] >= 0.0)
    {
        return -1.0;
    }
    let sqrt0 = (sqlen0 - sqrad).sqrt();
    let sqrt1 = (sqlen1 - sqrad).sqrt();
    let mut sol = [[[0.0; 2]; 2]; 2];
    let mut good = [0.0; 2];
    for i in 0..2 {
        let sgn = if i == 0 { 1.0 } else { -1.0 };
        sol[i][0] = [
            (end[0] * sqrad + sgn * radius * end[1] * sqrt0) / sqlen0,
            (end[1] * sqrad - sgn * radius * end[0] * sqrt0) / sqlen0,
        ];
        sol[i][1] = [
            (end[2] * sqrad - sgn * radius * end[3] * sqrt1) / sqlen1,
            (end[3] * sqrad + sgn * radius * end[2] * sqrt1) / sqlen1,
        ];
        good[i] = match side {
            Some(s) => {
                let mut t = [sol[i][0][0] + sol[i][1][0], sol[i][0][1] + sol[i][1][1]];
                let l = (t[0] * t[0] + t[1] * t[1]).sqrt();
                if l >= MINVAL {
                    t = [t[0] / l, t[1] / l];
                } else {
                    t = [1.0, 0.0];
                }
                t[0] * s[0] + t[1] * s[1]
            }
            None => {
                let t = [sol[i][0][0] - sol[i][1][0], sol[i][0][1] - sol[i][1][1]];
                -(t[0] * t[0] + t[1] * t[1])
            }
        };
        if is_intersect([end[0], end[1]], sol[i][0], [end[2], end[3]], sol[i][1]) {
            good[i] = -10000.0;
        }
    }
    let i = if good[0] > good[1] { 0 } else { 1 };
    *pnt = [sol[i][0][0], sol[i][0][1], sol[i][1][0], sol[i][1][1]];
    if is_intersect(
        [end[0], end[1]],
        [pnt[0], pnt[1]],
        [end[2], end[3]],
        [pnt[2], pnt[3]],
    ) {
        return -1.0;
    }
    length_circle(sol[i][0], sol[i][1], i == 1, radius)
}

fn wrap_inside(pnt: &mut [f64; 4], end: &[f64; 4], radius: f64) -> f64 {
    let len0 = (end[0] * end[0] + end[1] * end[1]).sqrt();
    let len1 = (end[2] * end[2] + end[3] * end[3]).sqrt();
    let dif = [end[2] - end[0], end[3] - end[1]];
    let dd = dif[0] * dif[0] + dif[1] * dif[1];
    if len0 <= radius || len1 <= radius || radius < MINVAL || len0 < MINVAL || len1 < MINVAL {
        return -1.0;
    }
    if dd > MINVAL {
        let a = -(dif[0] * end[0] + dif[1] * end[1]) / dd;
        if a > 0.0 && a < 1.0 {
            let t = [end[0] + a * dif[0], end[1] + a * dif[1]];
            if (t[0] * t[0] + t[1] * t[1]).sqrt() <= radius {
                return -1.0;
            }
        }
    }
    let mut avg = [0.5 * (end[0] + end[2]), 0.5 * (end[1] + end[3])];
    let l = (avg[0] * avg[0] + avg[1] * avg[1]).sqrt();
    avg = if l >= MINVAL {
        [avg[0] / l * radius, avg[1] / l * radius]
    } else {
        [radius, 0.0]
    };
    *pnt = [avg[0], avg[1], avg[0], avg[1]];
    let a = radius / len0;
    let b = radius / len1;
    let cos_g = (len0 * len0 + len1 * len1 - dd) / (2.0 * len0 * len1);
    if cos_g < -1.0 + MINVAL {
        return -1.0;
    } else if cos_g > 1.0 - MINVAL {
        return 0.0;
    }
    let g = cos_g.acos();
    let mut z = 1.0 - 1e-7;
    let fz = |z: f64| (a * z).asin() + (b * z).asin() - 2.0 * z.asin() + g;
    let mut fv = fz(z);
    if fv > 0.0 {
        return 0.0;
    }
    let mut iter = 0;
    while iter < 20 && fv.abs() > 1e-6 {
        let df = a / (1.0 - z * z * a * a).sqrt().max(MINVAL)
            + b / (1.0 - z * z * b * b).sqrt().max(MINVAL)
            - 2.0 / (1.0 - z * z).sqrt().max(MINVAL);
        if df > -MINVAL {
            return 0.0;
        }
        let z1 = z - fv / df;
        if z1 > z {
            return 0.0;
        }
        z = z1;
        fv = fz(z);
        if fv > 1e-6 {
            return 0.0;
        }
        iter += 1;
    }
    if iter >= 20 {
        return 0.0;
    }
    let (mut vec, ang) = if end[0] * end[3] - end[1] * end[2] > 0.0 {
        ([end[0], end[1]], z.asin() - (a * z).asin())
    } else {
        ([end[2], end[3]], z.asin() - (b * z).asin())
    };
    let l = (vec[0] * vec[0] + vec[1] * vec[1]).sqrt();
    if l >= MINVAL {
        vec = [vec[0] / l, vec[1] / l];
    }
    let (s, c) = ang.sin_cos();
    pnt[0] = radius * (c * vec[0] - s * vec[1]);
    pnt[1] = radius * (s * vec[0] + c * vec[1]);
    pnt[2] = pnt[0];
    pnt[3] = pnt[1];
    0.0
}

/// Actuator lengths and moment arms (`mj_transmission`).
pub fn transmission(m: &Model, d: &mut Data) {
    let nv = m.nv;
    for a in m.actuators.iter() {
        let i = a.outadr;
        // SO(3): three lengths (an exponential map) and three moment rows.
        match a.trn {
            Trn::So3Joint(j) => {
                let jt = &m.joints[j];
                let p = jt.qposadr;
                let mut q = [d.qpos[p], d.qpos[p + 1], d.qpos[p + 2], d.qpos[p + 3]];
                quat_normalize(&mut q);
                let axis = quat_to_vel(q, 1.0);
                for k in 0..3 {
                    d.actuator_length[i + k] = axis[k];
                    let row = &mut d.actuator_moment[(i + k) * nv..(i + k + 1) * nv];
                    row.iter_mut().for_each(|x| *x = 0.0);
                    row[jt.dofadr + k] = 1.0;
                }
                continue;
            }
            Trn::So3Site { site, refsite } => {
                let (sb, rb) = (m.sites[site].body, m.sites[refsite].body);
                let q = quat_mul(m.sites[site].quat, d.xquat[sb]);
                let rq = quat_mul(m.sites[refsite].quat, d.xquat[rb]);
                let vec = sub_quat(q, rq);
                let (_, mut js) = jac(m, d, d.site_xpos[site], sb);
                let (_, jref) = jac(m, d, d.site_xpos[refsite], rb);
                for k in 0..3 * nv {
                    js[k] -= jref[k];
                }
                for c in common_dofs(m, sb, rb) {
                    for r in 0..3 {
                        js[r * nv + c] = 0.0;
                    }
                }
                let xm = d.site_xmat[site];
                for k in 0..3 {
                    d.actuator_length[i + k] = vec[k];
                    let wrench = [xm[k], xm[k + 3], xm[k + 6]];
                    let mut row = vec![0.0; nv];
                    for r in 0..3 {
                        if wrench[r] != 0.0 {
                            for c in 0..nv {
                                row[c] += js[r * nv + c] * wrench[r];
                            }
                        }
                    }
                    d.actuator_moment[(i + k) * nv..(i + k + 1) * nv].copy_from_slice(&row);
                }
                continue;
            }
            _ => {}
        }
        let gear = a.gear;
        let mut row = vec![0.0; nv];
        let mut length = 0.0;
        match a.trn {
            Trn::Joint(j) | Trn::JointInParent(j) => {
                let jt = &m.joints[j];
                let in_parent = matches!(a.trn, Trn::JointInParent(_));
                match jt.ty {
                    JointType::Slide | JointType::Hinge => {
                        length = d.qpos[jt.qposadr] * gear[0];
                        row[jt.dofadr] = gear[0];
                    }
                    JointType::Ball => {
                        let mut q = [0.0; 4];
                        q.copy_from_slice(&d.qpos[jt.qposadr..jt.qposadr + 4]);
                        quat_normalize(&mut q);
                        let axis = quat_to_vel(q, 1.0);
                        // In the parent's frame: turned by the joint's
                        // inverse rotation.
                        let g = if in_parent {
                            rot_vec_quat([gear[0], gear[1], gear[2]], quat_neg(q))
                        } else {
                            [gear[0], gear[1], gear[2]]
                        };
                        length = dot(axis, g);
                        row[jt.dofadr..jt.dofadr + 3].copy_from_slice(&g);
                    }
                    JointType::Free => {
                        let mut g = gear;
                        if in_parent {
                            let a = jt.qposadr + 3;
                            let mut q = [d.qpos[a], d.qpos[a + 1], d.qpos[a + 2], d.qpos[a + 3]];
                            quat_normalize(&mut q);
                            let r = rot_vec_quat([gear[3], gear[4], gear[5]], quat_neg(q));
                            g[3..].copy_from_slice(&r);
                        }
                        row[jt.dofadr..jt.dofadr + 6].copy_from_slice(&g);
                    }
                }
            }
            Trn::Tendon(t) => {
                length = d.ten_length[t] * gear[0];
                for k in 0..nv {
                    row[k] = d.ten_j[t * nv + k] * gear[0];
                }
            }
            Trn::So3Joint(_) | Trn::So3Site { .. } => unreachable!(),
            Trn::SliderCrank { crank, slider, rod } => {
                // length = a·v − √((a·v)² + r² − v·v), the slider's axis `a`,
                // `v` from the slider to the crank.
                let sm = &d.site_xmat[slider];
                let axis = [sm[2], sm[5], sm[8]];
                let vec = sub(d.site_xpos[crank], d.site_xpos[slider]);
                let av = dot(vec, axis);
                let det = av * av + rod * rod - dot(vec, vec);
                let (ok, sdet) = if det <= 0.0 { (false, 0.0) } else { (true, det.sqrt()) };
                length = if ok { av - sdet } else { av };
                let (dlda, dldv) = if ok {
                    let mut dldv = scl(axis, 1.0 - av / sdet);
                    let t = scl(vec, 1.0 / sdet);
                    for k in 0..3 {
                        dldv[k] += t[k];
                    }
                    (scl(vec, 1.0 - av / sdet), dldv)
                } else {
                    (vec, axis)
                };
                // The axis's Jacobian (`mj_jacPointAxis`) and the crank's
                // relative to the slider's.
                let sb = m.sites[slider].body;
                let (js, jr) = jac(m, d, d.site_xpos[slider], sb);
                let mut ja = vec![0.0; 3 * nv];
                for i in 0..nv {
                    ja[i] = jr[nv + i] * axis[2] - jr[2 * nv + i] * axis[1];
                    ja[nv + i] = jr[2 * nv + i] * axis[0] - jr[i] * axis[2];
                    ja[2 * nv + i] = jr[i] * axis[1] - jr[nv + i] * axis[0];
                }
                let (mut jc, _) = jac(m, d, d.site_xpos[crank], m.sites[crank].body);
                for k in 0..3 * nv {
                    jc[k] -= js[k];
                }
                for j in 0..nv {
                    let mut r = 0.0;
                    for k in 0..3 {
                        r += dlda[k] * ja[k * nv + j] + dldv[k] * jc[k * nv + j];
                    }
                    row[j] = r * gear[0];
                }
                length *= gear[0];
            }
            Trn::Site { site, refsite } => {
                let (jp, jr) = jac(m, d, d.site_xpos[site], m.sites[site].body);
                match refsite {
                    None => {
                        let wt = mat_vec(&d.site_xmat[site], [gear[0], gear[1], gear[2]]);
                        let wr = mat_vec(&d.site_xmat[site], [gear[3], gear[4], gear[5]]);
                        for k in 0..nv {
                            row[k] = (0..3)
                                .map(|r| jp[r * nv + k] * wt[r] + jr[r * nv + k] * wr[r])
                                .sum();
                        }
                    }
                    Some(rs) => {
                        let common = common_dofs(m, m.sites[site].body, m.sites[rs].body);
                        if gear[..3].iter().any(|g| *g != 0.0) {
                            let v = mat_t_vec(
                                &d.site_xmat[rs],
                                sub(d.site_xpos[site], d.site_xpos[rs]),
                            );
                            length += dot(v, [gear[0], gear[1], gear[2]]);
                            let (jref, _) = jac(m, d, d.site_xpos[rs], m.sites[rs].body);
                            let w = mat_vec(&d.site_xmat[rs], [gear[0], gear[1], gear[2]]);
                            for k in 0..nv {
                                if common.contains(&k) {
                                    continue;
                                }
                                row[k] += (0..3)
                                    .map(|r| (jp[r * nv + k] - jref[r * nv + k]) * w[r])
                                    .sum::<f64>();
                            }
                        }
                        if gear[3..].iter().any(|g| *g != 0.0) {
                            let q = quat_mul(d.xquat[m.sites[site].body], m.sites[site].quat);
                            let rq = quat_mul(d.xquat[m.sites[rs].body], m.sites[rs].quat);
                            let v = sub_quat(q, rq);
                            length += dot(v, [gear[3], gear[4], gear[5]]);
                            let (_, jrref) = jac(m, d, d.site_xpos[rs], m.sites[rs].body);
                            let w = mat_vec(&d.site_xmat[rs], [gear[3], gear[4], gear[5]]);
                            for k in 0..nv {
                                if common.contains(&k) {
                                    continue;
                                }
                                row[k] += (0..3)
                                    .map(|r| (jr[r * nv + k] - jrref[r * nv + k]) * w[r])
                                    .sum::<f64>();
                            }
                        }
                    }
                }
            }
            Trn::Body(body) => {
                // Adhesion: the average of the body's contact normals'
                // Jacobians, negated to pull (`mjTRN_BODY`).
                let elliptic = m.opt.cone == Cone::Elliptic;
                let mut efc = vec![0.0; d.efc_pos.len()];
                let mut excluded = vec![0.0; nv];
                let mut counter = 0usize;
                for c in &d.contacts {
                    let Some([b1, b2]) = c.bodies(m) else {
                        continue;
                    };
                    if b1 != body && b2 != body {
                        continue;
                    }
                    if c.exclude == 0 {
                        let Some(adr) = c.efc_address else { continue };
                        counter += 1;
                        if c.dim == 1 || elliptic {
                            efc[adr] = 1.0;
                        } else {
                            let np = c.dim - 1;
                            for k in 0..2 * np {
                                efc[adr + k] = 0.5 / np as f64;
                            }
                        }
                    } else if c.exclude == 1 {
                        counter += 1;
                        let (j1, _) = jac(m, d, c.pos, b1);
                        let (j2, _) = jac(m, d, c.pos, b2);
                        for k in 0..nv {
                            excluded[k] += (0..3)
                                .map(|a| c.frame[a] * (j2[a * nv + k] - j1[a * nv + k]))
                                .sum::<f64>();
                        }
                    }
                }
                if counter > 0 {
                    row = super::constraint::mul_jac_t(d, nv, &efc);
                    for k in 0..nv {
                        row[k] = (row[k] + excluded[k]) * (-1.0 / counter as f64);
                    }
                }
            }
        }
        d.actuator_length[i] = length;
        d.actuator_moment[i * nv..(i + 1) * nv].copy_from_slice(&row);
    }
}

/// The dofs two bodies share (the common ancestor chain).
fn common_dofs(m: &Model, b0: usize, b1: usize) -> Vec<usize> {
    let last = |b: usize| {
        let w = &m.bodies[m.bodies[b].weldid];
        (w.dofnum > 0).then(|| w.dofadr + w.dofnum - 1)
    };
    let (mut d0, mut d1) = (last(b0), last(b1));
    while let (Some(a), Some(b)) = (d0, d1) {
        if a == b {
            break;
        }
        if a < b {
            d1 = m.dofs[b].parent;
        } else {
            d0 = m.dofs[a].parent;
        }
    }
    let mut out = Vec::new();
    if let (Some(a), Some(b)) = (d0, d1)
        && a == b
    {
        let mut k = Some(a);
        while let Some(x) = k {
            out.push(x);
            k = m.dofs[x].parent;
        }
    }
    out
}

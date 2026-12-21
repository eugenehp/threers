//! MuJoCo's smooth dynamics (`engine_core_smooth.c`): forward kinematics,
//! com-based frames, the mass matrix by composite rigid bodies, velocities,
//! recursive Newton-Euler, tendons and actuator transmissions, Jacobians.

use super::math::*;
use super::model::*;
use super::Data;

/// Bodies' world poses, then their inertial frames, geoms and sites, the
/// sleeping trees changed from outside woken in between (`mj_kinematics`).
pub fn kinematics(m: &Model, d: &mut Data) {
    kinematics1(m, d);
    if super::sleep::wake(m, d) {
        super::sleep::update(m, d, false);
    }
    kinematics2(m, d);
}

/// Bodies' world poses (`mj_kinematics1`).
fn kinematics1(m: &Model, d: &mut Data) {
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
        // A sleeping body that moved: its tree is marked to be woken.
        if m.opt.sleep && b.jntnum > 0 && d.body_awake[i] == super::sleep::State::Asleep {
            if xpos == d.xpos[i] && xquat == d.xquat[i] {
                continue;
            }
            d.tree_awake[m.body_treeid[i].unwrap()] = true;
        }
        d.xquat[i] = xquat;
        d.xpos[i] = xpos;
        d.xmat[i] = quat_to_mat(xquat);
    }
}

/// Bodies' inertial frames, geoms and sites (`mj_kinematics2`).
fn kinematics2(m: &Model, d: &mut Data) {
    for i in 0..m.bodies.len() {
        let b = &m.bodies[i];
        let (p, r) = local_to_global_same(d, i, b.ipos, b.iquat, m.body_sameframe[i]);
        d.xipos[i] = p;
        d.ximat[i] = r;
    }
    for (g, geom) in m.geoms.iter().enumerate() {
        let (p, r) = local_to_global_same(d, geom.body, geom.pos, geom.quat, m.geom_sameframe[g]);
        d.geom_xpos[g] = p;
        d.geom_xmat[g] = r;
    }
    for (s, site) in m.sites.iter().enumerate() {
        let (p, r) = local_to_global_same(d, site.body, site.pos, site.quat, m.site_sameframe[s]);
        d.site_xpos[s] = p;
        d.site_xmat[s] = r;
    }
}

/// A site's orientation as a quaternion (`site_xquat`, as
/// `local2GlobalQuat` writes it beside `site_xmat`).
pub fn site_xquat(m: &Model, d: &Data, s: usize) -> Q4 {
    use super::setconst::{
        SAMEFRAME_BODY, SAMEFRAME_BODYROT, SAMEFRAME_INERTIA, SAMEFRAME_INERTIAROT,
    };
    let site = &m.sites[s];
    let b = site.body;
    // The body's inertial frame's (`xiquat`).
    let xiquat = || match m.body_sameframe[b] {
        SAMEFRAME_BODY | SAMEFRAME_BODYROT => d.xquat[b],
        _ if b == 0 => [1.0, 0.0, 0.0, 0.0],
        _ => quat_mul(d.xquat[b], m.bodies[b].iquat),
    };
    match m.site_sameframe[s] {
        SAMEFRAME_BODY | SAMEFRAME_BODYROT => d.xquat[b],
        SAMEFRAME_INERTIA | SAMEFRAME_INERTIAROT => xiquat(),
        _ => quat_mul(d.xquat[b], site.quat),
    }
}

/// A frame on a body by its `mjtSameFrame` class (`local2GlobalQuat`):
/// one that coincides with the body's frame or its inertial frame is
/// copied from it, position, orientation or both.
fn local_to_global_same(d: &Data, body: usize, pos: V3, quat: Q4, sameframe: u8) -> (V3, M3) {
    use super::setconst::{
        SAMEFRAME_BODY, SAMEFRAME_BODYROT, SAMEFRAME_INERTIA, SAMEFRAME_INERTIAROT,
    };
    let p = match sameframe {
        SAMEFRAME_BODY => d.xpos[body],
        SAMEFRAME_INERTIA => d.xipos[body],
        _ => add(mat_vec(&d.xmat[body], pos), d.xpos[body]),
    };
    let r = match sameframe {
        SAMEFRAME_BODY | SAMEFRAME_BODYROT => d.xmat[body],
        SAMEFRAME_INERTIA | SAMEFRAME_INERTIAROT => d.ximat[body],
        _ => quat_to_mat(quat_mul(d.xquat[body], quat)),
    };
    (p, r)
}

/// Cameras' frames (`mj_camlight`): on their bodies, then tracking or
/// aimed by their mode; `fixed` leaves every one on its body (as
/// `mj_setConst` does).
pub fn camlight(m: &Model, d: &mut Data, fixed: bool) {
    for (i, c) in m.cameras.iter().enumerate() {
        let (id, id1) = (c.body, c.target);
        // Left alone when its bodies cannot have moved; the centre of mass
        // of a static body's subtree may have (`camLightSkip`).
        if m.opt.sleep && d.body_awake[id] != super::sleep::State::Awake {
            use super::sleep::State;
            let skip = match c.mode {
                2 => d.body_awake[id] == State::Asleep,
                3 => id1.is_none_or(|t| d.body_awake[t] != State::Awake),
                4 => id1.is_none_or(|t| d.body_awake[t] == State::Asleep),
                _ => true,
            };
            if skip {
                continue;
            }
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
                let pos = if c.mode == 3 {
                    d.xpos[t]
                } else {
                    d.subtree_com[t]
                };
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
    lights(m, d, fixed);
}

/// Lights' places (`mj_camlight`'s second half): on their bodies, then
/// tracking or aimed by their mode.
fn lights(m: &Model, d: &mut Data, fixed: bool) {
    for (i, l) in m.lights.iter().enumerate() {
        let (id, id1) = (l.body, l.target);
        if m.opt.sleep && d.body_awake[id] != super::sleep::State::Awake {
            use super::sleep::State;
            let skip = match l.mode {
                2 => d.body_awake[id] == State::Asleep,
                3 => id1.is_none_or(|t| d.body_awake[t] != State::Awake),
                4 => id1.is_none_or(|t| d.body_awake[t] == State::Asleep),
                _ => true,
            };
            if skip {
                continue;
            }
        }
        d.light_xpos[i] = add(mat_vec(&d.xmat[id], l.pos), d.xpos[id]);
        d.light_xdir[i] = rot_vec_quat(l.dir, d.xquat[id]);
        match if fixed { 0 } else { l.mode } {
            1 | 2 => {
                d.light_xdir[i] = l.dir0;
                d.light_xpos[i] = if l.mode == 1 {
                    add(d.xpos[id], l.pos0)
                } else {
                    add(d.subtree_com[id], l.poscom0)
                };
            }
            3 | 4 => {
                if let Some(t) = id1 {
                    let at = if l.mode == 3 {
                        d.xpos[t]
                    } else {
                        d.subtree_com[t]
                    };
                    d.light_xdir[i] = sub(at, d.light_xpos[i]);
                }
            }
            _ => {}
        }
        normalize(&mut d.light_xdir[i]);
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
    // Sleeping bodies keep theirs; an awake or static parent takes a
    // sleeping child's moment from it.
    let filter = super::sleep::filtering(m, d);
    let asleep: Vec<bool> = (0..n)
        .map(|i| filter && d.body_awake[i] == super::sleep::State::Asleep)
        .collect();
    for i in 0..n {
        if !asleep[i] {
            d.subtree_com[i] = scl(d.xipos[i], m.bodies[i].mass);
        }
    }
    for i in (1..n).rev() {
        let p = m.bodies[i].parent;
        if asleep[p] {
            continue;
        }
        let c = d.subtree_com[i];
        let c = if asleep[i] {
            scl(c, m.bodies[i].subtreemass)
        } else {
            c
        };
        d.subtree_com[p] = add(d.subtree_com[p], c);
    }
    for i in 0..n {
        if asleep[i] {
            continue;
        }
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
            // On M's lower triangle, the upper one its mirror.
            for b in 0..=a {
                d.m[a * nv + b] += ten.armature * row[a] * row[b];
                d.m[b * nv + a] = d.m[a * nv + b];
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
    let at = |j: &[f64], k: usize, v: V3| j[k] * v[0] + j[nv + k] * v[1] + j[2 * nv + k] * v[2];
    for k in 0..nv {
        target[k] += at(&jp, k, force);
        target[k] += at(&jr, k, torque);
    }
}

pub use super::tendon::tendon;

/// The dofs of an output's moment row (`moment_colind`): its ball or free
/// joint's, its tendon's, else those with a moment (`compressMomentRow`).
pub fn moment_cols(m: &Model, d: &Data, out: usize) -> Vec<usize> {
    let a = m
        .actuators
        .iter()
        .rfind(|a| a.outadr <= out)
        .expect("an output's actuator");
    match a.trn {
        Trn::Joint(j) | Trn::JointInParent(j) => {
            let jt = &m.joints[j];
            (jt.dofadr..jt.dofadr + jt.ty.nv()).collect()
        }
        Trn::Tendon(t) => m.ten_cols[t].clone(),
        _ => (0..m.nv)
            .filter(|&k| d.actuator_moment[out * m.nv + k] != 0.0)
            .collect(),
    }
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
                let q = quat_mul(d.xquat[sb], m.sites[site].quat);
                let rq = quat_mul(d.xquat[rb], m.sites[refsite].quat);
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
                let (ok, sdet) = if det <= 0.0 {
                    (false, 0.0)
                } else {
                    (true, det.sqrt())
                };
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
                            row[k] = (0..3).map(|r| jp[r * nv + k] * wt[r]).sum::<f64>()
                                + (0..3).map(|r| jr[r * nv + k] * wr[r]).sum::<f64>();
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
                    // Not with a flex.
                    if c.geom.contains(&usize::MAX) {
                        continue;
                    }
                    let [b1, b2] = c.geom.map(|g| m.geoms[g].body);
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

//! MuJoCo's utility API on the joint-space engine: the state as a vector
//! (`mj_getState`, `mj_setState`), Jacobians of named frames, the mass
//! matrix and its factor, position differences, total mass, the bad-state
//! checks `mj_step` runs, many rays at once, and finite-difference
//! transition and inverse-dynamics derivatives (`mjd_transitionFD`,
//! `mjd_inverseFD`).

use super::math::*;
use super::model::*;
use super::Data;

/// Parts of the state (`mjtState`), as bits to combine.
pub mod state {
    pub const TIME: u32 = 1 << 0;
    pub const QPOS: u32 = 1 << 1;
    pub const QVEL: u32 = 1 << 2;
    pub const ACT: u32 = 1 << 3;
    pub const HISTORY: u32 = 1 << 4;
    pub const WARMSTART: u32 = 1 << 5;
    pub const CTRL: u32 = 1 << 6;
    pub const QFRC_APPLIED: u32 = 1 << 7;
    pub const XFRC_APPLIED: u32 = 1 << 8;
    pub const EQ_ACTIVE: u32 = 1 << 9;
    pub const MOCAP_POS: u32 = 1 << 10;
    pub const MOCAP_QUAT: u32 = 1 << 11;
    /// What has yielded, and the frames that rods carry (`mjData.plastic`).
    pub const PLASTIC: u32 = 1 << 14;
    pub const PHYSICS: u32 = QPOS | QVEL | ACT | HISTORY | PLASTIC;
    pub const FULLPHYSICS: u32 = TIME | PHYSICS;
    pub const USER: u32 = CTRL | QFRC_APPLIED | XFRC_APPLIED | EQ_ACTIVE | MOCAP_POS | MOCAP_QUAT;
    pub const INTEGRATION: u32 = FULLPHYSICS | USER | WARMSTART;
}

fn element_size(m: &Model, d: &Data, bit: u32) -> usize {
    match bit {
        state::TIME => 1,
        state::QPOS => m.nq,
        state::QVEL | state::WARMSTART | state::QFRC_APPLIED => m.nv,
        state::ACT => m.na,
        state::HISTORY => m.nhistory,
        state::CTRL => m.nu,
        state::XFRC_APPLIED => 6 * m.bodies.len(),
        state::EQ_ACTIVE => m.equalities.len(),
        state::MOCAP_POS => 3 * d.mocap_pos.len(),
        state::MOCAP_QUAT => 4 * d.mocap_quat.len(),
        state::PLASTIC => d.plastic.len() + d.rod_state.iter().map(Vec::len).sum::<usize>(),
        _ => 0,
    }
}

/// How many numbers the parts `sig` make (`mj_stateSize`).
pub fn state_size(m: &Model, d: &Data, sig: u32) -> usize {
    (0..15)
        .filter(|i| sig & (1 << i) != 0)
        .map(|i| element_size(m, d, 1 << i))
        .sum()
}

/// The parts `sig` of the state, in MuJoCo's order (`mj_getState`).
pub fn get_state(m: &Model, d: &Data, sig: u32) -> Vec<f64> {
    let mut out = Vec::with_capacity(state_size(m, d, sig));
    for i in 0..15 {
        let bit = 1 << i;
        if sig & bit == 0 {
            continue;
        }
        match bit {
            state::TIME => out.push(d.time),
            state::QPOS => out.extend_from_slice(&d.qpos),
            state::QVEL => out.extend_from_slice(&d.qvel),
            state::ACT => out.extend_from_slice(&d.act),
            state::HISTORY => out.extend_from_slice(&d.history),
            state::WARMSTART => out.extend_from_slice(&d.qacc_warmstart),
            state::CTRL => out.extend_from_slice(&d.ctrl),
            state::QFRC_APPLIED => out.extend_from_slice(&d.qfrc_applied),
            state::XFRC_APPLIED => out.extend(d.xfrc_applied.iter().flatten()),
            state::EQ_ACTIVE => out.extend(d.eq_active.iter().map(|&a| a as u8 as f64)),
            state::MOCAP_POS => out.extend(d.mocap_pos.iter().flatten()),
            state::MOCAP_QUAT => out.extend(d.mocap_quat.iter().flatten()),
            state::PLASTIC => {
                out.extend_from_slice(&d.plastic);
                out.extend(d.rod_state.iter().flatten());
            }
            _ => {}
        }
    }
    out
}

/// Set the parts `sig` of the state from `src` (`mj_setState`).
pub fn set_state(m: &Model, d: &mut Data, src: &[f64], sig: u32) {
    let mut at = 0;
    let mut take = |n: usize| {
        let s = &src[at..at + n];
        at += n;
        s
    };
    for i in 0..15 {
        let bit = 1 << i;
        if sig & bit == 0 {
            continue;
        }
        let n = element_size(m, d, bit);
        let s = take(n);
        match bit {
            state::TIME => d.time = s[0],
            state::QPOS => d.qpos.copy_from_slice(s),
            state::QVEL => d.qvel.copy_from_slice(s),
            state::ACT => d.act.copy_from_slice(s),
            state::HISTORY => d.history.copy_from_slice(s),
            state::WARMSTART => d.qacc_warmstart.copy_from_slice(s),
            state::CTRL => d.ctrl.copy_from_slice(s),
            state::QFRC_APPLIED => d.qfrc_applied.copy_from_slice(s),
            state::XFRC_APPLIED => {
                for (b, x) in d.xfrc_applied.iter_mut().enumerate() {
                    x.copy_from_slice(&s[6 * b..6 * b + 6]);
                }
            }
            state::EQ_ACTIVE => {
                for (k, a) in d.eq_active.iter_mut().enumerate() {
                    *a = s[k] != 0.0;
                }
            }
            state::MOCAP_POS => {
                for (k, p) in d.mocap_pos.iter_mut().enumerate() {
                    p.copy_from_slice(&s[3 * k..3 * k + 3]);
                }
            }
            state::MOCAP_QUAT => {
                for (k, q) in d.mocap_quat.iter_mut().enumerate() {
                    q.copy_from_slice(&s[4 * k..4 * k + 4]);
                }
            }
            state::PLASTIC => {
                let (joints, mut flexes) = s.split_at(d.plastic.len());
                d.plastic.copy_from_slice(joints);
                for f in &mut d.rod_state {
                    let (own, rest) = flexes.split_at(f.len());
                    f.copy_from_slice(own);
                    flexes = rest;
                }
            }
            _ => {}
        }
    }
}

/// The parts `dst` of a state holding the parts `src` (`mj_extractState`;
/// `dst` must be among `src`).
pub fn extract_state(m: &Model, d: &Data, state_src: &[f64], src: u32, dst: u32) -> Vec<f64> {
    let mut out = Vec::new();
    let mut at = 0;
    for i in 0..15 {
        let bit = 1 << i;
        if src & bit == 0 {
            continue;
        }
        let n = element_size(m, d, bit);
        if dst & bit != 0 {
            out.extend_from_slice(&state_src[at..at + n]);
        }
        at += n;
    }
    out
}

/// Translation and rotation Jacobians of a body's frame (`mj_jacBody`).
pub fn jac_body(m: &Model, d: &Data, body: usize) -> (Vec<f64>, Vec<f64>) {
    super::smooth::jac(m, d, d.xpos[body], body)
}

/// …of its centre of mass (`mj_jacBodyCom`).
pub fn jac_body_com(m: &Model, d: &Data, body: usize) -> (Vec<f64>, Vec<f64>) {
    super::smooth::jac(m, d, d.xipos[body], body)
}

/// …of a geom's centre (`mj_jacGeom`).
pub fn jac_geom(m: &Model, d: &Data, geom: usize) -> (Vec<f64>, Vec<f64>) {
    super::smooth::jac(m, d, d.geom_xpos[geom], m.geoms[geom].body)
}

/// …of a site (`mj_jacSite`).
pub fn jac_site(m: &Model, d: &Data, site: usize) -> (Vec<f64>, Vec<f64>) {
    super::smooth::jac(m, d, d.site_xpos[site], m.sites[site].body)
}

/// The translation Jacobian of a subtree's centre of mass
/// (`mj_jacSubtreeCom`).
pub fn jac_subtree_com(m: &Model, d: &Data, body: usize) -> Vec<f64> {
    let nv = m.nv;
    let mut jacp = vec![0.0; 3 * nv];
    for b in body..m.bodies.len() {
        if b > body && m.bodies[b].parent < body {
            break;
        }
        let (jp, _) = super::smooth::jac(m, d, d.xipos[b], b);
        let mass = m.bodies[b].mass;
        for k in 0..3 * nv {
            jacp[k] += jp[k] * mass;
        }
    }
    let s = 1.0 / m.bodies[body].subtreemass;
    jacp.iter_mut().for_each(|x| *x *= s);
    jacp
}

/// A point's translation Jacobian and that of an axis carried with the
/// body (`mj_jacPointAxis`).
pub fn jac_point_axis(
    m: &Model,
    d: &Data,
    point: V3,
    axis: V3,
    body: usize,
) -> (Vec<f64>, Vec<f64>) {
    let nv = m.nv;
    let (jp, jr) = super::smooth::jac(m, d, point, body);
    let mut ja = vec![0.0; 3 * nv];
    for i in 0..nv {
        ja[i] = jr[nv + i] * axis[2] - jr[2 * nv + i] * axis[1];
        ja[nv + i] = jr[2 * nv + i] * axis[0] - jr[i] * axis[2];
        ja[2 * nv + i] = jr[i] * axis[1] - jr[nv + i] * axis[0];
    }
    (jp, ja)
}

/// The `3 × nv` matrix taking velocities to a subtree's angular momentum
/// about its centre of mass (`mj_angmomMat`).
pub fn angmom_mat(m: &Model, d: &Data, body: usize) -> Vec<f64> {
    let nv = m.nv;
    let mut mat = vec![0.0; 3 * nv];
    let com0 = d.subtree_com[body];
    for b in body..m.bodies.len() {
        if b > body && m.bodies[b].parent < body {
            break;
        }
        let (jp, jr) = jac_body_com(m, d, b);
        let x = d.ximat[b];
        let i = m.bodies[b].inertia;
        let tmp1 = [
            x[0] * i[0],
            x[1] * i[1],
            x[2] * i[2],
            x[3] * i[0],
            x[4] * i[1],
            x[5] * i[2],
            x[6] * i[0],
            x[7] * i[1],
            x[8] * i[2],
        ];
        let mut tmp2 = [0.0; 9];
        for r in 0..3 {
            for c in 0..3 {
                tmp2[3 * r + c] = tmp1[3 * r] * x[3 * c]
                    + tmp1[3 * r + 1] * x[3 * c + 1]
                    + tmp1[3 * r + 2] * x[3 * c + 2];
            }
        }
        let com = sub(d.xipos[b], com0);
        let cm = [
            0.0, -com[2], com[1], com[2], 0.0, -com[0], -com[1], com[0], 0.0,
        ];
        let mass = m.bodies[b].mass;
        for r in 0..3 {
            for k in 0..nv {
                let t1 = mj_dot(
                    &tmp2[3 * r..3 * r + 3],
                    &[jr[k], jr[nv + k], jr[2 * nv + k]],
                    3,
                );
                let t2 = mj_dot(
                    &cm[3 * r..3 * r + 3],
                    &[jp[k], jp[nv + k], jp[2 * nv + k]],
                    3,
                ) * mass;
                mat[r * nv + k] += t1 + t2;
            }
        }
    }
    mat
}

/// The mass matrix, dense (`mj_fullM`).
pub fn full_m(m: &Model, d: &Data) -> Vec<f64> {
    let _ = m;
    d.m.clone()
}

/// `M · v` (`mj_mulM`).
pub fn mul_m(m: &Model, d: &Data, v: &[f64]) -> Vec<f64> {
    super::smooth::mul_m(m, d, v)
}

/// `M⁻¹ · v` (`mj_solveM`).
pub fn solve_m(m: &Model, d: &Data, v: &[f64]) -> Vec<f64> {
    let mut x = v.to_vec();
    super::smooth::solve_m(m, d, &mut x);
    x
}

/// `√D · Lᵀ`'s transpose times `v`: `M = (√D Lᵀ)ᵀ(√D Lᵀ)`'s factor applied
/// (`mj_mulM2`).
pub fn mul_m2(m: &Model, d: &Data, v: &[f64]) -> Vec<f64> {
    let nv = m.nv;
    let mut res = vec![0.0; nv];
    for i in 0..nv {
        res[i] = v[i];
        let rows = &d.m_rows[i];
        if !rows.is_empty() {
            let vals: Vec<f64> = rows.iter().map(|&j| d.qld[i * nv + j]).collect();
            res[i] += mj_dot_sparse(&vals, v, rows);
        }
    }
    for i in 0..nv {
        res[i] *= d.qld[i * nv + i].sqrt();
    }
    res
}

/// `x` with `xᵀx = yᵀM⁻¹y`: `D^-½ L^-ᵀ y` (`mj_solveM2`).
pub fn solve_m2(m: &Model, d: &Data, y: &[f64]) -> Vec<f64> {
    let nv = m.nv;
    let mut x = y.to_vec();
    for i in (1..nv).rev() {
        if d.m_rows[i].is_empty() {
            continue;
        }
        let xi = x[i];
        if xi != 0.0 {
            for &c in &d.m_rows[i] {
                x[c] -= d.qld[i * nv + c] * xi;
            }
        }
    }
    for i in 0..nv {
        x[i] *= 1.0 / d.qld[i * nv + i].sqrt();
    }
    x
}

/// The velocity taking `qpos1` to `qpos2` in `dt` (`mj_differentiatePos`).
pub fn differentiate_pos(m: &Model, qpos1: &[f64], qpos2: &[f64], dt: f64) -> Vec<f64> {
    let mut qvel = vec![0.0; m.nv];
    for j in &m.joints {
        let (mut p, mut v) = (j.qposadr, j.dofadr);
        match j.ty {
            JointType::Free | JointType::Ball => {
                if j.ty == JointType::Free {
                    for i in 0..3 {
                        qvel[v + i] = (qpos2[p + i] - qpos1[p + i]) / dt;
                    }
                    p += 3;
                    v += 3;
                }
                let q2 = [qpos2[p], qpos2[p + 1], qpos2[p + 2], qpos2[p + 3]];
                let q1 = [qpos1[p], qpos1[p + 1], qpos1[p + 2], qpos1[p + 3]];
                let w = sub_quat(q2, q1);
                for i in 0..3 {
                    qvel[v + i] = w[i] * (1.0 / dt);
                }
            }
            JointType::Hinge | JointType::Slide => qvel[v] = (qpos2[p] - qpos1[p]) / dt,
        }
    }
    qvel
}

/// Every free and ball joint's quaternion made unit (`mj_normalizeQuat`).
pub fn normalize_quat(m: &Model, qpos: &mut [f64]) {
    for j in &m.joints {
        let p = match j.ty {
            JointType::Free => j.qposadr + 3,
            JointType::Ball => j.qposadr,
            _ => continue,
        };
        let mut q = [qpos[p], qpos[p + 1], qpos[p + 2], qpos[p + 3]];
        quat_normalize(&mut q);
        qpos[p..p + 4].copy_from_slice(&q);
    }
}

/// The bodies' total mass (`mj_getTotalmass`).
pub fn total_mass(m: &Model) -> f64 {
    m.bodies.iter().skip(1).map(|b| b.mass).sum()
}

/// Scale every body's mass and inertia to make the total `mass`
/// (`mj_setTotalmass`), then work the model's constants out again
/// (`mj_setConst`).
pub fn set_total_mass(m: &mut Model, mass: f64) {
    let scale = (mass / total_mass(m).max(MINVAL)).max(MINVAL);
    for b in m.bodies.iter_mut().skip(1) {
        b.mass *= scale;
        for k in 0..3 {
            b.inertia[k] *= scale;
        }
    }
    super::setconst::set_const(m);
}

/// `mju_isBad`.
fn bad(x: f64) -> bool {
    x.is_nan() || x > 1e10 || x < -1e10
}

/// Which state went bad, if any, before the last step was taken
/// (`mjWARN_BADQPOS`, `mjWARN_BADQVEL`, `mjWARN_BADQACC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadState {
    Qpos(usize),
    Qvel(usize),
    Qacc(usize),
}

/// `mj_checkPos`/`mj_checkVel`: a bad coordinate counts in
/// `Data::warnings`, and resets the state unless the `autoreset` flag is
/// off.
pub(crate) fn check_pos_vel(m: &Model, d: &mut Data) {
    if let Some(i) = d.qpos.iter().position(|&x| bad(x)) {
        if m.opt.autoreset {
            d.reset(m);
            d.warnings.push(BadState::Qpos(i));
            return;
        }
        d.warnings.push(BadState::Qpos(i));
    }
    if let Some(i) = d.qvel.iter().position(|&x| bad(x)) {
        if m.opt.autoreset {
            d.reset(m);
        }
        d.warnings.push(BadState::Qvel(i));
    }
}

/// `mj_checkAcc`: a bad acceleration resets the state (`autoreset`) and
/// runs the forward pass again. Whether there was one.
pub(crate) fn check_acc(m: &Model, d: &mut Data) -> bool {
    let found = d.qacc.iter().position(|&x| bad(x));
    if let Some(i) = found {
        if m.opt.autoreset {
            d.reset(m);
        }
        d.warnings.push(BadState::Qacc(i));
        if m.opt.autoreset {
            super::forward::forward(m, d);
        }
    }
    found.is_some()
}

/// Rays from `p` along each of `dirs` (`mj_multiRay`): the distance to the
/// first geom each meets, `-1` for none; geoms wholly past `cutoff` are
/// not looked at.
pub fn multi_ray(
    m: &Model,
    d: &Data,
    p: V3,
    dirs: &[V3],
    exclude_body: usize,
    cutoff: f64,
) -> Vec<f64> {
    dirs.iter()
        .map(|&v| {
            super::ray::nearest(m, d, p, v, exclude_body, cutoff).1.0
        })
        .collect()
}

/// The finite-difference transition and sensor derivatives of one step
/// (`mjd_transitionFD`): `A = ∂x'/∂x` and `B = ∂x'/∂u` over the state
/// `x = (dqpos, qvel, act)` in tangent space, and `C`, `D` for the sensors
/// after the step; centred differences when `centered`.
pub struct TransitionFd {
    pub a: Vec<f64>,
    pub b: Vec<f64>,
    pub c: Vec<f64>,
    pub d: Vec<f64>,
}

pub fn transition_fd(m: &Model, d: &Data, eps: f64, centered: bool) -> TransitionFd {
    let (nq, nv, na, nu, ns) = (m.nq, m.nv, m.na, m.nu, m.nsensordata);
    let ndx = 2 * nv + na;
    let mut restore = state::FULLPHYSICS | state::CTRL;
    if m.opt.warmstart {
        restore |= state::WARMSTART;
    }
    let full = get_state(m, d, restore);
    let ctrl = d.ctrl.clone();
    let mut w = d.clone();
    // One step from `w`, its state (`qpos, qvel, act`) and sensors, then
    // `w` restored.
    let step = |w: &mut Data| -> (Vec<f64>, Vec<f64>) {
        w.step(m);
        let mut x = w.qpos.clone();
        x.extend_from_slice(&w.qvel);
        x.extend_from_slice(&w.act);
        let s = w.sensordata.clone();
        set_state(m, w, &full, restore);
        (x, s)
    };
    let (next, sensor) = step(&mut w);
    // `ds = (s2 - s1) / h` over the state, positions in tangent space
    // (`stateDiff`, `diff`).
    let diff = |x1: &[f64], x2: &[f64], h: f64| -> Vec<f64> {
        let inv_h = 1.0 / h;
        x1.iter().zip(x2).map(|(a, b)| inv_h * (b - a)).collect()
    };
    let state_diff = |s1: &[f64], s2: &[f64], h: f64| -> Vec<f64> {
        if nq == nv {
            return diff(&s1[..nq + nv + na], &s2[..nq + nv + na], h);
        }
        let mut ds = differentiate_pos(m, &s1[..nq], &s2[..nq], h);
        ds.extend(diff(&s1[nq..nq + nv + na], &s2[nq..nq + nv + na], h));
        ds
    };
    // Each column of the transposed matrices, as MuJoCo fills them.
    let mut at = vec![0.0; ndx * ndx];
    let mut bt = vec![0.0; nu * ndx];
    let mut ct = vec![0.0; ndx * ns];
    let mut dt = vec![0.0; nu * ns];

    // Controls, nudged only within their range.
    for i in 0..nu {
        let range = m.actuators.iter().find_map(|a| {
            (i >= a.ctrladr && i < a.ctrladr + a.ctrlnum).then(|| a.ctrlranges[i - a.ctrladr])
        });
        let range = range.flatten();
        let in_range = |x1: f64, x2: f64| match range {
            None => true,
            Some([lo, hi]) => x1 >= lo && x1 <= hi && x2 >= lo && x2 <= hi,
        };
        let fwd = in_range(ctrl[i], ctrl[i] + eps);
        let plus = fwd.then(|| {
            w.ctrl[i] += eps;
            step(&mut w)
        });
        let back = (centered || !fwd) && in_range(ctrl[i] - eps, ctrl[i]);
        let minus = back.then(|| {
            w.ctrl[i] -= eps;
            step(&mut w)
        });
        let (dx, dsn) = match (&plus, &minus) {
            (Some(p), None) => (state_diff(&next, &p.0, eps), diff(&sensor, &p.1, eps)),
            (None, Some(mi)) => (state_diff(&mi.0, &next, eps), diff(&mi.1, &sensor, eps)),
            (Some(p), Some(mi)) => (
                state_diff(&mi.0, &p.0, 2.0 * eps),
                diff(&mi.1, &p.1, 2.0 * eps),
            ),
            (None, None) => (vec![0.0; ndx], vec![0.0; ns]),
        };
        bt[i * ndx..(i + 1) * ndx].copy_from_slice(&dx);
        dt[i * ns..(i + 1) * ns].copy_from_slice(&dsn);
    }
    // Activations, velocities, then positions (nudged on the manifold).
    let mut nudge = |col: usize, perturb: &dyn Fn(&mut Data, f64), w: &mut Data| {
        perturb(w, eps);
        let p = step(w);
        let (dx, dsn) = if centered {
            perturb(w, -eps);
            let mi = step(w);
            (
                state_diff(&mi.0, &p.0, 2.0 * eps),
                diff(&mi.1, &p.1, 2.0 * eps),
            )
        } else {
            (state_diff(&next, &p.0, eps), diff(&sensor, &p.1, eps))
        };
        at[col * ndx..(col + 1) * ndx].copy_from_slice(&dx);
        ct[col * ns..(col + 1) * ns].copy_from_slice(&dsn);
    };
    for i in 0..na {
        nudge(2 * nv + i, &|w, e| w.act[i] += e, &mut w);
    }
    for i in 0..nv {
        nudge(nv + i, &|w, e| w.qvel[i] += e, &mut w);
    }
    for i in 0..nv {
        nudge(
            i,
            &|w, e| {
                let mut dpos = vec![0.0; nv];
                dpos[i] = 1.0;
                super::integrate_pos(m, &mut w.qpos, &dpos, e);
            },
            &mut w,
        );
    }
    let transpose = |t: &[f64], rows: usize, cols: usize| -> Vec<f64> {
        let mut out = vec![0.0; rows * cols];
        for r in 0..rows {
            for c in 0..cols {
                out[c * rows + r] = t[r * cols + c];
            }
        }
        out
    };
    TransitionFd {
        a: transpose(&at, ndx, ndx),
        b: transpose(&bt, nu, ndx),
        c: transpose(&ct, ndx, ns),
        d: transpose(&dt, nu, ns),
    }
}

/// Finite-difference derivatives of inverse dynamics (`mjd_inverseFD`):
/// `∂qfrc_inverse/∂qpos`, `∂/∂qvel`, `∂/∂qacc`, each `nv × nv` in MuJoCo's
/// transposed layout (row `i` for coordinate `i`), and the sensors' the
/// same way; with `actuation`, the actuators' force taken off first.
pub struct InverseFd {
    pub dfdq: Vec<f64>,
    pub dfdv: Vec<f64>,
    pub dfda: Vec<f64>,
    pub dsdq: Vec<f64>,
    pub dsdv: Vec<f64>,
    pub dsda: Vec<f64>,
}

pub fn inverse_fd(m: &Model, d: &Data, eps: f64, actuation: bool) -> InverseFd {
    let (nv, ns) = (m.nv, m.nsensordata);
    let mut w = d.clone();
    let inverse = |w: &mut Data| -> (Vec<f64>, Vec<f64>) {
        w.inverse(m);
        let mut f = w.qfrc_inverse.clone();
        if actuation {
            super::forward::fwd_actuation(m, w);
            for k in 0..nv {
                f[k] -= w.qfrc_actuator[k];
            }
        }
        (f, w.sensordata.clone())
    };
    let (f0, s0) = inverse(&mut w);
    let diff = |x1: &[f64], x2: &[f64]| -> Vec<f64> {
        let inv_h = 1.0 / eps;
        x1.iter().zip(x2).map(|(a, b)| inv_h * (b - a)).collect()
    };
    let mut out = InverseFd {
        dfdq: vec![0.0; nv * nv],
        dfdv: vec![0.0; nv * nv],
        dfda: vec![0.0; nv * nv],
        dsdq: vec![0.0; nv * ns],
        dsdv: vec![0.0; nv * ns],
        dsda: vec![0.0; nv * ns],
    };
    for i in 0..nv {
        let keep = w.qacc[i];
        w.qacc[i] += eps;
        let (f, s) = inverse(&mut w);
        w.qacc[i] = keep;
        out.dfda[i * nv..(i + 1) * nv].copy_from_slice(&diff(&f0, &f));
        out.dsda[i * ns..(i + 1) * ns].copy_from_slice(&diff(&s0, &s));
    }
    for i in 0..nv {
        let keep = w.qvel[i];
        w.qvel[i] += eps;
        let (f, s) = inverse(&mut w);
        w.qvel[i] = keep;
        out.dfdv[i * nv..(i + 1) * nv].copy_from_slice(&diff(&f0, &f));
        out.dsdv[i * ns..(i + 1) * ns].copy_from_slice(&diff(&s0, &s));
    }
    let pos = w.qpos.clone();
    for i in 0..nv {
        let mut dpos = vec![0.0; nv];
        dpos[i] = 1.0;
        super::integrate_pos(m, &mut w.qpos, &dpos, eps);
        let (f, s) = inverse(&mut w);
        w.qpos.copy_from_slice(&pos);
        out.dfdq[i * nv..(i + 1) * nv].copy_from_slice(&diff(&f0, &f));
        out.dsdq[i * ns..(i + 1) * ns].copy_from_slice(&diff(&s0, &s));
    }
    out
}

#[cfg(test)]
mod tests {
    /// Writes a scene's finite-difference transition matrices for comparing
    /// with MuJoCo's (`FD_SCENE`, centred).
    #[test]
    #[ignore]
    fn dump_transition_fd() {
        let path = std::env::var("FD_SCENE").unwrap();
        let xml = std::fs::read_to_string(&path).unwrap();
        let robot =
            threers::loaders::robot::parse_mjcf(&xml, &threers::loaders::robot::NoAssets).unwrap();
        let m = super::super::model::Model::compile(&robot).unwrap();
        let mut d = super::super::Data::new(&m);
        for _ in 0..50 {
            d.ctrl.iter_mut().for_each(|c| *c = 0.3);
            d.step(&m);
        }
        let fd = super::transition_fd(&m, &d, 1e-6, true);
        let f = |v: &[f64]| v.iter().map(|x| format!(" {x:?}")).collect::<String>();
        std::fs::write("/tmp/rs_fd.txt", format!("A{}\nB{}\n", f(&fd.a), f(&fd.b))).unwrap();
        super::super::forward::forward(&m, &mut d);
        let i = super::inverse_fd(&m, &d, 1e-6, true);
        std::fs::write(
            "/tmp/rs_ifd.txt",
            format!("Q{}\nV{}\nA{}\n", f(&i.dfdq), f(&i.dfdv), f(&i.dfda)),
        )
        .unwrap();
    }
}

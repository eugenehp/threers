//! MuJoCo's forward pipeline and integrators (`engine_forward.c`,
//! `engine_passive.c`): passive forces, actuation, the smooth
//! acceleration, the constraint solve, and Euler, implicit and RK4 steps.

use super::math::*;
use super::model::*;
use super::{collision, constraint, derivative, sensor, sleep, smooth, solver, Data};
use threers::loaders::robot::Integrator;

/// Position-dependent stages (`mj_fwdPosition`).
pub fn fwd_position(m: &Model, d: &mut Data) {
    d.flg_energypos = false;
    // The kinetic energy depends on M, and its sensor is read at the
    // position stage.
    d.flg_energyvel = false;
    smooth::kinematics(m, d);
    smooth::com_pos(m, d);
    smooth::camlight(m, d, false);
    super::flex::kinematics(m, d);
    smooth::tendon(m, d);
    if sleep::wake_tendon(m, d) {
        sleep::update(m, d, false);
    }
    smooth::make_m(m, d);
    collision::collide(m, d);
    if sleep::wake_collision(m, d) {
        sleep::update(m, d, false);
        collision::collide(m, d);
    }
    if sleep::wake_equality(m, d) {
        sleep::update(m, d, false);
    }
    constraint::make_constraint(m, d);
    smooth::transmission(m, d);
    // The discrete integrator's metric for this step (`mj_effBuild`).
    super::efm::build(m, d);
}

/// A dense row times a vector over the row's columns (`mju_dotSparse`).
fn dot_cols(row: &[f64], v: &[f64], cols: &[usize]) -> f64 {
    let packed: Vec<f64> = cols.iter().map(|&k| row[k]).collect();
    mj_dot_sparse(&packed, v, cols)
}

/// Velocity-dependent stages (`mj_fwdVelocity`).
pub fn fwd_velocity(m: &Model, d: &mut Data) {
    d.flg_energyvel = false;
    let nv = m.nv;
    super::flex::velocity(m, d);
    for t in 0..m.tendons.len() {
        d.ten_velocity[t] = dot_cols(&d.ten_j[t * nv..(t + 1) * nv], &d.qvel, &m.ten_cols[t]);
    }
    for o in 0..m.nout {
        d.actuator_velocity[o] = if m.opt.actuation {
            let cols = smooth::moment_cols(m, d, o);
            dot_cols(&d.actuator_moment[o * nv..(o + 1) * nv], &d.qvel, &cols)
        } else {
            0.0
        };
    }
    smooth::com_vel(m, d);
    passive(m, d);
    // (Under the discrete integrator the reference waits for the metric.)
    if super::efm::is_metric(m) {
        constraint::velocity(m, d);
    } else {
        constraint::reference(m, d);
    }
    d.qfrc_bias = smooth::rne(m, d, false);
    tendon_bias(m, d);
    super::efm::shift(m, d);
}

/// The bias force of tendon armature (`mj_tendonBias`; the actuators'
/// armature is already in the tendon's). Sleeping tendons and dofs are
/// left alone.
fn tendon_bias(m: &Model, d: &mut Data) {
    let nv = m.nv;
    let filter = sleep::filtering(m, d);
    for (t, ten) in m.tendons.iter().enumerate() {
        if ten.armature == 0.0 || (filter && sleep::tendon(m, d, t) == sleep::State::Asleep) {
            continue;
        }
        let coef = ten.armature * tendon_dot(m, d, t);
        if coef == 0.0 {
            continue;
        }
        for k in derivative::tendon_j_colind(m, t) {
            if filter && !d.tree_awake[m.dof_treeid[k]] {
                continue;
            }
            d.qfrc_bias[k] += coef * d.ten_j[t * nv + k];
        }
    }
}

/// A tendon's Jacobian's time derivative times the velocity
/// (`mj_tendonDot`): zero for a fixed tendon; for a spatial one, the
/// product rule over each pair of sites on different bodies. (A tendon
/// with armature does not wrap: the compiler refuses it.)
pub(super) fn tendon_dot(m: &Model, d: &Data, t: usize) -> f64 {
    let nv = m.nv;
    let ten = &m.tendons[t];
    if !ten.spatial {
        return 0.0;
    }
    // `tmp = difᵀ·v3` on a chain's columns (`mju_mulMatTVec`: rows whose
    // factor is zero are passed over).
    let mul_t = |a: &[f64], b: &[f64], v: V3, chain: &[usize]| -> Vec<f64> {
        let mut out = vec![0.0; chain.len()];
        for r in 0..3 {
            if v[r] != 0.0 {
                for (o, &k) in out.iter_mut().zip(chain) {
                    *o += (b[r * nv + k] - a[r * nv + k]) * v[r];
                }
            }
        }
        out
    };
    // A site's velocity (`mj_objectVelocity`, linear part).
    let site_vel = |s: usize| -> V3 {
        let b = m.sites[s].body;
        if m.bodies[m.bodies[b].weldid].dofnum == 0 {
            return [0.0; 3];
        }
        let com = d.subtree_com[m.bodies[b].rootid];
        let v = smooth::transform_motion(&d.cvel[b], d.site_xpos[s], com, None);
        [v[3], v[4], v[5]]
    };
    let sparse = constraint::is_sparse(m);
    let mut res = 0.0;
    let mut divisor = 1.0;
    for w in ten.wraps.windows(2) {
        let (s0, s1) = match (&w[0], &w[1]) {
            (Wrap::Pulley(x), _) => {
                divisor = *x;
                continue;
            }
            (Wrap::Site(a), Wrap::Site(b)) => (*a, *b),
            _ => continue,
        };
        let (b0, b1) = (m.sites[s0].body, m.sites[s1].body);
        if b0 == b1 {
            continue;
        }
        let (p0, p1) = (d.site_xpos[s0], d.site_xpos[s1]);
        let mut dpnt = sub(p1, p0);
        let len = normalize(&mut dpnt);
        let mut dvel = sub(site_vel(s1), site_vel(s0));
        let along = dot(dpnt, dvel);
        dvel = add_scl(dvel, dpnt, -along);
        dvel = scl(dvel, if len > MINVAL { 1.0 / len } else { 0.0 });
        let (jd0, _) = smooth::jac_dot(m, d, p0, b0);
        let (jd1, _) = smooth::jac_dot(m, d, p1, b1);
        let (j0, _) = smooth::jac(m, d, p0, b0);
        let (j1, _) = smooth::jac(m, d, p1, b1);
        if sparse {
            // The dofs the two bodies share cancel: left out of the chain.
            let chain = constraint::merge_chain(m, b0, b1, true);
            for tmp in [
                mul_t(&jd0, &jd1, dpnt, &chain),
                mul_t(&j0, &j1, dvel, &chain),
            ] {
                for (x, &k) in tmp.iter().zip(&chain) {
                    res += (x / divisor) * d.qvel[k];
                }
            }
        } else {
            let all: Vec<usize> = (0..nv).collect();
            let mut tmp = mul_t(&jd0, &jd1, dpnt, &all);
            // With no second term to cancel them, shared dofs are cleared.
            if len <= MINVAL {
                for (k, shared) in constraint::shared_dofs(m, b0, b1).into_iter().enumerate() {
                    if shared {
                        tmp[k] = 0.0;
                    }
                }
            }
            res += mj_dot(&tmp, &d.qvel, nv) / divisor;
            let tmp = mul_t(&j0, &j1, dvel, &all);
            res += mj_dot(&tmp, &d.qvel, nv) / divisor;
        }
    }
    res
}

/// Springs, dampers, gravity compensation and the fluid (`mj_passive`).
pub fn passive(m: &Model, d: &mut Data) {
    let nv = m.nv;
    d.qfrc_spring.iter_mut().for_each(|x| *x = 0.0);
    d.qfrc_damper.iter_mut().for_each(|x| *x = 0.0);
    d.qfrc_gravcomp.iter_mut().for_each(|x| *x = 0.0);
    d.qfrc_fluid.iter_mut().for_each(|x| *x = 0.0);
    d.qfrc_passive.iter_mut().for_each(|x| *x = 0.0);
    if !m.opt.spring && !m.opt.damper {
        return;
    }
    if m.opt.spring {
        for (jid, j) in m.joints.iter().enumerate() {
            let sp = j.stiffness_poly;
            if j.stiffness == 0.0 && sp == [0.0; 2] {
                continue;
            }
            let (p, v) = (j.qposadr, j.dofadr);
            // The spring's rest, where it has yielded to if it yields.
            let rest = super::tendon::joint_spring(m, d, jid).to_vec();
            match j.ty {
                JointType::Free | JointType::Ball => {
                    let (mut p, mut v, mut r) = (p, v, 0);
                    if j.ty == JointType::Free {
                        let dif = [
                            d.qpos[p] - rest[0],
                            d.qpos[p + 1] - rest[1],
                            d.qpos[p + 2] - rest[2],
                        ];
                        let k = poly_force(j.stiffness, sp, norm(dif), false);
                        for c in 0..3 {
                            d.qfrc_spring[v + c] += dif[c] * -k;
                        }
                        p += 3;
                        v += 3;
                        r += 3;
                    }
                    let mut q = [d.qpos[p], d.qpos[p + 1], d.qpos[p + 2], d.qpos[p + 3]];
                    quat_normalize(&mut q);
                    let s = [rest[r], rest[r + 1], rest[r + 2], rest[r + 3]];
                    let dif = sub_quat(q, s);
                    let k = poly_force(j.stiffness, sp, norm(dif), false);
                    for c in 0..3 {
                        d.qfrc_spring[v + c] += dif[c] * -k;
                    }
                }
                JointType::Slide | JointType::Hinge => {
                    let x = d.qpos[p] - rest[0];
                    d.qfrc_spring[v] = -x * poly_force(j.stiffness, sp, x, false);
                }
            }
        }
    }
    if m.opt.damper {
        for i in 0..nv {
            let (b, poly) = (m.dofs[i].damping, m.dofs[i].damping_poly);
            if b != 0.0 || poly != [0.0; 2] {
                let v = d.qvel[i];
                d.qfrc_damper[i] = -v * poly_force(b, poly, v, true);
            }
        }
    }
    super::flex::passive(m, d, m.opt.spring, m.opt.damper);
    let filter = sleep::filtering(m, d);
    for t in 0..m.tendons.len() {
        if filter && sleep::tendon(m, d, t) != sleep::State::Awake {
            continue;
        }
        let (fs, fd) = super::tendon::spring_damper(m, d, t);
        if fs == 0.0 && fd == 0.0 {
            continue;
        }
        for c in 0..nv {
            let jv = d.ten_j[t * nv + c];
            d.qfrc_spring[c] += jv * fs;
            d.qfrc_damper[c] += jv * fd;
        }
    }
    // Gravity compensation: a force against each body's weight share
    // (`mj_gravcomp`), when some body compensates (`flg_gravcomp`).
    let mut gravcomp = false;
    if flg_gravcomp(m) && m.opt.gravity_on && norm(m.opt.gravity) != 0.0 {
        for (i, b) in m.bodies.iter().enumerate().skip(1) {
            if b.gravcomp != 0.0 {
                gravcomp = true;
                let f = scl(m.opt.gravity, -b.mass * b.gravcomp);
                let mut q = std::mem::take(&mut d.qfrc_gravcomp);
                smooth::apply_ft(m, d, f, [0.0; 3], d.xipos[i], i, &mut q);
                d.qfrc_gravcomp = q;
            }
        }
    }
    let fluid = fluid(m, d);
    let adhesion = constraint::adhesion_force(m, d);
    for i in 0..nv {
        d.qfrc_passive[i] = d.qfrc_spring[i] + d.qfrc_damper[i];
        if fluid {
            d.qfrc_passive[i] += d.qfrc_fluid[i];
        }
        if let Some(a) = &adhesion {
            d.qfrc_passive[i] += a[i];
        }
        // Unless the joint takes it through the actuators.
        if gravcomp && !m.joints[m.dofs[i].jnt].actgravcomp {
            d.qfrc_passive[i] += d.qfrc_gravcomp[i];
        }
    }
}

/// Whether any body has gravity compensation (`mjModel.flg_gravcomp`).
fn flg_gravcomp(m: &Model) -> bool {
    m.bodies.iter().any(|b| b.gravcomp > 0.0)
}

/// Actuator-level gravity compensation added to `qfrc_actuator`, which is
/// then clamped to the joints' actuator force ranges (`actGravcomp`).
fn act_gravcomp(m: &Model, d: &mut Data) {
    if flg_gravcomp(m) && m.opt.gravity_on && norm(m.opt.gravity) != 0.0 {
        for j in &m.joints {
            // Else it went in as a passive force.
            if !j.actgravcomp {
                continue;
            }
            for k in j.dofadr..j.dofadr + j.ty.nv() {
                d.qfrc_actuator[k] += d.qfrc_gravcomp[k];
            }
        }
    }
    for j in &m.joints {
        if j.actfrclimited {
            let x = d.qfrc_actuator[j.dofadr];
            d.qfrc_actuator[j.dofadr] = if x < j.actfrcrange[0] {
                j.actfrcrange[0]
            } else if x > j.actfrcrange[1] {
                j.actfrcrange[1]
            } else {
                x
            };
        }
    }
}

fn fluid(m: &Model, d: &mut Data) -> bool {
    let o = &m.opt;
    if o.viscosity == 0.0 && o.density == 0.0 {
        return false;
    }
    let mut q = std::mem::take(&mut d.qfrc_fluid);
    for (i, b) in m.bodies.iter().enumerate() {
        if b.mass < MINVAL {
            continue;
        }
        let ellipsoid: Vec<usize> = (0..m.geoms.len())
            .filter(|&g| m.geoms[g].body == i && m.geoms[g].fluid.is_some_and(|c| c[0] > 0.0))
            .collect();
        if ellipsoid.is_empty() {
            // The inertia-box model.
            let inr = b.inertia;
            let side = |a: f64, b2: f64, c: f64| ((b2 + c - a).max(MINVAL) / b.mass * 6.0).sqrt();
            let bx = [
                side(inr[0], inr[1], inr[2]),
                side(inr[1], inr[0], inr[2]),
                side(inr[2], inr[0], inr[1]),
            ];
            let com = d.subtree_com[b.rootid];
            let mut lvel = if m.bodies[b.weldid].dofnum == 0 {
                [0.0; 6]
            } else {
                smooth::transform_motion(&d.cvel[i], d.xipos[i], com, Some(&d.ximat[i]))
            };
            let lwind = smooth::transform_motion(
                &[0.0, 0.0, 0.0, o.wind[0], o.wind[1], o.wind[2]],
                d.xipos[i],
                com,
                Some(&d.ximat[i]),
            );
            for k in 3..6 {
                lvel[k] -= lwind[k];
            }
            let mut lf = [0.0; 6];
            if o.viscosity > 0.0 {
                let diam = (bx[0] + bx[1] + bx[2]) / 3.0;
                for k in 0..3 {
                    lf[k] = -std::f64::consts::PI * diam * diam * diam * o.viscosity * lvel[k];
                    lf[3 + k] = -3.0 * std::f64::consts::PI * diam * o.viscosity * lvel[3 + k];
                }
            }
            if o.density > 0.0 {
                lf[3] -= 0.5 * o.density * bx[1] * bx[2] * lvel[3].abs() * lvel[3];
                lf[4] -= 0.5 * o.density * bx[0] * bx[2] * lvel[4].abs() * lvel[4];
                lf[5] -= 0.5 * o.density * bx[0] * bx[1] * lvel[5].abs() * lvel[5];
                let p4 = |x: f64| x * x * x * x;
                lf[0] -=
                    o.density * bx[0] * (p4(bx[1]) + p4(bx[2])) * lvel[0].abs() * lvel[0] / 64.0;
                lf[1] -=
                    o.density * bx[1] * (p4(bx[0]) + p4(bx[2])) * lvel[1].abs() * lvel[1] / 64.0;
                lf[2] -=
                    o.density * bx[2] * (p4(bx[0]) + p4(bx[1])) * lvel[2].abs() * lvel[2] / 64.0;
            }
            let t = mat_vec(&d.ximat[i], [lf[0], lf[1], lf[2]]);
            let f = mat_vec(&d.ximat[i], [lf[3], lf[4], lf[5]]);
            smooth::apply_ft(m, d, f, t, d.xipos[i], i, &mut q);
        } else {
            for g in ellipsoid {
                let geom = &m.geoms[g];
                let c = geom.fluid.unwrap();
                let semi = geom.semi_axes();
                let (vmass, vinertia) = crate::robot::passive::virtual_mass_and_inertia_f64(semi);
                let com = d.subtree_com[b.rootid];
                let mut lvel = if m.bodies[b.weldid].dofnum == 0 {
                    [0.0; 6]
                } else {
                    smooth::transform_motion(&d.cvel[i], d.geom_xpos[g], com, Some(&d.geom_xmat[g]))
                };
                let lwind = smooth::transform_motion(
                    &[0.0, 0.0, 0.0, o.wind[0], o.wind[1], o.wind[2]],
                    d.geom_xpos[g],
                    com,
                    Some(&d.geom_xmat[g]),
                );
                for k in 3..6 {
                    lvel[k] -= lwind[k];
                }
                let mut lf = [0.0; 6];
                // Added mass.
                let lin = [lvel[3], lvel[4], lvel[5]];
                let ang = [lvel[0], lvel[1], lvel[2]];
                let vlm = [
                    o.density * vmass[0] * lin[0],
                    o.density * vmass[1] * lin[1],
                    o.density * vmass[2] * lin[2],
                ];
                let vam = [
                    o.density * vinertia[0] * ang[0],
                    o.density * vinertia[1] * ang[1],
                    o.density * vinertia[2] * ang[2],
                ];
                let fa = cross(vlm, ang);
                let t1 = cross(vlm, lin);
                let t2 = cross(vam, ang);
                for k in 0..3 {
                    lf[k] += t1[k] + t2[k];
                    lf[3 + k] += fa[k];
                }
                viscous(
                    &lvel,
                    o.density,
                    o.viscosity,
                    semi,
                    c[4],
                    c[3],
                    c[0],
                    c[1],
                    c[2],
                    &mut lf,
                );
                let t = mat_vec(&d.geom_xmat[g], [lf[0], lf[1], lf[2]]);
                let f = mat_vec(&d.geom_xmat[g], [lf[3], lf[4], lf[5]]);
                smooth::apply_ft(m, d, f, t, d.geom_xpos[g], i, &mut q);
            }
        }
    }
    d.qfrc_fluid = q;
    true
}

/// MuJoCo's `mj_viscousForces`. The loader's coefficients are
/// `[blunt, slender, angular, kutta, magnus]`.
#[allow(clippy::too_many_arguments)]
fn viscous(
    v: &S6,
    rho: f64,
    beta: f64,
    size: V3,
    magnus: f64,
    kutta: f64,
    blunt: f64,
    slender: f64,
    angular: f64,
    lf: &mut S6,
) {
    use std::f64::consts::PI;
    let lin = [v[3], v[4], v[5]];
    let ang = [v[0], v[1], v[2]];
    let volume = 4.0 / 3.0 * PI * size[0] * size[1] * size[2];
    let dmax = size[0].max(size[1]).max(size[2]);
    let dmin = size[0].min(size[1]).min(size[2]);
    let dmid = size[0] + size[1] + size[2] - dmax - dmin;
    let amax = PI * dmax * dmid;
    let mf = scl(cross(ang, lin), magnus * rho * volume);
    let p2 = |x: f64| x * x;
    let p4 = |x: f64| (x * x) * (x * x);
    // Unit velocity and semi-axes normalized by the largest.
    let speed = norm(lin);
    let inv_speed = if speed > MINVAL { 1.0 / speed } else { 0.0 };
    let u = [lin[0] * inv_speed, lin[1] * inv_speed, lin[2] * inv_speed];
    let inv_dmax = if dmax > MINVAL { 1.0 / dmax } else { 0.0 };
    let s = [size[0] * inv_dmax, size[1] * inv_dmax, size[2] * inv_dmax];
    // The dot product between the velocity and the normal to the
    // cross-section of the projection along it is
    // `proj_num / sqrt(proj_denom)`.
    let a_raw = p2(s[1] * s[2]);
    let b_raw = p2(s[2] * s[0]);
    let c_raw = p2(s[0] * s[1]);
    let proj_num = a_raw * u[0] * u[0] + b_raw * u[1] * u[1] + c_raw * u[2] * u[2];
    let inv_proj_num = if proj_num > MINVAL {
        1.0 / proj_num
    } else {
        0.0
    };
    let a = a_raw * inv_proj_num;
    let b = b_raw * inv_proj_num;
    let c = c_raw * inv_proj_num;
    let proj_denom = a * a * u[0] * u[0] + b * b * u[1] * u[1] + c * c * u[2] * u[2];
    // The surface projected along the velocity.
    let aproj = PI * dmax * dmax * (proj_num * proj_denom).sqrt();
    // The (not unit) normal to that projected area.
    let nrm = [a * u[0], b * u[1], c * u[2]];
    // The cosine between the velocity and the surface normal, over
    // `proj_denom` for the normalization `nrm` skipped.
    let cos_alpha = if proj_denom > MINVAL {
        1.0 / proj_denom
    } else {
        0.0
    };
    let circ = scl(cross(nrm, lin), kutta * rho * cos_alpha * aproj);
    let kf = cross(circ, lin);
    let eq_d = 2.0 / 3.0 * (size[0] + size[1] + size[2]);
    let lin_visc_force = 3.0 * PI * eq_d;
    let lin_visc_torque = PI * eq_d * eq_d * eq_d;
    let imax = 8.0 / 15.0 * PI * dmid * p4(dmax);
    let mom = |dir: usize| {
        let (d0, d1, d2) = (size[dir], size[(dir + 1) % 3], size[(dir + 2) % 3]);
        8.0 / 15.0 * PI * d0 * p4(d1.max(d2))
    };
    let ii = [mom(0), mom(1), mom(2)];
    let mv = [
        ang[0] * (angular * ii[0] + slender * (imax - ii[0])),
        ang[1] * (angular * ii[1] + slender * (imax - ii[1])),
        ang[2] * (angular * ii[2] + slender * (imax - ii[2])),
    ];
    let drag_lin = beta * lin_visc_force + rho * speed * (aproj * blunt + slender * (amax - aproj));
    let drag_ang = beta * lin_visc_torque + rho * norm(mv);
    for k in 0..3 {
        lf[k] -= drag_ang * ang[k];
        lf[3 + k] += mf[k] + kf[k] - drag_lin * lin[k];
    }
}

/// MuJoCo's muscle force-length curve.
fn muscle_gain_length(l: f64, lmin: f64, lmax: f64) -> f64 {
    if !(lmin..=lmax).contains(&l) {
        return 0.0;
    }
    let a = 0.5 * (lmin + 1.0);
    let b = 0.5 * (1.0 + lmax);
    if l <= a {
        let x = (l - lmin) / (a - lmin).max(MINVAL);
        0.5 * x * x
    } else if l <= 1.0 {
        let x = (1.0 - l) / (1.0 - a).max(MINVAL);
        1.0 - 0.5 * x * x
    } else if l <= b {
        let x = (l - 1.0) / (b - 1.0).max(MINVAL);
        1.0 - 0.5 * x * x
    } else {
        let x = (lmax - l) / (lmax - b).max(MINVAL);
        0.5 * x * x
    }
}

fn muscle_gain(len: f64, vel: f64, lr: [f64; 2], acc0: f64, p: &[f64; 9]) -> f64 {
    let force = if p[2] < 0.0 {
        p[3] / acc0.max(MINVAL)
    } else {
        p[2]
    };
    let l0 = (lr[1] - lr[0]) / (p[1] - p[0]).max(MINVAL);
    let l = p[0] + (len - lr[0]) / l0.max(MINVAL);
    let v = vel / (l0 * p[6]).max(MINVAL);
    let fl = muscle_gain_length(l, p[4], p[5]);
    let y = p[8] - 1.0;
    let fv = if v <= -1.0 {
        0.0
    } else if v <= 0.0 {
        (v + 1.0) * (v + 1.0)
    } else if v <= y {
        p[8] - (y - v) * (y - v) / y.max(MINVAL)
    } else {
        p[8]
    };
    -force * fl * fv
}

/// `muscle_gain`'s derivative by velocity (`mjd_muscleGain_vel`).
fn muscle_gain_vel(len: f64, vel: f64, lr: [f64; 2], acc0: f64, p: &[f64; 9]) -> f64 {
    let force = if p[2] < 0.0 {
        p[3] / acc0.max(MINVAL)
    } else {
        p[2]
    };
    let l0 = (lr[1] - lr[0]) / (p[1] - p[0]).max(MINVAL);
    let l = p[0] + (len - lr[0]) / l0.max(MINVAL);
    let v = vel / (l0 * p[6]).max(MINVAL);
    let fl = muscle_gain_length(l, p[4], p[5]);
    let y = p[8] - 1.0;
    let dfv = if v <= -1.0 {
        0.0
    } else if v <= 0.0 {
        2.0 * v + 2.0
    } else if v <= y {
        (-2.0 * v + 2.0 * y) / y.max(MINVAL)
    } else {
        0.0
    };
    -force * fl * dfv / (l0 * p[6]).max(MINVAL)
}

fn muscle_bias(len: f64, lr: [f64; 2], acc0: f64, p: &[f64; 9]) -> f64 {
    let force = if p[2] < 0.0 {
        p[3] / acc0.max(MINVAL)
    } else {
        p[2]
    };
    let l0 = (lr[1] - lr[0]) / (p[1] - p[0]).max(MINVAL);
    let l = p[0] + (len - lr[0]) / l0.max(MINVAL);
    let b = 0.5 * (1.0 + p[5]);
    if l <= 1.0 {
        0.0
    } else if l <= b {
        let x = (l - 1.0) / (b - 1.0).max(MINVAL);
        -force * p[7] * 0.5 * x * x
    } else {
        let x = (l - b) / (b - 1.0).max(MINVAL);
        -force * p[7] * (0.5 + x)
    }
}

/// `muscle_gain`'s derivative by length (`mjd_muscleGain_len`).
fn muscle_gain_len(len: f64, vel: f64, lr: [f64; 2], acc0: f64, p: &[f64; 9]) -> f64 {
    let force = if p[2] < 0.0 {
        p[3] / acc0.max(MINVAL)
    } else {
        p[2]
    };
    let l0 = (lr[1] - lr[0]) / (p[1] - p[0]).max(MINVAL);
    let l = p[0] + (len - lr[0]) / l0.max(MINVAL);
    let v = vel / (l0 * p[6]).max(MINVAL);
    // `mjd_muscleGainLength`
    let (lmin, lmax) = (p[4], p[5]);
    let (a, b) = ((lmin + 1.0) / 2.0, (1.0 + lmax) / 2.0);
    let slope = |x: f64, w: f64| x / w.max(MINVAL) / w.max(MINVAL);
    let dfl = if !(lmin..=lmax).contains(&l) {
        0.0
    } else if l <= a {
        slope(l - lmin, a - lmin)
    } else if l <= 1.0 {
        slope(1.0 - l, 1.0 - a)
    } else if l <= b {
        -slope(l - 1.0, b - 1.0)
    } else {
        -slope(lmax - l, lmax - b)
    };
    let y = p[8] - 1.0;
    let fv = if v <= -1.0 {
        0.0
    } else if v <= 0.0 {
        (v + 1.0) * (v + 1.0)
    } else if v <= y {
        p[8] - (y - v) * (y - v) / y.max(MINVAL)
    } else {
        p[8]
    };
    -force * dfl * fv / l0.max(MINVAL)
}

/// `muscle_bias`'s derivative by length (`mjd_muscleBias_len`).
fn muscle_bias_len(len: f64, lr: [f64; 2], acc0: f64, p: &[f64; 9]) -> f64 {
    let force = if p[2] < 0.0 {
        p[3] / acc0.max(MINVAL)
    } else {
        p[2]
    };
    let l0 = (lr[1] - lr[0]) / (p[1] - p[0]).max(MINVAL);
    let l = p[0] + (len - lr[0]) / l0.max(MINVAL);
    let b = (1.0 + p[5]) / 2.0;
    let w = (b - 1.0).max(MINVAL);
    let dfp = if l <= 1.0 {
        0.0
    } else if l <= b {
        (l - 1.0) / w / w
    } else {
        1.0 / w
    };
    -force * p[7] * dfp / l0.max(MINVAL)
}

fn muscle_dynamics(ctrl: f64, act: f64, p: [f64; 3]) -> f64 {
    let c = ctrl.clamp(0.0, 1.0);
    let a = act.clamp(0.0, 1.0);
    let tau_act = p[0] * (0.5 + 1.5 * a);
    let tau_deact = p[1] / (0.5 + 1.5 * a);
    let dctrl = c - act;
    let tau = if p[2] < MINVAL {
        if dctrl > 0.0 {
            tau_act
        } else {
            tau_deact
        }
    } else {
        let x = dctrl / p[2] + 0.5;
        let s = if x <= 0.0 {
            0.0
        } else if x >= 1.0 {
            1.0
        } else {
            x * x * x * (3.0 * x * (2.0 * x - 5.0) + 10.0)
        };
        tau_deact + (tau_act - tau_deact) * s
    };
    dctrl / tau.max(MINVAL)
}

/// `linear + Σ poly[k]·x^(k+1)`, `x` taken as `|x|` for an odd force
/// (`mju_polyForce`).
pub(crate) fn poly_force(linear: f64, poly: [f64; 2], x: f64, odd: bool) -> f64 {
    let x = if odd { x.abs() } else { x };
    let mut res = linear;
    let mut xpow = 1.0;
    for p in poly {
        xpow *= x;
        res += p * xpow;
    }
    res
}

/// Its derivative's factor: `d(x·f)/dx` (`mjd_xPolyForce`).
pub(crate) fn x_poly_force(linear: f64, poly: [f64; 2], x: f64, odd: bool) -> f64 {
    let x = if odd { x.abs() } else { x };
    let mut res = linear;
    let mut xpow = 1.0;
    for (i, p) in poly.into_iter().enumerate() {
        xpow *= x;
        res += (i + 2) as f64 * p * xpow;
    }
    res
}

/// Actuator forces and their generalized forces (`mj_fwdActuation`).
pub fn fwd_actuation(m: &Model, d: &mut Data) {
    let nv = m.nv;
    d.actuator_force.iter_mut().for_each(|x| *x = 0.0);
    if m.actuators.is_empty() || !m.opt.actuation {
        d.qfrc_actuator.iter_mut().for_each(|x| *x = 0.0);
        // Actuator-level gravity compensation applies without actuators.
        if m.opt.actuation {
            act_gravcomp(m, d);
        }
        return;
    }
    // The controls each actuator reads: now, or `delay` ago.
    let mut ctrl: Vec<f64> = d.ctrl.clone();
    for (i, a) in m.actuators.iter().enumerate() {
        if let Some(c) = d.delayed_ctrl(m, i) {
            ctrl[a.ctrladr..a.ctrladr + a.ctrlnum].copy_from_slice(&c);
        }
    }
    if m.opt.clampctrl {
        for a in &m.actuators {
            for (j, r) in a.ctrlranges.iter().enumerate() {
                if let Some([lo, hi]) = *r {
                    let k = a.ctrladr + j;
                    ctrl[k] = ctrl[k].clamp(lo, hi);
                }
            }
        }
    }
    if ctrl.iter().any(|c| !c.is_finite() || c.abs() > 1e10) {
        ctrl.iter_mut().for_each(|c| *c = 0.0);
    }
    let h = m.opt.timestep;
    // Actuators on sleeping trees are left alone.
    let asleep: Vec<bool> = {
        let filter = super::sleep::filtering(m, d);
        (0..m.actuators.len())
            .map(|i| filter && super::sleep::actuator(m, d, i) == super::sleep::State::Asleep)
            .collect()
    };
    let sleeping = |i: usize| asleep[i];

    // Activation rates.
    for (i, a) in m.actuators.iter().enumerate() {
        if sleeping(i) {
            continue;
        }
        let Some(first) = a.actadr else { continue };
        let (u, o) = (a.ctrladr, a.outadr);
        let last = first + a.actnum - 1;
        match a.dynamics {
            // One integrator per control.
            Dyn::Integrator => {
                let n = a.ctrlnum;
                for j in 0..n {
                    d.act_dot[last + 1 - n + j] = ctrl[u + j];
                }
            }
            // Toward a rotational setpoint by the turn nearest the
            // activation.
            Dyn::Filter(tau) | Dyn::FilterExact(tau) => {
                let period = wrap_period(m, i);
                let target = if period > 0.0 {
                    wrap_setpoint(ctrl[u], d.act[last], period)
                } else {
                    ctrl[u]
                };
                d.act_dot[last] = (target - d.act[last]) / tau.max(MINVAL);
            }
            Dyn::Muscle(p) => d.act_dot[last] = muscle_dynamics(ctrl[u], d.act[last], p),
            Dyn::Pid(dynprm) => {
                let mut adr = first;
                let period = wrap_period(m, i);
                let slew = dynprm[1];
                if slew > 0.0 {
                    let (v, rate) = slew_limit(ctrl[u], d.act[adr], slew, h, period);
                    ctrl[u] = v;
                    d.act_dot[adr] = rate;
                    adr += 1;
                }
                if let Gain::Pid(g) = a.gain
                    && g[0] > 0.0
                {
                    let mut err = ctrl[u] - d.actuator_length[o];
                    if period > 0.0 {
                        err -= period * (err / period).round();
                    }
                    d.act_dot[adr] = clamp_integral_dot(err, d.act[adr], dynprm[0]);
                }
            }
            Dyn::DcMotor(dynprm) => {
                let Gain::DcMotor(gainprm) = a.gain else {
                    continue;
                };
                let mut adr = first;
                let velocity = d.actuator_velocity[o];
                let (mut r, k, ki, te) = (gainprm[0], gainprm[1], gainprm[5], dynprm[0]);
                let slew = dynprm[7];
                if slew > 0.0 {
                    let (v, rate) = slew_limit(ctrl[u], d.act[adr], slew, h, 0.0);
                    ctrl[u] = v;
                    d.act_dot[adr] = rate;
                    adr += 1;
                }
                // The integral of the position error.
                let mut x_i = 0.0;
                if ki > 0.0 {
                    x_i = d.act[adr];
                    let err = ctrl[u] - d.actuator_length[o];
                    d.act_dot[adr] = clamp_integral_dot(err, x_i, dynprm[8]);
                    adr += 1;
                }
                let block = &ctrl[u..u + a.ctrlnum];
                let volt = dcmotor_voltage(
                    block,
                    a.ctrlspec,
                    d.actuator_length[o],
                    velocity,
                    x_i,
                    &gainprm,
                );
                let rt = dynprm[2];
                if rt > 0.0 {
                    let (cap, ta, alpha, t0) = (dynprm[3], dynprm[4], gainprm[2], gainprm[3]);
                    let t = d.act[adr];
                    r *= 1.0 + alpha * (t + ta - t0);
                    let current = if te > 0.0 {
                        d.act[last]
                    } else {
                        (volt - k * velocity) / r
                    };
                    d.act_dot[adr] = (r * current * current - t / rt) / cap;
                    adr += 1;
                }
                let sigma0 = dynprm[5];
                if sigma0 > 0.0 {
                    let Bias::DcMotor(b) = a.bias else { continue };
                    let z = d.act[adr];
                    let g = lugre_stribeck(velocity, b[3], b[4], b[5]);
                    let aa = -sigma0 * velocity.abs() / g.max(MINVAL);
                    d.act_dot[adr] = aa * z + velocity;
                }
                if te > 0.0 {
                    let dimax = dynprm[1];
                    let mut i_dot = (volt / r - k / r * velocity - d.act[last]) / te;
                    if dimax > 0.0 {
                        i_dot = i_dot.clamp(-dimax, dimax);
                    }
                    d.act_dot[last] = i_dot;
                }
            }
            // A program's (`mjcb_act_dyn`): with one activation its value is
            // the rate, with more it writes the rates; held without one.
            Dyn::User => {
                if let Some(cb) = m.callbacks.dynamics.clone() {
                    let r = cb(m, d, i);
                    if a.actnum == 1 {
                        d.act_dot[last] = r;
                    }
                }
            }
            Dyn::None => {}
        }
    }
    // The PID plugin's states (`Pid::ActDot`).
    for (i, a) in m.actuators.iter().enumerate() {
        let Some(p) = &a.pid else { continue };
        let (pctrl, integral) = pid_terms(m, d, i, p);
        let mut adr = a.pid_adr;
        if p.ki != 0.0 {
            d.act_dot[adr] = (integral - d.act[adr]) / m.opt.timestep;
            adr += 1;
        }
        if p.slewmax.is_some() {
            d.act_dot[adr] = (pctrl - d.act[adr]) / m.opt.timestep;
        }
    }

    // Forces: gain times input, plus bias.
    for (i, a) in m.actuators.iter().enumerate() {
        if a.pid.is_some() || sleeping(i) || m.actuator_disabled(i) {
            continue;
        }
        let (u, o) = (a.ctrladr, a.outadr);
        // The SO(3) servo: torque toward the target orientation, along the
        // geodesic, damped.
        if let (Gain::So3(kp), Bias::So3(prm)) = (a.gain, a.bias) {
            let tgt = if a.ctrlspec == 2 {
                let mut q = [ctrl[u], ctrl[u + 1], ctrl[u + 2], ctrl[u + 3]];
                quat_normalize(&mut q);
                q
            } else if let (Some(first), false) = (a.actadr, a.dynamics == Dyn::None) {
                // An integrated setpoint: its activations.
                expmap_to_quat([0, 1, 2].map(|k| {
                    if a.actearly {
                        next_activation(m, d, i, first + k, d.act_dot[first + k])
                    } else {
                        d.act[first + k]
                    }
                }))
            } else {
                expmap_to_quat([ctrl[u], ctrl[u + 1], ctrl[u + 2]])
            };
            let cur = expmap_to_quat([
                d.actuator_length[o],
                d.actuator_length[o + 1],
                d.actuator_length[o + 2],
            ]);
            let e = sub_quat(tgt, cur);
            for k in 0..3 {
                d.actuator_force[o + k] = kp * e[k] + prm[0] + prm[2] * d.actuator_velocity[o + k];
            }
            continue;
        }
        let (len, vel) = (d.actuator_length[o], d.actuator_velocity[o]);
        let next = |d: &Data, k: usize| {
            if a.actearly {
                next_activation(m, d, i, k, d.act_dot[k])
            } else {
                d.act[k]
            }
        };
        let gain = match a.gain {
            Gain::Fixed(g) => g,
            Gain::Pid(_) => 0.0,
            Gain::Affine(p) => p[0] + p[1] * len + p[2] * vel,
            Gain::Muscle(p) => muscle_gain(len, vel, a.lengthrange, a.acc0, &p),
            Gain::So3(_) => unreachable!(),
            Gain::User => m.callbacks.gain.as_ref().map_or(1.0, |cb| cb(m, d, i)),
            Gain::DcMotor(g) => {
                let Dyn::DcMotor(dynprm) = a.dynamics else {
                    unreachable!()
                };
                let r = dcmotor_resistance(d, a, &dynprm, &g);
                let gain = if dynprm[0] > 0.0 { g[1] } else { g[1] / r };
                // The controller's voltage takes the first control's place (a
                // raw voltage is read as it is, no inputs as zero).
                if a.ctrlspec != INPUT_VOLTAGE && a.ctrlnum > 0 {
                    let x_i = match (dcmotor_slots(&dynprm, &g).integral, a.actadr) {
                        (Some(s), Some(first)) => d.act[first + s],
                        _ => 0.0,
                    };
                    let block = &ctrl[u..u + a.ctrlnum];
                    ctrl[u] = dcmotor_voltage(block, a.ctrlspec, len, vel, x_i, &g);
                }
                gain
            }
        };
        let no_current =
            matches!((a.gain, a.dynamics), (Gain::DcMotor(_), Dyn::DcMotor(p)) if p[0] <= 0.0);
        if let Gain::Pid(g) = a.gain {
            let Bias::Affine(prm) = a.bias else {
                unreachable!()
            };
            let [mut qref, vref, ff, _] = servo_inputs(&ctrl[u..u + a.ctrlnum], a.ctrlspec);
            let period = wrap_period(m, i);
            if period > 0.0 {
                qref = wrap_setpoint(qref, len, period);
            }
            d.actuator_force[o] = -prm[1] * qref - prm[2] * vref + ff;
            if a.actnum > 0 && g[0] > 0.0 {
                let k = a.actadr.unwrap() + a.actnum - 1;
                d.actuator_force[o] += g[0] * next(d, k);
            }
        } else if a.actnum == 0 || no_current {
            let mut input = if a.ctrlnum > 0 { ctrl[u] } else { 0.0 };
            let period = wrap_period(m, i);
            if period > 0.0 {
                input = wrap_setpoint(input, len, period);
            }
            d.actuator_force[o] = gain * input;
        } else {
            let k = a.actadr.unwrap() + a.actnum - 1;
            let mut act = next(d, k);
            let period = wrap_period(m, i);
            if period > 0.0 {
                act = wrap_setpoint(act, len, period);
            }
            d.actuator_force[o] = gain * act;
        }
        let bias = match a.bias {
            Bias::None => 0.0,
            Bias::Affine(p) => p[0] + p[1] * len + p[2] * vel,
            Bias::Muscle(p) => muscle_bias(len, a.lengthrange, a.acc0, &p),
            Bias::So3(_) => unreachable!(),
            Bias::User => m.callbacks.bias.as_ref().map_or(0.0, |cb| cb(m, d, i)),
            Bias::DcMotor(_) => {
                let te = match a.dynamics {
                    Dyn::DcMotor(p) => p[0],
                    _ => 0.0,
                };
                let k = match a.gain {
                    Gain::DcMotor(g) => g[1],
                    _ => 0.0,
                };
                if te <= 0.0 {
                    -(gain * k * vel)
                } else {
                    0.0
                }
            }
        };
        d.actuator_force[o] += bias;
    }
    // Actuator plugins after the built-in ones (`Pid::Compute`).
    for (i, a) in m.actuators.iter().enumerate() {
        let Some(p) = &a.pid else { continue };
        let (pctrl, integral) = pid_terms(m, d, i, p);
        let o = a.outadr;
        let error = pctrl - d.actuator_length[o];
        let ctrl_dot = match a.actadr {
            Some(k) => d.act_dot[k],
            None => 0.0,
        };
        let error_dot = ctrl_dot - d.actuator_velocity[o];
        let integral = if p.ki != 0.0 { integral } else { 0.0 };
        d.actuator_force[o] = p.kp * error + p.kd * error_dot + p.ki * integral;
    }
    clamp_tendon_force(m, d);
    for a in &m.actuators {
        let Some([lo, hi]) = a.forcerange else {
            continue;
        };
        let o = a.outadr;
        if matches!(a.gain, Gain::So3(_)) {
            // An SO(3) servo's torque is limited in norm, its direction kept.
            let f = [
                d.actuator_force[o],
                d.actuator_force[o + 1],
                d.actuator_force[o + 2],
            ];
            let n = norm(f);
            if n > hi {
                for k in 0..3 {
                    d.actuator_force[o + k] = f[k] * (hi / n);
                }
            }
        } else {
            d.actuator_force[o] = d.actuator_force[o].clamp(lo, hi);
        }
    }
    // A DC motor's cogging and friction, past its current limit.
    for (i, a) in m.actuators.iter().enumerate() {
        let (Bias::DcMotor(b), Dyn::DcMotor(dynprm), Gain::DcMotor(g)) =
            (a.bias, a.dynamics, a.gain)
        else {
            continue;
        };
        if m.actuator_disabled(i) {
            continue;
        }
        if sleeping(i) {
            continue;
        }
        let o = a.outadr;
        if b[0] != 0.0 {
            d.actuator_force[o] += b[0] * (b[1] * d.actuator_length[o] + b[2]).sin();
        }
        let sigma0 = dynprm[5];
        if sigma0 > 0.0
            && let (Some(s), Some(first)) = (dcmotor_slots(&dynprm, &g).bristle, a.actadr)
        {
            let (z, z_dot) = (d.act[first + s], d.act_dot[first + s]);
            d.actuator_force[o] -= sigma0 * z + dynprm[6] * z_dot;
        }
    }
    // qfrc_actuator = momentᵀ · force (`mju_mulMatTVecSparse`).
    d.qfrc_actuator.iter_mut().for_each(|x| *x = 0.0);
    for i in 0..m.nout {
        let force = d.actuator_force[i];
        for k in 0..nv {
            let mo = d.actuator_moment[i * nv + k];
            if mo != 0.0 {
                d.qfrc_actuator[k] += mo * force;
            }
        }
    }
    // Actuator-level gravity compensation, and the joints' force limits.
    act_gravcomp(m, d);
}

/// The rotation of an exponential map (`expmap2Quat`).
fn expmap_to_quat(v: V3) -> Q4 {
    let angle = norm(v);
    if angle < MINVAL {
        return [1.0, 0.0, 0.0, 0.0];
    }
    let axis = [v[0] / angle, v[1] / angle, v[2] / angle];
    axis_angle_quat(axis, angle)
}

/// Which of a DC motor's activations hold what (`mj_dcmotorSlots`).
#[derive(Default)]
struct DcSlots {
    integral: Option<usize>,
    temperature: Option<usize>,
    bristle: Option<usize>,
    current: Option<usize>,
}

fn dcmotor_slots(dynprm: &[f64; 10], gainprm: &[f64; 10]) -> DcSlots {
    let mut n = 0;
    let mut take = |on: bool| {
        on.then(|| {
            n += 1;
            n - 1
        })
    };
    let _slew = take(dynprm[7] > 0.0);
    let integral = take(gainprm[5] > 0.0);
    let temperature = take(dynprm[2] > 0.0);
    let bristle = take(dynprm[5] > 0.0);
    let current = take(dynprm[0] > 0.0);
    DcSlots {
        integral,
        temperature,
        bristle,
        current,
    }
}

/// The servo family's inputs (`mjtCtrlInput`).
pub(crate) const INPUT_VOLTAGE: u8 = 8;
/// The inputs that engage a DC motor's controller: position, velocity,
/// feed-forward torque.
const INPUT_CONTROLLER: u8 = 1 | 2 | 4;

/// A servo's inputs from its control block, `[pos, vel, ff, voltage]`, zero
/// where it has none (`unpackServoInputs`).
fn servo_inputs(u: &[f64], spec: u8) -> [f64; 4] {
    let mut k = 0;
    [1, 2, 4, 8].map(|bit| {
        if spec & bit == 0 {
            return 0.0;
        }
        k += 1;
        u[k - 1]
    })
}

/// The voltage at a DC motor's terminals (`dcmotorVoltage`): the on-board
/// torque controller's, through current control and within the supply, plus
/// the raw voltage input.
fn dcmotor_voltage(
    u: &[f64],
    spec: u8,
    length: f64,
    velocity: f64,
    x_i: f64,
    g: &[f64; 10],
) -> f64 {
    let u4 = servo_inputs(u, spec);
    let mut voltage = 0.0;
    if spec & INPUT_CONTROLLER != 0 {
        let (kp, ki, kd) = (g[4], g[5], g[6]);
        let torque = kp * (u4[0] - length) + kd * (u4[1] - velocity) + ki * x_i + u4[2];
        let (r, k) = (g[0], g[1]);
        voltage = r / k * torque + k * velocity;
        let vmax = g[7];
        if vmax > 0.0 {
            voltage = voltage.clamp(-vmax, vmax);
        }
    }
    voltage + u4[3]
}

/// A DC motor's winding resistance at its temperature (`mj_dcmotorResistance`).
fn dcmotor_resistance(d: &Data, a: &Actuator, dynprm: &[f64; 10], g: &[f64; 10]) -> f64 {
    let mut r = g[0];
    if let (Some(t), Some(first)) = (dcmotor_slots(dynprm, g).temperature, a.actadr) {
        let temp = d.act[first + t];
        r *= 1.0 + g[2] * (temp + dynprm[4] - g[3]);
    }
    r.max(MINVAL)
}

/// An integral state's rate, stopped at the anti-windup limit
/// (`clampIntegralDot`).
fn clamp_integral_dot(err: f64, z: f64, imax: f64) -> f64 {
    if imax > 0.0 {
        if z >= imax {
            return err.min(0.0);
        } else if z <= -imax {
            return err.max(0.0);
        }
    }
    err
}

/// Scale the forces on each limited tendon so their total stays in its
/// range (`clampTendonActForce`).
fn clamp_tendon_force(m: &Model, d: &mut Data) {
    if m.tendons.iter().all(|t| t.actfrcrange.is_none()) {
        return;
    }
    let mut total = vec![0.0; m.tendons.len()];
    for a in &m.actuators {
        if let Trn::Tendon(t) = a.trn
            && m.tendons[t].actfrcrange.is_some()
        {
            total[t] += d.actuator_force[a.outadr];
        }
    }
    for a in &m.actuators {
        let Trn::Tendon(t) = a.trn else { continue };
        let Some([lo, hi]) = m.tendons[t].actfrcrange else {
            continue;
        };
        let force = total[t];
        if force != 0.0 {
            if force < lo {
                d.actuator_force[a.outadr] *= lo / force;
            } else if force > hi {
                d.actuator_force[a.outadr] *= hi / force;
            }
        }
    }
}

/// LuGre's Stribeck curve (`mj_lugreStribeck`).
fn lugre_stribeck(velocity: f64, fc: f64, fs: f64, vs: f64) -> f64 {
    let ratio = velocity / vs.max(MINVAL);
    fc + (fs - fc) * (-ratio * ratio).exp()
}

/// A rotational servo's setpoint period (`wrapPeriod`): a servo or the
/// built-in PID on a ball joint, or on a site turned about its reference.
fn wrap_period(m: &Model, i: usize) -> f64 {
    let a = &m.actuators[i];
    let servo = matches!((a.gain, a.bias), (Gain::Fixed(g), Bias::Affine(b)) if g == -b[1])
        && matches!(
            a.dynamics,
            Dyn::None | Dyn::Integrator | Dyn::Filter(_) | Dyn::FilterExact(_)
        );
    let pid = matches!(a.gain, Gain::Pid(_));
    if !servo && !pid {
        return 0.0;
    }
    let g = a.gear;
    match a.trn {
        Trn::Site {
            refsite: Some(_), ..
        } if g[0] == 0.0 && g[1] == 0.0 && g[2] == 0.0 => {
            2.0 * std::f64::consts::PI * norm([g[3], g[4], g[5]])
        }
        Trn::Joint(j) | Trn::JointInParent(j) if m.joints[j].ty == JointType::Ball => {
            2.0 * std::f64::consts::PI * norm([g[0], g[1], g[2]])
        }
        _ => 0.0,
    }
}

/// The setpoint `u` stands for nearest `length` (`wrapSetpoint`).
fn wrap_setpoint(u: f64, length: f64, period: f64) -> f64 {
    let err = u - length;
    u - period * (err / period).round()
}

/// A slew-limited setpoint and its rate (`slewLimit`).
fn slew_limit(u: f64, prev: f64, slew_s: f64, dt: f64, period: f64) -> (f64, f64) {
    let u = if period > 0.0 {
        wrap_setpoint(u, prev, period)
    } else {
        u
    };
    let slew = slew_s * dt;
    let eff = u.clamp(prev - slew, prev + slew);
    (eff, (eff - prev) / dt)
}

/// The PID plugin's control (its input, filtered or not, the rate limit
/// applied) and its updated, clamped error integral.
fn pid_terms(m: &Model, d: &Data, i: usize, p: &threers::loaders::robot::PidPlugin) -> (f64, f64) {
    let a = &m.actuators[i];
    let mut adr = a.pid_adr;
    let mut integral = 0.0;
    if p.ki != 0.0 {
        integral = d.act[adr];
        adr += 1;
    }
    let previous = p.slewmax.map(|_| d.act[adr]);
    let mut ctrl = match a.actadr {
        None => {
            let c = d.ctrl[i];
            match a.ctrlrange {
                Some([lo, hi]) => c.clamp(lo, hi),
                None => c,
            }
        }
        Some(k) => d.act[k],
    };
    if let (Some(s), Some(prev)) = (p.slewmax, previous)
        && d.time > 0.0
    {
        ctrl = ctrl.clamp(prev - s * m.opt.timestep, prev + s * m.opt.timestep);
    }
    let error = ctrl - d.actuator_length[a.outadr];
    if p.ki != 0.0 {
        integral += error * m.opt.timestep;
        if let Some(lim) = p.imax {
            integral = integral.clamp(-lim, lim);
        }
    }
    (ctrl, integral)
}

/// The unconstrained acceleration (`mj_fwdAcceleration`), and under the
/// discrete integrator the constraint rows' impedance and reference before
/// it (`mj_fwdMetricAcc`).
pub fn fwd_acceleration(m: &Model, d: &mut Data) {
    let nv = m.nv;
    if super::efm::is_metric(m) {
        super::efm::actuation(m, d);
        constraint::regularize(m, d);
    }
    // Sleeping dofs keep their last smooth force and acceleration.
    let awake: Vec<bool> = if super::sleep::filtering(m, d) {
        (0..nv).map(|i| d.tree_awake[m.dof_treeid[i]]).collect()
    } else {
        vec![true; nv]
    };
    let old_frc = d.qfrc_smooth.clone();
    let old_acc = d.qacc_smooth.clone();
    for i in 0..nv {
        d.qfrc_smooth[i] =
            d.qfrc_passive[i] - d.qfrc_bias[i] + d.qfrc_applied[i] + d.qfrc_actuator[i];
    }
    // Applied Cartesian forces.
    for b in 1..m.bodies.len() {
        let x = d.xfrc_applied[b];
        if x.iter().any(|v| *v != 0.0) {
            let mut q = std::mem::take(&mut d.qfrc_smooth);
            smooth::apply_ft(
                m,
                d,
                [x[0], x[1], x[2]],
                [x[3], x[4], x[5]],
                d.xipos[b],
                b,
                &mut q,
            );
            d.qfrc_smooth = q;
        }
    }
    for i in 0..nv {
        if !awake[i] {
            d.qfrc_smooth[i] = old_frc[i];
        }
    }
    // With the discrete integrator's metric: `M̃·a = f + c`.
    let skip = super::efm::skip_smooth(m, d);
    let mut x = if let Some(e) = &mut d.efm {
        e.skip = skip;
        match skip {
            super::efm::Skip::All => vec![0.0; nv],
            super::efm::Skip::Constrained => super::efm::solve_unconstrained(m, d),
            super::efm::Skip::None => {
                let mut f = super::efm::smooth_force(d);
                for i in (0..nv).filter(|&i| !awake[i]) {
                    f[i] = 0.0;
                }
                super::efm::solve(m, d, &f)
            }
        }
    } else {
        let mut x = d.qfrc_smooth.clone();
        smooth::solve_m(m, d, &mut x);
        x
    };
    for i in 0..nv {
        if !awake[i] {
            x[i] = old_acc[i];
        }
    }
    d.qacc_smooth = x;
}

/// The position stage with its sensors and energy (`mj_forwardSkip`).
fn stage_pos(m: &Model, d: &mut Data) {
    fwd_position(m, d);
    if m.opt.sensor {
        sensor::sensor_pos(m, d);
    }
    if !d.flg_energypos {
        if m.opt.energy {
            sensor::energy_pos(m, d);
        } else {
            d.energy = [0.0; 2];
        }
    }
}

/// The velocity stage with its sensors and energy.
fn stage_vel(m: &Model, d: &mut Data) {
    fwd_velocity(m, d);
    if m.opt.sensor {
        sensor::sensor_vel(m, d);
    }
    if m.opt.energy && !d.flg_energyvel {
        sensor::energy_vel(m, d);
    }
}

/// The whole forward pass (`mj_forward`).
pub fn forward(m: &Model, d: &mut Data) {
    stage_pos(m, d);
    stage_vel(m, d);
    fwd_actuation(m, d);
    fwd_acceleration(m, d);
    constraint_stage(m, d);
    if m.opt.sensor {
        sensor::sensor_acc(m, d);
    }
}

/// The constraint stage (`mj_fwdConstraintStage`): none where the IPC step
/// will solve for the flexes' contacts and everything else at once; the
/// acceleration is then free flight's until it has.
fn constraint_stage(m: &Model, d: &mut Data) {
    if !super::ipc::owns_constraints(m) {
        return solver::fwd_constraint(m, d);
    }
    d.qacc = d.qacc_smooth.clone();
    d.qfrc_constraint = vec![0.0; m.nv];
    d.solver_niter = 0;
    d.efc_b = vec![0.0; d.efc_pos.len()];
    d.efc_force.fill(0.0);
    d.efc_state.fill(constraint::EfcState::Satisfied);
    if m.ncap > 0 {
        d.ten_tref.fill(0.0);
    }
}

/// The new activation after a step of `act_dot`, clamped (`mj_nextActivation`).
fn next_activation(m: &Model, d: &Data, i: usize, k: usize, act_dot: f64) -> f64 {
    let a = &m.actuators[i];
    let act = d.act[k];
    let h = m.opt.timestep;
    let next = match a.dynamics {
        Dyn::FilterExact(tau) => {
            act + act_dot * tau * (1.0 - (-m.opt.timestep / tau.max(MINVAL)).exp())
        }
        // A DC motor's current filtered exactly, its friction bristle
        // integrated exactly over the step, its integral clamped.
        Dyn::DcMotor(dynprm) => {
            let Gain::DcMotor(g) = a.gain else {
                unreachable!()
            };
            let slots = dcmotor_slots(&dynprm, &g);
            let offset = Some(k - a.actadr.unwrap_or(k));
            if offset == slots.current {
                let te = dynprm[0].max(MINVAL);
                act + act_dot * te * (1.0 - (-h / te).exp())
            } else if offset == slots.bristle {
                let Bias::DcMotor(b) = a.bias else {
                    unreachable!()
                };
                let vel = d.actuator_velocity[a.outadr];
                let g = lugre_stribeck(vel, b[3], b[4], b[5]);
                let aa = -dynprm[5] * vel.abs() / g.max(MINVAL);
                let exp_ah = (aa * h).exp();
                let int_h = if aa.abs() > MINVAL {
                    (exp_ah - 1.0) / aa
                } else {
                    h
                };
                exp_ah * act + int_h * vel
            } else if offset == slots.integral {
                let next = act + act_dot * h;
                let imax = dynprm[8];
                if imax > 0.0 {
                    next.clamp(-imax, imax)
                } else {
                    next
                }
            } else {
                act + act_dot * h
            }
        }
        _ => act + act_dot * m.opt.timestep,
    };
    if matches!(a.dynamics, Dyn::DcMotor(_)) {
        return next;
    }
    match a.actrange {
        Some([lo, hi]) => next.clamp(lo, hi),
        None => next,
    }
}

/// Advance the state by a step with `qacc` (`mj_advance`).
fn advance(m: &Model, d: &mut Data, act_dot: &[f64], qacc: Option<&[f64]>, qvel: Option<&[f64]>) {
    advance_start(m, d, act_dot);
    let h = m.opt.timestep;
    // (None: `d.qacc`, as worked out again if islands just fell asleep.)
    let qacc = qacc.map(|a| a.to_vec()).unwrap_or_else(|| d.qacc.clone());
    let filter = sleep::filtering(m, d);
    for i in 0..m.nv {
        if filter && d.body_awake[m.dofs[i].body] != sleep::State::Awake {
            continue;
        }
        d.qvel[i] += h * qacc[i];
    }
    let v = qvel.map(|v| v.to_vec()).unwrap_or_else(|| d.qvel.clone());
    if filter {
        let mut q = d.qpos.clone();
        super::integrate_pos(m, &mut q, &v, h);
        // Sleeping bodies' coordinates stay as they are.
        for j in &m.joints {
            if d.body_awake[j.body] == sleep::State::Asleep {
                let n = j.ty.nq();
                q[j.qposadr..j.qposadr + n].copy_from_slice(&d.qpos[j.qposadr..j.qposadr + n]);
            }
        }
        d.qpos = q;
    } else {
        super::integrate_pos(m, &mut d.qpos, &v, h);
    }
    advance_finish(m, d, &v);
    d.qacc_warmstart = d.qacc.clone();
}

/// A step whose end is known (`mj_commit`).
pub fn commit(m: &Model, d: &mut Data, qpos: Vec<f64>, qvel: Vec<f64>, qacc: Vec<f64>) {
    d.qacc = qacc;
    let act_dot = d.act_dot.clone();
    advance_start(m, d, &act_dot);
    d.qpos = qpos;
    d.qvel = qvel;
    let v = d.qvel.clone();
    advance_finish(m, d, &v);
}

/// Time, and what follows the configuration (`advanceFinish`).
fn advance_finish(m: &Model, d: &mut Data, v: &[f64]) {
    d.time += m.opt.timestep;
    // 1D rods' twist references follow to this step's configuration.
    super::rod::advance(m, d);
    super::tendon::advance_plastic(m, d, v);
    super::flex_plastic::advance(m, d, v);
}

/// Delays' samples, activations and sleep (`advanceStart`).
fn advance_start(m: &Model, d: &mut Data, act_dot: &[f64]) {
    if m.nhistory > 0 {
        super::history::advance(m, d);
    }
    for (i, a) in m.actuators.iter().enumerate().filter(|_| m.opt.actuation) {
        // A switched-off group's activations hold.
        let rate = |k: usize| {
            if m.actuator_disabled(i) {
                0.0
            } else {
                act_dot[k]
            }
        };
        if let Some(p) = &a.pid {
            let n = (p.ki != 0.0) as usize + p.slewmax.is_some() as usize;
            for k in a.pid_adr..a.pid_adr + n {
                d.act[k] = next_activation(m, d, i, k, rate(k));
            }
        }
        if let Some(first) = a.actadr {
            for k in first..first + a.actnum {
                d.act[k] = next_activation(m, d, i, k, rate(k));
            }
        }
    }
    // A rotational setpoint held in `act` is kept to the turn nearest the
    // length; an orientation servo's, within half a turn.
    for (i, a) in m.actuators.iter().enumerate() {
        if !m.opt.actuation
            || !matches!(
                a.dynamics,
                Dyn::Integrator | Dyn::Filter(_) | Dyn::FilterExact(_)
            )
        {
            continue;
        }
        let Some(first) = a.actadr else { continue };
        let period = wrap_period(m, i);
        if period > 0.0 {
            let k = first + a.actnum - 1;
            d.act[k] = wrap_setpoint(d.act[k], d.actuator_length[a.outadr], period);
        } else if matches!(a.gain, Gain::So3(_)) {
            let pi = std::f64::consts::PI;
            let angle = norm([d.act[first], d.act[first + 1], d.act[first + 2]]);
            if angle > pi {
                let scale = (angle - 2.0 * pi * (angle / (2.0 * pi)).round()) / angle;
                for k in 0..3 {
                    d.act[first + k] *= scale;
                }
            }
        }
    }
    // Islands that have rested long enough fall asleep; what depends on
    // velocity is worked out again for them (`mj_advance`).
    if sleep::sleep(m, d) > 0 {
        fwd_velocity(m, d);
        if m.opt.sensor {
            sensor::sensor_vel(m, d);
        }
        fwd_actuation(m, d);
        fwd_acceleration(m, d);
        solver::fwd_constraint(m, d);
        if m.opt.sensor {
            sensor::sensor_acc(m, d);
        }
        // The newly slept trees' accelerations stay zero (the sensors
        // keep their reading from before).
        for t in 0..m.tree_dofadr.len() {
            if d.tree_asleep[t] >= 0 && d.tree_awake[t] {
                let (adr, num) = (m.tree_dofadr[t], m.tree_dofnum[t]);
                for i in adr..adr + num {
                    d.qacc[i] = 0.0;
                    d.qacc_smooth[i] = 0.0;
                }
            }
        }
        sleep::update(m, d, false);
    }
}

/// Whether Euler's step is implicit in the joints' damping
/// (`mj_hasEulerDamping`), over the dofs `on` picks.
fn has_euler_damping(m: &Model, on: impl Fn(&super::model::Dof) -> bool) -> bool {
    m.opt.eulerdamp
        && m.opt.damper
        && m.dofs.iter().any(|f| {
            on(f)
                && (f.damping > 0.0
                    || f.damping_poly != [0.0; 2]
                    || m.joints[f.jnt].actuator_passive)
        })
}

/// MuJoCo's semi-implicit Euler: velocities first, with joint damping
/// implicit when there is any (`mj_Euler`).
fn euler(m: &Model, d: &mut Data) {
    let nv = m.nv;
    let filter = sleep::filtering(m, d);
    let awake = |f: &super::model::Dof| !filter || d.body_awake[f.body] == sleep::State::Awake;
    let qacc = if !has_euler_damping(m, awake) {
        d.qacc.clone()
    } else {
        // MuJoCo factors M + h·B as it does M (`mj_EulerSkip`).
        let mut h = d.m.clone();
        for i in 0..nv {
            let dof = &m.dofs[i];
            h[i * nv + i] +=
                m.opt.timestep * x_poly_force(dof.damping, dof.damping_poly, d.qvel[i], true);
        }
        let mut hdi = vec![0.0; nv];
        factor_ld(&mut h, &mut hdi, &m.dof_ancestors);
        let mut x: Vec<f64> = (0..nv)
            .map(|i| d.qfrc_smooth[i] + d.qfrc_constraint[i])
            .collect();
        solve_ld(&h, &hdi, &m.dof_ancestors, &mut x);
        x
    };
    let act_dot = d.act_dot.clone();
    advance(m, d, &act_dot, Some(&qacc), None);
}

/// `qderiv += Jᵀ B J`, `J` 6 rows (`[rotation; translation]`, local axes).
fn add_jtbj(nv: usize, j: &[f64], b: &[f64; 36], qderiv: &mut [f64]) {
    for r in 0..6 {
        for c in 0..6 {
            let bv = b[r * 6 + c];
            if bv == 0.0 {
                continue;
            }
            for k in 0..nv {
                let jk = j[r * nv + k];
                if jk == 0.0 {
                    continue;
                }
                for l in 0..nv {
                    qderiv[k * nv + l] += jk * bv * j[c * nv + l];
                }
            }
        }
    }
}

/// `d(a × b)/da` and `d(a × b)/db`, row-major (`mjd_cross`).
fn d_cross(a: V3, b: V3) -> ([f64; 9], [f64; 9]) {
    (
        [0.0, b[2], -b[1], -b[2], 0.0, b[0], b[1], -b[0], 0.0],
        [0.0, -a[2], a[1], a[2], 0.0, -a[0], -a[1], a[0], 0.0],
    )
}

/// Add a 3×3 block at rows `3·row`, columns `3·col` of a 6×6.
fn quadrant(b: &mut [f64; 36], dm: &[f64; 9], row: usize, col: usize) {
    for i in 0..3 {
        for j in 0..3 {
            b[(3 * row + i) * 6 + 3 * col + j] += dm[3 * i + j];
        }
    }
}

/// The nearest symmetric matrix with no eigenvalue above zero
/// (`dragDissipative`): a slender shape's drag derivative can have one.
fn drag_dissipative(m: &mut [f64; 9]) {
    for (r, c) in [(0, 1), (0, 2), (1, 2)] {
        let s = 0.5 * (m[3 * r + c] + m[3 * c + r]);
        m[3 * r + c] = s;
        m[3 * c + r] = s;
    }
    // Pivots of −m, with a margin for rounding: all positive, nothing to do.
    let (a00, a01, a02) = (-m[0], -m[1], -m[2]);
    let (a11, a12, a22) = (-m[4], -m[5], -m[8]);
    let trace = a00 + a11 + a22;
    if trace > 0.0 {
        let tol = trace * 1e-12;
        let b00 = a00 - tol;
        if b00 > 0.0 {
            let l10 = a01 / b00;
            let p1 = (a11 - tol) - l10 * a01;
            if p1 > 0.0 {
                let l20 = a02 / b00;
                let s21 = a12 - l20 * a01;
                if (a22 - tol) - l20 * a02 - (s21 / p1) * s21 > 0.0 {
                    return;
                }
            }
        }
    }
    let (val, quat) = mju_eig3(m);
    if val[0] <= 0.0 {
        return;
    }
    let vec = quat_to_mat(quat);
    *m = [0.0; 9];
    for e in 0..3 {
        let value = val[e].min(0.0);
        for i in 0..3 {
            for j in 0..3 {
                m[3 * i + j] += value * vec[3 * i + e] * vec[3 * j + e];
            }
        }
    }
}

/// The fluid forces' velocity derivative, MuJoCo's analytic one
/// (`mjd_inertiaBoxFluid`, `mjd_ellipsoidFluid`); `drag_only`, the
/// dissipative part alone, which a metric can hold.
pub(super) fn fluid_derivative(m: &Model, d: &Data, qderiv: &mut [f64], drag_only: bool) {
    use std::f64::consts::PI;
    let o = &m.opt;
    if o.viscosity == 0.0 && o.density == 0.0 {
        return;
    }
    let nv = m.nv;
    let local_jac = |point: V3, body: usize, rot: &M3| -> Vec<f64> {
        let (jp, jr) = smooth::jac(m, d, point, body);
        let mut j = vec![0.0; 6 * nv];
        for k in 0..nv {
            let r = mat_t_vec(rot, [jr[k], jr[nv + k], jr[2 * nv + k]]);
            let p = mat_t_vec(rot, [jp[k], jp[nv + k], jp[2 * nv + k]]);
            for a in 0..3 {
                j[a * nv + k] = r[a];
                j[(3 + a) * nv + k] = p[a];
            }
        }
        j
    };
    let wind6 = [0.0, 0.0, 0.0, o.wind[0], o.wind[1], o.wind[2]];
    for (i, body) in m.bodies.iter().enumerate() {
        if body.mass < MINVAL || d.body_awake.get(i) == Some(&sleep::State::Asleep) {
            continue;
        }
        let ellipsoids: Vec<usize> = (0..m.geoms.len())
            .filter(|&g| m.geoms[g].body == i && m.geoms[g].fluid.is_some_and(|c| c[0] > 0.0))
            .collect();
        let com = d.subtree_com[body.rootid];
        if ellipsoids.is_empty() {
            let inr = body.inertia;
            let side = |a: f64, b: f64, c: f64| ((b + c - a).max(MINVAL) / body.mass * 6.0).sqrt();
            let bx = [
                side(inr[0], inr[1], inr[2]),
                side(inr[1], inr[0], inr[2]),
                side(inr[2], inr[0], inr[1]),
            ];
            let mut lvel = if m.bodies[body.weldid].dofnum == 0 {
                [0.0; 6]
            } else {
                smooth::transform_motion(&d.cvel[i], d.xipos[i], com, Some(&d.ximat[i]))
            };
            let lw = smooth::transform_motion(&wind6, d.xipos[i], com, Some(&d.ximat[i]));
            for k in 3..6 {
                lvel[k] -= lw[k];
            }
            let j = local_jac(d.xipos[i], i, &d.ximat[i]);
            // Each term on its own.
            let mut add = |k: usize, v: f64| {
                let mut b = [0.0; 36];
                b[7 * k] = v;
                add_jtbj(nv, &j, &b, qderiv);
            };
            if o.viscosity > 0.0 {
                let diam = (bx[0] + bx[1] + bx[2]) / 3.0;
                for k in 0..3 {
                    add(k, -PI * diam * diam * diam * o.viscosity);
                }
                for k in 3..6 {
                    add(k, -3.0 * PI * diam * o.viscosity);
                }
            }
            if o.density > 0.0 {
                let p4 = |x: f64| x * x * x * x;
                add(
                    0,
                    -o.density * bx[0] * (p4(bx[1]) + p4(bx[2])) * 2.0 * lvel[0].abs() / 64.0,
                );
                add(
                    1,
                    -o.density * bx[1] * (p4(bx[0]) + p4(bx[2])) * 2.0 * lvel[1].abs() / 64.0,
                );
                add(
                    2,
                    -o.density * bx[2] * (p4(bx[0]) + p4(bx[1])) * 2.0 * lvel[2].abs() / 64.0,
                );
                add(3, -o.density * bx[1] * bx[2] * lvel[3].abs());
                add(4, -o.density * bx[0] * bx[2] * lvel[4].abs());
                add(5, -o.density * bx[0] * bx[1] * lvel[5].abs());
            }
            continue;
        }
        let free_body = derivative::is_free_body(m, body.rootid);
        for g in ellipsoids {
            let geom = &m.geoms[g];
            let c = geom.fluid.unwrap();
            let size = geom.semi_axes();
            let (vmass, vinertia) = crate::robot::passive::virtual_mass_and_inertia_f64(size);
            let (blunt, slender, angular, kutta, magnus) = (c[0], c[1], c[2], c[3], c[4]);
            let mut lvel = if m.bodies[body.weldid].dofnum == 0 {
                [0.0; 6]
            } else {
                smooth::transform_motion(&d.cvel[i], d.geom_xpos[g], com, Some(&d.geom_xmat[g]))
            };
            let lw = smooth::transform_motion(&wind6, d.geom_xpos[g], com, Some(&d.geom_xmat[g]));
            for k in 3..6 {
                lvel[k] -= lw[k];
            }
            let j = local_jac(d.geom_xpos[g], i, &d.geom_xmat[g]);
            let mut b = [0.0; 36];
            let rho = o.density;
            // Lift is asymmetric: no part of a metric.
            if !drag_only {
                // Magnus.
                let volume = 4.0 / 3.0 * PI * size[0] * size[1] * size[2];
                let mc = magnus * rho * volume;
                let (da, db) = d_cross(
                    scl([lvel[0], lvel[1], lvel[2]], mc),
                    scl([lvel[3], lvel[4], lvel[5]], mc),
                );
                quadrant(&mut b, &da, 1, 0);
                quadrant(&mut b, &db, 1, 1);
                // Kutta lift (`mjd_kutta_lift`), on the unit velocity and the
                // semi-axes normalized by the largest.
                {
                    let p2 = |v: f64| v * v;
                    let dmax = size[0].max(size[1]).max(size[2]);
                    let inv_dmax = if dmax > MINVAL { 1.0 / dmax } else { 0.0 };
                    let (s0, s1, s2) = (size[0] * inv_dmax, size[1] * inv_dmax, size[2] * inv_dmax);
                    let nrm = norm([lvel[3], lvel[4], lvel[5]]);
                    let inv_norm = if nrm > MINVAL { 1.0 / nrm } else { 0.0 };
                    let (x, y, z) = (lvel[3] * inv_norm, lvel[4] * inv_norm, lvel[5] * inv_norm);
                    let (xx, yy, zz, xy, yz, xz) = (x * x, y * y, z * z, x * y, y * z, x * z);
                    let (a_raw, b_raw, c_raw) = (p2(s1 * s2), p2(s2 * s0), p2(s0 * s1));
                    let proj_num = a_raw * xx + b_raw * yy + c_raw * zz;
                    let inv_proj_num = if proj_num > MINVAL {
                        1.0 / proj_num
                    } else {
                        0.0
                    };
                    let (a, bb, cc) = (
                        a_raw * inv_proj_num,
                        b_raw * inv_proj_num,
                        c_raw * inv_proj_num,
                    );
                    let (aa, b2, c2) = (a * a, bb * bb, cc * cc);
                    let proj_denom = aa * xx + b2 * yy + c2 * zz;
                    let area_scale = dmax * dmax * proj_num.sqrt();
                    let df_denom = if proj_denom > MINVAL {
                        PI * kutta * rho * area_scale * nrm / proj_denom.sqrt()
                    } else {
                        0.0
                    };
                    let dfx = yy * (a - bb) + zz * (a - cc);
                    let dfy = xx * (bb - a) + zz * (bb - cc);
                    let dfz = xx * (cc - a) + yy * (cc - bb);
                    let proj_term = if proj_denom > MINVAL {
                        1.0 / proj_denom
                    } else {
                        0.0
                    };
                    let cos_term = 1.0;
                    let mut dm = [
                        a - a,
                        bb - a,
                        cc - a,
                        a - bb,
                        bb - bb,
                        cc - bb,
                        a - cc,
                        bb - cc,
                        cc - cc,
                    ];
                    for v in dm.iter_mut() {
                        *v *= 2.0;
                    }
                    let inner = [
                        aa * proj_term - a + cos_term,
                        b2 * proj_term - bb + cos_term,
                        c2 * proj_term - cc + cos_term,
                    ];
                    for k in 0..3 {
                        dm[k] += inner[k] * dfx;
                        dm[3 + k] += inner[k] * dfy;
                        dm[6 + k] += inner[k] * dfz;
                    }
                    let w = [xx, xy, xz, xy, yy, yz, xz, yz, zz];
                    for k in 0..9 {
                        dm[k] *= w[k];
                    }
                    dm[0] -= dfx;
                    dm[4] -= dfy;
                    dm[8] -= dfz;
                    for v in dm.iter_mut() {
                        *v *= df_denom;
                    }
                    quadrant(&mut b, &dm, 1, 1);
                }
            }
            // Viscous drag (`mjd_viscous_drag`), normalized the same way.
            {
                let dmax = size[0].max(size[1]).max(size[2]);
                let dmin = size[0].min(size[1]).min(size[2]);
                let dmid = size[0] + size[1] + size[2] - dmax - dmin;
                let eq_d = 2.0 / 3.0 * (size[0] + size[1] + size[2]);
                let amax = PI * dmax * dmid;
                let p2 = |v: f64| v * v;
                let inv_dmax = if dmax > MINVAL { 1.0 / dmax } else { 0.0 };
                let (s0, s1, s2) = (size[0] * inv_dmax, size[1] * inv_dmax, size[2] * inv_dmax);
                let nrm = norm([lvel[3], lvel[4], lvel[5]]);
                let inv_norm = if nrm > MINVAL { 1.0 / nrm } else { 0.0 };
                let (x, y, z) = (lvel[3] * inv_norm, lvel[4] * inv_norm, lvel[5] * inv_norm);
                let (xx, yy, zz, xy, yz, xz) = (x * x, y * y, z * z, x * y, y * z, x * z);
                let (a_raw, b_raw, c_raw) = (p2(s1 * s2), p2(s2 * s0), p2(s0 * s1));
                let proj_num = a_raw * xx + b_raw * yy + c_raw * zz;
                let inv_proj_num = if proj_num > MINVAL {
                    1.0 / proj_num
                } else {
                    0.0
                };
                let (a, bb, cc) = (
                    a_raw * inv_proj_num,
                    b_raw * inv_proj_num,
                    c_raw * inv_proj_num,
                );
                let (aa, b2, c2) = (a * a, bb * bb, cc * cc);
                let proj_denom = aa * xx + b2 * yy + c2 * zz;
                let area_scale = dmax * dmax * proj_num.sqrt();
                let da_coef = if proj_denom > MINVAL {
                    PI * area_scale / proj_denom.sqrt()
                } else {
                    0.0
                };
                let aproj = PI * area_scale * proj_denom.sqrt();
                let lin = o.viscosity * 3.0 * PI * eq_d;
                let quad = rho * (aproj * blunt + slender * (amax - aproj));
                let ac = rho * nrm * (blunt - slender);
                let dadv = [
                    ac * da_coef * a * x * (bb * yy * (a - bb) + cc * zz * (a - cc)),
                    ac * da_coef * bb * y * (a * xx * (bb - a) + cc * zz * (bb - cc)),
                    ac * da_coef * cc * z * (a * xx * (cc - a) + bb * yy * (cc - bb)),
                ];
                let mut dm = [xx, xy, xz, xy, yy, yz, xz, yz, zz];
                let inner = xx + yy + zz;
                dm[0] += inner;
                dm[4] += inner;
                dm[8] += inner;
                for v in dm.iter_mut() {
                    *v *= -quad * nrm;
                }
                let lv = [x, y, z];
                for r in 0..3 {
                    for c in 0..3 {
                        dm[3 * r + c] -= lv[r] * dadv[c];
                    }
                }
                dm[0] -= lin;
                dm[4] -= lin;
                dm[8] -= lin;
                if drag_only {
                    drag_dissipative(&mut dm);
                }
                quadrant(&mut b, &dm, 1, 1);
            }
            // Viscous torque.
            {
                let dmax = size[0].max(size[1]).max(size[2]);
                let dmin = size[0].min(size[1]).min(size[2]);
                let dmid = size[0] + size[1] + size[2] - dmax - dmin;
                let eq_d = 2.0 / 3.0 * (size[0] + size[1] + size[2]);
                let lin_torq = PI * eq_d * eq_d * eq_d;
                let p4 = |v: f64| (v * v) * (v * v);
                let imax = 8.0 / 15.0 * PI * dmid * p4(dmax);
                let mom = |dir: usize| {
                    let (d0, d1, d2) = (size[dir], size[(dir + 1) % 3], size[(dir + 2) % 3]);
                    8.0 / 15.0 * PI * d0 * p4(d1.max(d2))
                };
                let ii = [mom(0), mom(1), mom(2)];
                let (x, y, z) = (lvel[0], lvel[1], lvel[2]);
                let coef = [0, 1, 2].map(|k| angular * ii[k] + slender * (imax - ii[k]));
                let mv = [x * coef[0], y * coef[1], z * coef[2]];
                let dens = rho / norm(mv).max(MINVAL);
                let sq = [
                    -dens * x * coef[0] * coef[0],
                    -dens * y * coef[1] * coef[1],
                    -dens * z * coef[2] * coef[2],
                ];
                let lin = o.viscosity * lin_torq;
                let mut dm = [0.0; 9];
                let diag = x * sq[0] + y * sq[1] + z * sq[2] - lin;
                dm[0] = diag;
                dm[4] = diag;
                dm[8] = diag;
                let w = [x, y, z];
                for r in 0..3 {
                    for c in 0..3 {
                        dm[3 * r + c] += sq[c] * w[r];
                    }
                }
                if drag_only {
                    drag_dissipative(&mut dm);
                }
                quadrant(&mut b, &dm, 0, 0);
            }
            // Added mass.
            if !drag_only {
                let ang = [lvel[0], lvel[1], lvel[2]];
                let lin = [lvel[3], lvel[4], lvel[5]];
                let vlm = [
                    rho * vmass[0] * lin[0],
                    rho * vmass[1] * lin[1],
                    rho * vmass[2] * lin[2],
                ];
                let vam = [
                    rho * vinertia[0] * ang[0],
                    rho * vinertia[1] * ang[1],
                    rho * vinertia[2] * ang[2],
                ];
                let (mut da, db) = d_cross(vam, ang);
                quadrant(&mut b, &db, 0, 0);
                for k in 0..9 {
                    da[k] *= rho * vinertia[k % 3];
                }
                quadrant(&mut b, &da, 0, 0);
                let (mut da, db) = d_cross(vlm, lin);
                quadrant(&mut b, &db, 0, 1);
                for k in 0..9 {
                    da[k] *= rho * vmass[k % 3];
                }
                quadrant(&mut b, &da, 0, 1);
                let (mut da, db) = d_cross(vlm, ang);
                quadrant(&mut b, &db, 1, 0);
                for k in 0..9 {
                    da[k] *= rho * vmass[k % 3];
                }
                quadrant(&mut b, &da, 1, 1);
            }
            if !drag_only && m.opt.integrator == Integrator::ImplicitFast && !free_body {
                for r in 0..6 {
                    for c in r + 1..6 {
                        let s = 0.5 * (b[r * 6 + c] + b[c * 6 + r]);
                        b[r * 6 + c] = s;
                        b[c * 6 + r] = s;
                    }
                }
            }
            add_jtbj(nv, &j, &b, qderiv);
        }
    }
}

/// MuJoCo's discrete integrator (`mj_discrete`): the constraint solver's
/// acceleration already is the step's.
fn discrete(m: &Model, d: &mut Data) {
    let act_dot = d.act_dot.clone();
    advance(m, d, &act_dot, None, None);
}

/// Which of a DC motor's limits are active (`dcmotorSaturation`): its
/// electrical force's, its supply voltage's, its current rate's.
#[derive(Default, Clone, Copy)]
struct DcSaturation {
    force: bool,
    volt: bool,
    dimax: bool,
}

/// The terminal voltage behind a DC motor's last forces, from its control
/// as `fwd_actuation` read it — delayed, clamped, slew-limited — and
/// whether the supply limits it (`dcmotorVoltage` of `engine_derivative.c`).
fn dcmotor_terminal(
    m: &Model,
    d: &Data,
    i: usize,
    dynprm: &[f64; 10],
    g: &[f64; 10],
) -> (f64, bool) {
    let a = &m.actuators[i];
    let mut u = actuator_ctrl(m, d, i);
    if a.ctrlnum > 0
        && dynprm[7] > 0.0
        && let Some(first) = a.actadr
    {
        let (prev, slew) = (d.act[first], dynprm[7] * m.opt.timestep);
        u[0] = u[0].clamp(prev - slew, prev + slew);
    }
    let u4 = servo_inputs(&u, a.ctrlspec);
    let mut voltage = 0.0;
    let mut clamped = false;
    if a.ctrlnum > 0 && a.ctrlspec & INPUT_CONTROLLER != 0 {
        let x_i = match (dcmotor_slots(dynprm, g).integral, a.actadr) {
            (Some(s), Some(first)) => d.act[first + s],
            _ => 0.0,
        };
        let (len, vel) = (d.actuator_length[a.outadr], d.actuator_velocity[a.outadr]);
        let torque = g[4] * (u4[0] - len) + g[6] * (u4[1] - vel) + g[5] * x_i + u4[2];
        voltage = g[0] / g[1] * torque + g[1] * vel;
        let vmax = g[7];
        if vmax > 0.0 && voltage.abs() >= vmax {
            clamped = true;
            voltage = voltage.clamp(-vmax, vmax);
        }
    }
    (voltage + u4[3], clamped)
}

/// An actuator's controls as its force read them: now or `delay` ago,
/// clamped to their ranges.
fn actuator_ctrl(m: &Model, d: &Data, i: usize) -> Vec<f64> {
    let a = &m.actuators[i];
    let mut u = d
        .delayed_ctrl(m, i)
        .unwrap_or_else(|| d.ctrl[a.ctrladr..a.ctrladr + a.ctrlnum].to_vec());
    if m.opt.clampctrl {
        for (x, r) in u.iter_mut().zip(&a.ctrlranges) {
            if let Some([lo, hi]) = *r {
                *x = x.clamp(lo, hi);
            }
        }
    }
    u
}

/// A DC motor's force before its cogging and friction (`dcmotorPreMechForce`).
fn dcmotor_premech_force(m: &Model, d: &Data, i: usize) -> f64 {
    let a = &m.actuators[i];
    let o = a.outadr;
    let mut f = d.actuator_force[o];
    let (Bias::DcMotor(b), Dyn::DcMotor(dynprm), Gain::DcMotor(g)) = (a.bias, a.dynamics, a.gain)
    else {
        return f;
    };
    if m.actuator_disabled(i) || (m.opt.sleep && sleep::actuator(m, d, i) == sleep::State::Asleep) {
        return f;
    }
    if b[0] != 0.0 {
        f -= b[0] * (b[1] * d.actuator_length[o] + b[2]).sin();
    }
    if dynprm[5] > 0.0
        && let (Some(s), Some(first)) = (dcmotor_slots(&dynprm, &g).bristle, a.actadr)
    {
        f += dynprm[5] * d.act[first + s] + dynprm[6] * d.act_dot[first + s];
    }
    f
}

/// Whether a tendon's total actuator force is at its limit
/// (`tendonActFrcClamped`).
fn tendon_force_clamped(m: &Model, d: &Data, t: usize) -> bool {
    let Some([lo, hi]) = m.tendons[t].actfrcrange else {
        return false;
    };
    let mut total = 0.0;
    for (j, a) in m.actuators.iter().enumerate() {
        if a.trn == Trn::Tendon(t) {
            total += dcmotor_premech_force(m, d, j);
        }
    }
    // A relative tolerance for the proportional scaling's rounding.
    const TOL: f64 = 1e-10;
    total <= lo + TOL * lo.abs() || total >= hi - TOL * hi.abs()
}

/// Which of DC motor `i`'s limits are active (`dcmotorSaturation`).
fn dcmotor_saturation(m: &Model, d: &Data, i: usize) -> DcSaturation {
    let a = &m.actuators[i];
    let (Dyn::DcMotor(dynprm), Gain::DcMotor(g)) = (a.dynamics, a.gain) else {
        return DcSaturation::default();
    };
    let (v, volt) = dcmotor_terminal(m, d, i, &dynprm, &g);
    let k = g[1];
    let last = a.actadr.map(|first| first + a.actnum - 1);
    let f_elec = match last {
        Some(n) if dynprm[0] > 0.0 => {
            let act = if a.actearly {
                next_activation(m, d, i, n, d.act_dot[n])
            } else {
                d.act[n]
            };
            k * act
        }
        _ => {
            let r = dcmotor_resistance(d, a, &dynprm, &g);
            (k / r) * (v - k * d.actuator_velocity[a.outadr])
        }
    };
    let mut force = a
        .forcerange
        .is_some_and(|[lo, hi]| f_elec <= lo || f_elec >= hi);
    if !force && let Trn::Tendon(t) = a.trn {
        force = tendon_force_clamped(m, d, t);
    }
    let dimax =
        dynprm[0] > 0.0 && dynprm[1] > 0.0 && last.is_some_and(|n| d.act_dot[n].abs() >= dynprm[1]);
    DcSaturation { force, volt, dimax }
}

/// Whether an actuator adds nothing to the velocity derivative: switched
/// off, or its force at a limit (`mjd_actuatorDerivSkip`).
pub(super) fn actuator_deriv_skip(m: &Model, d: &Data, i: usize) -> bool {
    let a = &m.actuators[i];
    if m.actuator_disabled(i)
        || (sleep::filtering(m, d) && sleep::actuator(m, d, i) == sleep::State::Asleep)
    {
        return true;
    }
    let o = a.outadr;
    if let Bias::DcMotor(b) = a.bias {
        // Cogging and friction pass the electrical force's limit.
        let mech = b[0] != 0.0 || matches!(a.dynamics, Dyn::DcMotor(p) if p[6] > 0.0);
        if !mech && dcmotor_saturation(m, d, i).force {
            return true;
        }
    } else {
        if let Some([lo, hi]) = a.forcerange {
            let f = d.actuator_force[o];
            let clamped = if matches!(a.gain, Gain::So3(_)) {
                norm([f, d.actuator_force[o + 1], d.actuator_force[o + 2]]) >= hi
            } else {
                f <= lo || f >= hi
            };
            if clamped {
                return true;
            }
        }
        if let Trn::Tendon(t) = a.trn
            && tendon_force_clamped(m, d, t)
        {
            return true;
        }
    }
    if let Trn::Joint(j) | Trn::JointInParent(j) = a.trn
        && m.joints[j].actfrclimited
    {
        let [lo, hi] = m.joints[j].actfrcrange;
        let f = d.qfrc_actuator[m.joints[j].dofadr];
        return f <= lo || f >= hi;
    }
    false
}

/// An actuator's input: its control, or its activation as its force read
/// it (`actuatorInput`).
fn actuator_input(m: &Model, d: &Data, i: usize) -> f64 {
    let a = &m.actuators[i];
    match a.actadr {
        None => actuator_ctrl(m, d, i).first().copied().unwrap_or(0.0),
        Some(first) => {
            let k = first + a.actnum - 1;
            if a.actearly {
                next_activation(m, d, i, k, d.act_dot[k])
            } else {
                d.act[k]
            }
        }
    }
}

/// The derivative of an actuator's force by its velocity
/// (`mjd_actuatorVelDeriv`).
pub(super) fn actuator_vel_deriv(m: &Model, d: &Data, i: usize) -> f64 {
    let a = &m.actuators[i];
    let o = a.outadr;
    let mut bias_vel = 0.0;
    if let Bias::Affine(p) | Bias::So3(p) = a.bias {
        bias_vel = p[2];
    }
    let mut gain_vel = 0.0;
    match a.gain {
        Gain::Affine(p) => gain_vel = p[2],
        Gain::Muscle(p) => {
            let (len, vel) = (d.actuator_length[o], d.actuator_velocity[o]);
            gain_vel = muscle_gain_vel(len, vel, a.lengthrange, a.acc0, &p);
        }
        // A DC motor: back-EMF, its controller's damping, LuGre's.
        Gain::DcMotor(g) => {
            let Dyn::DcMotor(dynprm) = a.dynamics else {
                unreachable!()
            };
            let sat = dcmotor_saturation(m, d, i);
            let (k, te) = (g[1], dynprm[0]);
            if !sat.force {
                let r = dcmotor_resistance(d, a, &dynprm, &g);
                if te <= 0.0 {
                    bias_vel -= k * k / r;
                }
                // The controller's: its damping through the nameplate
                // resistance, and the back-EMF it makes up for.
                let mut dvdw = 0.0;
                if !sat.volt && a.ctrlspec & INPUT_CONTROLLER != 0 {
                    dvdw = -g[6] * g[0].max(MINVAL) / k + k;
                }
                if te > 0.0 {
                    if a.actearly && !sat.dimax {
                        let s = 1.0 - (-m.opt.timestep / te).exp();
                        bias_vel += k * (dvdw - k) * s / r;
                    }
                } else if dvdw != 0.0 {
                    bias_vel += k * dvdw / r;
                }
            }
            if dynprm[6] > 0.0 {
                bias_vel -= dynprm[6];
            }
        }
        _ => {}
    }
    if gain_vel != 0.0 {
        bias_vel += gain_vel * actuator_input(m, d, i);
    }
    bias_vel
}

/// The derivative of an actuator's force by its length
/// (`mjd_actuatorLenDeriv`).
pub(super) fn actuator_len_deriv(m: &Model, d: &Data, i: usize) -> f64 {
    let a = &m.actuators[i];
    let o = a.outadr;
    let mut bias_len = match a.bias {
        Bias::Affine(p) | Bias::So3(p) => p[1],
        Bias::Muscle(p) => muscle_bias_len(d.actuator_length[o], a.lengthrange, a.acc0, &p),
        // A DC motor's cogging.
        Bias::DcMotor(b) if b[0] != 0.0 => b[0] * b[1] * (b[1] * d.actuator_length[o] + b[2]).cos(),
        _ => 0.0,
    };
    let mut gain_len = 0.0;
    match a.gain {
        Gain::Affine(p) => gain_len = p[1],
        Gain::Muscle(p) => {
            let (len, vel) = (d.actuator_length[o], d.actuator_velocity[o]);
            gain_len = muscle_gain_len(len, vel, a.lengthrange, a.acc0, &p);
        }
        // A DC motor's position loop, through the nameplate resistance.
        Gain::DcMotor(g) => {
            let Dyn::DcMotor(dynprm) = a.dynamics else {
                unreachable!()
            };
            let sat = dcmotor_saturation(m, d, i);
            let (k, te) = (g[1], dynprm[0]);
            if !sat.force && !sat.volt && a.ctrlspec & INPUT_CONTROLLER != 0 {
                let dvdl = -g[4] * g[0].max(MINVAL) / k;
                let r = dcmotor_resistance(d, a, &dynprm, &g);
                if te > 0.0 {
                    if a.actearly && dvdl != 0.0 && !sat.dimax {
                        let s = 1.0 - (-m.opt.timestep / te).exp();
                        bias_len += k * dvdl * s / r;
                    }
                } else if dvdl != 0.0 {
                    bias_len += k * dvdl / r;
                }
            }
        }
        _ => {}
    }
    if gain_len != 0.0 {
        bias_len += gain_len * actuator_input(m, d, i);
    }
    bias_len
}

/// The smooth forces' velocity derivative, MuJoCo's analytic `∂f/∂v`
/// (`mjd_smooth_vel`); `bias` takes in the bias forces'.
fn smooth_vel(m: &Model, d: &Data, bias: bool) -> Vec<f64> {
    let nv = m.nv;
    let mut qderiv = vec![0.0; nv * nv];
    // Actuators (`mjd_actuator_vel`).
    if m.opt.actuation {
        for (ai, a) in m.actuators.iter().enumerate() {
            // A transmission spanning several branches is outside
            // qDeriv's sparsity: left out, integrated explicitly.
            if a.pid.is_some()
                || actuator_deriv_skip(m, d, ai)
                || !derivative::actuator_is_single_chain(m, d, ai)
            {
                continue;
            }
            let bias_vel = actuator_vel_deriv(m, d, ai);
            if bias_vel != 0.0 {
                for r in a.outadr..a.outadr + a.outnum {
                    let row = d.actuator_moment[r * nv..(r + 1) * nv].to_vec();
                    derivative::add_jtbj_row(m, &row, bias_vel, &mut qderiv);
                }
            }
        }
    }
    // Passive forces (`mjd_passive_vel`): fluid, then dampers.
    if m.opt.spring || m.opt.damper {
        fluid_derivative(m, d, &mut qderiv, false);
        if m.opt.damper {
            for i in 0..nv {
                let dof = &m.dofs[i];
                qderiv[i * nv + i] -= x_poly_force(dof.damping, dof.damping_poly, d.qvel[i], true);
            }
            for (t, ten) in m.tendons.iter().enumerate() {
                // As for actuators: a tendon spanning several branches
                // is left out.
                if !derivative::is_single_chain(m, &derivative::tendon_j_colind(m, t)) {
                    continue;
                }
                let b = match super::tendon::cable(m, d, t) {
                    Some(c) => -c.dtdv,
                    None => -x_poly_force(ten.damping, ten.damping_poly, d.ten_velocity[t], true),
                };
                if b != 0.0 {
                    let row = d.ten_j[t * nv..(t + 1) * nv].to_vec();
                    derivative::add_jtbj_row(m, &row, b, &mut qderiv);
                }
            }
        }
    }
    if bias {
        derivative::rne_vel(m, d, &mut qderiv);
    }
    qderiv
}

/// `M − h·∂f/∂v` on the full sparsity, as `implicit` factors it
/// (`mj_implicitMatrix`).
fn implicit_lu(m: &Model, d: &Data, qderiv: &[f64]) -> Vec<f64> {
    let (nv, h) = (m.nv, m.opt.timestep);
    let mut lu = vec![0.0; nv * nv];
    for i in 0..nv {
        for &c in &m.dof_d_rows[i] {
            lu[i * nv + c] = d.m[i * nv + c] + qderiv[i * nv + c] * -h;
        }
    }
    lu
}

/// The same on M's sparsity, its lower triangle, for `implicitfast`.
fn implicit_h(m: &Model, d: &Data, qderiv: &[f64]) -> Vec<f64> {
    let (nv, h) = (m.nv, m.opt.timestep);
    let mut qh = d.m.clone();
    for i in 0..nv {
        for c in m.dof_ancestors[i].iter().copied().chain([i]) {
            qh[i * nv + c] = d.m[i * nv + c] + qderiv[i * nv + c] * -h;
        }
    }
    qh
}

/// MuJoCo's implicit integrators (`mj_implicitSkip`): `(M − h·∂f/∂v)
/// qacc = f` with MuJoCo's analytic `∂f/∂v` (`mjd_smooth_vel`).
/// `implicit` adds the bias forces' derivative and solves by sparse LU;
/// `implicitfast` drops it, factors the symmetric part as M is factored,
/// and solves each free body's 6×6 block, with its bias derivative, on
/// its own.
fn implicit(m: &Model, d: &mut Data) {
    let nv = m.nv;
    let h = m.opt.timestep;
    let full = m.opt.integrator == Integrator::Implicit;
    let qderiv = smooth_vel(m, d, full);
    let f: Vec<f64> = (0..nv)
        .map(|i| d.qfrc_smooth[i] + d.qfrc_constraint[i])
        .collect();
    let qacc = if full {
        let mut lu = implicit_lu(m, d, &qderiv);
        derivative::factor_lu_sparse(&mut lu, &m.dof_d_rows);
        derivative::solve_lu_sparse(&lu, &m.dof_d_rows, &f)
    } else {
        // qH = M − h·qDeriv on M's sparsity; free bodies' rows left M.
        let mut qh = implicit_h(m, d, &qderiv);
        let free: Vec<usize> = (1..m.bodies.len())
            .filter(|&b| derivative::is_free_body(m, b))
            .collect();
        for &b in &free {
            let adr = m.bodies[b].dofadr;
            for r in adr..adr + 6 {
                for c in m.dof_ancestors[r].iter().copied().chain([r]) {
                    qh[r * nv + c] = d.m[r * nv + c];
                }
            }
        }
        let mut hdi = vec![0.0; nv];
        factor_ld(&mut qh, &mut hdi, &m.dof_ancestors);
        let mut qacc = f.clone();
        solve_ld(&qh, &hdi, &m.dof_ancestors, &mut qacc);
        for &b in &free {
            let adr = m.bodies[b].dofadr;
            let a = derivative::free_mhat(m, d, b, h, &qderiv);
            if let Some(x) = derivative::solve_lu6(a, &f[adr..adr + 6]) {
                qacc[adr..adr + 6].copy_from_slice(&x);
            }
        }
        qacc
    };
    let act_dot = d.act_dot.clone();
    advance(m, d, &act_dot, Some(&qacc), None);
}

/// The coefficient of `rot × (rot × vel)` in a rotation vector's rate, by
/// its squared angle (`bortzCoef`).
fn bortz_coef(xx: f64) -> f64 {
    const K: [f64; 9] = [
        0.083333333333333384,
        0.0013888888888859755,
        3.3068783094433201e-05,
        8.2671949071520734e-07,
        2.0876900642039142e-08,
        5.2828494303844588e-10,
        1.3455485951057888e-11,
        3.1615515500778219e-13,
        1.230313397310169e-14,
    ];
    if xx < 1.75 * 1.75 {
        return K[..8].iter().rev().fold(K[8], |r, k| k + xx * r);
    }
    let x = xx.sqrt();
    (1.0 - x / (2.0 * (x / 2.0).tan())) / xx
}

/// The rate of the rotation vector `rot` under the angular velocity `vel`
/// in the rotated frame (`mju_derivExpmap`).
fn deriv_expmap(rot: V3, vel: V3) -> V3 {
    let pi = std::f64::consts::PI;
    let mut r = rot;
    let mut xx = dot(r, r);
    if xx > pi * pi {
        let x = xx.sqrt();
        let s = (x - 2.0 * pi * (x / (2.0 * pi) + 0.5).floor()) / x;
        r = r.map(|v| v * s);
        xx = dot(r, r);
    }
    let c = bortz_coef(xx);
    let rxv = cross(r, vel);
    let rxrxv = cross(r, rxv);
    [0, 1, 2].map(|k| vel[k] + rxv[k] / 2.0 + c * rxrxv[k])
}

/// A stage's velocities as position rates: ball and free joints' angular
/// velocities become the rates of their rotation vectors `h·dqvel` from
/// the step's start (`rkCorrectVel`).
fn rk_correct_vel(m: &Model, vel: &mut [f64], dqvel: &[f64], h: f64) {
    for j in &m.joints {
        let v = match j.ty {
            JointType::Free => j.dofadr + 3,
            JointType::Ball => j.dofadr,
            _ => continue,
        };
        let rot = [h * dqvel[v], h * dqvel[v + 1], h * dqvel[v + 2]];
        let rate = deriv_expmap(rot, [vel[v], vel[v + 1], vel[v + 2]]);
        vel[v..v + 3].copy_from_slice(&rate);
    }
}

/// Classic fourth-order Runge-Kutta (`mj_RungeKutta`, N = 4).
fn runge_kutta(m: &Model, d: &mut Data) {
    const A: [[f64; 3]; 3] = [[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 1.0]];
    const B: [f64; 4] = [1.0 / 6.0, 1.0 / 3.0, 1.0 / 3.0, 1.0 / 6.0];
    const C: [f64; 3] = [0.5, 0.5, 1.0];
    let (nv, na) = (m.nv, m.na);
    let h = m.opt.timestep;
    let qpos0 = d.qpos.clone();
    let qvel0 = d.qvel.clone();
    let act0 = d.act.clone();
    let time0 = d.time;
    // What the return mappings of yielding springs and flexes read, as the
    // step began: the stages write over it.
    let yields = m.nplastic > 0 || d.rod_state.iter().any(|s| !s.is_empty());
    let began = yields.then(|| {
        (
            (
                d.ten_length.clone(),
                d.ten_j.clone(),
                d.flexvert_xpos.clone(),
                d.cdof.clone(),
            ),
            (
                d.subtree_com.clone(),
                d.xpos.clone(),
                d.xquat.clone(),
                d.xmat.clone(),
            ),
        )
    });
    // What advancing the activations reads as the step began.
    let stateful = m.opt.actuation && na > 0;
    let wraps = |i: usize| {
        matches!(
            m.actuators[i].dynamics,
            Dyn::Integrator | Dyn::Filter(_) | Dyn::FilterExact(_)
        ) && wrap_period(m, i) > 0.0
    };
    let length0 =
        (stateful && (0..m.actuators.len()).any(wraps)).then(|| d.actuator_length.clone());
    let dc = m
        .actuators
        .iter()
        .any(|a| matches!(a.dynamics, Dyn::DcMotor(_)));
    let velocity0 = (stateful && dc).then(|| d.actuator_velocity.clone());
    let mut x_vel = vec![d.qvel.clone()];
    let mut x_acc = vec![d.qacc.clone()];
    let mut x_act = vec![d.act_dot.clone()];
    for i in 1..4 {
        let mut dx_vel = vec![0.0; nv];
        let mut dx_acc = vec![0.0; nv];
        let mut dx_act = vec![0.0; na];
        for j in 0..i {
            let a = A[i - 1][j];
            for k in 0..nv {
                dx_vel[k] += a * x_vel[j][k];
                dx_acc[k] += a * x_acc[j][k];
            }
            for k in 0..na {
                dx_act[k] += a * x_act[j][k];
            }
        }
        d.qpos = qpos0.clone();
        super::integrate_pos(m, &mut d.qpos, &dx_vel, h);
        for k in 0..nv {
            d.qvel[k] = qvel0[k] + h * dx_acc[k];
        }
        for k in 0..na {
            d.act[k] = act0[k] + h * dx_act[k];
        }
        d.time = time0 + h * C[i - 1];
        let mut rate = d.qvel.clone();
        rk_correct_vel(m, &mut rate, &dx_vel, h);
        forward_skip_sensor(m, d);
        x_vel.push(rate);
        x_acc.push(d.qacc.clone());
        x_act.push(d.act_dot.clone());
    }
    let mut dx_vel = vec![0.0; nv];
    let mut dx_acc = vec![0.0; nv];
    let mut dx_act = vec![0.0; na];
    for j in 0..4 {
        for k in 0..nv {
            dx_vel[k] += B[j] * x_vel[j][k];
            dx_acc[k] += B[j] * x_acc[j][k];
        }
        for k in 0..na {
            dx_act[k] += B[j] * x_act[j][k];
        }
    }
    if let Some((paths, bodies)) = began {
        (d.ten_length, d.ten_j, d.flexvert_xpos, d.cdof) = paths;
        (d.subtree_com, d.xpos, d.xquat, d.xmat) = bodies;
    }
    d.qpos = qpos0;
    d.qvel = qvel0;
    d.act = act0;
    d.time = time0;
    if let Some(l) = length0 {
        d.actuator_length = l;
    }
    if let Some(v) = velocity0 {
        d.actuator_velocity = v;
    }
    advance(m, d, &dx_act, Some(&dx_acc), Some(&dx_vel));
    // The step's effective acceleration; the last stage's warm starts.
    d.qacc = dx_acc;
}

fn forward_skip_sensor(m: &Model, d: &mut Data) {
    fwd_position(m, d);
    fwd_velocity(m, d);
    fwd_actuation(m, d);
    fwd_acceleration(m, d);
    constraint_stage(m, d);
}

/// One step (`mj_step`).
pub fn step(m: &Model, d: &mut Data) {
    super::api::check_pos_vel(m, d);
    forward(m, d);
    let bad = super::api::check_acc(m, d);
    match m.opt.integrator {
        Integrator::Euler => euler(m, d),
        Integrator::RK4 => runge_kutta(m, d),
        Integrator::Implicit | Integrator::ImplicitFast => implicit(m, d),
        Integrator::Discrete if super::ipc::is_ipc(m) => ipc(m, d, bad),
        Integrator::Discrete => discrete(m, d),
    }
}

/// The discrete integrator's step with IPC contacts; what it made of the
/// acceleration is looked at if the pass before it was sound.
fn ipc(m: &Model, d: &mut Data, bad: bool) {
    super::ipc::step(m, d);
    if !bad {
        super::api::check_acc(m, d);
    }
}

/// The first half of a step (`mj_step1`): everything that depends on
/// position and velocity, so controls can be set from it before
/// [`step2`].
pub fn step1(m: &Model, d: &mut Data) {
    super::api::check_pos_vel(m, d);
    stage_pos(m, d);
    stage_vel(m, d);
}

/// The second half of a step (`mj_step2`): actuation, acceleration,
/// constraints, then the integrator — Euler in place of RK4, which needs
/// the whole step.
pub fn step2(m: &Model, d: &mut Data) {
    fwd_actuation(m, d);
    fwd_acceleration(m, d);
    constraint_stage(m, d);
    if m.opt.sensor {
        sensor::sensor_acc(m, d);
    }
    super::api::check_acc(m, d);
    match m.opt.integrator {
        Integrator::Euler | Integrator::RK4 => euler(m, d),
        Integrator::Implicit | Integrator::ImplicitFast => implicit(m, d),
        Integrator::Discrete if super::ipc::is_ipc(m) => {
            let bad = super::api::check_acc(m, d);
            ipc(m, d, bad);
        }
        Integrator::Discrete => discrete(m, d),
    }
}

/// Inverse dynamics (`mj_inverse`): the generalized force that produces
/// the current `qacc` from the current state, in `qfrc_inverse`, with the
/// constraint forces that `qacc` implies. With `invdiscrete` on, `qacc`
/// is read as the integrator's discrete-time acceleration.
pub fn inverse(m: &Model, d: &mut Data) {
    let nv = m.nv;
    stage_pos(m, d);
    stage_vel(m, d);
    if super::efm::is_metric(m) {
        super::efm::actuation(m, d);
        constraint::regularize(m, d);
    }
    let saved = m.opt.invdiscrete.then(|| d.qacc.clone());
    if m.opt.invdiscrete {
        discrete_acc(m, d);
    }
    inv_constraint(m, d);
    if m.opt.sensor {
        sensor::sensor_acc(m, d);
    }
    let mut ma = smooth::mul_m(m, d, &d.qacc);
    // The discrete integrator's metric: forward solved `M̃·a = f + c + Jᵀλ`.
    if let Some(e) = &d.efm {
        super::efm::mul_add(d, &mut ma, &d.qacc);
        for (adr, a) in super::efm::gyro_blocks(m, d) {
            for r in 0..6 {
                ma[adr + r] = mj_dot(&a[6 * r..6 * r + 6], &d.qacc[adr..adr + 6], 6);
            }
        }
        for i in 0..nv {
            ma[i] -= e.c[i];
            if let Some(ca) = &e.ca {
                ma[i] -= ca[i];
            }
        }
    }
    d.qfrc_inverse = (0..nv)
        .map(|i| d.qfrc_bias[i] + ma[i] - d.qfrc_passive[i] - d.qfrc_constraint[i])
        .collect();
    if let Some(q) = saved {
        d.qacc = q;
    }
}

/// The constraint forces `qacc` implies (`mj_invConstraint`).
fn inv_constraint(m: &Model, d: &mut Data) {
    let nv = m.nv;
    super::tendon::refresh_tref(m, d);
    if d.efc_pos.is_empty() {
        d.qfrc_constraint = vec![0.0; nv];
        return;
    }
    let ja = constraint::mul_jac(d, nv, &d.qacc);
    let jar: Vec<f64> = (0..ja.len()).map(|i| ja[i] - d.efc_aref[i]).collect();
    constraint::update(d, &jar);
    d.qfrc_constraint = constraint::mul_jac_t(d, nv, &d.efc_force);
}

/// The continuous-time acceleration the integrator's discrete one stands
/// for (`discreteAcc`): `qacc ← M⁻¹ A qacc`, `A` the matrix its step
/// solved — `M + h·B` with Euler's joint damping, `M − h·∂f/∂v` for the
/// implicit two. Not defined for RK4.
fn discrete_acc(m: &Model, d: &mut Data) {
    let nv = m.nv;
    let mut qfrc = match m.opt.integrator {
        // The metric's own terms are the inverse's.
        Integrator::Discrete => return,
        Integrator::RK4 => {
            panic!("discrete inverse dynamics is not supported by RK4 integrator")
        }
        Integrator::Euler => {
            if !has_euler_damping(m, |_| true) {
                return;
            }
            let mut qfrc = smooth::mul_m(m, d, &d.qacc);
            for i in 0..nv {
                let dof = &m.dofs[i];
                qfrc[i] += m.opt.timestep
                    * x_poly_force(dof.damping, dof.damping_poly, d.qvel[i], true)
                    * d.qacc[i];
            }
            qfrc
        }
        Integrator::Implicit => {
            let lu = implicit_lu(m, d, &smooth_vel(m, d, true));
            (0..nv)
                .map(|i| {
                    let cols = &m.dof_d_rows[i];
                    let row: Vec<f64> = cols.iter().map(|&c| lu[i * nv + c]).collect();
                    mj_dot_sparse(&row, &d.qacc, cols)
                })
                .collect()
        }
        Integrator::ImplicitFast => {
            let qderiv = smooth_vel(m, d, false);
            let qh = implicit_h(m, d, &qderiv);
            let mut qfrc = smooth::mul_sym(&qh, &m.dof_ancestors, &d.qacc);
            // Free bodies' rows from their own 6×6 block, with its bias
            // derivative, as the step solved them.
            for b in (1..m.bodies.len()).filter(|&b| derivative::is_free_body(m, b)) {
                let adr = m.bodies[b].dofadr;
                let a = derivative::free_mhat(m, d, b, m.opt.timestep, &qderiv);
                for r in 0..6 {
                    qfrc[adr + r] = mj_dot(&a[6 * r..6 * r + 6], &d.qacc[adr..adr + 6], 6);
                }
            }
            qfrc
        }
    };
    smooth::solve_m(m, d, &mut qfrc);
    d.qacc = qfrc;
}

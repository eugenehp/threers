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
    if sleep::wake(m, d) {
        sleep::update(m, d, false);
    }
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
    // The implicit flex metric for this step (`mjd_effBuild`).
    super::efm::build(m, d);
}

/// Velocity-dependent stages (`mj_fwdVelocity`).
pub fn fwd_velocity(m: &Model, d: &mut Data) {
    d.flg_energyvel = false;
    let nv = m.nv;
    super::flex::velocity(m, d);
    for t in 0..m.tendons.len() {
        d.ten_velocity[t] = (0..nv).map(|k| d.ten_j[t * nv + k] * d.qvel[k]).sum();
    }
    for o in 0..m.nout {
        d.actuator_velocity[o] = if m.opt.actuation {
            (0..nv)
                .map(|k| d.actuator_moment[o * nv + k] * d.qvel[k])
                .sum()
        } else {
            0.0
        };
    }
    smooth::com_vel(m, d);
    passive(m, d);
    constraint::reference(m, d);
    d.qfrc_bias = smooth::rne(m, d, false);
    // Tendon armature's bias: the Jacobian's rate times velocity.
    for (t, ten) in m.tendons.iter().enumerate() {
        if ten.armature != 0.0 {
            let jdotv = tendon_dot(m, d, t);
            for k in 0..nv {
                d.qfrc_bias[k] += ten.armature * d.ten_j[t * nv + k] * jdotv;
            }
        }
    }
    super::efm::shift(m, d);
}

/// `J̇·v` of a tendon, by differencing its Jacobian along the velocity.
fn tendon_dot(m: &Model, d: &Data, t: usize) -> f64 {
    let nv = m.nv;
    if !m.tendons[t].spatial {
        return 0.0;
    }
    let h = 1e-7;
    let mut d2 = d.clone();
    super::integrate_pos(m, &mut d2.qpos, &d.qvel, h);
    smooth::kinematics(m, &mut d2);
    smooth::com_pos(m, &mut d2);
    smooth::tendon(m, &mut d2);
    (0..nv)
        .map(|k| (d2.ten_j[t * nv + k] - d.ten_j[t * nv + k]) / h * d.qvel[k])
        .sum()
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
        for j in &m.joints {
            let sp = j.stiffness_poly;
            if j.stiffness == 0.0 && sp == [0.0; 2] {
                continue;
            }
            let (p, v) = (j.qposadr, j.dofadr);
            match j.ty {
                JointType::Free | JointType::Ball => {
                    let (mut p, mut v) = (p, v);
                    if j.ty == JointType::Free {
                        let dif = [
                            d.qpos[p] - m.qpos_spring[p],
                            d.qpos[p + 1] - m.qpos_spring[p + 1],
                            d.qpos[p + 2] - m.qpos_spring[p + 2],
                        ];
                        let k = poly_force(j.stiffness, sp, norm(dif), false);
                        for c in 0..3 {
                            d.qfrc_spring[v + c] += dif[c] * -k;
                        }
                        p += 3;
                        v += 3;
                    }
                    let mut q = [d.qpos[p], d.qpos[p + 1], d.qpos[p + 2], d.qpos[p + 3]];
                    quat_normalize(&mut q);
                    let s = [
                        m.qpos_spring[p],
                        m.qpos_spring[p + 1],
                        m.qpos_spring[p + 2],
                        m.qpos_spring[p + 3],
                    ];
                    let dif = sub_quat(q, s);
                    let k = poly_force(j.stiffness, sp, norm(dif), false);
                    for c in 0..3 {
                        d.qfrc_spring[v + c] += dif[c] * -k;
                    }
                }
                JointType::Slide | JointType::Hinge => {
                    let x = d.qpos[p] - m.qpos_spring[p];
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
    for (t, ten) in m.tendons.iter().enumerate() {
        let (k, kp) = if m.opt.spring { (ten.stiffness, ten.stiffness_poly) } else { (0.0, [0.0; 2]) };
        let (b, bp) = if m.opt.damper { (ten.damping, ten.damping_poly) } else { (0.0, [0.0; 2]) };
        if k == 0.0 && kp == [0.0; 2] && b == 0.0 && bp == [0.0; 2] {
            continue;
        }
        let len = d.ten_length[t];
        let [lo, hi] = ten.lengthspring;
        let x = if len > hi {
            len - hi
        } else if len < lo {
            len - lo
        } else {
            0.0
        };
        let fs = if m.opt.spring { -x * poly_force(k, kp, x, false) } else { 0.0 };
        let v = d.ten_velocity[t];
        let fd = if m.opt.damper { -v * poly_force(b, bp, v, true) } else { 0.0 };
        for c in 0..nv {
            let jv = d.ten_j[t * nv + c];
            d.qfrc_spring[c] += jv * fs;
            d.qfrc_damper[c] += jv * fd;
        }
    }
    // Gravity compensation: a force against each body's weight share.
    let mut gravcomp = false;
    if m.opt.gravity_on && norm(m.opt.gravity) > 0.0 {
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
    super::efm::contact_passive(m, d);
    let adhesion = constraint::adhesion_force(m, d);
    let mut plugin = vec![0.0; nv];
    cable_forces(m, d, &mut plugin);
    for i in 0..nv {
        d.qfrc_passive[i] = d.qfrc_spring[i] + d.qfrc_damper[i] + plugin[i];
        if fluid {
            d.qfrc_passive[i] += d.qfrc_fluid[i];
        }
        if let Some(a) = &adhesion {
            d.qfrc_passive[i] += a[i];
        }
        if gravcomp {
            d.qfrc_passive[i] += d.qfrc_gravcomp[i];
        }
    }
}

/// The cable plugin's bending and twisting torques (`Cable::Compute`).
fn cable_forces(m: &Model, d: &Data, out: &mut [f64]) {
    for c in &m.cables {
        let n = c.bodies.len();
        let stress = |k: usize, pullback: bool| -> V3 {
            let b = &m.bodies[c.bodies[k]];
            let j = &m.joints[b.jntadr + b.jntnum - 1];
            let q = [
                d.qpos[j.qposadr],
                d.qpos[j.qposadr + 1],
                d.qpos[j.qposadr + 2],
                d.qpos[j.qposadr + 3],
            ];
            let quat = quat_mul(b.quat, q);
            let omega = quat_to_vel(quat, 1.0);
            let s = c.stiffness[k];
            let t = [
                -s[0] * (omega[0] - c.omega0[k][0]) / s[3],
                -s[1] * (omega[1] - c.omega0[k][1]) / s[3],
                -s[2] * (omega[2] - c.omega0[k][2]) / s[3],
            ];
            if pullback {
                rot_vec_quat(t, quat_neg(quat))
            } else {
                t
            }
        };
        for k in 0..n {
            let s = c.stiffness[k];
            if s[0] == 0.0 && s[1] == 0.0 && s[2] == 0.0 {
                continue;
            }
            let mut lfrc = [0.0; 3];
            if k > 0 {
                lfrc = add(lfrc, stress(k, true));
            }
            if k + 1 < n {
                lfrc = sub(lfrc, stress(k + 1, false));
            }
            let b = c.bodies[k];
            let xfrc = rot_vec_quat(lfrc, d.xquat[b]);
            smooth::apply_ft(m, d, [0.0; 3], xfrc, d.xpos[b], b, out);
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
                let s = geom.size;
                let semi = match geom.ty {
                    GeomType::Sphere => [s[0]; 3],
                    GeomType::Capsule => [s[0], s[0], s[1] + s[0]],
                    GeomType::Cylinder => [s[0], s[0], s[1]],
                    _ => s,
                };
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
    let p4 = |x: f64| x * x * x * x;
    let proj_denom = p4(size[1] * size[2]) * p2(lin[0])
        + p4(size[2] * size[0]) * p2(lin[1])
        + p4(size[0] * size[1]) * p2(lin[2]);
    let proj_num = p2(size[1] * size[2] * lin[0])
        + p2(size[2] * size[0] * lin[1])
        + p2(size[0] * size[1] * lin[2]);
    let aproj = PI * (proj_denom / proj_num.max(MINVAL)).sqrt();
    let nrm = [
        p2(size[1] * size[2]) * lin[0],
        p2(size[2] * size[0]) * lin[1],
        p2(size[0] * size[1]) * lin[2],
    ];
    let cos_alpha = proj_num / (norm(lin) * proj_denom).max(MINVAL);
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
    let drag_lin =
        beta * lin_visc_force + rho * norm(lin) * (aproj * blunt + slender * (amax - aproj));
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
        return;
    }
    // The controls each actuator reads: now, or `delay` ago.
    let mut ctrl: Vec<f64> = d.ctrl.clone();
    for (i, a) in m.actuators.iter().enumerate() {
        if let Some(c) = d.delayed_ctrl(m, i) {
            ctrl[a.ctrladr] = c;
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
            Dyn::Integrator => d.act_dot[last] = ctrl[u],
            Dyn::Filter(tau) | Dyn::FilterExact(tau) => {
                d.act_dot[last] = (ctrl[u] - d.act[last]) / tau.max(MINVAL);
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
                    let imax = dynprm[0];
                    if imax > 0.0 {
                        let z = d.act[adr];
                        if z >= imax {
                            err = err.min(0.0);
                        } else if z <= -imax {
                            err = err.max(0.0);
                        }
                    }
                    d.act_dot[adr] = err;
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
                    let prev = d.act[adr];
                    let step = slew * h;
                    let eff = ctrl[u].clamp(prev - step, prev + step);
                    d.act_dot[adr] = (eff - prev) / h;
                    ctrl[u] = eff;
                    adr += 1;
                }
                let mut x_i = 0.0;
                if ki > 0.0 {
                    x_i = d.act[adr];
                    let imax = dynprm[8];
                    let mut rate = ctrl[u];
                    if gainprm[8] as i32 == 1 {
                        rate = ctrl[u] - d.actuator_length[o];
                    }
                    if imax > 0.0 {
                        if x_i >= imax {
                            rate = rate.min(0.0);
                        } else if x_i <= -imax {
                            rate = rate.max(0.0);
                        }
                    }
                    d.act_dot[adr] = rate;
                    adr += 1;
                }
                let volt = dcmotor_voltage(ctrl[u], d.actuator_length[o], velocity, x_i, &gainprm);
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
            Gain::DcMotor(g) => {
                let Dyn::DcMotor(dynprm) = a.dynamics else {
                    unreachable!()
                };
                let slots = dcmotor_slots(&dynprm, &g);
                let mut r = g[0];
                if let (Some(t), Some(first)) = (slots.temperature, a.actadr) {
                    let temp = d.act[first + t];
                    r *= 1.0 + g[2] * (temp + dynprm[4] - g[3]);
                }
                let gain = if dynprm[0] > 0.0 {
                    g[1]
                } else {
                    g[1] / r.max(MINVAL)
                };
                if g[8] as i32 > 0 {
                    let x_i = match (slots.integral, a.actadr) {
                        (Some(s), Some(first)) => d.act[first + s],
                        _ => 0.0,
                    };
                    ctrl[u] = dcmotor_voltage(ctrl[u], len, vel, x_i, &g);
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
            let mut k = u;
            let mut take = |bit: u8| {
                if a.ctrlspec & bit != 0 {
                    k += 1;
                    ctrl[k - 1]
                } else {
                    0.0
                }
            };
            let (mut qref, vref, ff) = (take(1), take(2), take(4));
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
            let mut input = ctrl[u];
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

/// The voltage a DC motor's controller puts out (`dcmotorVoltage`).
fn dcmotor_voltage(ctrl: f64, length: f64, velocity: f64, x_i: f64, g: &[f64; 10]) -> f64 {
    let mode = g[8] as i32;
    let vmax = g[7];
    let mut v = if mode > 0 {
        let (kp, ki, kd) = (g[4], g[5], g[6]);
        if mode == 1 {
            kp * (ctrl - length) + ki * x_i - kd * velocity
        } else {
            kp * (ctrl - velocity) + ki * (x_i - length)
        }
    } else {
        ctrl
    };
    if vmax > 0.0 {
        v = v.clamp(-vmax, vmax);
    }
    v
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
        && matches!(a.dynamics, Dyn::None | Dyn::Integrator);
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

/// The unconstrained acceleration (`mj_fwdAcceleration`).
pub fn fwd_acceleration(m: &Model, d: &mut Data) {
    let nv = m.nv;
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
    // With the implicit flex metric: `(M + K)·a = f + c`.
    if d.efm.is_some() {
        let c = d.efm.as_ref().unwrap().c.clone();
        let f: Vec<f64> = (0..nv).map(|i| d.qfrc_smooth[i] + c[i]).collect();
        d.qacc_smooth = super::efm::solve(m, d, &f);
        return;
    }
    let mut x = d.qfrc_smooth.clone();
    smooth::solve_m(m, d, &mut x);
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
    solver::fwd_constraint(m, d);
    if m.opt.sensor {
        sensor::sensor_acc(m, d);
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
fn advance(m: &Model, d: &mut Data, act_dot: &[f64], qacc: &[f64], qvel: Option<&[f64]>) {
    if m.nhistory > 0 {
        super::history::advance(m, d);
    }
    for (i, a) in m.actuators.iter().enumerate() {
        // A switched-off group's activations hold.
        let rate = |k: usize| if m.actuator_disabled(i) { 0.0 } else { act_dot[k] };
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
    // length.
    for (i, a) in m.actuators.iter().enumerate() {
        if a.dynamics != Dyn::Integrator {
            continue;
        }
        let period = wrap_period(m, i);
        if period > 0.0
            && let Some(first) = a.actadr
        {
            let k = first + a.actnum - 1;
            d.act[k] = wrap_setpoint(d.act[k], d.actuator_length[a.outadr], period);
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
        sleep::update(m, d, false);
    }
    let h = m.opt.timestep;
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
    d.time += h;
    d.qacc_warmstart = d.qacc.clone();
}

/// MuJoCo's semi-implicit Euler: velocities first, with joint damping
/// implicit when there is any (`mj_Euler`).
fn euler(m: &Model, d: &mut Data) {
    let nv = m.nv;
    let damped = m.opt.eulerdamp
        && m.opt.damper
        && (m
            .dofs
            .iter()
            .any(|f| f.damping > 0.0 || f.damping_poly != [0.0; 2])
            || m.actuators.iter().any(|a| matches!(a.trn, Trn::Joint(_) | Trn::JointInParent(_))));
    let qacc = if !damped {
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
    advance(m, d, &act_dot, &qacc, None);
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

/// The fluid forces' velocity derivative, MuJoCo's analytic one
/// (`mjd_inertiaBoxFluid`, `mjd_ellipsoidFluid`).
fn fluid_derivative(m: &Model, d: &Data, qderiv: &mut [f64]) {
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
        if body.mass < MINVAL {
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
            let mut b = [0.0; 36];
            if o.viscosity > 0.0 {
                let diam = (bx[0] + bx[1] + bx[2]) / 3.0;
                for k in 0..3 {
                    b[k * 7] += -PI * diam * diam * diam * o.viscosity;
                    b[(3 + k) * 7] += -3.0 * PI * diam * o.viscosity;
                }
            }
            if o.density > 0.0 {
                let p4 = |x: f64| x * x * x * x;
                b[0] += -o.density * bx[0] * (p4(bx[1]) + p4(bx[2])) * 2.0 * lvel[0].abs() / 64.0;
                b[7] += -o.density * bx[1] * (p4(bx[0]) + p4(bx[2])) * 2.0 * lvel[1].abs() / 64.0;
                b[14] += -o.density * bx[2] * (p4(bx[0]) + p4(bx[1])) * 2.0 * lvel[2].abs() / 64.0;
                b[21] += -0.5 * o.density * bx[1] * bx[2] * 2.0 * lvel[3].abs();
                b[28] += -0.5 * o.density * bx[0] * bx[2] * 2.0 * lvel[4].abs();
                b[35] += -0.5 * o.density * bx[0] * bx[1] * 2.0 * lvel[5].abs();
            }
            add_jtbj(nv, &j, &b, qderiv);
            continue;
        }
        let free_body = body.jntnum == 1
            && m.joints[body.jntadr].ty == JointType::Free
            && m.bodies.iter().all(|c| c.parent != i);
        for g in ellipsoids {
            let geom = &m.geoms[g];
            let c = geom.fluid.unwrap();
            let s = geom.size;
            let size = match geom.ty {
                GeomType::Sphere => [s[0]; 3],
                GeomType::Capsule => [s[0], s[0], s[1] + s[0]],
                GeomType::Cylinder => [s[0], s[0], s[1]],
                _ => s,
            };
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
            // Magnus.
            let volume = 4.0 / 3.0 * PI * size[0] * size[1] * size[2];
            let mc = magnus * rho * volume;
            let (da, db) = d_cross(
                scl([lvel[0], lvel[1], lvel[2]], mc),
                scl([lvel[3], lvel[4], lvel[5]], mc),
            );
            quadrant(&mut b, &da, 1, 0);
            quadrant(&mut b, &db, 1, 1);
            // Kutta lift.
            {
                let p2 = |v: f64| v * v;
                let (a, bb, cc) = (
                    p2(size[1] * size[2]),
                    p2(size[2] * size[0]),
                    p2(size[0] * size[1]),
                );
                let (aa, b2, c2) = (a * a, bb * bb, cc * cc);
                let (x, y, z) = (lvel[3], lvel[4], lvel[5]);
                let (xx, yy, zz, xy, yz, xz) = (x * x, y * y, z * z, x * y, y * z, x * z);
                let proj_denom = aa * xx + b2 * yy + c2 * zz;
                let proj_num = a * xx + bb * yy + cc * zz;
                let norm2 = xx + yy + zz;
                let df_denom =
                    PI * kutta * rho / (proj_denom * proj_num * norm2).sqrt().max(MINVAL);
                let dfx = yy * (a - bb) + zz * (a - cc);
                let dfy = xx * (bb - a) + zz * (bb - cc);
                let dfz = xx * (cc - a) + yy * (cc - bb);
                let proj_term = proj_num / proj_denom.max(MINVAL);
                let cos_term = proj_num / norm2.max(MINVAL);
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
                    *v *= 2.0 * proj_num;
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
                dm[0] -= dfx * proj_num;
                dm[4] -= dfy * proj_num;
                dm[8] -= dfz * proj_num;
                for v in dm.iter_mut() {
                    *v *= df_denom;
                }
                quadrant(&mut b, &dm, 1, 1);
            }
            // Viscous drag.
            {
                let dmax = size[0].max(size[1]).max(size[2]);
                let dmin = size[0].min(size[1]).min(size[2]);
                let dmid = size[0] + size[1] + size[2] - dmax - dmin;
                let eq_d = 2.0 / 3.0 * (size[0] + size[1] + size[2]);
                let amax = PI * dmax * dmid;
                let p2 = |v: f64| v * v;
                let (a, bb, cc) = (
                    p2(size[1] * size[2]),
                    p2(size[2] * size[0]),
                    p2(size[0] * size[1]),
                );
                let (aa, b2, c2) = (a * a, bb * bb, cc * cc);
                let (x, y, z) = (lvel[3], lvel[4], lvel[5]);
                let (xx, yy, zz, xy, yz, xz) = (x * x, y * y, z * z, x * y, y * z, x * z);
                let proj_denom = aa * xx + b2 * yy + c2 * zz;
                let proj_num = a * xx + bb * yy + cc * zz;
                let da_coef = PI
                    / (proj_num * proj_num * proj_num * proj_denom)
                        .sqrt()
                        .max(MINVAL);
                let aproj = PI * (proj_denom / proj_num.max(MINVAL)).sqrt();
                let nrm = (xx + yy + zz).sqrt();
                let inv = 1.0 / nrm.max(MINVAL);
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
                    *v *= -quad * inv;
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
                quadrant(&mut b, &dm, 1, 1);
            }
            // Viscous torque.
            {
                let dmax = size[0].max(size[1]).max(size[2]);
                let dmin = size[0].min(size[1]).min(size[2]);
                let dmid = size[0] + size[1] + size[2] - dmax - dmin;
                let eq_d = 2.0 / 3.0 * (size[0] + size[1] + size[2]);
                let lin_torq = PI * eq_d * eq_d * eq_d;
                let p4 = |v: f64| v * v * v * v;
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
                quadrant(&mut b, &dm, 0, 0);
            }
            // Added mass.
            {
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
            if m.opt.integrator == Integrator::ImplicitFast && !free_body {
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

/// MuJoCo's implicit integrators (`mj_implicitSkip`): `(M − h·∂f/∂v)
/// qacc = f` with MuJoCo's analytic `∂f/∂v` (`mjd_smooth_vel`).
/// `implicit` adds the bias forces' derivative and solves by sparse LU;
/// `implicitfast` drops it, factors the symmetric part as M is factored,
/// and solves each free body's 6×6 block, with its bias derivative, on
/// its own.
fn implicit(m: &Model, d: &mut Data) {
    // The implicit flex metric: the constraint solver's acceleration already
    // carries the implicit flex force (`mj_implicitSkip`'s `flexcg`).
    if super::efm::flex_cg(m) {
        let qacc = d.qacc.clone();
        let act_dot = d.act_dot.clone();
        advance(m, d, &act_dot, &qacc, None);
        return;
    }
    let nv = m.nv;
    let h = m.opt.timestep;
    let mut qderiv = vec![0.0; nv * nv];
    // Actuators (`mjd_actuator_vel`).
    if m.opt.actuation {
        for (ai, a) in m.actuators.iter().enumerate() {
            if m.actuator_disabled(ai) {
                continue;
            }
            let o = a.outadr;
            if let Some([lo, hi]) = a.forcerange {
                if matches!(a.gain, Gain::So3(_)) {
                    let f = [
                        d.actuator_force[o],
                        d.actuator_force[o + 1],
                        d.actuator_force[o + 2],
                    ];
                    if norm(f) >= hi {
                        continue;
                    }
                } else {
                    let f = d.actuator_force[o];
                    if f <= lo || f >= hi {
                        continue;
                    }
                }
            }
            // A transmission spanning several branches is outside
            // qDeriv's sparsity: left out, integrated explicitly.
            if !derivative::actuator_is_single_chain(m, d, ai) {
                continue;
            }
            let mut bias_vel = 0.0;
            if let Bias::Affine(p) | Bias::So3(p) = a.bias {
                bias_vel = p[2];
            }
            // A DC motor: back-EMF, its controller's damping, LuGre's.
            if let (Bias::DcMotor(_), Dyn::DcMotor(dynprm), Gain::DcMotor(g)) =
                (a.bias, a.dynamics, a.gain)
            {
                let (r, k, te) = (g[0].max(MINVAL), g[1], dynprm[0]);
                if te <= 0.0 {
                    bias_vel -= k * k / r;
                }
                let dvdw = match g[8] as i32 {
                    1 => -g[6],
                    2 => -g[4],
                    _ => 0.0,
                };
                if te > 0.0 {
                    let s = 1.0 - (-m.opt.timestep / te).exp();
                    bias_vel += k * (dvdw - k) * s / r;
                } else if dvdw != 0.0 {
                    bias_vel += k * dvdw / r;
                }
                if dynprm[6] > 0.0 {
                    bias_vel -= dynprm[6];
                }
            }
            let gain_vel = match a.gain {
                Gain::Affine(p) => p[2],
                _ => 0.0,
            };
            if gain_vel != 0.0 {
                let input = match a.actadr {
                    Some(k) => d.act[k + a.actnum - 1],
                    None => d.ctrl[a.ctrladr],
                };
                bias_vel += gain_vel * input;
            }
            if bias_vel != 0.0 {
                for r in o..o + a.outnum {
                    let row = d.actuator_moment[r * nv..(r + 1) * nv].to_vec();
                    derivative::add_jtbj_row(m, &row, bias_vel, &mut qderiv);
                }
            }
        }
    }
    // Passive forces (`mjd_passive_vel`): fluid, then dampers.
    if m.opt.spring || m.opt.damper {
        fluid_derivative(m, d, &mut qderiv);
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
                let b = -x_poly_force(ten.damping, ten.damping_poly, d.ten_velocity[t], true);
                if b != 0.0 {
                    let row = d.ten_j[t * nv..(t + 1) * nv].to_vec();
                    derivative::add_jtbj_row(m, &row, b, &mut qderiv);
                }
            }
        }
    }
    let f: Vec<f64> = (0..nv)
        .map(|i| d.qfrc_smooth[i] + d.qfrc_constraint[i])
        .collect();
    let qacc = if m.opt.integrator == Integrator::Implicit {
        derivative::rne_vel(m, d, &mut qderiv);
        // qLU = M (both triangles) − h·qDeriv, on qDeriv's sparsity.
        let mut lu = vec![0.0; nv * nv];
        for i in 0..nv {
            for &c in &m.dof_d_rows[i] {
                lu[i * nv + c] = d.m[i * nv + c] + qderiv[i * nv + c] * -h;
            }
        }
        derivative::factor_lu_sparse(&mut lu, &m.dof_d_rows);
        derivative::solve_lu_sparse(&lu, &m.dof_d_rows, &f)
    } else {
        // qH = M − h·qDeriv on M's sparsity; free bodies' rows left M.
        let mut qh = d.m.clone();
        for i in 0..nv {
            for c in m.dof_ancestors[i].iter().copied().chain([i]) {
                qh[i * nv + c] = d.m[i * nv + c] + qderiv[i * nv + c] * -h;
            }
        }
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
    advance(m, d, &act_dot, &qacc, None);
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
        forward_skip_sensor(m, d);
        x_vel.push(d.qvel.clone());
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
    d.qpos = qpos0;
    d.qvel = qvel0;
    d.act = act0;
    d.time = time0;
    advance(m, d, &dx_act, &dx_acc, Some(&dx_vel));
}

fn forward_skip_sensor(m: &Model, d: &mut Data) {
    fwd_position(m, d);
    fwd_velocity(m, d);
    fwd_actuation(m, d);
    fwd_acceleration(m, d);
    solver::fwd_constraint(m, d);
}

/// One step (`mj_step`).
pub fn step(m: &Model, d: &mut Data) {
    super::api::check_pos_vel(m, d);
    forward(m, d);
    super::api::check_acc(m, d);
    match m.opt.integrator {
        Integrator::Euler => euler(m, d),
        Integrator::RK4 => runge_kutta(m, d),
        Integrator::Implicit | Integrator::ImplicitFast => implicit(m, d),
    }
}

/// The first half of a step (`mj_step1`): everything that depends on
/// position and velocity, so controls can be set from it before
/// [`step2`].
pub fn step1(m: &Model, d: &mut Data) {
    stage_pos(m, d);
    stage_vel(m, d);
}

/// The second half of a step (`mj_step2`): actuation, acceleration,
/// constraints, then the integrator — Euler in place of RK4, which needs
/// the whole step.
pub fn step2(m: &Model, d: &mut Data) {
    fwd_actuation(m, d);
    fwd_acceleration(m, d);
    solver::fwd_constraint(m, d);
    if m.opt.sensor {
        sensor::sensor_acc(m, d);
    }
    match m.opt.integrator {
        Integrator::Euler | Integrator::RK4 => euler(m, d),
        Integrator::Implicit | Integrator::ImplicitFast => implicit(m, d),
    }
}

/// Inverse dynamics (`mj_inverse`): the generalized force that produces
/// the current `qacc` from the current state, in `qfrc_inverse`, with the
/// constraint forces that `qacc` implies. With `invdiscrete` on, `qacc`
/// is read as the discrete-time acceleration of an Euler step.
pub fn inverse(m: &Model, d: &mut Data) {
    let nv = m.nv;
    stage_pos(m, d);
    stage_vel(m, d);
    let saved = m.opt.invdiscrete.then(|| d.qacc.clone());
    if m.opt.invdiscrete {
        discrete_acc(m, d);
    }
    inv_constraint(m, d);
    if m.opt.sensor {
        sensor::sensor_acc(m, d);
    }
    let mut ma = smooth::mul_m(m, d, &d.qacc);
    // The implicit flex metric: forward solved `(M + K)·a = f + c + Jᵀλ`.
    if d.efm.is_some() {
        let qacc = d.qacc.clone();
        super::efm::mul_add(m, d, &mut ma, &qacc);
        let c = &d.efm.as_ref().unwrap().c;
        for i in 0..nv {
            ma[i] -= c[i];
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
    if d.efc_pos.is_empty() {
        d.qfrc_constraint = vec![0.0; nv];
        return;
    }
    let ja = constraint::mul_jac(d, nv, &d.qacc);
    let jar: Vec<f64> = (0..ja.len()).map(|i| ja[i] - d.efc_aref[i]).collect();
    constraint::update(d, &jar, false);
    d.qfrc_constraint = constraint::mul_jac_t(d, nv, &d.efc_force);
}

/// The continuous-time acceleration an Euler step's discrete one stands
/// for (`mj_discreteAcc`): `qacc ← M⁻¹ (M + h·B) qacc` with joint damping.
fn discrete_acc(m: &Model, d: &mut Data) {
    let nv = m.nv;
    let damped = m.opt.eulerdamp
        && m.opt.damper
        && (m
            .dofs
            .iter()
            .any(|f| f.damping > 0.0 || f.damping_poly != [0.0; 2])
            || m.actuators.iter().any(|a| matches!(a.trn, Trn::Joint(_) | Trn::JointInParent(_))));
    if !matches!(m.opt.integrator, Integrator::Euler) || !damped {
        return;
    }
    let mut qfrc = smooth::mul_m(m, d, &d.qacc);
    for i in 0..nv {
        let dof = &m.dofs[i];
        qfrc[i] += m.opt.timestep
            * x_poly_force(dof.damping, dof.damping_poly, d.qvel[i], true)
            * d.qacc[i];
    }
    smooth::solve_m(m, d, &mut qfrc);
    d.qacc = qfrc;
}

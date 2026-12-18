//! What MuJoCo's `mj_setConst` works out at the model's pose: the mean
//! inertia the solver scales by, the inverse weights constraint softness
//! is measured against, tendon and actuator rest lengths, actuators'
//! `acc0`, equality anchors, and spring rest lengths at `qpos_spring`.

use super::math::*;
use super::model::*;
use super::{smooth, Data};

pub fn set_const(m: &mut Model) {
    let nv = m.nv;
    let mut d = Data::new_plain(m);
    d.qpos = m.qpos0.clone();
    smooth::kinematics(m, &mut d);
    smooth::com_pos(m, &mut d);
    smooth::camlight(m, &mut d, true);
    // Cameras' offsets from their bodies and targets, and their frames,
    // at the reference pose.
    for i in 0..m.cameras.len() {
        let (id, id1) = (m.cameras[i].body, m.cameras[i].target);
        let c = &mut m.cameras[i];
        c.pos0 = sub(d.cam_xpos[i], d.xpos[id]);
        c.poscom0 = sub(d.cam_xpos[i], d.subtree_com[id1.unwrap_or(id)]);
        c.mat0 = d.cam_xmat[i];
    }
    // Flexes: their elements, edges and elasticity from the model's pose.
    super::flex::finish(m, &d);
    d.flexvert_xpos = m
        .flexes
        .iter()
        .map(|f| vec![[0.0; 3]; f.vertbody.len()])
        .collect();
    d.flexedge_length = m.flexes.iter().map(|f| vec![0.0; f.edges.len()]).collect();
    d.flexedge_velocity = d.flexedge_length.clone();
    d.flexedge_j = m
        .flexes
        .iter()
        .map(|f| vec![0.0; f.edges.len() * nv])
        .collect();
    // `mj_setM0`: each dof's diagonal at `qpos0`, which simple bodies keep.
    {
        let nb = m.bodies.len();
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
        m.dof_m0 = (0..nv)
            .map(|i| {
                let buf = mul_inert_vec(&crb[m.dofs[i].body], &d.cdof[i]);
                m.dofs[i].armature + mj_dot(&d.cdof[i], &buf, 6)
            })
            .collect();
    }
    smooth::tendon(m, &mut d);
    smooth::make_m(m, &mut d);
    smooth::transmission(m, &mut d);

    // Body sizes (`mj_setStatistic`), each rotational dof's length scale.
    let nb = m.bodies.len();
    let mut size = vec![0.0f64; nb];
    for (jid, j) in m.joints.iter().enumerate() {
        let mut id = j.body;
        size[id] = size[id].max(norm(sub(d.xipos[id], d.xanchor[jid])));
        id = m.bodies[id].parent;
        size[id] = size[id].max(norm(sub(d.xipos[id], d.xanchor[jid])));
    }
    size[0] = 0.0;
    for (g, geom) in m.geoms.iter().enumerate() {
        let i = geom.body;
        if i > 0 && geom.rbound > 0.0 {
            size[i] = size[i].max(geom.rbound + norm(sub(d.xipos[i], d.geom_xpos[g])));
        }
    }
    for s in size.iter_mut().skip(1) {
        *s = s.max(1e-5);
    }
    m.dof_length = (0..nv)
        .map(|i| {
            let j = &m.joints[m.dofs[i].jnt];
            let rot = match j.ty {
                JointType::Ball | JointType::Hinge => true,
                JointType::Free => i - j.dofadr >= 3,
                JointType::Slide => false,
            };
            if rot {
                size[m.dofs[i].body]
            } else {
                1.0
            }
        })
        .collect();

    if nv > 0 {
        m.meaninertia = (0..nv).map(|i| d.m[i * nv + i]).sum::<f64>() / nv as f64;
    }
    let (qld, qdi, mrows) = (d.qld.clone(), d.qld_diaginv.clone(), d.m_rows.clone());
    // `J M⁻¹ Jᵀ` for one row, `mju_dot` summing (`mj_setConst`).
    let minv_dot = |row: &[f64]| -> f64 {
        let mut x = row.to_vec();
        solve_ld(&qld, &qdi, &mrows, &mut x);
        mj_dot(row, &x, nv)
    };
    let minv_rows = |rows: &[f64], n: usize| -> Vec<f64> {
        // A = J M⁻¹ Jᵀ for `n` rows of J.
        let mut x = vec![0.0; n * nv];
        for r in 0..n {
            let mut v = rows[r * nv..(r + 1) * nv].to_vec();
            solve_ld(&qld, &qdi, &mrows, &mut v);
            x[r * nv..(r + 1) * nv].copy_from_slice(&v);
        }
        let mut a = vec![0.0; n * n];
        for r in 0..n {
            for c in 0..n {
                a[r * n + c] = (0..nv).map(|k| rows[r * nv + k] * x[c * nv + k]).sum();
            }
        }
        a
    };
    for i in 1..m.bodies.len() {
        if m.bodies[m.bodies[i].weldid].dofnum == 0 || nv == 0 {
            m.bodies[i].invweight0 = [0.0; 2];
            continue;
        }
        // A body moved by slides alone: its mass, no rotation.
        if m.body_simple[i] == 2 {
            m.bodies[i].invweight0 = [1.0 / m.bodies[i].mass.max(MINVAL), 0.0];
            continue;
        }
        let (jp, jr) = smooth::jac(m, &d, d.xipos[i], i);
        let mut rows = jp;
        rows.extend(jr);
        let a = minv_rows(&rows, 6);
        m.bodies[i].invweight0 = [(a[0] + a[7] + a[14]) / 3.0, (a[21] + a[28] + a[35]) / 3.0];
    }
    for j in 0..m.joints.len() {
        let (ty, id) = (m.joints[j].ty, m.joints[j].dofadr);
        let n = ty.nv();
        let mut rows = vec![0.0; n * nv];
        for k in 0..n {
            rows[k * nv + id + k] = 1.0;
        }
        let a = minv_rows(&rows, n);
        match n {
            6 => {
                let t = (a[0] + a[7] + a[14]) / 3.0;
                let r = (a[21] + a[28] + a[35]) / 3.0;
                for k in 0..3 {
                    m.dofs[id + k].invweight0 = t;
                    m.dofs[id + 3 + k].invweight0 = r;
                }
            }
            3 => {
                let r = (a[0] + a[4] + a[8]) / 3.0;
                for k in 0..3 {
                    m.dofs[id + k].invweight0 = r;
                }
            }
            _ => m.dofs[id].invweight0 = a[0],
        }
    }
    // Flexes: rest lengths and edge weights.
    super::flex::kinematics(m, &mut d);
    super::flex::set_const(m, &d, &minv_dot);
    super::efm::set_const(m, &d);
    for t in 0..m.tendons.len() {
        m.tendons[t].length0 = d.ten_length[t];
        if nv > 0 {
            let row = d.ten_j[t * nv..(t + 1) * nv].to_vec();
            m.tendons[t].invweight0 = minv_dot(&row);
        }
    }
    // Per output: rest length, and the acceleration a unit force gives.
    for a in 0..m.actuators.len() {
        let (o, n) = (m.actuators[a].outadr, m.actuators[a].outnum);
        for r in 0..n {
            m.actuators[a].length0s[r] = d.actuator_length[o + r];
            if nv > 0 {
                let mut x = d.actuator_moment[(o + r) * nv..(o + r + 1) * nv].to_vec();
                smooth::solve_m(m, &d, &mut x);
                m.actuators[a].acc0s[r] = x.iter().map(|v| v * v).sum::<f64>().sqrt();
            }
        }
        m.actuators[a].length0 = m.actuators[a].length0s[0];
        m.actuators[a].acc0 = m.actuators[a].acc0s[0];
    }
    // `dampratio`: a positive `biasprm[2]` on a position-like servo is a
    // ratio of critical damping against the inertia its transmission
    // reflects (`dof_M0` over the moment squared).
    for a in 0..m.actuators.len() {
        let act = &m.actuators[a];
        let pid = matches!(act.gain, Gain::Pid(_));
        let (Bias::Affine(mut b) | Bias::So3(mut b)) = act.bias else {
            continue;
        };
        let servo = matches!(act.gain, Gain::Fixed(g) | Gain::So3(g) if g == -b[1]);
        if (!pid && !servo) || b[2] <= 0.0 {
            continue;
        }
        let mut mass = 0.0;
        let o = act.outadr;
        for k in 0..nv {
            let trn = d.actuator_moment[o * nv + k].abs();
            let trn2 = trn * trn;
            if trn2 > MINVAL {
                mass += m.dof_m0[k] / trn2;
            }
        }
        let kp = match act.gain {
            Gain::Fixed(g) | Gain::So3(g) => g,
            _ => -b[1],
        };
        b[2] = -(b[2] * 2.0 * (kp * mass).sqrt());
        m.actuators[a].bias = match act.bias {
            Bias::So3(_) => Bias::So3(b),
            _ => Bias::Affine(b),
        };
    }
    for e in m.equalities.iter_mut() {
        if e.sites {
            continue;
        }
        let (b1, b2) = (e.obj1, e.obj2.unwrap_or(0));
        match e.ty {
            EqType::Connect => {
                let a = [e.data[0], e.data[1], e.data[2]];
                let p = add(mat_vec(&d.xmat[b1], a), d.xpos[b1]);
                let l = mat_t_vec(&d.xmat[b2], sub(p, d.xpos[b2]));
                e.data[3..6].copy_from_slice(&l);
            }
            EqType::Weld => {
                let a = [e.data[0], e.data[1], e.data[2]];
                let p = add(mat_vec(&d.xmat[b2], a), d.xpos[b2]);
                let l = mat_t_vec(&d.xmat[b1], sub(p, d.xpos[b1]));
                e.data[3..6].copy_from_slice(&l);
                let q = quat_mul(quat_neg(d.xquat[b1]), d.xquat[b2]);
                e.data[6..10].copy_from_slice(&q);
            }
            _ => {}
        }
    }
    // Cables: stiffness from each body's first geom, rest curvature and
    // spacing from the model's pose (the plugin's `Cable::Cable`).
    for c in 0..m.cables.len() {
        let bodies = m.cables[c].bodies.clone();
        let (g_mod, e_mod, flat) = (m.cables[c].twist, m.cables[c].bend, m.cables[c].flat);
        let mut stiffness = Vec::new();
        let mut omega0 = Vec::new();
        for (k, &b) in bodies.iter().enumerate() {
            let body = &m.bodies[b];
            let has_prev = k > 0;
            if has_prev && !flat {
                let j = &m.joints[body.jntadr + body.jntnum - 1];
                let qadr = j.qposadr;
                let q = [
                    m.qpos0[qadr],
                    m.qpos0[qadr + 1],
                    m.qpos0[qadr + 2],
                    m.qpos0[qadr + 3],
                ];
                omega0.push(sub_quat(body.quat, q));
            } else {
                omega0.push([0.0; 3]);
            }
            let geom = m.geoms.iter().find(|g| g.body == b);
            let (jj, iy, iz) = match geom {
                Some(g) if matches!(g.ty, GeomType::Cylinder | GeomType::Capsule) => {
                    let r4 = g.size[0].powi(4);
                    (
                        std::f64::consts::PI * r4 / 2.0,
                        std::f64::consts::PI * r4 / 4.0,
                        std::f64::consts::PI * r4 / 4.0,
                    )
                }
                Some(g) if g.ty == GeomType::Box => {
                    let (h, w) = (g.size[1], g.size[2]);
                    let (a, bb) = (h.max(w), h.min(w));
                    (
                        a * bb.powi(3)
                            * (16.0 / 3.0 - 3.36 * bb / a * (1.0 - bb.powi(4) / a.powi(4) / 12.0)),
                        (2.0 * w).powi(3) * 2.0 * h / 12.0,
                        (2.0 * h).powi(3) * 2.0 * w / 12.0,
                    )
                }
                _ => (0.0, 0.0, 0.0),
            };
            let spacing = if has_prev {
                norm(sub(d.xpos[b], d.xpos[bodies[k - 1]]))
            } else {
                0.0
            };
            stiffness.push([jj * g_mod, iy * e_mod, iz * e_mod, spacing]);
        }
        m.cables[c].stiffness = stiffness;
        m.cables[c].omega0 = omega0;
    }
    // Tendon springs with no rest length rest where they are at qpos_spring.
    if m.tendons.iter().any(|t| t.lengthspring[0] < 0.0) {
        let mut ds = Data::new(m);
        ds.qpos = m.qpos_spring.clone();
        smooth::kinematics(m, &mut ds);
        smooth::com_pos(m, &mut ds);
        smooth::tendon(m, &mut ds);
        for t in 0..m.tendons.len() {
            if m.tendons[t].lengthspring[0] < 0.0 {
                m.tendons[t].lengthspring = [ds.ten_length[t]; 2];
            }
        }
    }
}

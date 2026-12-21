//! What MuJoCo's `mj_setConst` works out at the model's pose: the mean
//! inertia the solver scales by, the inverse weights constraint softness
//! is measured against, tendon and actuator rest lengths, actuators'
//! `acc0`, equality anchors, and spring rest lengths at `qpos_spring`.

use super::math::*;
use super::model::*;
use super::{smooth, Data};

/// The tolerance of frame comparison (`kSameFrameEps`).
const SAME_FRAME_EPS: f64 = 1e-6;

/// `mjtSameFrame`.
pub const SAMEFRAME_NONE: u8 = 0;
pub const SAMEFRAME_BODY: u8 = 1;
pub const SAMEFRAME_INERTIA: u8 = 2;
pub const SAMEFRAME_BODYROT: u8 = 3;
pub const SAMEFRAME_INERTIAROT: u8 = 4;

fn is_null_vec3(v: V3) -> bool {
    v[0].abs() < SAME_FRAME_EPS && v[1].abs() < SAME_FRAME_EPS && v[2].abs() < SAME_FRAME_EPS
}

/// Near the identity, either cover.
fn is_null_quat(q: Q4) -> bool {
    let plus = (q[0] - 1.0).abs() < SAME_FRAME_EPS
        && q[1].abs() < SAME_FRAME_EPS
        && q[2].abs() < SAME_FRAME_EPS
        && q[3].abs() < SAME_FRAME_EPS;
    let minus = (q[0] + 1.0).abs() < SAME_FRAME_EPS
        && q[1].abs() < SAME_FRAME_EPS
        && q[2].abs() < SAME_FRAME_EPS
        && q[3].abs() < SAME_FRAME_EPS;
    plus || minus
}

/// Near equal, either cover.
fn is_same_quat(q1: Q4, q2: Q4) -> bool {
    let plus = (0..4).all(|k| (q1[k] - q2[k]).abs() < SAME_FRAME_EPS);
    let minus = (0..4).all(|k| (q1[k] + q2[k]).abs() < SAME_FRAME_EPS);
    plus || minus
}

fn is_same_vec3(v1: V3, v2: V3) -> bool {
    (0..3).all(|k| (v1[k] - v2[k]).abs() < SAME_FRAME_EPS)
}

/// A geom's or site's frame against its body's and the body's inertial
/// frame (`childSameframe`).
fn child_sameframe(pos: V3, quat: Q4, ipos: V3, iquat: Q4) -> u8 {
    if is_null_vec3(pos) && is_null_quat(quat) {
        SAMEFRAME_BODY
    } else if is_null_quat(quat) {
        SAMEFRAME_BODYROT
    } else if is_same_vec3(pos, ipos) && is_same_quat(quat, iquat) {
        SAMEFRAME_INERTIA
    } else if is_same_quat(quat, iquat) {
        SAMEFRAME_INERTIAROT
    } else {
        SAMEFRAME_NONE
    }
}

/// `setSameframe`: which inertial, geom and site frames coincide with
/// their body's (or its inertial) frame within `kSameFrameEps`.
fn set_sameframe(m: &mut Model) {
    m.body_sameframe = vec![SAMEFRAME_BODY; m.bodies.len()];
    for i in 1..m.bodies.len() {
        let b = &m.bodies[i];
        m.body_sameframe[i] = if is_null_vec3(b.ipos) && is_null_quat(b.iquat) {
            SAMEFRAME_BODY
        } else if is_null_quat(b.iquat) {
            SAMEFRAME_BODYROT
        } else {
            SAMEFRAME_NONE
        };
    }
    m.geom_sameframe = m
        .geoms
        .iter()
        .map(|g| {
            let b = &m.bodies[g.body];
            child_sameframe(g.pos, g.quat, b.ipos, b.iquat)
        })
        .collect();
    m.site_sameframe = m
        .sites
        .iter()
        .map(|s| {
            let b = &m.bodies[s.body];
            child_sameframe(s.pos, s.quat, b.ipos, b.iquat)
        })
        .collect();
}

/// The dofs a tendon's Jacobian has columns for, ascending: a fixed
/// tendon's joints, or the dofs of a spatial one's bodies below their
/// lowest common ancestor (`makeTendonSparse`).
fn tendon_cols(m: &Model, t: &Tendon) -> Vec<usize> {
    let mut cols: Vec<usize> = Vec::new();
    let bodies = || {
        t.wraps.iter().filter_map(|w| match *w {
            Wrap::Site(s) => Some(m.sites[s].body),
            Wrap::Geom { geom, .. } | Wrap::Spool { geom, .. } => Some(m.geoms[geom].body),
            Wrap::Joint { .. } | Wrap::Pulley(_) => None,
        })
    };
    if t.spatial {
        let lca = bodies()
            .reduce(|mut a, mut b| {
                while a != b {
                    if a > b {
                        a = m.bodies[a].parent;
                    } else {
                        b = m.bodies[b].parent;
                    }
                }
                a
            })
            .unwrap_or(0);
        for mut b in bodies() {
            while b > lca {
                let body = &m.bodies[b];
                cols.extend(body.dofadr..body.dofadr + body.dofnum);
                b = body.parent;
            }
        }
    } else {
        cols.extend(t.wraps.iter().filter_map(|w| match *w {
            Wrap::Joint { dof, .. } => Some(dof),
            _ => None,
        }));
    }
    cols.sort_unstable();
    cols.dedup();
    cols
}

pub fn set_const(m: &mut Model) {
    let nv = m.nv;
    set_sameframe(m);
    m.ten_cols = m.tendons.iter().map(|t| tendon_cols(m, t)).collect();
    let mut d = Data::new_plain(m);
    d.qpos = m.qpos0.clone();
    smooth::kinematics(m, &mut d);
    smooth::com_pos(m, &mut d);
    smooth::camlight(m, &mut d, true);
    super::tendon::set_spool0(m, &d);
    // Cameras' offsets from their bodies and targets, and their frames,
    // at the reference pose.
    for i in 0..m.cameras.len() {
        let (id, id1) = (m.cameras[i].body, m.cameras[i].target);
        let c = &mut m.cameras[i];
        c.pos0 = sub(d.cam_xpos[i], d.xpos[id]);
        c.poscom0 = sub(d.cam_xpos[i], d.subtree_com[id1.unwrap_or(id)]);
        c.mat0 = d.cam_xmat[i];
    }
    for i in 0..m.lights.len() {
        let (id, id1) = (m.lights[i].body, m.lights[i].target);
        let l = &mut m.lights[i];
        l.pos0 = sub(d.light_xpos[i], d.xpos[id]);
        l.poscom0 = sub(d.light_xpos[i], d.subtree_com[id1.unwrap_or(id)]);
        l.dir0 = d.light_xdir[i];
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
                a[r * n + c] = mj_dot(&rows[r * nv..(r + 1) * nv], &x[c * nv..(c + 1) * nv], nv);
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
        if m.body_simple[m.joints[j].body] == 2 {
            m.dofs[id].invweight0 = 1.0 / m.bodies[m.joints[j].body].mass.max(MINVAL);
            continue;
        }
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
    // A flex's bodies reach along its edges, or to its cage's other nodes.
    for f in &m.flexes {
        if f.order > 0 {
            for &b1 in &f.nodebody {
                for &b2 in &f.nodebody {
                    size[b1] = size[b1].max(norm(sub(d.xpos[b1], d.xpos[b2])));
                }
            }
            continue;
        }
        for (e, l) in f.edges.iter().zip(&f.edge_length0) {
            for v in e {
                let b = f.vertbody[*v];
                size[b] = size[b].max(*l);
            }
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
    super::efm::set_const(m);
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
                m.actuators[a].acc0s[r] = mj_dot(&x, &x, nv).sqrt();
            }
        }
        m.actuators[a].length0 = m.actuators[a].length0s[0];
        m.actuators[a].acc0 = m.actuators[a].acc0s[0];
    }
    // `dampratio` (`setDampRatio`): a positive `biasprm[2]` on a
    // position-like servo is a ratio of critical damping against the
    // inertia its transmission reflects, `1 / (J M⁻¹ Jᵀ)` averaged over
    // the actuator's force outputs.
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
        if nv > 0 {
            let (o, n) = (act.outadr, act.outnum);
            let mut w = 0.0;
            for r in 0..n {
                let moment = &d.actuator_moment[(o + r) * nv..(o + r + 1) * nv];
                let mut x = moment.to_vec();
                smooth::solve_m(m, &d, &mut x);
                w += mj_dot(moment, &x, nv);
            }
            w /= n as f64;
            if w > MINVAL {
                mass = 1.0 / w;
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
            EqType::Weld if e.data[11] != 0.0 => {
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

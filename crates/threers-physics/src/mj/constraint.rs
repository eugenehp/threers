//! MuJoCo's constraints (`engine_core_constraint.c`): rows for equalities,
//! dry friction, limits and contacts, each with its Jacobian, its softness
//! (impedance, `R`, `K`, `B`) and its reference acceleration.

use super::math::*;
use super::model::*;
use super::{smooth, Data};
use threers::loaders::robot::JacobianKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EfcType {
    Equality,
    FrictionDof,
    FrictionTendon,
    /// One frictional bend of a tendon; the id is the bend's.
    FrictionCapstan,
    LimitJoint,
    LimitTendon,
    ContactFrictionless,
    ContactPyramidal,
    ContactElliptic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EfcState {
    Satisfied,
    Quadratic,
    LinearNeg,
    LinearPos,
    Cone,
}

/// A contact, as MuJoCo's `mjContact` holds it.
#[derive(Debug, Clone)]
pub struct Contact {
    pub dist: f64,
    pub pos: V3,
    /// The normal (from the first geom to the second), then two tangents.
    pub frame: [f64; 9],
    pub includemargin: f64,
    pub friction: [f64; 5],
    pub solref: [f64; 2],
    pub solreffriction: [f64; 2],
    pub solimp: [f64; 5],
    pub mu: f64,
    pub dim: usize,
    pub geom: [usize; 2],
    /// The second surface's velocity over the first's, from the geoms'
    /// `surfacevel`: along the tangents, and about the normal.
    pub surfacevel: V3,
    pub exclude: u8,
    pub efc_address: Option<usize>,
    /// The adhesive pull along the normal: the contact stays in the
    /// constraints across the gap, normal-only there.
    pub adhesion: f64,
    /// A flex on a side (its geom is then `usize::MAX`), and the element or
    /// vertex there.
    pub flex: [Option<usize>; 2],
    pub elem: [Option<usize>; 2],
    pub vert: [Option<usize>; 2],
}

impl Contact {
    /// The body on each side, when each side is one body (a geom or a
    /// flex vertex).
    pub fn bodies(&self, m: &Model) -> Option<[usize; 2]> {
        let side = |k: usize| -> Option<usize> {
            if self.geom[k] != usize::MAX {
                return Some(m.geoms[self.geom[k]].body);
            }
            let f = &m.flexes[self.flex[k]?];
            if f.order > 0 {
                return None;
            }
            Some(f.vertbody[self.vert[k]?])
        };
        Some([side(0)?, side(1)?])
    }

    /// One body standing for a side (`contactBodyId`, `mj_flexBody`): a geom's
    /// or a flex vertex's own; for a flex element its first vertex's that
    /// can move, for an interpolated flex its first such node's.
    pub fn body(&self, m: &Model, side: usize) -> usize {
        if self.geom[side] != usize::MAX {
            return m.geoms[self.geom[side]].body;
        }
        let f = &m.flexes[self.flex[side].expect("a flex side")];
        let first = |bodies: &mut dyn Iterator<Item = usize>| {
            let all: Vec<usize> = bodies.collect();
            all.iter()
                .copied()
                .find(|&b| m.body_treeid[b].is_some())
                .unwrap_or(all[0])
        };
        if f.order > 0 {
            return first(&mut f.nodebody.iter().copied());
        }
        match (self.vert[side], self.elem[side]) {
            (Some(v), _) => f.vertbody[v],
            (None, e) => {
                let e = e.expect("a flex element") * (f.dim + 1);
                first(&mut f.elem[e..=e + f.dim].iter().map(|&v| f.vertbody[v]))
            }
        }
    }

    /// [`bodies`](Self::bodies), but none for a twisting rod's vertex,
    /// which turns with its element (`contactSingleBody`).
    pub fn single_bodies(&self, m: &Model) -> Option<[usize; 2]> {
        if (0..2).any(|k| self.flex[k].is_some_and(|fi| super::rod::has_twist(&m.flexes[fi]))) {
            return None;
        }
        self.bodies(m)
    }

    /// The bodies on one side and their weights: a geom's body or a flex
    /// vertex's at 1, an element's vertices by their barycentric weights
    /// at the contact point (`mj_contactBodyWeight`).
    pub fn side_weights(&self, m: &Model, d: &Data, side: usize) -> Vec<(usize, f64)> {
        if self.geom[side] != usize::MAX {
            return vec![(m.geoms[self.geom[side]].body, 1.0)];
        }
        let fi = self.flex[side].expect("a flex side");
        let f = &m.flexes[fi];
        if let Some(v) = self.vert[side] {
            if f.order > 0 {
                return super::flex::node_weights(f, &[(v, 1.0)]);
            }
            return vec![(f.vertbody[v], 1.0)];
        }
        let e = self.elem[side].expect("a flex element");
        let ev = &f.elem[(f.dim + 1) * e..(f.dim + 1) * (e + 1)];
        let xpos = &d.flexvert_xpos[fi];
        let other = if self.flex[1 - side] == Some(fi) {
            self.vert[1 - side]
        } else {
            None
        };
        // The element's vertices, the other side's own vertex left out,
        // weighted barycentrically at the element's point closest to the
        // contact (`mj_elemVertWeight`).
        let pts: Vec<[f64; 3]> = ev
            .iter()
            .filter(|&&v| Some(v) != other)
            .map(|&v| xpos[v])
            .collect();
        let w = super::collision::simplex_weights(self.pos, &pts);
        let out: Vec<(usize, f64)> = ev
            .iter()
            .filter(|&&v| Some(v) != other)
            .zip(&w)
            .map(|(&v, &w)| (f.vertbody[v], w))
            .collect();
        if f.order > 0 {
            // Vertices, not bodies: on to the nodes. (`out` holds vertex
            // bodies; redo it by vertex.)
            let mut verts = Vec::new();
            let mut k = 0;
            for &v in ev {
                if Some(v) == other {
                    continue;
                }
                verts.push((v, out[k].1));
                k += 1;
            }
            return super::flex::node_weights(f, &verts);
        }
        out
    }

    /// The contact point's Jacobian, second side minus first, translation
    /// and rotation (`mj_contactJacobian`): between single bodies, the
    /// dofs both share left out (`None` when nothing moves); otherwise the
    /// weighted sum over every body involved (`mj_jacSum`).
    pub fn jac_dif(&self, m: &Model, d: &Data) -> Option<(Vec<f64>, Vec<f64>)> {
        let nv = m.nv;
        if let Some([b1, b2]) = self.single_bodies(m) {
            let (j1p, j1r) = smooth::jac(m, d, self.pos, b1);
            let (j2p, j2r) = smooth::jac(m, d, self.pos, b2);
            let common = shared_dofs(m, b1, b2);
            let mut jdp = vec![0.0; 3 * nv];
            let mut jdr = vec![0.0; 3 * nv];
            for r in 0..3 {
                for k in 0..nv {
                    if common[k] {
                        continue;
                    }
                    jdp[r * nv + k] = j2p[r * nv + k] - j1p[r * nv + k];
                    jdr[r * nv + k] = j2r[r * nv + k] - j1r[r * nv + k];
                }
            }
            if jdp.iter().all(|x| *x == 0.0) && jdr.iter().all(|x| *x == 0.0) {
                return None;
            }
            return Some((jdp, jdr));
        }
        let mut bw = Vec::new();
        for (side, sign) in [(0, -1.0), (1, 1.0)] {
            for (b, w) in self.side_weights(m, d, side) {
                bw.push((b, sign * w));
            }
            bw.extend(
                super::rod::contact_bodies(m, self, side)
                    .into_iter()
                    .map(|b| (b, 0.0)),
            );
        }
        // Nothing to move one side over the other (`noDofs`).
        let root = |b: usize| {
            if m.body_treeid[b].is_some() {
                m.bodies[b].weldid
            } else {
                0
            }
        };
        if bw.iter().all(|&(b, _)| root(b) == root(bw[0].0)) {
            return None;
        }
        let (mut jdp, mut jdr) = smooth::jac(m, d, self.pos, bw[0].0);
        for x in jdp.iter_mut().chain(jdr.iter_mut()) {
            *x *= bw[0].1;
        }
        for &(b, w) in &bw[1..] {
            let (jp, jr) = smooth::jac(m, d, self.pos, b);
            for k in 0..3 * nv {
                jdp[k] += jp[k] * w;
                jdr[k] += jr[k] * w;
            }
        }
        for side in 0..2 {
            super::rod::contact_jac(m, d, self, side, &mut jdp, &mut jdr);
        }
        Some((jdp, jdr))
    }
}

/// The Jacobian's layout (`mj_isSparse`): as the model asks, or sparse
/// from 60 dofs on.
pub fn is_sparse(m: &Model) -> bool {
    match m.opt.jacobian {
        JacobianKind::Dense => false,
        JacobianKind::Sparse => true,
        JacobianKind::Auto => m.nv >= 60,
    }
}

/// The dofs moving a body (its weld root's chain), ascending.
fn body_chain(m: &Model, b: usize) -> Vec<usize> {
    let w = &m.bodies[m.bodies[b].weldid];
    let mut out = Vec::new();
    let mut i = (w.dofnum > 0).then(|| w.dofadr + w.dofnum - 1);
    while let Some(k) = i {
        out.push(k);
        i = m.dofs[k].parent;
    }
    out.reverse();
    out
}

/// A body's dof chain, ascending (`mj_bodyChain`).
pub fn body_chain_pub(m: &Model, b: usize) -> Vec<usize> {
    body_chain(m, b)
}

/// Two bodies' chains merged (`mj_mergeChain`), the dofs both share left
/// out when `skipcommon`.
pub fn merge_chain(m: &Model, b1: usize, b2: usize, skipcommon: bool) -> Vec<usize> {
    let (c1, c2) = (body_chain(m, b1), body_chain(m, b2));
    let mut out: Vec<usize> = c1.iter().chain(c2.iter()).copied().collect();
    out.sort_unstable();
    out.dedup();
    if skipcommon {
        out.retain(|k| !(c1.contains(k) && c2.contains(k)));
    }
    out
}

/// The sparse pattern of the rows from `from` on (MuJoCo's chain for
/// them), when sparse.
fn set_pattern(d: &mut Data, from: usize, cols: &[usize]) {
    if !d.jac_sparse {
        return;
    }
    for r in from..d.efc_cols.len() {
        d.efc_cols[r] = cols.to_vec();
    }
}

fn add_rows(
    d: &mut Data,
    nv: usize,
    jac: &[f64],
    pos: &[f64],
    margin: &[f64],
    frictionloss: f64,
    size: usize,
    ty: EfcType,
    id: usize,
) {
    let skip = |k: usize| d.sleep_skip[k].get(id).copied().unwrap_or(false);
    if match ty {
        EfcType::Equality => skip(0),
        EfcType::FrictionDof => skip(1),
        EfcType::LimitJoint => skip(2),
        EfcType::FrictionTendon | EfcType::LimitTendon => skip(3),
        _ => false,
    } {
        return;
    }
    let nonempty = matches!(
        ty,
        EfcType::ContactFrictionless
            | EfcType::ContactPyramidal
            | EfcType::ContactElliptic
            | EfcType::FrictionCapstan
    ) || jac[..size * nv].iter().any(|x| *x != 0.0);
    if !nonempty {
        return;
    }
    for i in 0..size {
        if d.jac_sparse {
            let row = &jac[i * nv..(i + 1) * nv];
            d.efc_cols
                .push((0..nv).filter(|&k| row[k] != 0.0).collect());
        }
        d.efc_j.extend_from_slice(&jac[i * nv..(i + 1) * nv]);
        d.efc_pos.push(pos[i]);
        d.efc_margin.push(margin[i]);
        d.efc_frictionloss.push(frictionloss);
        d.efc_type.push(ty);
        d.efc_id.push(id);
    }
    match ty {
        EfcType::Equality => d.ne += size,
        EfcType::FrictionDof | EfcType::FrictionTendon | EfcType::FrictionCapstan => d.nf += size,
        EfcType::LimitJoint | EfcType::LimitTendon => d.nl += size,
        _ => {}
    }
}

/// An equality's anchors in the world and the bodies they ride on.
fn anchors(m: &Model, d: &Data, e: &Equality) -> (V3, V3, usize, usize) {
    let o2 = e.obj2.unwrap_or(0);
    if e.sites {
        (
            d.site_xpos[e.obj1],
            d.site_xpos[o2],
            m.sites[e.obj1].body,
            m.sites[o2].body,
        )
    } else {
        let data = &e.data;
        let (a1, a2) = if e.ty == EqType::Connect {
            ([data[0], data[1], data[2]], [data[3], data[4], data[5]])
        } else {
            ([data[3], data[4], data[5]], [data[0], data[1], data[2]])
        };
        let p1 = add(mat_vec(&d.xmat[e.obj1], a1), d.xpos[e.obj1]);
        let p2 = add(mat_vec(&d.xmat[o2], a2), d.xpos[o2]);
        (p1, p2, e.obj1, o2)
    }
}

fn instantiate_equality(m: &Model, d: &mut Data) {
    if !m.opt.equality {
        return;
    }
    let nv = m.nv;
    for (i, e) in m.equalities.iter().enumerate() {
        if !d.eq_active[i] {
            continue;
        }
        let data = &e.data;
        match e.ty {
            EqType::Flex => {
                // Each non-rigid edge at its rest length (`mjEQ_FLEX`).
                let f = &m.flexes[e.obj1];
                for k in 0..f.edges.len() {
                    if f.edge_rigid[k] {
                        continue;
                    }
                    let cpos = d.flexedge_length[e.obj1][k] - f.edge_length0[k];
                    let jac = d.flexedge_j[e.obj1][k * nv..(k + 1) * nv].to_vec();
                    let from = d.efc_cols.len();
                    add_rows(d, nv, &jac, &[cpos], &[0.0], 0.0, 1, EfcType::Equality, i);
                    let ed = f.edges[k];
                    let cols = super::flex::chain_pair(m, f.vertbody[ed[0]], f.vertbody[ed[1]]);
                    set_pattern(d, from, &cols);
                }
            }
            EqType::FlexStrain => {
                for (cpos, jac, cols) in super::flex::strain_rows(m, d, e.obj1, &data[..3]) {
                    if is_sparse(m) {
                        if cols.is_empty() {
                            continue;
                        }
                        d.efc_cols.push(cols);
                        d.efc_j.extend_from_slice(&jac);
                        d.efc_pos.push(cpos);
                        d.efc_margin.push(0.0);
                        d.efc_frictionloss.push(0.0);
                        d.efc_type.push(EfcType::Equality);
                        d.efc_id.push(i);
                        d.ne += 1;
                    } else {
                        add_rows(d, nv, &jac, &[cpos], &[0.0], 0.0, 1, EfcType::Equality, i);
                    }
                }
            }
            EqType::FlexVert => {
                // Two strain invariants per vertex held at zero
                // (`mjEQ_FLEXVERT`).
                let f = &m.flexes[e.obj1];
                for v in 0..f.vertbody.len() {
                    for r in 0..2 {
                        let cpos = d.flexvert_length[e.obj1][v][r];
                        let row = 2 * v + r;
                        let jac = d.flexvert_j[e.obj1][row * nv..(row + 1) * nv].to_vec();
                        let cols = &f.vert_cols[v];
                        // Sparse: a row with any dofs stays, zeros or not.
                        if is_sparse(m) && !cols.is_empty() {
                            d.efc_cols.push(cols.clone());
                            d.efc_j.extend_from_slice(&jac);
                            d.efc_pos.push(cpos);
                            d.efc_margin.push(0.0);
                            d.efc_frictionloss.push(0.0);
                            d.efc_type.push(EfcType::Equality);
                            d.efc_id.push(i);
                            d.ne += 1;
                        } else if !is_sparse(m) {
                            add_rows(d, nv, &jac, &[cpos], &[0.0], 0.0, 1, EfcType::Equality, i);
                        }
                    }
                }
            }
            EqType::Connect => {
                let (p1, p2, b1, b2) = anchors(m, d, e);
                let cpos = sub(p1, p2);
                let (j1, _) = smooth::jac(m, d, p1, b1);
                let (j2, _) = smooth::jac(m, d, p2, b2);
                let jac: Vec<f64> = (0..3 * nv).map(|k| j1[k] - j2[k]).collect();
                let from = d.efc_cols.len();
                add_rows(d, nv, &jac, &cpos, &[0.0; 3], 0.0, 3, EfcType::Equality, i);
                set_pattern(d, from, &merge_chain(m, b2, b1, false));
            }
            EqType::Weld => {
                let (p1, p2, b1, b2) = anchors(m, d, e);
                let mut cpos = [0.0; 6];
                cpos[..3].copy_from_slice(&sub(p1, p2));
                let torquescale = data[10];
                let (j1p, j1r) = smooth::jac(m, d, p1, b1);
                let (j2p, j2r) = smooth::jac(m, d, p2, b2);
                let mut jac = vec![0.0; 6 * nv];
                for k in 0..3 * nv {
                    jac[k] = j1p[k] - j2p[k];
                }
                let (quat, quat1) = if !e.sites {
                    let relpose = [data[6], data[7], data[8], data[9]];
                    (
                        quat_mul(d.xquat[e.obj1], relpose),
                        quat_neg(d.xquat[e.obj2.unwrap_or(0)]),
                    )
                } else {
                    let o2 = e.obj2.unwrap_or(0);
                    let q0 = quat_mul(d.xquat[b1], m.sites[e.obj1].quat);
                    let qs1 = quat_mul(d.xquat[b2], m.sites[o2].quat);
                    (q0, quat_neg(qs1))
                };
                let q2 = quat_mul(quat1, quat);
                for k in 0..3 {
                    cpos[3 + k] = q2[1 + k] * torquescale;
                }
                for c in 0..nv {
                    let axis = [
                        j1r[c] - j2r[c],
                        j1r[nv + c] - j2r[nv + c],
                        j1r[2 * nv + c] - j2r[2 * nv + c],
                    ];
                    let qa = quat_mul_axis(quat1, axis);
                    let q3 = quat_mul(qa, quat);
                    for r in 0..3 {
                        jac[(3 + r) * nv + c] = 0.5 * q3[1 + r] * torquescale;
                    }
                }
                let from = d.efc_cols.len();
                add_rows(d, nv, &jac, &cpos, &[0.0; 6], 0.0, 6, EfcType::Equality, i);
                set_pattern(d, from, &merge_chain(m, b2, b1, false));
            }
            EqType::Joint | EqType::Tendon => {
                let joint = e.ty == EqType::Joint;
                let value = |obj: usize| -> (f64, f64, Vec<f64>) {
                    if joint {
                        let j = &m.joints[obj];
                        let mut row = vec![0.0; nv];
                        row[j.dofadr] = 1.0;
                        (d.qpos[j.qposadr], m.qpos0[j.qposadr], row)
                    } else {
                        (
                            d.ten_length[obj],
                            m.tendons[obj].length0,
                            d.ten_j[obj * nv..(obj + 1) * nv].to_vec(),
                        )
                    }
                };
                let (p0, r0, mut jac) = value(e.obj1);
                let cpos = match e.obj2 {
                    Some(o2) => {
                        let (p1, r1, j1) = value(o2);
                        let dif = p1 - r1;
                        let deriv = data[1]
                            + 2.0 * data[2] * dif
                            + 3.0 * data[3] * dif * dif
                            + 4.0 * data[4] * dif * dif * dif;
                        for k in 0..nv {
                            jac[k] -= deriv * j1[k];
                        }
                        p0 - r0
                            - data[0]
                            - (data[1] * dif
                                + data[2] * dif * dif
                                + data[3] * dif * dif * dif
                                + data[4] * dif * dif * dif * dif)
                    }
                    None => p0 - r0 - data[0],
                };
                let from = d.efc_cols.len();
                add_rows(d, nv, &jac, &[cpos], &[0.0], 0.0, 1, EfcType::Equality, i);
                let mut cols = Vec::new();
                for obj in std::iter::once(e.obj1).chain(e.obj2) {
                    if e.ty == EqType::Joint {
                        cols.push(m.joints[obj].dofadr);
                    } else {
                        cols.extend_from_slice(&m.ten_cols[obj]);
                    }
                }
                cols.sort_unstable();
                cols.dedup();
                set_pattern(d, from, &cols);
            }
        }
    }
}

fn instantiate_friction(m: &Model, d: &mut Data) {
    if !m.opt.frictionloss {
        return;
    }
    let nv = m.nv;
    for i in 0..nv {
        let fl = m.dofs[i].frictionloss;
        if fl > 0.0 {
            let mut jac = vec![0.0; nv];
            jac[i] = 1.0;
            add_rows(d, nv, &jac, &[0.0], &[0.0], fl, 1, EfcType::FrictionDof, i);
        }
    }
    for (t, ten) in m.tendons.iter().enumerate() {
        if ten.frictionloss > 0.0 {
            let jac = d.ten_j[t * nv..(t + 1) * nv].to_vec();
            let from = d.efc_cols.len();
            add_rows(
                d,
                nv,
                &jac,
                &[0.0],
                &[0.0],
                ten.frictionloss,
                1,
                EfcType::FrictionTendon,
                t,
            );
            set_pattern(d, from, &super::derivative::tendon_j_colind(m, t));
        }
    }
    // Tendons with frictional bends (`instantiateCapstanTendon`): all of a
    // tendon's bends, if any of them slips at all.
    let filter = super::sleep::filtering(m, d);
    for (t, ten) in m.tendons.iter().enumerate() {
        if ten.capnum == 0
            || (filter && super::sleep::tendon(m, d, t) == super::sleep::State::Asleep)
        {
            continue;
        }
        let caps = ten.capadr..ten.capadr + ten.capnum;
        let slips = |d: &Data, c: usize| {
            d.cap_beta[c] > 0.0 && d.ten_jslip[c * nv..(c + 1) * nv].iter().any(|x| *x != 0.0)
        };
        if !caps.clone().any(|c| slips(d, c)) {
            continue;
        }
        let cols = super::derivative::tendon_j_colind(m, t);
        for c in caps {
            if d.cap_beta[c] > 0.0 {
                let from = d.efc_cols.len();
                let jac = d.ten_jslip[c * nv..(c + 1) * nv].to_vec();
                add_rows(
                    d,
                    nv,
                    &jac,
                    &[0.0],
                    &[0.0],
                    0.0,
                    1,
                    EfcType::FrictionCapstan,
                    c,
                );
                set_pattern(d, from, &cols);
            }
        }
    }
}

fn instantiate_limit(m: &Model, d: &mut Data) {
    if !m.opt.limit {
        return;
    }
    let nv = m.nv;
    for (i, j) in m.joints.iter().enumerate() {
        if !j.limited {
            continue;
        }
        let margin = j.margin;
        match j.ty {
            JointType::Slide | JointType::Hinge => {
                let value = d.qpos[j.qposadr];
                for side in [-1.0f64, 1.0] {
                    let r = if side < 0.0 { j.range[0] } else { j.range[1] };
                    let dist = side * (r - value);
                    if dist < margin {
                        let mut jac = vec![0.0; nv];
                        jac[j.dofadr] = -side;
                        add_rows(
                            d,
                            nv,
                            &jac,
                            &[dist],
                            &[margin],
                            0.0,
                            1,
                            EfcType::LimitJoint,
                            i,
                        );
                    }
                }
            }
            JointType::Ball => {
                let a = j.qposadr;
                let mut q = [d.qpos[a], d.qpos[a + 1], d.qpos[a + 2], d.qpos[a + 3]];
                quat_normalize(&mut q);
                let mut aa = quat_to_vel(q, 1.0);
                let value = normalize(&mut aa);
                let dist = j.range[0].max(j.range[1]) - value;
                if dist < margin {
                    let mut jac = vec![0.0; nv];
                    for k in 0..3 {
                        jac[j.dofadr + k] = -aa[k];
                    }
                    let from = d.efc_cols.len();
                    add_rows(
                        d,
                        nv,
                        &jac,
                        &[dist],
                        &[margin],
                        0.0,
                        1,
                        EfcType::LimitJoint,
                        i,
                    );
                    set_pattern(d, from, &[j.dofadr, j.dofadr + 1, j.dofadr + 2]);
                }
            }
            JointType::Free => {}
        }
    }
    for (t, ten) in m.tendons.iter().enumerate() {
        if !ten.limited {
            continue;
        }
        let value = d.ten_length[t];
        for side in [-1.0f64, 1.0] {
            let r = if side < 0.0 {
                ten.range[0]
            } else {
                ten.range[1]
            };
            let dist = side * (r - value);
            if dist < ten.margin {
                let jac: Vec<f64> = d.ten_j[t * nv..(t + 1) * nv]
                    .iter()
                    .map(|x| -side * x)
                    .collect();
                let from = d.efc_cols.len();
                add_rows(
                    d,
                    nv,
                    &jac,
                    &[dist],
                    &[ten.margin],
                    0.0,
                    1,
                    EfcType::LimitTendon,
                    t,
                );
                set_pattern(d, from, &super::derivative::tendon_j_colind(m, t));
            }
        }
    }
}

fn instantiate_contact(m: &Model, d: &mut Data) {
    if !m.opt.contact || d.contacts.is_empty() || m.nv == 0 {
        return;
    }
    let nv = m.nv;
    let pyramid = m.opt.cone == Cone::Pyramidal;
    for i in 0..d.contacts.len() {
        if d.contacts[i].exclude != 0 {
            continue;
        }
        let c = d.contacts[i].clone();
        let Some((jdp, jdr)) = c.jac_dif(m, d) else {
            d.contacts[i].exclude = 3;
            continue;
        };
        d.contacts[i].efc_address = Some(d.efc_pos.len());
        let dim = c.dim;
        // Rows in the contact frame: normal, tangents, then the spins.
        let mut jac = vec![0.0; 6 * nv];
        for r in 0..dim.min(3).max(1) {
            for k in 0..nv {
                jac[r * nv + k] = (0..3).map(|a| c.frame[3 * r + a] * jdp[a * nv + k]).sum();
            }
        }
        for r in 3..dim {
            for k in 0..nv {
                jac[r * nv + k] = (0..3)
                    .map(|a| c.frame[3 * (r - 3) + a] * jdr[a * nv + k])
                    .sum();
            }
        }
        let from = d.efc_cols.len();
        if dim == 1 {
            add_rows(
                d,
                nv,
                &jac,
                &[c.dist],
                &[c.includemargin],
                0.0,
                1,
                EfcType::ContactFrictionless,
                i,
            );
        } else if pyramid {
            for k in 1..dim {
                let mut pair = vec![0.0; 2 * nv];
                for v in 0..nv {
                    pair[v] = jac[v] + c.friction[k - 1] * jac[k * nv + v];
                    pair[nv + v] = jac[v] - c.friction[k - 1] * jac[k * nv + v];
                }
                add_rows(
                    d,
                    nv,
                    &pair,
                    &[c.dist, c.dist],
                    &[c.includemargin; 2],
                    0.0,
                    2,
                    EfcType::ContactPyramidal,
                    i,
                );
            }
        } else {
            let mut pos = vec![0.0; dim];
            let mut margin = vec![0.0; dim];
            pos[0] = c.dist;
            margin[0] = c.includemargin;
            add_rows(
                d,
                nv,
                &jac,
                &pos,
                &margin,
                0.0,
                dim,
                EfcType::ContactElliptic,
                i,
            );
        }
        if is_sparse(m) {
            let cols = match c.single_bodies(m) {
                Some([b1, b2]) => merge_chain(m, b1, b2, true),
                None => {
                    let mut all = Vec::new();
                    for side in 0..2 {
                        for (b, _) in c.side_weights(m, d, side) {
                            all.extend(body_chain(m, b));
                        }
                        for b in super::rod::contact_bodies(m, &c, side) {
                            all.extend(body_chain(m, b));
                        }
                    }
                    all.sort_unstable();
                    all.dedup();
                    all
                }
            };
            set_pattern(d, from, &cols);
        }
    }
}

/// Which dofs move both bodies (their common ancestors').
pub fn shared_dofs(m: &Model, b1: usize, b2: usize) -> Vec<bool> {
    let chain = |b: usize| {
        let mut on = vec![false; m.nv];
        let w = &m.bodies[m.bodies[b].weldid];
        let mut i = (w.dofnum > 0).then(|| w.dofadr + w.dofnum - 1);
        while let Some(k) = i {
            on[k] = true;
            i = m.dofs[k].parent;
        }
        on
    };
    let (c1, c2) = (chain(b1), chain(b2));
    (0..m.nv).map(|k| c1[k] && c2[k]).collect()
}

/// Approximate inverse inertia seen by each row (`mj_diagApprox`).
fn diag_approx(m: &Model, d: &mut Data) {
    let n = d.efc_pos.len();
    d.efc_diag_approx = vec![0.0; n];
    let mut weldcnt = 0;
    let mut i = 0;
    while i < n {
        let id = d.efc_id[i];
        match d.efc_type[i] {
            EfcType::Equality => {
                let e = &m.equalities[id];
                match e.ty {
                    EqType::Connect | EqType::Weld => {
                        let (mut b1, mut b2) = (e.obj1, e.obj2.unwrap_or(0));
                        if e.sites {
                            b1 = m.sites[b1].body;
                            b2 = m.sites[b2].body;
                        }
                        if e.ty == EqType::Connect {
                            d.efc_diag_approx[i] =
                                m.bodies[b1].invweight0[0] + m.bodies[b2].invweight0[0];
                        } else {
                            let r = (weldcnt > 2) as usize;
                            d.efc_diag_approx[i] =
                                m.bodies[b1].invweight0[r] + m.bodies[b2].invweight0[r];
                            weldcnt = (weldcnt + 1) % 6;
                        }
                    }
                    EqType::Joint => {
                        let mut v = m.dofs[m.joints[e.obj1].dofadr].invweight0;
                        if let Some(o2) = e.obj2 {
                            v += m.dofs[m.joints[o2].dofadr].invweight0;
                        }
                        d.efc_diag_approx[i] = v;
                    }
                    EqType::FlexStrain => {
                        // Each mode: the element's nodes' average weight.
                        let f = &m.flexes[e.obj1];
                        let o = f.order;
                        let (g, fe) = if f.shell {
                            let fe = e.data[0] as usize;
                            (super::flex::face_nodes(o, f.cellnum, fe).0, fe)
                        } else {
                            let c = [e.data[0] as usize, e.data[1] as usize, e.data[2] as usize];
                            let [_, cy, cz] = f.cellnum;
                            (
                                super::flex::cell_nodes(o, f.cellnum, c),
                                c[0] * cy * cz + c[1] * cz + c[2],
                            )
                        };
                        let mut avg = 0.0;
                        for &k in &g {
                            avg += m.bodies[f.nodebody[k]].invweight0[0];
                        }
                        avg /= g.len() as f64;
                        let nc = f.cell_stiffness.get(fe).map_or(0, |k| k[0] as usize);
                        for c in 0..nc {
                            if i + c < n {
                                d.efc_diag_approx[i + c] = avg;
                            }
                        }
                        i += nc.max(1) - 1;
                    }
                    EqType::FlexVert => {
                        // Two rows per vertex, its body's translation weight.
                        let f = &m.flexes[e.obj1];
                        let mut k = 0;
                        for v in 0..f.vertbody.len() {
                            let w = m.bodies[f.vertbody[v]].invweight0[0];
                            for _ in 0..2 {
                                if i + k < n {
                                    d.efc_diag_approx[i + k] = w;
                                }
                                k += 1;
                            }
                        }
                        i += k.max(1) - 1;
                    }
                    EqType::Flex => {
                        // One row per non-rigid edge, each its own weight.
                        let f = &m.flexes[e.obj1];
                        let mut k = 0;
                        for (edge, w) in f.edge_invweight0.iter().enumerate() {
                            if !f.edge_rigid[edge] {
                                d.efc_diag_approx[i + k] = *w;
                                k += 1;
                            }
                        }
                        i += k.max(1) - 1;
                    }
                    EqType::Tendon => {
                        let mut v = m.tendons[e.obj1].invweight0;
                        if let Some(o2) = e.obj2 {
                            v += m.tendons[o2].invweight0;
                        }
                        d.efc_diag_approx[i] = v;
                    }
                }
            }
            EfcType::FrictionDof => d.efc_diag_approx[i] = m.dofs[id].invweight0,
            EfcType::LimitJoint => d.efc_diag_approx[i] = m.dofs[m.joints[id].dofadr].invweight0,
            // (`diagApproxCapstan`)
            EfcType::FrictionCapstan => {
                let mut w = 0.0;
                for (j, dof) in d.efc_j[i * m.nv..(i + 1) * m.nv].iter().zip(&m.dofs) {
                    w += j * j * dof.invweight0;
                }
                d.efc_diag_approx[i] = w.max(MINVAL);
            }
            EfcType::FrictionTendon | EfcType::LimitTendon => {
                d.efc_diag_approx[i] = m.tendons[id].invweight0
            }
            EfcType::ContactFrictionless | EfcType::ContactPyramidal | EfcType::ContactElliptic => {
                let c = &d.contacts[id];
                // A side whose flex can have negative node weights (quadratic,
                // or a shell cage: `flexHasSignedWeights`) counts them squared;
                // a sum that still comes out `<= 0` falls back to all squared.
                let (mut tran, mut rot) = (0.0, 0.0);
                let (mut t2, mut r2) = (0.0, 0.0);
                for side in 0..2 {
                    let sq = c.flex[side]
                        .is_some_and(|fi| m.flexes[fi].order >= 2 || m.flexes[fi].shell);
                    for (b, w) in c.side_weights(m, d, side) {
                        let wk = if sq { w * w } else { w };
                        tran += m.bodies[b].invweight0[0] * wk;
                        rot += m.bodies[b].invweight0[1] * wk;
                    }
                }
                if tran <= 0.0 || rot < 0.0 {
                    for side in 0..2 {
                        for (b, w) in c.side_weights(m, d, side) {
                            let ww = w * w;
                            t2 += m.bodies[b].invweight0[0] * ww;
                            r2 += m.bodies[b].invweight0[1] * ww;
                        }
                    }
                    if tran <= 0.0 {
                        tran = t2;
                    }
                    if rot < 0.0 {
                        rot = r2;
                    }
                }
                match d.efc_type[i] {
                    EfcType::ContactFrictionless => d.efc_diag_approx[i] = tran,
                    EfcType::ContactElliptic => {
                        for j in 0..c.dim {
                            d.efc_diag_approx[i + j] = if j < 3 { tran } else { rot };
                        }
                        i += c.dim - 1;
                    }
                    _ => {
                        for j in 0..c.dim - 1 {
                            let fr = c.friction[j];
                            let v = tran + fr * fr * if j < 2 { tran } else { rot };
                            d.efc_diag_approx[i + 2 * j] = v;
                            d.efc_diag_approx[i + 2 * j + 1] = v;
                        }
                        i += 2 * c.dim - 3;
                    }
                }
            }
        }
        i += 1;
    }
}

/// A row's `solref`, friction `solref` (contacts) and `solimp`, made safe
/// (`getsolparam`).
fn sol_params(m: &Model, d: &Data, i: usize) -> ([f64; 2], [f64; 2], [f64; 5]) {
    let id = d.efc_id[i];
    let mut srf = [0.0; 2];
    let (mut sr, mut si) = match d.efc_type[i] {
        EfcType::Equality => (m.equalities[id].sol.solref, m.equalities[id].sol.solimp),
        EfcType::LimitJoint => (m.joints[id].limit.solref, m.joints[id].limit.solimp),
        EfcType::FrictionDof => (m.dofs[id].friction.solref, m.dofs[id].friction.solimp),
        EfcType::LimitTendon => (m.tendons[id].limit.solref, m.tendons[id].limit.solimp),
        EfcType::FrictionTendon => (m.tendons[id].friction.solref, m.tendons[id].friction.solimp),
        EfcType::FrictionCapstan => {
            let f = &m.tendons[d.cap_tendonid[id]].friction;
            (f.solref, f.solimp)
        }
        _ => {
            let c = &d.contacts[id];
            srf = c.solreffriction;
            (c.solref, c.solimp)
        }
    };
    if (sr[0] > 0.0) ^ (sr[1] > 0.0) {
        sr = [0.02, 1.0];
    }
    // (The discrete integrator's rows are implicit, stable at any time
    // constant.)
    let refsafe = m.opt.refsafe && !super::efm::is_metric(m);
    if refsafe && sr[0] > 0.0 {
        sr[0] = sr[0].max(2.0 * m.opt.timestep);
    }
    if (srf[0] > 0.0) ^ (srf[1] > 0.0) {
        srf = [0.0; 2];
    }
    if refsafe && srf[0] > 0.0 {
        srf[0] = srf[0].max(2.0 * m.opt.timestep);
    }
    const MINIMP: f64 = 0.0001;
    const MAXIMP: f64 = 0.9999;
    si[0] = si[0].clamp(MINIMP, MAXIMP);
    si[1] = si[1].clamp(MINIMP, MAXIMP);
    si[2] = si[2].max(0.0);
    si[3] = si[3].clamp(MINIMP, MAXIMP);
    si[4] = si[4].max(1.0);
    (sr, srf, si)
}

fn power(a: f64, b: f64) -> f64 {
    if b == 1.0 {
        a
    } else if b == 2.0 {
        a * a
    } else {
        a.powf(b)
    }
}

/// The impedance at a violation and its slope (`getimpedance`).
fn impedance(si: &[f64; 5], pos: f64, margin: f64) -> (f64, f64) {
    if si[0] == si[1] || si[2] <= MINVAL {
        return (0.5 * (si[0] + si[1]), 0.0);
    }
    let mut x = (pos - margin) / si[2];
    let mut sgn = 1.0;
    if x < 0.0 {
        x = -x;
        sgn = -1.0;
    }
    if x >= 1.0 || x <= 0.0 {
        return (if x >= 1.0 { si[1] } else { si[0] }, 0.0);
    }
    let (y, yp) = if si[4] == 1.0 {
        (x, 1.0)
    } else if x <= si[3] {
        let a = 1.0 / power(si[3], si[4] - 1.0);
        (a * power(x, si[4]), si[4] * a * power(x, si[4] - 1.0))
    } else {
        let b = 1.0 / power(1.0 - si[3], si[4] - 1.0);
        (
            1.0 - b * power(1.0 - x, si[4]),
            si[4] * b * power(1.0 - x, si[4] - 1.0),
        )
    };
    (
        si[0] + y * (si[1] - si[0]),
        yp * sgn * (si[1] - si[0]) / si[2],
    )
}

/// `R`, `D`, `K`, `B`, the impedance, and the adjusted diagonal
/// (`mj_makeImpedance`).
fn make_impedance(m: &Model, d: &mut Data) {
    let n = d.efc_pos.len();
    d.efc_r = vec![0.0; n];
    d.efc_kbip = vec![[0.0; 4]; n];
    let mut i = 0;
    while i < n {
        let (sr, srf, si) = sol_params(m, d, i);
        let id = d.efc_id[i];
        let (mut pos, mut dim) = (d.efc_pos[i], 1);
        match d.efc_type[i] {
            EfcType::ContactElliptic => dim = d.contacts[id].dim,
            EfcType::ContactPyramidal => dim = 2 * (d.contacts[id].dim - 1),
            EfcType::Equality => match m.equalities[id].ty {
                EqType::Weld => {
                    dim = 6;
                    pos = mj_norm(&d.efc_pos[i..i + 6]);
                }
                EqType::Connect => {
                    dim = 3;
                    pos = mj_norm(&d.efc_pos[i..i + 3]);
                }
                _ => {}
            },
            _ => {}
        }
        let (imp, impp) = impedance(&si, pos, d.efc_margin[i]);
        for j in 0..dim {
            let k = i + j;
            d.efc_r[k] = ((1.0 - imp) * d.efc_diag_approx[k] / imp).max(MINVAL);
            let tp = d.efc_type[k];
            let elliptic_friction = tp == EfcType::ContactElliptic && j > 0;
            let r = if elliptic_friction && (srf[0] != 0.0 || srf[1] != 0.0) {
                srf
            } else {
                sr
            };
            let kk = if matches!(
                tp,
                EfcType::FrictionDof | EfcType::FrictionTendon | EfcType::FrictionCapstan
            ) || elliptic_friction
            {
                0.0
            } else if r[0] > 0.0 {
                1.0 / (si[1] * si[1] * r[0] * r[0] * r[1] * r[1]).max(MINVAL)
            } else {
                -r[0] / (si[1] * si[1]).max(MINVAL)
            };
            let bb = if r[1] > 0.0 {
                2.0 / (si[1] * r[0]).max(MINVAL)
            } else {
                -r[1] / si[1].max(MINVAL)
            };
            d.efc_kbip[k] = [kk, bb, imp, impp];
        }
        i += dim;
    }
    // Frictional contacts: the friction rows' R from the normal's.
    let mut i = d.ne + d.nf;
    while i < n {
        let tp = d.efc_type[i];
        if tp == EfcType::ContactPyramidal || tp == EfcType::ContactElliptic {
            let id = d.efc_id[i];
            let dim = d.contacts[id].dim;
            let fr = d.contacts[id].friction;
            d.efc_r[i + 1] = d.efc_r[i] / m.opt.impratio.max(MINVAL);
            let mu = fr[0] * (d.efc_r[i + 1] / d.efc_r[i]).sqrt();
            d.contacts[id].mu = mu;
            if tp == EfcType::ContactElliptic {
                for j in 1..dim - 1 {
                    d.efc_r[i + j + 1] = d.efc_r[i + 1] * fr[0] * fr[0] / (fr[j] * fr[j]);
                }
                i += dim;
            } else {
                let rpy = 2.0 * mu * mu * d.efc_r[i];
                for j in 0..2 * (dim - 1) {
                    d.efc_r[i + j] = rpy;
                }
                i += 2 * (dim - 1);
            }
        } else {
            i += 1;
        }
    }
    d.efc_d = d.efc_r.iter().map(|r| 1.0 / r).collect();
    for k in 0..n {
        let imp = d.efc_kbip[k][2];
        d.efc_diag_approx[k] = d.efc_r[k] * imp / (1.0 - imp);
    }
}

/// All constraint rows at the current positions (`mj_makeConstraint`).
pub fn make_constraint(m: &Model, d: &mut Data) {
    clear(d);
    make_constraint_rows(m, d);
}

/// No constraint rows (`mj_clearEfc`).
pub fn clear(d: &mut Data) {
    d.ne = 0;
    d.nf = 0;
    d.nl = 0;
    d.efc_j.clear();
    d.efc_cols.clear();
    d.efc_pos.clear();
    d.efc_margin.clear();
    d.efc_frictionloss.clear();
    d.efc_type.clear();
    d.efc_id.clear();
    finish(d);
}

fn make_constraint_rows(m: &Model, d: &mut Data) {
    if !m.opt.constraint {
        finish(d);
        return;
    }
    // Rows that bind only the sleeping are left out.
    d.sleep_skip = if super::sleep::filtering(m, d) {
        [
            (0..m.equalities.len())
                .map(|i| super::sleep::row_asleep(m, d, EfcType::Equality, i))
                .collect(),
            (0..m.nv)
                .map(|i| super::sleep::row_asleep(m, d, EfcType::FrictionDof, i))
                .collect(),
            (0..m.joints.len())
                .map(|i| super::sleep::row_asleep(m, d, EfcType::LimitJoint, i))
                .collect(),
            (0..m.tendons.len())
                .map(|i| super::sleep::row_asleep(m, d, EfcType::LimitTendon, i))
                .collect(),
        ]
    } else {
        Default::default()
    };
    instantiate_equality(m, d);
    instantiate_friction(m, d);
    instantiate_limit(m, d);
    instantiate_contact(m, d);
    finish(d);
    if d.efc_pos.is_empty() {
        return;
    }
    if super::efm::is_metric(m) {
        return;
    }
    if m.opt.diagexact {
        d.efc_diag_approx = super::solver::diag_exact(d);
    } else {
        diag_approx(m, d);
    }
    make_impedance(m, d);
}

/// The rows' impedance under the discrete integrator, once the metric is
/// known (`mj_regularizeConstraint`), and their reference.
pub fn regularize(m: &Model, d: &mut Data) {
    if d.efc_pos.is_empty() {
        return;
    }
    if m.opt.diagexact {
        d.efc_diag_approx = super::solver::diag_exact(d);
    } else {
        diag_approx(m, d);
        scale_diag_approx(d);
    }
    make_implicit_impedance(m, d);
    reference(m, d);
}

/// `scaleDiagApproxMetric`: each row's approximate diagonal scaled by how
/// the metric's diagonal compares with M's over the row.
fn scale_diag_approx(d: &mut Data) {
    let Some(sdiag) = d.efm.as_ref().and_then(|e| e.sdiag.as_ref()) else {
        return;
    };
    let nv = sdiag.len();
    let dm: Vec<f64> = (0..nv).map(|c| d.m[c * (nv + 1)].max(MINVAL)).collect();
    let dms: Vec<f64> = (0..nv)
        .map(|c| (d.m[c * (nv + 1)] + sdiag[c]).max(MINVAL))
        .collect();
    for (r, a) in d.efc_diag_approx.iter_mut().enumerate() {
        let (mut num, mut den) = (0.0, 0.0);
        for (c, &j) in d.efc_j[r * nv..(r + 1) * nv].iter().enumerate() {
            if j != 0.0 {
                let j2 = j * j;
                num += j2 / dms[c];
                den += j2 / dm[c];
            }
        }
        if den > MINVAL {
            *a *= num / den;
        }
    }
}

/// `implicitFactor`: what treating a row's spring and damper implicitly
/// divides its regularizer and its reference by.
fn implicit_factor([k, b, imp, _]: [f64; 4], h: f64) -> f64 {
    1.0 + h * b + h * h * k * imp
}

/// `mj_makeImpedance` under the discrete integrator: each row's `R` over
/// its implicit factor, no lower than the impedance's ceiling allows, and
/// a contact or limit too stiff for the step (`h²·K·I > 1`) softened to the
/// stiffest that does not bounce.
fn make_implicit_impedance(m: &Model, d: &mut Data) {
    const MAXIMP: f64 = 0.9999;
    let n = d.efc_pos.len();
    let h = m.opt.timestep;
    let h2 = h * h;
    let rmin_ratio = (1.0 - MAXIMP) / MAXIMP;
    d.efc_r = vec![0.0; n];
    d.efc_d = vec![0.0; n];
    d.efc_kbip = vec![[0.0; 4]; n];
    let mut i = 0;
    while i < n {
        let (sr, srf, si) = sol_params(m, d, i);
        let (tp, id) = (d.efc_type[i], d.efc_id[i]);
        let (mut pos, mut dim) = (d.efc_pos[i], 1);
        match tp {
            EfcType::ContactElliptic => dim = d.contacts[id].dim,
            EfcType::ContactPyramidal => dim = 2 * (d.contacts[id].dim - 1),
            EfcType::Equality => {
                dim = match m.equalities[id].ty {
                    EqType::Weld => 6,
                    EqType::Connect => 3,
                    _ => 1,
                };
                if dim > 1 {
                    pos = mj_norm(&d.efc_pos[i..i + dim]);
                }
            }
            _ => {}
        }
        let friction = matches!(
            tp,
            EfcType::FrictionDof | EfcType::FrictionTendon | EfcType::FrictionCapstan
        );
        let unilateral = !friction && tp != EfcType::Equality;
        let (imp, impp) = impedance(&si, pos, d.efc_margin[i]);
        let om_imp = 1.0 - imp;
        let damper = |r: [f64; 2]| {
            if r[1] > 0.0 {
                2.0 / (si[1] * r[0]).max(MINVAL)
            } else {
                -r[1] / si[1].max(MINVAL)
            }
        };
        let mut k0 = if friction {
            0.0
        } else if sr[0] > 0.0 {
            1.0 / (si[1] * si[1] * sr[0] * sr[0] * sr[1] * sr[1]).max(MINVAL)
        } else {
            -sr[0] / (si[1] * si[1]).max(MINVAL)
        };
        let mut b0 = damper(sr);
        let unclamped = implicit_factor([k0, b0, imp, 0.0], h);
        let mut f0 = unclamped;
        if m.opt.refsafe && sr[0] > 0.0 && k0 > 0.0 && unilateral {
            let excess = h2 * k0 * imp;
            if excess > 1.0 {
                let fmax = MAXIMP * om_imp / (imp * (1.0 - MAXIMP)).max(MINVAL);
                k0 = 1.0 / (h2 * imp);
                b0 = (b0 / excess.sqrt()).min((fmax - 2.0).max(0.0) / h);
                f0 = implicit_factor([k0, b0, imp, 0.0], h);
            }
        }
        // `computeRowR`
        let row_r = |da: f64, f: f64| {
            let r = (om_imp * da / imp).max(MINVAL);
            (r / f).max((rmin_ratio * da).max(MINVAL))
        };
        for j in 0..dim {
            d.efc_kbip[i + j] = [k0, b0, imp, impp];
        }
        match tp {
            EfcType::ContactPyramidal => {
                let r0 = row_r(d.efc_diag_approx[i], f0);
                let c = &mut d.contacts[id];
                c.mu = if m.opt.impratio == 1.0 {
                    c.friction[0]
                } else {
                    c.friction[0] * (r0 / m.opt.impratio.max(MINVAL) / r0).sqrt()
                };
                d.efc_r[i..i + dim].fill(2.0 * c.mu * c.mu * r0);
            }
            EfcType::ContactElliptic => {
                let da = d.efc_diag_approx[i];
                let r0 = row_r(da, f0);
                let r1 = row_r(da, unclamped) / m.opt.impratio.max(MINVAL);
                let c = &mut d.contacts[id];
                let fr = c.friction;
                c.mu = if r1 == r0 {
                    fr[0]
                } else {
                    fr[0] * (r1 / r0).sqrt()
                };
                let bf = if srf != [0.0; 2] {
                    damper(srf)
                } else {
                    damper(sr)
                };
                for j in 1..dim {
                    d.efc_kbip[i + j] = [0.0, bf, imp, impp];
                }
                d.efc_r[i] = r0;
                d.efc_r[i + 1] = r1;
                for j in 1..dim - 1 {
                    d.efc_r[i + j + 1] = if fr[0] == 1.0 && fr[j] == 1.0 {
                        r1
                    } else {
                        r1 * fr[0] * fr[0] / (fr[j] * fr[j])
                    };
                }
            }
            _ => {
                for j in i..i + dim {
                    d.efc_r[j] = row_r(d.efc_diag_approx[j], f0);
                }
            }
        }
        for j in i..i + dim {
            d.efc_d[j] = 1.0 / d.efc_r[j];
            d.efc_diag_approx[j] = d.efc_r[j] * imp / om_imp;
        }
        i += dim;
    }
}

fn finish(d: &mut Data) {
    let n = d.efc_pos.len();
    d.efc_force = vec![0.0; n];
    d.efc_state = vec![EfcState::Satisfied; n];
    d.efc_vel = vec![0.0; n];
    d.efc_aref = vec![0.0; n];
    d.efc_b = vec![0.0; n];
    if n == 0 {
        d.efc_r.clear();
        d.efc_d.clear();
        d.efc_kbip.clear();
        d.efc_diag_approx.clear();
    }
}

/// `J · v`.
pub fn mul_jac(d: &Data, nv: usize, v: &[f64]) -> Vec<f64> {
    // `mju_mulMatVec`: each row by MuJoCo's dot product.
    if !d.efc_cols.is_empty() {
        // `mju_mulMatVecSparse`: over each row's chain.
        return (0..d.efc_pos.len())
            .map(|i| {
                let cols = &d.efc_cols[i];
                let vals: Vec<f64> = cols.iter().map(|&k| d.efc_j[i * nv + k]).collect();
                mj_dot_sparse(&vals, v, cols)
            })
            .collect();
    }
    (0..d.efc_pos.len())
        .map(|i| mj_dot(&d.efc_j[i * nv..], v, nv))
        .collect()
}

/// `Jᵀ · f`.
pub fn mul_jac_t(d: &Data, nv: usize, f: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; nv];
    for i in 0..d.efc_pos.len() {
        if f[i] == 0.0 {
            continue;
        }
        for k in 0..nv {
            out[k] += d.efc_j[i * nv + k] * f[i];
        }
    }
    out
}

/// Rows' velocities (`mj_velocityConstraint`).
pub fn velocity(m: &Model, d: &mut Data) {
    if !d.efc_pos.is_empty() {
        d.efc_vel = mul_jac(d, m.nv, &d.qvel);
        surface_vel(m, d);
    }
}

/// The surfaces' own velocities on contacts' frictional rows
/// (`addSurfaceVel`): sliding along each tangent, and spin.
fn surface_vel(m: &Model, d: &mut Data) {
    let pyramid = m.opt.cone == Cone::Pyramidal;
    for c in &d.contacts {
        let (Some(adr), sv) = (c.efc_address, c.surfacevel) else {
            continue;
        };
        if c.dim <= 1 || sv == [0.0; 3] {
            continue;
        }
        for k in 1..c.dim.min(4) {
            if pyramid {
                let mu = c.friction[k - 1];
                d.efc_vel[adr + 2 * (k - 1)] += mu * sv[k - 1];
                d.efc_vel[adr + 2 * (k - 1) + 1] -= mu * sv[k - 1];
            } else {
                d.efc_vel[adr + k] += sv[k - 1];
            }
        }
    }
}

/// Rows' velocities and reference accelerations, less `J̇·v` for connects
/// and welds (`mj_referenceConstraint`). Under the discrete integrator the
/// position is the one the velocity leads to, and the whole is divided by
/// the row's implicit factor.
pub fn reference(m: &Model, d: &mut Data) {
    let n = d.efc_pos.len();
    if n == 0 {
        return;
    }
    velocity(m, d);
    let metric = super::efm::is_metric(m);
    let h = m.opt.timestep;
    for i in 0..n {
        let [k, b, imp, _] = d.efc_kbip[i];
        let mut pos = d.efc_pos[i] - d.efc_margin[i];
        if metric {
            pos += h * d.efc_vel[i];
        }
        d.efc_aref[i] = -b * d.efc_vel[i] - k * imp * pos;
    }
    if metric {
        // Equality rows: `J̇·v` apart, then added with the chord's midpoint
        // factor `(1 + 1/f)/2` after the division (`mj_referenceConstraint`).
        let ne = d.ne;
        let mut jdv = vec![0.0; ne];
        jdotv(m, d, &mut jdv);
        for i in 0..ne {
            let f = implicit_factor(d.efc_kbip[i], h);
            d.efc_aref[i] /= f;
            if jdv[i] != 0.0 {
                d.efc_aref[i] += jdv[i] * (1.0 + 1.0 / f) / 2.0;
            }
        }
        for i in ne..n {
            d.efc_aref[i] /= implicit_factor(d.efc_kbip[i], h);
        }
    } else {
        let mut aref = std::mem::take(&mut d.efc_aref);
        jdotv(m, d, &mut aref);
        d.efc_aref = aref;
    }
    adhesion_ref(m, d);
}

/// Adhesive contacts' rows biased by `R·adhesion` (`mj_adhesionRef`), so
/// the pull does not change how hard they push back once pressed.
fn adhesion_ref(m: &Model, d: &mut Data) {
    let pyramid = m.opt.cone == Cone::Pyramidal;
    for c in &d.contacts {
        let Some(adr) = c.efc_address else { continue };
        if c.adhesion == 0.0 {
            continue;
        }
        if c.dim == 1 || !pyramid {
            d.efc_aref[adr] += d.efc_r[adr] * c.adhesion;
        } else {
            let n = 2 * (c.dim - 1);
            let edge = c.adhesion / n as f64;
            for j in 0..n {
                d.efc_aref[adr + j] += d.efc_r[adr + j] * edge;
            }
        }
    }
}

/// The adhesive pull in joint space (`mj_adhesion`): each adhesive
/// contact's normal Jacobian times `−adhesion`; `None` when there is none.
pub fn adhesion_force(m: &Model, d: &Data) -> Option<Vec<f64>> {
    if !m.opt.contact || m.nv == 0 {
        return None;
    }
    if !d
        .contacts
        .iter()
        .any(|c| c.adhesion != 0.0 && c.exclude <= 1)
    {
        return None;
    }
    let nv = m.nv;
    let mut out = vec![0.0; nv];
    for c in &d.contacts {
        if c.adhesion == 0.0 || c.exclude > 1 {
            continue;
        }
        let Some((jd, _)) = c.jac_dif(m, d) else {
            continue;
        };
        for k in 0..nv {
            let n: f64 = (0..3).map(|a| c.frame[a] * jd[a * nv + k]).sum();
            out[k] += n * -c.adhesion;
        }
    }
    Some(out)
}

fn jdotv(m: &Model, d: &Data, out: &mut [f64]) {
    let nv = m.nv;
    let mut row = 0;
    while row < d.ne {
        let id = d.efc_id[row];
        let e = &m.equalities[id];
        if !matches!(e.ty, EqType::Connect | EqType::Weld) {
            while row < d.ne && d.efc_id[row] == id {
                row += 1;
            }
            continue;
        }
        let (p1, p2, b1, b2) = anchors(m, d, e);
        let weld = e.ty == EqType::Weld;
        let (jd1p, jd1r) = smooth::jac_dot(m, d, p1, b1);
        let (jd2p, jd2r) = smooth::jac_dot(m, d, p2, b2);
        // Summed over the two bodies' merged chains when sparse.
        let chain = is_sparse(m).then(|| merge_chain(m, b1, b2, false));
        let mv = |j: &[f64]| -> V3 {
            std::array::from_fn(|a| {
                let row = &j[a * nv..(a + 1) * nv];
                match &chain {
                    Some(ind) => {
                        let v: Vec<f64> = ind.iter().map(|&k| row[k]).collect();
                        mj_dot_sparse(&v, &d.qvel, ind)
                    }
                    None => mj_dot(row, &d.qvel, nv),
                }
            })
        };
        let (jdv1, jdv2) = (mv(&jd1p), mv(&jd2p));
        for a in 0..3 {
            out[row + a] -= jdv1[a] - jdv2[a];
        }
        row += 3;
        if weld {
            let data = &e.data;
            let torquescale = data[10];
            let (jrdv1, jrdv2) = (mv(&jd1r), mv(&jd2r));
            let (q0r, negq1, qdot0r, negqdot1);
            let w1 = [d.cvel[b1][0], d.cvel[b1][1], d.cvel[b1][2]];
            let w2 = [d.cvel[b2][0], d.cvel[b2][1], d.cvel[b2][2]];
            if !e.sites {
                let relpose = [data[6], data[7], data[8], data[9]];
                q0r = quat_mul(d.xquat[b1], relpose);
                negq1 = quat_neg(d.xquat[b2]);
                qdot0r = quat_mul(deriv_quat(d.xquat[b1], w1), relpose);
                negqdot1 = quat_neg(deriv_quat(d.xquat[b2], w2));
            } else {
                let o2 = e.obj2.unwrap_or(0);
                q0r = quat_mul(d.xquat[b1], m.sites[e.obj1].quat);
                let qs1 = quat_mul(d.xquat[b2], m.sites[o2].quat);
                negq1 = quat_neg(qs1);
                qdot0r = deriv_quat(q0r, w1);
                negqdot1 = quat_neg(deriv_quat(qs1, w2));
            }
            let domega = sub(w1, w2);
            let djrdv = sub(jrdv1, jrdv2);
            let t1 = quat_mul(quat_mul_axis(negqdot1, domega), q0r);
            let t2 = quat_mul(quat_mul_axis(negq1, djrdv), q0r);
            let t3 = quat_mul(quat_mul_axis(negq1, domega), qdot0r);
            for a in 0..3 {
                out[row + a] -= 0.5 * (t1[1 + a] + t2[1 + a] + t3[1 + a]) * torquescale;
            }
            row += 3;
        }
    }
}

/// Forces and states of every row for `jar = J·qacc − aref`, and the cost
/// (`mj_constraintUpdate_impl`).
pub fn update(d: &mut Data, jar: &[f64]) -> f64 {
    let n = d.efc_pos.len();
    let (ne, nf) = (d.ne, d.nf);
    let mut s = 0.0;
    for i in 0..n {
        d.efc_force[i] = -d.efc_d[i] * jar[i];
    }
    let mut i = 0;
    while i < n {
        let (dd, r, fl) = (d.efc_d[i], d.efc_r[i], d.efc_frictionloss[i]);
        if i < ne {
            s += 0.5 * dd * jar[i] * jar[i];
            d.efc_state[i] = EfcState::Quadratic;
            i += 1;
            continue;
        }
        // A tendon's frictional bends together (`updateCapstanFriction`).
        if i < ne + nf && d.efc_type[i] == EfcType::FrictionCapstan {
            let b = super::capstan::block(d, i);
            let state = if b.taut() {
                let (f, cost) = b.force(&jar[i..], &d.efc_r[i..]);
                d.efc_force[i..i + b.m].copy_from_slice(&f[..b.m]);
                s += cost;
                EfcState::Cone
            } else {
                d.efc_force[i..i + b.m].fill(0.0);
                EfcState::Satisfied
            };
            d.efc_state[i..i + b.m].fill(state);
            i += b.m;
            continue;
        }
        if i < ne + nf {
            if jar[i] <= -r * fl {
                s += -0.5 * r * fl * fl - fl * jar[i];
                d.efc_force[i] = fl;
                d.efc_state[i] = EfcState::LinearNeg;
            } else if jar[i] >= r * fl {
                s += -0.5 * r * fl * fl + fl * jar[i];
                d.efc_force[i] = -fl;
                d.efc_state[i] = EfcState::LinearPos;
            } else {
                s += 0.5 * dd * jar[i] * jar[i];
                d.efc_state[i] = EfcState::Quadratic;
            }
            i += 1;
            continue;
        }
        if d.efc_type[i] != EfcType::ContactElliptic {
            if jar[i] >= 0.0 {
                d.efc_force[i] = 0.0;
                d.efc_state[i] = EfcState::Satisfied;
            } else {
                s += 0.5 * dd * jar[i] * jar[i];
                d.efc_state[i] = EfcState::Quadratic;
            }
            i += 1;
            continue;
        }
        let id = d.efc_id[i];
        let (mu, fr, dim) = (
            d.contacts[id].mu,
            d.contacts[id].friction,
            d.contacts[id].dim,
        );
        let mut u = [0.0; 6];
        u[0] = jar[i] * mu;
        for j in 1..dim {
            u[j] = jar[i + j] * fr[j - 1];
        }
        let nn = u[0];
        let t = mj_norm(&u[1..dim]);
        let state;
        if nn >= mu * t || (t <= 0.0 && nn >= 0.0) {
            for j in 0..dim {
                d.efc_force[i + j] = 0.0;
            }
            state = EfcState::Satisfied;
        } else if mu * nn + t <= 0.0 || (t <= 0.0 && nn < 0.0) {
            for j in 0..dim {
                s += 0.5 * d.efc_d[i + j] * jar[i + j] * jar[i + j];
            }
            state = EfcState::Quadratic;
        } else {
            let dm = dd / (mu * mu * (1.0 + mu * mu));
            let nmt = nn - mu * t;
            s += 0.5 * dm * nmt * nmt;
            d.efc_force[i] = -dm * nmt * mu;
            for j in 1..dim {
                d.efc_force[i + j] = -d.efc_force[i] * (u[j] / t) * fr[j - 1];
            }
            state = EfcState::Cone;
        }
        for j in 0..dim {
            d.efc_state[i + j] = state;
        }
        i += dim;
    }
    s
}

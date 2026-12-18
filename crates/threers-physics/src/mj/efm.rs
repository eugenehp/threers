//! MuJoCo's implicit effective metric (`mjd_effBuild` and friends in
//! `engine_derivative.c`): with the CG solver and an implicit integrator,
//! flex stiffness is folded into the metric the constraint solver works in,
//! `M̃ = M + (h² + h·damping)·K`, so a stiff flex steps stably. The solver
//! then measures `M̃·a` instead of `M·a`, preconditions with `M̃`'s 3×3
//! vertex blocks (or a constant bending factor), and the smooth force is
//! shifted by `c = −h·K·v`; the integrator takes the solver's acceleration
//! as it is (`mj_implicitSkip`).

use super::flex::{cell_nodes, face_nodes};
use super::math::*;
use super::model::*;
use super::sparse;
use super::Data;
use threers::loaders::robot::{Integrator, SolverKind};

/// A compressed-row matrix over the dofs.
#[derive(Debug, Clone, Default)]
pub struct Csr {
    pub rownnz: Vec<usize>,
    pub rowadr: Vec<usize>,
    pub colind: Vec<usize>,
    pub val: Vec<f64>,
}

/// This step's metric (`d->efm_*`).
#[derive(Debug, Clone, Default)]
pub struct Efm {
    /// The smooth-force shift `c = −h·K·v`.
    pub c: Vec<f64>,
    /// Each interpolated element's corotated stiffness `Rᵀ·K·R` (per flex,
    /// per element, unscaled), `flexelem_krot`.
    pub krot: Vec<Vec<Vec<f64>>>,
    /// `K` assembled (`efm_K_*`), when any stiffness assembles.
    pub csr: Option<Csr>,
    /// `M + K`'s 3×3 diagonal blocks, factored, at their first dof.
    pub blocks: Vec<(usize, Vec<f64>)>,
}

/// The constant factor of `M + (h² + h·damping)·K_bend` over cloths'
/// unpinned vertices (`m->efm0_*`), for bending-only models.
#[derive(Debug, Clone)]
pub struct Efm0 {
    pub dofid: Vec<usize>,
    pub factor: sparse::Factor,
}

/// `mj_flexCG`: CG, an implicit integrator, pyramidal cones, no sleep, and
/// some flex stiffness.
pub fn flex_cg(m: &Model) -> bool {
    m.opt.solver == SolverKind::CG
        && matches!(m.opt.integrator, Integrator::Implicit | Integrator::ImplicitFast)
        && m.opt.cone != Cone::Elliptic
        && !m.opt.sleep
        && (implicit_stiffness(m) || m.flexes.iter().any(|f| !f.rigid && f.exact.passive))
}

fn implicit_stiffness(m: &Model) -> bool {
    m.flexes.iter().any(|f| {
        if f.rigid {
            return false;
        }
        if f.order > 0 {
            return f.edge_equality != 3 && f.cell_stiffness.first().is_some_and(|k| k[0] != 0.0);
        }
        (f.dim == 2 && !f.bending.is_empty())
            || (f.dim >= 2 && f.stiffness.first().is_some_and(|k| *k != 0.0))
    })
}

/// `flexInterp_processed`.
fn interp_processed(f: &super::flex::Flex) -> bool {
    f.order > 0
        && !f.rigid
        && f.cell_stiffness.first().is_some_and(|k| k[0] != 0.0)
        && f.edge_equality != 3
}

/// `mjd_flexInterpAssemblable`: every node a three-slide body (or fixed).
fn interp_assemblable(m: &Model) -> bool {
    for f in &m.flexes {
        if !interp_processed(f) {
            continue;
        }
        for &b in &f.nodebody {
            let n = m.bodies[b].dofnum;
            if n == 0 {
                continue;
            }
            if m.body_simple[b] != 2 || n != 3 {
                return false;
            }
        }
    }
    true
}

/// `flexStiff_active`.
fn stiff_active(f: &super::flex::Flex, bend: bool, stretch: bool) -> bool {
    if f.order > 0 || f.rigid || f.dim < 2 {
        return false;
    }
    (bend && !f.bending.is_empty()) || (stretch && f.stiffness.first().is_some_and(|k| *k != 0.0))
}

/// `mjd_flexStiff_any`.
fn stiff_any(m: &Model, interp: bool) -> bool {
    m.flexes.iter().any(|f| {
        (interp && interp_processed(f))
            || (f.order == 0 && !f.rigid && f.dim >= 2 && f.stiffness.first().is_some_and(|k| *k != 0.0))
    })
}

/// An element's nodes (cell or face) and the element count.
fn elem_nodes(f: &super::flex::Flex, fe: usize) -> Vec<usize> {
    if f.shell {
        face_nodes(f.order, f.cellnum, fe).0
    } else {
        let [_, cy, cz] = f.cellnum;
        cell_nodes(f.order, f.cellnum, [fe / (cy * cz), (fe / cz) % cy, fe % cz])
    }
}

/// `mji_mulMatMat3`.
fn mm3(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[3 * i + j] = a[3 * i] * b[j] + a[3 * i + 1] * b[3 + j] + a[3 * i + 2] * b[6 + j];
        }
    }
    r
}

/// `mji_mulMatTMat3`: `aᵀ·b`.
fn mtm3(a: &[f64; 9], b: &[f64; 9]) -> [f64; 9] {
    let mut r = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            r[3 * i + j] = a[i] * b[j] + a[3 + i] * b[3 + j] + a[6 + i] * b[6 + j];
        }
    }
    r
}

/// The corotated stiffness of every interpolated element (`mjd_flexInterp_kernel`
/// in caching mode, unscaled).
fn cache_krot(m: &Model, d: &Data) -> Vec<Vec<Vec<f64>>> {
    let mut out = vec![Vec::new(); m.flexes.len()];
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.order == 0 || f.rigid || f.cell_stiffness.first().is_none_or(|k| k[0] == 0.0) || f.edge_equality == 3 {
            continue;
        }
        let xpos = super::flex::node_state(m, d, fi, false).0;
        let mut cache = Vec::with_capacity(f.cell_stiffness.len());
        for (fe, k) in f.cell_stiffness.iter().enumerate() {
            if k[0] == 0.0 {
                cache.push(Vec::new());
                continue;
            }
            let g = elem_nodes(f, fe);
            let npe = g.len();
            let de = 3 * npe;
            let xc: Vec<V3> = g.iter().map(|&n| xpos[n]).collect();
            let quat = super::flex::element_rotation(f, &xc, fe);
            let r = quat_to_mat(quat);
            let rt = [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]];
            let mut kr = vec![0.0; de * de];
            for a in 0..npe {
                for b in 0..npe {
                    let mut blk = [0.0; 9];
                    let adr = (3 * a) * (3 * npe) + 3 * b;
                    for rr in 0..3 {
                        for c in 0..3 {
                            blk[3 * rr + c] = k[adr + rr * (3 * npe) + c];
                        }
                    }
                    let tmp = mm3(&blk, &r);
                    let blk = mm3(&rt, &tmp);
                    let o = (3 * a) * de + 3 * b;
                    for rr in 0..3 {
                        for c in 0..3 {
                            kr[o + rr * de + c] = 1.0 * blk[3 * rr + c];
                        }
                    }
                }
            }
            cache.push(kr);
        }
        out[fi] = cache;
    }
    out
}

/// `res += (s1 + s2·damping)·JᵀK_rot J·vec` over the interpolated flexes
/// (`mjd_flexInterp_mul` with the cache).
fn interp_mul(m: &Model, d: &Data, res: &mut [f64], vec: &[f64], s1: f64, s2: f64, krot: &[Vec<Vec<f64>>]) {
    let nv = m.nv;
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.order == 0 || f.rigid || f.cell_stiffness.first().is_none_or(|k| k[0] == 0.0) || f.edge_equality == 3 {
            continue;
        }
        let scale = s1 + s2 * f.damping;
        if scale == 0.0 {
            continue;
        }
        let xpos = super::flex::node_state(m, d, fi, false).0;
        let fast = f.centered && f.nodebody.iter().all(|&b| m.body_simple[b] == 2);
        for (fe, k) in f.cell_stiffness.iter().enumerate() {
            if k[0] == 0.0 {
                continue;
            }
            let g = elem_nodes(f, fe);
            let npe = g.len();
            let de = 3 * npe;
            let kc: Vec<f64> = krot[fi][fe].iter().map(|x| scale * x).collect();
            if fast {
                let tmp: Vec<V3> = g
                    .iter()
                    .map(|&n| {
                        let b = f.nodebody[n];
                        let a = m.bodies[b].dofadr;
                        mat_vec(&d.xmat[b], [vec[a], vec[a + 1], vec[a + 2]])
                    })
                    .collect();
                for a in 0..npe {
                    let b = f.nodebody[g[a]];
                    let mut row = [0.0; 3];
                    for bb in 0..npe {
                        let adr = (3 * a) * de + 3 * bb;
                        for r in 0..3 {
                            for c in 0..3 {
                                row[r] += kc[adr + r * de + c] * tmp[bb][c];
                            }
                        }
                    }
                    let l = mat_t_vec(&d.xmat[b], row);
                    let dof = m.bodies[b].dofadr;
                    for r in 0..3 {
                        res[dof + r] += l[r];
                    }
                }
            } else {
                // `addJTBJ_mulSparse` over the nodes' Jacobians.
                let mut rows: Vec<(Vec<usize>, Vec<f64>)> = Vec::with_capacity(de);
                for &n in &g {
                    let b = f.nodebody[n];
                    let chain = super::constraint::body_chain_pub(m, b);
                    let (jp, _) = super::smooth::jac(m, d, xpos[n], b);
                    for r in 0..3 {
                        rows.push((chain.clone(), chain.iter().map(|&c| jp[r * nv + c]).collect()));
                    }
                }
                let jv: Vec<f64> = rows
                    .iter()
                    .map(|(c, v)| {
                        let mut s = 0.0;
                        for (k, &col) in c.iter().enumerate() {
                            s += v[k] * vec[col];
                        }
                        s
                    })
                    .collect();
                for (i, (c, v)) in rows.iter().enumerate() {
                    let bjv = mj_dot(&kc[i * de..(i + 1) * de], &jv, de);
                    for (k, &col) in c.iter().enumerate() {
                        res[col] += v[k] * bjv;
                    }
                }
            }
        }
    }
}

/// `res += (s1 + s2·damping)·K_bend·vec` (`mjd_flexBend_mul`).
fn bend_mul(m: &Model, d: &Data, res: &mut [f64], vec: &[f64], s1: f64, s2: f64) {
    for f in &m.flexes {
        if f.order > 0 || f.rigid || f.dim != 2 || f.bending.is_empty() {
            continue;
        }
        let scale = s1 + s2 * f.damping;
        if scale == 0.0 {
            continue;
        }
        let b = &f.bending;
        for (e, ed) in f.edges.iter().enumerate() {
            let fl = f.flaps[e];
            if fl[1] == -1 {
                continue;
            }
            let v = [ed[0], ed[1], fl[0] as usize, fl[1] as usize];
            for i in 0..4 {
                let bi = f.vertbody[v[i]];
                if m.bodies[bi].dofnum == 0 {
                    continue;
                }
                let mut vw = [0.0; 3];
                for j in 0..4 {
                    let bj = f.vertbody[v[j]];
                    if m.bodies[bj].dofnum == 0 {
                        continue;
                    }
                    let a = m.bodies[bj].dofadr;
                    let wj = mat_vec(&d.xmat[bj], [vec[a], vec[a + 1], vec[a + 2]]);
                    let q = b[17 * e + 4 * i + j];
                    for x in 0..3 {
                        vw[x] += q * wj[x];
                    }
                }
                let vl = mat_t_vec(&d.xmat[bi], vw);
                let dof = m.bodies[bi].dofadr;
                for x in 0..3 {
                    res[dof + x] += scale * vl[x];
                }
            }
        }
    }
}

const STRETCH_EDGES: [[[usize; 2]; 6]; 2] = [
    [[1, 2], [2, 0], [0, 1], [0, 0], [0, 0], [0, 0]],
    [[0, 1], [1, 2], [2, 0], [2, 3], [0, 3], [1, 3]],
];

/// A standard flex element's metric, unpacked.
fn metric(k: &[f64], t: usize, nedge: usize) -> [f64; 36] {
    let mut mt = [0.0; 36];
    let mut id = 0;
    for a in 0..nedge {
        for b in a..nedge {
            mt[nedge * a + b] = k[21 * t + id];
            mt[nedge * b + a] = k[21 * t + id];
            id += 1;
        }
    }
    mt
}

/// The element's edge tensions, the compressive ones dropped.
fn tensions(m: &Model, d: &Data, fi: usize, t: usize, mt: &[f64; 36], nedge: usize) -> [f64; 6] {
    let f = &m.flexes[fi];
    let mut me = [0.0; 6];
    for e in 0..nedge {
        for a in 0..nedge {
            let idx = f.elemedge[t * nedge + a];
            let (l, l0) = (d.flexedge_length[fi][idx], f.edge_length0[idx]);
            me[e] += mt[nedge * e + a] * (l * l - l0 * l0);
        }
        me[e] = me[e].max(0.0);
    }
    me
}

/// `res += (s1 + s2·damping)·K_stretch·vec` (`mjd_flexStretch_mul`).
fn stretch_mul(m: &Model, d: &Data, res: &mut [f64], vec: &[f64], s1: f64, s2: f64) {
    for (fi, f) in m.flexes.iter().enumerate() {
        if f.order > 0 || f.rigid || f.dim < 2 || f.stiffness.first().is_none_or(|k| *k == 0.0) {
            continue;
        }
        let scale = s1 + s2 * f.damping;
        if scale == 0.0 {
            continue;
        }
        let dim = f.dim;
        let nedge = if dim == 2 { 3 } else { 6 };
        let edges = &STRETCH_EDGES[dim - 2];
        let xpos = &d.flexvert_xpos[fi];
        for t in 0..f.elem.len() / (dim + 1) {
            let vert = &f.elem[(dim + 1) * t..(dim + 1) * (t + 1)];
            let mut dvec = [[0.0; 3]; 6];
            let mut dw = [[0.0; 3]; 6];
            let mut g = [0.0; 6];
            for e in 0..nedge {
                let (v0, v1) = (vert[edges[e][0]], vert[edges[e][1]]);
                let (b0, b1) = (f.vertbody[v0], f.vertbody[v1]);
                let w = |b: usize| -> V3 {
                    if m.bodies[b].dofnum == 0 {
                        return [0.0; 3];
                    }
                    let a = m.bodies[b].dofadr;
                    mat_vec(&d.xmat[b], [vec[a], vec[a + 1], vec[a + 2]])
                };
                let (w0, w1) = (w(b0), w(b1));
                for x in 0..3 {
                    dvec[e][x] = xpos[v0][x] - xpos[v1][x];
                    dw[e][x] = w0[x] - w1[x];
                    g[e] += dvec[e][x] * dw[e][x];
                }
            }
            let mt = metric(&f.stiffness, t, nedge);
            let me = tensions(m, d, fi, t, &mt, nedge);
            for e in 0..nedge {
                let mut coef = 0.0;
                for a in 0..nedge {
                    coef += mt[nedge * e + a] * g[a];
                }
                coef *= 2.0 * scale;
                let (b0, b1) = (f.vertbody[vert[edges[e][0]]], f.vertbody[vert[edges[e][1]]]);
                let mut rw = [0.0; 3];
                for x in 0..3 {
                    rw[x] = coef * dvec[e][x] + scale * me[e] * dw[e][x];
                }
                if m.bodies[b0].dofnum > 0 {
                    let rl = mat_t_vec(&d.xmat[b0], rw);
                    for x in 0..3 {
                        res[m.bodies[b0].dofadr + x] += rl[x];
                    }
                }
                if m.bodies[b1].dofnum > 0 {
                    let rl = mat_t_vec(&d.xmat[b1], rw);
                    for x in 0..3 {
                        res[m.bodies[b1].dofadr + x] -= rl[x];
                    }
                }
            }
        }
    }
}

/// `mjd_flexStiff_assemble`: `K = (s1 + s2·damping)·(K_bend + K_stretch)`
/// (and the interpolated flexes' negated corotated blocks, given `krot`)
/// into dof-level CSR; `None` when no vertex takes part.
#[allow(clippy::too_many_arguments)]
pub fn assemble(
    m: &Model,
    d: &Data,
    s1: f64,
    s2: f64,
    bend: bool,
    stretch: bool,
    contact: bool,
    krot: Option<&[Vec<Vec<f64>>]>,
) -> Option<Csr> {
    let nv = m.nv;
    // Slots: participating vertices (flex order), then interpolated nodes.
    let mut vslot: Vec<Vec<Option<usize>>> = m.flexes.iter().map(|f| vec![None; f.vertbody.len()]).collect();
    let mut nslot: Vec<Vec<Option<usize>>> = m.flexes.iter().map(|f| vec![None; f.nodebody.len()]).collect();
    let mut vdof: Vec<usize> = Vec::new();
    for (fi, f) in m.flexes.iter().enumerate() {
        if !participates(f, bend, stretch, contact) {
            continue;
        }
        for (v, &b) in f.vertbody.iter().enumerate() {
            if m.bodies[b].dofnum == 3 {
                vslot[fi][v] = Some(vdof.len());
                vdof.push(m.bodies[b].dofadr);
            }
        }
    }
    if krot.is_some() {
        for (fi, f) in m.flexes.iter().enumerate() {
            if !interp_processed(f) {
                continue;
            }
            for (n, &b) in f.nodebody.iter().enumerate() {
                if m.bodies[b].dofnum == 3 {
                    nslot[fi][n] = Some(vdof.len());
                    vdof.push(m.bodies[b].dofadr);
                }
            }
        }
    }
    let nvert = vdof.len();
    if nvert == 0 {
        return None;
    }
    let mut cand: Vec<Vec<usize>> = vec![Vec::new(); nvert];
    for (fi, f) in m.flexes.iter().enumerate() {
        if !stiff_active(f, bend, stretch) {
            continue;
        }
        let dim = f.dim;
        if bend && !f.bending.is_empty() {
            for (e, ed) in f.edges.iter().enumerate() {
                let fl = f.flaps[e];
                if fl[1] == -1 {
                    continue;
                }
                let v = [ed[0], ed[1], fl[0] as usize, fl[1] as usize];
                for i in 0..4 {
                    let Some(si) = vslot[fi][v[i]] else { continue };
                    for j in 0..4 {
                        if let Some(sj) = vslot[fi][v[j]] {
                            cand[si].push(sj);
                        }
                    }
                }
            }
        }
        if stretch && f.stiffness.first().is_some_and(|k| *k != 0.0) {
            for t in 0..f.elem.len() / (dim + 1) {
                let vert = &f.elem[(dim + 1) * t..(dim + 1) * (t + 1)];
                for i in 0..=dim {
                    let Some(si) = vslot[fi][vert[i]] else { continue };
                    for j in 0..=dim {
                        if let Some(sj) = vslot[fi][vert[j]] {
                            cand[si].push(sj);
                        }
                    }
                }
            }
        }
    }
    if krot.is_some() {
        for (fi, f) in m.flexes.iter().enumerate() {
            if !interp_processed(f) {
                continue;
            }
            for (fe, k) in f.cell_stiffness.iter().enumerate() {
                if k[0] == 0.0 {
                    continue;
                }
                let g = elem_nodes(f, fe);
                for &a in &g {
                    let Some(si) = nslot[fi][a] else { continue };
                    for &b in &g {
                        if let Some(sj) = nslot[fi][b] {
                            cand[si].push(sj);
                        }
                    }
                }
            }
        }
    }
    // Passive contacts make their vertices mutual neighbours.
    let passive: Vec<(Vec<usize>, usize)> = if contact {
        d.contacts
            .iter()
            .enumerate()
            .filter(|(_, c)| c.exclude == 4)
            .map(|(i, c)| (contact_slots(m, c, &vslot), i))
            .collect()
    } else {
        Vec::new()
    };
    for (cs, _) in &passive {
        for &a in cs {
            for &b in cs {
                cand[a].push(b);
            }
        }
    }
    // Per vertex: sorted by dof (insertion sort), unique.
    let mut neigh: Vec<Vec<usize>> = Vec::with_capacity(nvert);
    for c in &mut cand {
        for i in 1..c.len() {
            let key = c[i];
            let kd = vdof[key];
            let mut j = i;
            while j > 0 && vdof[c[j - 1]] > kd {
                c[j] = c[j - 1];
                j -= 1;
            }
            c[j] = key;
        }
        let mut u: Vec<usize> = Vec::new();
        for &x in c.iter() {
            if u.last() != Some(&x) {
                u.push(x);
            }
        }
        neigh.push(u);
    }
    let mut rownnz = vec![0usize; nv];
    for s in 0..nvert {
        for k in 0..3 {
            rownnz[vdof[s] + k] = 3 * neigh[s].len();
        }
    }
    let mut rowadr = vec![0usize; nv];
    for i in 1..nv {
        rowadr[i] = rowadr[i - 1] + rownnz[i - 1];
    }
    let nnz = rowadr[nv - 1] + rownnz[nv - 1];
    let mut colind = vec![0usize; nnz];
    for s in 0..nvert {
        for k in 0..3 {
            let mut adr = rowadr[vdof[s] + k];
            for &j in &neigh[s] {
                for c in 0..3 {
                    colind[adr] = vdof[j] + c;
                    adr += 1;
                }
            }
        }
    }
    let mut val = vec![0.0; nnz];
    let pos = |si: usize, sj: usize| neigh[si].iter().position(|&x| vdof[x] == vdof[sj]).unwrap();
    for (fi, f) in m.flexes.iter().enumerate() {
        if !stiff_active(f, bend, stretch) {
            continue;
        }
        let scale = s1 + s2 * f.damping;
        if scale == 0.0 {
            continue;
        }
        let dim = f.dim;
        let nvrt = dim + 1;
        let nedge = if dim == 2 { 3 } else { 6 };
        let edget = &STRETCH_EDGES[dim - 2];
        if bend && !f.bending.is_empty() {
            let b = &f.bending;
            for (e, ed) in f.edges.iter().enumerate() {
                let fl = f.flaps[e];
                if fl[1] == -1 {
                    continue;
                }
                let v = [ed[0], ed[1], fl[0] as usize, fl[1] as usize];
                for i in 0..4 {
                    let Some(si) = vslot[fi][v[i]] else { continue };
                    for j in 0..4 {
                        let Some(sj) = vslot[fi][v[j]] else { continue };
                        let q = scale * b[17 * e + 4 * i + j];
                        if q == 0.0 {
                            continue;
                        }
                        let p = pos(si, sj);
                        for k in 0..3 {
                            val[rowadr[vdof[si] + k] + 3 * p + k] += q;
                        }
                    }
                }
            }
        }
        if stretch && f.stiffness.first().is_some_and(|k| *k != 0.0) {
            let xpos = &d.flexvert_xpos[fi];
            for t in 0..f.elem.len() / nvrt {
                let vert = &f.elem[nvrt * t..nvrt * (t + 1)];
                let mut dvec = [[0.0; 3]; 6];
                for e in 0..nedge {
                    let (v0, v1) = (vert[edget[e][0]], vert[edget[e][1]]);
                    for x in 0..3 {
                        dvec[e][x] = xpos[v0][x] - xpos[v1][x];
                    }
                }
                let mt = metric(&f.stiffness, t, nedge);
                let me = tensions(m, d, fi, t, &mt, nedge);
                let sgn = |i: usize, a: usize| -> f64 {
                    if i == edget[a][0] {
                        1.0
                    } else if i == edget[a][1] {
                        -1.0
                    } else {
                        0.0
                    }
                };
                for i in 0..nvrt {
                    let Some(si) = vslot[fi][vert[i]] else { continue };
                    for j in 0..nvrt {
                        let Some(sj) = vslot[fi][vert[j]] else { continue };
                        let mut blk = [0.0; 9];
                        for a in 0..nedge {
                            let sa = sgn(i, a);
                            if sa == 0.0 {
                                continue;
                            }
                            for bb in 0..nedge {
                                let sb = sgn(j, bb);
                                if sb == 0.0 {
                                    continue;
                                }
                                let w = 2.0 * scale * mt[nedge * a + bb] * sa * sb;
                                for r in 0..3 {
                                    for c in 0..3 {
                                        blk[3 * r + c] += w * dvec[a][r] * dvec[bb][c];
                                    }
                                }
                            }
                        }
                        let mut geo = 0.0;
                        for a in 0..nedge {
                            let (sa, sb) = (sgn(i, a), sgn(j, a));
                            if sa == 0.0 || sb == 0.0 {
                                continue;
                            }
                            geo += me[a] * sa * sb;
                        }
                        geo *= scale;
                        blk[0] += geo;
                        blk[4] += geo;
                        blk[8] += geo;
                        let (bi, bj) = (f.vertbody[vert[i]], f.vertbody[vert[j]]);
                        let tmp = mm3(&blk, &d.xmat[bj]);
                        let blkd = mtm3(&d.xmat[bi], &tmp);
                        let p = pos(si, sj);
                        for k in 0..3 {
                            for c in 0..3 {
                                val[rowadr[vdof[si] + k] + 3 * p + c] += blkd[3 * k + c];
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(kr) = krot {
        for (fi, f) in m.flexes.iter().enumerate() {
            if !interp_processed(f) {
                continue;
            }
            let iscale = -(s1 + s2 * f.damping);
            if iscale == 0.0 {
                continue;
            }
            for (fe, k) in f.cell_stiffness.iter().enumerate() {
                if k[0] == 0.0 {
                    continue;
                }
                let g = elem_nodes(f, fe);
                let npe = g.len();
                let de = 3 * npe;
                let kb = &kr[fi][fe];
                for i in 0..npe {
                    let Some(si) = nslot[fi][g[i]] else { continue };
                    let bi = f.nodebody[g[i]];
                    for j in 0..npe {
                        let Some(sj) = nslot[fi][g[j]] else { continue };
                        let bj = f.nodebody[g[j]];
                        let mut kij = [0.0; 9];
                        for r in 0..3 {
                            for c in 0..3 {
                                kij[3 * r + c] = iscale * kb[(3 * i + r) * de + 3 * j + c];
                            }
                        }
                        let tmp = mm3(&kij, &d.xmat[bj]);
                        let blk = mtm3(&d.xmat[bi], &tmp);
                        let p = pos(si, sj);
                        for r in 0..3 {
                            for c in 0..3 {
                                val[rowadr[vdof[si] + r] + 3 * p + c] += blk[3 * r + c];
                            }
                        }
                    }
                }
            }
        }
    }
    // Passive contacts: `k·Jᵀ·J` over the normal row, in full.
    let mut dof2slot = vec![usize::MAX; nv];
    for (sl, &dof) in vdof.iter().enumerate() {
        for k in 0..3 {
            dof2slot[dof + k] = sl;
        }
    }
    for (cs, i) in &passive {
        if cs.is_empty() {
            continue;
        }
        let c = &d.contacts[*i];
        let k = contact_stiffness(m, d, c);
        if k <= 0.0 {
            continue;
        }
        let Some(jn) = normal_row(m, d, c) else { continue };
        let mut w = vec![0.0; 3 * nvert];
        for (dof, &x) in jn.iter().enumerate() {
            let sl = dof2slot[dof];
            if sl != usize::MAX && x != 0.0 {
                w[3 * sl + (dof - vdof[sl])] = x;
            }
        }
        for &a in cs {
            for &b in cs {
                let p = pos(a, b);
                for r in 0..3 {
                    for cc in 0..3 {
                        val[rowadr[vdof[a] + r] + 3 * p + cc] += s1 * k * w[3 * a + r] * w[3 * b + cc];
                    }
                }
            }
        }
    }
    Some(Csr { rownnz, rowadr, colind, val })
}

/// `flexMetric_participates`: stiffness, or passive contacts.
fn participates(f: &super::flex::Flex, bend: bool, stretch: bool, contact: bool) -> bool {
    stiff_active(f, bend, stretch) || (contact && f.exact.passive && !f.rigid && f.order == 0 && f.dim >= 2)
}

/// `flexPassiveContact_any`.
fn passive_any(m: &Model) -> bool {
    m.flexes.iter().any(|f| f.order == 0 && !f.rigid && f.dim >= 2 && f.exact.passive)
}

/// A contact side's flex vertices: the vertex, or the element's.
fn contact_verts(m: &Model, c: &super::constraint::Contact, side: usize) -> Vec<usize> {
    let Some(fi) = c.flex[side] else { return Vec::new() };
    let f = &m.flexes[fi];
    if let Some(v) = c.vert[side] {
        vec![v]
    } else if let Some(e) = c.elem[side] {
        let n = f.dim + 1;
        f.elem[n * e..n * (e + 1)].to_vec()
    } else {
        Vec::new()
    }
}

/// `contactFlexSlots`: the metric slots a passive contact couples.
fn contact_slots(m: &Model, c: &super::constraint::Contact, vslot: &[Vec<Option<usize>>]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for side in 0..2 {
        let Some(fi) = c.flex[side] else { continue };
        for v in contact_verts(m, c, side) {
            if let Some(sl) = vslot[fi][v]
                && !out.contains(&sl)
                && out.len() < 8
            {
                out.push(sl);
            }
        }
    }
    out
}

/// `mjd_flexContactStiffness`: `ω²·m_min`, the smallest mass among the
/// contact's three-slide vertices.
pub fn contact_stiffness(m: &Model, d: &Data, c: &super::constraint::Contact) -> f64 {
    let mut mmin = 0.0;
    for side in 0..2 {
        let Some(fi) = c.flex[side] else { continue };
        let f = &m.flexes[fi];
        for v in contact_verts(m, c, side) {
            let b = f.vertbody[v];
            if m.bodies[b].dofnum != 3 {
                continue;
            }
            let da = m.bodies[b].dofadr;
            let mv = d.m[da * m.nv + da];
            if mv > 0.0 && (mmin == 0.0 || mv < mmin) {
                mmin = mv;
            }
        }
    }
    5e7 * mmin
}

/// The contact's normal Jacobian row (frame row 0 times `J₂ − J₁`).
fn normal_row(m: &Model, d: &Data, c: &super::constraint::Contact) -> Option<Vec<f64>> {
    let nv = m.nv;
    let (jd, _) = c.jac_dif(m, d)?;
    Some((0..nv).map(|k| (0..3).map(|a| c.frame[a] * jd[a * nv + k]).sum()).collect())
}

/// `res += scale·Σ k·Jᵀ·J·vec` over the passive contacts (`mjd_flexContact_mul`).
fn contact_mul(m: &Model, d: &Data, res: &mut [f64], vec: &[f64], scale: f64) {
    for c in &d.contacts {
        if c.exclude != 4 {
            continue;
        }
        let k = contact_stiffness(m, d, c);
        if k <= 0.0 {
            continue;
        }
        let Some(jn) = normal_row(m, d, c) else { continue };
        let mut jv = 0.0;
        for (a, &x) in jn.iter().enumerate() {
            jv += x * vec[a];
        }
        let s = scale * k * jv;
        for (a, &x) in jn.iter().enumerate() {
            res[a] += s * x;
        }
    }
}

/// `mj_contactPassive`: each passive contact a spring along its normal,
/// `−k·dist`, into `qfrc_spring`.
pub fn contact_passive(m: &Model, d: &mut Data) {
    if !m.opt.contact || m.nv == 0 {
        return;
    }
    for i in 0..d.contacts.len() {
        if d.contacts[i].exclude != 4 {
            continue;
        }
        d.contacts[i].efc_address = None;
        let c = &d.contacts[i];
        let Some(jn) = normal_row(m, d, c) else {
            d.contacts[i].exclude = 3;
            continue;
        };
        let scl = -contact_stiffness(m, d, c) * c.dist;
        for (k, x) in jn.iter().enumerate() {
            d.qfrc_spring[k] += x * scl;
        }
    }
}

/// `mjd_effBuild`: this step's metric, or none.
pub fn build(m: &Model, d: &mut Data) {
    d.efm = None;
    if !flex_cg(m) {
        return;
    }
    let h = m.opt.timestep;
    let krot = cache_krot(m, d);
    let use_krot = interp_assemblable(m);
    let csr = if stiff_any(m, use_krot) || passive_any(m) {
        assemble(m, d, h * h, h, true, true, true, if use_krot { Some(&krot) } else { None })
    } else {
        None
    };
    let mut efm = Efm {
        c: vec![0.0; m.nv],
        krot,
        csr,
        blocks: Vec::new(),
    };
    if let Some(k) = &efm.csr {
        efm.blocks = blocks(m, d, k);
    }
    d.efm = Some(Box::new(efm));
    shift(m, d);
}

/// `effBlocks`: `M + K`'s 3×3 blocks on each covered vertex, factored.
fn blocks(m: &Model, d: &Data, k: &Csr) -> Vec<(usize, Vec<f64>)> {
    let nv = m.nv;
    let mut out = Vec::new();
    let mut i = 0;
    while i < nv {
        if k.rownnz[i] == 0 {
            i += 1;
            continue;
        }
        let mut bk = vec![0.0; 9];
        for r in 0..3 {
            let row = i + r;
            // `M`'s lower triangle with its diagonal.
            for &c in d.m_rows[row].iter().chain(std::iter::once(&row)) {
                if c >= i && c < i + 3 {
                    bk[3 * r + (c - i)] += d.m[row * nv + c];
                }
            }
            for a in k.rowadr[row]..k.rowadr[row] + k.rownnz[row] {
                let c = k.colind[a];
                if c >= i && c < i + 3 {
                    bk[3 * r + (c - i)] += k.val[a];
                }
            }
        }
        chol_factor(&mut bk, 3, MINVAL);
        out.push((i, bk));
        i += 3;
    }
    out
}

/// `mjd_effMulAdd`: `res += K·vec`.
pub fn mul_add(m: &Model, d: &Data, res: &mut [f64], vec: &[f64]) {
    let Some(e) = &d.efm else { return };
    let h = m.opt.timestep;
    if let Some(k) = &e.csr {
        for i in 0..m.nv {
            let n = k.rownnz[i];
            if n == 0 {
                continue;
            }
            let a = k.rowadr[i];
            res[i] += mj_dot_sparse(&k.val[a..a + n], vec, &k.colind[a..a + n]);
        }
    }
    if e.csr.is_none() {
        bend_mul(m, d, res, vec, h * h, h);
    }
    if e.csr.is_none() || !interp_assemblable(m) {
        interp_mul(m, d, res, vec, -(h * h), -h, &e.krot);
    }
}

/// `effBlockApply`: `M⁻¹` on the dofs no factor covers, the blocks (or the
/// constant bending factor) on the rest.
fn block_apply(m: &Model, d: &Data, b: &[f64]) -> Vec<f64> {
    let e = d.efm.as_ref().unwrap();
    let rhs = b.to_vec();
    let mut x = rhs.clone();
    let bend = m.efm0.as_ref().filter(|_| e.blocks.is_empty());
    for (i, _) in &e.blocks {
        x[*i..*i + 3].iter_mut().for_each(|v| *v = 0.0);
    }
    if let Some(f) = bend {
        for &k in &f.dofid {
            x[k] = 0.0;
        }
    }
    solve_ld(&d.qld, &d.qld_diaginv, &d.m_rows, &mut x);
    for (i, l) in &e.blocks {
        let s = chol_solve(l, &rhs[*i..*i + 3], 3);
        x[*i..*i + 3].copy_from_slice(&s);
    }
    if let Some(f) = bend {
        let r: Vec<f64> = f.dofid.iter().map(|&k| rhs[k]).collect();
        let z = f.factor.solve(&f.factor.l, &r);
        for (i, &k) in f.dofid.iter().enumerate() {
            x[k] = z[i];
        }
    }
    x
}

/// `mjd_effPrec`.
pub fn prec(m: &Model, d: &Data, b: &[f64]) -> Vec<f64> {
    if d.efm.is_some() {
        return block_apply(m, d, b);
    }
    let mut x = b.to_vec();
    solve_ld(&d.qld, &d.qld_diaginv, &d.m_rows, &mut x);
    x
}

/// `mjd_effSolve`: `(M + K)·x = b` by conjugate gradients preconditioned
/// with the blocks, to `opt.tolerance` relative.
pub fn solve(m: &Model, d: &mut Data, b: &[f64]) -> Vec<f64> {
    let nv = m.nv;
    if d.efm.is_none() {
        return prec(m, d, b);
    }
    let mut r = b.to_vec();
    let mut x = vec![0.0; nv];
    let bn = mj_dot(&r, &r, nv);
    if bn > MINVAL {
        let tol = m.opt.tolerance * m.opt.tolerance * bn;
        let mut z = block_apply(m, d, &r);
        let mut p = z.clone();
        let mut rz = mj_dot(&r, &z, nv);
        for _ in 0..m.opt.iterations {
            let mut ap = super::smooth::mul_sym(&d.m, &d.m_rows, &p);
            mul_add(m, d, &mut ap, &p);
            let pap = mj_dot(&p, &ap, nv);
            if pap <= 0.0 {
                break;
            }
            let alpha = rz / pap;
            for i in 0..nv {
                x[i] += p[i] * alpha;
                r[i] += ap[i] * -alpha;
            }
            if mj_dot(&r, &r, nv) < tol {
                break;
            }
            z = block_apply(m, d, &r);
            let rznew = mj_dot(&r, &z, nv);
            let beta = rznew / rz;
            for i in 0..nv {
                p[i] = z[i] + p[i] * beta;
            }
            rz = rznew;
        }
    }
    x
}

/// `mjd_effShift`: `c = −h·K·qvel`.
pub fn shift(m: &Model, d: &mut Data) {
    let Some(e) = d.efm.as_ref() else { return };
    let h = m.opt.timestep;
    let mut c = vec![0.0; m.nv];
    let qvel = d.qvel.clone();
    interp_mul(m, d, &mut c, &qvel, h, 0.0, &e.krot);
    bend_mul(m, d, &mut c, &qvel, -h, 0.0);
    stretch_mul(m, d, &mut c, &qvel, -h, 0.0);
    contact_mul(m, d, &mut c, &qvel, -h);
    d.efm.as_mut().unwrap().c = c;
}

/// `setEfm0Factor`: the constant factor of `M + (h² + h·d)·K_bend` over
/// cloths' unpinned vertices, when bending is the only stiffness.
pub fn set_const(m: &mut Model, d: &Data) {
    m.efm0 = None;
    let h = m.opt.timestep;
    let mut dofid = Vec::new();
    for f in &m.flexes {
        if f.order > 0 || f.rigid || f.dim != 2 || f.bending.is_empty() {
            continue;
        }
        for &b in &f.vertbody {
            if m.bodies[b].dofnum == 3 {
                let a = m.bodies[b].dofadr;
                dofid.extend([a, a + 1, a + 2]);
            }
        }
    }
    let nbd = dofid.len();
    if nbd == 0 {
        return;
    }
    let Some(k) = assemble(m, d, h * h, h, true, false, false, None) else { return };
    let mut dofrow = vec![usize::MAX; m.nv];
    for (r, &dd) in dofid.iter().enumerate() {
        dofrow[dd] = r;
    }
    let mut lower: Vec<Vec<(usize, f64)>> = vec![Vec::new(); nbd];
    let mut upper: Vec<Vec<usize>> = vec![Vec::new(); nbd];
    for (r, &dof) in dofid.iter().enumerate() {
        let mut diag = 0.0;
        for c in 0..k.rownnz[dof] {
            let adr = k.rowadr[dof] + c;
            let rc = dofrow[k.colind[adr]];
            if rc == usize::MAX || (rc as i64 - r as i64) % 3 != 0 {
                continue;
            }
            if rc < r {
                lower[r].push((rc, k.val[adr]));
            } else if rc > r {
                upper[r].push(rc);
            } else {
                diag = k.val[adr];
            }
        }
        let body = m.dofs[dof].body;
        lower[r].push((r, m.bodies[body].mass + m.dofs[dof].armature + diag));
    }
    let mut factor = sparse::Factor::symbolic(&upper);
    factor.numeric(&lower, MINVAL);
    m.efm0 = Some(Efm0 { dofid, factor });
}

//! Flex contact by IPC (`engine_ipc.c`), a mode of the discrete
//! integrator: the step minimizes the incremental potential over the
//! flexes' points and every other tree, without penetration. Each outer
//! iteration linearizes the pairs at the committed position, runs one
//! discrete solve with them as frictionless rows (an augmented Lagrangian,
//! no barrier), searches the result's merit along the line, updates the
//! multipliers, and advances the committed position as far as conservative
//! advancement allows. Friction lags a step, in the metric.

use super::ccd::{self, Pair, PairType, Sweep, Topo};
use super::collision;
use super::constraint::{self, EfcState, EfcType};
use super::efm::{self, Rank1};
use super::flex::{self, Flex};
use super::math::*;
use super::model::*;
use super::{efm_flex, island, rod, smooth, solver, Data};
use std::collections::HashMap;
use threers::loaders::robot::{Integrator, SolverKind};

/// Quiet updates before a pair never loaded is dropped, and one that was.
const ASET_AGE: i32 = 25;
const EVICT: i32 = 44;
/// How a quiet pair's stiffness decays with each update.
const DECAY: f64 = 0.9;
const CNT_CAP: i32 = 610;
/// The least advance that counts, and how many without one end the step.
const ALPHA_LB: f64 = 1e-6;
const STALL_MAX: usize = 64;
/// How long new pairs of ropes may hold the advance.
const HOLD_MAX: usize = 16;
const OUTER_CAP: usize = 1024;
const WS_TOL: f64 = 1e-8;
/// A pair rests while its gap exceeds its standoff by this part of it.
const FRIC_REST: f64 = 0.1;
const ADH_PEAK: f64 = 0.25;
/// One-sided adhesion's C¹ taper: no weight at or below this cosine
/// between the face and the contact, full weight from `ADH_SIDE_COS_HI`
/// (`IPC_ADH_SIDE_COS_LO`, `_HI`).
const ADH_SIDE_COS_LO: f64 = 0.0;
const ADH_SIDE_COS_HI: f64 = 0.4;

/// `ipc_adhSideWeight`: the smoothstep between the two.
fn adh_side_weight(cos_align: f64) -> f64 {
    let (lo, hi) = (ADH_SIDE_COS_LO, ADH_SIDE_COS_HI);
    if cos_align <= lo {
        return 0.0;
    }
    if cos_align >= hi {
        return 1.0;
    }
    let t = (cos_align - lo) / (hi - lo);
    t * t * (3.0 - 2.0 * t)
}
const ADH_SELF_COS: f64 = 0.5;
const ADH_OUTER_CAP: usize = 64;
const ELASTIC_MU_SCALE: f64 = 20.0;
/// The gap midsurfaces rest at, no more than the thinner radius, and the
/// band pairs are seen in.
const DELTACAP: f64 = 1e-3;
const GHAT: f64 = 3.0 * DELTACAP;
/// The step has converged below this speed.
const VEL_TOL: f64 = 0.05;
/// `mjFLEXCONTACT_OMEGA2`, `mjFLEXCONTACT_VSLIP`.
const OMEGA2: f64 = 5e7;
const VSLIP: f64 = 1e-3;

/// `mj_isIPC`.
pub fn is_ipc(m: &Model) -> bool {
    m.opt.ipc || m.flexes.iter().any(|f| f.exact.ipc)
}

/// `ipcSkipConstraint`: whether the step takes the constraint stage over.
pub fn owns_constraints(m: &Model) -> bool {
    is_ipc(m) && (0..m.flexes.len()).any(|f| ccd::owns_flex(m, f))
}

/// What IPC asks of the model (`mj_checkDiscrete`, and `mj_ipc`'s own
/// errors).
pub fn check(m: &Model) -> Result<(), String> {
    if !is_ipc(m) {
        return Ok(());
    }
    let o = &m.opt;
    if o.integrator != Integrator::Discrete {
        return Err("IPC flex contact requires integrator='discrete'".into());
    }
    if o.solver == SolverKind::PGS {
        return Err("IPC flex contact requires solver='Newton' or 'CG'".into());
    }
    if o.fwdinv {
        return Err(
            "IPC flex contact does not support flag fwdinv: inverse dynamics is not available"
                .into(),
        );
    }
    if o.sleep {
        return Err("IPC flex contact does not support flag sleep".into());
    }
    Layout::new(m).map(|_| ())
}

/// The points and dofs the step works on, fixed with the model.
struct Layout {
    /// The flexes whose contacts are IPC's, and each one's first point and
    /// first lattice node (none unless interpolated).
    flist: Vec<usize>,
    fxadr: Vec<usize>,
    fnadr: Vec<Option<usize>>,
    has1d: bool,
    has_interp: bool,
    /// Each point's flex here, its vertex there and over all flexes.
    pt2flex: Vec<usize>,
    ptlocal: Vec<usize>,
    pt2vg: Vec<usize>,
    /// A free vertex's first dof; its body; whether it moves; and the dofs
    /// of the chain that moves a pinned one.
    dofadr: Vec<Option<usize>>,
    pbody: Vec<usize>,
    moving: Vec<bool>,
    dynamic: Vec<bool>,
    pj: Vec<Vec<usize>>,
    /// The same of the lattice nodes.
    nbody: Vec<usize>,
    ndofadr: Vec<Option<usize>>,
    npj: Vec<Vec<usize>>,
    /// The dofs the step owns, those of flexes, whether there are others,
    /// and the trees that carry pinned points.
    own: Vec<bool>,
    isflexdof: Vec<bool>,
    artic: bool,
    apinned: Vec<bool>,
    npa: usize,
}

impl Layout {
    fn new(m: &Model) -> Result<Layout, String> {
        let flist: Vec<usize> = (0..m.flexes.len())
            .filter(|&f| ccd::owns_flex(m, f))
            .collect();
        let (mut fxadr, mut fnadr) = (Vec::new(), Vec::new());
        let (mut pt2flex, mut ptlocal, mut pt2vg) = (Vec::new(), Vec::new(), Vec::new());
        let mut nfn = 0;
        let mut vertadr = vec![0; m.flexes.len() + 1];
        for (f, fl) in m.flexes.iter().enumerate() {
            vertadr[f + 1] = vertadr[f] + fl.vert0.len();
        }
        for (k, &fi) in flist.iter().enumerate() {
            let f = &m.flexes[fi];
            fxadr.push(pt2vg.len());
            for lv in 0..f.vert0.len() {
                pt2flex.push(k);
                ptlocal.push(lv);
                pt2vg.push(vertadr[fi] + lv);
            }
            fnadr.push((f.order > 0).then_some(nfn));
            if f.order > 0 {
                nfn += f.nodebody.len();
            }
        }
        let has_interp = fnadr.iter().any(|a| a.is_some());
        let nb = m.bodies.len();
        let npt = pt2vg.len();
        // A body with more than one vertex is a pinned attachment whatever
        // its joints.
        let (mut nvertbody, mut nnodebody) = (vec![0; nb], vec![0; nb]);
        for f in &m.flexes {
            let (bodies, count) = if f.order > 0 {
                (&f.nodebody, &mut nnodebody)
            } else {
                (&f.vertbody, &mut nvertbody)
            };
            for &b in bodies {
                count[m.bodies[b].weldid] += 1;
            }
        }
        let slide = |j: usize| m.joints[j].ty == JointType::Slide;
        let mut l = Layout {
            has1d: flist.iter().any(|&f| m.flexes[f].dim == 1),
            has_interp,
            flist,
            fxadr,
            fnadr,
            pt2flex,
            ptlocal,
            pt2vg,
            dofadr: vec![None; npt],
            pbody: vec![0; npt],
            moving: vec![false; npt],
            dynamic: vec![false; npt],
            pj: vec![Vec::new(); npt],
            nbody: Vec::with_capacity(nfn),
            ndofadr: Vec::with_capacity(nfn),
            npj: vec![Vec::new(); nfn],
            own: vec![false; m.nv],
            isflexdof: vec![false; m.nv],
            artic: false,
            apinned: vec![false; m.tree_dofadr.len()],
            npa: 0,
        };
        let mut isflexvert = vec![false; nb];
        for (k, &fi) in l.flist.iter().enumerate() {
            let f = &m.flexes[fi];
            if f.order > 0 {
                for (&b, off) in f.nodebody.iter().zip(&f.node) {
                    // A simple free node: alone on three slides under a body
                    // that stays, at its origin.
                    let free = efm_flex::body_simple(m, b)
                        && m.bodies[b].weldid == b
                        && m.body_treeid[b].is_some_and(|t| m.tree_dofnum[t] == 3)
                        && nnodebody[b] == 1
                        && nvertbody[b] == 0
                        && (f.centered || *off == [0.0; 3]);
                    l.nbody.push(b);
                    l.ndofadr.push(free.then_some(m.bodies[b].dofadr));
                    isflexvert[b] |= free;
                }
                continue;
            }
            for (lv, &b) in f.vertbody.iter().enumerate() {
                let v = l.fxadr[k] + lv;
                let bd = &m.bodies[b];
                l.pbody[v] = b;
                let free = bd.jntnum == 3
                    && (0..3).all(|j| slide(bd.jntadr + j))
                    && nvertbody[b] == 1
                    && nnodebody[b] == 0
                    && f.vert[lv] == [0.0; 3];
                if free {
                    l.dofadr[v] = Some(bd.dofadr);
                    l.moving[v] = true;
                    isflexvert[b] = true;
                }
            }
        }
        // The other trees are articulated, and the step's too.
        let mut artic = vec![false; m.tree_dofadr.len()];
        for b in (1..nb).filter(|&b| m.bodies[b].dofnum > 0 && !isflexvert[b]) {
            artic[m.dof_treeid[m.bodies[b].dofadr]] = true;
        }
        l.artic = artic.contains(&true);
        for a in l.dofadr.iter().chain(&l.ndofadr).flatten() {
            l.own[*a..a + 3].fill(true);
            l.isflexdof[*a..a + 3].fill(true);
        }
        for t in (0..artic.len()).filter(|&t| artic[t]) {
            let a = m.tree_dofadr[t];
            l.own[a..a + m.tree_dofnum[t]].fill(true);
        }
        // Points pinned to them ride them, in straight lines only.
        let chain = |b: usize, fi: usize, what: &str| -> Result<Vec<usize>, String> {
            let chain = constraint::body_chain_pub(m, b);
            if let Some(&i) = chain.iter().find(|&&i| !slide(m.dofs[i].jnt)) {
                return Err(format!(
                    "IPC mode: flex '{}' {what} body '{}', whose chain moves on joint '{}', not a slide; \
                     attach flexes to static bodies or to bodies on slide joints only",
                    m.flexes[fi].name, m.bodies[b].name, m.joints[m.dofs[i].jnt].name
                ));
            }
            Ok(chain)
        };
        for v in 0..npt {
            let k = l.pt2flex[v];
            if l.fnadr[k].is_some() {
                continue;
            }
            let t = m.body_treeid[l.pbody[v]].filter(|&t| artic[t]);
            let Some(t) = t else { continue };
            if l.dofadr[v].is_some() {
                return Err(format!(
                    "IPC mode: flex '{}' has free vertices under a jointed body; pin them or attach \
                     the flex to a static body",
                    m.flexes[l.flist[k]].name
                ));
            }
            l.pj[v] = chain(l.pbody[v], l.flist[k], "is pinned to")?;
            if !l.pj[v].is_empty() {
                l.apinned[t] = true;
                l.npa += 1;
            }
        }
        for (k, n0) in l.fnadr.iter().enumerate() {
            let Some(n0) = *n0 else { continue };
            let nn = m.flexes[l.flist[k]].nodebody.len();
            for ni in n0..n0 + nn {
                let t = m.body_treeid[l.nbody[ni]].filter(|&t| artic[t]);
                let (None, Some(t)) = (l.ndofadr[ni], t) else {
                    continue;
                };
                l.npj[ni] = chain(l.nbody[ni], l.flist[k], "has a node on")?;
                if !l.npj[ni].is_empty() {
                    l.apinned[t] = true;
                }
            }
            if (n0..n0 + nn).any(|ni| l.ndofadr[ni].is_some() || !l.npj[ni].is_empty()) {
                let a = l.fxadr[k];
                l.moving[a..a + m.flexes[l.flist[k]].vert0.len()].fill(true);
            }
        }
        for v in 0..npt {
            l.dynamic[v] = l.moving[v] || !l.pj[v].is_empty();
        }
        Ok(l)
    }

    fn flex<'a>(&self, m: &'a Model, v: usize) -> &'a Flex {
        &m.flexes[self.flist[self.pt2flex[v]]]
    }

    /// `ipc_pairHas1d`: whether a rope takes part.
    fn pair_has_1d(&self, m: &Model, p: &Pair) -> bool {
        self.has1d && p.verts().iter().any(|&v| self.flex(m, v).dim == 1)
    }
}

/// A pair of the active set (`ipcCon`): its multiplier, stiffness and
/// standoff, its gap linearized at the committed position, its age, and the
/// pair that stands for it when they coincide.
#[derive(Clone, Copy)]
struct Con {
    p: Pair,
    lam: f64,
    mu: f64,
    delta: f64,
    ld0: f64,
    ln: V3,
    lcw: [f64; 4],
    cnt: i32,
    dup: Option<usize>,
}

impl Con {
    fn new(p: Pair, cnt: i32) -> Con {
        Con {
            p,
            lam: 0.0,
            mu: 0.0,
            delta: 0.0,
            ld0: 0.0,
            ln: [0.0; 3],
            lcw: [0.0; 4],
            cnt,
            dup: None,
        }
    }

    /// `base` with the gap's linear change from `x0` to `x` summed on.
    fn moved(&self, base: f64, x: &[V3], x0: &[V3]) -> f64 {
        let mut s = base;
        for (p, &v) in self.p.verts().iter().enumerate() {
            for k in 0..3 {
                s += self.lcw[p] * self.ln[k] * (x[v][k] - x0[v][k]);
            }
        }
        s
    }

    fn between_flexes(&self) -> bool {
        matches!(self.p.ty, PairType::VertTri | PairType::EdgeEdge)
    }
}

/// C's `mju_max` and `mju_min`.
fn mx(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}
fn mn(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `ipc_cntExp`, `ipc_decayScale`, `ipc_ageQuiet`.
fn cnt_exp(cnt: i32) -> i32 {
    let c = if cnt >= 0 {
        cnt
    } else if cnt < -CNT_CAP {
        CNT_CAP
    } else if -cnt - 6 > 0 {
        -cnt - 6
    } else {
        0
    };
    c.min(CNT_CAP)
}
fn decay_scale(scale: f64, cexp: i32) -> f64 {
    if cexp <= 0 {
        scale
    } else if cexp >= 600 {
        0.0
    } else {
        scale * DECAY.powf(cexp as f64)
    }
}
fn age_quiet(a: i32) -> i32 {
    if a >= 0 {
        (a + 1).min(CNT_CAP)
    } else {
        (a - 1).max(-CNT_CAP)
    }
}
fn age_loaded(a: i32) -> i32 {
    if a == 0 || a > 5 {
        0
    } else {
        -1
    }
}

/// What tells two pairs apart (`ipc_canonIdx`).
type Key = (PairType, Option<usize>, [usize; 4]);
fn key(p: &Pair) -> Key {
    let mut id = p.idx;
    match p.ty {
        PairType::VertTri | PairType::CornerTri => id[1..].sort_unstable(),
        PairType::EdgeEdge => {
            id[..2].sort_unstable();
            id[2..].sort_unstable();
            if id[0] > id[2] || (id[0] == id[2] && id[1] > id[3]) {
                id = [id[2], id[3], id[0], id[1]];
            }
        }
        PairType::VertGeom => id = [id[0], 0, 0, 0],
        PairType::GeomEdge | PairType::CornerEdge => {
            id[1..3].sort_unstable();
            id[3] = 0;
        }
    }
    (p.ty, p.g, id)
}

/// `ipc_conAge`: the least age over its vertices.
fn con_age(p: &Pair, age: &[i32], pt2vg: &[usize]) -> i32 {
    p.verts().iter().map(|&v| age[pt2vg[v]]).min().unwrap_or(0)
}

/// `ipc_ageStep`: a vertex is loaded while some pair presses on it.
fn age_step(age: &mut [i32], aset: &[Con], pt2vg: &[usize]) {
    let mut loaded = vec![false; pt2vg.len()];
    for c in aset.iter().filter(|c| c.lam > 0.0) {
        for &v in c.p.verts() {
            loaded[v] = true;
        }
    }
    for (i, &g) in pt2vg.iter().enumerate() {
        age[g] = if loaded[i] {
            age_loaded(age[g])
        } else {
            age_quiet(age[g])
        };
    }
}

/// `ipc_flexLamUpdate`: the multipliers and ages at the iterate, and the
/// load of each vertex for the next step's start; an adhesive pull counts
/// against it.
fn lam_update(
    x: &[V3],
    xfree: &[V3],
    aset: &mut [Con],
    pal: &mut [f64],
    pt2vg: &[usize],
    adh: Option<&Pull>,
) {
    let mut has_dup = false;
    for (c, con) in aset.iter_mut().enumerate() {
        if con.dup.is_some() {
            con.lam = 0.0;
            has_dup = true;
            continue;
        }
        let lam0 = con.lam;
        let craw = con.moved(con.ld0 - con.delta, x, xfree);
        if lam0 == 0.0 && craw > 0.0 {
            con.cnt = if adh.is_some_and(|a| a.fmax[c] > 0.0 && craw < a.da[c]) {
                0
            } else {
                age_quiet(con.cnt)
            };
            continue;
        }
        let mu = con.mu;
        if craw - (if lam0 != 0.0 { lam0 / mu } else { 0.0 }) > 0.0 {
            con.lam = 0.0;
            con.cnt = age_quiet(con.cnt);
        } else {
            con.lam = lam0 - craw * mu;
            con.cnt = age_loaded(con.cnt);
        }
    }
    for &g in pt2vg {
        pal[g] = 0.0;
    }
    for con in aset.iter().filter(|c| c.lam > 0.0) {
        for (p, &v) in con.p.verts().iter().enumerate() {
            pal[pt2vg[v]] += con.lam * con.lcw[p].abs();
        }
    }
    if let Some(a) = adh {
        for (c, con) in aset.iter().enumerate() {
            if a.fmax[c] <= 0.0 || a.da[c] <= 0.0 || con.dup.is_some() || con.lam > 0.0 {
                continue;
            }
            let s = con.moved(con.ld0 - con.delta, x, xfree);
            if s >= a.da[c] {
                continue;
            }
            let dp = ADH_PEAK * a.da[c];
            if dp <= MINVAL || a.da[c] - dp <= MINVAL {
                continue;
            }
            let fadh = if s <= 0.0 {
                MINVAL
            } else if s <= dp {
                a.fmax[c] * (s / dp)
            } else {
                a.fmax[c] * (a.da[c] - s) / (a.da[c] - dp)
            };
            if fadh <= 0.0 {
                continue;
            }
            for (p, &v) in con.p.verts().iter().enumerate() {
                let g = pt2vg[v];
                if pal[g] <= 0.0 {
                    pal[g] -= fadh * con.lcw[p].abs();
                }
            }
        }
    }
    // Coincident pairs share their load and their age.
    if has_dup {
        let mut gcnt = vec![1; aset.len()];
        for r in aset.iter().filter_map(|c| c.dup) {
            gcnt[r] += 1;
        }
        for (con, &n) in aset.iter_mut().zip(&gcnt) {
            if n > 1 && con.lam > 0.0 {
                con.lam /= n as f64;
            }
        }
        for c in 0..aset.len() {
            if let Some(r) = aset[c].dup {
                let rep = aset[r];
                aset[c].lam = if rep.lam > 0.0 { rep.lam } else { 0.0 };
                aset[c].cnt = rep.cnt;
                aset[c].dup = None;
            }
        }
    }
}

/// `ipc_mergeActiveSet`: the pairs still loaded or young are kept, and
/// the admitted candidates not among them join, starting from what load of
/// their vertices the others leave. A candidate the old set did not have is
/// marked (4).
fn merge(
    aset: &mut Vec<Con>,
    cand: &[Pair],
    admit: &mut [u8],
    pal: &[f64],
    age: &[i32],
    pt2vg: &[usize],
) {
    if aset.is_empty() && admit.iter().all(|a| *a == 0) {
        return;
    }
    let npt = pt2vg.len();
    let mut rem: Vec<f64> = pt2vg
        .iter()
        .map(|&g| if pal[g] > 0.0 { pal[g] } else { 0.0 })
        .collect();
    let mut nnew = vec![0; npt];
    // (True: in the set; false: dropped from it.)
    let mut seen: HashMap<Key, bool> = HashMap::new();
    let mut out: Vec<Con> = Vec::with_capacity(aset.len());
    for old in aset.iter() {
        let evict = (old.lam <= 0.0 && old.cnt < -EVICT) || old.cnt > ASET_AGE;
        let k = key(&old.p);
        if seen.get(&k) == Some(&true) {
            continue;
        }
        if evict {
            seen.entry(k).or_insert(false);
            continue;
        }
        seen.insert(k, true);
        out.push(*old);
        if old.lam > 0.0 {
            for (p, &v) in old.p.verts().iter().enumerate() {
                rem[v] = mx(0.0, rem[v] - old.lam * old.lcw[p].abs());
            }
        }
    }
    let nkeep = out.len();
    for (p, admit) in cand.iter().zip(admit) {
        if *admit == 0 {
            continue;
        }
        let was = seen.insert(key(p), true);
        if was == Some(true) {
            continue;
        }
        for &v in p.verts() {
            nnew[v] += 1;
        }
        out.push(Con::new(*p, con_age(p, age, pt2vg)));
        if was.is_none() {
            *admit |= 4;
        }
    }
    for con in &mut out[nkeep..] {
        let mut s = 0.0;
        for &v in con.p.verts() {
            let sv = if nnew[v] > 0 {
                rem[v] / nnew[v] as f64
            } else {
                0.0
            };
            if sv > s {
                s = sv;
            }
        }
        con.lam = s;
    }
    *aset = out;
}

/// `ipc_seamDedup`: of the pairs of one type that meet at a seam with
/// the same support, one carries them all.
fn seam_dedup(aset: &mut [Con]) {
    let mut nonvg = 0;
    for c in aset.iter_mut() {
        c.dup = None;
        nonvg += (c.p.ty != PairType::VertGeom) as usize;
    }
    if nonvg <= 1 {
        return;
    }
    let mut weights: Vec<(Vec<f64>, f64)> = vec![Default::default(); aset.len()];
    let mut chains: HashMap<(PairType, Option<(usize, usize)>, Vec<usize>), Vec<usize>> =
        HashMap::new();
    for c in 0..aset.len() {
        let con = aset[c];
        if con.p.ty == PairType::VertGeom {
            continue;
        }
        let mut act: Vec<(usize, f64)> = con
            .p
            .verts()
            .iter()
            .zip(&con.lcw)
            .filter(|(_, w)| w.abs() > 1e-6)
            .map(|(&v, &w)| (v, w))
            .collect();
        if act.is_empty() {
            continue;
        }
        act.sort_by_key(|a| a.0);
        // The sign by the first vertex, so swapped sides match.
        let sgn = if act[0].1 >= 0.0 { 1.0 } else { -1.0 };
        let kw: Vec<f64> = act
            .iter()
            .map(|a| if sgn < 0.0 { -a.1 } else { a.1 })
            .collect();
        weights[c] = (kw, sgn);
        let feature = (!con.between_flexes()).then(|| (con.p.g.unwrap(), con.p.idx[0]));
        // (The last met first.)
        let chain = chains
            .entry((con.p.ty, feature, act.iter().map(|a| a.0).collect()))
            .or_default();
        let found = chain.iter().position(|&cur| {
            let o = &aset[cur];
            let kw = &weights[c].0;
            if weights[cur]
                .0
                .iter()
                .zip(kw)
                .any(|(a, b)| (a - b).abs() > 1e-5)
            {
                return false;
            }
            let gtol = 1e-6 * mx(1.0, o.ld0.abs());
            (o.ld0 - con.ld0).abs() <= gtol && dot(o.ln, con.ln) * (weights[cur].1 * sgn) >= 0.999
        });
        let Some(at) = found else {
            chain.insert(0, c);
            continue;
        };
        let f = chain[at];
        let (ec, ef) = (cnt_exp(con.cnt), cnt_exp(aset[f].cnt));
        let (muc, muf) = (con.mu, aset[f].mu);
        if ec < ef
            || (ec == ef
                && (muc > muf * (1.0 + 1e-6)
                    || ((muc - muf).abs() <= 1e-6 * muf && con.lam > aset[f].lam)))
        {
            aset[c].lam += aset[f].lam;
            aset[f].lam = 0.0;
            aset[f].dup = Some(c);
            chain[at] = c;
        } else {
            aset[f].lam += con.lam;
            aset[c].lam = 0.0;
            aset[c].dup = Some(f);
        }
    }
    for c in 0..aset.len() {
        if let Some(mut r) = aset[c].dup {
            while let Some(q) = aset[r].dup {
                r = q;
            }
            aset[c].dup = Some(r);
        }
    }
}

/// A sparse row over the dofs, ascending (`ipc_rowAdd`).
type Row = Vec<(usize, f64)>;
fn row_add(row: &mut Row, c: usize, x: f64) {
    let i = row.partition_point(|e| e.0 < c);
    match row.get_mut(i) {
        Some(e) if e.0 == c => e.1 += x,
        _ => row.insert(i, (c, x)),
    }
}

/// `ipc_shellBendElasticMass`: the trace of a cloth's bending stiffness
/// at rest, on each of its points.
fn bend_mass(f: &Flex, xpos0: &[V3], scale: f64, emass: &mut [f64]) {
    let g = efm_flex::mesh(f);
    let ne = g.edges.len();
    if ne == 0 {
        return;
    }
    let grads: Vec<Option<[V3; 4]>> = (0..ne)
        .map(|e| {
            let fl = g.flaps[e];
            if fl[0] < 0 || fl[1] < 0 {
                return None;
            }
            let at = |v: usize| xpos0[v];
            flex::dihedral_angle_grad(
                at(g.edges[e][0]),
                at(g.edges[e][1]),
                at(fl[0] as usize),
                at(fl[1] as usize),
                false,
            )
            .map(|x| x.1)
        })
        .collect();
    for t in 0..g.elem.len() / 3 {
        let mt = &f.bending[ne + 6 * t..ne + 6 * t + 6];
        if mt.iter().all(|x| *x == 0.0) {
            continue;
        }
        let patch = efm_flex::bend_patch(&g, t);
        let mut gr = [[[0.0; 3]; 6]; 3];
        for k in 0..3 {
            let e = g.elemedge[3 * t + k];
            let Some(gd) = &grads[e] else { continue };
            let fl = g.flaps[e];
            let own = g.elem[3 * t + k] as i64;
            if fl[0] != own && fl[1] != own {
                continue;
            }
            let ev = [g.edges[e][0], g.edges[e][1], fl[0] as usize, fl[1] as usize];
            for a in 0..4 {
                if let Some(p) = patch.iter().position(|&p| p == ev[a]) {
                    gr[k][p] = add(gr[k][p], gd[a]);
                }
            }
        }
        for (p, &v) in patch.iter().enumerate() {
            let mut tr = 0.0;
            for c in 0..3 {
                let (g0, g1, g2) = (gr[0][p][c], gr[1][p][c], gr[2][p][c]);
                tr += g0 * (mt[0] * g0 + mt[1] * g1 + mt[2] * g2)
                    + g1 * (mt[1] * g0 + mt[3] * g1 + mt[4] * g2)
                    + g2 * (mt[2] * g0 + mt[4] * g1 + mt[5] * g2);
            }
            if tr > 0.0 {
                emass[v] += scale * tr;
            }
        }
    }
}

/// `ipc_flexVertElasticMass`: the floor a cloth's rest stiffness sets
/// under its vertices' contact stiffness, as a mass; none without any.
fn vert_elastic_mass(m: &Model, f: &Flex) -> Option<Vec<f64>> {
    let nelem = f.elem.len() / 3;
    if nelem == 0 || f.rigid || !m.opt.spring {
        return None;
    }
    let ne = f.edges.len();
    let stretch = f.edge_equality != 3 && efm_flex::stretches(f);
    let bend = f.bending.len() > ne && f.bending[ne..].iter().any(|x| *x != 0.0);
    if !stretch && !bend {
        return None;
    }
    let mut emass = vec![0.0; f.vert0.len()];
    let scale = ELASTIC_MU_SCALE / (3.0 * OMEGA2);
    if stretch {
        for t in 0..nelem {
            let vert = &f.elem[3 * t..3 * t + 3];
            let p = &f.stiffness[21 * t..];
            let l = |k: usize| f.edge_length0[f.elemedge[3 * t + k]];
            let (q0, q1, q2) = (l(0) * l(0), l(1) * l(1), l(2) * l(2));
            let tr = [
                2.0 * (p[3] * q1 + p[4] * (q1 + q2 - q0) + p[5] * q2),
                2.0 * (p[0] * q0 + p[2] * (q0 + q2 - q1) + p[5] * q2),
                2.0 * (p[0] * q0 + p[1] * (q0 + q1 - q2) + p[3] * q1),
            ];
            for k in 0..3 {
                if tr[k] > 0.0 {
                    emass[vert[k]] += scale * tr[k];
                }
            }
        }
    }
    if bend {
        let s = f.size.map(|s| if s > MINVAL { 2.0 * s } else { 0.0 });
        let xpos0: Vec<V3> = f
            .vert0
            .iter()
            .map(|v| [s[0] * v[0], s[1] * v[1], s[2] * v[2]])
            .collect();
        bend_mass(f, &xpos0, scale, &mut emass);
    }
    Some(emass)
}

/// `ipc_flexNodeElasticMass`: the same of a lattice's nodes.
fn node_elastic_mass(m: &Model, f: &Flex) -> Vec<f64> {
    let mut emass = vec![0.0; f.nodebody.len()];
    if !m.opt.spring {
        return emass;
    }
    let scale = ELASTIC_MU_SCALE / (3.0 * OMEGA2);
    if f.cage.is_some() {
        if f.edge_equality != 3 && f.stiffness.chunks_exact(21).any(|k| k[0] != 0.0) {
            for (e, d) in emass.iter_mut().zip(efm_flex::cage_rest_diag(f)) {
                let tr = d[0] + d[3] + d[5];
                if tr > 0.0 {
                    *e += scale * tr;
                }
            }
        }
        if !f.bending.is_empty() {
            bend_mass(f, &f.node0, scale, &mut emass);
        }
        return emass;
    }
    if !efm_flex::interp_processed(f) {
        return emass;
    }
    let [_, cy, cz] = f.cellnum;
    for (fe, k) in f.cell_stiffness.iter().enumerate() {
        if k.first().is_none_or(|x| *x == 0.0) {
            continue;
        }
        let nodes = flex::cell_nodes(
            f.order,
            f.cellnum,
            [fe / (cy * cz), (fe / cz) % cy, fe % cz],
        );
        let n = 3 * nodes.len();
        for (a, &v) in nodes.iter().enumerate() {
            let at = |c: usize| k[(3 * a + c) * n + 3 * a + c];
            let tr = -(at(0) + at(1) + at(2));
            if tr > 0.0 {
                emass[v] += scale * tr;
            }
        }
    }
    emass
}

/// The surface triangles of a cloth or a solid.
fn surface(f: &Flex) -> Vec<[usize; 3]> {
    match f.dim {
        2 => f.elem.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
        3 => f.shell_tri.clone(),
        _ => Vec::new(),
    }
}

/// `ipc_flexVertArea`: each vertex's share of the surface at rest, in the
/// reference box's units or in metres.
fn vert_area(f: &Flex, physical: bool) -> Vec<f64> {
    let mut area = vec![0.0; f.vert0.len()];
    for [a, b, c] in surface(f) {
        let mut ab = sub(f.vert0[b], f.vert0[a]);
        let mut ac = sub(f.vert0[c], f.vert0[a]);
        if physical {
            for k in 0..3 {
                let s = 2.0 * f.size[k];
                ab[k] *= s;
                ac[k] *= s;
            }
        }
        let a3 = (1.0 / 6.0) * norm(cross(ab, ac));
        area[a] += a3;
        area[b] += a3;
        area[c] += a3;
    }
    area
}

/// `ipc_capInterpMass`.
fn cap_mass(numer: f64, denom: f64, m_dyn_max: f64) -> f64 {
    let mv = numer / denom;
    let mcap = 10000.0 * m_dyn_max;
    if mv < mcap {
        mv
    } else {
        mcap
    }
}

/// Each pair's adhesion: the peak of its pull, and its reach.
struct Pull {
    fmax: Vec<f64>,
    da: Vec<f64>,
}

/// The step's adhesion (`ipcAdh`): each flex's reach, the geoms' largest,
/// and the vertices' areas.
struct Adh {
    da_flex: Vec<f64>,
    da_geom_max: f64,
    varea: Vec<f64>,
}

/// `ipc_adhValidRange`.
fn adh_range(gap: f64) -> f64 {
    let da = if gap.is_finite() && gap > 0.0 {
        gap
    } else {
        2.0 * GHAT
    };
    if !da.is_finite() || da <= MINVAL || ADH_PEAK * da <= MINVAL || (1.0 - ADH_PEAK) * da <= MINVAL
    {
        return 0.0;
    }
    da
}

/// `ipc_adhesionEnergy`.
fn adhesion_energy(s: f64, fmax: f64, da: f64) -> f64 {
    if s <= 0.0 || fmax <= 0.0 || da <= MINVAL {
        return 0.0;
    }
    if s >= da {
        return 0.5 * fmax * da;
    }
    let dp = ADH_PEAK * da;
    if dp <= MINVAL || da - dp <= MINVAL {
        return 0.0;
    }
    if s <= dp {
        return 0.5 * (fmax / dp) * s * s;
    }
    let rem = da - s;
    0.5 * fmax * da - 0.5 * (fmax / (da - dp)) * rem * rem
}

/// `ipc_segHitsTri`: whether the open segment pierces a triangle.
fn seg_hits_tri(orig: V3, dir: V3, d_c: f64, t: [V3; 3]) -> bool {
    const BARY_EPS: f64 = 1e-6;
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let pvec = cross(dir, e2);
    let det = dot(e1, pvec);
    let scale2 = dot(e1, e1) * dot(e2, e2);
    if !(det.abs() > MINVAL) || !(det * det > 1e-16 * scale2) {
        return false;
    }
    let inv = 1.0 / det;
    let tvec = sub(orig, t[0]);
    let u = dot(tvec, pvec) * inv;
    if !(u >= -BARY_EPS && u <= 1.0 + BARY_EPS) {
        return false;
    }
    let qvec = cross(tvec, e1);
    let w = dot(dir, qvec) * inv;
    if !(w >= -BARY_EPS && u + w <= 1.0 + BARY_EPS) {
        return false;
    }
    let t = dot(e2, qvec) * inv;
    let t_eps = 1e-4 * d_c;
    t > t_eps && t < d_c - t_eps
}

fn is_bad(x: f64) -> bool {
    x.is_nan() || x.abs() > 1e10
}

/// A step's points, their masses, and what moves them.
struct Ctx<'a> {
    m: &'a Model,
    l: &'a Layout,
    h: f64,
    /// The dofs the step starts from.
    qn: Vec<f64>,
    rad: Vec<f64>,
    mass: Vec<f64>,
    /// Each pinned point's Jacobian along its chain, and each pinned or
    /// interpolated one's velocity.
    pjac: Vec<[Vec<f64>; 3]>,
    pvel: Vec<V3>,
    xold: Vec<V3>,
    nxold: Vec<V3>,
    nmass: Vec<f64>,
    npjac: Vec<[Vec<f64>; 3]>,
    /// The interpolated vertices' areas, by flex, once asked for, and whose
    /// masses are known.
    varea: Vec<Option<Vec<f64>>>,
    known: Vec<bool>,
}

impl Ctx<'_> {
    /// `mj_jacSparse` over a chain.
    fn chain_jac(m: &Model, d: &Data, x: V3, b: usize, chain: &[usize]) -> [Vec<f64>; 3] {
        let (jp, _) = smooth::jac(m, d, x, b);
        std::array::from_fn(|k| chain.iter().map(|&i| jp[k * m.nv + i]).collect())
    }

    fn new<'a>(m: &'a Model, d: &Data, l: &'a Layout) -> Ctx<'a> {
        let npt = l.pt2vg.len();
        let nv = m.nv;
        let mut c = Ctx {
            m,
            l,
            h: m.opt.timestep,
            qn: d.qpos.clone(),
            rad: (0..npt).map(|v| l.flex(m, v).radius).collect(),
            mass: vec![0.0; npt],
            pjac: vec![Default::default(); npt],
            pvel: vec![[0.0; 3]; npt],
            xold: (0..npt)
                .map(|v| d.flexvert_xpos[l.flist[l.pt2flex[v]]][l.ptlocal[v]])
                .collect(),
            nxold: Vec::new(),
            nmass: vec![0.0; l.nbody.len()],
            npjac: vec![Default::default(); l.nbody.len()],
            varea: vec![None; l.flist.len()],
            known: vec![false; npt],
        };
        let mut nemass = Vec::new();
        for (k, &fi) in l.flist.iter().enumerate() {
            let f = &m.flexes[fi];
            if f.order > 0 {
                nemass.extend(node_elastic_mass(m, f));
                c.nxold.extend(flex::node_xpos(m, d, fi));
                continue;
            }
            let a = l.fxadr[k];
            let mut free = false;
            for v in a..a + f.vert0.len() {
                if l.dofadr[v].is_some() {
                    free = true;
                    let b = &m.bodies[m.bodies[l.pbody[v]].weldid];
                    c.mass[v] = if b.dofnum == 3 {
                        d.m[b.dofadr * (nv + 1)]
                    } else {
                        0.0
                    };
                }
            }
            if free
                && f.dim == 2
                && let Some(e) = vert_elastic_mass(m, f)
            {
                for (lv, e) in e.iter().enumerate() {
                    if l.dofadr[a + lv].is_some() {
                        c.mass[a + lv] += e;
                    }
                }
            }
        }
        for (ni, a) in l.ndofadr.iter().enumerate() {
            if let Some(a) = a {
                c.nmass[ni] = d.m[a * (nv + 1)] + nemass[ni];
            }
        }
        // A pinned point stands for its share of what it rides.
        let mut npin = vec![0usize; m.bodies.len()];
        for (b, _) in l
            .pbody
            .iter()
            .zip(&l.pj)
            .chain(l.nbody.iter().zip(&l.npj))
            .filter(|x| !x.1.is_empty())
        {
            npin[m.bodies[*b].weldid] += 1;
        }
        for v in (0..npt).filter(|&v| !l.pj[v].is_empty()) {
            let wb = m.bodies[l.pbody[v]].weldid;
            c.mass[v] = m.bodies[wb].subtreemass / npin[wb] as f64;
            c.pjac[v] = Self::chain_jac(m, d, c.xold[v], l.pbody[v], &l.pj[v]);
            c.pvel[v] = ride(&c.pjac[v], &l.pj[v], &d.qvel);
        }
        for ni in (0..l.nbody.len()).filter(|&ni| !l.npj[ni].is_empty()) {
            let b = l.nbody[ni];
            let bd = &m.bodies[b];
            let wb = bd.weldid;
            c.nmass[ni] = m.bodies[wb].subtreemass / npin[wb] as f64;
            if wb == b
                && bd.dofnum == 3
                && bd.jntnum == 3
                && (0..3).all(|j| m.joints[bd.jntadr + j].ty == JointType::Slide)
                && npin[wb] == 1
            {
                c.nmass[ni] += nemass[ni];
            }
            c.npjac[ni] = Self::chain_jac(m, d, c.nxold[ni], b, &l.npj[ni]);
        }
        for (k, n0) in l.fnadr.iter().enumerate() {
            let Some(n0) = *n0 else { continue };
            let f = &m.flexes[l.flist[k]];
            let vel: Vec<V3> = (n0..n0 + f.nodebody.len())
                .map(|ni| match l.ndofadr[ni] {
                    Some(a) => mat_vec(
                        &d.xmat[l.nbody[ni]],
                        [d.qvel[a], d.qvel[a + 1], d.qvel[a + 2]],
                    ),
                    None => ride(&c.npjac[ni], &l.npj[ni], &d.qvel),
                })
                .collect();
            let a = l.fxadr[k];
            c.pvel[a..a + f.vert0.len()].copy_from_slice(&flex::interp_vert(f, &vel));
        }
        c
    }

    fn interp(&self, v: usize) -> Option<usize> {
        self.l.fnadr[self.l.pt2flex[v]]
    }

    /// `ipc_treePose`: the articulated trees along the tangent `w`.
    fn tree_pose(&self, d: &mut Data, w: &[f64]) {
        let l = self.l;
        let tmp: Vec<f64> = (0..self.m.nv)
            .map(|i| {
                if l.own[i] && !l.isflexdof[i] {
                    w[i]
                } else {
                    0.0
                }
            })
            .collect();
        d.qpos.clone_from(&self.qn);
        super::integrate_pos(self.m, &mut d.qpos, &tmp, self.h);
        smooth::kinematics(self.m, d);
    }

    /// The trees back where the step starts.
    fn restore_pose(&self, d: &mut Data) {
        if self.l.artic {
            d.qpos.clone_from(&self.qn);
            smooth::kinematics(self.m, d);
            smooth::com_pos(self.m, d);
        }
    }

    /// `ipc_points`: the points a step along `w` takes them to.
    fn points(&self, d: &mut Data, w: &[f64]) -> Vec<V3> {
        let (m, l, h) = (self.m, self.l, self.h);
        let mut x = self.xold.clone();
        let slide = |d: &Data, b: usize, a: usize, x0: V3| {
            let dw = mat_vec(&d.xmat[b], [w[a], w[a + 1], w[a + 2]]);
            [0, 1, 2].map(|c| x0[c] + h * dw[c])
        };
        for v in 0..x.len() {
            if let Some(a) = l.dofadr[v] {
                x[v] = slide(d, l.pbody[v], a, x[v]);
            }
        }
        if l.npa > 0 {
            self.tree_pose(d, w);
            for v in (0..x.len()).filter(|&v| !l.pj[v].is_empty()) {
                let b = l.pbody[v];
                x[v] = add(
                    mat_vec(&d.xmat[b], l.flex(m, v).vert[l.ptlocal[v]]),
                    d.xpos[b],
                );
            }
        }
        for (k, n0) in l.fnadr.iter().enumerate() {
            let Some(n0) = *n0 else { continue };
            let f = &m.flexes[l.flist[k]];
            let nodes: Vec<V3> = (n0..n0 + f.nodebody.len())
                .map(|ni| {
                    let x0 = self.nxold[ni];
                    match l.ndofadr[ni] {
                        Some(a) => slide(d, l.nbody[ni], a, x0),
                        None if !l.npj[ni].is_empty() => {
                            let s = ride(&self.npjac[ni], &l.npj[ni], w);
                            [0, 1, 2].map(|c| x0[c] + h * s[c])
                        }
                        None => x0,
                    }
                })
                .collect();
            let a = l.fxadr[k];
            x[a..a + f.vert0.len()].copy_from_slice(&flex::interp_vert(f, &nodes));
        }
        x
    }

    /// `ipc_pairStandoff1d`: a rope keeps its whole radius.
    fn standoff1d(&self, p: &Pair) -> f64 {
        let i = p.idx;
        if matches!(p.ty, PairType::VertTri | PairType::EdgeEdge) {
            let r = |v: usize| {
                if self.l.flex(self.m, v).dim == 1 {
                    self.rad[v]
                } else {
                    ccd::standoff(self.rad[v], DELTACAP)
                }
            };
            return r(i[0])
                + r(if p.ty == PairType::VertTri {
                    i[1]
                } else {
                    i[2]
                });
        }
        self.rad[p.verts()[0]]
    }

    /// `ipc_pairStandoff`.
    fn standoff(&self, p: &Pair) -> f64 {
        if self.l.pair_has_1d(self.m, p) {
            self.standoff1d(p)
        } else {
            ccd::standoff(ccd::pair_band(p, &self.rad, GHAT), DELTACAP)
        }
    }

    /// `ipc_muPair`.
    fn mu_pair(&self, p: &Pair) -> f64 {
        let mut mmin = 1e30;
        for &v in p.verts() {
            let mv = self.mass[v];
            if mv > 0.0 && mv < mmin {
                mmin = mv;
            }
        }
        if mmin >= 1e29 {
            mmin = 1e-9;
        }
        OMEGA2 * mmin
    }

    /// `ipc_ensureInterpVerts`, then `ipc_initPairParams`.
    fn init_pairs(&mut self, aset: &mut [Con]) {
        let l = self.l;
        for &v in aset
            .iter()
            .flat_map(|c| c.p.verts())
            .filter(|_| l.has_interp)
        {
            let Some(n0) = self.interp(v) else { continue };
            if std::mem::replace(&mut self.known[v], true) {
                continue;
            }
            let k = l.pt2flex[v];
            let f = l.flex(self.m, v);
            self.varea[k].get_or_insert_with(|| vert_area(f, false));
            let (mut inv_m, mut top) = (0.0, 0.0);
            for (n, w) in flex::vert_weights(f, l.ptlocal[v]) {
                let ni = n0 + n;
                if w == 0.0 || (l.ndofadr[ni].is_none() && l.npj[ni].is_empty()) {
                    continue;
                }
                if self.nmass[ni] > 0.0 {
                    inv_m += (w * w) / self.nmass[ni];
                    top = if self.nmass[ni] > top {
                        self.nmass[ni]
                    } else {
                        top
                    };
                }
            }
            self.mass[v] = if inv_m > 0.0 {
                cap_mass(1.0, inv_m, top)
            } else {
                0.0
            };
        }
        for c in aset.iter_mut().filter(|c| c.mu == 0.0) {
            c.delta = self.standoff(&c.p);
            c.mu = self.mu_pair(&c.p);
        }
    }

    /// `ipc_updateActiveAreaMass`: an interpolated vertex's mass by the
    /// area of the patch in contact about its nodes.
    fn area_mass(&mut self, aset: &mut [Con]) {
        let l = self.l;
        if !l.has_interp || aset.is_empty() {
            return;
        }
        let npt = self.mass.len();
        let (mut act, mut seen, mut list) = (vec![false; npt], vec![false; npt], Vec::new());
        for con in aset.iter().filter(|c| c.dup.is_none()) {
            for &v in con.p.verts() {
                if self.interp(v).is_some() && !std::mem::replace(&mut seen[v], true) {
                    list.push(v);
                }
            }
            if con.lam > 0.0 || con.ld0 - con.delta <= 3.0 * con.delta {
                for (p, &v) in con.p.verts().iter().enumerate() {
                    if con.lcw[p].abs() > 1e-6 && self.interp(v).is_some() {
                        act[v] = true;
                    }
                }
            }
        }
        if list.is_empty() {
            return;
        }
        let mut narea = vec![0.0; l.nbody.len()];
        let area = |v: usize| {
            self.varea[l.pt2flex[v]]
                .as_ref()
                .map_or(0.0, |a| a[l.ptlocal[v]])
        };
        let weights: Vec<(usize, Vec<(usize, f64)>)> = list
            .iter()
            .map(|&v| {
                (
                    self.interp(v).unwrap(),
                    flex::vert_weights(l.flex(self.m, v), l.ptlocal[v]),
                )
            })
            .collect();
        for (&v, (n0, w)) in list.iter().zip(&weights) {
            let av = area(v);
            if act[v] && av > 0.0 {
                for (n, w) in w {
                    narea[n0 + n] += w.abs() * av;
                }
            }
        }
        let mut mass = Vec::with_capacity(list.len());
        for (&v, (n0, w)) in list.iter().zip(&weights) {
            let (mut inv_m, mut inv_act, mut top) = (0.0, 0.0, 0.0);
            for &(n, w) in w {
                let ni = n0 + n;
                if w == 0.0 || (l.ndofadr[ni].is_none() && l.npj[ni].is_empty()) {
                    continue;
                }
                let nm = self.nmass[ni];
                if nm > 0.0 {
                    inv_m += (w * w) / nm;
                    top = if nm > top { nm } else { top };
                    if act[v] && narea[ni] > 0.0 {
                        inv_act += w.abs() * narea[ni] / nm;
                    }
                }
            }
            mass.push(if act[v] && inv_act > 0.0 && area(v) > 0.0 {
                cap_mass(area(v), inv_act, top)
            } else if inv_m > 0.0 {
                cap_mass(1.0, inv_m, top)
            } else {
                0.0
            });
        }
        for (v, x) in list.into_iter().zip(mass) {
            self.mass[v] = x;
        }
        for c in aset.iter_mut() {
            c.mu = self.mu_pair(&c.p);
        }
    }

    /// The pairs' gaps linearized at `x`, coincident ones gathered.
    fn linearize(&mut self, d: &Data, topo: &Topo, x: &[V3], aset: &mut [Con]) {
        for c in aset.iter_mut() {
            (c.ld0, c.ln, c.lcw) = ccd::pair_gap(&c.p, self.m, d, x, topo, &self.rad, 1e30);
        }
        seam_dedup(aset);
        self.area_mass(aset);
    }

    /// `ipc_addInterpRow`.
    fn add_interp(&self, d: &Data, con: &Con, dir: V3, scale: f64, row: &mut Row) {
        let l = self.l;
        let mut nodes: Row = Vec::new();
        for (p, &v) in con.p.verts().iter().enumerate() {
            let Some(n0) = self.interp(v) else { continue };
            for (n, w) in flex::vert_weights(l.flex(self.m, v), l.ptlocal[v]) {
                let w = con.lcw[p] * w;
                let ni = n0 + n;
                if w == 0.0 || (l.ndofadr[ni].is_none() && l.npj[ni].is_empty()) {
                    continue;
                }
                row_add(&mut nodes, ni, w);
            }
        }
        for (ni, w) in nodes {
            let w = w * scale;
            if w == 0.0 {
                continue;
            }
            if let Some(a) = l.ndofadr[ni] {
                let rtd = mat_t_vec(&d.xmat[l.nbody[ni]], dir);
                for c in 0..3 {
                    row_add(row, a + c, w * rtd[c]);
                }
            } else {
                for (j, &i) in l.npj[ni].iter().enumerate() {
                    row_add(row, i, w * along(&self.npjac[ni], j, dir));
                }
            }
        }
    }

    /// `ipc_rodEdgeElem`: the rope's element between two points.
    fn rod_edge(&self, a: usize, b: usize) -> Option<usize> {
        let f = self.l.flex(self.m, a);
        let (la, lb) = (self.l.ptlocal[a], self.l.ptlocal[b]);
        [la, lb]
            .into_iter()
            .filter_map(|v| rod::vert_elem(f, v))
            .find(|&e| {
                let v = [f.elem[2 * e], f.elem[2 * e + 1]];
                v == [la, lb] || v == [lb, la]
            })
    }

    /// `ipc_addRodTwist`: a rope's own turning slides its surface.
    fn add_twist(&self, d: &Data, v: usize, elem: Option<usize>, n: V3, t: V3, row: &mut Row) {
        let fi = self.l.flist[self.l.pt2flex[v]];
        let f = &self.m.flexes[fi];
        let Some((jnt, sgn)) = elem.and_then(|e| rod::edge_twist(self.m, fi, e)) else {
            return;
        };
        let e = elem.unwrap();
        let x = &d.flexvert_xpos[fi];
        let mut evec = sub(x[f.elem[2 * e + 1]], x[f.elem[2 * e]]);
        if normalize(&mut evec) < MINVAL {
            return;
        }
        let w = -sgn * f.radius * dot(cross(evec, n), t);
        if w != 0.0 {
            row_add(row, self.m.joints[jnt].dofadr, w);
        }
    }

    /// `ipc_tangentRow`: the pair's relative motion along `t` over the
    /// dofs, with ropes' turning if asked.
    fn tangent_row(&self, d: &Data, con: &Con, t: V3, twist: bool) -> Row {
        let l = self.l;
        let mut row = Vec::new();
        for (p, &v) in con.p.verts().iter().enumerate() {
            if let Some(a) = l.dofadr[v] {
                let rtt = mat_t_vec(&d.xmat[l.pbody[v]], t);
                for k in 0..3 {
                    row_add(&mut row, a + k, con.lcw[p] * rtt[k]);
                }
            } else {
                for (j, &i) in l.pj[v].iter().enumerate() {
                    row_add(&mut row, i, con.lcw[p] * along(&self.pjac[v], j, t));
                }
            }
        }
        if l.has_interp {
            self.add_interp(d, con, t, 1.0, &mut row);
        }
        if twist && l.has1d {
            let i = con.p.idx;
            let twists = |v: usize| {
                let f = l.flex(self.m, v);
                f.dim == 1 && rod::has_twist(f)
            };
            match con.p.ty {
                PairType::VertTri | PairType::VertGeom => {
                    if twists(i[0]) {
                        let e = rod::vert_elem(l.flex(self.m, i[0]), l.ptlocal[i[0]]);
                        self.add_twist(d, i[0], e, con.ln, t, &mut row);
                    }
                }
                PairType::EdgeEdge => {
                    for [a, b] in [[i[0], i[1]], [i[2], i[3]]] {
                        if twists(a) {
                            self.add_twist(d, a, self.rod_edge(a, b), con.ln, t, &mut row);
                        }
                    }
                }
                PairType::GeomEdge | PairType::CornerEdge => {
                    if twists(i[1]) {
                        self.add_twist(d, i[1], self.rod_edge(i[1], i[2]), con.ln, t, &mut row);
                    }
                }
                PairType::CornerTri => {}
            }
        }
        row
    }

    /// `ipc_pairFriction`.
    fn pair_friction(&self, p: &Pair) -> f64 {
        let v = p.verts();
        let flex = |v: usize| self.l.flist[self.l.pt2flex[v]];
        collision::ipc_friction(self.m, p.g, flex(v[0]), flex(v[v.len() - 1]))
    }

    /// `ipc_friction`: the friction of the pairs the step starts on, as
    /// damping along their tangents in the metric, and its force in the
    /// smooth one. Whether there is any.
    fn friction(&self, d: &mut Data, aset: &[Con], adh: Option<&Pull>) -> bool {
        if aset.is_empty() || d.efm.is_none() {
            return false;
        }
        let h = self.h;
        let mut rows = Vec::new();
        for (c, con) in aset.iter().enumerate() {
            if con.dup.is_some() || dot(con.ln, con.ln) < 0.25 {
                continue;
            }
            let s0 = con.ld0 - con.delta;
            let mut fnorm = if con.lam > 0.0 && s0 <= FRIC_REST * con.delta {
                con.lam
            } else {
                0.0
            };
            if let Some(a) = adh.filter(|a| a.fmax[c] > 0.0 && a.da[c] > MINVAL && s0 < a.da[c]) {
                let dp = ADH_PEAK * a.da[c];
                if dp > MINVAL && a.da[c] - dp > MINVAL {
                    let wadh = if s0 <= dp {
                        1.0
                    } else {
                        (a.da[c] - s0) / (a.da[c] - dp)
                    };
                    fnorm += a.fmax[c] * wadh;
                }
            }
            if fnorm <= 0.0 {
                continue;
            }
            let mu = self.pair_friction(&con.p);
            if mu <= 0.0 {
                continue;
            }
            let mut frame = [0.0; 9];
            frame[..3].copy_from_slice(&con.ln);
            make_frame(&mut frame);
            let t: [Row; 2] = std::array::from_fn(|r| {
                let a = 3 * (r + 1);
                self.tangent_row(d, con, [frame[a], frame[a + 1], frame[a + 2]], true)
            });
            let mut vt = [0.0; 2];
            for r in 0..2 {
                for &(i, w) in &t[r] {
                    vt[r] += w * d.qvel[i];
                }
            }
            // `mjd_flexContactFriction`
            let speed = (vt[0] * vt[0] + vt[1] * vt[1]).sqrt();
            let cf = mn(mu * fnorm / mx(speed, VSLIP), h * con.mu);
            let e = d.efm.as_mut().unwrap();
            for (r, t) in t.into_iter().enumerate() {
                if t.is_empty() {
                    continue;
                }
                for &(i, w) in &t {
                    e.c[i] -= cf * vt[r] * w;
                }
                let (cols, val) = t.into_iter().unzip();
                rows.push(Rank1 {
                    cols,
                    val,
                    scale: h * cf,
                });
            }
        }
        if rows.is_empty() {
            return false;
        }
        d.efm.as_mut().unwrap().set_contacts(self.m.nv, rows);
        true
    }

    /// `ipc_merit`: what the solve minimizes, at a trial tangent and its
    /// points: the Gauss term over the metric, the native rows' cost, and the
    /// pairs'.
    fn merit(
        &self,
        d: &mut Data,
        x: &[V3],
        w: &[f64],
        xfree: &[V3],
        aset: &[Con],
        adh: Option<&Pull>,
    ) -> f64 {
        let (h, nv) = (self.h, self.m.nv);
        let qacc: Vec<f64> = (0..nv)
            .map(|i| {
                if self.l.own[i] {
                    (w[i] - d.qvel[i]) / h
                } else {
                    d.qacc_smooth[i]
                }
            })
            .collect();
        let da: Vec<f64> = (0..nv).map(|i| qacc[i] - d.qacc_smooth[i]).collect();
        let mut mda = smooth::mul_sym(&d.m, &d.m_rows, &da);
        efm::mul_add(d, &mut mda, &da);
        let gauss = h * h * mj_dot(&da, &mda, nv) / 2.0;
        gauss + self.non_gauss(d, x, &qacc, xfree, aset, adh)
    }

    /// `ipc_tangentQacc`: the acceleration a tangent velocity means, the
    /// smooth one on the dofs the step does not own.
    fn tangent_qacc(&self, d: &Data, w: &[f64]) -> Vec<f64> {
        (0..self.m.nv)
            .map(|i| {
                if self.l.own[i] {
                    (w[i] - d.qvel[i]) / self.h
                } else {
                    d.qacc_smooth[i]
                }
            })
            .collect()
    }

    /// `ipc_nonGaussMerit`: the merit's native-constraint, contact and
    /// adhesion terms at `(x, qacc)`.
    fn non_gauss(
        &self,
        d: &mut Data,
        x: &[V3],
        qacc: &[f64],
        xfree: &[V3],
        aset: &[Con],
        adh: Option<&Pull>,
    ) -> f64 {
        let (h, nv) = (self.h, self.m.nv);
        let native = if d.efc_pos.is_empty() {
            0.0
        } else {
            let ja = constraint::mul_jac(d, nv, qacc);
            let jar: Vec<f64> = ja.iter().zip(&d.efc_aref).map(|(a, b)| a - b).collect();
            h * h * constraint::update(d, &jar)
        };
        let mut contact = 0.0;
        for con in aset.iter().filter(|c| c.dup.is_none()) {
            let craw = con.moved(con.ld0 - con.delta, x, xfree);
            if con.lam == 0.0 && craw >= 0.0 {
                continue;
            }
            let dd = residual(con, craw);
            if dd < 0.0 {
                contact += decay_scale(con.mu, cnt_exp(con.cnt)) * dd * dd / 2.0;
            }
        }
        let mut pull = 0.0;
        if let Some(a) = adh {
            for (c, con) in aset.iter().enumerate() {
                if a.fmax[c] > 0.0 && con.dup.is_none() {
                    pull += adhesion_energy(
                        con.moved(con.ld0 - con.delta, x, xfree),
                        a.fmax[c],
                        a.da[c],
                    );
                }
            }
        }
        native + contact + pull
    }

    /// `ipc_seedLambda`: the vertices' load of the last step shared among
    /// the pairs resting on them, those between flexes first.
    fn seed_lambda(&self, aset: &mut [Con], pal: &[f64]) {
        if aset.is_empty() || self.mass.is_empty() {
            return;
        }
        let pt2vg = &self.l.pt2vg;
        let mut rem: Vec<f64> = pt2vg
            .iter()
            .map(|&g| if pal[g] > 0.0 { pal[g] } else { 0.0 })
            .collect();
        let mut wsum = vec![0.0; rem.len()];
        let mut eng = vec![false; aset.len()];
        for (con, eng) in aset.iter_mut().zip(&mut eng) {
            con.lam = 0.0;
            if con.dup.is_some() || dot(con.ln, con.ln) < 0.25 {
                continue;
            }
            let mut smax = 0.0;
            for &v in con.p.verts() {
                if rem[v] > smax {
                    smax = rem[v];
                }
            }
            if smax <= 0.0 || con.ld0 - con.delta > mx(1e-3 * con.delta, smax / con.mu) {
                continue;
            }
            *eng = true;
            if con.between_flexes() {
                for (p, &v) in con.p.verts().iter().enumerate() {
                    wsum[v] += con.lcw[p].abs();
                }
            }
        }
        // Bounded by the lighter side.
        for (con, _) in aset
            .iter_mut()
            .zip(&eng)
            .filter(|x| *x.1 && x.0.between_flexes())
        {
            let (mut fpos, mut fneg, mut all_pos, mut all_neg) = (0.0, 0.0, true, true);
            for (p, &v) in con.p.verts().iter().enumerate() {
                let w = con.lcw[p];
                if w > 1e-6 {
                    all_pos &= rem[v] > 0.0;
                    if wsum[v] > 0.0 {
                        fpos += rem[v] * (w / wsum[v]);
                    }
                } else if w < -1e-6 {
                    all_neg &= rem[v] > 0.0;
                    if wsum[v] > 0.0 {
                        fneg += rem[v] * (-w / wsum[v]);
                    }
                }
            }
            con.lam = match (all_pos, all_neg) {
                (true, true) => mn(fpos, fneg),
                (true, false) => fpos,
                (false, true) => fneg,
                _ => mx(fpos, fneg),
            };
        }
        for (con, _) in aset
            .iter()
            .zip(&eng)
            .filter(|x| *x.1 && x.0.lam > 0.0 && x.0.between_flexes())
        {
            for (p, &v) in con.p.verts().iter().enumerate() {
                rem[v] = mx(0.0, rem[v] - con.lam * con.lcw[p].abs());
            }
        }
        wsum.fill(0.0);
        for (con, _) in aset
            .iter()
            .zip(&eng)
            .filter(|x| *x.1 && !x.0.between_flexes())
        {
            for (p, &v) in con.p.verts().iter().enumerate() {
                wsum[v] += con.lcw[p].abs();
            }
        }
        for (con, _) in aset
            .iter_mut()
            .zip(&eng)
            .filter(|x| *x.1 && !x.0.between_flexes())
        {
            let mut f = 0.0;
            for (p, &v) in con.p.verts().iter().enumerate() {
                let w = con.lcw[p].abs();
                if w > 0.0 && wsum[v] > 0.0 {
                    f += rem[v] * (w / wsum[v]);
                }
            }
            con.lam = f;
        }
    }

    /// The step's adhesion, if any flex or still geom sticks, and the least
    /// of its reaches.
    fn adhesion(&self) -> (Option<Adh>, f64) {
        let (m, l) = (self.m, self.l);
        let sticky = |x: f64| x.is_finite() && x > 0.0;
        let mut has = l.flist.iter().any(|&f| sticky(m.flexes[f].exact.adhesion));
        let (mut da_geom_max, mut least) = (0.0, 0.0);
        for g in m.geoms.iter().filter(|_| !l.flist.is_empty()) {
            if (g.contype == 0 && g.conaffinity == 0)
                || m.bodies[g.body].weldid != 0
                || !sticky(g.adhesion)
            {
                continue;
            }
            let da = adh_range(g.gap);
            if da > 0.0 {
                has = true;
                da_geom_max = if da > da_geom_max { da } else { da_geom_max };
                least = if least == 0.0 || da < least {
                    da
                } else {
                    least
                };
            }
        }
        if !has {
            return (None, least);
        }
        let (mut da_flex, mut varea) = (Vec::new(), Vec::new());
        for &fi in &l.flist {
            let f = &m.flexes[fi];
            varea.extend(if f.dim >= 2 {
                vert_area(f, true)
            } else {
                vec![0.0; f.vert0.len()]
            });
            let mut da = 0.0;
            if sticky(f.exact.adhesion) {
                da = adh_range(f.exact.gap);
                if da > 0.0 && (least == 0.0 || da < least) {
                    least = da;
                }
            }
            da_flex.push(da);
        }
        (
            Some(Adh {
                da_flex,
                da_geom_max,
                varea,
            }),
            least,
        )
    }

    /// `ipc_adhUpdateReach`: how far the broad phase looks for what is
    /// stuck: the radii, the band and the two thresholds.
    fn reach(&self, adh: Option<&Adh>, pal: &[f64]) -> Option<Vec<f64>> {
        let (l, m) = (self.l, self.m);
        let adh = adh?;
        let mut out = vec![0.0; self.rad.len()];
        let any1d = l.flist.iter().any(|&f| m.flexes[f].dim == 1);
        for (k, &fi) in l.flist.iter().enumerate() {
            let f = &m.flexes[fi];
            let off = l.fxadr[k];
            let (dim_i, ri) = (f.dim, f.radius);
            let da_f = adh.da_flex[k];
            let da_g = adh.da_geom_max;
            let da_v = if da_f > da_g { da_f } else { da_g };
            // The standoff from the midsurface: against geoms, and against
            // the other flexes it can touch.
            let st_g = if dim_i == 1 {
                ri
            } else {
                ccd::standoff(ri, DELTACAP)
            };
            let mut st_f = st_g;
            if da_f > 0.0 && ((dim_i >= 2 && ri <= 0.0) || any1d) {
                for (j, &fj) in l.flist.iter().enumerate() {
                    if j == k {
                        continue;
                    }
                    let g = &m.flexes[fj];
                    if f.contype & g.conaffinity == 0 && g.contype & f.conaffinity == 0 {
                        continue;
                    }
                    let (dim_j, rj) = (g.dim, g.radius);
                    let cand = if dim_i >= 2 && dim_j >= 2 && ri <= 0.0 && rj > 0.0 {
                        ccd::standoff(rj.min(GHAT), DELTACAP)
                    } else if dim_i == 1 && dim_j >= 2 {
                        ri + ccd::standoff(rj, DELTACAP)
                    } else if dim_i >= 2 && dim_j == 1 {
                        st_g + rj
                    } else {
                        0.0
                    };
                    if cand > st_f {
                        st_f = cand;
                    }
                }
            }
            let reach_g = if da_g > 0.0 { st_g + da_g } else { 0.0 };
            let reach_f = if da_f > 0.0 { st_f + da_f } else { 0.0 };
            let reach_v = if reach_f > reach_g { reach_f } else { reach_g };
            let load = |v: usize| pal[l.pt2vg[off + v]];
            let mut any = false;
            for lv in 0..f.vert0.len() {
                let bonded = da_v > 0.0 && load(lv) != 0.0;
                out[off + lv] = if bonded { reach_v } else { 0.0 };
                any |= bonded;
            }
            // A bonded sticky triangle's corners all reach, so the pairs
            // that could come between are gathered.
            if any && da_f > 0.0 {
                for t in surface(f) {
                    if t.iter().any(|&v| load(v) != 0.0) {
                        for v in t {
                            if reach_f > out[off + v] {
                                out[off + v] = reach_f;
                            }
                        }
                    }
                }
            }
        }
        Some(out)
    }

    /// `ipc_adhPairBonded`.
    fn bonded(&self, p: &Pair, lam: f64, s0: f64, delta: f64, pal: &[f64]) -> bool {
        if lam > 0.0 || s0 <= 1e-6 * delta {
            return true;
        }
        let load = |v: usize| pal[self.l.pt2vg[v]] != 0.0;
        match p.ty {
            PairType::VertGeom => load(p.idx[0]),
            PairType::VertTri => load(p.idx[0]) && p.idx[1..].iter().any(|&v| load(v)),
            _ => false,
        }
    }

    /// `ipc_vertNormals`.
    fn normals(&self, x: &[V3]) -> Vec<V3> {
        let mut n = vec![[0.0; 3]; x.len()];
        for (k, &fi) in self.l.flist.iter().enumerate() {
            let f = &self.m.flexes[fi];
            if f.dim != 2 || f.exact.adhesion <= 0.0 {
                continue;
            }
            let off = self.l.fxadr[k];
            for t in f.elem.chunks_exact(3) {
                let [a, b, c] = [off + t[0], off + t[1], off + t[2]];
                let cr = cross(sub(x[b], x[a]), sub(x[c], x[a]));
                for v in [a, b, c] {
                    n[v] = add(n[v], cr);
                }
            }
            for n in &mut n[off..off + f.vert0.len()] {
                normalize(n);
            }
        }
        n
    }

    /// `ipc_buildAdhParams`: how strongly and how far each pair sticks; of
    /// a vertex's triangles only the closest in each flex, and none behind
    /// another.
    fn pulls(&self, adh: &Adh, aset: &[Con], x: &[V3], pal: &[f64]) -> Pull {
        let (m, l) = (self.m, self.l);
        let mut out = Pull {
            fmax: vec![0.0; aset.len()],
            da: vec![0.0; aset.len()],
        };
        if aset.is_empty() {
            return out;
        }
        let vnrm = self.normals(x);
        let nfd = l.flist.len();
        let two = nfd > 0 && x.len() <= 65536 / nfd;
        let mut best: Vec<Option<usize>> = vec![None; if two { x.len() * nfd } else { x.len() }];
        let (mut any_adh, mut any_vt) = (false, false);
        let side = |s: u8| if s == 1 { 1.0 } else { -1.0 };
        let holds = |fmax: f64, da: f64| {
            let dp = ADH_PEAK * da;
            !(dp <= MINVAL
                || da - dp <= MINVAL
                || !(fmax / dp > MINVAL)
                || !(fmax / dp).is_finite()
                || !(fmax / (da - dp)).is_finite())
        };
        for (c, con) in aset.iter().enumerate() {
            any_vt |= con.p.ty == PairType::VertTri;
            if con.dup.is_some() || dot(con.ln, con.ln) < 0.25 {
                continue;
            }
            let v = con.p.idx[0];
            if con.p.ty == PairType::VertGeom {
                let k = l.pt2flex[v];
                let f = &m.flexes[l.flist[k]];
                let g = &m.geoms[con.p.g.unwrap()];
                let (pf, pg) = (f.priority, g.priority);
                let delta = self.standoff(&con.p);
                let s0 = con.ld0 - delta;
                let da_f = adh.da_flex[k];
                let sigma = f.exact.adhesion;
                let mut f_flex = 0.0;
                if pf >= pg
                    && sigma.is_finite()
                    && sigma > 0.0
                    && da_f > MINVAL
                    && adh.varea[v] > 0.0
                {
                    let s = f.exact.adhesionside;
                    let side_w = if s != 0 && f.dim == 2 {
                        adh_side_weight(side(s) * -dot(con.ln, vnrm[v]))
                    } else {
                        1.0
                    };
                    if side_w > 0.0 {
                        f_flex = sigma * adh.varea[v] * side_w;
                    }
                }
                let (mut f_geom, mut da_g) = (0.0, 0.0);
                if pg >= pf && g.adhesion.is_finite() && g.adhesion > 0.0 {
                    da_g = adh_range(g.gap);
                    if da_g > MINVAL {
                        f_geom = g.adhesion;
                    }
                }
                let (fmax, da) = if pg > pf {
                    (f_geom, da_g)
                } else if pf > pg {
                    (f_flex, da_f)
                } else {
                    let mut da = 0.0;
                    if f_flex > 0.0 && da_f > da {
                        da = da_f;
                    }
                    if f_geom > 0.0 && da_g > da {
                        da = da_g;
                    }
                    (f_flex + f_geom, da)
                };
                if !fmax.is_finite()
                    || fmax <= 0.0
                    || da <= MINVAL
                    || s0 >= da
                    || !self.bonded(&con.p, con.lam, s0, delta, pal)
                    || !holds(fmax, da)
                {
                    continue;
                }
                out.fmax[c] = fmax;
                out.da[c] = da;
                any_adh = true;
            } else if con.p.ty == PairType::VertTri {
                let [_, a, b, cc] = con.p.idx;
                let (k1, k2) = (l.pt2flex[v], l.pt2flex[a]);
                let (i1, i2) = (l.flist[k1], l.flist[k2]);
                let (f1, f2) = (&m.flexes[i1], &m.flexes[i2]);
                let strength = |f: &Flex, o: &Flex, da: f64| {
                    let s = f.exact.adhesion;
                    if f.priority >= o.priority && s.is_finite() && da > MINVAL {
                        s
                    } else {
                        0.0
                    }
                };
                let mut s1 = strength(f1, f2, adh.da_flex[k1]);
                let mut s2 = strength(f2, f1, adh.da_flex[k2]);
                if s1 <= 0.0 && s2 <= 0.0 {
                    continue;
                }
                let delta = self.standoff(&con.p);
                let s0 = con.ld0 - delta;
                let mut da_max = 0.0;
                if s1 > 0.0 && adh.da_flex[k1] > da_max {
                    da_max = adh.da_flex[k1];
                }
                if s2 > 0.0 && adh.da_flex[k2] > da_max {
                    da_max = adh.da_flex[k2];
                }
                if da_max <= MINVAL || s0 >= da_max || !self.bonded(&con.p, con.lam, s0, delta, pal)
                {
                    continue;
                }
                let mut nt = cross(sub(x[b], x[a]), sub(x[cc], x[a]));
                let nnorm = normalize(&mut nt);
                if nnorm < MINVAL {
                    continue;
                }
                let area = mn(0.5 * adh.varea[v], 0.5 * nnorm);
                if area <= 0.0 {
                    continue;
                }
                if i1 == i2
                    && f1.dim == 2
                    && (dot(con.ln, nt).abs() <= ADH_SELF_COS
                        || dot(con.ln, vnrm[v]).abs() <= ADH_SELF_COS)
                {
                    continue;
                }
                if s1 > 0.0 && f1.exact.adhesionside != 0 && f1.dim == 2 {
                    s1 *= adh_side_weight(side(f1.exact.adhesionside) * -dot(con.ln, vnrm[v]));
                }
                if s2 > 0.0 && f2.exact.adhesionside != 0 && f2.dim == 2 {
                    s2 *= adh_side_weight(side(f2.exact.adhesionside) * dot(con.ln, nt));
                }
                let (sigma, da) = if s1 > s2 || (s1 == s2 && adh.da_flex[k1] >= adh.da_flex[k2]) {
                    (s1, adh.da_flex[k1])
                } else {
                    (s2, adh.da_flex[k2])
                };
                if !sigma.is_finite() || sigma <= 0.0 || da <= MINVAL || s0 >= da {
                    continue;
                }
                let fmax = sigma * area;
                if !fmax.is_finite() || fmax <= 0.0 || !holds(fmax, da) {
                    continue;
                }
                let slot = if two { v * nfd + k2 } else { v };
                if let Some(prev) = best[slot] {
                    if con.ld0 >= aset[prev].ld0 {
                        continue;
                    }
                    out.fmax[prev] = 0.0;
                    out.da[prev] = 0.0;
                } else {
                    any_adh = true;
                }
                best[slot] = Some(c);
                out.fmax[c] = fmax;
                out.da[c] = da;
            }
        }
        if !any_adh || !any_vt {
            return out;
        }
        // Each vertex's triangles, the last first.
        let mut by_vert: Vec<Vec<usize>> = vec![Vec::new(); x.len()];
        for (o, con) in aset.iter().enumerate().rev() {
            if con.p.ty == PairType::VertTri {
                by_vert[con.p.idx[0]].push(o);
            }
        }
        for (c, con) in aset.iter().enumerate() {
            if out.fmax[c] <= 0.0 || !(con.ld0 > MINVAL) || dot(con.ln, con.ln) < 0.25 {
                continue;
            }
            let v = con.p.idx[0];
            let kv = l.pt2flex[v];
            let fv = &m.flexes[l.flist[kv]];
            let tri = con.p.ty == PairType::VertTri;
            let kc = tri.then(|| l.pt2flex[con.p.idx[1]]);
            let dir = con.ln.map(|x| -x);
            let nq = if tri && nfd >= 3 { 4 } else { 1 };
            let behind = (0..nq).any(|q| {
                by_vert[con.p.idx[q]].iter().any(|&o| {
                    let occ = &aset[o];
                    if o == c || (q == 0 && occ.ld0 >= con.ld0) || occ.p.idx[1..].contains(&v) {
                        return false;
                    }
                    let ko = l.pt2flex[occ.p.idx[1]];
                    if Some(ko) == kc {
                        return false;
                    }
                    if q > 0 {
                        let fo = &m.flexes[l.flist[ko]];
                        if ko == kv
                            || (fv.contype & fo.conaffinity == 0
                                && fo.contype & fv.conaffinity == 0)
                        {
                            return false;
                        }
                    }
                    seg_hits_tri(x[v], dir, con.ld0, [1, 2, 3].map(|i| x[occ.p.idx[i]]))
                })
            });
            if behind {
                out.fmax[c] = 0.0;
                out.da[c] = 0.0;
            }
        }
        out
    }

    /// `ipc_candAdhRange`: how far a candidate that is stuck reaches.
    fn cand_reach(&self, adh: &Adh, pal: &[f64], p: &Pair) -> f64 {
        let (m, l) = (self.m, self.l);
        let load = |v: usize| pal[l.pt2vg[v]] != 0.0;
        let v = p.idx[0];
        let sticky = |x: f64| x.is_finite() && x > 0.0;
        match p.ty {
            PairType::VertGeom => {
                if !load(v) {
                    return 0.0;
                }
                let (f, g) = (l.flex(m, v), &m.geoms[p.g.unwrap()]);
                let da_f = if f.priority >= g.priority && sticky(f.exact.adhesion) {
                    adh.da_flex[l.pt2flex[v]]
                } else {
                    0.0
                };
                let da_g = if g.priority >= f.priority && sticky(g.adhesion) {
                    adh_range(g.gap)
                } else {
                    0.0
                };
                if da_f > da_g {
                    da_f
                } else {
                    da_g
                }
            }
            PairType::VertTri => {
                if !load(v) || !p.idx[1..].iter().any(|&v| load(v)) {
                    return 0.0;
                }
                let (f1, f2) = (l.flex(m, v), l.flex(m, p.idx[1]));
                let (da1, da2) = (adh.da_flex[l.pt2flex[v]], adh.da_flex[l.pt2flex[p.idx[1]]]);
                let mut da = 0.0;
                if f1.priority >= f2.priority && sticky(f1.exact.adhesion) && da1 > da {
                    da = da1;
                }
                if f2.priority >= f1.priority && sticky(f2.exact.adhesion) && da2 > da {
                    da = da2;
                }
                da
            }
            _ => 0.0,
        }
    }

    /// The gap a candidate is admitted within.
    fn admit_limit(&self, adh: Option<&Adh>, pal: &[f64], p: &Pair) -> f64 {
        let mut lim = if self.l.pair_has_1d(self.m, p) {
            self.standoff1d(p)
        } else {
            0.0
        };
        if let Some(adh) = adh {
            let da = self.cand_reach(adh, pal, p);
            if da > 0.0 {
                let far = self.standoff(p) + da;
                if far > lim {
                    lim = far;
                }
            }
        }
        lim
    }

    /// `ipc_pointOwnedDof`: a dof that moves a point.
    fn point_dof(&self, v: usize) -> Option<usize> {
        let l = self.l;
        let own = |i: &usize| l.own[*i];
        if let Some(i) = l.dofadr[v]
            .filter(own)
            .or_else(|| l.pj[v].first().copied().filter(own))
        {
            return Some(i);
        }
        if let Some(n0) = self.interp(v) {
            let nn = l.flex(self.m, v).nodebody.len();
            for ni in n0..n0 + nn {
                if let Some(i) = l.ndofadr[ni]
                    .filter(own)
                    .or_else(|| l.npj[ni].first().copied().filter(own))
                {
                    return Some(i);
                }
            }
        }
        l.own.iter().position(|o| *o)
    }

    /// A pair as a row of the solve: its Jacobian in the reference's
    /// `h²`-scaled units, its stiffness and its reference; pulling where
    /// `sgn` is −1. None if it has nothing to say.
    fn row(&self, d: &Data, con: &Con, xfree: &[V3], pull: Option<(f64, f64)>) -> Option<EfcRow> {
        let l = self.l;
        let h = self.h;
        let ih2 = 1.0 / (h * h);
        let h2 = 1.0 / ih2;
        let (sgn, stiff, mut refc) = match pull {
            None => (
                1.0,
                decay_scale(con.mu, cnt_exp(con.cnt)),
                -residual(con, con.ld0 - con.delta),
            ),
            Some((fmax, da)) => {
                let dp = ADH_PEAK * da;
                if dp <= MINVAL {
                    return None;
                }
                (-1.0, fmax / dp, con.ld0 - con.delta)
            }
        };
        let dd = stiff * ih2;
        if !(dd > MINVAL) || !dd.is_finite() {
            return None;
        }
        let (mut free, mut extra): (Row, Row) = (Vec::new(), Vec::new());
        let mut interp = false;
        for (p, &v) in con.p.verts().iter().enumerate() {
            let vel = match l.dofadr[v] {
                Some(a) => {
                    let r = &d.xmat[l.pbody[v]];
                    let rtn = mat_t_vec(r, con.ln);
                    for k in 0..3 {
                        free.push((a + k, sgn * con.lcw[p] * rtn[k] * h2));
                    }
                    mat_vec(r, [d.qvel[a], d.qvel[a + 1], d.qvel[a + 2]])
                }
                None if !l.pj[v].is_empty() => {
                    for (j, &i) in l.pj[v].iter().enumerate() {
                        let mut nj = 0.0;
                        for k in 0..3 {
                            nj += con.ln[k] * self.pjac[v][k][j];
                        }
                        row_add(&mut extra, i, sgn * con.lcw[p] * nj * h2);
                    }
                    self.pvel[v]
                }
                None => {
                    interp |= self.interp(v).is_some();
                    if self.interp(v).is_none() || !l.moving[v] {
                        continue;
                    }
                    self.pvel[v]
                }
            };
            for k in 0..3 {
                refc -= sgn * con.lcw[p] * con.ln[k] * (self.xold[v][k] + h * vel[k] - xfree[v][k]);
            }
        }
        if interp {
            self.add_interp(d, con, con.ln, sgn * h2, &mut extra);
        }
        if (free.is_empty() && extra.is_empty()) || !refc.is_finite() {
            return None;
        }
        Some(EfcRow {
            free,
            extra,
            d: dd,
            aref: refc,
        })
    }
}

/// A pair's row: the free points' entries, the others', its stiffness and
/// reference.
struct EfcRow {
    free: Row,
    extra: Row,
    d: f64,
    aref: f64,
}

/// `mjd_flexContactResidual`: the gap less the wall, at `lam/mu`.
fn residual(con: &Con, craw: f64) -> f64 {
    craw - 0.0
        - if con.lam != 0.0 {
            con.lam / con.mu
        } else {
            0.0
        }
}

/// A chain's motion of a point, and that along a direction by one dof.
fn ride(jac: &[Vec<f64>; 3], chain: &[usize], v: &[f64]) -> V3 {
    std::array::from_fn(|k| {
        chain
            .iter()
            .zip(&jac[k])
            .fold(0.0, |s, (&i, j)| s + j * v[i])
    })
}
fn along(jac: &[Vec<f64>; 3], j: usize, t: V3) -> f64 {
    let mut s = 0.0;
    for k in 0..3 {
        s += t[k] * jac[k][j];
    }
    s
}

/// `ipc_efcPublish`: the pairs' rows after the native ones, for one solve.
fn publish(d: &mut Data, nv: usize, rows: &[EfcRow]) {
    for r in rows {
        d.efc_type.push(EfcType::ContactFrictionless);
        d.efc_id.push(usize::MAX);
        d.efc_pos.push(0.0);
        d.efc_margin.push(0.0);
        d.efc_frictionloss.push(0.0);
        d.efc_diag_approx.push(0.0);
        d.efc_r.push(1.0 / r.d);
        d.efc_d.push(r.d);
        d.efc_kbip.push([0.0; 4]);
        d.efc_vel.push(0.0);
        d.efc_aref.push(r.aref);
        d.efc_b.push(0.0);
        d.efc_force.push(0.0);
        d.efc_state.push(EfcState::Satisfied);
        let at = d.efc_j.len();
        d.efc_j.resize(at + nv, 0.0);
        let j = &mut d.efc_j[at..];
        for &(c, x) in &r.free {
            j[c] = x;
        }
        for &(c, x) in &r.extra {
            j[c] += x;
        }
        if d.jac_sparse {
            let mut cols: Vec<usize> = r.free.iter().chain(&r.extra).map(|e| e.0).collect();
            cols.sort_unstable();
            cols.dedup();
            d.efc_cols.push(cols);
        }
    }
}

/// `ipc_efcRowForce` and `ipc_efcRestore`: the rows taken off again, and
/// the force they had.
fn unpublish(
    d: &mut Data,
    nv: usize,
    n: usize,
    saved: (Vec<f64>, Vec<EfcState>, Vec<f64>),
) -> Vec<f64> {
    let mut res = vec![0.0; nv];
    for r in n..d.efc_pos.len() {
        let f = d.efc_force[r];
        if f == 0.0 {
            continue;
        }
        for (res, j) in res.iter_mut().zip(&d.efc_j[r * nv..(r + 1) * nv]) {
            *res += j * f;
        }
    }
    d.efc_type.truncate(n);
    d.efc_id.truncate(n);
    d.efc_j.truncate(n * nv);
    d.efc_cols.truncate(n);
    d.efc_kbip.truncate(n);
    for v in [
        &mut d.efc_pos,
        &mut d.efc_margin,
        &mut d.efc_frictionloss,
        &mut d.efc_diag_approx,
        &mut d.efc_r,
        &mut d.efc_d,
        &mut d.efc_vel,
        &mut d.efc_aref,
    ] {
        v.truncate(n);
    }
    (d.efc_force, d.efc_state, d.efc_b) = saved;
    res
}

/// The smooth acceleration again after its force has changed.
fn smooth_again(m: &Model, d: &mut Data) {
    if d.efm.is_some() {
        let f = efm::smooth_force(d);
        d.qacc_smooth = efm::solve(m, d, &f);
    } else {
        let mut x = d.qfrc_smooth.clone();
        smooth::solve_m(m, d, &mut x);
        d.qacc_smooth = x;
    }
}

/// One step (`mj_ipc`).
pub fn step(m: &Model, d: &mut Data) {
    let l = match Layout::new(m) {
        Ok(l) => l,
        Err(e) => panic!("{e}"),
    };
    let mut pal = std::mem::take(&mut d.flexvert_lambda);
    let mut age = std::mem::take(&mut d.flexvert_conage);
    if !advance(m, d, &l, &mut pal, &mut age) {
        pal.fill(0.0);
    }
    d.flexvert_lambda = pal;
    d.flexvert_conage = age;
}

/// Whether the step was made; not when the acceleration is bad, which is
/// left in `qacc`.
fn advance(m: &Model, d: &mut Data, l: &Layout, pal: &mut [f64], age: &mut [i32]) -> bool {
    let nv = m.nv;
    let h = m.opt.timestep;
    let mut cx = Ctx::new(m, d, l);
    let npt = cx.xold.len();
    let isl = island::find(m, d);

    // The tangents, as end velocities: the iterate, the committed one, and
    // free flight. The step starts at rest.
    let mut w = vec![0.0; nv];
    let mut wfree = vec![0.0; nv];
    let free_flight = |d: &Data| -> Vec<f64> {
        (0..nv)
            .map(|i| {
                if l.own[i] {
                    d.qvel[i] + h * d.qacc_smooth[i]
                } else {
                    0.0
                }
            })
            .collect()
    };
    let mut wtil = free_flight(d);
    let mut xtil = cx.points(d, &wtil);
    let mut qfrc_rows = vec![0.0; nv];
    let blown = |x: &[V3], x0: Option<&[V3]>| -> Option<(usize, f64)> {
        (0..npt).filter(|&v| l.dynamic[v]).find_map(|v| {
            (0..3)
                .map(|c| x[v][c] - x0.map_or(0.0, |x0| x0[v][c]))
                .find(|x| !x.is_finite())
                .map(|x| (v, x))
        })
    };
    let mut bad = (0..nv).find(|&i| l.own[i] && (is_bad(d.qacc_smooth[i]) || is_bad(wtil[i])));
    if bad.is_none()
        && let Some((v, x)) = blown(&xtil, None)
    {
        bad = cx.point_dof(v);
        if let Some(i) = bad.filter(|&i| !is_bad(d.qacc[i])) {
            d.qacc[i] = x;
        }
    }
    if let Some(i) = bad {
        if !is_bad(d.qacc[i]) {
            d.qacc[i] = if is_bad(d.qacc_smooth[i]) {
                d.qacc_smooth[i]
            } else {
                wtil[i]
            };
        }
        cx.restore_pose(d);
        return false;
    }
    let mut x = if l.npa == 0 {
        cx.xold.clone()
    } else {
        cx.points(d, &w)
    };

    let (adh, min_adh_da) = cx.adhesion();
    let adh = adh.as_ref();
    let mut topo = Topo::new(m, d, npt, &l.dynamic, &l.flist, &l.fxadr);
    let mut adh_reach = cx.reach(adh, pal);
    let (thresh, thresh_geom) = (3.0 * GHAT, GHAT);
    let cand = ccd::candidates(
        m,
        d,
        &Sweep {
            x: &x,
            radii: &cx.rad,
            thresh,
            thresh_geom,
            dfrom: &cx.xold,
            dto: &xtil,
            ghat: GHAT,
            adh_reach: adh_reach.as_deref(),
            dynamic: &l.dynamic,
            flist: &l.flist,
            fxadr: &l.fxadr,
        },
        &mut topo,
    );
    // Nothing near: free flight is the better start.
    if cand.is_empty() {
        for i in (0..nv).filter(|&i| l.isflexdof[i]) {
            w[i] = wtil[i];
        }
        x = if l.artic {
            cx.points(d, &w)
        } else {
            xtil.clone()
        };
    }
    let mut aset: Vec<Con> = cand
        .iter()
        .map(|p| Con::new(*p, con_age(p, age, &l.pt2vg)))
        .collect();
    let mut xfree = cx.xold.clone();
    // Friction, lagged, for the length of the step.
    let mut saved: Option<(Vec<f64>, Vec<f64>)> = None;
    let mut pull0 = None;
    // `qacc_smooth` may go unsolved after the friction joins the metric and
    // the softening adhesion the force, when the primal solver starts from
    // the warm start and the step owns every dof (`can_skip_smooth`).
    let nown = l.own.iter().filter(|&&o| o).count();
    let can_skip_smooth = d.efm.is_some()
        && efm::can_skip_qacc_smooth(m, d)
        && nown == nv
        && !super::sleep::filtering(m, d);
    let mut fric_skipped = false;
    if !aset.is_empty() {
        cx.init_pairs(&mut aset);
        cx.linearize(d, &topo, &xfree, &mut aset);
        cx.seed_lambda(&mut aset, pal);
        pull0 = adh.map(|a| cx.pulls(a, &aset, &xfree, pal));
        let before = d.efm.as_ref().map(|e| (e.c.clone(), d.qacc_smooth.clone()));
        if cx.friction(d, &aset, pull0.as_ref()) {
            saved = before;
            if can_skip_smooth {
                fric_skipped = true;
            } else {
                smooth_again(m, d);
                wtil = free_flight(d);
                xtil = cx.points(d, &wtil);
                x = if l.npa == 0 {
                    cx.xold.clone()
                } else {
                    cx.points(d, &w)
                };
            }
        }
    }
    let restore = |d: &mut Data| {
        if let Some(e) = &mut d.efm {
            e.set_contacts(nv, Vec::new());
            if let Some((c, a)) = &saved {
                e.c.clone_from(c);
                d.qacc_smooth.clone_from(a);
            }
        }
    };
    // What the softening adhesion's force is added to for each solve.
    let mut base = adh.map(|_| {
        (
            d.efm.as_ref().map(|e| e.c.clone()),
            d.qfrc_smooth.clone(),
            d.qacc_smooth.clone(),
        )
    });

    let mut beta = 0.0;
    let (mut stall, mut hold) = (0, 0);
    let mut ls_alpha: f64;
    bad = None;
    for outer in 0..if l.own.contains(&true) { OUTER_CAP } else { 0 } {
        if outer > 0 {
            cx.linearize(d, &topo, &xfree, &mut aset);
        }
        let mut sticking = false;
        let pull = adh
            .filter(|_| !aset.is_empty())
            .map(|a| match pull0.take() {
                Some(p) if outer == 0 => p,
                _ => cx.pulls(a, &aset, &xfree, pal),
            });
        let pull = pull.as_ref();
        let mut soft: Option<Vec<f64>> = None;
        let mut soft_skipped = false;
        if let Some(a) = pull {
            for (c, con) in aset.iter().enumerate() {
                if a.fmax[c] <= 0.0 || a.da[c] <= MINVAL {
                    continue;
                }
                let s0 = con.ld0 - cx.standoff(&con.p);
                sticking |= s0 < a.da[c];
                let dp = ADH_PEAK * a.da[c];
                if dp > MINVAL && a.da[c] - dp > MINVAL && s0 > dp && s0 < a.da[c] {
                    let soft = soft.get_or_insert_with(|| vec![0.0; nv]);
                    let f0 = a.fmax[c] * (a.da[c] - s0) / (a.da[c] - dp);
                    for (i, w) in cx.tangent_row(d, con, con.ln, false) {
                        soft[i] -= f0 * w;
                    }
                }
            }
            if let Some(s) = &soft {
                let metric = d.efm.is_some();
                let f = match &mut d.efm {
                    Some(e) => &mut e.c,
                    None => &mut d.qfrc_smooth,
                };
                f.iter_mut().zip(s).for_each(|(f, s)| *f += s);
                if metric && can_skip_smooth {
                    soft_skipped = true;
                } else {
                    smooth_again(m, d);
                }
            }
        }
        // The working set: the pairs that can push, or pull, at free flight
        // or at the iterate.
        let at_xfree = outer == 0 && !aset.is_empty() && l.npa == 0;
        let mut ws = vec![false; aset.len()];
        let mut ws_adh = vec![false; aset.len()];
        for (c, con) in aset.iter().enumerate().filter(|x| x.1.dup.is_none()) {
            let s0 = con.ld0 - con.delta;
            let mut r = s0;
            if con.lam != 0.0 {
                r -= con.lam / con.mu;
            }
            let dtil = con.moved(0.0, &xtil, &xfree);
            let dcur = if at_xfree {
                0.0
            } else {
                con.moved(0.0, &x, &xfree)
            };
            ws[c] = r + dtil < 0.0 || r + dcur < 0.0;
            if let Some(a) = pull.filter(|a| a.fmax[c] > 0.0 && a.da[c] > 0.0) {
                let dp = ADH_PEAK * a.da[c];
                if s0 <= dp && (s0 > 0.0 || s0 + dtil > 0.0 || s0 + dcur > 0.0) {
                    ws_adh[c] = true;
                    sticking = true;
                }
            }
        }
        let warm = d.qacc_warmstart.clone();
        let mut wprop;
        let mut xprop;
        loop {
            let mut rows = Vec::new();
            for (c, con) in aset.iter().enumerate().filter(|x| ws[x.0]) {
                let _ = c;
                rows.extend(cx.row(d, con, &xfree, None));
            }
            if let Some(a) = pull {
                for (c, con) in aset.iter().enumerate().filter(|x| ws_adh[x.0]) {
                    rows.extend(cx.row(d, con, &xfree, Some((a.fmax[c], a.da[c]))));
                }
            }
            let niter = d.solver_niter;
            let n = d.efc_pos.len();
            let native = (d.efc_force.clone(), d.efc_state.clone(), d.efc_b.clone());
            publish(d, nv, &rows);
            // A skipped smooth solve is made now if there are no rows to
            // start from the warm start for (`mj_fwdConstraintSkip`).
            let mut smooth_skipped = if soft.is_some() {
                soft_skipped
            } else {
                fric_skipped
            };
            if smooth_skipped && d.efc_pos.is_empty() {
                smooth_again(m, d);
                if soft.is_none() {
                    if let Some(b) = &mut base {
                        b.2.clone_from(&d.qacc_smooth);
                    }
                    fric_skipped = false;
                } else {
                    soft_skipped = false;
                }
                smooth_skipped = false;
            }
            let skip = smooth_skipped && !d.efc_pos.is_empty();
            let prior = d.efm.as_ref().map(|e| e.skip);
            if skip && let Some(e) = &mut d.efm {
                e.skip = efm::Skip::All;
            }
            solver::fwd_constraint_whole(m, d, isl.as_ref());
            if let (Some(e), Some(p)) = (&mut d.efm, prior) {
                e.skip = p;
            }
            qfrc_rows = unpublish(d, nv, n, native);
            if let Some(s) = &soft {
                qfrc_rows.iter_mut().zip(s).for_each(|(f, s)| *f += s);
            }
            d.solver_niter += niter;
            bad = (0..nv).find(|&i| l.own[i] && is_bad(d.qacc[i]));
            wprop = (0..nv)
                .map(|i| {
                    if l.own[i] {
                        d.qvel[i] + h * d.qacc[i]
                    } else {
                        0.0
                    }
                })
                .collect::<Vec<f64>>();
            xprop = Vec::new();
            if bad.is_some() {
                break;
            }
            xprop = cx.points(d, &wprop);
            // Those left out that the proposal violates join.
            let mut more = false;
            for (c, con) in aset.iter().enumerate().filter(|x| x.1.dup.is_none()) {
                if !ws[c] {
                    let mut r = con.ld0 - con.delta;
                    if con.lam != 0.0 {
                        r -= con.lam / con.mu;
                    }
                    if con.moved(r, &xprop, &xfree) < -WS_TOL {
                        ws[c] = true;
                        more = true;
                    }
                }
                if let Some(a) = pull.filter(|a| !ws_adh[c] && a.fmax[c] > 0.0 && a.da[c] > 0.0) {
                    let s0 = con.ld0 - con.delta;
                    if s0 <= ADH_PEAK * a.da[c] && con.moved(s0, &xprop, &xfree) > WS_TOL {
                        ws_adh[c] = true;
                        sticking = true;
                        more = true;
                    }
                }
            }
            if !more {
                break;
            }
            d.qacc_warmstart.clone_from(&d.qacc);
        }
        d.qacc_warmstart = warm;
        if soft.is_some() {
            let (c, f, a) = base.as_ref().unwrap();
            match (&mut d.efm, c) {
                (Some(e), Some(c)) => e.c.clone_from(c),
                _ => d.qfrc_smooth.clone_from(f),
            }
            d.qacc_smooth.clone_from(a);
        }
        if bad.is_some() {
            break;
        }
        let ddw: Vec<f64> = (0..nv)
            .map(|i| if l.own[i] { wprop[i] - w[i] } else { 0.0 })
            .collect();
        if l.artic {
            cx.tree_pose(d, &w);
        }
        // Whether the flexes and the trees have each converged.
        let (mut maxf, mut maxa) = (0.0, 0.0);
        for i in (0..nv).filter(|&i| l.own[i]) {
            let a = if ddw[i] < 0.0 { -ddw[i] } else { ddw[i] };
            let top = if l.isflexdof[i] { &mut maxf } else { &mut maxa };
            if a > *top {
                *top = a;
            }
        }
        let mut tol = VEL_TOL;
        if sticking && min_adh_da > 0.0 {
            let mut t = 0.02 * min_adh_da / h;
            if t < 1e-4 {
                t = 1e-4;
            }
            if t < tol {
                tol = t;
            }
        }
        let converged = maxf <= tol && maxa <= VEL_TOL;
        // The line search, the last trial taken whatever it costs.
        if converged {
            w = wprop;
            x = xprop;
            ls_alpha = 1.0;
        } else {
            // With the smooth solve deferred there is no `a*`: the Gauss
            // term's change is exact from its gradient and curvature at `w`.
            let mut g0 = Vec::new();
            let (mut qacc0, mut lin, mut quad) = (Vec::new(), 0.0, 0.0);
            let e0 = if fric_skipped {
                qacc0 = cx.tangent_qacc(d, &w);
                g0 = smooth::mul_sym(&d.m, &d.m_rows, &qacc0);
                efm::mul_add(d, &mut g0, &qacc0);
                let e = d.efm.as_ref().unwrap();
                for i in 0..nv {
                    g0[i] -= d.qfrc_smooth[i] + e.c[i] + e.ca.as_ref().map_or(0.0, |ca| ca[i]);
                }
                cx.non_gauss(d, &x, &qacc0, &xfree, &aset, pull)
            } else {
                cx.merit(d, &x, &w, &xfree, &aset, pull)
            };
            let mut alpha = 1.0;
            let (mut wn, mut xn) = (wprop, xprop);
            for ls in 0..8 {
                if ls > 0 {
                    wn = (0..nv)
                        .map(|i| if l.own[i] { w[i] + alpha * ddw[i] } else { 0.0 })
                        .collect();
                    xn = cx.points(d, &wn);
                }
                let de = if fric_skipped {
                    let qacc_tr = cx.tangent_qacc(d, &wn);
                    if ls == 0 {
                        // `wn = w + alpha·ddw` on every dof, so the change scales
                        // with alpha and the halvings reuse these.
                        let da: Vec<f64> = (0..nv).map(|i| qacc_tr[i] - qacc0[i]).collect();
                        let mut mda = smooth::mul_sym(&d.m, &d.m_rows, &da);
                        efm::mul_add(d, &mut mda, &da);
                        lin = mj_dot(&da, &g0, nv);
                        quad = mj_dot(&da, &mda, nv) / 2.0;
                    }
                    let deg = h * h * alpha * (lin + alpha * quad);
                    let etr = cx.non_gauss(d, &xn, &qacc_tr, &xfree, &aset, pull);
                    deg + (etr - e0)
                } else {
                    cx.merit(d, &xn, &wn, &xfree, &aset, pull) - e0
                };
                if de <= 1e-12 {
                    break;
                }
                alpha /= 2.0;
            }
            w = wn;
            x = xn;
            ls_alpha = alpha;
        }
        if let Some((v, dv)) = blown(&x, Some(&xfree)) {
            bad = cx.point_dof(v);
            if let Some(i) = bad.filter(|&i| !is_bad(d.qacc[i])) {
                d.qacc[i] = dv;
            }
        }
        if bad.is_some() {
            break;
        }
        // The multipliers; the candidates along the way there; how far the
        // committed position may follow.
        lam_update(&x, &xfree, &mut aset, pal, &l.pt2vg, pull);
        age_step(age, &aset, &l.pt2vg);
        let dxp: Vec<V3> = (0..npt)
            .map(|v| {
                if l.dynamic[v] {
                    sub(x[v], xfree[v])
                } else {
                    [0.0; 3]
                }
            })
            .collect();
        if adh.is_some() {
            adh_reach = cx.reach(adh, pal);
        }
        let cand = ccd::candidates(
            m,
            d,
            &Sweep {
                x: &xfree,
                radii: &cx.rad,
                thresh,
                thresh_geom,
                dfrom: &xfree,
                dto: &x,
                ghat: GHAT,
                adh_reach: adh_reach.as_deref(),
                dynamic: &l.dynamic,
                flist: &l.flist,
                fxadr: &l.fxadr,
            },
            &mut topo,
        );
        let mut ac = 1.0;
        let mut hold_now = false;
        if cand.is_empty() {
            merge(&mut aset, &[], &mut [], pal, age, &l.pt2vg);
            cx.init_pairs(&mut aset);
            hold = 0;
        } else {
            let gap = |d: &Data, x: &[V3], p: &Pair, cut: f64| {
                ccd::pair_gap(p, m, d, x, &topo, &cx.rad, cut).0
            };
            let cgap: Vec<f64> = cand.iter().map(|p| gap(d, &xfree, p, 1e30)).collect();
            let (a, appr, toi) = ccd::advance(m, d, &xfree, &dxp, &topo, &cand, &cgap, &l.pt2flex);
            ac = a;
            // A candidate joins if it is close or closes now, and of those
            // closing only what one of its vertices meets first.
            let mut admit: Vec<u8> = Vec::with_capacity(cand.len());
            let lims: Vec<f64> = cand.iter().map(|p| cx.admit_limit(adh, pal, p)).collect();
            for (c, p) in cand.iter().enumerate() {
                admit.push(if appr[c] || cgap[c] <= lims[c] {
                    1
                } else if l.pair_has_1d(m, p) && gap(d, &x, p, lims[c]) <= lims[c] {
                    2
                } else {
                    0
                });
            }
            let mut first = vec![2.0; npt];
            for (c, p) in cand.iter().enumerate().filter(|x| appr[x.0]) {
                for &v in p.verts() {
                    if toi[c] < first[v] {
                        first[v] = toi[c];
                    }
                }
            }
            for (c, p) in cand.iter().enumerate().filter(|x| appr[x.0]) {
                if cgap[c] > lims[c] {
                    admit[c] = p.verts().iter().any(|&v| toi[c] <= first[v] + 1e-12) as u8;
                }
            }
            merge(&mut aset, &cand, &mut admit, pal, age, &l.pt2vg);
            hold_now = l.has1d
                && cand.iter().zip(&admit).any(|(p, &a)| {
                    a & 4 != 0
                        && (a & 2 != 0
                            || (l.pair_has_1d(m, p) && {
                                let lim = cx.standoff1d(p);
                                gap(d, &x, p, lim) <= lim
                            }))
                });
            cx.init_pairs(&mut aset);
            if hold_now {
                hold += 1;
                if hold > HOLD_MAX {
                    hold_now = false;
                    hold = 0;
                }
            } else {
                hold = 0;
            }
        }
        // A rope's new pair already inside its standoff holds the committed
        // position until a solve has seen it.
        if hold_now {
            continue;
        }
        let mut full = true;
        for i in (0..nv).filter(|&i| l.own[i]) {
            if !l.isflexdof[i] && !l.apinned[m.dof_treeid[i]] || ac >= 1.0 {
                wfree[i] = w[i];
            } else {
                full = false;
                if ac > ALPHA_LB {
                    wfree[i] += ac * (w[i] - wfree[i]);
                }
            }
        }
        beta = beta + (1.0 - beta) * ac;
        let done = if sticking {
            converged || outer + 1 >= ADH_OUTER_CAP
        } else {
            ls_alpha >= 1.0 - 1e-9 || converged
        };
        if beta >= 1.0 - 1e-6 && done {
            break;
        }
        if full {
            xfree.clone_from(&x);
        } else {
            xfree = cx.points(d, &wfree);
        }
        if ac > ALPHA_LB {
            stall = 0;
        } else {
            stall += 1;
            if stall >= STALL_MAX {
                break;
            }
        }
    }
    cx.restore_pose(d);
    if bad.is_some() {
        restore(d);
        return false;
    }
    // Commit: the end velocity, the end position, and the acceleration and
    // constraint force behind them.
    let mut vend = d.qvel.clone();
    let mut aeff = d.qacc_smooth.clone();
    for i in 0..nv {
        if l.own[i] {
            vend[i] = wfree[i];
            aeff[i] = (wfree[i] - d.qvel[i]) / h;
        } else {
            wfree[i] = 0.0;
        }
    }
    let mut qend = cx.qn.clone();
    super::integrate_pos(m, &mut qend, &wfree, h);
    d.qfrc_constraint = vec![0.0; nv];
    if !d.efc_pos.is_empty() {
        let ja = constraint::mul_jac(d, nv, &aeff);
        let jar: Vec<f64> = ja.iter().zip(&d.efc_aref).map(|(a, b)| a - b).collect();
        constraint::update(d, &jar);
        d.qfrc_constraint = constraint::mul_jac_t(d, nv, &d.efc_force);
    }
    for (f, r) in d.qfrc_constraint.iter_mut().zip(&qfrc_rows) {
        *f += r;
    }
    if let Some(e) = &d.efm {
        for r in &e.con {
            let cf = r.scale / h;
            let mut vt = 0.0;
            for (&i, v) in r.cols.iter().zip(&r.val) {
                vt += v * vend[i];
            }
            for (&i, v) in r.cols.iter().zip(&r.val) {
                d.qfrc_constraint[i] -= cf * vt * v;
            }
        }
    }
    restore(d);
    if !l.flist.is_empty() {
        d.qacc.clone_from(&aeff);
        if m.opt.sensor {
            super::sensor::sensor_acc(m, d);
        }
    }
    super::forward::commit(m, d, qend, vend, aeff);
    true
}

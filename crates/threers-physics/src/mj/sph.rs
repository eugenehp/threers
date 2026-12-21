//! SPH viscosity of particle flexes (`dim` 0): Monaghan's central Laplacian
//! with a cubic-spline kernel over neighbours within four radii, explicit
//! (clipped by a Gershgorin bound) under the integrators that are not
//! discrete, and rank-one damping terms of the metric under the discrete one
//! (`flexPassiveViscosity`, `mj_effBuildFlexVisc`).
//!
//! Neighbours come from MuJoCo's uniform spatial hash, ported with its
//! bucket order, so sums accumulate as MuJoCo's do.

use super::flex;
use super::math::*;
use super::model::*;
use super::Data;

/// `mjSPH_SUPPORT_RATIO`: the kernel's support over the particle radius.
const SUPPORT_RATIO: f64 = 4.0;

/// `mjSpatialHash`: points binned into cells of a power-of-two table.
pub(super) struct SpatialHash {
    npoint: usize,
    mask: usize,
    origin: [f64; 3],
    inv_cell: f64,
    cell_start: Vec<usize>,
    order: Vec<usize>,
    coord: Vec<[i64; 3]>,
    pos: Vec<V3>,
}

/// `spatialHashBucket`.
fn bucket(c: [i64; 3], mask: usize) -> usize {
    let mut h = (c[0] as u64).wrapping_mul(73856093)
        ^ (c[1] as u64).wrapping_mul(19349663)
        ^ (c[2] as u64).wrapping_mul(83492791);
    h ^= h >> 32;
    h = h.wrapping_mul(0x9e3779b97f4a7c15);
    h ^= h >> 29;
    (h & mask as u64) as usize
}

/// `spatialCellCoord`.
fn cell_coord(x: f64, origin: f64, inv_cell: f64) -> Option<i64> {
    let s = (x - origin) * inv_cell;
    (s >= -1e15 && s <= 1e15).then(|| s.floor() as i64)
}

impl SpatialHash {
    /// `mj_spatialHashBuild`.
    pub(super) fn build(pos: &[V3], cell_size: f64) -> Self {
        let npoint = pos.len();
        let mut hash = SpatialHash {
            npoint: 0,
            mask: 0,
            origin: [0.0; 3],
            inv_cell: 0.0,
            cell_start: Vec::new(),
            order: Vec::new(),
            coord: Vec::new(),
            pos: Vec::new(),
        };
        if npoint == 0 || !(cell_size > 0.0) {
            return hash;
        }
        // (A little larger, so pairs at the cell size are within a cell.)
        let mut h = cell_size * (1.0 + 1e-4);
        if !(h > MINVAL) {
            h = MINVAL;
        }
        let mut nbuckets = 64usize;
        while nbuckets < 2 * npoint && nbuckets < (1 << 24) {
            nbuckets <<= 1;
        }
        hash.npoint = npoint;
        hash.mask = nbuckets - 1;
        hash.inv_cell = 1.0 / h;
        if let Some(p) = pos.iter().find(|p| p.iter().all(|x| x.is_finite())) {
            hash.origin = *p;
        }
        let mut cursor = vec![0usize; nbuckets];
        let mut cells = vec![[0i64; 3]; npoint];
        let mut bk = vec![usize::MAX; npoint];
        for i in 0..npoint {
            let c = [0, 1, 2].map(|k| cell_coord(pos[i][k], hash.origin[k], hash.inv_cell));
            if let [Some(cx), Some(cy), Some(cz)] = c {
                cells[i] = [cx, cy, cz];
                bk[i] = bucket(cells[i], hash.mask);
                cursor[bk[i]] += 1;
            }
        }
        hash.cell_start = vec![0; nbuckets + 1];
        let mut sum = 0;
        for b in 0..nbuckets {
            hash.cell_start[b] = sum;
            let cnt = cursor[b];
            cursor[b] = sum;
            sum += cnt;
        }
        hash.cell_start[nbuckets] = sum;
        hash.order = vec![0; sum];
        hash.coord = vec![[0; 3]; sum];
        hash.pos = vec![[0.0; 3]; sum];
        for i in 0..npoint {
            let b = bk[i];
            if b != usize::MAX {
                let dst = cursor[b];
                cursor[b] += 1;
                hash.order[dst] = i;
                hash.coord[dst] = cells[i];
                hash.pos[dst] = pos[i];
            }
        }
        hash
    }

    /// How many points were binned.
    fn binned(&self) -> usize {
        self.cell_start.last().copied().unwrap_or(0)
    }

    /// `mj_spatialHashPairs`: every pair `i < j` within `radius`, in the
    /// table's order, with its squared distance.
    pub(super) fn pairs(&self, radius: f64, mut cb: impl FnMut(usize, usize, f64)) {
        if self.npoint < 2 || !(radius >= 0.0) {
            return;
        }
        const FWD: [[i64; 3]; 13] = [
            [0, 0, 1],
            [0, 1, -1],
            [0, 1, 0],
            [0, 1, 1],
            [1, -1, -1],
            [1, -1, 0],
            [1, -1, 1],
            [1, 0, -1],
            [1, 0, 0],
            [1, 0, 1],
            [1, 1, -1],
            [1, 1, 0],
            [1, 1, 1],
        ];
        let r2 = radius * radius;
        let nbuckets = self.mask + 1;
        let mut visit = |k1: usize, k2: usize| {
            let (p1, p2) = (self.pos[k1], self.pos[k2]);
            let (d0, d1, d2) = (p2[0] - p1[0], p2[1] - p1[1], p2[2] - p1[2]);
            let dist2 = d0 * d0 + d1 * d1 + d2 * d2;
            if dist2 <= r2 {
                let (i1, i2) = (self.order[k1], self.order[k2]);
                cb(i1.min(i2), i1.max(i2), dist2);
            }
        };
        for b in 0..nbuckets {
            let (start, end) = (self.cell_start[b], self.cell_start[b + 1]);
            for k1 in start..end {
                let c1 = self.coord[k1];
                for k2 in k1 + 1..end {
                    if self.coord[k2] == c1 {
                        visit(k1, k2);
                    }
                }
                for o in FWD {
                    let n = [c1[0] + o[0], c1[1] + o[1], c1[2] + o[2]];
                    let nb = bucket(n, self.mask);
                    for k2 in self.cell_start[nb]..self.cell_start[nb + 1] {
                        if self.coord[k2] == n {
                            visit(k1, k2);
                        }
                    }
                }
            }
        }
    }
}

/// `sphCubicW`: the kernel, unnormalized.
fn cubic_w(q: f64) -> f64 {
    if q <= 0.5 {
        return 6.0 * (q * q * q - q * q) + 1.0;
    }
    let u = 1.0 - q;
    2.0 * u * u * u
}

/// `sphCubicNegDW`: the kernel's negative radial derivative, unnormalized.
fn cubic_neg_dw(q: f64) -> f64 {
    if q <= 0.5 {
        return q * (2.0 - 3.0 * q);
    }
    let u = 1.0 - q;
    u * u
}

/// A pair's coefficient `c_ij` (`flexViscForceCb`, `flexViscMetricCb`).
fn coefficient(st: &State, i: usize, j: usize, r2: f64) -> f64 {
    let q = r2.sqrt() * (1.0 / st.h);
    let g = q * cubic_neg_dw(q) / (q * q + 0.01);
    st.prefactor * st.vol[i] * st.vol[j] * g
}

/// `flexViscState`: a flex's neighbours and its particles' volumes.
struct State {
    h: f64,
    prefactor: f64,
    hash: SpatialHash,
    weld: Vec<usize>,
    vol: Vec<f64>,
    inv_mass: Vec<f64>,
}

/// `flexViscPrep`: the table, each particle's body and mass, and the SPH
/// density pass; none without a pair in reach (or, for the metric, without
/// a pair that has a row).
fn prep(m: &Model, d: &Data, fi: usize, metric: bool) -> Option<State> {
    let f = &m.flexes[fi];
    let n = f.vertbody.len();
    let mu = f.viscosity;
    let h = SUPPORT_RATIO * f.radius;
    if n < 2 || mu <= 0.0 || h <= MINVAL {
        return None;
    }
    let x = &d.flexvert_xpos[fi];
    let hash = SpatialHash::build(x, h);
    if hash.binned() < 2 {
        return None;
    }
    let mut mass = vec![0.0; n];
    let mut inv_mass = vec![0.0; n];
    let mut weld = vec![0; n];
    let mut chain = vec![0usize; n];
    let (mut mass_sum, mut dyn_count) = (0.0, 0);
    for i in 0..n {
        let w = m.bodies[f.vertbody[i]].weldid;
        weld[i] = w;
        let wb = &m.bodies[w];
        if wb.dofnum > 0 && wb.mass > MINVAL {
            mass[i] = wb.mass;
            inv_mass[i] = 1.0 / wb.mass;
            mass_sum += wb.mass;
            dyn_count += 1;
        }
        if metric {
            chain[i] = if wb.dofnum == 0 {
                0
            } else if m.body_simple[w] == 2 {
                wb.dofnum
            } else {
                let mut len = 0;
                let mut k = Some(wb.dofadr + wb.dofnum - 1);
                while let Some(kk) = k {
                    len += 1;
                    k = m.dofs[kk].parent;
                }
                len
            };
        }
    }
    if dyn_count == 0 {
        return None;
    }
    let m_avg = mass_sum / dyn_count as f64;
    for v in mass.iter_mut() {
        if *v <= 0.0 {
            *v = m_avg;
        }
    }
    // The density, from each particle's own term `W(0) = 1` and its pairs.
    let mut rho = mass.clone();
    let (inv_h, h2) = (1.0 / h, h * h);
    let (mut has_pair, mut upper) = (false, 0usize);
    hash.pairs(h, |i, j, r2| {
        if r2 >= h2 {
            return;
        }
        let w = cubic_w(r2.sqrt() * inv_h);
        rho[i] += mass[j] * w;
        rho[j] += mass[i] * w;
        has_pair = true;
        if metric && weld[i] != weld[j] && r2 > MINVAL {
            let pnnz = chain[i] + chain[j];
            if pnnz > 0 {
                upper += 1 + pnnz;
            }
        }
    });
    if !has_pair || (metric && upper == 0) {
        return None;
    }
    let vol = (0..n).map(|i| mass[i] / rho[i]).collect();
    // Monaghan's 3D prefactor with the kernel's normalization cancelled.
    Some(State {
        h,
        prefactor: 7.5 * std::f64::consts::PI * mu * h,
        hash,
        weld,
        vol,
        inv_mass,
    })
}

/// `flexViscPairRow`: `nᵀ·(J(p1) − J(p2))` over the dofs, ascending, its
/// zeros left out.
fn pair_row(
    m: &Model,
    d: &Data,
    w1: usize,
    p1: V3,
    w2: usize,
    p2: V3,
    n: V3,
) -> (Vec<usize>, Vec<f64>) {
    let (b1, b2) = (&m.bodies[w1], &m.bodies[w2]);
    let (dn1, dn2) = (b1.dofnum, b2.dofnum);
    let (mut cols, mut val) = (Vec::new(), Vec::new());
    if dn1 == 0 && dn2 == 0 {
        return (cols, val);
    }
    let lin = |k: usize| {
        let c = &d.cdof[k];
        dot([c[3], c[4], c[5]], n)
    };
    // Both standalone sliders.
    if (dn1 == 0 || m.body_simple[w1] == 2) && (dn2 == 0 || m.body_simple[w2] == 2) {
        let mut sides = Vec::new();
        if dn1 > 0 {
            sides.push((b1.dofadr, dn1, 1.0));
        }
        if dn2 > 0 {
            sides.push((b2.dofadr, dn2, -1.0));
        }
        if sides.len() == 2 && sides[1].0 < sides[0].0 {
            sides.swap(0, 1);
        }
        for (da, dn, sgn) in sides {
            for k in 0..dn {
                let v = sgn * lin(da + k);
                if v != 0.0 {
                    cols.push(da + k);
                    val.push(v);
                }
            }
        }
        return (cols, val);
    }
    // Articulated: the two ancestor chains merged, descending, then turned.
    let col = |k: usize, off: V3| {
        let c = &d.cdof[k];
        let mut x = cross([c[0], c[1], c[2]], off);
        x[0] += c[3];
        x[1] += c[4];
        x[2] += c[5];
        dot(x, n)
    };
    let (mut off1, mut off2) = ([0.0; 3], [0.0; 3]);
    let (mut d1, mut d2): (i64, i64) = (-1, -1);
    if dn1 > 0 {
        off1 = sub(p1, d.subtree_com[b1.rootid]);
        d1 = (b1.dofadr + dn1 - 1) as i64;
    }
    if dn2 > 0 {
        off2 = sub(p2, d.subtree_com[b2.rootid]);
        d2 = (b2.dofadr + dn2 - 1) as i64;
    }
    let parent = |k: i64| m.dofs[k as usize].parent.map_or(-1, |p| p as i64);
    while d1 >= 0 || d2 >= 0 {
        let (k, v) = if d1 > d2 {
            let r = (d1, col(d1 as usize, off1));
            d1 = parent(d1);
            r
        } else if d2 > d1 {
            let r = (d2, -col(d2 as usize, off2));
            d2 = parent(d2);
            r
        } else {
            let r = (d1, col(d1 as usize, off1) - col(d2 as usize, off2));
            d1 = parent(d1);
            d2 = parent(d2);
            r
        };
        if v != 0.0 {
            cols.push(k as usize);
            val.push(v);
        }
    }
    cols.reverse();
    val.reverse();
    (cols, val)
}

/// A viscous particle flex whose rows the metric takes this step.
fn metric_flex(m: &Model, d: &Data, fi: usize) -> bool {
    let f = &m.flexes[fi];
    f.visc_possible()
        && f.vertbody.len() >= 2
        && SUPPORT_RATIO * f.radius > MINVAL
        && !(super::sleep::filtering(m, d)
            && super::sleep::flex(m, d, fi) != super::sleep::State::Awake)
}

/// `mj_effBuildFlexVisc`: each pair's coefficient and its row, flex by
/// flex in the table's order.
pub(super) fn metric_rows(m: &Model, d: &Data) -> Vec<(f64, Vec<usize>, Vec<f64>)> {
    let mut out = Vec::new();
    for fi in (0..m.flexes.len()).filter(|&fi| metric_flex(m, d, fi)) {
        let Some(st) = prep(m, d, fi, true) else {
            continue;
        };
        let x = &d.flexvert_xpos[fi];
        let h2 = st.h * st.h;
        st.hash.pairs(st.h, |i, j, r2| {
            if st.weld[i] == st.weld[j] || r2 >= h2 || r2 <= MINVAL {
                return;
            }
            let coeff = coefficient(&st, i, j, r2);
            if coeff <= 0.0 {
                return;
            }
            let (p1, p2) = (x[i], x[j]);
            let inv_r = 1.0 / r2.sqrt();
            let n = [
                (p1[0] - p2[0]) * inv_r,
                (p1[1] - p2[1]) * inv_r,
                (p1[2] - p2[2]) * inv_r,
            ];
            let (cols, val) = pair_row(m, d, st.weld[i], p1, st.weld[j], p2, n);
            if !cols.is_empty() {
                out.push((coeff, cols, val));
            }
        });
    }
    out
}

/// `flexPassiveViscosity`: the viscous forces between a flex's particles,
/// added to `qfrc_damper`; under `clip`, each pair scaled down where an
/// explicit step would be unstable.
pub(super) fn passive(m: &Model, d: &mut Data, fi: usize, clip: bool) {
    let f = &m.flexes[fi];
    let n = f.vertbody.len();
    if n < 2 || f.viscosity <= 0.0 || SUPPORT_RATIO * f.radius <= MINVAL {
        return;
    }
    let vel = flex::gather(m, d, fi, &d.qvel);
    if vel
        .iter()
        .all(|v| v[0] == 0.0 && v[1] == 0.0 && v[2] == 0.0)
    {
        return;
    }
    let Some(st) = prep(m, d, fi, false) else {
        return;
    };
    let x = &d.flexvert_xpos[fi];
    let h2 = st.h * st.h;
    let mut c_sum = vec![0.0; n];
    let mut frc = vec![[0.0; 3]; n];
    let accumulate = |stab: Option<&[f64]>, c_sum: &mut [f64], frc: &mut [V3]| {
        st.hash.pairs(st.h, |i, j, r2| {
            if st.weld[i] == st.weld[j] || r2 >= h2 || r2 <= MINVAL {
                return;
            }
            let mut coeff = coefficient(&st, i, j, r2);
            match stab {
                None => {
                    c_sum[i] += coeff;
                    c_sum[j] += coeff;
                }
                Some(s) => {
                    let smax = if s[i] > s[j] { s[i] } else { s[j] };
                    if smax > 1.0 {
                        coeff /= smax;
                    }
                }
            }
            let (p1, p2, v1, v2) = (x[i], x[j], vel[i], vel[j]);
            let (dx0, dx1, dx2) = (p1[0] - p2[0], p1[1] - p2[1], p1[2] - p2[2]);
            let (dv0, dv1, dv2) = (v1[0] - v2[0], v1[1] - v2[1], v1[2] - v2[2]);
            let scl = -coeff * (dv0 * dx0 + dv1 * dx1 + dv2 * dx2) / r2;
            let (fx, fy, fz) = (scl * dx0, scl * dx1, scl * dx2);
            frc[i][0] += fx;
            frc[i][1] += fy;
            frc[i][2] += fz;
            frc[j][0] -= fx;
            frc[j][1] -= fy;
            frc[j][2] -= fz;
        });
    };
    accumulate(None, &mut c_sum, &mut frc);
    let two_dt = if m.opt.timestep > 0.0 {
        2.0 * m.opt.timestep
    } else {
        0.0
    };
    // The symmetric Gershgorin bound `s_i = 2·dt·Σ_j c_ij / m_i`; past
    // one anywhere, the forces again, each pair over its larger.
    if clip && two_dt > 0.0 {
        let stab: Vec<f64> = (0..n).map(|i| two_dt * c_sum[i] * st.inv_mass[i]).collect();
        if stab.iter().any(|&s| s > 1.0) {
            frc.iter_mut().for_each(|v| *v = [0.0; 3]);
            accumulate(Some(&stab), &mut c_sum, &mut frc);
        }
    }
    let mut qfrc = std::mem::take(&mut d.qfrc_damper);
    flex::scatter(m, d, fi, &mut qfrc, &frc, 1.0);
    d.qfrc_damper = qfrc;
}

/// The metric's rows as damping forces, `−D·qvel` (`mj_passive`).
pub(super) fn metric_passive(rows: &[(f64, Vec<usize>, Vec<f64>)], qvel: &[f64], qfrc: &mut [f64]) {
    for (c, cols, val) in rows {
        let mut dot = 0.0;
        for (&k, v) in cols.iter().zip(val) {
            dot += v * qvel[k];
        }
        let scl = -c * dot;
        for (&k, v) in cols.iter().zip(val) {
            qfrc[k] += scl * v;
        }
    }
}

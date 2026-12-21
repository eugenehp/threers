//! MuJoCo's sparse reverse Cholesky (`engine_util_solve.c`), which its
//! Newton solver factors the Hessian with from 60 dofs on: `H = Lᵀ·L` with
//! `L` lower triangular, eliminated from the last row up, its pattern
//! worked out first along the elimination tree (`mju_cholFactorSymbolic`).
//! The order the updates land in follows that tree, so the rounding is
//! MuJoCo's.

use super::math::mj_dot_sparse;

/// A factor's pattern and values: `L` by rows (columns ascending, the
/// diagonal last) and, by columns, where each entry sits in `L`.
#[derive(Debug, Clone, Default)]
pub struct Factor {
    pub n: usize,
    pub l: Vec<f64>,
    rownnz: Vec<usize>,
    rowadr: Vec<usize>,
    colind: Vec<usize>,
    lt_rownnz: Vec<usize>,
    lt_rowadr: Vec<usize>,
    lt_colind: Vec<usize>,
    lt_map: Vec<usize>,
    /// `L_super`: the size (1 to 3) of the supernode ending at each row.
    sup: Vec<usize>,
    /// `pathcost`: the factor's entries along the elimination tree from
    /// each row, what a rank-one update starting there touches; and
    /// `Lflops`, the rows' entry counts squared and summed.
    pub pathcost: Vec<usize>,
    pub lflops: usize,
}

impl Factor {
    /// The pattern (`mju_cholFactorSymbolic`, counting then filling) from
    /// the matrix's upper triangle: `upper[r]` the columns `i` of row `r`
    /// with `H[i, r]` stored, ascending.
    pub fn symbolic(upper: &[Vec<usize>]) -> Self {
        let n = upper.len();
        let mut f = Factor {
            n,
            rownnz: vec![0; n],
            rowadr: vec![0; n],
            lt_rownnz: vec![0; n],
            lt_rowadr: vec![0; n],
            ..Default::default()
        };
        let mut parent = vec![usize::MAX; n];
        let mut flag = vec![0usize; n];
        // Counting.
        for r in (0..n).rev() {
            parent[r] = usize::MAX;
            flag[r] = r;
            f.rownnz[r] = 1;
            f.lt_rownnz[r] = 1;
            for &c in &upper[r] {
                let mut i = c;
                if i <= r {
                    continue;
                }
                while flag[i] != r {
                    if parent[i] == usize::MAX {
                        parent[i] = r;
                    }
                    f.rownnz[i] += 1;
                    f.lt_rownnz[r] += 1;
                    flag[i] = r;
                    i = parent[i];
                }
            }
        }
        let mut total = 0;
        for r in 0..n {
            if r > 0 {
                f.rowadr[r] = f.rowadr[r - 1] + f.rownnz[r - 1];
                f.lt_rowadr[r] = f.lt_rowadr[r - 1] + f.lt_rownnz[r - 1];
            }
            total += f.rownnz[r];
        }
        // Filling, a chain of rows at a time: rows whose upper patterns
        // nest (row r-1's is {r} and row r's) are walked once, from the
        // chain's last row, and the others' transposes follow from it.
        f.colind = vec![0; total];
        f.lt_colind = vec![0; total];
        f.lt_map = vec![0; total];
        f.l = vec![0.0; total];
        f.sup = vec![0; n];
        let strict = |r: usize| -> &[usize] {
            let row = &upper[r];
            let k = row.iter().position(|&c| c > r).unwrap_or(row.len());
            &row[k..]
        };
        let mut cursor = vec![0isize; n];
        let mut parent = vec![-1isize; n];
        let mut flag = vec![usize::MAX; n];
        let mut r_end = n as isize - 1;
        while r_end >= 0 {
            let re = r_end as usize;
            let mut rs = re;
            let mut cur = strict(re);
            while rs > 0 {
                let prev = strict(rs - 1);
                if !(prev.len() == cur.len() + 1 && prev[0] == rs && prev[1..] == *cur) {
                    break;
                }
                rs -= 1;
                cur = prev;
            }
            let s = re - rs + 1;
            for a in 0..s {
                let row = rs + a;
                let diag_idx = f.rowadr[row] + f.rownnz[row] - 1;
                for k in 0..=a {
                    f.colind[diag_idx - a + k] = rs + k;
                }
                cursor[row] = diag_idx as isize - a as isize - 1;
                parent[row] = if a > 0 { row as isize - 1 } else { -1 };
                flag[row] = rs;
            }
            let mut lt_write = f.lt_rowadr[re];
            f.lt_colind[lt_write] = re;
            f.lt_map[lt_write] = f.rowadr[re] + f.rownnz[re] - 1;
            lt_write += 1;
            let mut overlap = 0;
            for &c in strict(re) {
                let mut i = c;
                while flag[i] != rs {
                    overlap += usize::from(flag[i] == re + 1);
                    let l_idx = cursor[i] as usize;
                    cursor[i] -= s as isize;
                    for k in 0..s {
                        f.colind[l_idx + 1 - s + k] = rs + k;
                    }
                    f.lt_colind[lt_write] = i;
                    f.lt_map[lt_write] = l_idx;
                    lt_write += 1;
                    flag[i] = rs;
                    let p = parent[i];
                    if p == -1 {
                        parent[i] = re as isize;
                        break;
                    }
                    i = p as usize;
                }
            }
            // Rows re+1 and re merge if re+1 is a child of re with the
            // matching structure.
            if re < n - 1 {
                f.sup[re + 1] = usize::from(
                    parent[re + 1] == re as isize
                        && f.rownnz[re] + 1 == f.rownnz[re + 1]
                        && f.lt_rownnz[re] == f.lt_rownnz[re + 1] + 1
                        && overlap == f.lt_rownnz[re + 1],
                );
            }
            for a in 1..s {
                let r = re - a;
                let dst = f.lt_rowadr[r];
                let prev = f.lt_rowadr[r + 1];
                let prev_len = f.lt_rownnz[r + 1];
                f.lt_colind[dst] = r;
                f.lt_map[dst] = f.rowadr[r] + f.rownnz[r] - 1;
                for t in 0..prev_len {
                    f.lt_colind[dst + 1 + t] = f.lt_colind[prev + t];
                    f.lt_map[dst + 1 + t] = f.lt_map[prev + t] - 1;
                }
                f.sup[r + 1] = usize::from(f.rownnz[r] + 1 == f.rownnz[r + 1]);
            }
            r_end = rs as isize - 1;
        }
        // Supernode sizes: how many of rows r, r-1, r-2 merge.
        f.sup[0] = 0;
        for r in (0..n).rev() {
            let merge = f.sup[r];
            f.sup[r] = 1 + merge + usize::from(merge != 0 && r > 0 && f.sup[r - 1] != 0);
        }
        f.pathcost = vec![0; n];
        for r in 0..n {
            let nnz = f.rownnz[r];
            f.pathcost[r] = nnz;
            if nnz >= 2 {
                f.pathcost[r] += f.pathcost[f.colind[f.rowadr[r] + nnz - 2]];
            }
            f.lflops += nnz * nnz;
        }
        f
    }

    /// The values (`mju_cholFactorNumeric`) from `H`'s lower triangle by
    /// rows, `(column, value)` ascending; the rank. Rows are factored from
    /// the last up, a supernode of up to three at a time: each of its rows
    /// first takes the updates of the rows below the supernode, in the
    /// transpose's order, then the supernode's own block is eliminated.
    pub fn numeric(&mut self, h: &[Vec<(usize, f64)>], mindiag: f64) -> usize {
        let n = self.n;
        let mut rank = n;
        let mut pos_map = vec![0usize; n];
        let mut r = n as isize - 1;
        while r >= 0 {
            let ru = r as usize;
            let l_nnz = self.rownnz[ru];
            // A leaf without fill-in: scaled straight from H.
            if self.lt_rownnz[ru] == 1 && h[ru].len() == l_nnz {
                let adr = self.rowadr[ru];
                let mut diag = h[ru][l_nnz - 1].1;
                let deficient = !(diag >= mindiag);
                if deficient {
                    diag = mindiag;
                    rank -= 1;
                }
                let l_rr = diag.sqrt();
                if deficient {
                    self.l[adr..adr + l_nnz - 1].fill(0.0);
                } else {
                    let inv = 1.0 / l_rr;
                    for j in 0..l_nnz - 1 {
                        self.l[adr + j] = h[ru][j].1 * inv;
                    }
                }
                self.l[adr + l_nnz - 1] = l_rr;
                r -= 1;
                continue;
            }
            let ns = self.sup[ru];
            rank -= self.factor_supernode(ru, ns, h, mindiag, &mut pos_map);
            r -= ns as isize;
        }
        rank
    }

    /// `cholFactorSupernode`: rows `r, r-1, .. r-ns+1`; the rank lost.
    fn factor_supernode(
        &mut self,
        r: usize,
        ns: usize,
        h: &[Vec<(usize, f64)>],
        mindiag: f64,
        pos_map: &mut [usize],
    ) -> usize {
        let l_adr = self.rowadr[r];
        let l_nnz = self.rownnz[r];
        for i in 0..l_nnz {
            pos_map[self.colind[l_adr + i]] = i;
        }
        // The rows from H, zero where the factor fills in.
        let mut rows: Vec<Vec<f64>> = (0..ns).map(|s| vec![0.0; l_nnz - s]).collect();
        for (s, row_s) in rows.iter_mut().enumerate() {
            let row = r - s;
            for &(c, v) in &h[row] {
                if c > row {
                    break;
                }
                row_s[pos_map[c]] = v;
            }
        }
        // The updates of the rows c > r holding column r.
        let lt_adr = self.lt_rowadr[r];
        for k in 1..self.lt_rownnz[r] {
            let c0 = self.lt_colind[lt_adr + k];
            let idx0 = self.lt_map[lt_adr + k];
            let c0_adr = self.rowadr[c0];
            let num_cols = idx0 - c0_adr + 1;
            for (t, row_t) in rows.iter_mut().enumerate() {
                let scale = self.l[c0_adr + num_cols - 1 - t];
                for j in 0..num_cols - t {
                    let pos = pos_map[self.colind[c0_adr + j]];
                    row_t[pos] -= scale * self.l[c0_adr + j];
                }
            }
        }
        // The supernode's diagonal block, and its rows scaled.
        let dec = if ns == 3 {
            chol_factor_diag3(&mut rows, l_nnz, mindiag)
        } else if ns == 1 {
            let d00 = rows[0][l_nnz - 1];
            if d00 >= mindiag {
                let l00 = d00.sqrt();
                let inv = 1.0 / l00;
                for x in &mut rows[0][..l_nnz - 1] {
                    *x *= inv;
                }
                rows[0][l_nnz - 1] = l00;
                0
            } else {
                chol_supernode_general(&mut rows, 1, l_nnz, mindiag)
            }
        } else {
            chol_supernode_general(&mut rows, ns, l_nnz, mindiag)
        };
        for (s, row_s) in rows.iter().enumerate() {
            let adr = self.rowadr[r - s];
            self.l[adr..adr + row_s.len()].copy_from_slice(row_s);
        }
        dec
    }

    /// `H⁻¹·vec` with the factor's pattern and values `l`
    /// (`mju_cholSolveSparse`), adjacent rows sharing their off-diagonal
    /// columns taken two or three at a time.
    pub fn solve(&self, l: &[f64], vec: &[f64]) -> Vec<f64> {
        let n = self.n;
        let (rownnz, rowadr, colind) = (&self.rownnz, &self.rowadr, &self.colind);
        let mut res = vec.to_vec();
        // Backward substitution.
        let mut ii = n as isize - 1;
        while ii >= 0 {
            let i = ii as usize;
            let (adr, nnz) = (rowadr[i], rownnz[i]);
            if i > 0 && nnz >= 2 && rownnz[i - 1] == nnz - 1 && colind[adr + nnz - 2] == i - 1 {
                let row0 = &l[adr..];
                let row1 = &l[rowadr[i - 1]..];
                let ci = &colind[adr..];
                if i > 1 && nnz >= 3 && rownnz[i - 2] == nnz - 2 && colind[adr + nnz - 3] == i - 2 {
                    let nob = nnz - 3;
                    let row2 = &l[rowadr[i - 2]..];
                    res[i] /= row0[nob + 2];
                    let x0 = res[i];
                    res[i - 1] = (res[i - 1] - row0[nob + 1] * x0) / row1[nob + 1];
                    let x1 = res[i - 1];
                    res[i - 2] = (res[i - 2] - row0[nob] * x0 - row1[nob] * x1) / row2[nob];
                    let x2 = res[i - 2];
                    if x0 != 0.0 || x1 != 0.0 || x2 != 0.0 {
                        for j in 0..nob {
                            let c = ci[j];
                            res[c] = res[c] - row0[j] * x0 - row1[j] * x1 - row2[j] * x2;
                        }
                    }
                    ii -= 3;
                    continue;
                }
                let nob = nnz - 2;
                res[i] /= row0[nob + 1];
                let x0 = res[i];
                res[i - 1] = (res[i - 1] - row0[nob] * x0) / row1[nob];
                let x1 = res[i - 1];
                if x0 != 0.0 || x1 != 0.0 {
                    for j in 0..nob {
                        let c = ci[j];
                        res[c] = res[c] - row0[j] * x0 - row1[j] * x1;
                    }
                }
                ii -= 2;
                continue;
            }
            if res[i] != 0.0 {
                res[i] /= l[adr + nnz - 1];
                let tmp = res[i];
                for j in 0..nnz - 1 {
                    res[colind[adr + j]] -= l[adr + j] * tmp;
                }
            }
            ii -= 1;
        }
        // Forward substitution.
        let mut i = 0;
        while i < n {
            let (adr, nnz) = (rowadr[i], rownnz[i]);
            if i + 1 < n && rownnz[i + 1] == nnz + 1 && colind[rowadr[i + 1] + nnz - 1] == i {
                let nob = nnz - 1;
                let row0 = &l[adr..];
                let row1 = &l[rowadr[i + 1]..];
                let ci = &colind[adr..];
                if i + 2 < n && rownnz[i + 2] == nnz + 2 && colind[rowadr[i + 2] + nnz - 1] == i {
                    let row2 = &l[rowadr[i + 2]..];
                    let (mut s0, mut s1, mut s2) = (0.0, 0.0, 0.0);
                    for j in 0..nob {
                        let y = res[ci[j]];
                        s0 += row0[j] * y;
                        s1 += row1[j] * y;
                        s2 += row2[j] * y;
                    }
                    res[i] = (res[i] - s0) / row0[nob];
                    res[i + 1] = (res[i + 1] - s1 - row1[nob] * res[i]) / row1[nob + 1];
                    res[i + 2] =
                        (res[i + 2] - s2 - row2[nob] * res[i] - row2[nob + 1] * res[i + 1])
                            / row2[nob + 2];
                    i += 3;
                    continue;
                }
                let (mut s0, mut s1) = (0.0, 0.0);
                for j in 0..nob {
                    let y = res[ci[j]];
                    s0 += row0[j] * y;
                    s1 += row1[j] * y;
                }
                res[i] = (res[i] - s0) / row0[nob];
                res[i + 1] = (res[i + 1] - s1 - row1[nob] * res[i]) / row1[nob + 1];
                i += 2;
                continue;
            }
            if nnz > 1 {
                let dot = mj_dot_sparse(&l[adr..adr + nnz - 1], &res, &colind[adr..adr + nnz - 1]);
                res[i] -= dot;
            }
            res[i] /= l[adr + nnz - 1];
            i += 1;
        }
        res
    }

    /// `Lᵀ·L ± x·xᵀ` in place on values `l` by Givens rotations, `x`
    /// sparse at `x_ind` (`mju_cholUpdateSparse`); the rank.
    pub fn update(&self, l: &mut [f64], x: &[f64], x_ind: &[usize], plus: bool) -> usize {
        let n = self.n;
        if x_ind.is_empty() {
            return n;
        }
        let start = x_ind[x_ind.len() - 1];
        let mut dense = vec![0.0; start + 1];
        for (k, &i) in x_ind.iter().enumerate() {
            dense[i] = x[k];
        }
        let mut rank = n;
        for row in (0..=start).rev() {
            if dense[row] == 0.0 {
                continue;
            }
            let nnz = self.rownnz[row] - 1;
            let adr = self.rowadr[row];
            let diag = l[adr + nnz];
            let x_row = dense[row];
            let mut tmp = diag * diag + if plus { x_row * x_row } else { -x_row * x_row };
            if tmp < super::math::MINVAL {
                tmp = super::math::MINVAL;
                rank -= 1;
            }
            let r = tmp.sqrt();
            l[adr + nnz] = r;
            let c = diag / r;
            let s = -x_row / r;
            let s_signed = if plus { -s } else { s };
            for i in 0..nnz {
                let j = self.colind[adr + i];
                let dj = dense[j];
                let mv = l[adr + i];
                l[adr + i] = c * mv + s_signed * dj;
                dense[j] = s * mv + c * dj;
            }
        }
        rank
    }
}

/// `cholFactorSupernodeGeneral`: the supernode's rows (`rows[s]` is row
/// `r - s`, one entry shorter each) eliminated one after the other; the
/// rank lost.
fn chol_supernode_general(rows: &mut [Vec<f64>], ns: usize, l_nnz: usize, mindiag: f64) -> usize {
    let mut rank_dec = 0;
    let n_off = l_nnz - ns;
    for s in 0..ns {
        let nnz_s = l_nnz - s;
        let mut diag = rows[s][nnz_s - 1];
        let deficient = !(diag >= mindiag);
        if deficient {
            diag = mindiag;
            rank_dec += 1;
        }
        let l_rr = diag.sqrt();
        if deficient {
            rows[s][..nnz_s - 1].fill(0.0);
        } else {
            let inv = 1.0 / l_rr;
            let mut s_st = [0.0; 3];
            for t in s + 1..ns {
                rows[s][l_nnz - 1 - t] *= inv;
                s_st[t] = rows[s][l_nnz - 1 - t];
            }
            for i in 0..n_off {
                rows[s][i] *= inv;
            }
            for t in s + 1..ns {
                for i in 0..n_off {
                    let v = rows[s][i];
                    rows[t][i] += v * -s_st[t];
                }
            }
            for t in s + 1..ns {
                for u in t..ns {
                    rows[t][l_nnz - 1 - u] -= s_st[t] * s_st[u];
                }
            }
        }
        rows[s][nnz_s - 1] = l_rr;
    }
    rank_dec
}

/// `cholFactorDiag3`: a three-row supernode's diagonal block factored and
/// its off-diagonal columns solved in one pass.
fn chol_factor_diag3(rows: &mut [Vec<f64>], l_nnz: usize, mindiag: f64) -> usize {
    let n_off = l_nnz - 3;
    let d00 = rows[0][n_off + 2];
    if !(d00 >= mindiag) {
        return chol_supernode_general(rows, 3, l_nnz, mindiag);
    }
    let l00 = d00.sqrt();
    let inv0 = 1.0 / l00;
    let s01 = rows[0][n_off + 1] * inv0;
    let s02 = rows[0][n_off] * inv0;
    let d11 = rows[1][n_off + 1] - s01 * s01;
    if !(d11 >= mindiag) {
        return chol_supernode_general(rows, 3, l_nnz, mindiag);
    }
    let l11 = d11.sqrt();
    let inv1 = 1.0 / l11;
    let s12 = (rows[1][n_off] - s01 * s02) * inv1;
    let d22 = (rows[2][n_off] - s02 * s02) - s12 * s12;
    if !(d22 >= mindiag) {
        return chol_supernode_general(rows, 3, l_nnz, mindiag);
    }
    let l22 = d22.sqrt();
    let inv2 = 1.0 / l22;
    rows[0][n_off + 2] = l00;
    rows[0][n_off + 1] = s01;
    rows[0][n_off] = s02;
    rows[1][n_off + 1] = l11;
    rows[1][n_off] = s12;
    rows[2][n_off] = l22;
    let (ns01, ns02, ns12) = (-s01, -s02, -s12);
    for i in 0..n_off {
        let r0 = rows[0][i] * inv0;
        let r1 = (rows[1][i] + r0 * ns01) * inv1;
        let r2 = ((rows[2][i] + r0 * ns02) + r1 * ns12) * inv2;
        rows[0][i] = r0;
        rows[1][i] = r1;
        rows[2][i] = r2;
    }
    0
}

/// The Newton Hessian's pattern by rows, lower triangle with the
/// diagonal (`mju_sqrMatTDSparseSymbolic` then `mju_addToMatSparse`):
/// each pair of columns two constraint rows share, each dof a row
/// touches, and the mass matrix's (`m_rows[i]`: the dofs below `i` it
/// couples).
pub fn hessian_pattern(
    nv: usize,
    efc_cols: &[Vec<usize>],
    m_rows: &[Vec<usize>],
) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); nv];
    // Columns per dof: which constraint rows touch it.
    let mut by_col: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (k, cols) in efc_cols.iter().enumerate() {
        for &c in cols {
            by_col[c].push(k);
        }
    }
    for j in 0..nv {
        let mut set = std::collections::BTreeSet::new();
        for &k in &by_col[j] {
            for &c in &efc_cols[k] {
                if c <= j {
                    set.insert(c);
                }
            }
        }
        for &c in &m_rows[j] {
            set.insert(c);
        }
        set.insert(j);
        rows[j] = set.into_iter().collect();
    }
    rows
}

/// The transpose of a lower pattern: for each row `r`, the rows `i ≥ r`
/// holding column `r`, ascending (`mju_transposeSparse`).
pub fn upper_of(lower: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut up: Vec<Vec<usize>> = vec![Vec::new(); lower.len()];
    for (i, row) in lower.iter().enumerate() {
        for &c in row {
            up[c].push(i);
        }
    }
    up
}

/// `mju_minDegree`: greedy minimum-degree ordering of the blocks of an
/// undirected graph (`adj`, a bitset row per block, changed in place), by
/// degree buckets; `bperm[v]` is block v's place in the reverse-Cholesky
/// order, and with it the factor's flops. None as soon as the flops reach
/// four fifths of `max_flops`.
pub fn min_degree(
    adj: &mut [u64],
    nb: usize,
    bsz: &[usize],
    max_flops: i64,
) -> Option<(Vec<usize>, i64)> {
    let words = nb.div_ceil(64);
    let mut deg = vec![0isize; nb];
    let mut head = vec![-1isize; nb];
    let mut next = vec![-1isize; nb];
    let mut prev = vec![-1isize; nb];
    let mut bperm = vec![0usize; nb];
    let mut mindeg = nb;
    fn insert(
        v: usize,
        dg: usize,
        deg: &mut [isize],
        head: &mut [isize],
        prev: &mut [isize],
        next: &mut [isize],
        mindeg: &mut usize,
    ) {
        deg[v] = dg as isize;
        let h = head[dg];
        prev[v] = -1;
        next[v] = h;
        if h >= 0 {
            prev[h as usize] = v as isize;
        }
        head[dg] = v as isize;
        if dg < *mindeg {
            *mindeg = dg;
        }
    }
    // Buckets filled from the last block down, so their heads ascend.
    for k in (0..nb).rev() {
        adj[k * words + (k >> 6)] &= !(1u64 << (k & 63));
        let dg: usize = adj[k * words..(k + 1) * words]
            .iter()
            .map(|w| w.count_ones() as usize)
            .sum();
        insert(
            k,
            dg,
            &mut deg,
            &mut head,
            &mut prev,
            &mut next,
            &mut mindeg,
        );
    }
    let mut flops: i64 = 0;
    for step in 0..nb {
        while head[mindeg] < 0 {
            mindeg += 1;
        }
        let v = head[mindeg] as usize;
        let nxt = next[v];
        head[mindeg] = nxt;
        if nxt >= 0 {
            prev[nxt as usize] = -1;
        }
        deg[v] = -1;
        // The live neighbours of v.
        let (mut nz_w, mut nz_bits, mut nbr) = (Vec::new(), Vec::new(), Vec::new());
        let mut w_off = 0;
        for w in 0..words {
            let mut bits = adj[v * words + w];
            if bits != 0 {
                nz_w.push(w);
                nz_bits.push(bits);
                while bits != 0 {
                    let u = (w << 6) + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    nbr.push(u);
                    w_off += bsz[u];
                }
            }
        }
        for a in 1..=bsz[v] {
            let lnnz = (w_off + a) as i64;
            flops += lnnz * lnnz;
        }
        if max_flops != 0 && 5 * flops >= 4 * max_flops {
            return None;
        }
        bperm[v] = nb - 1 - step;
        // v leaves its neighbours' rows; they become a clique.
        let vw = v >> 6;
        let vmask = !(1u64 << (v & 63));
        for &u in &nbr {
            let old_dg = deg[u] as usize;
            let (p, n) = (prev[u], next[u]);
            if p >= 0 {
                next[p as usize] = n;
            } else {
                head[old_dg] = n;
            }
            if n >= 0 {
                prev[n as usize] = p;
            }
            adj[u * words + vw] &= vmask;
            let mut dg = old_dg - 1;
            let uw = u >> 6;
            let ubit = 1u64 << (u & 63);
            for (i, &w) in nz_w.iter().enumerate() {
                let mut add = nz_bits[i] & !adj[u * words + w];
                if w == uw {
                    add &= !ubit;
                }
                if add != 0 {
                    adj[u * words + w] |= add;
                    dg += add.count_ones() as usize;
                }
            }
            insert(
                u,
                dg,
                &mut deg,
                &mut head,
                &mut prev,
                &mut next,
                &mut mindeg,
            );
        }
    }
    Some((bperm, flops))
}

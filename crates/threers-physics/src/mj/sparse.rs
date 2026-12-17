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
        // Filling.
        f.colind = vec![0; total];
        f.lt_colind = vec![0; total];
        f.lt_map = vec![0; total];
        f.l = vec![0.0; total];
        let mut cursor: Vec<isize> = (0..n)
            .map(|r| (f.rowadr[r] + f.rownnz[r]) as isize - 2)
            .collect();
        let mut lt_write: Vec<usize> = f.lt_rowadr.clone();
        for r in (0..n).rev() {
            parent[r] = usize::MAX;
            flag[r] = r;
            let diag = f.rowadr[r] + f.rownnz[r] - 1;
            f.colind[diag] = r;
            f.lt_colind[lt_write[r]] = r;
            f.lt_map[lt_write[r]] = diag;
            lt_write[r] += 1;
            for &c in &upper[r] {
                let mut i = c;
                if i <= r {
                    continue;
                }
                while flag[i] != r {
                    if parent[i] == usize::MAX {
                        parent[i] = r;
                    }
                    let idx = cursor[i] as usize;
                    cursor[i] -= 1;
                    f.colind[idx] = r;
                    f.lt_colind[lt_write[r]] = i;
                    f.lt_map[lt_write[r]] = idx;
                    lt_write[r] += 1;
                    flag[i] = r;
                    i = parent[i];
                }
            }
        }
        f
    }

    /// The values (`mju_cholFactorNumeric`) from `H`'s lower triangle by
    /// rows, `(column, value)` ascending; the rank.
    pub fn numeric(&mut self, h: &[Vec<(usize, f64)>], mindiag: f64) -> usize {
        let n = self.n;
        let mut rank = n;
        let mut dense = vec![0.0; n];
        for r in (0..n).rev() {
            for &(c, v) in &h[r] {
                dense[c] = v;
            }
            let lt_adr = self.lt_rowadr[r];
            for k in 1..self.lt_rownnz[r] {
                let c = self.lt_colind[lt_adr + k];
                let idx = self.lt_map[lt_adr + k];
                let l_cr = self.l[idx];
                let c_adr = self.rowadr[c];
                for i in 0..idx - c_adr + 1 {
                    dense[self.colind[c_adr + i]] -= l_cr * self.l[c_adr + i];
                }
            }
            let mut diag = dense[r];
            if diag < mindiag {
                diag = mindiag;
                rank -= 1;
            }
            let l_rr = diag.sqrt();
            let inv = 1.0 / l_rr;
            let (adr, nnz) = (self.rowadr[r], self.rownnz[r]);
            for i in 0..nnz - 1 {
                self.l[adr + i] = dense[self.colind[adr + i]] * inv;
            }
            self.l[adr + nnz - 1] = l_rr;
            for i in 0..nnz {
                dense[self.colind[adr + i]] = 0.0;
            }
        }
        rank
    }

    /// `H⁻¹·vec` with the factor's pattern and values `l`
    /// (`mju_cholSolveSparse`).
    pub fn solve(&self, l: &[f64], vec: &[f64]) -> Vec<f64> {
        let n = self.n;
        let mut res = vec.to_vec();
        for i in (0..n).rev() {
            if res[i] != 0.0 {
                let (adr, nnz) = (self.rowadr[i], self.rownnz[i]);
                res[i] /= l[adr + nnz - 1];
                let tmp = res[i];
                for j in 0..nnz - 1 {
                    res[self.colind[adr + j]] -= l[adr + j] * tmp;
                }
            }
        }
        for i in 0..n {
            let (adr, nnz) = (self.rowadr[i], self.rownnz[i]);
            if nnz > 1 {
                let dot = mj_dot_sparse(
                    &l[adr..adr + nnz - 1],
                    &res,
                    &self.colind[adr..adr + nnz - 1],
                );
                res[i] -= dot;
            }
            res[i] /= l[adr + nnz - 1];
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

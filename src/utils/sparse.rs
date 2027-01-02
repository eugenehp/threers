//! Symmetric sparse systems, solved by conjugate gradients.

/// A symmetric positive matrix, built from sums of entries.
pub(crate) struct Symmetric {
    diagonal: Vec<f64>,
    start: Vec<usize>,
    /// Off the diagonal: column and value.
    rest: Vec<(u32, f64)>,
}

impl Symmetric {
    /// From its diagonal and the entries `(row, column, value)` on one side of
    /// it; those in one place add up.
    pub(crate) fn new(diagonal: Vec<f64>, entries: &[(u32, u32, f64)]) -> Symmetric {
        let n = diagonal.len();
        let mut all: Vec<(u32, u32, f64)> = entries
            .iter()
            .flat_map(|&(i, j, v)| [(i, j, v), (j, i, v)])
            .collect();
        all.sort_unstable_by_key(|e| (e.0, e.1));
        let mut start = vec![0; n + 1];
        let mut rest: Vec<(u32, f64)> = Vec::with_capacity(all.len());
        let mut last = None;
        for (i, j, v) in all {
            if last == Some((i, j)) {
                rest.last_mut().unwrap().1 += v;
            } else {
                rest.push((j, v));
                start[i as usize + 1] += 1;
                last = Some((i, j));
            }
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        Symmetric {
            diagonal,
            start,
            rest,
        }
    }

    fn row(&self, i: usize, x: &[f64]) -> f64 {
        let off = &self.rest[self.start[i]..self.start[i + 1]];
        off.iter()
            .fold(self.diagonal[i] * x[i], |s, &(j, v)| s + v * x[j as usize])
    }

    /// Improves `x` towards `b` until what is left is `within` of `b`.
    pub(crate) fn solve(&self, b: &[f64], x: &mut [f64], within: f64, most: usize) {
        let n = b.len();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let size = dot(b, b).sqrt().max(1e-300);
        let over: Vec<f64> = self.diagonal.iter().map(|d| 1.0 / d.max(1e-300)).collect();
        let mut r: Vec<f64> = (0..n).map(|i| b[i] - self.row(i, x)).collect();
        let mut z: Vec<f64> = r.iter().zip(&over).map(|(r, o)| r * o).collect();
        let mut p = z.clone();
        let mut rz = dot(&r, &z);
        for _ in 0..most {
            if dot(&r, &r).sqrt() <= within * size {
                break;
            }
            let q: Vec<f64> = (0..n).map(|i| self.row(i, &p)).collect();
            let pq = dot(&p, &q);
            if !(pq > 0.0) {
                break;
            }
            let a = rz / pq;
            for i in 0..n {
                x[i] += a * p[i];
                r[i] -= a * q[i];
                z[i] = r[i] * over[i];
            }
            let new = dot(&r, &z);
            let b = new / rz;
            rz = new;
            for i in 0..n {
                p[i] = z[i] + b * p[i];
            }
        }
    }
}

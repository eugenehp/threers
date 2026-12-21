//! Multiple scattering as diffusion on the foam's inside cells.
//!
//! Finite volumes on the Voronoi cells, one colour channel at a time:
//!
//! ```text
//! Σ_j c_ij (φ_i − φ_j) + Σ_walls A_w g_w φ_i + σ_a,i V_i φ_i = σ'_s,i V_i E_i
//! ```
//!
//! with `D_i = 1/(3σ'_t,i)`, `σ'_t = σ_a + (1 − g)σ_s`; between two inside
//! cells the conductance `c_ij = A_ij / (h/D_i + h/D_j)`, `h` half the site
//! distance (each face is a bisector); at a wall the Robin condition
//! `φ = 2A·D ∂φ/∂n` over the site's depth below the surface `h_b`
//! ([`boundary_distance`]) gives `g_w = 1/(2A + h_b/D_i)` and an
//! outgoing flux `M_w = g_w φ_i` per unit area — of the smooth surface, so
//! the leak uses each wall's projected area ([`Jade::projected_area`]). `E_i` is the light reaching the
//! site unscattered. The matrix is symmetric positive definite and does not
//! depend on the light, so one assembly serves every light and the solve is
//! Jacobi-preconditioned conjugate gradients.

use super::{optics, Jade};

/// The assembled system for one channel.
#[derive(Clone)]
pub struct System {
    /// Foam cell of each row.
    pub cells: Vec<u32>,
    /// Row of each foam cell, `u32::MAX` outside.
    pub row_of: Vec<u32>,
    pub row_ptr: Vec<u32>,
    pub col: Vec<u32>,
    /// Off-diagonal entries (negated conductances).
    pub val: Vec<f64>,
    pub diag: Vec<f64>,
    /// Boundary conductance `g_w` of every wall.
    pub wall_g: Vec<f64>,
    /// Per row: `σ'_s V`, the factor on `E` in the source.
    pub source_scale: Vec<f64>,
}

/// The medium coefficients of one cell in one channel.
#[derive(Clone, Copy, Debug)]
pub struct CellCoef {
    pub sigma_a: f64,
    pub sigma_s_reduced: f64,
    pub d: f64,
}

/// How the diffusion coefficient follows from the medium.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiffusionModel {
    /// `D = 1/(3σ'_t)`, the classical P1 coefficient.
    #[default]
    Classical,
    /// Grosjean's `D = (2σ_a + σ'_s)/(3σ'_t²)`: the same deep in a highly
    /// scattering medium, more accurate where absorption is not negligible
    /// and near the boundary.
    Grosjean,
}

pub fn cell_coef(sigma_t: f64, albedo: f64, g: f64) -> CellCoef {
    cell_coef_with(DiffusionModel::Classical, sigma_t, albedo, g)
}

pub fn cell_coef_with(model: DiffusionModel, sigma_t: f64, albedo: f64, g: f64) -> CellCoef {
    let sigma_s = albedo * sigma_t;
    let sigma_a = sigma_t - sigma_s;
    let sigma_s_reduced = sigma_s * (1.0 - g);
    let d = 1.0 / inv_d(model, sigma_t, albedo, g).0.max(1e-12);
    CellCoef {
        sigma_a,
        sigma_s_reduced,
        d,
    }
}

/// `1/D` and its partial derivatives in σ_t, albedo and g.
pub fn inv_d(model: DiffusionModel, st: f64, a: f64, g: f64) -> (f64, f64, f64, f64) {
    let u = 1.0 - a * g; // σ'_t / σ_t
    match model {
        DiffusionModel::Classical => (3.0 * st * u, 3.0 * u, -3.0 * st * g, -3.0 * st * a),
        DiffusionModel::Grosjean => {
            // 1/D = 3σ_t u² / v, v = (2σ_a + σ'_s)/σ_t = 2 − a(1 + g).
            let v = (2.0 - a * (1.0 + g)).max(1e-9);
            let r = 3.0 * st * u * u / v;
            let dr_da = 3.0 * st * (2.0 * u * (-g) * v + u * u * (1.0 + g)) / (v * v);
            let dr_dg = 3.0 * st * (2.0 * u * (-a) * v + u * u * a) / (v * v);
            (r, r / st, dr_da, dr_dg)
        }
    }
}

pub fn assemble(j: &Jade, ch: usize) -> System {
    let foam = &j.foam;
    let a_bc = optics::diffuse_fresnel_a(j.medium.eta);
    let mut row_of = vec![u32::MAX; foam.len()];
    let mut cells = Vec::new();
    for i in 0..foam.len() {
        if j.inside[i] {
            row_of[i] = cells.len() as u32;
            cells.push(i as u32);
        }
    }
    let coef: Vec<CellCoef> = cells
        .iter()
        .map(|&c| {
            cell_coef_with(
                j.diffusion_model,
                j.medium.sigma_t[ch],
                j.albedo(c)[ch],
                j.medium.g,
            )
        })
        .collect();
    let mut row_ptr = vec![0u32];
    let mut col = Vec::new();
    let mut val = Vec::new();
    let mut diag = vec![0.0; cells.len()];
    let mut wall_g = vec![0.0; j.walls.len()];
    for (r, &i) in cells.iter().enumerate() {
        let pi = foam.sites[i as usize];
        let s = foam.adj_ptr[i as usize] as usize;
        for (k, &nb) in foam.neighbors(i).iter().enumerate() {
            let area = j.geom.face_area[s + k];
            if area <= 0.0 {
                continue;
            }
            let h = 0.5 * (foam.sites[nb as usize] - pi).length();
            let rn = row_of[nb as usize];
            if rn != u32::MAX {
                let c = area / (h / coef[r].d + h / coef[rn as usize].d);
                col.push(rn);
                val.push(-c);
                diag[r] += c;
            } else {
                let w = j.wall_of_edge[s + k];
                if w != u32::MAX {
                    let hb = boundary_distance(j, w, pi, h);
                    let g = 1.0 / (2.0 * a_bc + hb / coef[r].d);
                    wall_g[w as usize] = g;
                    diag[r] += j.projected_area(w) * g;
                }
            }
        }
        row_ptr.push(col.len() as u32);
        let v = j.geom.volume[i as usize];
        diag[r] += coef[r].sigma_a * v;
    }
    let source_scale = cells
        .iter()
        .enumerate()
        .map(|(r, &c)| coef[r].sigma_s_reduced * j.geom.volume[c as usize])
        .collect();
    System {
        cells,
        row_of,
        row_ptr,
        col,
        val,
        diag,
        wall_g,
        source_scale,
    }
}

/// Distance from a boundary cell's site to the surface through wall `w`:
/// the site's depth below the wall's smooth surface estimate, floored at a
/// quarter of `h` (half the distance to the outside site). Boundary sites
/// sit about twice `h` below the smooth surface on average, and the Robin
/// condition's half-cell is that depth, not the face's.
pub fn boundary_distance(j: &Jade, w: u32, site: crate::vec::V3, h: f64) -> f64 {
    let n = j.smooth_normal(w);
    ((j.walls[w as usize].surface - site).dot(n)).max(0.25 * h)
}

impl System {
    pub fn empty() -> System {
        System {
            cells: Vec::new(),
            row_of: Vec::new(),
            row_ptr: vec![0],
            col: Vec::new(),
            val: Vec::new(),
            diag: Vec::new(),
            wall_g: Vec::new(),
            source_scale: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// `y = K x`. Serial: one product is well under a millisecond, and a
    /// thread-pool dispatch per CG iteration cost ten times that on a loaded
    /// machine. Parallelism is across channels and lights instead.
    pub fn apply(&self, x: &[f64], y: &mut [f64]) {
        for (r, v) in y.iter_mut().enumerate() {
            let mut s = self.diag[r] * x[r];
            for k in self.row_ptr[r] as usize..self.row_ptr[r + 1] as usize {
                s += self.val[k] * x[self.col[k] as usize];
            }
            *v = s;
        }
    }

    /// Solve `K x = b` by Jacobi-preconditioned CG to a relative residual
    /// `tol`. Returns the solution and the iterations taken.
    pub fn solve(&self, b: &[f64], tol: f64, max_iter: usize) -> (Vec<f64>, usize) {
        self.solve_from(b, None, tol, max_iter)
    }

    /// [`System::solve`] starting from `x0`.
    pub fn solve_from(
        &self,
        b: &[f64],
        x0: Option<Vec<f64>>,
        tol: f64,
        max_iter: usize,
    ) -> (Vec<f64>, usize) {
        let n = self.len();
        let bn = b.iter().map(|v| v * v).sum::<f64>().sqrt();
        if bn == 0.0 {
            return (vec![0.0; n], 0);
        }
        let mut x = x0.unwrap_or_else(|| vec![0.0; n]);
        let mut r = vec![0.0; n];
        self.apply(&x, &mut r);
        for k in 0..n {
            r[k] = b[k] - r[k];
        }
        if r.iter().map(|v| v * v).sum::<f64>().sqrt() <= tol * bn {
            return (x, 0);
        }
        let mut z: Vec<f64> = r.iter().zip(&self.diag).map(|(r, d)| r / d).collect();
        let mut p = z.clone();
        let mut rz: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
        let mut ap = vec![0.0; n];
        for it in 0..max_iter {
            self.apply(&p, &mut ap);
            let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
            if pap <= 0.0 {
                return (x, it);
            }
            let alpha = rz / pap;
            for k in 0..n {
                x[k] += alpha * p[k];
                r[k] -= alpha * ap[k];
            }
            let rn = r.iter().map(|v| v * v).sum::<f64>().sqrt();
            if rn <= tol * bn {
                return (x, it + 1);
            }
            for k in 0..n {
                z[k] = r[k] / self.diag[k];
            }
            let rz_new: f64 = r.iter().zip(&z).map(|(a, b)| a * b).sum();
            let beta = rz_new / rz;
            rz = rz_new;
            for k in 0..n {
                p[k] = z[k] + beta * p[k];
            }
        }
        (x, max_iter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jade::{from_sdf, sample_sites, Medium};
    use crate::vec::V3;

    #[test]
    fn uniform_source_in_a_sphere_matches_the_analytic_profile() {
        // Diffusion in a sphere of radius R with a uniform source Q and Robin
        // boundary has φ(r) = Q/σa · (1 − c·sinh(kr)/r), k = sqrt(σa/D).
        let r0 = 1.0;
        let sdf = |p: V3| p.length() - r0;
        let sites = sample_sites(sdf, V3::splat(-1.3), V3::splat(1.3), 12000, 6000, 0.08, 5);
        let medium = Medium {
            sigma_t: [10.0; 3],
            g: 0.0,
            eta: 1.0,
        };
        let mut j = from_sdf(sdf, &sites, medium);
        j.albedo_override = Some(vec![[0.9; 3]; j.foam.len()]);
        let sys = assemble(&j, 0);
        let q: Vec<f64> = sys
            .cells
            .iter()
            .map(|&c| j.geom.volume[c as usize])
            .collect();
        let (phi, it) = sys.solve(&q, 1e-10, 2000);
        assert!(it < 2000);
        let c = cell_coef(10.0, 0.9, 0.0);
        let k = (c.sigma_a / c.d).sqrt();
        let a = optics::diffuse_fresnel_a(1.0);
        // Boundary: φ(R) + 2A D φ'(R) = 0 fixes c.
        let f = |r: f64| (k * r).sinh() / r;
        let df = |r: f64| (k * (k * r).cosh() * r - (k * r).sinh()) / (r * r);
        let cc = 1.0 / (f(r0) + 2.0 * a * c.d * df(r0));
        let analytic = |r: f64| (1.0 - cc * if r < 1e-9 { k } else { f(r) }) / c.sigma_a;
        let mut err = 0.0;
        let mut norm = 0.0;
        for (row, &cell) in sys.cells.iter().enumerate() {
            let r = j.foam.sites[cell as usize].length();
            if r > 0.85 {
                continue;
            }
            err += (phi[row] - analytic(r)).powi(2);
            norm += analytic(r).powi(2);
        }
        let rel = (err / norm).sqrt();
        assert!(rel < 0.05, "relative L2 error {rel}");
    }
}

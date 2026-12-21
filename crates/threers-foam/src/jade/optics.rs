//! Fresnel, microfacet, phase function and albedo inversion.

use std::f64::consts::PI;

/// Unpolarised Fresnel reflectance of a dielectric interface, light arriving
/// from the side with index 1 at `cos_i` onto index `eta`.
pub fn fresnel_dielectric(cos_i: f64, eta: f64) -> f64 {
    let ci = cos_i.abs().min(1.0);
    let s2 = (1.0 - ci * ci).max(0.0) / (eta * eta);
    if s2 >= 1.0 {
        return 1.0;
    }
    let ct = (1.0 - s2).sqrt();
    let rs = (ci - eta * ct) / (ci + eta * ct);
    let rp = (eta * ci - ct) / (eta * ci + ct);
    0.5 * (rs * rs + rp * rp)
}

/// Schlick's approximation with F0 from `eta`.
pub fn fresnel_schlick(cos: f64, eta: f64) -> f64 {
    let f0 = ((eta - 1.0) / (eta + 1.0)).powi(2);
    f0 + (1.0 - f0) * (1.0 - cos.clamp(0.0, 1.0)).powi(5)
}

/// Hemispherical average of Fresnel reflectance for light inside a medium
/// of index `eta` (Egan–Hilgeman fit), and the diffusion boundary constant
/// `A = (1 + F_dr)/(1 − F_dr)`.
pub fn diffuse_fresnel_a(eta: f64) -> f64 {
    let fdr = if eta < 1.0 {
        -0.4399 + 0.7099 / eta - 0.3319 / (eta * eta) + 0.0636 / (eta * eta * eta)
    } else {
        -1.4399 / (eta * eta) + 0.7099 / eta + 0.6681 + 0.0636 * eta
    };
    (1.0 + fdr) / (1.0 - fdr)
}

/// GGX/Trowbridge–Reitz distribution.
pub fn ggx_d(n_h: f64, alpha: f64) -> f64 {
    let a2 = alpha * alpha;
    let d = n_h * n_h * (a2 - 1.0) + 1.0;
    a2 / (PI * d * d).max(1e-300)
}

/// Smith's height-correlated masking-shadowing, folded with the 1/(4 n·l n·v)
/// of the microfacet BRDF.
pub fn smith_vis(n_l: f64, n_v: f64, alpha: f64) -> f64 {
    let a2 = alpha * alpha;
    let gv = n_l * (n_v * n_v * (1.0 - a2) + a2).sqrt();
    let gl = n_v * (n_l * n_l * (1.0 - a2) + a2).sqrt();
    0.5 / (gv + gl).max(1e-12)
}

/// Rough dielectric reflection (GGX, Smith, Schlick), times n·l.
pub fn specular(n: [f64; 3], v: [f64; 3], l: [f64; 3], roughness: f64, eta: f64) -> f64 {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let n_l = dot(n, l);
    let n_v = dot(n, v);
    if n_l <= 0.0 || n_v <= 0.0 {
        return 0.0;
    }
    let h = [l[0] + v[0], l[1] + v[1], l[2] + v[2]];
    let hl = dot(h, h).sqrt();
    let h = [h[0] / hl, h[1] / hl, h[2] / hl];
    let alpha = (roughness * roughness).max(1e-4);
    ggx_d(dot(n, h), alpha) * smith_vis(n_l, n_v, alpha) * fresnel_schlick(dot(v, h), eta) * n_l
}

/// Henyey–Greenstein phase function, `cos` between the incident and
/// scattered propagation directions.
pub fn henyey_greenstein(cos: f64, g: f64) -> f64 {
    let d = 1.0 + g * g - 2.0 * g * cos;
    (1.0 - g * g) / (4.0 * PI * d * d.sqrt())
}

/// The single-scattering albedo whose random walk in a semi-infinite medium
/// reflects `a` in all (Chiang, Kutz and Burley 2016) — the same mapping the
/// threers path tracer uses, so a reconstruction renders the same colour in
/// both.
pub fn single_scatter_albedo(a: f64) -> f64 {
    let a = a.clamp(0.0, 0.999);
    let s = 4.09712 + 4.20863 * a - (9.59217 + 41.6808 * a + 17.7126 * a * a).sqrt();
    (1.0 - s * s).clamp(0.0, 0.9999)
}

/// Derivative of [`single_scatter_albedo`].
pub fn single_scatter_albedo_deriv(a: f64) -> f64 {
    if !(0.0..0.999).contains(&a) {
        return 0.0;
    }
    let r = (9.59217 + 41.6808 * a + 17.7126 * a * a).sqrt();
    let s = 4.09712 + 4.20863 * a - r;
    let ds = 4.20863 - (41.6808 + 2.0 * 17.7126 * a) / (2.0 * r);
    let out = 1.0 - s * s;
    if out <= 0.0 || out >= 0.9999 {
        0.0
    } else {
        -2.0 * s * ds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hg_normalised() {
        for g in [-0.5, 0.0, 0.3, 0.8] {
            let n = 20000;
            let s: f64 = (0..n)
                .map(|k| {
                    let c = -1.0 + 2.0 * (k as f64 + 0.5) / n as f64;
                    henyey_greenstein(c, g) * 2.0 * PI * 2.0 / n as f64
                })
                .sum();
            assert!((s - 1.0).abs() < 1e-3, "g {g}: {s}");
        }
    }

    #[test]
    fn fresnel_limits() {
        assert!((fresnel_dielectric(1.0, 1.5) - 0.04).abs() < 1e-9);
        assert!((fresnel_dielectric(0.0, 1.5) - 1.0).abs() < 1e-9);
        let a = diffuse_fresnel_a(1.4);
        assert!(a > 2.0 && a < 3.5, "A {a}");
    }

    #[test]
    fn albedo_inversion_derivative() {
        for a in [0.1, 0.4, 0.8] {
            let h = 1e-6;
            let fd = (single_scatter_albedo(a + h) - single_scatter_albedo(a - h)) / (2.0 * h);
            assert!((fd - single_scatter_albedo_deriv(a)).abs() < 1e-5);
        }
    }
}

/// The map from base colour to single-scattering albedo, in Chiang et al.'s
/// form `a = 1 − (p₀ + p₁c − √(p₂ + p₃c + p₄c²))²` with its five constants.
///
/// [`AlbedoMap::CHIANG`] is their fit for a random walk (what the threers
/// path tracer and Cycles use): a thick slab of that albedo reflects about
/// `c` in all. [`AlbedoMap::self_calibrated`] fits the same form to *this*
/// model's own thick-slab reflectance, so a base colour means what the
/// renderer shows; under the random walk's constants, the diffusion model
/// reflects low albedos up to half again too much, and a fit bends the base
/// colours to compensate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlbedoMap {
    pub p: [f64; 5],
}

impl Default for AlbedoMap {
    fn default() -> Self {
        AlbedoMap::CHIANG
    }
}

impl AlbedoMap {
    pub const CHIANG: AlbedoMap = AlbedoMap {
        p: [4.09712, 4.20863, 9.59217, 41.6808, 17.7126],
    };

    pub fn eval(&self, c: f64) -> f64 {
        let c = c.clamp(0.0, 0.999);
        let p = self.p;
        let s = p[0] + p[1] * c - (p[2] + p[3] * c + p[4] * c * c).max(0.0).sqrt();
        (1.0 - s * s).clamp(0.0, 0.9999)
    }

    pub fn deriv(&self, c: f64) -> f64 {
        if !(0.0..0.999).contains(&c) {
            return 0.0;
        }
        let p = self.p;
        let r = (p[2] + p[3] * c + p[4] * c * c).max(1e-300).sqrt();
        let s = p[0] + p[1] * c - r;
        let ds = p[1] - (p[3] + 2.0 * p[4] * c) / (2.0 * r);
        let out = 1.0 - s * s;
        if out <= 0.0 || out >= 0.9999 {
            0.0
        } else {
            -2.0 * s * ds
        }
    }

    /// The constants for which this model's thick half-space, lit and seen
    /// head-on, reflects `c` — [`thick_reflectance`] inverted, fitted in
    /// `log(1 − a)` (the albedos that matter crowd against one).
    pub fn self_calibrated(eta: f64, model: super::diffusion::DiffusionModel) -> AlbedoMap {
        let pts: Vec<(f64, f64)> = (0..200)
            .map(|k| {
                let a = 1.0 - 10f64.powf(-0.3 - 3.5 * k as f64 / 199.0);
                (thick_reflectance(a, eta, model), a)
            })
            .filter(|(r, _)| *r < 0.995)
            .collect();
        let cost = |p: &[f64; 5]| -> f64 {
            let m = AlbedoMap { p: *p };
            pts.iter()
                .map(|&(c, a)| {
                    let e = (1.0 - m.eval(c)).max(1e-6).ln() - (1.0 - a).ln();
                    e * e
                })
                .sum()
        };
        AlbedoMap {
            p: nelder_mead(cost, AlbedoMap::CHIANG.p, 4000),
        }
    }
}

/// `π L / E` of a thick half-space of albedo `a` (isotropic, σ_t = 1), lit
/// and seen along the normal through a surface of index `eta`: single
/// scattering `F_t² a/8` plus the diffusion exitance of the head-on beam's
/// first scatterings, with the same Robin boundary as the foam's solver.
pub fn thick_reflectance(a: f64, eta: f64, model: super::diffusion::DiffusionModel) -> f64 {
    let ft = 1.0 - fresnel_dielectric(1.0, eta);
    let c = super::diffusion::cell_coef_with(model, 1.0, a, 0.0);
    let ab = diffuse_fresnel_a(eta);
    let k = (c.sigma_a / c.d).sqrt();
    let cc = c.sigma_s_reduced / (c.sigma_a - c.d);
    let b = -cc * (1.0 + 2.0 * ab * c.d) / (1.0 + 2.0 * ab * c.d * k);
    let j0 = (cc + b) / (2.0 * ab);
    ft * ft * (a / 8.0 + j0)
}

fn nelder_mead(f: impl Fn(&[f64; 5]) -> f64, x0: [f64; 5], iters: usize) -> [f64; 5] {
    let n = 5;
    let mut simplex: Vec<[f64; 5]> = vec![x0];
    for i in 0..n {
        let mut x = x0;
        x[i] *= 1.05;
        simplex.push(x);
    }
    let mut vals: Vec<f64> = simplex.iter().map(&f).collect();
    for _ in 0..iters {
        let mut idx: Vec<usize> = (0..=n).collect();
        idx.sort_by(|&a, &b| {
            vals[a]
                .partial_cmp(&vals[b])
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        simplex = idx.iter().map(|&i| simplex[i]).collect();
        vals = idx.iter().map(|&i| vals[i]).collect();
        let mut cen = [0.0; 5];
        for x in &simplex[..n] {
            for k in 0..n {
                cen[k] += x[k] / n as f64;
            }
        }
        let lerp =
            |t: f64| -> [f64; 5] { std::array::from_fn(|k| cen[k] + t * (simplex[n][k] - cen[k])) };
        let xr = lerp(-1.0);
        let fr = f(&xr);
        if fr < vals[0] {
            let xe = lerp(-2.0);
            let fe = f(&xe);
            if fe < fr {
                simplex[n] = xe;
                vals[n] = fe
            } else {
                simplex[n] = xr;
                vals[n] = fr
            }
        } else if fr < vals[n - 1] {
            simplex[n] = xr;
            vals[n] = fr;
        } else {
            let xc = lerp(0.5);
            let fc = f(&xc);
            if fc < vals[n] {
                simplex[n] = xc;
                vals[n] = fc;
            } else {
                for i in 1..=n {
                    for k in 0..n {
                        simplex[i][k] = simplex[0][k] + 0.5 * (simplex[i][k] - simplex[0][k]);
                    }
                    vals[i] = f(&simplex[i]);
                }
            }
        }
    }
    let best = (0..=n)
        .min_by(|&a, &b| vals[a].partial_cmp(&vals[b]).unwrap())
        .unwrap();
    simplex[best]
}

#[cfg(test)]
mod albedo_map_tests {
    use super::*;
    use crate::jade::diffusion::DiffusionModel;

    #[test]
    fn chiang_constants_reproduce_the_old_inversion() {
        for c in [0.1, 0.45, 0.8, 0.95] {
            assert!((AlbedoMap::CHIANG.eval(c) - single_scatter_albedo(c)).abs() < 1e-12);
            assert!((AlbedoMap::CHIANG.deriv(c) - single_scatter_albedo_deriv(c)).abs() < 1e-9);
        }
    }

    #[test]
    fn self_calibrated_map_inverts_the_model() {
        let m = AlbedoMap::self_calibrated(1.4, DiffusionModel::Classical);
        let mut worst: f64 = 0.0;
        for c in [0.2, 0.4, 0.6, 0.8, 0.9] {
            let back = thick_reflectance(m.eval(c), 1.4, DiffusionModel::Classical);
            worst = worst.max((back - c).abs());
            println!("base {c}: Chiang albedo {:.4} → this model reflects {:.3}; self-calibrated albedo {:.4} → {back:.3}",
                AlbedoMap::CHIANG.eval(c), thick_reflectance(AlbedoMap::CHIANG.eval(c), 1.4, DiffusionModel::Classical), m.eval(c));
        }
        assert!(worst < 0.02, "worst reflectance error {worst}");
    }
}

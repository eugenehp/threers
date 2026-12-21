//! Multiple scattering by the dipole diffusion profile (Jensen, Marschner,
//! Levoy and Hanrahan 2001), as an alternative to the volumetric solve in
//! [`super::diffusion`].
//!
//! The volume solve propagates light through the foam's inside cells. The
//! dipole instead treats every surface point as a flat, semi-infinite medium:
//! light entering at `x_i` leaves at `x_o` with the profile
//!
//! ```text
//! R_d(r) = α'/(4π) [ z_r (σ_tr d_r + 1) e^{−σ_tr d_r} / d_r³
//!                  + z_v (σ_tr d_v + 1) e^{−σ_tr d_v} / d_v³ ]
//! ```
//!
//! — a real source at depth `z_r = 1/σ'_t` and a negative image at
//! `z_v = z_r + 4AD` above the surface, `d_{r,v} = √(r² + z²)` — and the exitance
//! at a wall corner is `Σ_walls R_d(|x_o − x_w|) E_w A_w`. Nothing about the
//! object's inside is used: it needs no inside cells, and is accurate for
//! thick, gently curved parts, but it cannot carry light through a thin part
//! to the far side, which the volume solve does. Against a Monte Carlo slab it
//! over-reflects more than the volume solve (mean |log ratio| 0.29 against
//! 0.22), and here it is slower (about 4 s a light for 150,000 corners,
//! against 0.3 s), the far field summing every occupied grid cell.
//!
//! The sum runs over every wall; walls within a few grid cells of a corner
//! are summed one by one, farther ones by their cell's area-weighted
//! aggregate.

use super::{optics, render::LightState, Jade};
use crate::vec::V3;

/// The dipole profile for one channel, `R_d(r)` per unit area.
#[derive(Clone, Copy, Debug)]
pub struct Profile {
    sigma_tr: f64,
    alpha_p: f64,
    z_r: f64,
    z_v: f64,
}

impl Profile {
    pub fn new(sigma_t: f64, albedo: f64, g: f64, eta: f64) -> Profile {
        let sigma_s = albedo * sigma_t;
        let sigma_a = sigma_t - sigma_s;
        let sigma_s_p = sigma_s * (1.0 - g);
        let sigma_t_p = sigma_a + sigma_s_p;
        let sigma_tr = (3.0 * sigma_a * sigma_t_p).sqrt();
        let d = 1.0 / (3.0 * sigma_t_p);
        let a_bc = optics::diffuse_fresnel_a(eta);
        let z_r = 1.0 / sigma_t_p;
        Profile {
            sigma_tr,
            alpha_p: sigma_s_p / sigma_t_p,
            z_r,
            z_v: z_r + 4.0 * a_bc * d,
        }
    }

    pub fn eval(&self, r: f64) -> f64 {
        let term = |z: f64| {
            let d = (r * r + z * z).sqrt();
            z * (self.sigma_tr * d + 1.0) * (-self.sigma_tr * d).exp() / (d * d * d)
        };
        self.alpha_p / (4.0 * std::f64::consts::PI) * (term(self.z_r) + term(self.z_v))
    }

    /// Total diffuse reflectance `∫ R_d dA` (Jensen et al.'s closed form).
    pub fn total(&self) -> f64 {
        let s = (3.0 * (1.0 - self.alpha_p)).sqrt();
        let ratio = (self.z_v - self.z_r) / (2.0 * self.z_r); // 2AD/z_r·… = 4A/3 for g = 0
        let a4 = 2.0 * ratio;
        0.5 * self.alpha_p * (1.0 + (-a4 * s).exp()) * (-s).exp()
    }
}

/// Irradiance entering each wall from `ls`'s light, per channel: `I/d²`
/// times the cosine on the smooth normal and the Fresnel transmission, times
/// the transmittance of any medium between the wall and the light.
pub fn wall_irradiance(j: &Jade, ls: &LightState) -> Vec<[f64; 3]> {
    let light = ls.light;
    let per = |w: usize| -> [f64; 3] {
        let wall = &j.walls[w];
        let n = j.smooth_normal(w as u32);
        let p = wall.surface;
        let lv = light.position - p;
        let d2 = lv.length_sq().max(1e-12);
        let l = lv / d2.sqrt();
        let cos = n.dot(l);
        if cos <= 0.0 {
            return [0.0; 3];
        }
        let ft = 1.0 - optics::fresnel_dielectric(cos, j.medium.eta);
        let (len, trans) = j.path_to(wall.outer, p + n * 1e-6, light.position);
        let len = len.max(0.0);
        [0, 1, 2].map(|ch| {
            light.intensity[ch] / d2 * cos * ft * trans * (-j.medium.sigma_t[ch] * len).exp()
        })
    };
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        (0..j.walls.len()).into_par_iter().map(per).collect()
    }
    #[cfg(not(feature = "parallel"))]
    (0..j.walls.len()).map(per).collect()
}

/// Exitance at every wall corner from the dipole, per channel.
pub fn corner_exitance(j: &Jade, ls: &LightState) -> Vec<[f64; 3]> {
    let e = wall_irradiance(j, ls);
    let nw = j.walls.len();
    // Per wall: the profile of its medium (albedo of its inner cell).
    let profiles: Vec<[Profile; 3]> = (0..nw)
        .map(|w| {
            let a = j.albedo(j.walls[w].inner);
            [0, 1, 2].map(|ch| Profile::new(j.medium.sigma_t[ch], a[ch], j.medium.g, j.medium.eta))
        })
        .collect();
    let power: Vec<[f64; 3]> = (0..nw)
        .map(|w| {
            let a = j.projected_area(w as u32);
            e[w].map(|v| v * a)
        })
        .collect();

    // A grid over the walls: cells about eight walls across.
    let (mut lo, mut hi) = (V3::splat(f64::INFINITY), V3::splat(f64::NEG_INFINITY));
    for w in &j.walls {
        lo = lo.min(w.surface);
        hi = hi.max(w.surface);
    }
    let h = (8.0 * j.mean_wall_size()).max(1e-6);
    let dims = [0, 1, 2].map(|k| (((hi[k] - lo[k]) / h).floor() as usize + 1).max(1));
    let cell_of = |p: V3| -> [usize; 3] {
        [0, 1, 2].map(|k| (((p[k] - lo[k]) / h) as usize).min(dims[k] - 1))
    };
    let index = |c: [usize; 3]| (c[2] * dims[1] + c[1]) * dims[0] + c[0];
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); dims[0] * dims[1] * dims[2]];
    for (w, wall) in j.walls.iter().enumerate() {
        buckets[index(cell_of(wall.surface))].push(w as u32);
    }
    // Aggregates per occupied cell: power-weighted position per channel is
    // overkill; area-weighted centroid and summed power, and the profile of
    // the cell's area-weighted albedo.
    struct Agg {
        cell: [usize; 3],
        pos: V3,
        power: [f64; 3],
        profile: [Profile; 3],
    }
    let mut aggs = Vec::new();
    for (bi, b) in buckets.iter().enumerate() {
        if b.is_empty() {
            continue;
        }
        let (mut pos, mut area, mut pw, mut alb) = (V3::ZERO, 0.0, [0.0; 3], [0.0; 3]);
        for &w in b {
            let a = j.projected_area(w).max(1e-12);
            pos += j.walls[w as usize].surface * a;
            area += a;
            let al = j.albedo(j.walls[w as usize].inner);
            for ch in 0..3 {
                pw[ch] += power[w as usize][ch];
                alb[ch] += al[ch] * a;
            }
        }
        let c = [
            bi % dims[0],
            (bi / dims[0]) % dims[1],
            bi / (dims[0] * dims[1]),
        ];
        aggs.push(Agg {
            cell: c,
            pos: pos / area,
            power: pw,
            profile: [0, 1, 2].map(|ch| {
                Profile::new(
                    j.medium.sigma_t[ch],
                    alb[ch] / area,
                    j.medium.g,
                    j.medium.eta,
                )
            }),
        });
    }

    let near = 2i64;
    let corner = |c: usize| -> [f64; 3] {
        let x = j.surface.position[c];
        let cc = cell_of(x);
        let mut m = [0.0; 3];
        for agg in &aggs {
            let far = (0..3).any(|k| (agg.cell[k] as i64 - cc[k] as i64).abs() > near);
            if far {
                let r = (agg.pos - x).length();
                for ch in 0..3 {
                    m[ch] += agg.profile[ch].eval(r) * agg.power[ch];
                }
            }
        }
        for dz in -near..=near {
            for dy in -near..=near {
                for dx in -near..=near {
                    let q = [cc[0] as i64 + dx, cc[1] as i64 + dy, cc[2] as i64 + dz];
                    if (0..3).any(|k| q[k] < 0 || q[k] >= dims[k] as i64) {
                        continue;
                    }
                    for &w in &buckets[index([q[0] as usize, q[1] as usize, q[2] as usize])] {
                        let r = (j.walls[w as usize].surface - x).length();
                        for ch in 0..3 {
                            m[ch] += profiles[w as usize][ch].eval(r) * power[w as usize][ch];
                        }
                    }
                }
            }
        }
        m
    };
    let nc = j.surface.position.len();
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        (0..nc).into_par_iter().map(corner).collect()
    }
    #[cfg(not(feature = "parallel"))]
    (0..nc).map(corner).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_integrates_to_its_total() {
        for (st, a) in [(10.0, 0.99), (20.0, 0.9), (5.0, 0.995)] {
            let p = Profile::new(st, a, 0.0, 1.4);
            // ∫ R_d 2πr dr on a log grid.
            let (mut sum, mut r) = (0.0, 1e-6);
            while r < 200.0 / p.sigma_tr.max(1e-3) {
                let dr = r * 0.01;
                sum += p.eval(r + 0.5 * dr) * 2.0 * std::f64::consts::PI * (r + 0.5 * dr) * dr;
                r += dr;
            }
            assert!(
                (sum / p.total() - 1.0).abs() < 0.02,
                "σt {st} a {a}: ∫R_d {sum} vs closed form {}",
                p.total()
            );
        }
    }
}

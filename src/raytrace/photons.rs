//! Caustics by photon mapping: what a path tracer cannot render.
//!
//! The light a glass focuses onto a table reaches the table along paths
//! `light → glass → glass → table`. A path tracer finds them from the camera:
//! table, then a direction off it that happens to go through the glass and
//! happen to hit the light — which for a small light is rare, so the caustic
//! is speckle, and for a point light or the sun (which no ray can hit) never.
//!
//! Photons go the other way (Jensen; progressively, Knaus and Zwicker 2011):
//! each pass shoots photons from the lights, follows them through delta
//! (perfectly specular) bounces, and stores those that then land on a surface
//! that scatters diffusely. A camera path at such a surface gathers the stored
//! photons within a radius as its caustic light. The radius shrinks from pass
//! to pass (`r² ∝ k^(α−1)`, α = 2/3), so the estimate's blur and its bias go
//! to zero as passes accumulate: biased at any sample count, consistent in
//! the limit.
//!
//! The two estimators split the paths between them exactly. Photons own the
//! light that reached a diffuse lobe by one or more delta bounces from an
//! emitter; the path tracer drops an emitter it reaches by a delta bounce
//! after a diffuse one, and keeps everything else (glossy chains, sky through
//! glass, direct light).

use super::lights::Modulate;
use crate::math::Vector3;
use std::collections::HashMap;

/// One stored photon: where it landed, the direction it came from, the
/// surface's facing normal there, and the power it carries.
#[derive(Debug, Clone, Copy)]
pub struct Photon {
    pub p: Vector3,
    pub wi: Vector3,
    pub n: Vector3,
    pub power: Vector3,
}

/// The photons of one pass, hashed into a grid of cells a radius wide.
#[derive(Debug, Clone, Default)]
pub struct PhotonMap {
    pub radius: f32,
    inv_cell: f32,
    cells: HashMap<(i32, i32, i32), Vec<u32>>,
    photons: Vec<Photon>,
}

/// Photons gathered at a point whose normal turns further than this from
/// theirs (cosine) are another surface — the far side of a thin wall — and
/// are left out.
const SAME_SURFACE: f32 = 0.7;

impl PhotonMap {
    /// A map of `photons` (their power already divided by the photons shot)
    /// gathered within `radius`.
    pub fn new(photons: Vec<Photon>, radius: f32) -> Self {
        let radius = radius.max(1e-9);
        let inv_cell = 1.0 / radius;
        let mut cells: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
        for (i, ph) in photons.iter().enumerate() {
            cells
                .entry(cell(ph.p, inv_cell))
                .or_default()
                .push(i as u32);
        }
        Self {
            radius,
            inv_cell,
            cells,
            photons,
        }
    }

    pub fn len(&self) -> usize {
        self.photons.len()
    }

    pub fn is_empty(&self) -> bool {
        self.photons.is_empty()
    }

    /// The caustic radiance leaving `p` towards `wo`: each photon within the
    /// radius through `f(wo, wi)`, the BSDF's diffuse lobe (what the path
    /// tracer gives up), over the disc's area.
    pub fn estimate(&self, p: Vector3, n: Vector3, f: impl Fn(Vector3) -> Vector3) -> Vector3 {
        if self.photons.is_empty() {
            return Vector3::ZERO;
        }
        let (cx, cy, cz) = cell(p, self.inv_cell);
        let r2 = self.radius * self.radius;
        let mut sum = Vector3::ZERO;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let Some(list) = self.cells.get(&(cx + dx, cy + dy, cz + dz)) else {
                        continue;
                    };
                    for &i in list {
                        let ph = &self.photons[i as usize];
                        if (ph.p - p).length_sq() > r2 || ph.n.dot(n) < SAME_SURFACE {
                            continue;
                        }
                        sum = sum + f(ph.wi).mul_componentwise(ph.power);
                    }
                }
            }
        }
        sum * (1.0 / (std::f32::consts::PI * r2))
    }
}

fn cell(p: Vector3, inv: f32) -> (i32, i32, i32) {
    (
        (p.x * inv).floor() as i32,
        (p.y * inv).floor() as i32,
        (p.z * inv).floor() as i32,
    )
}

/// The gather radius for pass `pass` (from 1) of a render that started at
/// `r0`: Knaus and Zwicker's `r²ₖ = r²₀ · k^(α−1)`, α = 2/3.
pub fn radius_for_pass(r0: f32, pass: u32) -> f32 {
    const ALPHA: f32 = 2.0 / 3.0;
    r0 * (pass.max(1) as f32).powf((ALPHA - 1.0) * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uniform photons over a plane estimate the irradiance they carry:
    /// `N` photons of power `Φ/N` on area `A` are `Φ/A`, times a white
    /// Lambertian's `1/π`.
    #[test]
    fn density_estimate_recovers_uniform_irradiance() {
        let mut s = 1u32;
        let mut r = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as f32 / u32::MAX as f32
        };
        let n = 200_000;
        let total = 6.0f32;
        let up = Vector3::new(0.0, 1.0, 0.0);
        let photons: Vec<Photon> = (0..n)
            .map(|_| Photon {
                p: Vector3::new(r() * 2.0 - 1.0, 0.0, r() * 2.0 - 1.0),
                wi: up,
                n: up,
                power: Vector3::ONE * (total / n as f32),
            })
            .collect();
        let map = PhotonMap::new(photons, 0.08);
        let want = total / 4.0 / std::f32::consts::PI;
        let got = map.estimate(Vector3::new(0.1, 0.0, -0.2), up, |_| {
            Vector3::ONE * (1.0 / std::f32::consts::PI)
        });
        assert!((got.x - want).abs() < 0.03 * want, "{} vs {want}", got.x);
        // The far side of the surface sees none of them.
        let below = map.estimate(Vector3::new(0.1, 0.0, -0.2), -up, |_| Vector3::ONE);
        assert_eq!(below, Vector3::ZERO);
    }

    #[test]
    fn radius_shrinks_as_k_to_the_minus_sixth() {
        assert_eq!(radius_for_pass(1.0, 1), 1.0);
        assert!((radius_for_pass(1.0, 64) - 0.5).abs() < 1e-5);
    }
}

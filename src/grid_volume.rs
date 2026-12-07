//! Volumes that vary through space: smoke, fire, clouds, steam.
//!
//! [`Scene::medium`](crate::scene::Scene::medium) is one density everywhere
//! in a box — haze, the air of a dusty room. A plume of smoke is not: it is
//! thick in its core, wispy at its edges and empty around it, and a flame
//! glows where it is hot rather than where it is dense. A [`GridVolume`]
//! holds those as [`VoxelGrid`]s, the way OpenVDB and Cycles do — a density
//! grid, and optionally an emission (flame) grid and a temperature grid —
//! placed in the scene by a transform of the unit cube.
//!
//! The path tracer renders them by delta tracking against a coarse grid of
//! per-brick maximum densities ([`GridVolume::majorants`]), so empty space
//! costs one step per brick rather than one per voxel, and shadow rays
//! through them by ratio tracking. Both are unbiased: a converged render is
//! the same at any brick size.

use crate::math::{Matrix4, Vector3};
use std::sync::Arc;

/// Voxels per side of a majorant brick.
pub const BRICK: u32 = 8;

/// A block of scalar samples, x fastest: sample `(i, j, k)` sits at the
/// centre of its cell, `((i + 0.5) / nx, (j + 0.5) / ny, (k + 0.5) / nz)`
/// of the unit cube.
#[derive(Debug, Clone, PartialEq)]
pub struct VoxelGrid {
    pub dims: [u32; 3],
    pub values: Vec<f32>,
}

impl VoxelGrid {
    /// A grid of `dims` from `values`, x fastest.
    ///
    /// # Panics
    /// If `values` is not `dims[0] * dims[1] * dims[2]` long or a side is 0.
    pub fn new(dims: [u32; 3], values: Vec<f32>) -> Self {
        assert!(dims.iter().all(|&d| d > 0), "VoxelGrid: a side of 0");
        assert_eq!(
            values.len(),
            dims[0] as usize * dims[1] as usize * dims[2] as usize,
            "VoxelGrid: {} values for {dims:?}",
            values.len()
        );
        Self { dims, values }
    }

    /// A grid of `dims` filled by `f` at each cell's centre in the unit cube.
    pub fn from_fn(dims: [u32; 3], mut f: impl FnMut(Vector3) -> f32) -> Self {
        let mut values = Vec::with_capacity(dims[0] as usize * dims[1] as usize * dims[2] as usize);
        for k in 0..dims[2] {
            for j in 0..dims[1] {
                for i in 0..dims[0] {
                    values.push(f(Vector3::new(
                        (i as f32 + 0.5) / dims[0] as f32,
                        (j as f32 + 0.5) / dims[1] as f32,
                        (k as f32 + 0.5) / dims[2] as f32,
                    )));
                }
            }
        }
        Self::new(dims, values)
    }

    /// A grid of one value.
    pub fn constant(dims: [u32; 3], value: f32) -> Self {
        Self::new(
            dims,
            vec![value; dims[0] as usize * dims[1] as usize * dims[2] as usize],
        )
    }

    /// The sample at `(i, j, k)`, clamped to the grid.
    #[inline]
    pub fn at(&self, i: i32, j: i32, k: i32) -> f32 {
        let [nx, ny, nz] = self.dims;
        let i = i.clamp(0, nx as i32 - 1) as usize;
        let j = j.clamp(0, ny as i32 - 1) as usize;
        let k = k.clamp(0, nz as i32 - 1) as usize;
        self.values[(k * ny as usize + j) * nx as usize + i]
    }

    /// Trilinear interpolation at `p` in voxel units (cell `(i, j, k)` spans
    /// `[i, i + 1)`, its sample at `i + 0.5`); values past the edge are the
    /// edge's. Callers clip to the cube.
    #[inline]
    pub fn sample_voxel(&self, p: Vector3) -> f32 {
        let (x, y, z) = (p.x - 0.5, p.y - 0.5, p.z - 0.5);
        let (fx, fy, fz) = (x.floor(), y.floor(), z.floor());
        let (i, j, k) = (fx as i32, fy as i32, fz as i32);
        let (tx, ty, tz) = (x - fx, y - fy, z - fz);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let c00 = lerp(self.at(i, j, k), self.at(i + 1, j, k), tx);
        let c10 = lerp(self.at(i, j + 1, k), self.at(i + 1, j + 1, k), tx);
        let c01 = lerp(self.at(i, j, k + 1), self.at(i + 1, j, k + 1), tx);
        let c11 = lerp(self.at(i, j + 1, k + 1), self.at(i + 1, j + 1, k + 1), tx);
        lerp(lerp(c00, c10, ty), lerp(c01, c11, ty), tz)
    }

    /// [`Self::sample_voxel`] at `p` in the unit cube; 0 outside it.
    pub fn sample(&self, p: Vector3) -> f32 {
        if !(0.0..=1.0).contains(&p.x) || !(0.0..=1.0).contains(&p.y) || !(0.0..=1.0).contains(&p.z)
        {
            return 0.0;
        }
        let [nx, ny, nz] = self.dims;
        self.sample_voxel(Vector3::new(
            p.x * nx as f32,
            p.y * ny as f32,
            p.z * nz as f32,
        ))
    }

    /// The largest sample.
    pub fn max(&self) -> f32 {
        self.values.iter().copied().fold(0.0, f32::max)
    }

    /// Resampled onto `dims` (trilinear), for a grid that is to share a
    /// volume with one of another resolution.
    pub fn resampled(&self, dims: [u32; 3]) -> Self {
        Self::from_fn(dims, |p| self.sample(p))
    }
}

/// A volume in the scene ([`Scene::volumes`](crate::scene::Scene::volumes)):
/// a density grid stretched over a box, with how it scatters and glows.
///
/// The parameters follow Cycles's Principled Volume. Extinction at a point is
/// `density · density_scale` per world unit; of what a particle meets,
/// `albedo` is scattered and the rest absorbed. Light emitted per world unit
/// is `emission · emission_strength · emission_color` plus, with a
/// temperature grid, a black body at that temperature times
/// `blackbody_intensity`.
#[derive(Debug, Clone)]
pub struct GridVolume {
    /// For light linking, mattes and reports.
    pub name: String,
    /// Maps the unit cube `[0, 1]³` the grids fill onto world space.
    pub transform: Matrix4,
    pub density: Arc<VoxelGrid>,
    /// Extinction per world unit where `density` is 1.
    pub density_scale: f32,
    /// Single-scattering albedo, per channel: white for clouds and steam,
    /// grey for smoke, near black for soot.
    pub albedo: Vector3,
    /// Henyey–Greenstein anisotropy, −1 to 1. Clouds are strongly forward
    /// scattering (0.6–0.9); smoke about isotropic.
    pub anisotropy: f32,
    /// A flame grid: radiance emitted per world unit where it is 1, times
    /// `emission_strength · emission_color`. Need not be the density's
    /// resolution.
    pub emission: Option<Arc<VoxelGrid>>,
    pub emission_color: Vector3,
    pub emission_strength: f32,
    /// A temperature grid in kelvin: what is hot glows as a black body,
    /// `blackbody_intensity · σT⁴/π` (Cycles's scaling), coloured by its
    /// temperature.
    pub temperature: Option<Arc<VoxelGrid>>,
    pub blackbody_intensity: f32,
}

impl GridVolume {
    /// `density` filling the box `min`–`max`, white and isotropic, with
    /// extinction `density_scale` per world unit where it is 1.
    pub fn new(density: VoxelGrid, min: Vector3, max: Vector3, density_scale: f32) -> Self {
        let s = max - min;
        let mut transform = Matrix4::identity();
        transform.elements[0] = s.x;
        transform.elements[5] = s.y;
        transform.elements[10] = s.z;
        transform.elements[12] = min.x;
        transform.elements[13] = min.y;
        transform.elements[14] = min.z;
        Self {
            name: String::new(),
            transform,
            density: Arc::new(density),
            density_scale,
            albedo: Vector3::ONE,
            anisotropy: 0.0,
            emission: None,
            emission_color: Vector3::ONE,
            emission_strength: 0.0,
            temperature: None,
            blackbody_intensity: 1.0,
        }
    }

    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    pub fn with_transform(mut self, transform: Matrix4) -> Self {
        self.transform = transform;
        self
    }

    pub fn with_albedo(mut self, albedo: Vector3) -> Self {
        self.albedo = albedo;
        self
    }

    pub fn with_anisotropy(mut self, g: f32) -> Self {
        self.anisotropy = g;
        self
    }

    /// Glow `strength · color` per world unit where `grid` is 1.
    pub fn with_emission(mut self, grid: VoxelGrid, color: Vector3, strength: f32) -> Self {
        self.emission = Some(Arc::new(grid));
        self.emission_color = color;
        self.emission_strength = strength;
        self
    }

    /// Glow as a black body at `kelvin` (a grid in kelvin), scaled by
    /// `intensity`.
    pub fn with_temperature(mut self, kelvin: VoxelGrid, intensity: f32) -> Self {
        self.temperature = Some(Arc::new(kelvin));
        self.blackbody_intensity = intensity;
        self
    }

    /// Whether it emits anything.
    pub fn emits(&self) -> bool {
        (self.emission.is_some()
            && self.emission_strength > 0.0
            && self.emission_color.length_sq() > 0.0)
            || (self.temperature.is_some() && self.blackbody_intensity > 0.0)
    }

    /// The radiance emitted per world unit at `p` in the unit cube.
    pub fn emission_at(&self, p: Vector3) -> Vector3 {
        let mut e = Vector3::ZERO;
        if let Some(g) = &self.emission
            && self.emission_strength > 0.0
        {
            e = e + self.emission_color * (g.sample(p) * self.emission_strength);
        }
        if let Some(g) = &self.temperature
            && self.blackbody_intensity > 0.0
        {
            e = e + blackbody_radiance(g.sample(p)) * self.blackbody_intensity;
        }
        e
    }

    /// Per-brick maxima of the density grid ([`BRICK`] voxels a side), the
    /// bound delta tracking steps against: each covers every value trilinear
    /// interpolation can produce inside its brick, so it is a true majorant.
    /// Returns the brick counts and the maxima, x fastest, unscaled.
    pub fn majorants(&self) -> ([u32; 3], Vec<f32>) {
        let g = &*self.density;
        let b = [
            g.dims[0].div_ceil(BRICK),
            g.dims[1].div_ceil(BRICK),
            g.dims[2].div_ceil(BRICK),
        ];
        let mut out = vec![0.0f32; (b[0] * b[1] * b[2]) as usize];
        for bk in 0..b[2] {
            for bj in 0..b[1] {
                for bi in 0..b[0] {
                    // Interpolation inside the brick reads the samples one
                    // past each of its faces.
                    let range = |bb: u32, n: u32| {
                        let lo = (bb * BRICK) as i32 - 1;
                        let hi = (((bb + 1) * BRICK) as i32).min(n as i32);
                        lo..=hi
                    };
                    let mut m = 0.0f32;
                    for k in range(bk, g.dims[2]) {
                        for j in range(bj, g.dims[1]) {
                            for i in range(bi, g.dims[0]) {
                                m = m.max(g.at(i, j, k));
                            }
                        }
                    }
                    out[((bk * b[1] + bj) * b[0] + bi) as usize] = m;
                }
            }
        }
        (b, out)
    }
}

/// Stefan–Boltzmann's σ, scaled as Cycles scales black-body emission
/// (`σ · 10⁻⁶ / π`), so a volume at 1500 K glows about 0.09 a world unit.
const BLACKBODY_SCALE: f32 = 5.670_373e-8 * 1e-6 / std::f32::consts::PI;

/// The radiance a black body at `kelvin` emits per world unit, linear RGB:
/// its colour (brightest channel 1) times `σT⁴` in Cycles's scaling. Below
/// 800 K, nothing visible.
pub fn blackbody_radiance(kelvin: f32) -> Vector3 {
    if kelvin < 800.0 {
        return Vector3::ZERO;
    }
    let [r, g, b] = blackbody_color(kelvin);
    let t2 = kelvin * kelvin;
    Vector3::new(r, g, b) * (BLACKBODY_SCALE * t2 * t2)
}

/// The colour of a black body at `kelvin`, linear RGB with its brightest
/// channel 1 — Tanner Helland's fit to the Planckian locus (1000–40 000 K),
/// decoded from sRGB.
pub fn blackbody_color(kelvin: f32) -> [f32; 3] {
    let t = kelvin.clamp(1000.0, 40_000.0) / 100.0;
    let r = if t <= 66.0 {
        255.0
    } else {
        329.698_73 * (t - 60.0).powf(-0.133_204_76)
    };
    let g = if t <= 66.0 {
        99.470_8 * t.ln() - 161.119_57
    } else {
        288.122_17 * (t - 60.0).powf(-0.075_514_85)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_73 * (t - 10.0).ln() - 305.044_8
    };
    let lin = |c: f32| {
        let c = (c / 255.0).clamp(0.0, 1.0);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [lin(r), lin(g), lin(b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trilinear_reproduces_samples_at_cell_centres() {
        let g = VoxelGrid::from_fn([4, 3, 2], |p| p.x + 10.0 * p.y + 100.0 * p.z);
        for k in 0..2 {
            for j in 0..3 {
                for i in 0..4 {
                    let p = Vector3::new(
                        (i as f32 + 0.5) / 4.0,
                        (j as f32 + 0.5) / 3.0,
                        (k as f32 + 0.5) / 2.0,
                    );
                    assert!((g.sample(p) - g.at(i, j, k)).abs() < 1e-4);
                }
            }
        }
        // Linear functions are reproduced between centres too.
        let p = Vector3::new(0.4, 0.5, 0.5);
        assert!((g.sample(p) - (0.4 + 5.0 + 50.0)).abs() < 1e-3);
        assert_eq!(g.sample(Vector3::new(1.2, 0.5, 0.5)), 0.0);
    }

    #[test]
    fn majorants_bound_every_interpolated_value() {
        // Spiky noise, so a brick's bound is set by a neighbour's spike.
        let mut s = 12345u32;
        let g = VoxelGrid::from_fn([19, 11, 9], |_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            if s.is_multiple_of(7) {
                (s % 1000) as f32 / 100.0
            } else {
                0.0
            }
        });
        let v = GridVolume::new(g.clone(), Vector3::ZERO, Vector3::ONE, 1.0);
        let (b, m) = v.majorants();
        let mut rng = 7u32;
        for _ in 0..20_000 {
            let mut r = || {
                rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (rng >> 8) as f32 / (1u32 << 24) as f32
            };
            let p = Vector3::new(r() * 19.0, r() * 11.0, r() * 9.0);
            let (bi, bj, bk) = (
                (p.x as u32) / BRICK,
                (p.y as u32) / BRICK,
                (p.z as u32) / BRICK,
            );
            let bound = m[((bk * b[1] + bj) * b[0] + bi) as usize];
            assert!(g.sample_voxel(p) <= bound + 1e-5, "{p:?}");
        }
    }

    #[test]
    fn blackbody_brightens_as_t4_and_reddens_when_cool() {
        let a = blackbody_radiance(1500.0);
        let b = blackbody_radiance(3000.0);
        assert!(a.x > a.z * 5.0, "{a:?}");
        // Brightest channel ×16, colour aside.
        assert!((b.x / a.x - 16.0).abs() < 0.5, "{}", b.x / a.x);
        assert_eq!(blackbody_radiance(600.0), Vector3::ZERO);
    }
}

//! Irradiance probes: bounced light for the raster renderers.
//!
//! A rasteriser shades each surface from the lights alone; light that has
//! bounced off another surface first — the red wall's glow on a white floor,
//! the sky that a doorway lets into a room and nothing else — needs the rest
//! of the scene. A [`ProbeVolume`] is a box of probes on a regular grid, each
//! holding the light arriving at its point from every direction, from which a
//! surface inside the box reads its indirect diffuse light: the eight probes
//! around it, interpolated, each turned to the surface's normal. This is the
//! scheme of Unity's light probe volumes and of DDGI's irradiance field.
//!
//! What a probe holds is irradiance as order-1 spherical harmonics, already
//! convolved with the cosine lobe: per colour channel `E(n) = a + b·n`, the
//! light a surface facing `n` receives. That is four numbers a channel and
//! twelve a probe, which keeps a whole volume of [`MAX_PROBES`] in one
//! uniform buffer — the raster layout has no texture unit to spare on
//! WebGL2.
//!
//! Probes are filled by the path tracer
//! ([`bake_probe_volume`](crate::raytrace::bake_probe_volume), `raytrace`
//! feature): every light that reaches the probe except what the raster
//! renderer already shades directly — punctual lights, which no ray can hit,
//! and rect-area lights' faces. So a probe has the sky, as the scene occludes
//! it, emissive surfaces, and every bounce of every light; on a surface the
//! volume covers, it replaces the environment map's diffuse light, and adds
//! to ambient and hemisphere lights.
//!
//! A probe that ended up inside geometry (a quarter of its rays or more hit
//! back faces) sees only the inside of a wall; it is marked invalid and given
//! no weight. A probe behind the surface being shaded is weighted down by the
//! angle, which is what keeps a room's light from leaking through its walls
//! where the grid is coarser than they are thick.

use crate::math::Vector3;

/// The most probes one volume holds: what fits in WebGL2's smallest uniform
/// buffer (16 KiB) beside the header.
pub const MAX_PROBES: usize = 340;

/// How many `vec4`s the uniform holds: a three-`vec4` header, then three a
/// probe.
#[cfg(feature = "render")]
pub(crate) const UNIFORM_VEC4S: usize = 3 + 3 * MAX_PROBES;

/// One probe's irradiance: per channel (r, g, b) `[a, bx, by, bz]`, so that
/// `E(n) = a + b·n`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProbeIrradiance {
    pub sh: [[f32; 4]; 3],
    /// Inside geometry: not used.
    pub invalid: bool,
}

impl ProbeIrradiance {
    /// From radiance samples over directions spread evenly over the sphere:
    /// projected onto order-1 spherical harmonics and convolved with the
    /// cosine lobe. With `Y₀₀² · 4π = 1` and `Y₁ₘ² · 4π = 3` the
    /// coefficients reduce to `a = π · mean(L)` and `b = 2π · mean(L ω)`.
    pub fn from_samples(samples: &[(Vector3, Vector3)]) -> Self {
        let n = samples.len().max(1) as f32;
        let mut sh = [[0.0f32; 4]; 3];
        for &(dir, l) in samples {
            for (c, v) in [l.x, l.y, l.z].into_iter().enumerate() {
                sh[c][0] += v;
                sh[c][1] += v * dir.x;
                sh[c][2] += v * dir.y;
                sh[c][3] += v * dir.z;
            }
        }
        for ch in &mut sh {
            ch[0] *= std::f32::consts::PI / n;
            for b in &mut ch[1..] {
                *b *= 2.0 * std::f32::consts::PI / n;
            }
        }
        Self { sh, invalid: false }
    }

    /// The irradiance a surface facing `n` receives, never negative (an
    /// order-1 fit of a strongly directional light dips below zero facing
    /// away from it).
    pub fn irradiance(&self, n: Vector3) -> Vector3 {
        let e = |c: &[f32; 4]| (c[0] + c[1] * n.x + c[2] * n.y + c[3] * n.z).max(0.0);
        Vector3::new(e(&self.sh[0]), e(&self.sh[1]), e(&self.sh[2]))
    }
}

/// A box of irradiance probes on a regular grid; see the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeVolume {
    /// The first probe's position, and the last's: the probes sit on the
    /// box's corners and evenly between.
    pub min: Vector3,
    pub max: Vector3,
    /// Probes along x, y and z, each at least 2.
    pub dims: [u32; 3],
    /// x fastest, then y, then z.
    pub probes: Vec<ProbeIrradiance>,
}

impl ProbeVolume {
    /// A volume of unlit (zero) probes; `None` when `dims` asks for fewer
    /// than two probes on an axis or more than [`MAX_PROBES`] in all, or the
    /// box is empty.
    pub fn new(min: Vector3, max: Vector3, dims: [u32; 3]) -> Option<Self> {
        let count = dims.iter().map(|&d| d as usize).product::<usize>();
        let size = max - min;
        if dims.iter().any(|&d| d < 2)
            || count > MAX_PROBES
            || size.x <= 0.0
            || size.y <= 0.0
            || size.z <= 0.0
        {
            return None;
        }
        Some(Self {
            min,
            max,
            dims,
            probes: vec![ProbeIrradiance::default(); count],
        })
    }

    /// A volume from flat coefficients, as the bindings pass it: twelve a
    /// probe, x fastest — per channel r, g, b `[a, bx, by, bz]` — with a
    /// negative red `a` marking a probe inside geometry. `None` for a shape
    /// [`Self::new`] refuses or the wrong number of coefficients.
    pub fn from_coefficients(
        min: Vector3,
        max: Vector3,
        dims: [u32; 3],
        coefficients: &[f32],
    ) -> Option<Self> {
        let mut v = Self::new(min, max, dims)?;
        if coefficients.len() != 12 * v.probes.len() {
            return None;
        }
        for (p, c) in v.probes.iter_mut().zip(coefficients.as_chunks::<12>().0) {
            for (sh, ch) in p.sh.iter_mut().zip(c.as_chunks::<4>().0) {
                *sh = *ch;
            }
            p.invalid = c[0] < 0.0;
        }
        Some(v)
    }

    /// The most probes per axis `MAX_PROBES` allows over a box, keeping the
    /// spacing as even as it can: for a room twice as wide as it is tall,
    /// about twice the probes across.
    pub fn dims_for(min: Vector3, max: Vector3) -> [u32; 3] {
        let size = max - min;
        let s = [size.x.max(1e-6), size.y.max(1e-6), size.z.max(1e-6)];
        let mut best = [2u32; 3];
        // Try spacings from coarse to fine; keep the finest that fits.
        let longest = s[0].max(s[1]).max(s[2]);
        for steps in 1..=MAX_PROBES as u32 {
            let spacing = longest / steps as f32;
            let d = s.map(|v| ((v / spacing).round() as u32 + 1).max(2));
            if d.iter().map(|&x| x as usize).product::<usize>() > MAX_PROBES {
                break;
            }
            best = d;
        }
        best
    }

    /// One probe's position.
    pub fn position(&self, i: u32, j: u32, k: u32) -> Vector3 {
        let cell = self.cell();
        self.min + Vector3::new(i as f32 * cell.x, j as f32 * cell.y, k as f32 * cell.z)
    }

    /// The distance between neighbouring probes on each axis.
    pub fn cell(&self) -> Vector3 {
        let size = self.max - self.min;
        Vector3::new(
            size.x / (self.dims[0] - 1) as f32,
            size.y / (self.dims[1] - 1) as f32,
            size.z / (self.dims[2] - 1) as f32,
        )
    }

    fn index(&self, i: u32, j: u32, k: u32) -> usize {
        (i + self.dims[0] * (j + self.dims[1] * k)) as usize
    }

    /// The probe at grid coordinates `(i, j, k)`.
    pub fn probe(&self, i: u32, j: u32, k: u32) -> &ProbeIrradiance {
        &self.probes[self.index(i, j, k)]
    }

    /// The irradiance at `p` on a surface facing `n` (unit length), as the
    /// raster shader computes it (`probe_irradiance` in `shader.rs`): `None`
    /// where every probe around `p` is invalid. Points outside the box read
    /// its nearest face.
    pub fn irradiance(&self, p: Vector3, n: Vector3) -> Option<Vector3> {
        let cell = self.cell();
        // Read a little off the surface, along its normal, so a probe level
        // with the surface does not see it edge-on.
        let q = p + n * (0.25 * cell.x.min(cell.y).min(cell.z));
        let g = [
            ((q.x - self.min.x) / cell.x).clamp(0.0, (self.dims[0] - 1) as f32),
            ((q.y - self.min.y) / cell.y).clamp(0.0, (self.dims[1] - 1) as f32),
            ((q.z - self.min.z) / cell.z).clamp(0.0, (self.dims[2] - 1) as f32),
        ];
        let base = [0, 1, 2].map(|a| (g[a].floor() as u32).min(self.dims[a] - 2));
        let f = [0, 1, 2].map(|a| g[a] - base[a] as f32);
        let mut sum = Vector3::ZERO;
        let mut weights = 0.0f32;
        for corner in 0..8u32 {
            let o = [corner & 1, (corner >> 1) & 1, corner >> 2];
            let (i, j, k) = (base[0] + o[0], base[1] + o[1], base[2] + o[2]);
            let probe = self.probe(i, j, k);
            if probe.invalid {
                continue;
            }
            let tri = (0..3).fold(1.0, |w, a| w * if o[a] == 1 { f[a] } else { 1.0 - f[a] });
            let w = tri * facing_weight(self.position(i, j, k) - p, n);
            sum = sum + probe.irradiance(n) * w;
            weights += w;
        }
        (weights > 1e-6).then(|| sum * (1.0 / weights))
    }

    /// The uniform the raster shader reads (`ProbeGrid` in `shader.rs`):
    /// `UNIFORM_VEC4S` `vec4`s.
    #[cfg(feature = "render")]
    pub(crate) fn pack(&self) -> Vec<[f32; 4]> {
        let mut out = vec![[0.0f32; 4]; UNIFORM_VEC4S];
        let cell = self.cell();
        out[0] = [self.min.x, self.min.y, self.min.z, self.probes.len() as f32];
        out[1] = [cell.x, cell.y, cell.z, 0.0];
        out[2] = self
            .dims
            .map(|d| d as f32)
            .into_iter()
            .chain([0.0])
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        for (i, p) in self.probes.iter().enumerate().take(MAX_PROBES) {
            for c in 0..3 {
                out[3 + 3 * i + c] = p.sh[c];
            }
            if p.invalid {
                // `a` is π · mean radiance, never negative for a real probe:
                // a negative one says invalid.
                out[3 + 3 * i][0] = -1.0;
            }
        }
        out
    }

    /// The uniform for no volume: a probe count of zero.
    #[cfg(feature = "render")]
    pub(crate) fn pack_none() -> Vec<[f32; 4]> {
        vec![[0.0f32; 4]; UNIFORM_VEC4S]
    }
}

/// DDGI's smooth back-face weight: a probe straight behind the surface still
/// counts a little, so a thin floor between two probe layers does not leave
/// it unlit, but far less than one in front.
fn facing_weight(to_probe: Vector3, n: Vector3) -> f32 {
    let len = to_probe.length();
    let cos = if len > 1e-6 {
        to_probe.dot(n) / len
    } else {
        1.0
    };
    let w = (cos + 1.0) * 0.5;
    w * w + 0.05
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sphere(n: usize) -> Vec<Vector3> {
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        (0..n)
            .map(|i| {
                let z = 1.0 - 2.0 * (i as f32 + 0.5) / n as f32;
                let r = (1.0 - z * z).sqrt();
                let a = golden * i as f32;
                Vector3::new(r * a.cos(), r * a.sin(), z)
            })
            .collect()
    }

    /// A uniform sky of radiance L gives every surface πL.
    #[test]
    fn uniform_radiance_is_pi_times_it() {
        let s: Vec<_> = sphere(4096)
            .into_iter()
            .map(|d| (d, Vector3::new(1.0, 0.5, 0.25)))
            .collect();
        let p = ProbeIrradiance::from_samples(&s);
        for n in [Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.6, 0.0, -0.8)] {
            let e = p.irradiance(n);
            assert!(
                (e.x - std::f32::consts::PI).abs() < 1e-3
                    && (e.z - std::f32::consts::FRAC_PI_4).abs() < 1e-3,
                "{e:?}"
            );
        }
    }

    /// The sky's upper half only: a surface facing up receives πL, facing
    /// down nothing, and sideways half. Order 1 gets up and sideways right
    /// and is 0 facing down (where the exact answer is 0 as well).
    #[test]
    fn upper_hemisphere_sky() {
        let s: Vec<_> = sphere(20000)
            .into_iter()
            .map(|d| {
                (
                    d,
                    if d.y > 0.0 {
                        Vector3::ONE
                    } else {
                        Vector3::ZERO
                    },
                )
            })
            .collect();
        let p = ProbeIrradiance::from_samples(&s);
        let up = p.irradiance(Vector3::new(0.0, 1.0, 0.0)).x;
        let side = p.irradiance(Vector3::new(1.0, 0.0, 0.0)).x;
        let down = p.irradiance(Vector3::new(0.0, -1.0, 0.0)).x;
        let pi = std::f32::consts::PI;
        assert!((side - pi / 2.0).abs() < 1e-2, "{side}");
        // a + |b|: π/2 + π/2 · 1 — exact for this sky.
        assert!((up - pi).abs() < 1e-2 && down.abs() < 1e-2, "{up} {down}");
    }

    /// Interpolation between probes is linear and reproduces each probe at
    /// its own position; invalid probes take no part.
    #[test]
    fn trilinear_between_probes_and_invalid_ones_skipped() {
        let mut v =
            ProbeVolume::new(Vector3::ZERO, Vector3::new(2.0, 2.0, 2.0), [3, 3, 3]).unwrap();
        for (i, p) in v.probes.iter_mut().enumerate() {
            p.sh[0][0] = (i % 3) as f32; // grows along x
        }
        let n = Vector3::new(0.0, 1.0, 0.0);
        let at = |v: &ProbeVolume, x: f32| v.irradiance(Vector3::new(x, 0.75, 1.0), n).unwrap().x;
        let (a, b) = (at(&v, 0.5), at(&v, 1.5));
        assert!((a - 0.5).abs() < 1e-5 && (b - 1.5).abs() < 1e-5, "{a} {b}");
        for p in v.probes.iter_mut().filter(|p| p.sh[0][0] == 2.0) {
            p.invalid = true;
        }
        let b = at(&v, 1.5);
        assert!((b - 1.0).abs() < 1e-5, "{b}");
        for p in &mut v.probes {
            p.invalid = true;
        }
        assert!(v.irradiance(Vector3::ONE, n).is_none());
    }

    #[test]
    fn dims_fill_the_budget_evenly() {
        let d = ProbeVolume::dims_for(Vector3::ZERO, Vector3::new(8.0, 4.0, 8.0));
        let count: u32 = d.iter().product();
        assert!(count as usize <= MAX_PROBES && count > 200, "{d:?}");
        assert!(d[0] == d[2] && d[1] < d[0], "{d:?}");
        assert_eq!(
            ProbeVolume::new(Vector3::ZERO, Vector3::ONE, [7, 7, 7]),
            None
        );
    }
}

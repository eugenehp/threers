//! [`GridVolume`]s prepared for tracing: rays taken into voxel space, and a
//! grid of brick majorants walked by 3D DDA.
//!
//! Three estimators, all unbiased:
//!
//! * [`RtVolume::sample_collision`] — delta (Woodcock) tracking: tentative
//!   collisions at the brick's majorant rate, each real with probability
//!   `σ(p) / σ̄`. The distance it returns is distributed as the first real
//!   collision, so the path scatters there with weight `albedo` and nothing
//!   else.
//! * [`RtVolume::transmittance`] — ratio tracking for shadow rays: the same
//!   tentative points, the weight multiplied by `1 − σ(p) / σ̄` at each, so a
//!   shadow ray returns a fraction rather than all or nothing.
//! * [`RtVolume::emission`] — `∫ e(t) dt` over the part of the ray in front
//!   of the path's next event. Since that event is drawn with the real
//!   transmittance, the expected value is `∫ T(t) e(t) dt`, the light a flame
//!   sends down the ray. Points are stratified over the bricks that can emit,
//!   so a small flame in a large box is not sampled where it is not.
//!
//! Several volumes, and the scene's homogeneous medium, are independent
//! Poisson processes along a ray: the first real collision of their sum is
//! the earliest of each one's own first collision, which is how the
//! integrator combines them.

use crate::grid_volume::{GridVolume, BRICK};
use crate::math::{Matrix4, Vector3};

/// A [`GridVolume`] ready to trace.
#[derive(Debug, Clone)]
pub struct RtVolume {
    pub volume: GridVolume,
    /// World to voxel coordinates of the density grid (the unit cube scaled
    /// by its dimensions).
    pub to_voxel: Matrix4,
    /// Brick counts, and each brick's majorant extinction per world unit,
    /// `density_scale` applied; x fastest.
    pub bricks: [u32; 3],
    pub majorant: Vec<f32>,
    /// Per brick, whether anything in it can emit.
    pub emits: Vec<bool>,
}

impl RtVolume {
    pub fn new(volume: &GridVolume) -> Self {
        let dims = volume.density.dims;
        let mut scale = Matrix4::identity();
        scale.elements[0] = dims[0] as f32;
        scale.elements[5] = dims[1] as f32;
        scale.elements[10] = dims[2] as f32;
        let to_voxel = scale.multiply(&volume.transform.invert());
        let (bricks, raw) = volume.majorants();
        let s = volume.density_scale.max(0.0);
        let majorant = raw.iter().map(|m| m * s).collect();
        let emits = if volume.emits() {
            emission_bricks(volume, bricks)
        } else {
            vec![false; raw.len()]
        };
        Self {
            volume: volume.clone(),
            to_voxel,
            bricks,
            majorant,
            emits,
        }
    }

    /// Whether any brick emits.
    pub fn emits(&self) -> bool {
        self.emits.iter().any(|&e| e)
    }

    /// The ray `o + t·d` in voxel space: same `t`.
    #[inline]
    fn voxel_ray(&self, o: Vector3, d: Vector3) -> (Vector3, Vector3) {
        let e = &self.to_voxel.elements;
        let vo = o.apply_matrix4(&self.to_voxel);
        let vd = Vector3::new(
            e[0] * d.x + e[4] * d.y + e[8] * d.z,
            e[1] * d.x + e[5] * d.y + e[9] * d.z,
            e[2] * d.x + e[6] * d.y + e[10] * d.z,
        );
        (vo, vd)
    }

    /// Extinction per world unit at `p` in voxel space.
    #[inline]
    fn sigma_t(&self, p: Vector3) -> f32 {
        self.volume.density.sample_voxel(p).max(0.0) * self.volume.density_scale
    }

    /// Walk the bricks the voxel-space ray crosses within `[t0, t1)`, in
    /// order, calling `f(enter, leave, brick)` for each; `f` returns `false`
    /// to stop.
    fn walk(
        &self,
        vo: Vector3,
        vd: Vector3,
        t_min: f32,
        t_max: f32,
        mut f: impl FnMut(f32, f32, usize) -> bool,
    ) {
        let dims = self.volume.density.dims;
        let hi = [dims[0] as f32, dims[1] as f32, dims[2] as f32];
        let (o, d) = ([vo.x, vo.y, vo.z], [vd.x, vd.y, vd.z]);
        let (mut t0, mut t1) = (t_min, t_max);
        for a in 0..3 {
            if d[a].abs() < 1e-20 {
                if o[a] < 0.0 || o[a] > hi[a] {
                    return;
                }
                continue;
            }
            let (mut ta, mut tb) = ((0.0 - o[a]) / d[a], (hi[a] - o[a]) / d[a]);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
        }
        // Empty, or NaN from a degenerate transform.
        if t0.partial_cmp(&t1) != Some(std::cmp::Ordering::Less) {
            return;
        }
        // Amanatides–Woo over bricks, from the entry point.
        let b = self.bricks;
        let bs = BRICK as f32;
        let mut cell = [0i32; 3];
        let mut step = [0i32; 3];
        let mut next = [f32::INFINITY; 3];
        let mut delta = [f32::INFINITY; 3];
        for a in 0..3 {
            let p = o[a] + d[a] * t0;
            cell[a] = ((p / bs).floor() as i32).clamp(0, b[a] as i32 - 1);
            if d[a] > 1e-20 {
                step[a] = 1;
                next[a] = ((cell[a] + 1) as f32 * bs - o[a]) / d[a];
                delta[a] = bs / d[a];
            } else if d[a] < -1e-20 {
                step[a] = -1;
                next[a] = (cell[a] as f32 * bs - o[a]) / d[a];
                delta[a] = -bs / d[a];
            }
        }
        let mut t = t0;
        while t < t1 {
            let a = if next[0] <= next[1] && next[0] <= next[2] {
                0
            } else if next[1] <= next[2] {
                1
            } else {
                2
            };
            let leave = next[a].min(t1);
            let idx = ((cell[2] as u32 * b[1] + cell[1] as u32) * b[0] + cell[0] as u32) as usize;
            if leave > t && !f(t, leave, idx) {
                return;
            }
            t = leave;
            cell[a] += step[a];
            if cell[a] < 0 || cell[a] >= b[a] as i32 {
                return;
            }
            next[a] += delta[a];
        }
    }

    /// Delta tracking: the distance along `o + t·d` (`d` unit) to the first
    /// real collision before `t_max`, or `None` if the ray gets through.
    pub fn sample_collision(
        &self,
        o: Vector3,
        d: Vector3,
        t_max: f32,
        rand: &mut impl FnMut() -> f32,
    ) -> Option<f32> {
        let (vo, vd) = self.voxel_ray(o, d);
        let mut found = None;
        self.walk(vo, vd, 0.0, t_max, |enter, leave, idx| {
            let maj = self.majorant[idx];
            if maj <= 0.0 {
                return true;
            }
            let mut t = enter;
            loop {
                t -= (1.0 - rand()).max(1e-12).ln() / maj;
                if t >= leave {
                    return true;
                }
                if rand() * maj < self.sigma_t(vo + vd * t) {
                    found = Some(t);
                    return false;
                }
            }
        });
        found
    }

    /// Ratio tracking: the share of light getting along `o + t·d` from 0 to
    /// `t_max` unscattered. Russian roulette once it is small keeps a ray
    /// through a thick cloud from stepping every voxel to the far side.
    pub fn transmittance(
        &self,
        o: Vector3,
        d: Vector3,
        t_max: f32,
        rand: &mut impl FnMut() -> f32,
    ) -> f32 {
        let (vo, vd) = self.voxel_ray(o, d);
        let mut tr = 1.0f32;
        self.walk(vo, vd, 0.0, t_max, |enter, leave, idx| {
            let maj = self.majorant[idx];
            if maj <= 0.0 {
                return true;
            }
            let mut t = enter;
            loop {
                t -= (1.0 - rand()).max(1e-12).ln() / maj;
                if t >= leave {
                    return true;
                }
                tr *= (1.0 - self.sigma_t(vo + vd * t) / maj).max(0.0);
                if tr < 0.1 {
                    if rand() >= tr * 10.0 {
                        tr = 0.0;
                        return false;
                    }
                    tr = 0.1;
                }
            }
        });
        tr
    }

    /// `∫ e(t) dt` along `o + t·d` from 0 to `t_end`, from `n` points
    /// stratified over the length that lies in emitting bricks.
    pub fn emission(
        &self,
        o: Vector3,
        d: Vector3,
        t_end: f32,
        n: u32,
        rand: &mut impl FnMut() -> f32,
    ) -> Vector3 {
        let (vo, vd) = self.voxel_ray(o, d);
        // The emitting stretches, in order (at most a handful per brick row).
        let mut spans: smallvec_spans::Spans = Default::default();
        let mut total = 0.0f32;
        self.walk(vo, vd, 0.0, t_end, |enter, leave, idx| {
            if self.emits[idx] {
                spans.push(enter, leave);
                total += leave - enter;
            }
            true
        });
        if total <= 0.0 || n == 0 {
            return Vector3::ZERO;
        }
        let dims = self.volume.density.dims;
        let inv = Vector3::new(
            1.0 / dims[0] as f32,
            1.0 / dims[1] as f32,
            1.0 / dims[2] as f32,
        );
        let mut sum = Vector3::ZERO;
        for i in 0..n {
            let mut s = (i as f32 + rand()) / n as f32 * total;
            let t = spans.locate(&mut s);
            let p = vo + vd * t;
            sum = sum
                + self
                    .volume
                    .emission_at(Vector3::new(p.x * inv.x, p.y * inv.y, p.z * inv.z));
        }
        sum * (total / n as f32)
    }
}

/// Per density brick, whether the emission or temperature grids reach
/// anything visible inside it.
fn emission_bricks(v: &GridVolume, b: [u32; 3]) -> Vec<bool> {
    let dims = v.density.dims;
    let mut out = vec![false; (b[0] * b[1] * b[2]) as usize];
    // The max of `grid` over the unit-cube box `lo`–`hi`, interpolation's
    // reach included.
    let max_in = |g: &crate::grid_volume::VoxelGrid, lo: [f32; 3], hi: [f32; 3]| {
        let r = |a: usize| {
            let n = g.dims[a] as f32;
            ((lo[a] * n).floor() as i32 - 1)..=((hi[a] * n).ceil() as i32)
        };
        let mut m = 0.0f32;
        for k in r(2) {
            for j in r(1) {
                for i in r(0) {
                    m = m.max(g.at(i, j, k));
                }
            }
        }
        m
    };
    for bk in 0..b[2] {
        for bj in 0..b[1] {
            for bi in 0..b[0] {
                let cell = [bi, bj, bk];
                let lo = std::array::from_fn(|a| (cell[a] * BRICK) as f32 / dims[a] as f32);
                let hi = std::array::from_fn(|a| {
                    (((cell[a] + 1) * BRICK) as f32 / dims[a] as f32).min(1.0)
                });
                let flame = v
                    .emission
                    .as_ref()
                    .is_some_and(|g| v.emission_strength > 0.0 && max_in(g, lo, hi) > 0.0);
                let hot = v
                    .temperature
                    .as_ref()
                    .is_some_and(|g| v.blackbody_intensity > 0.0 && max_in(g, lo, hi) >= 800.0);
                out[((bk * b[1] + bj) * b[0] + bi) as usize] = flame || hot;
            }
        }
    }
    out
}

mod smallvec_spans {
    /// Consecutive `(enter, leave)` stretches along a ray, merged where they
    /// touch.
    #[derive(Default)]
    pub struct Spans(Vec<(f32, f32)>);

    impl Spans {
        pub fn push(&mut self, a: f32, b: f32) {
            if let Some(last) = self.0.last_mut()
                && last.1 >= a
            {
                last.1 = b;
                return;
            }
            self.0.push((a, b));
        }

        /// The ray distance `s` along the concatenated stretches.
        pub fn locate(&self, s: &mut f32) -> f32 {
            for &(a, b) in &self.0 {
                if *s <= b - a {
                    return a + *s;
                }
                *s -= b - a;
            }
            self.0.last().map_or(0.0, |l| l.1)
        }
    }
}

/// A small generator for estimators with no sampler at hand (shadow rays),
/// seeded from the ray itself so a render stays independent of batching.
pub struct RayRng(u64);

impl RayRng {
    pub fn new(o: Vector3, d: Vector3, salt: u32) -> Self {
        let mut h = 0x9e37_79b9_7f4a_7c15u64 ^ salt as u64;
        for v in [o.x, o.y, o.z, d.x, d.y, d.z] {
            h = (h ^ v.to_bits() as u64).wrapping_mul(0xff51_afd7_ed55_8ccd);
            h ^= h >> 33;
        }
        Self(h)
    }

    pub fn next_f32(&mut self) -> f32 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid_volume::VoxelGrid;

    fn rng(seed: u64) -> impl FnMut() -> f32 {
        let mut r = RayRng(seed);
        move || r.next_f32()
    }

    /// A ray through a grid of a linear density ramp has a closed-form
    /// optical depth; ratio tracking must average to `exp(−τ)`, and delta
    /// tracking must get through that often.
    #[test]
    fn tracking_matches_closed_form_transmittance() {
        // Density x along x on a 37-voxel grid (bricks cut mid-ramp), box
        // 2 units long: σ(x) = 3·u, u in [0,1] → τ = 3 · 2 · ∫u du… but the
        // trilinear sample clamps the half-cells at each end, so integrate
        // the grid's own reconstruction numerically.
        let g = VoxelGrid::from_fn([37, 5, 5], |p| p.x);
        let v = GridVolume::new(
            g,
            Vector3::new(-1.0, -0.5, -0.5),
            Vector3::new(1.0, 0.5, 0.5),
            3.0,
        );
        let rv = RtVolume::new(&v);
        let o = Vector3::new(-3.0, 0.0, 0.0);
        let d = Vector3::new(1.0, 0.0, 0.0);
        let mut tau = 0.0f64;
        let steps = 200_000;
        for i in 0..steps {
            let x = (i as f64 + 0.5) / steps as f64;
            let p = Vector3::new(x as f32, 0.5, 0.5);
            tau += v.density.sample(p) as f64 * 3.0 * 2.0 / steps as f64;
        }
        let expect = (-tau).exp();
        let mut r = rng(1);
        let n = 200_000;
        let ratio: f64 = (0..n)
            .map(|_| rv.transmittance(o, d, f32::INFINITY, &mut r) as f64)
            .sum::<f64>()
            / n as f64;
        let through = (0..n)
            .filter(|_| rv.sample_collision(o, d, f32::INFINITY, &mut r).is_none())
            .count() as f64
            / n as f64;
        assert!((ratio - expect).abs() < 0.004, "ratio {ratio} vs {expect}");
        assert!(
            (through - expect).abs() < 0.006,
            "delta {through} vs {expect}"
        );
        // Stopping short of the box sees nothing.
        assert_eq!(rv.transmittance(o, d, 1.9, &mut r), 1.0);
    }

    /// Rotated and scaled: the optical depth of a constant grid is
    /// `σ · chord`, whatever the transform.
    #[test]
    fn transform_is_honoured() {
        let q = crate::math::Quaternion::from_axis_angle(Vector3::new(0.0, 1.0, 0.0), 0.7);
        let t = Matrix4::compose(Vector3::new(1.0, 2.0, 3.0), q, Vector3::new(2.0, 1.0, 1.0))
            .multiply(&Matrix4::translation(Vector3::new(-0.5, -0.5, -0.5)));
        let v = GridVolume::new(
            VoxelGrid::constant([20, 20, 20], 1.0),
            Vector3::ZERO,
            Vector3::ONE,
            0.8,
        )
        .with_transform(t);
        let rv = RtVolume::new(&v);
        // Straight down the box's local y through its centre: chord 1.
        let o = Vector3::new(1.0, 10.0, 3.0);
        let d = Vector3::new(0.0, -1.0, 0.0);
        let mut r = rng(2);
        let n = 100_000;
        let tr: f32 = (0..n)
            .map(|_| rv.transmittance(o, d, f32::INFINITY, &mut r))
            .sum::<f32>()
            / n as f32;
        // Constant density: ratio tracking is still noisy at the edge
        // half-cells only if the clamp differed — it does not.
        assert!((tr - (-0.8f32).exp()).abs() < 0.005, "{tr}");
    }

    /// In a constant grid, collision distances are exponential: random rays
    /// from random points inside, rotated box, CDF checked at several
    /// distances. A brick the DDA skipped or walked twice shows up here.
    #[test]
    fn collision_distances_are_exponential_in_a_constant_grid() {
        let q =
            crate::math::Quaternion::from_axis_angle(Vector3::new(1.0, 2.0, 0.5).normalize(), 0.9);
        let t = Matrix4::compose(Vector3::ZERO, q, Vector3::new(6.0, 5.0, 7.0));
        let sigma = 0.6;
        let v = GridVolume::new(
            VoxelGrid::constant([37, 21, 50], 1.0),
            Vector3::ZERO,
            Vector3::ONE,
            sigma,
        )
        .with_transform(t);
        let rv = RtVolume::new(&v);
        let mut r = rng(9);
        let probes = [0.3f32, 1.0, 2.0, 4.0];
        let mut hits = [0u32; 4];
        let mut trials = [0u32; 4];
        let mut tr_sum = [0.0f64; 4];
        for _ in 0..400_000 {
            // A point well inside, a direction anywhere.
            let local = Vector3::new(0.3 + 0.4 * r(), 0.3 + 0.4 * r(), 0.3 + 0.4 * r());
            let o = local.apply_matrix4(&t);
            let z = 1.0 - 2.0 * r();
            let ph = std::f32::consts::TAU * r();
            let s = (1.0 - z * z).sqrt();
            let d = Vector3::new(s * ph.cos(), s * ph.sin(), z);
            // Only distances the box surely covers from there (inradius ≥ 1.5·0.3·… ≥ 1.5).
            let c = rv.sample_collision(o, d, f32::INFINITY, &mut r);
            for (k, &p) in probes.iter().enumerate() {
                if p > 1.4 {
                    // Check the box still holds the ray that far.
                    let far = (o + d * p).apply_matrix4(&t.invert());
                    if [far.x, far.y, far.z]
                        .iter()
                        .any(|&x| !(0.0..=1.0).contains(&x))
                    {
                        continue;
                    }
                }
                trials[k] += 1;
                if c.is_some_and(|c| c < p) {
                    hits[k] += 1;
                }
                tr_sum[k] += rv.transmittance(o, d, p, &mut r) as f64;
            }
        }
        for (k, &p) in probes.iter().enumerate() {
            let want = 1.0 - (-sigma * p).exp();
            let got = hits[k] as f32 / trials[k] as f32;
            let tr = (tr_sum[k] / trials[k] as f64) as f32;
            assert!(
                (got - want).abs() < 0.004,
                "P(collide before {p}) {got} vs {want} ({} trials)",
                trials[k]
            );
            assert!(
                (tr - (1.0 - want)).abs() < 0.004,
                "T({p}) {tr} vs {}",
                1.0 - want
            );
        }
    }

    /// The emission estimate integrates the flame along the chord.
    #[test]
    fn emission_integrates_along_the_ray() {
        let g = VoxelGrid::constant([16, 16, 16], 0.0);
        let flame = VoxelGrid::from_fn([16, 16, 16], |p| {
            if (p - Vector3::new(0.5, 0.5, 0.5)).length() < 0.25 {
                1.0
            } else {
                0.0
            }
        });
        let v = GridVolume::new(g, Vector3::ZERO, Vector3::new(4.0, 4.0, 4.0), 0.0).with_emission(
            flame.clone(),
            Vector3::new(1.0, 0.5, 0.25),
            2.0,
        );
        let rv = RtVolume::new(&v);
        let o = Vector3::new(-1.0, 2.0, 2.0);
        let d = Vector3::new(1.0, 0.0, 0.0);
        let mut want = 0.0f64;
        let steps = 100_000;
        for i in 0..steps {
            let x = (i as f64 + 0.5) / steps as f64;
            want +=
                flame.sample(Vector3::new(x as f32, 0.5, 0.5)) as f64 * 2.0 * 4.0 / steps as f64;
        }
        let mut r = rng(3);
        let n = 20_000;
        let got: f64 = (0..n)
            .map(|_| rv.emission(o, d, f32::INFINITY, 4, &mut r).x as f64)
            .sum::<f64>()
            / n as f64;
        assert!((got - want).abs() < want * 0.01, "{got} vs {want}");
        // Cut short at the centre: half.
        let half: f64 = (0..n)
            .map(|_| rv.emission(o, d, 3.0, 4, &mut r).x as f64)
            .sum::<f64>()
            / n as f64;
        assert!(
            (half - want / 2.0).abs() < want * 0.01,
            "{half} vs {}",
            want / 2.0
        );
    }
}

//! Filling a [`ProbeVolume`] with the path tracer: the raster renderers'
//! bounced light (see [`crate::probe_volume`]).

use super::integrator::{Integrator, Scratch};
use super::sampler::Rng;
use super::scene::RaytraceScene;
use super::settings::RaytraceSettings;
use crate::math::Vector3;
use crate::probe_volume::{ProbeIrradiance, ProbeVolume};
use crate::scene::Scene;

/// A probe at least this share of whose rays meet back faces is inside
/// geometry (DDGI's classification).
const INSIDE_SHARE: f32 = 0.25;

/// Bake every probe of `layout` (from [`ProbeVolume::new`] or a volume to
/// re-bake): `rays_per_probe` paths each, traced as `settings` traces them —
/// bounces, clamps, the environment — over directions spread evenly over the
/// sphere. Put the result in `Scene::probe_volume`.
///
/// What a probe gathers is everything the raster renderer does not shade
/// directly: punctual lights reach it only after a bounce, rect-area lights'
/// faces are passed, and the environment, emissive surfaces and every
/// bounce are kept. A few hundred rays a probe are enough: a probe's order-1
/// irradiance averages them all.
pub fn bake_probe_volume(
    scene: &mut Scene,
    layout: ProbeVolume,
    rays_per_probe: u32,
    settings: &RaytraceSettings,
) -> ProbeVolume {
    let rt = RaytraceScene::build(scene, settings);
    let integrator = Integrator::new(&rt, settings);
    let rays = rays_per_probe.max(1);
    let [nx, ny, _] = layout.dims;
    let bake = |index: usize, scratch: &mut Scratch| -> ProbeIrradiance {
        let i = index as u32 % nx;
        let j = (index as u32 / nx) % ny;
        let k = index as u32 / (nx * ny);
        let p = layout.position(i, j, k);
        // A spherical Fibonacci set, turned by a random amount a probe so
        // neighbouring probes do not share their blind spots.
        let mut turn = Rng::new(index as u64, settings.seed ^ 0x9e37_79b9);
        let spin = turn.next_f32() * std::f32::consts::TAU;
        let shift = turn.next_f32();
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        let mut samples = Vec::with_capacity(rays as usize);
        let mut backs = 0u32;
        for r in 0..rays {
            let z = 1.0 - 2.0 * ((r as f32 + shift) / rays as f32);
            let s = (1.0 - z * z).max(0.0).sqrt();
            let a = golden * r as f32 + spin;
            let dir = Vector3::new(s * a.cos(), z, s * a.sin());
            if integrator.sees_back_face(p, dir) == Some(true) {
                backs += 1;
            }
            let mut rng = Rng::new(index as u64, r as u64 ^ settings.seed.rotate_left(29));
            let l = integrator.trace_probe(p, dir, &mut rng, scratch);
            let l = if l.x.is_finite() && l.y.is_finite() && l.z.is_finite() { l } else { Vector3::ZERO };
            samples.push((dir, l));
        }
        let mut probe = ProbeIrradiance::from_samples(&samples);
        probe.invalid = backs as f32 >= INSIDE_SHARE * rays as f32;
        probe
    };
    let count = layout.probes.len();
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    let probes: Vec<ProbeIrradiance> = {
        use rayon::prelude::*;
        (0..count).into_par_iter().map_init(Scratch::default, |s, i| bake(i, s)).collect()
    };
    #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
    let probes: Vec<ProbeIrradiance> = {
        let mut s = Scratch::default();
        (0..count).map(|i| bake(i, &mut s)).collect()
    };
    ProbeVolume { probes, ..layout }
}

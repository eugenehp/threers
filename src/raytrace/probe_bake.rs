//! Filling a [`ProbeVolume`] with the path tracer: the raster renderers'
//! bounced light (see [`crate::probe_volume`]).

use super::fingerprint::SceneFingerprint;
use super::integrator::{Integrator, Scratch};
use super::sampler::Rng;
use super::scene::RaytraceScene;
use super::settings::RaytraceSettings;
use crate::math::Vector3;
use crate::probe_volume::{ProbeIrradiance, ProbeVolume};
use crate::scene::Scene;
use std::sync::Arc;

/// A probe at least this share of whose rays meet back faces is inside
/// geometry (DDGI's classification).
const INSIDE_SHARE: f32 = 0.25;

/// For how many rounds after a change a [`ProbeUpdater`] favours new light.
const SETTLING_ROUNDS: u8 = 8;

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
    let indices: Vec<usize> = (0..layout.probes.len()).collect();
    let probes = gather_all(
        &integrator,
        &layout,
        &indices,
        rays_per_probe,
        settings.seed,
    );
    ProbeVolume { probes, ..layout }
}

/// What each of the probes `indices` of `layout` gathers.
fn gather_all(
    integrator: &Integrator,
    layout: &ProbeVolume,
    indices: &[usize],
    rays: u32,
    seed: u64,
) -> Vec<ProbeIrradiance> {
    let gather = |index: usize, scratch: &mut Scratch| {
        gather(integrator, layout, index, rays.max(1), seed, scratch)
    };
    #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
    {
        use rayon::prelude::*;
        indices
            .par_iter()
            .map_init(Scratch::default, |s, &i| gather(i, s))
            .collect()
    }
    #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
    {
        let mut s = Scratch::default();
        indices.iter().map(|&i| gather(i, &mut s)).collect()
    }
}

fn gather(
    integrator: &Integrator,
    layout: &ProbeVolume,
    index: usize,
    rays: u32,
    seed: u64,
    scratch: &mut Scratch,
) -> ProbeIrradiance {
    let [nx, ny, _] = layout.dims;
    let i = index as u32 % nx;
    let j = (index as u32 / nx) % ny;
    let k = index as u32 / (nx * ny);
    let p = layout.position(i, j, k);
    // A spherical Fibonacci set, turned by a random amount a probe so
    // neighbouring probes do not share their blind spots.
    let mut turn = Rng::new(index as u64, seed ^ 0x9e37_79b9);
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
        let mut rng = Rng::new(index as u64, r as u64 ^ seed.rotate_left(29));
        let l = integrator.trace_probe(p, dir, &mut rng, scratch);
        let l = if l.x.is_finite() && l.y.is_finite() && l.z.is_finite() {
            l
        } else {
            Vector3::ZERO
        };
        samples.push((dir, l));
    }
    let mut probe = ProbeIrradiance::from_samples(&samples);
    probe.invalid = backs as f32 >= INSIDE_SHARE * rays as f32;
    probe
}

/// Bounced light that follows the scene: a [`ProbeVolume`] kept current a few
/// probes at a time, as DDGI does, where [`bake_probe_volume`] fills it once.
///
/// Each [`update`](Self::update) traces a share of the probes and averages what
/// they gather with what they held. While the scene stands still the average
/// covers more and more rays and settles on the baked answer. When something
/// moves or a light changes, the old average is worth less and the new light
/// takes over, within a few rounds of the volume.
///
/// The tracing is on the CPU, so the cost is yours to set: an update is
/// `probes_per_update × rays_per_probe` paths, plus flattening the scene again
/// after a change, which for a large scene is the greater part.
///
/// ```no_run
/// use threers::prelude::*;
/// use threers::probe_volume::ProbeVolume;
/// use threers::raytrace::{ProbeUpdater, RaytraceSettings};
///
/// let mut scene = Scene::new();
/// let (min, max) = (Vector3::new(-5.0, 0.0, -5.0), Vector3::new(5.0, 3.0, 5.0));
/// let layout = ProbeVolume::new(min, max, ProbeVolume::dims_for(min, max)).unwrap();
/// let mut gi = ProbeUpdater::new(layout);
/// // Each frame, before rendering:
/// gi.update(&mut scene, &RaytraceSettings::default());
/// ```
pub struct ProbeUpdater {
    volume: ProbeVolume,
    /// How many gatherings each probe's average stands for.
    weight: Vec<f32>,
    /// How many more rounds each probe keeps its average short for.
    settling: Vec<u8>,
    next: usize,
    round: u64,
    /// The scene as last flattened, and what it was flattened from.
    flat: Option<(SceneFingerprint, RaytraceScene)>,
    /// Probes traced by an update. Default 32.
    pub probes_per_update: usize,
    /// Paths a probe traces each time. Default 64.
    pub rays_per_probe: u32,
    /// The most gatherings an average stands for after the scene changed:
    /// fewer follow a change faster and flicker more. Default 2.
    pub memory: f32,
}

impl ProbeUpdater {
    /// For the probes of `layout`. What light they hold is kept until each is
    /// first traced, so a baked volume is a good start.
    pub fn new(layout: ProbeVolume) -> Self {
        Self {
            weight: vec![0.0; layout.probes.len()],
            settling: vec![0; layout.probes.len()],
            volume: layout,
            next: 0,
            round: 0,
            flat: None,
            probes_per_update: 32,
            rays_per_probe: 64,
            memory: 2.0,
        }
    }

    /// The light as it stands.
    pub fn volume(&self) -> &ProbeVolume {
        &self.volume
    }

    /// Trace the next probes and put the volume in `scene.probe_volume`.
    pub fn update(&mut self, scene: &mut Scene, settings: &RaytraceSettings) {
        let count = self.volume.probes.len();
        if count == 0 {
            return;
        }
        // Matrices first: the fingerprint is of where things are in the world.
        scene.update_world();
        let print = SceneFingerprint::of(scene, settings);
        if self.flat.as_ref().is_none_or(|(last, _)| *last != print) {
            let memory = self.memory.max(0.0);
            self.weight.iter_mut().for_each(|w| *w = w.min(memory));
            self.settling.fill(SETTLING_ROUNDS);
            self.flat = Some((print, RaytraceScene::build(scene, settings)));
        }
        let Some((_, flat)) = &self.flat else {
            return;
        };
        let integrator = Integrator::new(flat, settings);
        let share = self.probes_per_update.clamp(1, count);
        let indices: Vec<usize> = (0..share).map(|i| (self.next + i) % count).collect();
        // Other directions and other paths every time, or averaging would add
        // nothing.
        let seed = settings.seed ^ self.round.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let fresh = gather_all(
            &integrator,
            &self.volume,
            &indices,
            self.rays_per_probe,
            seed,
        );
        for (i, fresh) in indices.into_iter().zip(fresh) {
            let held = &mut self.volume.probes[i];
            let w = &mut self.weight[i];
            // One that was inside something, or is now, has nothing to average.
            if held.invalid || fresh.invalid {
                *w = 0.0;
            }
            let share = 1.0 / (*w + 1.0);
            for (h, f) in held.sh.iter_mut().flatten().zip(fresh.sh.iter().flatten()) {
                *h += (f - *h) * share;
            }
            held.invalid = fresh.invalid;
            // A plain average would never quite forget the old light: ten rounds
            // later a fifth of it would be left. Held short, it is gone in eight.
            if self.settling[i] > 0 && *w >= self.memory {
                self.settling[i] -= 1;
            } else {
                *w += 1.0;
            }
        }
        self.next = (self.next + share) % count;
        self.round += 1;
        scene.probe_volume = Some(Arc::new(self.volume.clone()));
    }
}

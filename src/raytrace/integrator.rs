//! The path-tracing integrator: follow a ray from the camera, and at every
//! surface it meets, add what the lights contribute there and scatter onward.
//!
//! The estimator is unidirectional path tracing with next-event estimation and
//! multiple importance sampling — the same construction Cycles uses. Each
//! bounce contributes twice: once by sampling a light and testing whether it is
//! visible (which resolves small bright sources), and once by following the
//! BSDF and taking whatever it lands on (which resolves large dim ones and
//! sharp reflections). The power heuristic weights the two so that neither is
//! double-counted and each dominates where it is the better estimator.
//!
//! Everything here is a *mean*, not a sum: one call to [`Integrator::trace`] is
//! one sample of an integral, and the image is the average of many. That is why
//! the output is noisy at low sample counts and why the noise is unbiased —
//! it converges to the right answer rather than to a smoothed one.

use crate::math::{Vector2, Vector3};

use super::bsdf::{luminance, Bsdf, Surface};
use super::bvh::RtHit;
use super::lights::{
    emissive_pdf, sample_analytic, sample_emissive, sample_world_at, world_pdf_at, Modulate,
};
use super::sampler::{cosine_hemisphere, power_heuristic, uniform_sphere, Onb, Rng};
use super::scene::{
    spread_falloff, RaytraceScene, RtLightLink, RtMaterial, NO_LINK, VIS_ALL, VIS_CAMERA,
    VIS_DIFFUSE, VIS_GLOSSY, VIS_SHADOW, VIS_TRANSMISSION,
};
use super::settings::{LightAov, RaytraceSettings};

/// One traced path, and the auxiliary channels its first hit produced.
#[derive(Debug, Clone, Copy)]
pub struct PathResult {
    pub radiance: Vector3,
    /// `radiance` split by [`LightAov`] (in [`LightAov::ALL`]'s order), when
    /// the settings ask for `light_aovs`; zeros otherwise.
    pub light: [Vector3; 7],
    /// `radiance` from each light group (`RaytraceSettings::light_groups`),
    /// when there are any; zeros otherwise.
    pub groups: [Vector3; super::settings::MAX_LIGHT_GROUPS],
    /// The matte (`RaytraceSettings::mattes`) of the first visible surface.
    pub matte: Option<u8>,
    /// The Cryptomatte IDs (object, asset) of the first visible surface,
    /// with `RaytraceSettings::cryptomatte`.
    pub crypto: Option<[f32; 2]>,
    pub alpha: f32,
    /// Base colour at the first scattering surface, unlit.
    pub albedo: Vector3,
    /// Shading normal there.
    pub normal: Vector3,
    /// Distance from the camera to it, `INFINITY` if the path never scattered.
    pub depth: f32,
}

/// Light gathered along a path: the beauty sum, and — when the settings ask
/// for light-path AOVs — the same split by [`LightAov`].
#[derive(Debug, Clone, Copy)]
struct Gathered {
    /// The path's wavelengths in spectral mode
    /// ([`RaytraceSettings::spectral`]); `None` for RGB.
    lanes: Option<[f32; 3]>,
    total: Vector3,
    parts: [Vector3; 7],
    split: bool,
    groups: [Vector3; super::settings::MAX_LIGHT_GROUPS],
}

/// Where a contribution goes among the [`LightAov`]s.
#[derive(Debug, Clone, Copy)]
enum Route {
    To(LightAov),
    /// Direct light at the first surface: by the BSDF lobe it came through,
    /// the three values given being `[diffuse, glossy, transmission]`.
    ByLobe,
}

/// No light group: the sky, and lights and emitters not named in
/// `RaytraceSettings::light_groups`.
const NO_GROUP: u8 = 0xff;

/// The AOV light found by a path's ray after `bounce` scatterings feeds: seen
/// by the camera, straight from the first surface, or later.
fn arrival(bounce: u32, first_lobe: usize) -> LightAov {
    match bounce {
        0 => LightAov::Emission,
        1 => lobe_aov(first_lobe, true),
        _ => lobe_aov(first_lobe, false),
    }
}

/// The AOV a BSDF lobe (`0` diffuse, `1` glossy, `2` transmission) feeds.
fn lobe_aov(lobe: usize, direct: bool) -> LightAov {
    match (lobe, direct) {
        (0, true) => LightAov::DiffuseDirect,
        (0, false) => LightAov::DiffuseIndirect,
        (1, true) => LightAov::GlossyDirect,
        (1, false) => LightAov::GlossyIndirect,
        (_, true) => LightAov::TransmissionDirect,
        (_, false) => LightAov::TransmissionIndirect,
    }
}

/// Where a subsurface walk came back out: the exit point (its normals turned
/// outward) and the walk's throughput.
#[derive(Clone, Copy)]
struct SssExit {
    info: HitInfo,
    weight: Vector3,
}

/// Points per voxel volume per ray segment at which emission is sampled.
pub(crate) const VOLUME_EMISSION_SAMPLES: u32 = 4;

/// The single-scattering albedo whose random walk in a semi-infinite medium
/// reflects `a` in all — Chiang, Kutz and Burley's fit (2016), the mapping
/// Cycles and Arnold use, so a material's base colour is the colour its
/// subsurface scattering comes out.
pub fn sss_single_scatter_albedo(a: f32) -> f32 {
    let a = a.clamp(0.0, 0.999);
    let s = 4.09712 + 4.20863 * a - (9.59217 + 41.6808 * a + 17.7126 * a * a).sqrt();
    (1.0 - s * s).clamp(0.0, 0.999_9)
}

/// Which surfaces a shadow ray stops at.
#[derive(Debug, Clone, Copy)]
struct ShadowQuery {
    /// Only the members of this light-linking set block ([`NO_LINK`]: all).
    blockers: u8,
    /// Only shadow catchers block: the light a catcher would get with the
    /// rest of the scene gone.
    catchers_only: bool,
}

impl ShadowQuery {
    const ALL: Self = Self {
        blockers: NO_LINK,
        catchers_only: false,
    };

    fn blockers(blockers: u8) -> Self {
        Self {
            blockers,
            catchers_only: false,
        }
    }

    /// Whether a surface of `m` stops the ray.
    fn blocks(self, m: &RtMaterial) -> bool {
        m.visibility & VIS_SHADOW != 0
            && (self.blockers == NO_LINK || m.link_membership & (1u32 << self.blockers) != 0)
            && (!self.catchers_only || m.shadow_catcher)
    }
}

/// Whether a light linked to `receivers` lights a surface in the sets
/// `membership`.
fn links(receivers: u8, membership: u32) -> bool {
    receivers == NO_LINK || membership & (1u32 << receivers) != 0
}

/// The BSDF lobes (diffuse, glossy, transmission) a light with these
/// visibility bits feeds, as 0/1 factors.
fn lobe_mask(visibility: u8) -> [f32; 3] {
    [
        (visibility & VIS_DIFFUSE != 0) as u8 as f32,
        (visibility & VIS_GLOSSY != 0) as u8 as f32,
        (visibility & VIS_TRANSMISSION != 0) as u8 as f32,
    ]
}

/// The [`RtMaterial::visibility`] bit of a ray a BSDF sample sent out.
fn ray_kind(transmitted: bool, diffuse: bool) -> u8 {
    if transmitted {
        VIS_TRANSMISSION
    } else if diffuse {
        VIS_DIFFUSE
    } else {
        VIS_GLOSSY
    }
}

/// The dielectric volumes a path is inside, as material slots, for nested
/// dielectrics (Schmidt and Budge 2002): which one is there where they
/// overlap is the one of highest priority, the latest entered on a tie.
/// Four deep; a fifth is not recorded.
#[derive(Debug, Clone, Copy, Default)]
struct Media {
    ids: [u32; 4],
    len: usize,
}

impl Media {
    fn push(&mut self, m: u32) {
        if self.len < self.ids.len() {
            self.ids[self.len] = m;
            self.len += 1;
        }
    }

    fn contains(&self, m: u32) -> bool {
        self.ids[..self.len].contains(&m)
    }

    /// Take out the latest entry of `m`.
    fn remove(&mut self, m: u32) {
        if let Some(i) = self.ids[..self.len].iter().rposition(|&x| x == m) {
            self.ids.copy_within(i + 1..self.len, i);
            self.len -= 1;
        }
    }

    /// The volume that is there: highest priority, latest on a tie —
    /// leaving out one entry of `except`.
    fn top(&self, materials: &[RtMaterial], except: Option<u32>) -> Option<u32> {
        let mut skipped = false;
        let mut best: Option<u32> = None;
        for &m in self.ids[..self.len].iter().rev() {
            if Some(m) == except && !skipped {
                skipped = true;
                continue;
            }
            if best.is_none_or(|b| materials[m as usize].priority > materials[b as usize].priority)
            {
                best = Some(m);
            }
        }
        best
    }
}

/// Probe rays a shading bevel casts per hit.
const BEVEL_SAMPLES: usize = 6;
/// Occlusion rays wear casts per hit for its cavity mask.
const WEAR_AO_RAYS: usize = 4;

/// The first surface a camera ray meets, as the data passes report it
/// ([`Integrator::first_hit`]).
#[derive(Debug, Clone, Copy)]
pub struct FirstHit {
    pub position: Vector3,
    /// The shading normal (normal map and bevel applied), facing the camera.
    pub normal: Vector3,
    pub uv: Vector2,
    /// Along the ray from the camera.
    pub distance: f32,
    /// Its material slot in the traced scene.
    pub material: u32,
    /// Its object's pass index.
    pub pass_index: u32,
    /// The BSDF's colour by lobe, as Cycles's colour passes: what the
    /// diffuse, glossy (normal incidence) and transmission lobes multiply
    /// their light by.
    pub diffuse_color: Vector3,
    pub glossy_color: Vector3,
    pub transmission_color: Vector3,
    pub emission: Vector3,
    pub roughness: f32,
    pub metallic: f32,
    /// The share of the hemisphere open within the AO reach.
    pub ao: f32,
    /// The direct light that arrives over what would with nothing in the way.
    pub shadow: f32,
}

/// Per-thread reusable buffers, so tracing a path allocates nothing.
#[derive(Debug, Default, Clone)]
pub struct Scratch {
    hits: Vec<RtHit>,
}

/// Everything a hit needs before it can be shaded.
///
/// Two normals, and the difference matters. `ns`/`ng` follow the triangle's
/// *winding*, so their sign says which side of the surface the ray is on —
/// which is the only way a BSDF can tell entering glass from leaving it, and
/// therefore whether the relative index of refraction is `1/ior` or `ior`.
/// `ns_facing`/`ng_facing` are flipped toward the ray, which is what light
/// sampling and ray offsets want.
#[derive(Clone, Copy)]
struct HitInfo {
    /// World-space hit point.
    p: Vector3,
    /// Geometric normal by winding.
    ng: Vector3,
    /// Shading normal, aligned with `ng`.
    ns: Vector3,
    /// `ng`, flipped to the side the ray arrived from.
    ng_facing: Vector3,
    /// `ns`, likewise.
    ns_facing: Vector3,
    /// The triangle's own normal, *not* flipped — the emissive pdf needs the
    /// true orientation.
    face: Vector3,
    uv: Vector2,
    /// Interpolated vertex colour, white when the geometry had none.
    vcolor: Vector3,
    material: u32,
    /// The ray struck the side the winding calls the front.
    front: bool,
    /// Which triangle was hit, so the tangent frame can be rebuilt from it.
    triangle: usize,
    /// The instance it was hit through (`RtHit::instance`).
    instance: u32,
    /// The hit's barycentrics, (u, v) of vertices 1 and 2.
    bary: (f32, f32),
}

/// Binds a scene and its settings for tracing.
pub struct Integrator<'a> {
    scene: &'a RaytraceScene,
    settings: &'a RaytraceSettings,
    /// This pass's caustic photons ([`super::photons`]), when
    /// `RaytraceSettings::caustic_photons` is on.
    caustics: Option<&'a super::photons::PhotonMap>,
    /// Ray offset, scaled to the scene so that a model in millimetres and the
    /// same model in kilometres both work. A fixed epsilon cannot: too small
    /// and a large scene self-shadows, too large and a small one leaks.
    epsilon: f32,
}

impl<'a> Integrator<'a> {
    pub fn new(scene: &'a RaytraceScene, settings: &'a RaytraceSettings) -> Self {
        let epsilon = ray_epsilon(scene, settings);
        Self {
            scene,
            settings,
            caustics: None,
            epsilon,
        }
    }

    /// Shoot `count` photons for one caustic pass (`super::photons`): from
    /// point, spot and directional lights and emitting triangles in
    /// proportion to their power, through delta bounces, kept where they
    /// then land on a surface with a diffuse lobe. Their power is already
    /// divided by `count`. Rect lights traced as their faces come through
    /// the emitting triangles; the environment and participating media do
    /// not take part.
    pub fn shoot_caustic_photons(&self, count: u32, seed: u64) -> Vec<super::photons::Photon> {
        use super::scene::RtLight;
        let scene = self.scene;
        let (lo, hi) = scene.bounds();
        let centre = (lo + hi) * 0.5;
        let radius = ((hi - lo).length() * 0.5).max(1e-6);
        // What each light gives off in all, for choosing between them.
        let mut powers: Vec<f32> = scene
            .lights
            .iter()
            .map(|l| match *l {
                RtLight::Point { intensity, .. } => {
                    4.0 * std::f32::consts::PI * luminance(intensity)
                }
                RtLight::Spot {
                    intensity,
                    cos_outer,
                    ..
                } => 2.0 * std::f32::consts::PI * (1.0 - cos_outer).max(0.0) * luminance(intensity),
                RtLight::Directional { radiance, .. } => {
                    std::f32::consts::PI * radius * radius * luminance(radiance)
                }
                RtLight::Rect { .. } => 0.0,
            })
            .collect();
        // Mesh emitters radiate from both faces (an area light's from one).
        powers.push(2.0 * std::f32::consts::PI * scene.emissive.total_weight());
        let total: f32 = powers.iter().sum();
        if total.is_nan() || total <= 0.0 || count == 0 {
            return Vec::new();
        }
        let shoot = |i: u32| -> Option<super::photons::Photon> {
            let mut rng = Rng::new(seed ^ 0x5eed_9407, i as u64);
            // A light, by power.
            let mut u = rng.next_f32() * total;
            let mut k = 0;
            while k + 1 < powers.len() && u >= powers[k] {
                u -= powers[k];
                k += 1;
            }
            let p_light = powers[k] / total;
            if p_light <= 0.0 {
                return None;
            }
            let (origin, dir, flux) = if k < scene.lights.len() {
                match scene.lights[k] {
                    RtLight::Point {
                        position,
                        intensity,
                        ..
                    } => {
                        let d = uniform_sphere(rng.next_f32(), rng.next_f32());
                        let i = intensity.mul_componentwise(scene.light_tint(k, position + d));
                        (position, d, i * (4.0 * std::f32::consts::PI / p_light))
                    }
                    RtLight::Spot {
                        position,
                        direction,
                        intensity,
                        cos_outer,
                        cos_inner,
                        ..
                    } => {
                        // Uniform in the cone, shaped by its falloff.
                        let cos = 1.0 - rng.next_f32() * (1.0 - cos_outer);
                        let sin = (1.0 - cos * cos).max(0.0).sqrt();
                        let phi = std::f32::consts::TAU * rng.next_f32();
                        let d = Onb::new(direction).to_world(Vector3::new(
                            sin * phi.cos(),
                            sin * phi.sin(),
                            cos,
                        ));
                        let t =
                            ((cos - cos_outer) / (cos_inner - cos_outer).max(1e-6)).clamp(0.0, 1.0);
                        let shape = t * t * (3.0 - 2.0 * t);
                        let solid = 2.0 * std::f32::consts::PI * (1.0 - cos_outer);
                        let i =
                            intensity.mul_componentwise(scene.light_tint(k, position + d)) * shape;
                        (position, d, i * (solid / p_light))
                    }
                    RtLight::Directional {
                        direction,
                        radiance,
                        ..
                    } => {
                        // A disc as wide as the scene, behind it.
                        let onb = Onb::new(direction);
                        let r = radius * rng.next_f32().sqrt();
                        let phi = std::f32::consts::TAU * rng.next_f32();
                        let o = centre - direction * (2.0 * radius)
                            + onb.to_world(Vector3::new(r * phi.cos(), r * phi.sin(), 0.0));
                        (
                            o,
                            direction,
                            radiance * (std::f32::consts::PI * radius * radius / p_light),
                        )
                    }
                    RtLight::Rect { .. } => return None,
                }
            } else {
                let (pick, p_tri) = scene.emissive.sample(rng.next_f32())?;
                let tri = scene.world_triangle(pick.triangle, pick.instance);
                let sh = &scene.shading[pick.triangle as usize];
                let m = &scene.materials[sh.material as usize];
                let face = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
                let area = 0.5 * face.length();
                if area <= 0.0 {
                    return None;
                }
                let (u1, u2) = (rng.next_f32(), rng.next_f32());
                let su = u1.sqrt();
                let (b0, b1, b2) = (1.0 - su, u2 * su, su * (1.0 - u2));
                let q = tri[0] * b0 + tri[1] * b1 + tri[2] * b2;
                let mut n = face.normalize();
                let mut p_side = 1.0;
                if !m.area_light {
                    p_side = 0.5;
                    if rng.next_f32() < 0.5 {
                        n = -n;
                    }
                }
                let local = cosine_hemisphere(rng.next_f32(), rng.next_f32());
                let d = Onb::new(n).to_world(local);
                let mut le = m.emission;
                if let Some(map) = &m.emissive_map {
                    let uv = sh.uvs[0] * b0 + sh.uvs[1] * b1 + sh.uvs[2] * b2;
                    le = le.mul_componentwise(map.sample_rgb(uv));
                }
                if m.area_light {
                    le = le * super::scene::spread_falloff(local.z, m.spread);
                }
                // Cosine-weighted: L·cos / (pdf_area · cos/π) = L·A·π.
                let flux = le * (area * std::f32::consts::PI / (p_tri * p_side * p_light));
                (q + n * self.epsilon, d, flux)
            };
            self.trace_photon(origin, dir, flux * (1.0 / count as f32), &mut rng)
        };
        #[cfg(all(feature = "parallel", not(target_arch = "wasm32")))]
        {
            use rayon::prelude::*;
            (0..count).into_par_iter().filter_map(shoot).collect()
        }
        #[cfg(not(all(feature = "parallel", not(target_arch = "wasm32"))))]
        {
            (0..count).filter_map(shoot).collect()
        }
    }

    /// Follow one photon through delta bounces to the first surface with a
    /// diffuse lobe; stored there if it got there by at least one.
    fn trace_photon(
        &self,
        mut o: Vector3,
        mut d: Vector3,
        mut flux: Vector3,
        rng: &mut Rng,
    ) -> Option<super::photons::Photon> {
        let mut delta_bounces = 0u32;
        for depth in 0..32 {
            let hit = self.scene.intersect(o, d, self.epsilon, f32::INFINITY)?;
            let mut info = self.hit_info(&hit, d);
            let material = &self.scene.materials[info.material as usize];
            // An area light's face lets everything past.
            if material.area_light {
                o = info.p - info.ng_facing * self.epsilon;
                continue;
            }
            if material.unlit {
                return None;
            }
            let mut base_color = material.base_color.mul_componentwise(info.vcolor);
            if let Some(map) = &material.base_color_map {
                let s = map.sample(info.uv);
                base_color = base_color.mul_componentwise(Vector3::new(s[0], s[1], s[2]));
                if material.opacity * s[3] < 0.5 {
                    o = info.p - info.ng_facing * self.epsilon;
                    continue;
                }
            }
            if let Some(map) = &material.normal_map {
                let ns = self.perturb_normal(&info, map, material.normal_scale);
                info.ns = ns;
                info.ns_facing = if info.front { ns } else { -ns };
            }
            let surface = self.surface_at(&info, base_color, material);
            let bsdf = self.make_bsdf(&info, surface);
            let wo = -d;
            // Where it lands on a diffuse lobe having come by delta bounces,
            // it is a caustic photon. It may also go on through a delta lobe
            // of the same surface (a coat), as a path from the camera would.
            if !bsdf.is_delta() && delta_bounces > 0 {
                return Some(super::photons::Photon {
                    p: info.p,
                    wi: wo,
                    n: info.ns_facing,
                    power: flux,
                });
            }
            let s = bsdf.sample(wo, rng)?;
            if !s.specular || s.pdf <= 0.0 {
                return None;
            }
            let cos = s.direction.dot(info.ns).abs();
            flux = flux.mul_componentwise(s.value * (cos / s.pdf));
            delta_bounces += 1;
            o = if s.transmitted {
                info.p - info.ng_facing * self.epsilon
            } else {
                info.p + info.ng_facing * self.epsilon
            };
            d = s.direction;
            // Past a few bounces (light trapped between mirrors), a fixed
            // chance of going on.
            if depth >= 4 {
                if rng.next_f32() >= 0.9 {
                    return None;
                }
                flux = flux * (1.0 / 0.9);
            }
        }
        None
    }

    /// Gather caustics from `map` at diffuse surfaces, and leave the paths
    /// it covers to it.
    pub fn with_caustic_map(mut self, map: Option<&'a super::photons::PhotonMap>) -> Self {
        self.caustics = map;
        self
    }

    pub fn epsilon(&self) -> f32 {
        self.epsilon
    }

    /// Trace one path and return its contribution.
    pub fn trace(
        &self,
        origin: Vector3,
        dir: Vector3,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) -> PathResult {
        self.trace_from(origin, dir, rng, scratch, false, None)
    }

    /// [`Self::trace`] for a ray whose first hit is already known, from a
    /// beam ([`RaytraceScene::intersect_beam`] from [`Self::epsilon`] on).
    pub(crate) fn trace_with_hit(
        &self,
        origin: Vector3,
        dir: Vector3,
        first_hit: Option<RtHit>,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) -> PathResult {
        self.trace_from(origin, dir, rng, scratch, false, Some(first_hit))
    }

    /// The light arriving at `origin` from `-dir`, as an irradiance probe
    /// gathers it (`super::probe_bake`): the ray is a diffuse bounce's, so it
    /// sees the environment rather than the background and only what is
    /// visible to diffuse rays, and it passes rect lights' faces unlit — the
    /// raster renderer shades those itself.
    pub(crate) fn trace_probe(
        &self,
        origin: Vector3,
        dir: Vector3,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) -> Vector3 {
        self.trace_from(origin, dir, rng, scratch, true, None)
            .radiance
    }

    /// Whether the first surface along the ray shows it its back face: `None`
    /// when it meets nothing, or only a light's face.
    pub(crate) fn sees_back_face(&self, origin: Vector3, dir: Vector3) -> Option<bool> {
        let hit = self
            .scene
            .intersect(origin, dir, self.epsilon, f32::INFINITY)?;
        let info = self.hit_info(&hit, dir);
        let material = &self.scene.materials[info.material as usize];
        (!material.area_light).then_some(!info.front)
    }

    fn trace_from(
        &self,
        mut origin: Vector3,
        mut dir: Vector3,
        rng: &mut Rng,
        scratch: &mut Scratch,
        probe: bool,
        // The first segment's hit (or miss), when the caller has traced it.
        mut first_hit: Option<Option<RtHit>>,
    ) -> PathResult {
        let mut throughput = Vector3::ONE;
        // Spectral mode: the path's three wavelengths, and RGB to spectral
        // values at them wherever a colour enters.
        let lanes = self
            .settings
            .spectral
            .then(|| super::bsdf::spectral_lanes(rng.next_f32()));
        let up = |c: Vector3| lanes.map_or(c, |l| super::bsdf::upsample(c, l));
        // A dispersive refraction has collapsed it to the hero wavelength.
        let mut collapsed = false;
        let mut radiance = Gathered {
            lanes,
            total: Vector3::ZERO,
            parts: [Vector3::ZERO; 7],
            split: self.settings.light_aovs,
            groups: [Vector3::ZERO; super::settings::MAX_LIGHT_GROUPS],
        };
        let mut matte: Option<u8> = None;
        let mut crypto: Option<[f32; 2]> = None;
        // The lobe the first surface scattered the path into (`lobe_aov`), and
        // so which AOVs everything after it feeds.
        let mut first_lobe = 0usize;
        let mut alpha = 1.0f32;
        let mut albedo = Vector3::ZERO;
        let mut normal = Vector3::ZERO;
        let mut depth = f32::INFINITY;
        let mut depth_recorded = false;
        // The denoiser's guide passes are not "whatever the first hit was".
        // A mirror's own colour and normal say nothing about the image in it,
        // and a glass ball's say nothing about the room behind it — so the
        // guides follow the path through specular and transmissive surfaces,
        // carrying their tint, until they reach something rough enough to
        // describe. This is Cycles' scheme; it is what lets a guided denoiser
        // clean a reflection instead of smearing it.
        let mut feature_throughput = Vector3::ONE;
        let mut features_open = true;

        let mut travelled = 0.0f32;
        let mut bounce = 0u32;
        let mut transparent_bounces = 0u32;
        // Scattering events by kind, against the per-kind limits.
        let (mut diffuse_bounces, mut glossy_bounces, mut transmission_bounces) =
            (0u32, 0u32, 0u32);
        // A camera ray sees `scene.background`; every later ray sees the
        // environment. Keeping them apart is what lets a subject be lit by an
        // HDRI while sitting on a flat backdrop.
        let mut camera_ray = !probe;
        // The kind of ray this is, as a `RtMaterial::visibility` bit: a
        // surface whose visibility lacks it is not there for this ray.
        let mut ray_bit = if probe { VIS_DIFFUSE } else { VIS_CAMERA };
        // The light-linking sets of the surface the ray left (all, for the
        // camera's): whether a linked emitter it hits lights that surface.
        let mut prev_membership = u32::MAX;
        // Shadow catchers the camera ray has passed: what of the light behind
        // them their shadows let through.
        let mut catcher_scale = 1.0f32;
        let mut caught = false;
        // A path that left a catcher by its reflection: its first hit has to
        // be a real object, and its alpha is the shadow's, fixed then.
        let mut off_catcher = false;
        let mut fixed_alpha: Option<f32> = None;
        // MIS state carried from the previous scattering event.
        let mut prev_specular = true;
        let mut prev_bsdf_pdf = 0.0f32;
        let mut prev_normal = dir;
        // Where the path last scattered: the point the light tree chose from,
        // which an emitter hit by the BSDF's ray needs for its MIS weight.
        let mut prev_point = origin;
        // The last bounce that was not a delta one sampled the diffuse lobe,
        // and every one since has been delta: an emitter reached now is a
        // caustic the photon map has (`super::photons`).
        let mut diffuse_then_delta = false;
        let photon_caustics = self.caustics.is_some() && lanes.is_none();
        // Extinction of the medium the ray is currently inside, if any.
        let mut medium: Option<Vector3> = None;
        // The dielectric volumes it is inside.
        let mut media = Media::default();
        // The path has scattered diffusely: from here on glossy surfaces are
        // regularised (`caustic_roughness`).
        let mut after_diffuse = false;
        // The wavelength a dispersive refraction collapsed the path to, nm
        // (0 for none): later dispersive surfaces refract at it.
        let mut wavelength = 0.0f32;

        loop {
            let hit = first_hit.take().unwrap_or_else(|| {
                self.scene
                    .intersect(origin, dir, self.epsilon, f32::INFINITY)
            });

            // A participating medium: the ray meets a particle at a distance
            // drawn by its density (and passes it with the probability the
            // light would, so no weight is needed for that). Met before the
            // surface, the path scatters there instead.
            //
            // The homogeneous medium and each voxel volume are independent
            // processes along the ray, so the first real collision of all of
            // them is the earliest of each one's own; each is searched only
            // as far as the best so far.
            let t_surface = hit.map_or(f32::INFINITY, |h| h.t);
            let mut collision: Option<(f32, crate::scene::Medium)> = None;
            if let Some(m) = self.scene.medium
                && let Some((enter, leave)) = m.span(origin, dir, t_surface)
            {
                let t = enter - (1.0 - rng.next_f32()).max(1e-12).ln() / m.density;
                if t < leave {
                    collision = Some((t, m));
                }
            }
            if !self.scene.volumes.is_empty() {
                let mut rand = || rng.next_f32();
                for v in &self.scene.volumes {
                    let limit = collision.map_or(t_surface, |c| c.0);
                    if let Some(t) = v.sample_collision(origin, dir, limit, &mut rand) {
                        // Only the scattering colour and phase are read off
                        // a collision's medium.
                        let m = crate::scene::Medium {
                            density: 1.0,
                            albedo: v.volume.albedo,
                            anisotropy: v.volume.anisotropy,
                            bounds: None,
                        };
                        collision = Some((t, m));
                    }
                }
                // What the volumes emit in front of that event. The event is
                // drawn with the real transmittance, so integrating the
                // emission plainly up to it gives `∫ T e` on average.
                let t_end = collision.map_or(t_surface, |c| c.0);
                for v in self.scene.volumes.iter().filter(|v| v.emits()) {
                    let e = v.emission(origin, dir, t_end, VOLUME_EMISSION_SAMPLES, &mut rand);
                    if e.length_sq() > 0.0 {
                        self.emit(
                            &mut radiance,
                            throughput.mul_componentwise(up(e)),
                            bounce,
                            arrival(bounce, first_lobe),
                            NO_GROUP,
                        );
                    }
                }
            }
            if let Some((t, m)) = collision {
                {
                    let p = origin + dir * t;
                    travelled += t;
                    throughput = throughput.mul_componentwise(up(m.albedo));
                    if bounce >= self.settings.max_bounces || throughput.length_sq() <= 0.0 {
                        break;
                    }
                    let route = Route::To(if bounce == 0 {
                        LightAov::DiffuseDirect
                    } else {
                        lobe_aov(first_lobe, false)
                    });
                    self.direct_light_medium(
                        &m,
                        p,
                        dir,
                        throughput,
                        bounce,
                        &mut radiance,
                        route,
                        rng,
                        scratch,
                    );
                    let out = m.sample_phase(dir, rng.next_f32(), rng.next_f32());
                    diffuse_bounces += 1;
                    if diffuse_bounces > self.settings.diffuse_max_bounces {
                        break;
                    }
                    if bounce == 0 {
                        first_lobe = 0;
                    }
                    prev_specular = false;
                    prev_bsdf_pdf = m.phase(dir.dot(out));
                    prev_normal = dir;
                    prev_point = p;
                    diffuse_then_delta = false;
                    origin = p;
                    dir = out;
                    camera_ray = false;
                    ray_bit = VIS_DIFFUSE;
                    prev_membership = u32::MAX;
                    after_diffuse = true;
                    bounce += 1;
                    if bounce > self.settings.min_bounces {
                        let rr = throughput
                            .x
                            .max(throughput.y)
                            .max(throughput.z)
                            .clamp(0.0, 0.95);
                        if rr <= 0.0 || rng.next_f32() >= rr {
                            break;
                        }
                        throughput = throughput * (1.0 / rr);
                    }
                    continue;
                }
            }

            // Beer–Lambert absorption over whatever was crossed. Applied before
            // the hit is shaded, because it attenuates the light *arriving*.
            if let Some(sigma) = medium {
                let t = hit.map(|h| h.t).unwrap_or(0.0);
                if t > 0.0 {
                    throughput = throughput.mul_componentwise(exp3(sigma * -t));
                }
            }

            if off_catcher {
                // Off a catcher, only real objects count: not the sky, not
                // another catcher.
                let real = hit.is_some_and(|h| {
                    !self.scene.materials[self.scene.shading[h.triangle as usize].material as usize]
                        .shadow_catcher
                });
                if !real {
                    break;
                }
                off_catcher = false;
            }
            let Some(hit) = hit else {
                let (l, a) = if camera_ray {
                    self.scene.world.camera_radiance(dir)
                } else {
                    (self.scene.world.lighting_radiance(dir), 1.0)
                };
                let l = up(l);
                if camera_ray {
                    alpha = a;
                }
                let weight = if prev_specular {
                    1.0
                } else {
                    power_heuristic(
                        1.0,
                        prev_bsdf_pdf,
                        1.0,
                        world_pdf_at(&self.scene.world, origin, prev_normal, dir),
                    )
                };
                self.emit(
                    &mut radiance,
                    throughput.mul_componentwise(l) * weight,
                    bounce,
                    arrival(bounce, first_lobe),
                    NO_GROUP,
                );
                if features_open {
                    // A pixel showing only sky is not noisy; giving the
                    // denoiser the sky's colour keeps it from treating the
                    // background as detail to preserve. Compressed into [0, 1)
                    // first, because the guide is a reflectance-like quantity
                    // and an HDRI's sun is four orders of magnitude outside
                    // that range.
                    albedo = albedo + reinhard(l).mul_componentwise(feature_throughput);
                    normal = normal + (-dir) * average(feature_throughput);
                }
                break;
            };

            // Point the sampler at this bounce's block of dimensions before
            // anything draws from it, so the same decision lands on the same
            // dimension in every sample of this pixel — which is the whole
            // reason a stratified sequence beats an independent one.
            rng.set_bounce(bounce + 1);

            travelled += hit.t;
            let mut info = self.hit_info(&hit, dir);
            let material = &self.scene.materials[info.material as usize];

            // --- not there for this kind of ray, or an area light's face,
            // which every ray passes (lighting it on the way, from the front).
            if material.visibility & ray_bit == 0 || material.area_light {
                if material.area_light
                    && material.visibility & ray_bit != 0
                    && info.front
                    && !(probe && bounce == 0)
                {
                    let mut emission = material.emission;
                    if let Some(map) = &material.emissive_map {
                        emission = emission.mul_componentwise(map.sample_rgb(info.uv));
                    }
                    emission = emission * spread_falloff(-dir.dot(info.face), material.spread);
                    let caught = photon_caustics && prev_specular && diffuse_then_delta;
                    if emission.length_sq() > 0.0
                        && links(material.link_receivers, prev_membership)
                        && !caught
                    {
                        let weight = if prev_specular {
                            1.0
                        } else {
                            let cos_light = dir.dot(info.face).abs();
                            let light_pdf = emissive_pdf(
                                self.scene,
                                hit.triangle,
                                hit.instance,
                                hit.t,
                                cos_light,
                                prev_point,
                            );
                            power_heuristic(1.0, prev_bsdf_pdf, 1.0, light_pdf)
                        };
                        self.emit(
                            &mut radiance,
                            throughput.mul_componentwise(up(emission)) * weight,
                            bounce,
                            arrival(bounce, first_lobe),
                            self.tri_group(hit.triangle),
                        );
                        if features_open {
                            albedo =
                                albedo + reinhard(emission).mul_componentwise(feature_throughput);
                            normal = normal + info.ng_facing * average(feature_throughput);
                            features_open = false;
                        }
                    }
                }
                transparent_bounces += 1;
                if transparent_bounces > self.settings.transparent_max_bounces {
                    if camera_ray {
                        alpha = 0.0;
                    }
                    break;
                }
                origin = info.p - info.ng_facing * self.epsilon;
                continue;
            }

            // --- nested dielectrics: a surface of a volume that a volume of
            // higher priority encloses is not there. Otherwise the interface
            // is between this volume and the one on the other side, and it
            // bends light by their ratio of indices.
            let dielectric =
                material.transmission > 0.0 && !material.thin_walled && material.opacity >= 1.0;
            let mut outer_ior = 1.0;
            if dielectric {
                let m = info.material;
                let enclosing = media.top(&self.scene.materials, Some(m));
                let outranked = enclosing
                    .is_some_and(|o| self.scene.materials[o as usize].priority > material.priority);
                if outranked && (info.front || media.contains(m)) {
                    if info.front {
                        media.push(m);
                    } else {
                        media.remove(m);
                    }
                    medium = media
                        .top(&self.scene.materials, None)
                        .and_then(|t| medium_extinction(&self.scene.materials[t as usize], lanes));
                    transparent_bounces += 1;
                    if transparent_bounces > self.settings.transparent_max_bounces {
                        if camera_ray {
                            alpha = 0.0;
                        }
                        break;
                    }
                    origin = info.p - info.ng_facing * self.epsilon;
                    continue;
                }
                outer_ior = enclosing.map_or(1.0, |o| self.scene.materials[o as usize].ior);
            }

            // --- a holdout cuts the frame out where the camera sees it.
            if camera_ray && material.holdout {
                alpha = 0.0;
                if !depth_recorded {
                    depth = travelled;
                    depth_recorded = true;
                }
                break;
            }

            // --- coverage: below 1, the surface is partly not there.
            let mut surface_alpha = material.opacity;
            // Vertex colour multiplies the material, matching the raster path.
            // Dropping it turned a line set with a colour per segment into one
            // flat shade.
            let mut base_color = material.base_color.mul_componentwise(info.vcolor);
            if let Some(map) = &material.base_color_map {
                let s = map.sample(info.uv);
                base_color = base_color.mul_componentwise(Vector3::new(s[0], s[1], s[2]));
                surface_alpha *= s[3];
            }
            if material.alpha_test > 0.0 && surface_alpha < material.alpha_test {
                surface_alpha = 0.0;
            }

            // A normal map replaces the shading normal outright, so it has to be
            // applied before anything reads one: the cosine term in the
            // rendering equation is taken against the normal the BSDF was built
            // on, and light sampling has to work in that normal's hemisphere.
            // Perturbing inside the BSDF constructor instead left every other
            // use of `ns` on the interpolated normal, which biases every
            // normal-mapped surface.
            // The normal before any bevel, map or flake: what wear measures
            // the shape by.
            let smooth_ns = info.ns;
            if material.bevel > 0.0 {
                let ns = self.bevel_normal(&info, material.bevel, rng);
                info.ns = ns;
                info.ns_facing = if info.front { ns } else { -ns };
            }
            if let Some(map) = &material.normal_map {
                let ns = self.perturb_normal(&info, map, material.normal_scale);
                info.ns = ns;
                info.ns_facing = if info.front { ns } else { -ns };
            }
            // Car paint's flakes: where one is, the layer under the coat is a
            // small tilted mirror; the coat keeps the smooth normal.
            let mut coat_normal = None;
            let mut flake = false;
            if material.flake_coverage > 0.0
                && let Some((a, b)) =
                    super::scene::flake_at(info.p, material.flake_size, material.flake_coverage)
            {
                let onb = Onb::new(info.ns);
                let tilt = material.flake_spread.tan();
                let n = (info.ns + (onb.t * a + onb.b * b) * tilt).normalize();
                if n.dot(info.ng) > 0.05 {
                    coat_normal = Some(info.ns);
                    info.ns = n;
                    info.ns_facing = if info.front { n } else { -n };
                    flake = true;
                }
            }
            if surface_alpha < 1.0 && rng.next_f32() >= surface_alpha {
                transparent_bounces += 1;
                if transparent_bounces > self.settings.transparent_max_bounces {
                    if camera_ray {
                        alpha = 0.0;
                    }
                    break;
                }
                // Straight through, undeviated and unattenuated: the ray missed
                // the material rather than passing through it.
                origin = info.p - info.ng_facing * self.epsilon;
                continue;
            }

            // --- a shadow catcher, seen by the camera: what is behind it,
            // darkened by the share of its light the scene's shadows take.
            if camera_ray && material.shadow_catcher {
                let surface = self.surface_at(&info, base_color, material);
                let bsdf = self.make_bsdf(&info, surface);
                let shadow_origin = info.p + info.ng_facing * self.epsilon;
                let ratio =
                    self.catcher_ratio(&bsdf, &info, material, -dir, shadow_origin, rng, scratch);
                if self.settings.catcher_reflections {
                    if rng.next_f32() < 0.5 {
                        // Its reflection: scatter off the catcher, twice the
                        // weight for half the samples, the alpha the shadow's
                        // over what the camera would see behind.
                        let behind = self.scene.world.camera_radiance(dir).1;
                        fixed_alpha = Some(1.0 - catcher_scale * ratio * (1.0 - behind));
                        let Some(sample) = bsdf.sample(-dir, rng) else {
                            break;
                        };
                        if sample.pdf <= 0.0 || sample.transmitted {
                            break;
                        }
                        let cos = sample.direction.dot(info.ns).abs();
                        throughput =
                            throughput.mul_componentwise(sample.value * (2.0 * cos / sample.pdf));
                        origin = shadow_origin;
                        dir = sample.direction;
                        prev_specular = sample.specular;
                        prev_bsdf_pdf = sample.pdf;
                        prev_normal = info.ns_facing;
                        prev_point = info.p;
                        if !sample.specular {
                            diffuse_then_delta = sample.diffuse;
                        }
                        camera_ray = false;
                        ray_bit = ray_kind(false, sample.diffuse);
                        prev_membership = material.link_membership;
                        after_diffuse |= sample.diffuse;
                        off_catcher = true;
                        bounce += 1;
                        continue;
                    }
                    throughput = throughput * 2.0;
                }
                catcher_scale *= ratio;
                throughput = throughput * ratio;
                caught = true;
                transparent_bounces += 1;
                if transparent_bounces > self.settings.transparent_max_bounces {
                    alpha = 0.0;
                    break;
                }
                origin = info.p - info.ng_facing * self.epsilon;
                continue;
            }

            // --- emission, weighted against the light sample that could have
            // found this same surface.
            // three.js: vertex colour tints the diffuse colour, not `emissive`
            // — but an unlit surface's emission is its colour, so that is.
            let mut emission = if material.unlit {
                material.emission.mul_componentwise(info.vcolor)
            } else {
                material.emission
            };
            if let Some(map) = &material.emissive_map {
                emission = emission.mul_componentwise(map.sample_rgb(info.uv));
            }
            let caught = photon_caustics && prev_specular && diffuse_then_delta;
            if emission.length_sq() > 0.0
                && links(material.link_receivers, prev_membership)
                && !caught
            {
                let weight = if prev_specular {
                    1.0
                } else {
                    let cos_light = dir.dot(info.face).abs();
                    let light_pdf = emissive_pdf(
                        self.scene,
                        hit.triangle,
                        hit.instance,
                        hit.t,
                        cos_light,
                        prev_point,
                    );
                    power_heuristic(1.0, prev_bsdf_pdf, 1.0, light_pdf)
                };
                self.emit(
                    &mut radiance,
                    throughput.mul_componentwise(up(emission)) * weight,
                    bounce,
                    arrival(bounce, first_lobe),
                    self.tri_group(hit.triangle),
                );
            }

            let mut surface = self.surface_at(&info, base_color, material);
            surface.wavelength = wavelength;
            if flake {
                surface.base_color = material.flake_color;
                surface.metallic = 1.0;
                surface.roughness = material.flake_roughness;
                surface.coat_normal = coat_normal;
            }
            if material.wear[1] > 0.0 || material.wear[8] > 0.0 {
                self.apply_wear(material, &info, smooth_ns, &mut surface, rng);
            }
            if let Some(l) = lanes {
                surface.base_color = up(surface.base_color);
                surface.specular_tint = up(surface.specular_tint);
                surface.sheen_color = up(surface.sheen_color);
                // Dispersion follows the hero wavelength.
                surface.wavelength = l[0];
            }
            if dielectric {
                // Relative to the volume on the other side.
                surface.ior = material.ior / outer_ior.max(1e-3);
            }
            if after_diffuse && self.settings.caustic_roughness > 0.0 {
                surface.roughness = surface.roughness.max(self.settings.caustic_roughness);
                surface.clearcoat_roughness = surface
                    .clearcoat_roughness
                    .max(self.settings.caustic_roughness);
            }
            // A decal may have changed the colour; the subsurface walk and
            // the path's split read it from here.
            let base_color = surface.base_color;

            if features_open {
                if material.unlit {
                    // No BSDF to describe; the surface is its own emission.
                    albedo = albedo + reinhard(emission).mul_componentwise(feature_throughput);
                    normal = normal + info.ns_facing * average(feature_throughput);
                    features_open = false;
                } else {
                    let (weight, diffuse_albedo, deferred) = guide_split(&surface);
                    if weight > 0.0 {
                        albedo =
                            albedo + diffuse_albedo.mul_componentwise(feature_throughput) * weight;
                        normal = normal + info.ns_facing * (weight * average(feature_throughput));
                    }
                    feature_throughput = feature_throughput.mul_componentwise(deferred);
                    if feature_throughput
                        .x
                        .max(feature_throughput.y)
                        .max(feature_throughput.z)
                        < 1e-4
                    {
                        features_open = false;
                    }
                }
            }
            if !depth_recorded {
                // Depth stays the distance to the first *hit*, not to wherever
                // the guides ended up. Its job is to say "this is a different
                // surface from that one", and for a mirror that is the mirror.
                depth = travelled;
                depth_recorded = true;
                // So does the matte: what the camera sees first.
                let m = self
                    .scene
                    .tri_tags
                    .get(hit.triangle as usize)
                    .map_or(0xff, |t| t >> 8);
                matte = (m != 0xff).then_some(m as u8);
                crypto = self
                    .scene
                    .tri_crypto
                    .get(hit.triangle as usize)
                    .and_then(|&c| self.scene.crypto_ids.get(c as usize))
                    .copied();
            }

            // An unlit surface scatters nothing; the path stops at it.
            if material.unlit || bounce >= self.settings.max_bounces {
                break;
            }

            let bsdf = self.make_bsdf(&info, surface);
            let wo = -dir;
            let shadow_origin = info.p + info.ng_facing * self.epsilon;

            // Subsurface scattering: the share of the diffuse light that goes
            // under the surface, walked to where it comes back out.
            let sss_weight = material.subsurface.clamp(0.0, 1.0)
                * (1.0 - surface.metallic)
                * (1.0 - surface.transmission);
            let mut sss_exit: Option<SssExit> = None;

            if photon_caustics
                && !bsdf.is_delta()
                && let Some(map) = self.caustics
            {
                // Caustic light, through the diffuse lobe alone: the path
                // tracer keeps what reaches the glossy one.
                let c = map.estimate(info.p, info.ns_facing, |wi| bsdf.eval_lobes(wo, wi).0[0]);
                if c.length_sq() > 0.0 {
                    let aov = if bounce == 0 {
                        LightAov::DiffuseIndirect
                    } else {
                        lobe_aov(first_lobe, false)
                    };
                    self.emit(
                        &mut radiance,
                        throughput.mul_componentwise(c),
                        bounce,
                        aov,
                        NO_GROUP,
                    );
                }
            }
            if !bsdf.is_delta() {
                let route = if bounce == 0 {
                    Route::ByLobe
                } else {
                    Route::To(lobe_aov(first_lobe, false))
                };
                self.direct_light(
                    &bsdf,
                    &info,
                    wo,
                    shadow_origin,
                    material.link_membership,
                    throughput,
                    bounce,
                    &mut radiance,
                    route,
                    rng,
                    scratch,
                );
                if sss_weight > 0.0
                    && let Some(exit) = self.subsurface_walk(material, &info, base_color, rng)
                {
                    // Light out of the walk is diffuse light: what reaches
                    // the exit point, through a white Lambertian exit.
                    let route = Route::To(if bounce == 0 {
                        LightAov::DiffuseDirect
                    } else {
                        lobe_aov(first_lobe, false)
                    });
                    let exit_tp = throughput.mul_componentwise(exit.weight) * sss_weight;
                    let lambert = Bsdf::new(
                        Surface {
                            base_color: Vector3::ONE,
                            roughness: 1.0,
                            // No specular: index-matched, so nothing reflects.
                            ior: 1.0,
                            specular_tint: Vector3::ZERO,
                            ..Surface::default()
                        },
                        exit.info.ns_facing,
                        exit.info.ng_facing,
                    );
                    self.direct_light(
                        &lambert,
                        &exit.info,
                        exit.info.ns_facing,
                        exit.info.p + exit.info.ng_facing * self.epsilon,
                        material.link_membership,
                        exit_tp,
                        bounce,
                        &mut radiance,
                        route,
                        rng,
                        scratch,
                    );
                    sss_exit = Some(exit);
                }
            }

            // The path goes on from one of the two: through the walk's exit
            // with probability `q`, else off the surface's BSDF — each weighted
            // by one over its chance, so the estimate is unbiased whichever
            // was taken. `q` follows roughly how much light each carries on:
            // what the walk takes of the diffuse, against what the BSDF keeps
            // (the rest of the diffuse, a dielectric's few per cent of
            // specular, metal, glass). A fixed share sent paths off a BSDF
            // with nothing left in it, where they died.
            let q = match sss_exit {
                Some(_) => {
                    let lum = luminance(base_color);
                    let walk = sss_weight * lum;
                    let rest = (1.0 - surface.metallic)
                        * (1.0 - surface.transmission)
                        * ((1.0 - sss_weight) * lum + 0.04)
                        + surface.metallic
                        + surface.transmission;
                    (walk / (walk + rest).max(1e-6)).clamp(0.05, 0.95)
                }
                None => 0.0,
            };
            if let Some(exit) = sss_exit
                && rng.next_f32() < q
            {
                // Out through a diffuse (cosine) exit.
                let n = exit.info.ng_facing;
                let local = cosine_hemisphere(rng.next_f32(), rng.next_f32());
                let out = Onb::new(n).to_world(local);
                let cos = out.dot(n).max(0.0);
                if cos <= 0.0 {
                    break;
                }
                throughput = throughput.mul_componentwise(exit.weight) * (sss_weight / q);
                diffuse_bounces += 1;
                if diffuse_bounces > self.settings.diffuse_max_bounces {
                    break;
                }
                if bounce == 0 {
                    first_lobe = 0;
                }
                medium = None;
                origin = exit.info.p + n * self.epsilon;
                dir = out;
                prev_specular = false;
                prev_bsdf_pdf = cos / std::f32::consts::PI;
                prev_normal = n;
                prev_point = exit.info.p;
                diffuse_then_delta = false;
                camera_ray = false;
                ray_bit = VIS_DIFFUSE;
                prev_membership = material.link_membership;
                after_diffuse = true;
                bounce += 1;
                if bounce > self.settings.min_bounces {
                    let rr = throughput
                        .x
                        .max(throughput.y)
                        .max(throughput.z)
                        .clamp(0.0, 0.95);
                    if rr <= 0.0 || rng.next_f32() >= rr {
                        break;
                    }
                    throughput = throughput * (1.0 / rr);
                }
                continue;
            }
            if q > 0.0 {
                throughput = throughput * (1.0 / (1.0 - q));
            }

            let Some(sample) = bsdf.sample(wo, rng) else {
                break;
            };
            if sample.pdf <= 0.0 {
                break;
            }
            let cos = sample.direction.dot(info.ns).abs();
            if cos <= 0.0 {
                break;
            }
            throughput = throughput.mul_componentwise(sample.value * (cos / sample.pdf));
            if throughput.length_sq() <= 0.0 || !throughput.x.is_finite() {
                break;
            }
            let (count, limit) = if sample.transmitted {
                (
                    &mut transmission_bounces,
                    self.settings.transmission_max_bounces,
                )
            } else if sample.diffuse {
                (&mut diffuse_bounces, self.settings.diffuse_max_bounces)
            } else {
                (&mut glossy_bounces, self.settings.glossy_max_bounces)
            };
            *count += 1;
            if *count > limit {
                break;
            }

            if bounce == 0 {
                first_lobe = if sample.transmitted {
                    2
                } else if sample.diffuse {
                    0
                } else {
                    1
                };
            }
            if sample.transmitted && dielectric {
                if info.front {
                    media.push(info.material);
                } else {
                    media.remove(info.material);
                }
                medium = media
                    .top(&self.scene.materials, None)
                    .and_then(|t| medium_extinction(&self.scene.materials[t as usize], lanes));
            } else if sample.transmitted && sample.diffuse {
                // Translucency: through a thin sheet, into no medium.
            } else if sample.transmitted {
                medium = if info.front {
                    medium_extinction(material, lanes)
                } else {
                    None
                };
            }

            origin = if sample.transmitted {
                info.p - info.ng_facing * self.epsilon
            } else {
                shadow_origin
            };
            dir = sample.direction;
            prev_specular = sample.specular;
            prev_bsdf_pdf = sample.pdf;
            prev_normal = info.ns_facing;
            prev_point = info.p;
            if !sample.specular {
                diffuse_then_delta = sample.diffuse;
            }
            camera_ray = false;
            ray_bit = ray_kind(sample.transmitted, sample.diffuse);
            prev_membership = material.link_membership;
            after_diffuse |= sample.diffuse;
            if sample.wavelength > 0.0 {
                wavelength = sample.wavelength;
            }
            // Spectral: a dispersive refraction bent only the hero
            // wavelength's way, so the other lanes stop here (and the hero
            // carries all three's weight).
            if lanes.is_some()
                && !collapsed
                && sample.specular
                && sample.transmitted
                && material.dispersion > 0.0
                && !material.thin_walled
            {
                throughput = Vector3::new(throughput.x * 3.0, 0.0, 0.0);
                collapsed = true;
            }
            bounce += 1;

            // Russian roulette: rather than truncate every path at the same
            // depth (which darkens the image), kill dim paths at random and
            // scale the survivors up. Unbiased, and it spends the remaining
            // budget on the paths that still carry energy.
            if bounce > self.settings.min_bounces {
                let q = throughput
                    .x
                    .max(throughput.y)
                    .max(throughput.z)
                    .clamp(0.0, 0.95);
                if q <= 0.0 || rng.next_f32() >= q {
                    break;
                }
                throughput = throughput * (1.0 / q);
            }
        }

        if caught {
            // The catcher's shadow over what is behind it: black at
            // `1 - catcher_scale` coverage, laid over that.
            alpha = 1.0 - catcher_scale * (1.0 - alpha);
        }
        if let Some(a) = fixed_alpha {
            alpha = a;
        }

        if self.scene.world.fog_mode > 0 {
            let d = if depth_recorded {
                depth
            } else {
                self.scene.scale() * 4.0
            };
            let (vis, fog) = self.scene.world.fog_at(d);
            let fog = up(fog);
            radiance.total = radiance.total * vis + fog;
            for p in &mut radiance.parts {
                *p = *p * vis;
            }
            radiance.parts[LightAov::Emission.index()] =
                radiance.parts[LightAov::Emission.index()] + fog;
            for g in &mut radiance.groups {
                *g = *g * vis;
            }
        }

        if let Some(l) = lanes {
            // Back to RGB through the matching functions.
            let rgb = |v: Vector3| super::bsdf::lanes_to_rgb(v, l);
            radiance.total = super::bsdf::lanes_to_rgb(radiance.total, l);
            radiance.parts = radiance.parts.map(rgb);
            radiance.groups = radiance.groups.map(rgb);
        }

        PathResult {
            radiance: sanitise(radiance.total),
            light: radiance.parts.map(sanitise),
            groups: radiance.groups.map(sanitise),
            matte,
            crypto,
            alpha,
            albedo: sanitise(albedo),
            normal,
            depth,
        }
    }

    /// Next-event estimation over all three kinds of emitter, for a surface
    /// in the light-linking sets `membership`.
    #[allow(clippy::too_many_arguments)]
    fn direct_light(
        &self,
        bsdf: &Bsdf,
        info: &HitInfo,
        wo: Vector3,
        shadow_origin: Vector3,
        membership: u32,
        throughput: Vector3,
        bounce: u32,
        radiance: &mut Gathered,
        route: Route,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) {
        // The BSDF by lobe when this light is to be split by it, else whole
        // (in the first slot) — less the lobes a light with this visibility
        // does not feed.
        let split = radiance.split && matches!(route, Route::ByLobe);
        let lanes = radiance.lanes;
        let up = |c: Vector3| lanes.map_or(c, |l| super::bsdf::upsample(c, l));
        let lobes = |dir: Vector3, visibility: u8| -> ([Vector3; 3], f32) {
            if visibility & (VIS_DIFFUSE | VIS_GLOSSY | VIS_TRANSMISSION)
                != VIS_DIFFUSE | VIS_GLOSSY | VIS_TRANSMISSION
            {
                let (l, pdf) = bsdf.eval_lobes(wo, dir);
                let k = lobe_mask(visibility);
                let l = [l[0] * k[0], l[1] * k[1], l[2] * k[2]];
                return if split {
                    (l, pdf)
                } else {
                    ([l[0] + l[1] + l[2], Vector3::ZERO, Vector3::ZERO], pdf)
                };
            }
            if split {
                bsdf.eval_lobes(wo, dir)
            } else {
                let (f, pdf) = bsdf.eval(wo, dir);
                ([f, Vector3::ZERO, Vector3::ZERO], pdf)
            }
        };
        let sum = |l: &[Vector3; 3]| l[0] + l[1] + l[2];
        let times = |l: [Vector3; 3], k: Vector3| {
            l.map(|f| throughput.mul_componentwise(f).mul_componentwise(k))
        };
        // A light sample through the surface (rough glass lit from the far
        // side) leaves from that side, or the surface shadows its own light.
        // Which side is the shading normal's call, as it is the BSDF's: the
        // terminator band (below the triangle, above the shading normal) is
        // a reflection, lifted off the facets by the terminator offset.
        let from = |d: Vector3| {
            let side = (shadow_origin - info.p).dot(d);
            let through = side < 0.0
                && (d.dot(info.ns_facing) < 0.0 || self.settings.shadow_terminator <= 0.0);
            if through {
                info.p * 2.0 - shadow_origin
            } else {
                self.terminator_origin(info, d, shadow_origin)
            }
        };

        // --- analytic lights. One is picked uniformly and its contribution
        // scaled by the count, rather than shadow-raying all of them: the cost
        // of direct lighting then does not grow with the number of lights, only
        // its variance does.
        if let Some((idx, pick)) = self.scene.pick_light(info.p, &mut || rng.next_f32()) {
            let light = &self.scene.lights[idx];
            let link = self.light_link(idx);
            if let Some(mut ls) = sample_analytic(light, info.p, rng)
                && links(link.receivers, membership)
            {
                ls.weight = up(ls
                    .weight
                    .mul_componentwise(self.scene.light_tint(idx, info.p)));
                let (f, _) = lobes(ls.direction, link.visibility);
                let cos = ls.direction.dot(info.ns).abs();
                if cos > 0.0 && sum(&f).length_sq() > 0.0 {
                    let vis = self.visibility(
                        from(ls.direction),
                        ls.direction,
                        ls.distance,
                        ShadowQuery::blockers(link.blockers),
                        scratch,
                    );
                    if vis.length_sq() > 0.0 {
                        let k = ls.weight.mul_componentwise(vis) * (cos / pick);
                        let group = self
                            .scene
                            .light_groups
                            .get(idx)
                            .copied()
                            .unwrap_or(NO_GROUP);
                        self.emit_parts(radiance, times(f, k), bounce, route, group);
                    }
                }
            }
        }

        // --- emissive geometry, with MIS against the BSDF.
        if !self.scene.emissive.is_empty()
            && let Some(es) = sample_emissive(self.scene, info.p, rng)
        {
            let link = self.emitter_link(es.triangle);
            let (f, bsdf_pdf) = lobes(es.direction, link.visibility);
            let cos = es.direction.dot(info.ns).abs();
            if cos > 0.0
                && es.pdf > 0.0
                && sum(&f).length_sq() > 0.0
                && links(link.receivers, membership)
            {
                // Stop just short of the emitter so the shadow ray does not
                // hit the very triangle it is aimed at.
                let t_max = es.distance * (1.0 - 1e-3);
                let vis = self.visibility(
                    from(es.direction),
                    es.direction,
                    t_max,
                    ShadowQuery::blockers(link.blockers),
                    scratch,
                );
                if vis.length_sq() > 0.0 {
                    let mis = power_heuristic(1.0, es.pdf, 1.0, bsdf_pdf);
                    let k = up(es.radiance).mul_componentwise(vis) * (cos * mis / es.pdf);
                    self.emit_parts(
                        radiance,
                        times(f, k),
                        bounce,
                        route,
                        self.tri_group(es.triangle),
                    );
                }
            }
        }

        // --- the world, likewise.
        if let Some(ws) = sample_world_at(self.scene, info.p, info.ns_facing, rng) {
            let (f, bsdf_pdf) = lobes(ws.direction, VIS_ALL);
            let cos = ws.direction.dot(info.ns).abs();
            if cos > 0.0 && sum(&f).length_sq() > 0.0 {
                let vis = self.visibility(
                    from(ws.direction),
                    ws.direction,
                    f32::INFINITY,
                    ShadowQuery::ALL,
                    scratch,
                );
                if vis.length_sq() > 0.0 {
                    let mis = power_heuristic(1.0, ws.pdf, 1.0, bsdf_pdf);
                    let k = up(ws.weight).mul_componentwise(vis) * (cos * mis);
                    self.emit_parts(radiance, times(f, k), bounce, route, NO_GROUP);
                }
            }
        }
    }

    /// What a shadow catcher at `info` lets through of the light behind it:
    /// the direct light it receives with the scene in place, over what it
    /// would receive with only catchers there to shadow it — the same light
    /// samples both ways, so the two are correlated and the ratio steady.
    /// 1 where nothing lights it.
    #[allow(clippy::too_many_arguments)]
    fn catcher_ratio(
        &self,
        bsdf: &Bsdf,
        info: &HitInfo,
        material: &RtMaterial,
        wo: Vector3,
        shadow_origin: Vector3,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) -> f32 {
        let membership = material.link_membership;
        let (mut shadowed, mut open) = (0.0f32, 0.0f32);
        let mut add = |this: &Self,
                       contribution: f32,
                       dir: Vector3,
                       t_max: f32,
                       blockers: u8,
                       scratch: &mut Scratch| {
            if contribution <= 0.0 || !contribution.is_finite() {
                return;
            }
            let free = ShadowQuery {
                blockers,
                catchers_only: true,
            };
            let open_vis = luminance(this.visibility(shadow_origin, dir, t_max, free, scratch));
            if open_vis <= 0.0 {
                return;
            }
            let vis = luminance(this.visibility(
                shadow_origin,
                dir,
                t_max,
                ShadowQuery::blockers(blockers),
                scratch,
            ));
            shadowed += contribution * vis;
            open += contribution * open_vis;
        };
        if let Some((idx, pick)) = self.scene.pick_light(info.p, &mut || rng.next_f32()) {
            let light = &self.scene.lights[idx];
            let link = self.light_link(idx);
            if let Some(ls) = sample_analytic(light, info.p, rng)
                && links(link.receivers, membership)
            {
                let (f, _) = bsdf.eval(wo, ls.direction);
                let w = ls
                    .weight
                    .mul_componentwise(self.scene.light_tint(idx, info.p));
                let cos = ls.direction.dot(info.ns).abs();
                add(
                    self,
                    luminance(f.mul_componentwise(w)) * cos / pick,
                    ls.direction,
                    ls.distance,
                    link.blockers,
                    scratch,
                );
            }
        }
        if !self.scene.emissive.is_empty()
            && let Some(es) = sample_emissive(self.scene, info.p, rng)
        {
            let link = self.emitter_link(es.triangle);
            if es.pdf > 0.0 && links(link.receivers, membership) {
                let (f, bsdf_pdf) = bsdf.eval(wo, es.direction);
                let cos = es.direction.dot(info.ns).abs();
                let mis = power_heuristic(1.0, es.pdf, 1.0, bsdf_pdf);
                let c = luminance(f.mul_componentwise(es.radiance)) * cos * mis / es.pdf;
                add(
                    self,
                    c,
                    es.direction,
                    es.distance * (1.0 - 1e-3),
                    link.blockers,
                    scratch,
                );
            }
        }
        if let Some(ws) = sample_world_at(self.scene, info.p, info.ns_facing, rng) {
            let (f, bsdf_pdf) = bsdf.eval(wo, ws.direction);
            let cos = ws.direction.dot(info.ns).abs();
            let mis = power_heuristic(1.0, ws.pdf, 1.0, bsdf_pdf);
            add(
                self,
                luminance(f.mul_componentwise(ws.weight)) * cos * mis,
                ws.direction,
                f32::INFINITY,
                NO_LINK,
                scratch,
            );
        }
        if open > 0.0 {
            (shadowed / open).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// Analytic light `idx`'s linking and visibility.
    fn light_link(&self, idx: usize) -> RtLightLink {
        self.scene.light_links.get(idx).copied().unwrap_or_default()
    }

    /// An emitting triangle's linking and visibility, from its material.
    fn emitter_link(&self, triangle: u32) -> RtLightLink {
        let m = &self.scene.materials[self.scene.shading[triangle as usize].material as usize];
        RtLightLink {
            receivers: m.link_receivers,
            blockers: m.link_blockers,
            visibility: m.visibility,
        }
    }

    /// Next-event estimation from a point in the medium: as
    /// [`Self::direct_light`], with the phase function for the BSDF and no
    /// cosine (a particle has no surface to foreshorten).
    #[allow(clippy::too_many_arguments)]
    fn direct_light_medium(
        &self,
        m: &crate::scene::Medium,
        p: Vector3,
        dir: Vector3,
        throughput: Vector3,
        bounce: u32,
        radiance: &mut Gathered,
        route: Route,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) {
        let lanes = radiance.lanes;
        let up = |c: Vector3| lanes.map_or(c, |l| super::bsdf::upsample(c, l));
        let parts = |k: Vector3| {
            [
                throughput.mul_componentwise(up(k)),
                Vector3::ZERO,
                Vector3::ZERO,
            ]
        };
        if let Some((idx, pick)) = self.scene.pick_light(p, &mut || rng.next_f32()) {
            let light = &self.scene.lights[idx];
            let link = self.light_link(idx);
            if let Some(ls) = sample_analytic(light, p, rng)
                && link.visibility & VIS_DIFFUSE != 0
            {
                let phase = m.phase(dir.dot(ls.direction));
                let vis = self.visibility(
                    p,
                    ls.direction,
                    ls.distance,
                    ShadowQuery::blockers(link.blockers),
                    scratch,
                );
                if phase > 0.0 && vis.length_sq() > 0.0 {
                    let k = ls
                        .weight
                        .mul_componentwise(self.scene.light_tint(idx, p))
                        .mul_componentwise(vis)
                        * (phase / pick);
                    let group = self
                        .scene
                        .light_groups
                        .get(idx)
                        .copied()
                        .unwrap_or(NO_GROUP);
                    self.emit_parts(radiance, parts(k), bounce, route, group);
                }
            }
        }
        if !self.scene.emissive.is_empty()
            && let Some(es) = sample_emissive(self.scene, p, rng)
            && es.pdf > 0.0
        {
            let link = self.emitter_link(es.triangle);
            let phase = if link.visibility & VIS_DIFFUSE != 0 {
                m.phase(dir.dot(es.direction))
            } else {
                0.0
            };
            let vis = self.visibility(
                p,
                es.direction,
                es.distance * (1.0 - 1e-3),
                ShadowQuery::blockers(link.blockers),
                scratch,
            );
            if phase > 0.0 && vis.length_sq() > 0.0 {
                let mis = power_heuristic(1.0, es.pdf, 1.0, phase);
                let k = es.radiance.mul_componentwise(vis) * (phase * mis / es.pdf);
                self.emit_parts(
                    radiance,
                    parts(k),
                    bounce,
                    route,
                    self.tri_group(es.triangle),
                );
            }
        }
        if let Some(ws) = sample_world_at(self.scene, p, dir, rng) {
            let phase = m.phase(dir.dot(ws.direction));
            let vis = self.visibility(p, ws.direction, f32::INFINITY, ShadowQuery::ALL, scratch);
            if phase > 0.0 && vis.length_sq() > 0.0 {
                let mis = power_heuristic(1.0, ws.pdf, 1.0, phase);
                let k = ws.weight.mul_componentwise(vis) * (phase * mis);
                self.emit_parts(radiance, parts(k), bounce, route, NO_GROUP);
            }
        }
    }

    /// A random walk under the surface at `info` (Chiang et al. 2016, as
    /// Cycles's and Arnold's "random walk" subsurface): in through a diffuse
    /// entry, scattering isotropically through a medium whose mean free path
    /// is `subsurface_radius` per channel and whose single-scattering albedo
    /// is inverted from the base colour — so a thick slab reflects about its
    /// base colour in all — until the walk crosses a surface of the same
    /// material again. The colour channel each step's distance is drawn with
    /// is chosen by throughput, and the three densities are combined (one
    /// sample MIS), so a red that goes deep and a blue that does not are
    /// both walked. `None` when the walk was lost: absorbed, too long, or
    /// out through some other material.
    fn subsurface_walk(
        &self,
        material: &super::scene::RtMaterial,
        info: &HitInfo,
        base_color: Vector3,
        rng: &mut Rng,
    ) -> Option<SssExit> {
        let floor = self.epsilon * 4.0;
        let r = material.subsurface_radius;
        let sigma_t = [
            1.0 / r.x.max(floor),
            1.0 / r.y.max(floor),
            1.0 / r.z.max(floor),
        ];
        let albedo = [
            sss_single_scatter_albedo(base_color.x),
            sss_single_scatter_albedo(base_color.y),
            sss_single_scatter_albedo(base_color.z),
        ];
        // In through a diffuse entry, against the side the ray came from.
        let inward = -info.ng_facing;
        let local = cosine_hemisphere(rng.next_f32(), rng.next_f32());
        let mut dir = Onb::new(inward).to_world(local);
        let mut pos = info.p + inward * self.epsilon;
        let mut tp = [1.0f32; 3];

        // 4096 rather than a few hundred: with an albedo near one (a pale base
        // colour) crossing n mean free paths takes about n² steps, so a cap of
        // 256 lost most of the light through anything 20 paths thick and
        // rendered thick translucent objects dark, back-lit worst. Roulette
        // below ends the walks that no longer carry light.
        for step in 0..4096 {
            // The channel to step by, in proportion to throughput times
            // albedo (Chiang et al.): a channel about to be absorbed is
            // worth fewer steps than one still carrying light.
            let h = [tp[0] * albedo[0], tp[1] * albedo[1], tp[2] * albedo[2]];
            let total = h[0] + h[1] + h[2];
            if total.is_nan() || total <= 0.0 || !total.is_finite() {
                return None;
            }
            let w = [h[0] / total, h[1] / total, h[2] / total];
            let u = rng.next_f32();
            let c = if u < w[0] {
                0
            } else if u < w[0] + w[1] {
                1
            } else {
                2
            };
            let t = -(1.0 - rng.next_f32()).max(1e-12).ln() / sigma_t[c];
            let tr = |d: f32| {
                [
                    (-sigma_t[0] * d).exp(),
                    (-sigma_t[1] * d).exp(),
                    (-sigma_t[2] * d).exp(),
                ]
            };
            match self.scene.intersect(pos, dir, self.epsilon, t) {
                Some(hit) => {
                    // Through the boundary before the next scattering: the
                    // chance of that is the transmittance, mixed by channel.
                    let tr = tr(hit.t);
                    let pdf = w[0] * tr[0] + w[1] * tr[1] + w[2] * tr[2];
                    if pdf <= 0.0 {
                        return None;
                    }
                    for k in 0..3 {
                        tp[k] *= tr[k] / pdf;
                    }
                    let exit = self.hit_info(&hit, dir);
                    if exit.material != info.material {
                        return None;
                    }
                    return Some(SssExit {
                        // Shading from the exit side: the outward normal.
                        info: HitInfo {
                            ng_facing: -exit.ng_facing,
                            ns_facing: -exit.ng_facing,
                            ..exit
                        },
                        weight: Vector3::new(tp[0], tp[1], tp[2]),
                    });
                }
                None => {
                    let tr = tr(t);
                    let pdf = w[0] * sigma_t[0] * tr[0]
                        + w[1] * sigma_t[1] * tr[1]
                        + w[2] * sigma_t[2] * tr[2];
                    if pdf <= 0.0 {
                        return None;
                    }
                    for k in 0..3 {
                        tp[k] *= albedo[k] * sigma_t[k] * tr[k] / pdf;
                    }
                    pos = pos + dir * t;
                    dir = uniform_sphere(rng.next_f32(), rng.next_f32());
                }
            }
            // Russian roulette once the walk has gone a while.
            if step >= 8 {
                let q = tp[0].max(tp[1]).max(tp[2]).min(0.99);
                if q <= 0.0 || rng.next_f32() >= q {
                    return None;
                }
                for v in &mut tp {
                    *v /= q;
                }
            }
        }
        None
    }

    /// How much of a shadow ray survives: `1` for clear, `0` for blocked, and
    /// something between when it crossed cutouts.
    fn visibility(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_max: f32,
        query: ShadowQuery,
        scratch: &mut Scratch,
    ) -> Vector3 {
        let surfaces = self.surface_visibility(origin, dir, t_max, query, scratch);
        if surfaces.length_sq() <= 0.0 {
            return surfaces;
        }
        let mut tr = match &self.scene.medium {
            // A participating medium dims every shadow ray by what it crosses.
            Some(m) => m.transmittance(origin, dir, t_max),
            None => 1.0,
        };
        if !self.scene.volumes.is_empty() && tr > 0.0 {
            // Ratio tracking needs random numbers and a shadow ray has no
            // sampler: draw them from the ray itself, so the estimate is
            // still independent of how the render was batched.
            let mut r = super::volumes::RayRng::new(origin, dir, 0);
            let mut rand = || r.next_f32();
            for v in &self.scene.volumes {
                tr *= v.transmittance(origin, dir, t_max, &mut rand);
                if tr <= 0.0 {
                    break;
                }
            }
        }
        surfaces * tr
    }

    /// [`Self::visibility`] through the surfaces alone.
    fn surface_visibility(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_max: f32,
        query: ShadowQuery,
        scratch: &mut Scratch,
    ) -> Vector3 {
        let t_max = if t_max.is_finite() {
            t_max - self.epsilon
        } else {
            f32::INFINITY
        };
        if t_max <= self.epsilon {
            return Vector3::ONE;
        }
        if self.scene.shadows_all_opaque {
            let blocked = if self.scene.shadows_filtered || query.catchers_only {
                self.scene
                    .occluded_where(origin, dir, self.epsilon, t_max, |t| {
                        query.blocks(
                            &self.scene.materials[self.scene.shading[t as usize].material as usize],
                        )
                    })
            } else {
                self.scene.occluded(origin, dir, self.epsilon, t_max)
            };
            return if blocked { Vector3::ZERO } else { Vector3::ONE };
        }

        self.scene
            .intersect_all(origin, dir, self.epsilon, t_max, &mut scratch.hits);
        let mut transmittance = Vector3::ONE;
        let mut layers = 0u32;
        for h in &scratch.hits {
            let sh = &self.scene.shading[h.triangle as usize];
            let m = &self.scene.materials[sh.material as usize];
            if !query.blocks(m) {
                continue;
            }
            // Refractive glass blocks the shadow ray. Letting light through it
            // unbent would be a lie about where the light went; the light that
            // really does get through arrives along BSDF-sampled paths, which
            // is also where the caustic comes from.
            if m.transmission > 0.0 && m.opacity >= 1.0 {
                // A thin wall bends nothing, so straight through is exactly
                // where its light goes: what both faces do not reflect, of the
                // share it transmits, tinted by its colour.
                if m.thin_walled {
                    let r = ((m.ior - 1.0) / (m.ior + 1.0)).powi(2);
                    let through = m.transmission * (1.0 - 2.0 * r / (1.0 + r));
                    transmittance = transmittance.mul_componentwise(m.base_color * through);
                    layers += 1;
                    continue;
                }
                if self.settings.caustic_glass_shadows {
                    transmittance = transmittance.mul_componentwise(Vector3::new(0.12, 0.12, 0.12));
                    layers += 1;
                    continue;
                }
                return Vector3::ZERO;
            }
            let w = 1.0 - h.u - h.v;
            let uv = sh.uvs[0] * w + sh.uvs[1] * h.u + sh.uvs[2] * h.v;
            let mut a = m.opacity;
            if let Some(map) = &m.base_color_map {
                a *= map.sample(uv)[3];
            }
            if m.alpha_test > 0.0 && a < m.alpha_test {
                a = 0.0;
            }
            if a >= 1.0 {
                return Vector3::ZERO;
            }
            transmittance = transmittance * (1.0 - a);
            layers += 1;
            if layers > self.settings.transparent_max_bounces
                || transmittance.x.max(transmittance.y).max(transmittance.z) < 1e-4
            {
                break;
            }
        }
        transmittance
    }

    /// Interpolate everything the shading code needs from a raw BVH hit.
    fn hit_info(&self, hit: &RtHit, dir: Vector3) -> HitInfo {
        if hit.instance == super::curves::CURVE_HIT {
            if let Some(info) = self.curve_info(hit, dir) {
                return info;
            }
        }
        // In world space, whether stored so or hit through an instance.
        let tri = &self.scene.world_triangle(hit.triangle, hit.instance);
        let sh = &self.scene.shading[hit.triangle as usize];
        let w = 1.0 - hit.u - hit.v;
        let p = tri[0] * w + tri[1] * hit.u + tri[2] * hit.v;
        let uv = sh.uvs[0] * w + sh.uvs[1] * hit.u + sh.uvs[2] * hit.v;
        let vcolor = (sh.colors[0] * w + sh.colors[1] * hit.u + sh.colors[2] * hit.v)
            .mul_componentwise(self.scene.instance_color(hit.instance));

        let face_raw = (tri[1] - tri[0]).cross(tri[2] - tri[0]);
        let face = if face_raw.length_sq() > 0.0 {
            face_raw.normalize()
        } else {
            -dir
        };
        let front = dir.dot(face) < 0.0;
        let ng = face;

        let mut ns = self.scene.world_normal(
            sh.normals[0] * w + sh.normals[1] * hit.u + sh.normals[2] * hit.v,
            hit.instance,
        );
        ns = if ns.length_sq() > 1e-12 {
            ns.normalize()
        } else {
            ng
        };
        // A vertex normal that disagrees with its own triangle — an
        // inconsistently wound mesh, or interpolation near a silhouette — is
        // aligned to the triangle rather than to the ray, so that the winding
        // stays the single definition of which side is outside.
        if ns.dot(ng) < 0.0 {
            ns = -ns;
        }

        HitInfo {
            p,
            ng,
            ns,
            ng_facing: if front { ng } else { -ng },
            ns_facing: if front { ns } else { -ns },
            face,
            uv,
            vcolor,
            material: sh.material,
            front,
            triangle: hit.triangle as usize,
            instance: hit.instance,
            bary: (hit.u, hit.v),
        }
    }

    /// A hit on a curve ([`super::curves`]): the point and the way the
    /// surface faces come from the segment's own shape, round all the way
    /// about, and the colour from its two ends.
    fn curve_info(&self, hit: &RtHit, dir: Vector3) -> Option<HitInfo> {
        let (p, n, along) = self.scene.curves.at(hit)?;
        let sh = &self.scene.shading[hit.triangle as usize];
        let front = dir.dot(n) < 0.0;
        let facing = if front { n } else { -n };
        Some(HitInfo {
            p,
            ng: n,
            ns: n,
            ng_facing: facing,
            ns_facing: facing,
            face: n,
            // Along the segment, and about it.
            uv: Vector2::new(along, hit.v),
            vcolor: sh.colors[0] * (1.0 - along) + sh.colors[1] * along,
            material: sh.material,
            front,
            triangle: hit.triangle as usize,
            instance: hit.instance,
            bary: (hit.u, hit.v),
        })
    }

    /// The first surface the camera sees along a ray, with what the data
    /// passes ([`super::DataPass`]) report of it, or `None` for the
    /// background. Surfaces hidden from the camera, and coverage under one
    /// half (an alpha cut-out's holes), are looked through. `ao` is the
    /// ambient-occlusion reach and ray count; `shadow_samples` how many light
    /// samples the shadow ratio averages (0 skips both).
    pub fn first_hit(
        &self,
        origin: Vector3,
        dir: Vector3,
        ao: (f32, u32),
        shadow_samples: u32,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) -> Option<FirstHit> {
        let mut o = origin;
        let mut travelled = 0.0f32;
        for _ in 0..64 {
            let hit = self.scene.intersect(o, dir, self.epsilon, f32::INFINITY)?;
            let mut info = self.hit_info(&hit, dir);
            let material = &self.scene.materials[info.material as usize];
            let step = (info.p - o).length();
            let mut coverage = material.opacity;
            let mut base_color = material.base_color.mul_componentwise(info.vcolor);
            if let Some(map) = &material.base_color_map {
                let c = map.sample(info.uv);
                base_color = base_color.mul_componentwise(Vector3::new(c[0], c[1], c[2]));
                coverage *= c[3];
            }
            if material.visibility & VIS_CAMERA == 0 || coverage < 0.5f32.max(material.alpha_test) {
                travelled += step;
                o = info.p - info.ng_facing * self.epsilon;
                continue;
            }
            if material.bevel > 0.0 {
                let ns = self.bevel_normal(&info, material.bevel, rng);
                info.ns = ns;
                info.ns_facing = if info.front { ns } else { -ns };
            }
            if let Some(map) = &material.normal_map {
                let ns = self.perturb_normal(&info, map, material.normal_scale);
                info.ns = ns;
                info.ns_facing = if info.front { ns } else { -ns };
            }
            let surface = self.surface_at(&info, base_color, material);
            let dielectric = (1.0 - surface.metallic) * (1.0 - surface.transmission);
            let f0 = ((surface.ior - 1.0) / (surface.ior + 1.0)).powi(2);
            let glossy = surface.specular_tint * (f0 * (1.0 - surface.metallic))
                + surface.base_color * surface.metallic;
            let mut emission = material.emission;
            if let Some(map) = &material.emissive_map {
                let c = map.sample(info.uv);
                emission = emission.mul_componentwise(Vector3::new(c[0], c[1], c[2]));
            }
            let shadow_origin = info.p + info.ng_facing * self.epsilon;
            let (reach, rays) = ao;
            let ao = if rays == 0 || reach <= 0.0 {
                1.0
            } else {
                let onb = Onb::new(info.ns_facing);
                let open = (0..rays)
                    .filter(|_| {
                        let (u1, u2) = rng.next_2d();
                        let d = onb.to_world(cosine_hemisphere(u1, u2));
                        d.dot(info.ng_facing) <= 0.0
                            || !self.scene.occluded(shadow_origin, d, self.epsilon, reach)
                    })
                    .count();
                open as f32 / rays as f32
            };
            let shadow = self.shadow_ratio(&info, shadow_origin, shadow_samples, rng, scratch);
            return Some(FirstHit {
                position: info.p,
                normal: info.ns_facing,
                uv: info.uv,
                distance: travelled + step,
                material: info.material,
                pass_index: material.pass_index,
                diffuse_color: surface.base_color
                    * (dielectric * (1.0 - surface.diffuse_transmission.clamp(0.0, 1.0))),
                glossy_color: glossy,
                transmission_color: surface.base_color
                    * ((1.0 - surface.metallic) * surface.transmission)
                    + surface.diffuse_transmission_color
                        * (dielectric * surface.diffuse_transmission.clamp(0.0, 1.0)),
                emission,
                roughness: surface.roughness,
                metallic: surface.metallic,
                ao,
                shadow,
            });
        }
        None
    }

    /// Cycles's shadow pass at a hit: the direct light it gets over what it
    /// would get with nothing in the way, each light weighted by what it
    /// delivers (by luminance, at the shading normal's cosine). 1 where no
    /// light reaches at all.
    fn shadow_ratio(
        &self,
        info: &HitInfo,
        shadow_origin: Vector3,
        samples: u32,
        rng: &mut Rng,
        scratch: &mut Scratch,
    ) -> f32 {
        let (mut lit, mut open) = (0.0f32, 0.0f32);
        for _ in 0..samples {
            for (idx, light) in self.scene.lights.iter().enumerate() {
                let link = self.light_link(idx);
                if let Some(ls) = sample_analytic(light, info.p, rng) {
                    let w = luminance(
                        ls.weight
                            .mul_componentwise(self.scene.light_tint(idx, info.p)),
                    ) * ls.direction.dot(info.ns_facing).max(0.0);
                    if w <= 0.0 {
                        continue;
                    }
                    open += w;
                    let from = self.terminator_origin(info, ls.direction, shadow_origin);
                    lit += w * luminance(self.visibility(
                        from,
                        ls.direction,
                        ls.distance,
                        ShadowQuery::blockers(link.blockers),
                        scratch,
                    ));
                }
            }
            if let Some(es) = sample_emissive(self.scene, info.p, rng) {
                let w = luminance(es.radiance) * es.direction.dot(info.ns_facing).max(0.0)
                    / es.pdf.max(1e-12);
                if w > 0.0 && w.is_finite() {
                    open += w;
                    let from = self.terminator_origin(info, es.direction, shadow_origin);
                    lit += w * luminance(self.visibility(
                        from,
                        es.direction,
                        es.distance * (1.0 - 1e-3),
                        ShadowQuery::ALL,
                        scratch,
                    ));
                }
            }
        }
        if open <= 0.0 {
            1.0
        } else {
            (lit / open).clamp(0.0, 1.0)
        }
    }

    /// Where a shadow ray along `wi` leaves from: `origin`, lifted towards
    /// the smooth surface the vertex normals describe when the ray leaves
    /// near grazing (Hanika 2021; Cycles's shadow-terminator geometry
    /// offset). Each vertex's tangent plane lifts the point to its side; the
    /// barycentric blend of those lifts is the offset.
    fn terminator_origin(&self, info: &HitInfo, wi: Vector3, origin: Vector3) -> Vector3 {
        let cutoff = self.settings.shadow_terminator;
        if cutoff <= 0.0 {
            return origin;
        }
        // Lit by the shading normal; the triangle may face away (the band
        // the BSDF lets through for this).
        let nl = info.ns_facing.dot(wi);
        let ngl = info.ng_facing.dot(wi);
        if nl <= 0.0 {
            return origin;
        }
        let amount = (2.0 - (nl + ngl) / cutoff).clamp(0.0, 1.0);
        if amount <= 0.0 {
            return origin;
        }
        if info.instance == super::curves::CURVE_HIT {
            // A curve's normals are its own: there is nothing to lift over.
            return origin;
        }
        let tri = self
            .scene
            .world_triangle(info.triangle as u32, info.instance);
        let sh = &self.scene.shading[info.triangle];
        let (u, v) = info.bary;
        let b = [1.0 - u - v, u, v];
        let mut lift = Vector3::ZERO;
        for k in 0..3 {
            let mut n = self.scene.world_normal(sh.normals[k], info.instance);
            if n.length_sq() < 1e-12 {
                return origin;
            }
            n = n.normalize();
            if n.dot(info.ng_facing) < 0.0 {
                n = -n;
            }
            let d = (info.p - tri[k]).dot(n).min(0.0);
            lift = lift - n * (d * b[k]);
        }
        origin + lift * amount
    }

    /// Sample the material's maps and bind the result to the shading frame.
    /// The textured surface parameters at a hit.
    ///
    /// Separate from [`Self::make_bsdf`] because the denoiser's guide passes
    /// need the same roughness and metalness the BSDF gets — deciding whether a
    /// surface is "describable" or a mirror to see through is exactly a
    /// question about those numbers.
    fn surface_at(
        &self,
        info: &HitInfo,
        base_color: Vector3,
        material: &super::scene::RtMaterial,
    ) -> Surface {
        // three.js reads roughness from green and metalness from blue, so one
        // packed ORM texture serves both. Matching that is what lets a glTF
        // model render the same in both renderers.
        let mut roughness = material.roughness;
        if let Some(map) = &material.roughness_map {
            roughness *= map.sample(info.uv)[1];
        }
        let mut metallic = material.metallic;
        if let Some(map) = &material.metallic_map {
            metallic *= map.sample(info.uv)[2];
        }

        let mut iridescence_thickness = material.iridescence_thickness;
        if let Some(map) = &material.iridescence_thickness_map {
            iridescence_thickness *= map.sample(info.uv)[1];
        }

        let mut surface = Surface {
            base_color,
            roughness: roughness.clamp(0.0, 1.0),
            metallic: metallic.clamp(0.0, 1.0),
            transmission: material.transmission,
            ior: material.ior,
            clearcoat: material.clearcoat,
            clearcoat_roughness: material.clearcoat_roughness,
            clearcoat_tint: material.clearcoat_tint,
            diffuse_transmission: material.diffuse_transmission
                * material
                    .diffuse_transmission_map
                    .as_ref()
                    .map_or(1.0, |t| t.sample(info.uv)[3]),
            diffuse_transmission_color: material.diffuse_transmission_color.mul_componentwise(
                material
                    .diffuse_transmission_color_map
                    .as_ref()
                    .map_or(Vector3::ONE, |t| t.sample_rgb(info.uv)),
            ),
            specular_tint: material.specular_tint,
            anisotropy: material.anisotropy,
            anisotropy_rotation: material.anisotropy_rotation,
            sheen: material.sheen,
            sheen_color: material.sheen_color,
            sheen_roughness: material.sheen_roughness,
            iridescence: material.iridescence,
            iridescence_ior: material.iridescence_ior,
            iridescence_thickness,
            dispersion: material.dispersion,
            thin_walled: material.thin_walled,
            subsurface: material.subsurface,
            subsurface_radius: material.subsurface_radius,
            coat_normal: None,
            wavelength: 0.0,
        };
        self.apply_decals(material, info, &mut surface);
        surface
    }

    /// Lay `material`'s decals over `surface` at `info`, in order: each one's
    /// colour, roughness and metalness over what is under it by its
    /// coverage, and the surface opaque where it covers.
    fn apply_decals(
        &self,
        material: &super::scene::RtMaterial,
        info: &HitInfo,
        surface: &mut Surface,
    ) {
        let (first, count) = material.decals;
        if count == 0 {
            return;
        }
        for d in &self.scene.decals[first as usize..(first + count) as usize] {
            if let Some((color, a)) = d.at(info.p, info.ns) {
                let lerp = |x: f32, y: f32| x + (y - x) * a;
                surface.base_color = surface.base_color + (color - surface.base_color) * a;
                surface.roughness = lerp(surface.roughness, d.roughness);
                surface.metallic = lerp(surface.metallic, d.metallic);
                surface.transmission *= 1.0 - a;
                surface.subsurface *= 1.0 - a;
                surface.diffuse_transmission *= 1.0 - a;
            }
        }
    }

    /// The shading normal at `info` rounded over `radius`, as Cycles's Bevel
    /// node rounds it: probe rays through a disc about the point, along the
    /// normal and along each tangent — those find the faces past an edge —
    /// each kept if it lands on the same surface (material and instance)
    /// within the radius, its normal weighted by how near it lands. The
    /// point's own normal counts once, so a lone face stays as it is.
    fn bevel_normal(&self, info: &HitInfo, radius: f32, rng: &mut Rng) -> Vector3 {
        let onb = Onb::new(info.ns);
        let axes = [onb.n, onb.t, onb.b];
        // The probes alone decide, as Cycles's do: near an edge about as many
        // land on the face past it as on this one, and the normal turns half
        // way; a radius out, none do.
        let mut sum = Vector3::ZERO;
        for s in 0..BEVEL_SAMPLES {
            let k = s % 3;
            let (axis, u, v) = (axes[k], axes[(k + 1) % 3], axes[(k + 2) % 3]);
            let (u1, u2) = (rng.next_f32(), rng.next_f32());
            let r = radius * u1.sqrt();
            let phi = std::f32::consts::TAU * u2;
            let origin = info.p + (u * phi.cos() + v * phi.sin()) * r + axis * radius;
            let Some(hit) = self.scene.intersect(origin, -axis, 0.0, 2.0 * radius) else {
                continue;
            };
            if self.scene.shading[hit.triangle as usize].material != info.material
                || hit.instance != info.instance
            {
                continue;
            }
            let h = self.hit_info(&hit, -axis);
            let d2 = (h.p - info.p).length_sq() / (radius * radius);
            if d2 < 1.0 {
                sum = sum + h.ns * (1.0 - d2);
            }
        }
        if sum.length_sq() <= 0.0 {
            return info.ns;
        }
        let n = sum.normalize();
        if n.dot(info.ng) > 0.05 {
            n
        } else {
            info.ns
        }
    }

    /// Wear by shape ([`crate::core::Wear`]): an edge mask from how far the
    /// rounded normal turns from the surface's, a cavity mask from short
    /// occlusion rays, each broken up by noise, mixing the surface towards
    /// the edge's and the dirt's materials. Cavity first, edge over it.
    fn apply_wear(
        &self,
        material: &super::scene::RtMaterial,
        info: &HitInfo,
        ns: Vector3,
        surface: &mut Surface,
        rng: &mut Rng,
    ) {
        let w = &material.wear;
        let noise = super::scene::wear_noise(info.p, w[13]);
        let at = HitInfo {
            ns,
            ns_facing: if info.front { ns } else { -ns },
            ..*info
        };
        if w[8] > 0.0 && w[7] > 0.0 {
            let n = at.ns_facing;
            let onb = Onb::new(n);
            let mut hits = 0;
            for _ in 0..WEAR_AO_RAYS {
                let d = onb.to_world(cosine_hemisphere(rng.next_f32(), rng.next_f32()));
                // Only what casts shadows encloses: not an area light's face.
                let blocks = |t: u32| {
                    self.scene.materials[self.scene.shading[t as usize].material as usize]
                        .visibility
                        & VIS_SHADOW
                        != 0
                };
                if self.scene.occluded_where(
                    info.p + info.ng_facing * self.epsilon,
                    d,
                    self.epsilon,
                    w[7],
                    blocks,
                ) {
                    hits += 1;
                }
            }
            let occlusion = hits as f32 / WEAR_AO_RAYS as f32;
            let k = (occlusion * 2.0 * w[8] * (0.4 + noise * 1.2)).clamp(0.0, 1.0);
            let dirt = Vector3::new(w[9], w[10], w[11]);
            surface.base_color = surface.base_color + (dirt - surface.base_color) * k;
            surface.roughness += (w[12] - surface.roughness) * k;
            surface.metallic *= 1.0 - k;
            surface.clearcoat *= 1.0 - k;
        }
        if w[1] > 0.0 && w[0] > 0.0 {
            let rounded = self.bevel_normal(&at, w[0], rng);
            let turn = 1.0 - rounded.dot(ns).clamp(-1.0, 1.0);
            // About 20° of turn is a fully worn edge.
            let k = ((turn / 0.06) * w[1] * (0.3 + noise * 1.4) - 0.2).clamp(0.0, 1.0);
            let bare = Vector3::new(w[2], w[3], w[4]);
            surface.base_color = surface.base_color + (bare - surface.base_color) * k;
            surface.metallic += (w[5] - surface.metallic) * k;
            surface.roughness += (w[6] - surface.roughness) * k;
            surface.clearcoat *= 1.0 - k;
        }
    }

    /// Bind a surface to its shading frame. `info.ns` is already normal-mapped
    /// by the time this runs.
    fn make_bsdf(&self, info: &HitInfo, surface: Surface) -> Bsdf<'a> {
        let bsdf = Bsdf::new(surface, info.ns, info.ng)
            .with_terminator(self.settings.shadow_terminator > 0.0);
        let material = &self.scene.materials[info.material as usize];
        match self
            .scene
            .measured
            .get((material.measured as usize).wrapping_sub(1))
        {
            Some(table) => bsdf.with_measured(table),
            None => bsdf,
        }
    }

    /// Apply a tangent-space normal map.
    ///
    /// The tangent frame is derived from the triangle's own UV gradient rather
    /// than from a stored `tangent` attribute, so a normal map works on any
    /// geometry with UVs — including one built by a `*Geometry` constructor,
    /// which does not compute tangents.
    fn perturb_normal(
        &self,
        info: &HitInfo,
        map: &crate::textures::CpuTexture,
        scale: Vector2,
    ) -> Vector3 {
        let idx = info.triangle;
        let tri = &self.scene.world_triangle(idx as u32, info.instance);
        let sh = &self.scene.shading[idx];
        let duv1 = sh.uvs[1] - sh.uvs[0];
        let duv2 = sh.uvs[2] - sh.uvs[0];
        let det = duv1.x * duv2.y - duv2.x * duv1.y;
        if det.abs() < 1e-12 {
            return info.ns;
        }
        let e1 = tri[1] - tri[0];
        let e2 = tri[2] - tri[0];
        let r = 1.0 / det;
        let mut t = (e1 * duv2.y - e2 * duv1.y) * r;
        // Gram-Schmidt against the shading normal, so the frame stays
        // orthonormal after interpolation has tilted it.
        t = t - info.ns * info.ns.dot(t);
        if t.length_sq() < 1e-16 {
            return info.ns;
        }
        let t = t.normalize();
        let b = info.ns.cross(t);
        let s = map.sample(info.uv);
        let n = Vector3::new(
            (s[0] * 2.0 - 1.0) * scale.x,
            (s[1] * 2.0 - 1.0) * scale.y,
            s[2] * 2.0 - 1.0,
        );
        let world = t * n.x + b * n.y + info.ns * n.z;
        if world.length_sq() < 1e-16 {
            info.ns
        } else {
            world.normalize()
        }
    }

    /// Add a contribution, clamped according to how far along the path it is.
    #[inline]
    fn emit(&self, radiance: &mut Gathered, value: Vector3, bounce: u32, aov: LightAov, group: u8) {
        self.emit_parts(
            radiance,
            [value, Vector3::ZERO, Vector3::ZERO],
            bounce,
            Route::To(aov),
            group,
        );
    }

    /// The light group of an emitting triangle, `NO_GROUP` for none.
    fn tri_group(&self, triangle: u32) -> u8 {
        self.scene
            .tri_tags
            .get(triangle as usize)
            .map_or(NO_GROUP, |t| (t & 0xff) as u8)
    }

    /// Add one contribution, given in up to three parts (`Route::ByLobe`'s
    /// lobes; otherwise they are summed). The firefly clamp is on the whole —
    /// it is one contribution — and the parts are scaled with it, so the AOVs
    /// still sum to the beauty pass.
    fn emit_parts(
        &self,
        radiance: &mut Gathered,
        parts: [Vector3; 3],
        bounce: u32,
        route: Route,
        group: u8,
    ) {
        let value = parts[0] + parts[1] + parts[2];
        let limit = if bounce == 0 {
            self.settings.clamp_direct
        } else {
            self.settings.clamp_indirect
        };
        let m = value.x.max(value.y).max(value.z);
        let k = if limit > 0.0 && m > limit {
            limit / m
        } else {
            1.0
        };
        let v = value * k;
        if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
            return;
        }
        radiance.total = radiance.total + v;
        if let Some(g) = radiance.groups.get_mut(group as usize) {
            *g = *g + v;
        }
        if radiance.split {
            match route {
                Route::To(aov) => {
                    let p = &mut radiance.parts[aov.index()];
                    *p = *p + v;
                }
                Route::ByLobe => {
                    for (lobe, part) in parts.into_iter().enumerate() {
                        let p = &mut radiance.parts[lobe_aov(lobe, true).index()];
                        *p = *p + part * k;
                    }
                }
            }
        }
    }
}

/// The offset a secondary ray starts at, in world units.
///
/// Relative to the scene's own size, not absolute: a model measured in metres
/// and the same model measured in millimetres need the same *fraction* of their
/// extent, and a fixed value is simultaneously too small for one and too large
/// for the other. Clamping the scale up to 1 — which this used to do — meant a
/// centimetre-scale scene got an offset a hundredth of its own diameter, enough
/// to push shadow rays clean through thin geometry.
///
/// The floor is there only so a degenerate scene cannot produce a zero offset.
pub(crate) fn ray_epsilon(scene: &RaytraceScene, settings: &RaytraceSettings) -> f32 {
    (settings.ray_epsilon * scene.scale()).max(1e-9)
}

/// How much of the denoiser's guide a surface writes, what it writes, and what
/// it defers to whatever it reflects or transmits.
///
/// Returns `(weight, diffuse_albedo, deferred_tint)`. A rough surface writes
/// everything and defers nothing; a mirror or clear glass writes nothing and
/// defers its own tint, so the guide is taken from what it shows instead. The
/// thresholds are Cycles': a lobe stops counting as specular once its roughness
/// passes about 0.15, and a surface writes in proportion to how much of its
/// response is diffuse-like.
fn guide_split(s: &Surface) -> (f32, Vector3, Vector3) {
    let rough = smoothstep(0.0, 0.15, s.roughness.clamp(0.0, 1.0));
    let metallic = s.metallic.clamp(0.0, 1.0);
    let transmission = s.transmission.clamp(0.0, 1.0);

    let w_diffuse = (1.0 - metallic) * (1.0 - transmission);
    let w_sharp = metallic + (1.0 - metallic) * transmission;
    let total = (w_diffuse + w_sharp).max(1e-6);

    // The share of the response that is rough enough to be worth describing.
    let describable = (w_diffuse + w_sharp * rough) / total;
    let weight = smoothstep(0.0, 0.5, describable);
    let diffuse_albedo = s.base_color * describable;
    let deferred = s.base_color * ((w_sharp / total) * (1.0 - weight));
    (weight, diffuse_albedo, deferred)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn average(v: Vector3) -> f32 {
    (v.x + v.y + v.z) / 3.0
}

/// Compress an unbounded radiance into `[0, 1)`, preserving order.
///
/// The albedo guide is a reflectance-like quantity, and a denoiser compares
/// guide values to decide whether two pixels show the same thing. Feeding it an
/// HDRI's sun at 12000 makes every neighbour look infinitely different and the
/// filter does nothing at all in the sky.
fn reinhard(v: Vector3) -> Vector3 {
    Vector3::new(
        v.x / (1.0 + v.x.max(0.0)),
        v.y / (1.0 + v.y.max(0.0)),
        v.z / (1.0 + v.z.max(0.0)),
    )
}

/// Extinction coefficient from a material's attenuation colour and distance:
/// `σ = -ln(colour) / distance`, so that a ray travelling exactly `distance`
/// through the medium is attenuated to exactly `colour`.
fn medium_extinction(
    material: &super::scene::RtMaterial,
    lanes: Option<[f32; 3]>,
) -> Option<Vector3> {
    if material.attenuation_distance <= 0.0 {
        return None;
    }
    let c = lanes.map_or(material.attenuation_color, |l| {
        super::bsdf::upsample(material.attenuation_color, l)
    });
    let f = |v: f32| -v.clamp(1e-4, 1.0).ln() / material.attenuation_distance;
    let sigma = Vector3::new(f(c.x), f(c.y), f(c.z));
    (sigma.length_sq() > 0.0).then_some(sigma)
}

fn exp3(v: Vector3) -> Vector3 {
    Vector3::new(v.x.exp(), v.y.exp(), v.z.exp())
}

/// Replace non-finite components with zero. A single NaN in a film is
/// permanent — it propagates through the mean, the denoiser and the tone map —
/// so it is stopped at the one place it can enter.
fn sanitise(v: Vector3) -> Vector3 {
    Vector3::new(
        if v.x.is_finite() { v.x.max(0.0) } else { 0.0 },
        if v.y.is_finite() { v.y.max(0.0) } else { 0.0 },
        if v.z.is_finite() { v.z.max(0.0) } else { 0.0 },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;
    use crate::geometries::BoxGeometry;
    use crate::materials::{Material, StandardMaterial};
    use crate::math::Color;
    use crate::raytrace::settings::RaytraceSettings;
    use crate::scene::Scene;

    fn box_scene(size: f32) -> Scene {
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(size, size, size),
            Material::Standard(StandardMaterial::new(Color::WHITE)),
        )));
        scene
    }

    /// The ray offset has to track the scene's size in *both* directions. A
    /// fixed floor of 1 world unit made a centimetre-scale model use an offset
    /// a hundredth of its own diameter.
    #[test]
    fn ray_epsilon_scales_with_the_scene() {
        let settings = RaytraceSettings::default();
        for size in [0.001f32, 0.05, 1.0, 100.0, 10_000.0] {
            let mut scene = box_scene(size);
            let rt = RaytraceScene::build(&mut scene, &settings);
            let eps = Integrator::new(&rt, &settings).epsilon();
            let scale = rt.scale();
            assert!(eps > 0.0, "size {size}: epsilon collapsed to {eps}");
            assert!(
                eps < scale * 1e-3,
                "size {size}: epsilon {eps} is {:.4}% of a scene {scale} across",
                100.0 * eps / scale
            );
        }
    }

    #[test]
    fn an_empty_scene_still_has_a_usable_epsilon() {
        let settings = RaytraceSettings::default();
        let mut scene = Scene::new();
        let rt = RaytraceScene::build(&mut scene, &settings);
        assert!(Integrator::new(&rt, &settings).epsilon() > 0.0);
    }
}

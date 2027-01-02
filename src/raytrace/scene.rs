//! The tracer's view of a [`Scene`]: a flat, world-space, backend-agnostic
//! intermediate form.
//!
//! Nothing downstream of here knows about [`Object3D`](crate::core::Object3D),
//! the arena, or `Arc<Material>`. A triangle is three world-space points plus
//! an index into a material table; a light is a small enum; a texture is a
//! decoded byte buffer. That is the boundary a GPU backend needs — the same
//! [`RaytraceScene`] can be packed into storage buffers without walking the
//! scene graph in a shader — and it is also what makes the integrator testable
//! without a `Scene` at all.
//!
//! The conversion is lossy in one direction on purpose. three.js has fourteen
//! material types, most of which describe a *shading trick* rather than a
//! surface: `MeshNormalMaterial` paints the normal, `MeshToonMaterial` quantises
//! a ramp, `MeshMatcapMaterial` looks up a lit sphere. A path tracer has no
//! place to put those, so each is mapped to the closest physical surface and
//! the choice is recorded in [`crate::raytrace::scene::BuildReport::approximated`].

use std::collections::HashMap;
use std::sync::Arc;

use crate::core::{Layers, ObjectKind};
use crate::lights::Light;
use crate::materials::Material;
use crate::math::{Color, Matrix3, Matrix4, Vector2, Vector3};
use crate::scene::Scene;
use crate::textures::CubeTexture;

use super::bvh::{RtBvh, RtHit, NO_INSTANCE};
use super::distribution::EnvDistribution;
use super::primitives::{
    line_segment_quads, line_width_for, point_radius_for, point_spheres, sprite_quads,
};
use super::sampler::{cosine_hemisphere, Onb};
use super::settings::{BackgroundMode, RaytraceSettings};
use crate::textures::{CpuTexture, TextureCache};

/// A surface, reduced to the parameters a principled BSDF actually integrates.
#[derive(Debug, Clone)]
pub struct RtMaterial {
    /// Diffuse/metal base colour, linear.
    pub base_color: Vector3,
    pub base_color_map: Option<Arc<CpuTexture>>,
    /// Coverage. Below 1 the surface is partly *not there* — a ray passes
    /// straight through with probability `1 - opacity`, which is how a cutout
    /// leaf casts a leaf-shaped shadow rather than a rectangular one.
    pub opacity: f32,
    /// Alpha below this is treated as a hole outright, matching three.js's
    /// `alphaTest`. 0 disables.
    pub alpha_test: f32,
    pub roughness: f32,
    pub roughness_map: Option<Arc<CpuTexture>>,
    pub metallic: f32,
    pub metallic_map: Option<Arc<CpuTexture>>,
    /// Emitted radiance, already multiplied by `emissiveIntensity`.
    pub emission: Vector3,
    pub emissive_map: Option<Arc<CpuTexture>>,
    pub normal_map: Option<Arc<CpuTexture>>,
    pub normal_scale: Vector2,
    /// Fraction of the non-metallic response that refracts rather than
    /// scattering diffusely.
    pub transmission: f32,
    pub ior: f32,
    /// Beer–Lambert tint of the medium behind a transmissive surface.
    pub attenuation_color: Vector3,
    /// Distance over which `attenuation_color` is reached. 0 disables
    /// absorption, leaving clear glass.
    pub attenuation_distance: f32,
    pub clearcoat: f32,
    pub clearcoat_roughness: f32,
    /// The coat's colour: what passes through it is absorbed by
    /// `tint^(1/cos)` each way. White is clear.
    pub clearcoat_tint: Vector3,
    /// The share of the diffuse lobe transmitted through to the far side —
    /// translucency — and its colour.
    pub diffuse_transmission: f32,
    pub diffuse_transmission_color: Vector3,
    /// Their maps: alpha scales the share, RGB the colour.
    pub diffuse_transmission_map: Option<Arc<CpuTexture>>,
    pub diffuse_transmission_color_map: Option<Arc<CpuTexture>>,
    /// Dielectric F0 tint. Physical dielectrics are colourless at normal
    /// incidence; this exists to carry `MeshPhongMaterial::specular`.
    pub specular_tint: Vector3,
    /// -1..1. Stretches the specular lobe along the surface tangent.
    pub anisotropy: f32,
    /// Rotation of the anisotropy direction within the tangent plane, radians.
    pub anisotropy_rotation: f32,
    /// Charlie sheen lobe strength (fabric grazing highlight).
    pub sheen: f32,
    pub sheen_color: Vector3,
    pub sheen_roughness: f32,
    pub iridescence: f32,
    pub iridescence_ior: f32,
    /// Thin-film thickness in nanometres.
    pub iridescence_thickness: f32,
    pub iridescence_thickness_map: Option<Arc<CpuTexture>>,
    /// Chromatic dispersion for transmission, as three.js's `dispersion`: the
    /// red and blue iors sit `(ior - 1) * 0.025 * dispersion` either side of
    /// `ior`.
    pub dispersion: f32,
    /// three.js's thin-walled glass (`transmission` with `thickness` 0): a
    /// wall with no inside, so transmitted light leaves the way it came.
    pub thin_walled: bool,
    /// The share of the diffuse light walked under the surface
    /// ([`PhysicalMaterial::subsurface`](crate::materials::PhysicalMaterial::subsurface)).
    pub subsurface: f32,
    /// Mean free path per channel, world units.
    pub subsurface_radius: Vector3,
    pub displacement_map: Option<Arc<CpuTexture>>,
    pub displacement_scale: f32,
    pub displacement_bias: f32,
    /// The surface emits exactly `emission` and scatters nothing — the tracer's
    /// reading of `MeshBasicMaterial` and friends. It looks like its own colour
    /// from every angle, which is what "unlit" means, and it lights the scene,
    /// which is what a surface of that colour would do.
    pub unlit: bool,
    /// Which rays see the surface ([`crate::core::RayVisibility::bits`]:
    /// camera, diffuse, glossy, transmission, shadow from bit 0). A ray
    /// that does not see it passes through. All five by default.
    pub visibility: u8,
    /// A shadow catcher ([`crate::core::PathTraceOptions::shadow_catcher`]).
    pub shadow_catcher: bool,
    /// A holdout ([`crate::core::PathTraceOptions::holdout`]).
    pub holdout: bool,
    /// The light-linking sets the surface belongs to, a bit each: whether
    /// an emitter whose `link_receivers` (or a light whose
    /// [`RtLightLink::receivers`]) is set `k` lights it, and whether it
    /// shadows one whose blockers are.
    pub link_membership: u32,
    /// As an emitter: the set it lights only, [`NO_LINK`] for everything.
    pub link_receivers: u8,
    /// As an emitter: the set that alone shadows it, [`NO_LINK`] for
    /// everything.
    pub link_blockers: u8,
    /// An area light's face ([`crate::lights::RectAreaLight`]), as Cycles
    /// has one: it emits from its front (by winding) only, falling off by
    /// `spread`, and is otherwise not there — every ray passes through it
    /// and it casts no shadow.
    pub area_light: bool,
    /// An area light's spread, radians ([`crate::lights::RectAreaLight::spread`]).
    pub spread: f32,
    /// The decals laid over the surface: `decals.0..decals.0 + decals.1` of
    /// [`RaytraceScene::decals`].
    pub decals: (u32, u32),
    /// Nested-dielectric priority ([`crate::core::PathTraceOptions::priority`]).
    pub priority: u8,
    /// Shading-bevel radius ([`crate::core::PathTraceOptions::bevel`]), 0 off.
    pub bevel: f32,
    /// Flakes under the coat ([`crate::core::Flakes`]): colour, size,
    /// coverage (0 off), spread and roughness.
    pub flake_color: Vector3,
    pub flake_size: f32,
    pub flake_coverage: f32,
    pub flake_spread: f32,
    pub flake_roughness: f32,
    /// A measured table: its place in [`RaytraceScene::measured`] plus one,
    /// 0 for none.
    pub measured: u32,
    /// The object's pass index ([`crate::core::PathTraceOptions::pass_index`]).
    pub pass_index: u32,
    /// Wear by shape ([`crate::core::Wear`]), as its 15 numbers in order:
    /// edge radius, amount, colour, metalness, roughness; cavity radius,
    /// amount, colour, roughness; noise scale. Amounts 0: none.
    pub wear: [f32; 15],
}

/// The noise breaking wear up: smooth value noise in world space, of
/// feature `scale`, 0..1 — the same lattice hash on the GPU (`wear_noise`).
pub fn wear_noise(p: Vector3, scale: f32) -> f32 {
    let q = p * (1.0 / scale.max(1e-7));
    let c = [q.x.floor(), q.y.floor(), q.z.floor()];
    let f = [q.x - c[0], q.y - c[1], q.z - c[2]];
    let s = f.map(|t| t * t * (3.0 - 2.0 * t));
    let corner = |dx: i32, dy: i32, dz: i32| {
        let (x, y, z) = (c[0] as i32 + dx, c[1] as i32 + dy, c[2] as i32 + dz);
        let mut h = (x as u32).wrapping_mul(0x8da6_b343)
            ^ (y as u32).wrapping_mul(0xd816_3841)
            ^ (z as u32).wrapping_mul(0xcb1a_b31f);
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb_352d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x846c_a68b);
        h ^= h >> 16;
        (h >> 8) as f32 / (1u32 << 24) as f32
    };
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), s[0]);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), s[0]);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), s[0]);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), s[0]);
    lerp(lerp(x00, x10, s[1]), lerp(x01, x11, s[1]), s[2])
}

/// Whether a flake is in the cell `size` wide round world point `p`, and how
/// it tilts: `(present, a, b)` with `a`, `b` in −1..1 along the surface's
/// tangents. An integer hash of the cell, the same on the GPU
/// (`flake_at`), so both backends put the same flakes in the same places.
pub fn flake_at(p: Vector3, size: f32, coverage: f32) -> Option<(f32, f32)> {
    let s = size.max(1e-7);
    let c = [
        (p.x / s).floor() as i32,
        (p.y / s).floor() as i32,
        (p.z / s).floor() as i32,
    ];
    let mut h = (c[0] as u32).wrapping_mul(0x8da6_b343)
        ^ (c[1] as u32).wrapping_mul(0xd816_3841)
        ^ (c[2] as u32).wrapping_mul(0xcb1a_b31f);
    let mut next = || {
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb_352d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x846c_a68b);
        h ^= h >> 16;
        (h >> 8) as f32 / (1u32 << 24) as f32
    };
    if next() >= coverage {
        return None;
    }
    Some((next() * 2.0 - 1.0, next() * 2.0 - 1.0))
}

impl Default for RtMaterial {
    fn default() -> Self {
        Self {
            base_color: Vector3::new(1.0, 1.0, 1.0),
            base_color_map: None,
            opacity: 1.0,
            alpha_test: 0.0,
            roughness: 1.0,
            roughness_map: None,
            metallic: 0.0,
            metallic_map: None,
            emission: Vector3::ZERO,
            emissive_map: None,
            normal_map: None,
            normal_scale: Vector2::new(1.0, 1.0),
            transmission: 0.0,
            ior: 1.5,
            attenuation_color: Vector3::new(1.0, 1.0, 1.0),
            attenuation_distance: 0.0,
            clearcoat: 0.0,
            clearcoat_roughness: 0.0,
            clearcoat_tint: Vector3::ONE,
            diffuse_transmission: 0.0,
            diffuse_transmission_color: Vector3::ONE,
            diffuse_transmission_map: None,
            diffuse_transmission_color_map: None,
            specular_tint: Vector3::new(1.0, 1.0, 1.0),
            anisotropy: 0.0,
            anisotropy_rotation: 0.0,
            sheen: 0.0,
            sheen_color: Vector3::ZERO,
            sheen_roughness: 1.0,
            iridescence: 0.0,
            iridescence_ior: 1.3,
            iridescence_thickness: 400.0,
            iridescence_thickness_map: None,
            dispersion: 0.0,
            thin_walled: false,
            subsurface: 0.0,
            subsurface_radius: Vector3::new(1.0, 0.2, 0.1),
            displacement_map: None,
            displacement_scale: 1.0,
            displacement_bias: 0.0,
            unlit: false,
            visibility: VIS_ALL,
            shadow_catcher: false,
            holdout: false,
            link_membership: 0,
            link_receivers: NO_LINK,
            link_blockers: NO_LINK,
            area_light: false,
            spread: std::f32::consts::PI,
            decals: (0, 0),
            priority: 0,
            bevel: 0.0,
            flake_color: Vector3::ONE,
            flake_size: 0.0,
            flake_coverage: 0.0,
            flake_spread: 0.0,
            flake_roughness: 0.0,
            wear: [0.0; 15],
            measured: 0,
            pass_index: 0,
        }
    }
}

/// A decal ([`crate::core::Decal`]) placed in the world.
#[derive(Debug, Clone)]
pub struct RtDecal {
    /// World to the projector's unit box.
    pub inv: Matrix4,
    /// The box's +z and +x in the world, unit length: what a planar decal's
    /// surface must face, and the frame a cylindrical one's angle is
    /// measured in.
    pub axis: Vector3,
    pub right: Vector3,
    /// `Some(arc)` for a cylindrical projection.
    pub arc: Option<f32>,
    pub texture: Arc<CpuTexture>,
    /// Scales the texture's alpha.
    pub opacity: f32,
    pub roughness: f32,
    pub metallic: f32,
    /// The cosine of `max_angle`.
    pub cos_max: f32,
}

impl RtDecal {
    /// What the decal lays at world point `p` on a surface of outward
    /// normal `n`: its colour and coverage, or `None` where it does not
    /// reach.
    pub fn at(&self, p: Vector3, n: Vector3) -> Option<(Vector3, f32)> {
        let l = p.apply_matrix4(&self.inv);
        if l.y.abs() > 0.5 {
            return None;
        }
        let (uv, facing) = match self.arc {
            Some(arc) => {
                if l.x * l.x + l.z * l.z > 0.25 {
                    return None;
                }
                let theta = l.x.atan2(l.z);
                if theta.abs() > arc * 0.5 {
                    return None;
                }
                let dir = self.axis * theta.cos() + self.right * theta.sin();
                (Vector2::new(theta / arc.max(1e-6) + 0.5, l.y + 0.5), dir)
            }
            None => {
                if l.x.abs() > 0.5 || l.z.abs() > 0.5 {
                    return None;
                }
                (Vector2::new(l.x + 0.5, l.y + 0.5), self.axis)
            }
        };
        if n.dot(facing) < self.cos_max {
            return None;
        }
        let c = self.texture.sample(uv);
        let a = (c[3] * self.opacity).clamp(0.0, 1.0);
        (a > 0.0).then_some((Vector3::new(c[0], c[1], c[2]), a))
    }
}

/// [`RtMaterial::visibility`] bits, as [`crate::core::RayVisibility::bits`].
pub const VIS_CAMERA: u8 = 1;
pub const VIS_DIFFUSE: u8 = 2;
pub const VIS_GLOSSY: u8 = 4;
pub const VIS_TRANSMISSION: u8 = 8;
pub const VIS_SHADOW: u8 = 16;
pub const VIS_ALL: u8 = 31;

/// No light-linking set: everything is lit, everything shadows.
pub const NO_LINK: u8 = 0xff;

/// The most distinct receiver and blocker lists a scene's light linking may
/// use between them (a bit each in [`RtMaterial::link_membership`]).
pub const MAX_LINK_SETS: usize = 32;

/// How much of an area light's radiance leaves at `cos_theta` from its axis,
/// for a `spread` (radians) — Cycles's soft-box grid: the share of the light
/// the grid's slats do not hide, 1 on the axis and 0 from half the spread
/// outwards. A spread of π is a bare panel: 1 over the whole hemisphere.
/// An IES table's relative intensity along `to` (light to point), the
/// profile's nadir along `axis` and its 0° round it along the axis's
/// [`Onb`](super::sampler::Onb) tangent — the GPU's `ies_factor`.
pub fn ies_factor(table: &[f32], axis: Vector3, to: Vector3) -> f32 {
    let d = to.normalize();
    if !d.x.is_finite() {
        return 1.0;
    }
    let onb = super::sampler::Onb::new(axis);
    let theta = d.dot(axis).clamp(-1.0, 1.0).acos();
    let phi = d.dot(onb.b).atan2(d.dot(onb.t));
    crate::lights::ies::ies_lookup(table, theta, phi)
}

pub fn spread_falloff(cos_theta: f32, spread: f32) -> f32 {
    if cos_theta <= 0.0 {
        return 0.0;
    }
    if spread >= std::f32::consts::PI - 1e-4 {
        return 1.0;
    }
    let tan_half = (spread.max(1e-3) * 0.5).tan();
    let tan_t = (1.0 - cos_theta * cos_theta).max(0.0).sqrt() / cos_theta;
    ((tan_half - tan_t) / tan_half).clamp(0.0, 1.0)
}

impl RtMaterial {
    /// True when a ray can pass through without being scattered — the test that
    /// decides whether shadow rays need the slow attenuating walk instead of a
    /// first-hit test.
    ///
    /// The map is consulted for whether it *has* transparency, not merely for
    /// whether it exists: most base-colour maps are fully opaque, and treating
    /// every textured surface as a possible cutout would put every shadow ray
    /// in a textured scene on the slow path for nothing.
    pub fn is_shadow_transparent(&self) -> bool {
        self.opacity < 1.0
            || self.alpha_test > 0.0
            || self.transmission > 0.0
            || self
                .base_color_map
                .as_ref()
                .is_some_and(|m| m.has_transparency())
    }

    /// Whether this surface emits at all.
    ///
    /// The constant decides, not the map. three.js multiplies `emissiveMap` by
    /// `emissive`, which defaults to black — so a material carrying an emissive
    /// map but no emissive colour emits nothing, and counting it as a light
    /// would spend next-event samples on a surface that returns zero every
    /// time, diluting the probability of picking the emitters that do emit.
    pub fn is_emissive(&self) -> bool {
        self.emission.x > 0.0 || self.emission.y > 0.0 || self.emission.z > 0.0
    }
}

/// A light the tracer samples directly.
///
/// Analytic lights are not geometry, so a path can never *hit* one; they are
/// reached only by next-event estimation and never need a MIS weight against
/// BSDF sampling. Emissive surfaces are the opposite case and live in
/// [`RaytraceScene::emissive`].
#[derive(Debug, Clone, Copy)]
pub enum RtLight {
    /// Parallel light. `direction` points *from* the light *toward* the scene,
    /// matching three.js's `DirectionalLight` after it resolves its target.
    Directional {
        direction: Vector3,
        radiance: Vector3,
        /// Angular radius of the disc, in radians. 0 is a delta light.
        angular_radius: f32,
    },
    Point {
        position: Vector3,
        intensity: Vector3,
        /// Sphere radius. 0 is a delta light.
        radius: f32,
        /// Cutoff distance; 0 means unbounded. Matches `PointLight::distance`.
        distance: f32,
        decay: f32,
    },
    Spot {
        position: Vector3,
        /// Axis, pointing away from the light.
        direction: Vector3,
        intensity: Vector3,
        radius: f32,
        distance: f32,
        decay: f32,
        cos_outer: f32,
        cos_inner: f32,
        /// `SpotLight::map`, projected through the light's shadow camera.
        cookie: Option<RtCookie>,
    },
    /// A rectangle emitting from one face, oriented like three.js's
    /// `RectAreaLight`: `right` and `up` are half-extents and the emitting side
    /// faces `right × up`.
    Rect {
        position: Vector3,
        right: Vector3,
        up: Vector3,
        radiance: Vector3,
    },
}

/// An analytic light's ray visibility and linking, parallel to
/// [`RaytraceScene::lights`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RtLightLink {
    /// The set it lights only, [`NO_LINK`] for everything.
    pub receivers: u8,
    /// The set that alone shadows it, [`NO_LINK`] for everything.
    pub blockers: u8,
    /// Its [`RtMaterial::visibility`] bits: which lobes it feeds.
    pub visibility: u8,
}

impl Default for RtLightLink {
    fn default() -> Self {
        Self {
            receivers: NO_LINK,
            blockers: NO_LINK,
            visibility: VIS_ALL,
        }
    }
}

/// A spot light's cookie (three.js `SpotLight.map`): which of
/// [`RaytraceScene::cookies`] it is, and the projection the raster renderers
/// use — the shadow camera's right axis (its up is `right × direction`) and
/// `1 / tan(fov / 2)` for its square frustum `2 · angle` wide.
#[derive(Debug, Clone, Copy)]
pub struct RtCookie {
    pub texture: u32,
    pub right: Vector3,
    pub inv_tan: f32,
}

/// A hemisphere light, as a two-tone sky.
#[derive(Debug, Clone, Copy)]
pub struct RtHemisphere {
    pub sky: Vector3,
    pub ground: Vector3,
    pub up: Vector3,
}

/// The side of the cube a `SkyMaterial` dome is traced from.
const SKY_SIZE: u32 = 256;

/// A light portal in the world ([`crate::lights::RectAreaLight::portal`]):
/// a rectangle about `position` with half-extents `right` and `up`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RtPortal {
    pub position: Vector3,
    pub right: Vector3,
    pub up: Vector3,
}

impl RtPortal {
    fn area(&self) -> f32 {
        4.0 * self.right.cross(self.up).length()
    }

    /// The density, over directions from `point`, of aiming at a place
    /// picked evenly on the portal: 0 for a direction that misses it.
    fn pdf(&self, point: Vector3, dir: Vector3) -> f32 {
        let normal = self.right.cross(self.up);
        let area = 4.0 * normal.length();
        if area <= 0.0 {
            return 0.0;
        }
        let normal = normal * (4.0 / area);
        let down = normal.dot(dir);
        let t = normal.dot(self.position - point) / down;
        if !(t.is_finite() && t > 0.0) {
            return 0.0;
        }
        let q = point + dir * t - self.position;
        let a = q.dot(self.right) / self.right.length_sq();
        let b = q.dot(self.up) / self.up.length_sq();
        if a.abs() > 1.0 || b.abs() > 1.0 {
            return 0.0;
        }
        t * t / (area * down.abs())
    }
}

/// Everything a ray sees when it hits nothing.
#[derive(Debug, Clone)]
pub struct World {
    /// `scene.background`, linear.
    pub background: Vector3,
    pub background_alpha: f32,
    pub environment: Option<Arc<CubeTexture>>,
    pub environment_intensity: f32,
    /// Sum of every `AmbientLight`, as uniform radiance from all directions.
    /// A Lambertian of albedo `a` under uniform radiance `L` reflects `a·L`,
    /// which is exactly what the raster path computes for an ambient light —
    /// so the two agree without a fudge factor.
    pub ambient: Vector3,
    pub hemispheres: Vec<RtHemisphere>,
    pub mode: BackgroundMode,
    /// Decoded environment faces, in [`CubeTexture`] order.
    env_faces: Option<Box<[CpuTexture; 6]>>,
    /// A density over the environment's own brightness, for importance
    /// sampling. `None` when there is no environment, or it is black.
    env_distribution: Option<EnvDistribution>,
    /// Openings the world's light comes in by: half of the world's samples
    /// are aimed through them ([`Self::sample_direction_at`]).
    pub portals: Vec<RtPortal>,
    /// Participating medium from `scene.fog`. Mode `0` = off, `1` = linear,
    /// `2` = exponential squared.
    pub fog_color: Vector3,
    pub fog_mode: u32,
    pub fog_near: f32,
    pub fog_far: f32,
    pub fog_density: f32,
}

impl Default for World {
    fn default() -> Self {
        Self {
            background: Vector3::ZERO,
            background_alpha: 1.0,
            environment: None,
            environment_intensity: 1.0,
            ambient: Vector3::ZERO,
            hemispheres: Vec::new(),
            mode: BackgroundMode::Color,
            env_faces: None,
            env_distribution: None,
            portals: Vec::new(),
            fog_color: Vector3::ZERO,
            fog_mode: 0,
            fog_near: 1.0,
            fog_far: 1000.0,
            fog_density: 0.0,
        }
    }
}

impl World {
    /// Radiance arriving from `dir` for *lighting* purposes. Independent of
    /// [`BackgroundMode`]: changing what the camera sees behind the subject
    /// must not change how the subject is lit.
    pub fn lighting_radiance(&self, dir: Vector3) -> Vector3 {
        let mut l = self.ambient;
        for h in &self.hemispheres {
            // three.js's hemisphere term: full sky straight up, full ground
            // straight down, linear in the cosine between.
            let t = 0.5 * dir.dot(h.up) + 0.5;
            l = l + h.ground.lerp(h.sky, t.clamp(0.0, 1.0));
        }
        if let Some(faces) = &self.env_faces {
            l = l + sample_cube(faces, dir) * self.environment_intensity;
        }
        l
    }

    /// Radiance and alpha for a *camera* ray that escaped.
    pub fn camera_radiance(&self, dir: Vector3) -> (Vector3, f32) {
        match self.mode {
            BackgroundMode::Transparent => (Vector3::ZERO, 0.0),
            BackgroundMode::Environment => match &self.env_faces {
                Some(faces) => (
                    sample_cube(faces, dir) * self.environment_intensity,
                    self.background_alpha,
                ),
                None => (self.background, self.background_alpha),
            },
            BackgroundMode::Color => (self.background, self.background_alpha),
        }
    }

    /// How often the environment's own distribution is used instead of a
    /// cosine-weighted guess.
    ///
    /// Half and half, because neither strategy is good at what the other is for.
    /// The environment distribution finds a sun that cosine sampling would miss
    /// entirely; cosine sampling covers the smooth part of the sky, the ambient
    /// and hemisphere lights the distribution knows nothing about, and the
    /// hemisphere the surface can actually see — which for a surface facing away
    /// from the sun is most of what reaches it. Sampling from the mixture, and
    /// then reporting the *mixture's* density, keeps the estimator unbiased
    /// whichever one produced the direction.
    const ENV_STRATEGY: f32 = 0.5;

    /// Draw a direction to sample the world along, with its density.
    ///
    /// `pick` chooses the strategy and `u1`/`u2` drive it.
    pub fn sample_direction(
        &self,
        normal: Vector3,
        pick: f32,
        u1: f32,
        u2: f32,
    ) -> Option<(Vector3, f32)> {
        let dir = match &self.env_distribution {
            Some(d) if pick < Self::ENV_STRATEGY => d.sample(u1, u2).0,
            _ => Onb::new(normal).to_world(cosine_hemisphere(u1, u2)),
        };
        let pdf = self.direction_pdf(normal, dir);
        (pdf > 1e-9).then_some((dir, pdf))
    }

    /// The density [`Self::sample_direction`] has for `dir` — the mixture, not
    /// whichever half happened to produce it.
    pub fn direction_pdf(&self, normal: Vector3, dir: Vector3) -> f32 {
        let cosine = (normal.dot(dir) / std::f32::consts::PI).max(0.0);
        match &self.env_distribution {
            Some(d) => Self::ENV_STRATEGY * d.pdf(dir) + (1.0 - Self::ENV_STRATEGY) * cosine,
            None => cosine,
        }
    }

    /// How often a sample is aimed through a portal, where there are any.
    const PORTAL_STRATEGY: f32 = 0.5;

    /// [`Self::sample_direction`] from a place: with portals, half the
    /// directions are towards a place picked evenly on one of them.
    pub fn sample_direction_at(
        &self,
        point: Vector3,
        normal: Vector3,
        pick: f32,
        u1: f32,
        u2: f32,
    ) -> Option<(Vector3, f32)> {
        if self.portals.is_empty() {
            return self.sample_direction(normal, pick, u1, u2);
        }
        let dir = if pick < Self::PORTAL_STRATEGY {
            let n = self.portals.len();
            let k = ((pick / Self::PORTAL_STRATEGY * n as f32) as usize).min(n - 1);
            let p = &self.portals[k];
            let to = p.position + p.right * (2.0 * u1 - 1.0) + p.up * (2.0 * u2 - 1.0) - point;
            if to.length_sq() <= 0.0 {
                return None;
            }
            to.normalize()
        } else {
            let rest = (pick - Self::PORTAL_STRATEGY) / (1.0 - Self::PORTAL_STRATEGY);
            match &self.env_distribution {
                Some(d) if rest < Self::ENV_STRATEGY => d.sample(u1, u2).0,
                _ => Onb::new(normal).to_world(cosine_hemisphere(u1, u2)),
            }
        };
        let pdf = self.direction_pdf_at(point, normal, dir);
        (pdf > 1e-9 && pdf.is_finite()).then_some((dir, pdf))
    }

    /// The density [`Self::sample_direction_at`] has for `dir` from `point`.
    pub fn direction_pdf_at(&self, point: Vector3, normal: Vector3, dir: Vector3) -> f32 {
        let rest = self.direction_pdf(normal, dir);
        if self.portals.is_empty() {
            return rest;
        }
        let through: f32 = self.portals.iter().map(|p| p.pdf(point, dir)).sum();
        Self::PORTAL_STRATEGY * through / self.portals.len() as f32
            + (1.0 - Self::PORTAL_STRATEGY) * rest
    }

    /// The environment's sampling distribution, if one was built.
    pub fn env_distribution(&self) -> Option<&EnvDistribution> {
        self.env_distribution.as_ref()
    }

    /// Whether an environment map was supplied *and* decoded.
    pub fn has_environment(&self) -> bool {
        self.env_faces.is_some()
    }

    /// The decoded environment faces, in [`CubeTexture`] order. A device
    /// backend packs these into its own atlas.
    pub fn env_faces(&self) -> Option<&[CpuTexture; 6]> {
        self.env_faces.as_deref()
    }

    /// Whether the world emits anything at all. When it does not, escaped rays
    /// contribute nothing and environment sampling can be skipped outright.
    pub fn is_black(&self) -> bool {
        self.env_faces.is_none()
            && self.hemispheres.is_empty()
            && self.ambient.x <= 0.0
            && self.ambient.y <= 0.0
            && self.ambient.z <= 0.0
    }

    /// Beer–Lambert visibility and in-scattered fog radiance at `distance`.
    pub fn fog_at(&self, distance: f32) -> (f32, Vector3) {
        if self.fog_mode == 0 || distance <= 0.0 {
            return (1.0, Vector3::ZERO);
        }
        let vis = match self.fog_mode {
            1 => {
                let span = (self.fog_far - self.fog_near).max(1e-6);
                ((self.fog_far - distance) / span).clamp(0.0, 1.0)
            }
            2 => (-self.fog_density * self.fog_density * distance).exp(),
            _ => 1.0,
        };
        (vis, self.fog_color * (1.0 - vis))
    }

    /// Legacy helper — per-channel transmittance only.
    pub fn fog_transmittance(&self, distance: f32) -> Vector3 {
        let (vis, _) = self.fog_at(distance);
        Vector3::new(vis, vis, vis)
    }
}

/// Per-triangle shading data. Positions live in [`RaytraceScene::tris`]; this
/// is everything else, in the same order.
#[derive(Debug, Clone, Copy)]
pub struct TriShading {
    /// World-space vertex normals. A geometry without a `normal` attribute gets
    /// the face normal in all three slots, which shades flat — the correct
    /// reading of "no normals were supplied".
    pub normals: [Vector3; 3],
    pub uvs: [Vector2; 3],
    /// Per-vertex colours, white when the geometry carries none.
    ///
    /// The raster path multiplies material colour by vertex colour; without
    /// these the traced image loses that channel entirely and a line set with a
    /// colour per segment comes out one flat shade. Costs 36 bytes a triangle,
    /// which is the honest price of not silently dropping an attribute the
    /// geometry supplied.
    pub colors: [Vector3; 3],
    pub material: u32,
}

/// One entry of the sampling distribution: a world-space emitting triangle,
/// or a copy of an instanced geometry that emits (`triangle` is
/// [`COPY_ENTRY`]), whose triangle is then picked among its geometry's.
#[derive(Debug, Clone, Copy)]
pub struct EmissiveTri {
    pub triangle: u32,
    /// The copy (`RaytraceScene::instances`), or `NO_INSTANCE` for a
    /// world-space triangle.
    pub instance: u32,
    /// In world space: the triangle's, or all the copy's emitters' — its
    /// scale included.
    pub area: f32,
    /// Cumulative selection weight, normalised so the last entry is 1.
    pub cdf: f32,
}

/// [`EmissiveTri::triangle`] of a copy's entry.
pub const COPY_ENTRY: u32 = u32::MAX;

/// An instanced geometry's emitting triangle, among that geometry's.
#[derive(Debug, Clone, Copy)]
pub struct LocalEmitter {
    pub triangle: u32,
    /// Cumulative weight within its geometry, its last emitter at 1.
    pub cdf: f32,
}

/// A copy's place in an [`EmissiveSet`]: its entry in `tris`, and its
/// geometry's emitters in `local`.
#[derive(Debug, Clone, Copy)]
pub struct CopyEmitters {
    /// Into [`EmissiveSet::tris`]; `u32::MAX` when its geometry emits nothing.
    pub entry: u32,
    pub first: u32,
    pub count: u32,
}

/// What [`EmissiveSet::sample`] picked: a triangle, and the copy it emits
/// through (`NO_INSTANCE` for a world-space one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmitterPick {
    pub triangle: u32,
    pub instance: u32,
}

/// The set of emitting triangles, and the distribution used to pick one.
///
/// Weighted by `area × luminance`, so a small bright panel and a large dim one
/// are each sampled about as often as they matter. A textured emitter is
/// weighted by its constant term only — the estimator stays unbiased either
/// way, it just importance-samples a textured emitter less well.
///
/// Two levels, as the scene's BVH is: an entry a world-space triangle and a
/// copy of an emitting instanced geometry, weighted by what each gives off in
/// the world; then, for a copy, a triangle among its geometry's emitters,
/// weighted in the geometry's own space. The second level reuses the first's
/// random number, rescaled, so where a copy is a rotation and a uniform scale
/// the pick is exactly the one a flat list of every copy's triangles makes —
/// with one entry a copy instead of one a copy and triangle.
#[derive(Debug, Clone, Default)]
pub struct EmissiveSet {
    pub tris: Vec<EmissiveTri>,
    /// Every instanced geometry's emitters, each geometry's together.
    pub local: Vec<LocalEmitter>,
    /// One per instance.
    pub copies: Vec<CopyEmitters>,
    /// `slot_of[triangle] = index into tris` for a world-space triangle, into
    /// `local` for an instanced geometry's; `u32::MAX` where it does not emit.
    /// Needed on the other side of MIS: when a BSDF ray lands on an emitter by
    /// chance, the weight needs the probability light sampling *would* have
    /// chosen it.
    slot_of: Vec<u32>,
    total_weight: f32,
}

fn cdf_step(cdf: f32, prev: f32) -> f32 {
    (cdf - prev).max(0.0)
}

impl EmissiveSet {
    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Entries at the first level: world-space triangles and emitting copies.
    pub fn len(&self) -> usize {
        self.tris.len()
    }

    /// Pick an emitter by the area×luminance distribution. Returns it and
    /// the probability of having chosen it.
    pub fn sample(&self, u: f32) -> Option<(EmitterPick, f32)> {
        if self.tris.is_empty() {
            return None;
        }
        // Binary search the CDF; `partition_point` gives the first entry whose
        // cumulative weight exceeds u.
        let i = self
            .tris
            .partition_point(|e| e.cdf <= u)
            .min(self.tris.len() - 1);
        let prev = if i == 0 { 0.0 } else { self.tris[i - 1].cdf };
        let p = cdf_step(self.tris[i].cdf, prev).max(1e-9);
        let e = &self.tris[i];
        if e.triangle != COPY_ENTRY {
            return Some((
                EmitterPick {
                    triangle: e.triangle,
                    instance: NO_INSTANCE,
                },
                p,
            ));
        }
        let c = self.copies[e.instance as usize];
        let list = &self.local[c.first as usize..(c.first + c.count) as usize];
        // Where u fell inside the copy's share, as a number in [0, 1).
        let v = ((u - prev) / p).clamp(0.0, 1.0);
        let j = list.partition_point(|l| l.cdf <= v).min(list.len() - 1);
        let lp = cdf_step(list[j].cdf, if j == 0 { 0.0 } else { list[j - 1].cdf });
        Some((
            EmitterPick {
                triangle: list[j].triangle,
                instance: e.instance,
            },
            (p * lp).max(1e-12),
        ))
    }

    /// Within entry `i` of `tris`: the triangle `u` picks (for a copy, by its
    /// geometry's distribution), and the probability of that within it.
    pub fn pick_in_entry(&self, i: usize, u: f32) -> (EmitterPick, f32) {
        let e = &self.tris[i];
        if e.triangle != COPY_ENTRY {
            return (
                EmitterPick {
                    triangle: e.triangle,
                    instance: NO_INSTANCE,
                },
                1.0,
            );
        }
        let c = self.copies[e.instance as usize];
        let list = &self.local[c.first as usize..(c.first + c.count) as usize];
        let j = list.partition_point(|l| l.cdf <= u).min(list.len() - 1);
        let lp = cdf_step(list[j].cdf, if j == 0 { 0.0 } else { list[j - 1].cdf });
        (
            EmitterPick {
                triangle: list[j].triangle,
                instance: e.instance,
            },
            lp,
        )
    }

    /// The entry of `tris` triangle `tri` (through copy `instance`) is
    /// picked by, and the probability of it within that entry; `None` if it
    /// does not emit.
    pub fn entry_of(&self, tri: u32, instance: u32) -> Option<(u32, f32)> {
        let slot = match self.slot_of.get(tri as usize) {
            Some(&s) if s != u32::MAX => s as usize,
            _ => return None,
        };
        if instance == NO_INSTANCE {
            return (slot < self.tris.len() && self.tris[slot].triangle == tri)
                .then_some((slot as u32, 1.0));
        }
        let c = self.copies.get(instance as usize)?;
        if c.entry == u32::MAX || slot < c.first as usize || slot >= (c.first + c.count) as usize {
            return None;
        }
        let prev = if slot == c.first as usize {
            0.0
        } else {
            self.local[slot - 1].cdf
        };
        Some((c.entry, cdf_step(self.local[slot].cdf, prev)))
    }

    /// Probability that [`Self::sample`] would return triangle `tri` through
    /// copy `instance` (`NO_INSTANCE` for a world-space triangle), or 0 if it
    /// does not emit.
    pub fn probability_of(&self, tri: u32, instance: u32) -> f32 {
        let slot = match self.slot_of.get(tri as usize) {
            Some(&s) if s != u32::MAX => s as usize,
            _ => return 0.0,
        };
        let top = |k: usize| {
            cdf_step(
                self.tris[k].cdf,
                if k == 0 { 0.0 } else { self.tris[k - 1].cdf },
            )
        };
        if instance == NO_INSTANCE {
            return if slot < self.tris.len() && self.tris[slot].triangle == tri {
                top(slot)
            } else {
                0.0
            };
        }
        let Some(c) = self.copies.get(instance as usize) else {
            return 0.0;
        };
        if c.entry == u32::MAX || slot < c.first as usize || slot >= (c.first + c.count) as usize {
            return 0.0;
        }
        let prev = if slot == c.first as usize {
            0.0
        } else {
            self.local[slot - 1].cdf
        };
        top(c.entry as usize) * cdf_step(self.local[slot].cdf, prev)
    }

    /// Total area×luminance across every emitter.
    pub fn total_weight(&self) -> f32 {
        self.total_weight
    }

    /// Which entry a triangle occupies (in `tris`, or in `local` for an
    /// instanced geometry's), or `None` if it does not emit. This is the
    /// table [`Self::probability_of`] reads, exposed so a device backend can
    /// upload it instead of rebuilding the mapping by search.
    pub fn slot_of(&self, triangle: u32) -> Option<u32> {
        match self.slot_of.get(triangle as usize) {
            Some(&s) if s != u32::MAX => Some(s),
            _ => None,
        }
    }

    /// The whole slot table, one entry per scene triangle, `u32::MAX` where the
    /// triangle does not emit.
    pub fn slots(&self) -> &[u32] {
        &self.slot_of
    }
}

/// What the conversion did and could not do. Worth printing once after a build:
/// a black render is usually a missing light, and a flat one is usually a
/// material that had nowhere to map.
#[derive(Debug, Clone, Default)]
pub struct BuildReport {
    pub triangles: usize,
    pub meshes: usize,
    pub materials: usize,
    pub lights: usize,
    pub emissive_triangles: usize,
    pub textures_decoded: usize,
    /// Materials mapped to something the tracer can integrate, with a note on
    /// what was assumed. One entry per distinct material.
    pub approximated: Vec<String>,
    /// Objects left out entirely, with the reason.
    pub skipped: Vec<String>,
}

impl BuildReport {
    /// One-line summary, for a log or a progress line.
    pub fn summary(&self) -> String {
        format!(
            "{} triangles from {} meshes, {} materials, {} lights, {} emissive triangles, {} textures",
            self.triangles,
            self.meshes,
            self.materials,
            self.lights,
            self.emissive_triangles,
            self.textures_decoded,
        )
    }
}

/// No light group and no matte (`RaytraceScene::tri_tags`).
pub const NO_TAG: u16 = 0xffff;

/// No Cryptomatte entry (`RaytraceScene::tri_crypto`).
pub const NO_CRYPTO: u32 = u32::MAX;

/// An object's tags for tracing: its light group and matte (`tag`, as
/// [`RaytraceScene::tri_tags`]) and its Cryptomatte entry (`crypto`, into
/// [`RaytraceScene::crypto_names`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ObjTag {
    tag: u16,
    crypto: u32,
}

const NO_OBJ_TAG: ObjTag = ObjTag {
    tag: NO_TAG,
    crypto: NO_CRYPTO,
};

/// The names a Cryptomatte knows a surface by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CryptoName {
    /// The object's own name, or else its nearest named ancestor's; an
    /// object with neither is `object<n>`, numbered in traversal order.
    pub object: String,
    /// Its outermost named ancestor's (itself, if that is all there is):
    /// the asset a part belongs to.
    pub asset: String,
}

/// Every object's tags: its light group and matte, by
/// `RaytraceSettings::light_groups` and `mattes` — the index of its name, or
/// else of its nearest ancestor's that has one; 255 for none; low byte the
/// group, high byte the matte — and, with `RaytraceSettings::cryptomatte`,
/// its entry in the returned Cryptomatte names.
fn object_tags(
    scene: &Scene,
    settings: &RaytraceSettings,
) -> (HashMap<crate::core::ObjectId, ObjTag>, Vec<CryptoName>) {
    let groups = &settings.light_groups[..settings
        .light_groups
        .len()
        .min(super::settings::MAX_LIGHT_GROUPS)];
    let mattes = &settings.mattes[..settings.mattes.len().min(super::settings::MAX_MATTES)];
    let mut out = HashMap::new();
    let mut names: Vec<CryptoName> = Vec::new();
    let mut entry_of: HashMap<CryptoName, u32> = HashMap::new();
    if groups.is_empty() && mattes.is_empty() && !settings.cryptomatte {
        return (out, names);
    }
    let mut unnamed = 0usize;
    // (object, inherited tag, nearest named ancestor, outermost named ancestor)
    let mut stack: Vec<(crate::core::ObjectId, u16, Option<String>, Option<String>)> =
        vec![(scene.root, NO_TAG, None, None)];
    while let Some((id, inherited, near, outer)) = stack.pop() {
        let Some(obj) = scene.arena.get(id) else {
            continue;
        };
        let mut tag = inherited;
        let (mut near, mut outer) = (near, outer);
        if !obj.name.is_empty() {
            if let Some(g) = groups.iter().position(|n| *n == obj.name) {
                tag = (tag & 0xff00) | g as u16;
            }
            if let Some(m) = mattes.iter().position(|n| *n == obj.name) {
                tag = (tag & 0x00ff) | ((m as u16) << 8);
            }
            if id != scene.root {
                near = Some(obj.name.clone());
                outer.get_or_insert_with(|| obj.name.clone());
            }
        }
        let mut crypto = NO_CRYPTO;
        if settings.cryptomatte && id != scene.root {
            let object = near.clone().unwrap_or_else(|| {
                unnamed += 1;
                format!("object{unnamed}")
            });
            let name = CryptoName {
                asset: outer.clone().unwrap_or_else(|| object.clone()),
                object,
            };
            crypto = *entry_of.entry(name.clone()).or_insert_with(|| {
                names.push(name);
                (names.len() - 1) as u32
            });
        }
        out.insert(id, ObjTag { tag, crypto });
        stack.extend(
            obj.children
                .iter()
                .map(|&c| (c, tag, near.clone(), outer.clone())),
        );
    }
    (out, names)
}

/// An object's path-tracing options as they reach its material slot
/// ([`crate::core::PathTraceOptions`], inherited, with its light linking
/// resolved to set numbers). Part of the slot's key: one material drawn by
/// objects with different options is a slot each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ObjFlags {
    visibility: u8,
    catcher: bool,
    holdout: bool,
    membership: u32,
    receivers: u8,
    blockers: u8,
    /// Its decals' range in [`RaytraceScene::decals`].
    decals: (u32, u32),
    priority: u8,
    /// The bevel radius's bits, so the key can hash it.
    bevel: u32,
    /// The flakes' colour, size, coverage, spread and roughness, as bits.
    flakes: [u32; 7],
    pass_index: u32,
    /// The wear's numbers ([`RtMaterial::wear`]), as bits.
    wear: [u32; 15],
    /// A measured table's place plus one ([`RtMaterial::measured`]).
    measured: u32,
}

const DEFAULT_FLAGS: ObjFlags = ObjFlags {
    visibility: VIS_ALL,
    catcher: false,
    holdout: false,
    membership: 0,
    receivers: NO_LINK,
    blockers: NO_LINK,
    decals: (0, 0),
    priority: 0,
    bevel: 0,
    flakes: [0; 7],
    wear: [0; 15],
    measured: 0,
    pass_index: 0,
};

impl ObjFlags {
    fn apply(self, m: &mut RtMaterial) {
        m.visibility = self.visibility;
        m.shadow_catcher = self.catcher;
        m.holdout = self.holdout;
        m.link_membership = self.membership;
        m.link_receivers = self.receivers;
        m.link_blockers = self.blockers;
        m.decals = self.decals;
        m.priority = self.priority;
        m.bevel = f32::from_bits(self.bevel);
        let f = self.flakes.map(f32::from_bits);
        m.flake_color = Vector3::new(f[0], f[1], f[2]);
        m.flake_size = f[3];
        m.flake_coverage = f[4];
        m.flake_spread = f[5];
        m.flake_roughness = f[6];
        m.wear = self.wear.map(f32::from_bits);
        m.measured = self.measured;
        m.pass_index = self.pass_index;
    }

    fn light_link(self) -> RtLightLink {
        RtLightLink {
            receivers: self.receivers,
            blockers: self.blockers,
            visibility: self.visibility,
        }
    }
}

/// Every object's [`ObjFlags`] — empty when no object sets any options, so
/// an ordinary scene pays one walk of the graph. Light linking's lists are
/// numbered in the order met, identical lists sharing a number; past
/// [`MAX_LINK_SETS`] a list is ignored, and said so in `notes`.
fn object_flags(
    scene: &Scene,
    notes: &mut Vec<String>,
    decals: &mut Vec<RtDecal>,
    cache: &mut TextureCache,
    measured: &mut Vec<Arc<crate::materials::MeasuredBrdf>>,
) -> HashMap<crate::core::ObjectId, ObjFlags> {
    let mut out = HashMap::new();
    let mut sets: Vec<Vec<String>> = Vec::new();
    let mut any = false;
    let mut stack = vec![scene.root];
    while let Some(id) = stack.pop() {
        let Some(obj) = scene.arena.get(id) else {
            continue;
        };
        if let Some(opts) = &obj.path_trace {
            any = true;
            if let Some(link) = &opts.light_linking {
                for list in [&link.receivers, &link.blockers] {
                    if !list.is_empty() && !sets.contains(list) {
                        if sets.len() < MAX_LINK_SETS {
                            sets.push(list.clone());
                        } else {
                            notes.push(format!(
                                "'{}': more than {MAX_LINK_SETS} light-linking lists; this one links everything",
                                obj.name
                            ));
                        }
                    }
                }
            }
        }
        stack.extend(obj.children.iter().copied());
    }
    if !any {
        return out;
    }
    let set_of = |list: &Vec<String>| -> u8 {
        if list.is_empty() {
            return NO_LINK;
        }
        sets.iter()
            .position(|s| s == list)
            .map_or(NO_LINK, |k| k as u8)
    };
    // (object, options in force, sets it belongs to through an ancestor,
    // decals in force)
    type Entry<'s> = (
        crate::core::ObjectId,
        Option<&'s crate::core::PathTraceOptions>,
        u32,
        (u32, u32),
    );
    let mut stack: Vec<Entry> = vec![(scene.root, None, 0, (0, 0))];
    while let Some((id, inherited, member, inherited_decals)) = stack.pop() {
        let Some(obj) = scene.arena.get(id) else {
            continue;
        };
        let opts = obj.path_trace.as_deref().or(inherited);
        // An object's own options bring its own decals, placed by its world
        // matrix; otherwise it has its ancestor's.
        let decal_range = match obj.path_trace.as_deref() {
            Some(o) => {
                let first = decals.len() as u32;
                for d in &o.decals {
                    if let Some(rt) = world_decal(d, &obj.matrix_world, cache) {
                        decals.push(rt);
                    }
                }
                (first, decals.len() as u32 - first)
            }
            None => inherited_decals,
        };
        let mut membership = member;
        if !obj.name.is_empty() {
            for (k, list) in sets.iter().enumerate() {
                if list.contains(&obj.name) {
                    membership |= 1 << k;
                }
            }
        }
        let flags = match opts {
            None => ObjFlags {
                membership,
                ..DEFAULT_FLAGS
            },
            Some(o) => ObjFlags {
                visibility: o.visibility.bits(),
                catcher: o.shadow_catcher,
                holdout: o.holdout,
                membership,
                receivers: o
                    .light_linking
                    .as_ref()
                    .map_or(NO_LINK, |l| set_of(&l.receivers)),
                blockers: o
                    .light_linking
                    .as_ref()
                    .map_or(NO_LINK, |l| set_of(&l.blockers)),
                decals: decal_range,
                priority: o.priority,
                bevel: o.bevel.max(0.0).to_bits(),
                flakes: o.flakes.map_or([0; 7], |f| {
                    [
                        f.color.r,
                        f.color.g,
                        f.color.b,
                        f.size,
                        f.coverage.clamp(0.0, 1.0),
                        f.spread,
                        f.roughness,
                    ]
                    .map(f32::to_bits)
                }),
                wear: o.wear.map_or([0; 15], |w| {
                    [
                        w.edge_radius,
                        w.edge_amount,
                        w.edge_color.r,
                        w.edge_color.g,
                        w.edge_color.b,
                        w.edge_metalness,
                        w.edge_roughness,
                        w.cavity_radius,
                        w.cavity_amount,
                        w.cavity_color.r,
                        w.cavity_color.g,
                        w.cavity_color.b,
                        w.cavity_roughness,
                        w.noise_scale,
                        0.0,
                    ]
                    .map(f32::to_bits)
                }),
                measured: o.measured.as_ref().map_or(0, |t| {
                    let at = measured
                        .iter()
                        .position(|m| Arc::ptr_eq(m, t))
                        .unwrap_or_else(|| {
                            measured.push(t.clone());
                            measured.len() - 1
                        });
                    at as u32 + 1
                }),
                pass_index: o.pass_index,
            },
        };
        out.insert(id, flags);
        stack.extend(
            obj.children
                .iter()
                .map(|&c| (c, opts, membership, decal_range)),
        );
    }
    out
}

/// A decal carried by an object at `world`, placed in the world; `None`
/// when its texture cannot be decoded.
fn world_decal(
    d: &crate::core::Decal,
    world: &Matrix4,
    cache: &mut TextureCache,
) -> Option<RtDecal> {
    let texture = cache.get(&d.texture)?;
    let m = world.multiply(&d.transform);
    let axis = transform_direction(&m, Vector3::new(0.0, 0.0, 1.0));
    let right = transform_direction(&m, Vector3::new(1.0, 0.0, 0.0));
    if axis.length_sq() <= 0.0 || right.length_sq() <= 0.0 {
        return None;
    }
    Some(RtDecal {
        inv: m.invert(),
        axis: axis.normalize(),
        right: right.normalize(),
        arc: match d.projection {
            crate::core::DecalProjection::Planar => None,
            crate::core::DecalProjection::Cylindrical { arc } => Some(arc.max(1e-4)),
        },
        texture,
        opacity: d.opacity,
        roughness: d.roughness,
        metallic: d.metalness,
        cos_max: d.max_angle.clamp(0.0, std::f32::consts::PI).cos(),
    })
}

/// The triangles of an area light's face in its local space, wound so the
/// front faces local −Z (the way it emits), with UV (0, 0) at (−x, −y):
/// two for a rectangle, a fan for an ellipse.
fn area_light_triangles(light: &crate::lights::RectAreaLight) -> Vec<[(Vector3, Vector2); 3]> {
    let (hw, hh) = (light.width * 0.5, light.height * 0.5);
    let at = |x: f32, y: f32| {
        (
            Vector3::new(x, y, 0.0),
            Vector2::new(
                0.5 + x / light.width.max(1e-12),
                0.5 + y / light.height.max(1e-12),
            ),
        )
    };
    match light.shape {
        crate::lights::AreaShape::Rectangle => {
            let (a, b, c, d) = (at(-hw, -hh), at(hw, -hh), at(hw, hh), at(-hw, hh));
            vec![[a, d, c], [a, c, b]]
        }
        crate::lights::AreaShape::Ellipse => {
            const SEGMENTS: usize = 64;
            let centre = at(0.0, 0.0);
            let rim = |i: usize| {
                let t = i as f32 / SEGMENTS as f32 * std::f32::consts::TAU;
                at(hw * t.cos(), hh * t.sin())
            };
            (0..SEGMENTS)
                .map(|i| [centre, rim(i + 1), rim(i)])
                .collect()
        }
    }
}

/// The slot of `material` as drawn by an object with `flags`, converting it
/// the first time.
fn material_slot(
    out: &mut RaytraceScene,
    slots: &mut HashMap<(usize, ObjFlags), u32>,
    cache: &mut TextureCache,
    material: &Arc<Material>,
    flags: ObjFlags,
) -> u32 {
    *slots
        .entry((Arc::as_ptr(material) as usize, flags))
        .or_insert_with(|| {
            let (mut m, note) = convert_material(material, cache);
            if let Some(note) = note {
                out.report.approximated.push(note);
            }
            flags.apply(&mut m);
            out.materials.push(m);
            (out.materials.len() - 1) as u32
        })
}

/// An instanced mesh's draw, waiting to be traced as instances or copied out.
struct InstancedDraw {
    geometry: Arc<crate::core::BufferGeometry>,
    world: Matrix4,
    material: Arc<Material>,
    span: Option<(u32, u32)>,
    transforms: Vec<Matrix4>,
    /// `InstancedMesh::colors`: a tint a copy, white past its end.
    colors: Vec<Vector3>,
    tag: ObjTag,
    flags: ObjFlags,
}

/// One instanced geometry, stored once in its own space: triangles
/// `first..first + count` of [`RaytraceScene::tris`], with a BVH over them
/// (indices from `first`).
#[derive(Debug, Clone, Default)]
pub struct RtBlas {
    pub first: u32,
    pub count: u32,
    pub bvh: RtBvh,
}

/// One copy of an instanced geometry: where it is, and which.
#[derive(Debug, Clone, Copy)]
pub struct RtInstance {
    pub world: Matrix4,
    pub inv: Matrix4,
    /// The inverse transpose of `world`'s linear part, for normals.
    pub normal: Matrix3,
    pub blas: u32,
    /// The copy's tint (`InstancedMesh::colors`), multiplying its vertex
    /// colour; white for none.
    pub color: Vector3,
}

/// The world box of `lo..hi` moved by `m`.
fn transform_box(m: &Matrix4, lo: Vector3, hi: Vector3) -> (Vector3, Vector3) {
    let mut a = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
    let mut b = Vector3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for k in 0..8 {
        let p = Vector3::new(
            if k & 1 == 0 { lo.x } else { hi.x },
            if k & 2 == 0 { lo.y } else { hi.y },
            if k & 4 == 0 { lo.z } else { hi.z },
        )
        .apply_matrix4(m);
        a = Vector3::new(a.x.min(p.x), a.y.min(p.y), a.z.min(p.z));
        b = Vector3::new(b.x.max(p.x), b.y.max(p.y), b.z.max(p.z));
    }
    (a, b)
}

/// A scene flattened for tracing.
#[derive(Debug, Clone, Default)]
pub struct RaytraceScene {
    /// World-space triangle vertices, denormalised.
    pub tris: Vec<[Vector3; 3]>,
    /// Shading attributes, parallel to `tris`.
    pub shading: Vec<TriShading>,
    pub materials: Vec<RtMaterial>,
    pub lights: Vec<RtLight>,
    /// The spot lights' cookies, decoded ([`RtCookie::texture`] indexes this).
    pub cookies: Vec<Arc<CpuTexture>>,
    /// Each light's light group (`RaytraceSettings::light_groups`), 255 for
    /// none; parallel to `lights`.
    pub light_groups: Vec<u8>,
    /// Each light's ray visibility and linking; parallel to `lights`.
    pub light_links: Vec<RtLightLink>,
    /// The decals, in the world ([`RtMaterial::decals`] indexes this).
    pub decals: Vec<RtDecal>,
    /// The measured BRDFs the materials use ([`RtMaterial::measured`]).
    pub measured: Vec<Arc<crate::materials::MeasuredBrdf>>,
    /// IES profiles the lights use, each once.
    pub ies: Vec<Arc<crate::lights::IesProfile>>,
    /// Each analytic light's IES profile, parallel to `lights`: its place in
    /// `ies` and the light's axis (towards the profile's nadir), `None` for
    /// none.
    pub light_profiles: Vec<Option<(u32, Vector3)>>,
    /// Each triangle's light group (low byte) and matte (high byte), 255 for
    /// none; parallel to `tris`.
    pub tri_tags: Vec<u16>,
    /// Each triangle's entry in `crypto_names` (`NO_CRYPTO` for none);
    /// parallel to `tris`, and empty without `RaytraceSettings::cryptomatte`.
    pub tri_crypto: Vec<u32>,
    /// The names Cryptomatte knows the scene's surfaces by.
    pub crypto_names: Vec<CryptoName>,
    /// Their IDs (object, asset), as `crypto_names`.
    pub crypto_ids: Vec<[f32; 2]>,
    /// The scene's participating medium (`Scene::medium`) with a density
    /// above 0.
    pub medium: Option<crate::scene::Medium>,
    /// Light trees ([`RaytraceSettings::light_tree`]): one over the analytic
    /// lights that have a place (`tree_lights` maps its items to `lights`),
    /// the rest (`distant_lights`) picked uniformly; one over
    /// `emissive.tris`, item for entry.
    pub use_light_tree: bool,
    pub light_tree: super::light_tree::LightTree,
    pub tree_lights: Vec<u32>,
    pub distant_lights: Vec<u32>,
    pub emissive_tree: super::light_tree::LightTree,
    /// The scene's voxel volumes (`Scene::volumes`) that can scatter or
    /// emit anything.
    pub volumes: Vec<super::volumes::RtVolume>,
    /// How many of `tris` are in world space — the first ones, which `bvh`
    /// covers. The rest are instanced geometries in their own space
    /// (`blases`), placed by `instances`, found through `tlas`: trace with
    /// [`Self::intersect`] and friends rather than `bvh` alone.
    pub flat_count: u32,
    pub blases: Vec<RtBlas>,
    pub instances: Vec<RtInstance>,
    /// A tree over the instances' world bounds; its leaves index `instances`.
    pub tlas: RtBvh,
    pub emissive: EmissiveSet,
    pub world: World,
    pub bvh: RtBvh,
    /// Line segments traced as round curves
    /// ([`RaytraceSettings::curves`]), with a tree of their own.
    pub curves: super::curves::RtCurves,
    pub report: BuildReport,
    /// True when no material can let a shadow ray through, which lets the
    /// occlusion test stop at the first hit instead of walking every layer.
    pub(crate) shadows_all_opaque: bool,
    /// True when a shadow ray has to ask each surface whether it blocks:
    /// some surface casts no shadow (an area light's face, an object with
    /// `RayVisibility::shadow` off), or some light is shadowed by a
    /// blocker set alone.
    pub(crate) shadows_filtered: bool,
    /// True when some surface is a shadow catcher.
    pub(crate) has_catchers: bool,
    /// True when some triangles were built for the camera the scene was
    /// flattened for — a sprite's billboard faces it — so a camera move has
    /// to rebuild rather than just re-aim.
    pub(crate) camera_dependent: bool,
}

/// One mesh draw as the path tracer collects it: geometry, its world
/// transform, the material it was drawn with, and the span of the index
/// (vertices, unindexed) the draw covers — three.js's render-list item, one
/// per group for a multi-material mesh. `None` is every triangle.
type CollectedMesh = (
    Arc<crate::core::BufferGeometry>,
    Matrix4,
    Arc<Material>,
    Option<(u32, u32)>,
);

/// Triangles and their shading, keyed by mesh, by the material slot it was
/// drawn with and by the span drawn — the same geometry under two materials,
/// or two groups of one geometry, are separate entries.
type MeshCache = HashMap<(usize, u32, Option<(u32, u32)>), (Vec<[Vector3; 3]>, Vec<TriShading>)>;

impl RaytraceScene {
    /// What modulates analytic light `idx` towards `point`: its spot
    /// cookie's colour, times its IES profile's relative intensity in that
    /// direction.
    pub fn light_tint(&self, idx: usize, point: Vector3) -> Vector3 {
        let light = &self.lights[idx];
        let mut tint = super::lights::cookie_tint(light, &self.cookies, point);
        if let Some(Some((profile, axis))) = self.light_profiles.get(idx)
            && let Some(table) = self.ies.get(*profile as usize)
        {
            let position = match *light {
                RtLight::Point { position, .. } | RtLight::Spot { position, .. } => position,
                _ => return tint,
            };
            tint = tint * ies_factor(&table.table, *axis, point - position);
        }
        tint
    }

    /// Flatten `scene` for tracing.
    ///
    /// Takes `&mut Scene` for the same reason
    /// [`Renderer::render`](crate::renderer::Renderer::render) does: world
    /// matrices are lazily maintained, and tracing a graph whose transforms
    /// have not been resolved would silently render the bind pose.
    pub fn build(scene: &mut Scene, settings: &RaytraceSettings) -> Self {
        Self::build_for_layers(scene, settings, {
            let mut l = Layers::default();
            l.enable_all();
            l
        })
    }

    /// As [`Self::build`], but only objects whose layers the mask accepts —
    /// pass `camera.layers()` to match what that camera would rasterise.
    pub fn build_for_layers(
        scene: &mut Scene,
        settings: &RaytraceSettings,
        layers: Layers,
    ) -> Self {
        Self::build_for_camera(scene, settings, layers, None)
    }

    /// As [`Self::build_for_layers`], for the camera the image will be traced
    /// from. Sprites need it: three.js draws a sprite as a quad facing the
    /// camera (`sprite_vert`), and the flattened triangles are that quad.
    /// Without a camera a sprite is laid in its own xy plane.
    pub fn build_for_camera(
        scene: &mut Scene,
        settings: &RaytraceSettings,
        layers: Layers,
        camera: Option<&dyn crate::cameras::Camera>,
    ) -> Self {
        Self::build_for_view(scene, settings, layers, camera, None)
    }

    /// As [`Self::build_for_camera`], knowing the height of the image in
    /// pixels too — what [`RaytraceSettings::dicing_rate`] measures edges
    /// against.
    pub fn build_for_view(
        scene: &mut Scene,
        settings: &RaytraceSettings,
        layers: Layers,
        camera: Option<&dyn crate::cameras::Camera>,
        image_height: Option<u32>,
    ) -> Self {
        // The view to dice displacement by: the eye, and pixels per unit at
        // unit distance (perspective) or at all (orthographic).
        let dicing = match (camera, image_height) {
            (Some(cam), Some(h)) if settings.dicing_rate > 0.0 && h > 0 => {
                let p = cam.projection_matrix();
                let perspective = crate::core::RaycastCamera::from_camera(cam).perspective;
                let eye = Vector3::ZERO.apply_matrix4(&cam.view_matrix().invert());
                Some((eye, 0.5 * h as f32 * p.elements[5].abs(), perspective))
            }
            _ => None,
        };
        scene.update_world();
        if let Some(cam) = camera {
            scene.update_lods(cam.position(), cam.zoom());
        }
        let camera = camera.map(crate::core::RaycastCamera::from_camera);

        let mut out = RaytraceScene {
            world: World {
                background: v3(scene.background),
                background_alpha: scene.background_alpha,
                environment: scene.environment.clone(),
                environment_intensity: settings.environment_intensity,
                ambient: Vector3::ZERO,
                hemispheres: Vec::new(),
                mode: settings.background,
                env_faces: None,
                env_distribution: None,
                portals: Vec::new(),
                fog_color: v3(scene.fog.color),
                fog_mode: scene.fog.mode,
                fog_near: scene.fog.near,
                fog_far: scene.fog.far,
                fog_density: scene.fog.density,
            },
            ..Default::default()
        };

        let mut cache = TextureCache::new();
        // Materials are deduplicated by `Arc` identity, the same rule the GPU
        // renderer caches pipelines by — a hundred meshes sharing one material
        // produce one table entry and decode its textures once.
        // Keyed by the drawing object's path-tracing options too: a material
        // drawn by a shadow catcher and by an ordinary object is two slots.
        let mut material_slots: HashMap<(usize, ObjFlags), u32> = HashMap::new();
        let mut collected: Vec<CollectedMesh> = Vec::new();
        // Line sets to trace as curves: geometry, world matrix, material,
        // tag, flags and width.
        let mut curve_jobs = Vec::new();
        // Each collected mesh's light group and matte (`tag_of`).
        let mut collected_tags: Vec<ObjTag> = Vec::new();
        // And its path-tracing options, likewise.
        let mut collected_flags: Vec<ObjFlags> = Vec::new();
        // Area lights, to be laid down as emitting faces: the light, its
        // world matrix, its tags and options.
        let mut area_lights: Vec<(crate::lights::RectAreaLight, Matrix4, ObjTag, ObjFlags)> =
            Vec::new();
        // Instanced meshes' draws, for a geometry a copy.
        let mut instanced: Vec<InstancedDraw> = Vec::new();
        // A tint per collected draw, for instances copied out; white for the
        // rest (filled in as they are met).
        let mut collected_tints: Vec<Vector3> = Vec::new();
        let mut local_mesh_cache: MeshCache = HashMap::new();
        let light_layers = settings.light_layers;
        let (tags, crypto_names) = object_tags(scene, settings);
        out.crypto_ids = crypto_names
            .iter()
            .map(|n| {
                [
                    super::cryptomatte::crypto_id(&n.object),
                    super::cryptomatte::crypto_id(&n.asset),
                ]
            })
            .collect();
        out.crypto_names = crypto_names;
        out.medium = scene.medium.filter(|m| m.density > 0.0);
        out.volumes = scene
            .volumes
            .iter()
            .map(super::volumes::RtVolume::new)
            .filter(|v| v.majorant.iter().any(|&m| m > 0.0) || v.emits())
            .collect();
        let flags_of = object_flags(
            scene,
            &mut out.report.skipped,
            &mut out.decals,
            &mut cache,
            &mut out.measured,
        );

        // A sky dome, where the scene has no environment of its own: it is
        // the environment, and no surface.
        let mut sky: Option<crate::materials::SkyMaterial> = None;
        let sky_is_world = scene.environment.is_none();
        let root = scene.root;
        scene.arena.traverse_visible(root, &mut |id, obj| {
            if !layers.test(&obj.layers) {
                return;
            }
            let tag = tags.get(&id).copied().unwrap_or(NO_OBJ_TAG);
            let flags = flags_of.get(&id).copied().unwrap_or(DEFAULT_FLAGS);
            match &obj.kind {
                ObjectKind::Mesh(mesh) => {
                    // Morph targets are a vertex-shader stage in the raster
                    // path; here they are blended on the CPU, once — the
                    // shared pose every consumer draws.
                    let geom = mesh.posed_geometry();
                    for d in mesh.draws() {
                        if let (true, Material::Sky(m)) = (sky_is_world, d.material.as_ref()) {
                            sky.get_or_insert(*m);
                            continue;
                        }
                        collected.push((
                            geom.clone(),
                            obj.matrix_world,
                            d.material.clone(),
                            Some((d.start, d.end)),
                        ));
                        collected_tags.push(tag);
                        collected_flags.push(flags);
                    }
                }
                ObjectKind::SkinnedMesh(sm) => {
                    // Morphing then skinning, on the CPU, once, before the BVH
                    // is built over the deformed positions. Without
                    // joint/weight attributes the raster renderers (and the
                    // raycaster) draw the (morphed) rest pose; so does this.
                    let geom = sm.posed_geometry(&obj.matrix_world);
                    for d in sm.draws() {
                        collected.push((
                            geom.clone(),
                            obj.matrix_world,
                            d.material.clone(),
                            Some((d.start, d.end)),
                        ));
                        collected_tags.push(tag);
                        collected_flags.push(flags);
                    }
                }
                ObjectKind::InstancedMesh(im) => {
                    // Kept as one geometry and a transform a copy (below),
                    // unless its material rules that out.
                    let draws = crate::core::mesh_draws(&im.geometry, &im.material, &[]);
                    for d in &draws {
                        instanced.push(InstancedDraw {
                            geometry: im.geometry.clone(),
                            world: obj.matrix_world,
                            material: im.material.clone(),
                            span: Some((d.start, d.end)),
                            transforms: im.transforms.clone(),
                            colors: im.colors.iter().map(|c| v3(*c)).collect(),
                            tag,
                            flags,
                        });
                    }
                }
                ObjectKind::Light(light) => {
                    if !light_layers.test(&obj.layers) {
                        return;
                    }
                    match light {
                        Light::Ambient(l) => {
                            out.world.ambient = out.world.ambient + v3(l.color) * l.intensity;
                        }
                        Light::Hemisphere(l) => {
                            out.world.hemispheres.push(RtHemisphere {
                                sky: v3(l.sky_color) * l.intensity,
                                ground: v3(l.ground_color) * l.intensity,
                                up: transform_direction(&obj.matrix_world, Vector3::UP).normalize(),
                            });
                        }
                        Light::Directional(l) => {
                            // three.js resolves a directional light's direction as
                            // `normalize(target - position)` with the target at the
                            // origin by default; only when the light sits *at* the
                            // origin does its own `direction` field take over.
                            let pos = obj.world_position();
                            let d = Vector3::new(-pos.x, -pos.y, -pos.z);
                            let direction = if d.length_sq() > 1e-8 {
                                d.normalize()
                            } else {
                                transform_direction(&obj.matrix_world, l.direction).normalize()
                            };
                            out.lights.push(RtLight::Directional {
                                direction,
                                radiance: v3(l.color) * l.intensity,
                                angular_radius: settings.sun_angular_radius,
                            });
                        }
                        Light::Point(l) => out.lights.push(RtLight::Point {
                            position: obj.world_position(),
                            intensity: v3(l.color) * l.intensity,
                            radius: settings.light_radius,
                            distance: l.distance,
                            decay: l.decay,
                        }),
                        Light::Spot(l) => {
                            let position = obj.world_position();
                            let direction =
                                transform_direction(&obj.matrix_world, l.direction).normalize();
                            let cookie = l.map.as_ref().and_then(|map| cache.get(map)).map(|tex| {
                                let texture =
                                    match out.cookies.iter().position(|c| Arc::ptr_eq(c, &tex)) {
                                        Some(i) => i as u32,
                                        None => {
                                            out.cookies.push(tex);
                                            out.cookies.len() as u32 - 1
                                        }
                                    };
                                let [x, y, z, inv_tan] =
                                    crate::renderer::cookie_layers::cookie_projection(
                                        position, direction, l.angle,
                                    );
                                RtCookie {
                                    texture,
                                    right: Vector3::new(x, y, z),
                                    inv_tan,
                                }
                            });
                            out.lights.push(RtLight::Spot {
                                position,
                                direction,
                                intensity: v3(l.color) * l.intensity,
                                radius: settings.light_radius,
                                distance: l.distance,
                                decay: l.decay,
                                cos_outer: l.angle.cos(),
                                cos_inner: (l.angle * (1.0 - l.penumbra)).cos(),
                                cookie,
                            });
                        }
                        // A face a ray can hit, as Cycles's area lights are:
                        // reflected by chrome and glass, seen by the camera,
                        // importance-sampled with the emitters.
                        Light::RectArea(l) if l.portal => {
                            let m = &obj.matrix_world;
                            let p = RtPortal {
                                position: Vector3::ZERO.apply_matrix4(m),
                                right: transform_direction(
                                    m,
                                    Vector3::new(0.5 * l.width, 0.0, 0.0),
                                ),
                                up: transform_direction(m, Vector3::new(0.0, 0.5 * l.height, 0.0)),
                            };
                            if p.area() > 0.0 {
                                out.world.portals.push(p);
                            }
                        }
                        Light::RectArea(l) => {
                            area_lights.push((l.clone(), obj.matrix_world, tag, flags))
                        }
                    }
                    out.light_groups
                        .resize(out.lights.len(), (tag.tag & 0xff) as u8);
                    out.light_links.resize(out.lights.len(), flags.light_link());
                    // An IES profile on a point or spot light's object.
                    let profile = match (
                        light,
                        obj.path_trace.as_deref().and_then(|o| o.ies.as_ref()),
                    ) {
                        (Light::Point(_) | Light::Spot(_), Some(p)) => {
                            let at = match out.ies.iter().position(|q| Arc::ptr_eq(q, p)) {
                                Some(i) => i,
                                None => {
                                    out.ies.push(p.clone());
                                    out.ies.len() - 1
                                }
                            };
                            let axis = match out.lights.last() {
                                Some(RtLight::Spot { direction, .. }) => *direction,
                                _ => transform_direction(
                                    &obj.matrix_world,
                                    Vector3::new(0.0, -1.0, 0.0),
                                )
                                .normalize(),
                            };
                            Some((at as u32, axis))
                        }
                        _ => None,
                    };
                    out.light_profiles.resize(out.lights.len(), None);
                    if let (Some(p), Light::Point(_) | Light::Spot(_)) = (profile, light) {
                        *out.light_profiles.last_mut().unwrap() = Some(p);
                    }
                }
                ObjectKind::LineSegments(ls) => {
                    let width = line_width_for(&ls.material);
                    let source = line_span(&ls.geometry);
                    if settings.curves {
                        let material = ls.material.clone();
                        curve_jobs.push((source, obj.matrix_world, material, tag, flags, width));
                    } else if let Some(geom) = line_segment_quads(&source, &obj.matrix_world, width)
                    {
                        collected.push((geom, Matrix4::identity(), ls.material.clone(), None));
                        collected_tags.push(tag);
                        collected_flags.push(flags);
                    } else {
                        out.report.skipped.push(format!(
                            "'{}': line segments could not be expanded",
                            obj.name
                        ));
                    }
                }
                ObjectKind::Points(p) => {
                    let radius = point_radius_for(&p.material);
                    let source = point_span(&p.geometry);
                    if let Some(geom) = point_spheres(&source, &obj.matrix_world, radius) {
                        collected.push((geom, Matrix4::identity(), p.material.clone(), None));
                        collected_tags.push(tag);
                        collected_flags.push(flags);
                    } else {
                        out.report
                            .skipped
                            .push(format!("'{}': points could not be expanded", obj.name));
                    }
                }
                ObjectKind::Sprite(s) => {
                    let (rotation, size_attenuation) = match &*s.material {
                        Material::Sprite(m) => (m.rotation, m.size_attenuation),
                        _ => (0.0, true),
                    };
                    let geom = sprite_quads(
                        &obj.matrix_world,
                        s.center,
                        rotation,
                        size_attenuation,
                        camera.as_ref(),
                    );
                    if camera.is_some() {
                        out.camera_dependent = true;
                    }
                    collected.push((geom, Matrix4::identity(), s.material.clone(), None));
                    collected_tags.push(tag);
                    collected_flags.push(flags);
                }
                ObjectKind::Group => {}
                #[cfg(feature = "audio")]
                ObjectKind::Audio(_) => {}
            }
        });

        // Which instanced draws can be traced as instances: one geometry, a
        // transform a copy — all with two copies or more. A displaced one too:
        // displacement is in the geometry's space, so every copy's surface is
        // the same, tessellated once for the largest.
        let mut blas_jobs: Vec<(InstancedDraw, u32)> = Vec::new();
        for draw in instanced {
            let slot = material_slot(
                &mut out,
                &mut material_slots,
                &mut cache,
                &draw.material,
                draw.flags,
            );
            let flatten = draw.transforms.len() < 2;
            if flatten {
                for (k, t) in draw.transforms.iter().enumerate() {
                    collected.push((
                        draw.geometry.clone(),
                        draw.world.multiply(t),
                        draw.material.clone(),
                        draw.span,
                    ));
                    collected_tags.push(draw.tag);
                    collected_flags.push(draw.flags);
                    collected_tints.resize(collected.len() - 1, Vector3::ONE);
                    collected_tints.push(draw.colors.get(k).copied().unwrap_or(Vector3::ONE));
                }
            } else {
                blas_jobs.push((draw, slot));
            }
        }

        collected_tints.resize(collected.len(), Vector3::ONE);
        for ((((geometry, world, material, span), tag), flags), tint) in collected
            .into_iter()
            .zip(collected_tags)
            .zip(collected_flags)
            .zip(collected_tints)
        {
            let slot = material_slot(&mut out, &mut material_slots, &mut cache, &material, flags);
            let before = out.tris.len();
            let cache_key = (Arc::as_ptr(&geometry) as usize, slot, span);
            let mut mat = out.materials[slot as usize].clone();
            // Displacement finer than the mesh: split it until the map shows,
            // displace on the CPU with the normals recomputed from the moved
            // surface, and trace that instead (the material then displaces
            // nothing more).
            let view = dicing.map(|(eye, ppu, perspective)| crate::geometries::ViewDicing {
                eye: eye.apply_matrix4(&world.invert()),
                pixels_per_unit: ppu * stretch_of(&world),
                perspective,
                rate: settings.dicing_rate,
            });
            if view.is_some() && mat.displacement_map.is_some() {
                out.camera_dependent = true;
            }
            let (geometry, span) = match displace_finer(
                &geometry,
                span,
                &mut mat,
                stretch_of(&world),
                settings,
                view,
            ) {
                Some(displaced) => {
                    out.report.approximated.push(format!(
                        "displacement tessellated to {} triangles",
                        displaced.index.as_ref().map_or(0, |i| i.len() / 3)
                    ));
                    (displaced, None)
                }
                None => (geometry, span),
            };
            if world == Matrix4::identity() {
                if let Some((tris, shading)) = local_mesh_cache.get(&cache_key) {
                    out.tris.extend_from_slice(tris);
                    out.shading.extend_from_slice(shading);
                } else {
                    out.append_geometry(&geometry, &world, slot, &mat, span);
                    local_mesh_cache.insert(
                        cache_key,
                        (out.tris[before..].to_vec(), out.shading[before..].to_vec()),
                    );
                }
            } else {
                out.append_geometry(&geometry, &world, slot, &mat, span);
            }
            out.tri_tags.resize(out.tris.len(), tag.tag);
            if settings.cryptomatte {
                out.tri_crypto.resize(out.tris.len(), tag.crypto);
            }
            if tint != Vector3::ONE {
                for sh in &mut out.shading[before..] {
                    sh.colors = sh
                        .colors
                        .map(|c| Vector3::new(c.x * tint.x, c.y * tint.y, c.z * tint.z));
                }
            }
            if out.tris.len() > before {
                out.report.meshes += 1;
            }
        }

        for (light, world, tag, flags) in area_lights {
            out.append_area_light(&light, &world, tag, flags, &mut cache, settings);
        }

        if let Some(sky) = &sky {
            out.world.environment =
                Some(Arc::new(crate::extras::sky::sky_environment(sky, SKY_SIZE)));
            // The dome was what the camera saw behind everything.
            if out.world.mode == BackgroundMode::Color {
                out.world.mode = BackgroundMode::Environment;
            }
            out.report.approximated.push(
                "SkyMaterial: traced as the environment, by the model the raster renderers draw"
                    .into(),
            );
        }
        out.world.env_faces = out
            .world
            .environment
            .as_ref()
            .and_then(|c| decode_cube(c))
            .map(Box::new);
        // Built from the decoded faces, so it costs one pass over a 256x128
        // grid rather than a second decode. Only the *shape* matters, so
        // `environment_intensity` is deliberately left out: a constant factor
        // cannot change which direction is more likely.
        out.world.env_distribution = out
            .world
            .env_faces
            .as_ref()
            .and_then(|faces| EnvDistribution::build(|d| sample_cube(faces, d)));

        // The instanced geometries: each once, in its own space, after every
        // world-space triangle, with a BVH of its own; then a transform a copy
        // and a tree over the copies' bounds.
        out.flat_count = out.tris.len() as u32;
        // Geometry, material slot, span and tag: one BLAS each.
        type BlasKey = (usize, u32, Option<(u32, u32)>, ObjTag);
        let mut blas_of: HashMap<BlasKey, u32> = HashMap::new();
        for (draw, slot) in blas_jobs {
            let key = (
                Arc::as_ptr(&draw.geometry) as usize,
                slot,
                draw.span,
                draw.tag,
            );
            let blas = *blas_of.entry(key).or_insert_with(|| {
                let first = out.tris.len();
                let mut mat = out.materials[slot as usize].clone();
                // Fine enough for the copy that is largest on screen's terms:
                // the one stretched most.
                let stretch = draw
                    .transforms
                    .iter()
                    .map(|t| stretch_of(&draw.world.multiply(t)))
                    .fold(0.0f32, f32::max);
                let (geometry, span) = match displace_finer(
                    &draw.geometry,
                    draw.span,
                    &mut mat,
                    stretch,
                    settings,
                    None,
                ) {
                    Some(displaced) => {
                        out.report.approximated.push(format!(
                            "displacement tessellated to {} triangles, once for {} copies",
                            displaced.index.as_ref().map_or(0, |i| i.len() / 3),
                            draw.transforms.len()
                        ));
                        (displaced, None)
                    }
                    None => (draw.geometry.clone(), draw.span),
                };
                out.append_geometry(&geometry, &Matrix4::identity(), slot, &mat, span);
                out.tri_tags.resize(out.tris.len(), draw.tag.tag);
                if settings.cryptomatte {
                    out.tri_crypto.resize(out.tris.len(), draw.tag.crypto);
                }
                out.blases.push(RtBlas {
                    first: first as u32,
                    count: (out.tris.len() - first) as u32,
                    bvh: RtBvh::build(&out.tris[first..]),
                });
                (out.blases.len() - 1) as u32
            });
            if out.blases[blas as usize].count == 0 {
                continue;
            }
            for (k, t) in draw.transforms.iter().enumerate() {
                let world = draw.world.multiply(t);
                out.instances.push(RtInstance {
                    inv: world.invert(),
                    normal: Matrix3::normal_matrix(&world),
                    world,
                    blas,
                    color: draw.colors.get(k).copied().unwrap_or(Vector3::ONE),
                });
            }
            out.report.meshes += 1;
        }
        out.tlas = RtBvh::build(
            &out.instances
                .iter()
                .map(|i| {
                    let (lo, hi) = out.blases[i.blas as usize].bvh.bounds();
                    let (lo, hi) = transform_box(&i.world, lo, hi);
                    [lo, hi, (lo + hi) * 0.5]
                })
                .collect::<Vec<_>>(),
        );

        if settings.cryptomatte {
            out.tri_crypto.resize(out.tris.len(), NO_CRYPTO);
        }
        // Lines as curves: each segment's shading kept after every
        // triangle, where no tree reaches it.
        let mut segments = Vec::new();
        for (geometry, world, material, tag, flags, width) in curve_jobs {
            let slot = material_slot(&mut out, &mut material_slots, &mut cache, &material, flags);
            let added = super::curves::append_line_segments(
                &geometry,
                &world,
                width,
                slot,
                &mut out.tris,
                &mut out.shading,
                &mut segments,
            );
            out.tri_tags.resize(out.tris.len(), tag.tag);
            if settings.cryptomatte {
                out.tri_crypto.resize(out.tris.len(), tag.crypto);
            }
            out.report.meshes += (added > 0) as usize;
        }
        out.curves = super::curves::RtCurves::new(segments);
        out.shadows_all_opaque = !out.materials.iter().any(|m| m.is_shadow_transparent());
        out.shadows_filtered = out
            .materials
            .iter()
            .any(|m| m.visibility & VIS_SHADOW == 0 || m.link_blockers != NO_LINK)
            || out.light_links.iter().any(|l| l.blockers != NO_LINK);
        out.has_catchers = out.materials.iter().any(|m| m.shadow_catcher);
        out.build_emissive_set();
        out.use_light_tree = settings.light_tree;
        out.build_light_trees();
        out.bvh = RtBvh::build(&out.tris[..out.flat_count as usize]);

        out.report.triangles = out.tris.len();
        out.report.materials = out.materials.len();
        out.report.lights += out.lights.len();
        out.report.emissive_triangles = out.emissive.len();
        out.report.textures_decoded = cache.len();
        out
    }

    /// Total world-space extent, used to pick sensible ray epsilons and to
    /// normalise the depth AOV.
    pub fn bounds(&self) -> (Vector3, Vector3) {
        if self.curves.is_empty() {
            return self.triangle_bounds();
        }
        let (clo, chi) = self.curves.bounds();
        if self.flat_count == 0 && self.instances.is_empty() {
            return (clo, chi);
        }
        let (lo, hi) = self.triangle_bounds();
        (
            Vector3::new(lo.x.min(clo.x), lo.y.min(clo.y), lo.z.min(clo.z)),
            Vector3::new(hi.x.max(chi.x), hi.y.max(chi.y), hi.z.max(chi.z)),
        )
    }

    fn triangle_bounds(&self) -> (Vector3, Vector3) {
        let (lo, hi) = self.bvh.bounds();
        if self.instances.is_empty() {
            return (lo, hi);
        }
        let (ilo, ihi) = self.tlas.bounds();
        if self.flat_count == 0 {
            return (ilo, ihi);
        }
        (
            Vector3::new(lo.x.min(ilo.x), lo.y.min(ilo.y), lo.z.min(ilo.z)),
            Vector3::new(hi.x.max(ihi.x), hi.y.max(ihi.y), hi.z.max(ihi.z)),
        )
    }

    /// The closest hit along the ray in `[t_min, t_max)`, through the
    /// world-space triangles, every instance and the curves.
    pub fn intersect(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
    ) -> Option<RtHit> {
        let best = self.intersect_triangles(origin, dir, t_min, t_max);
        let far = best.map_or(t_max, |h| h.t);
        self.curve_hit(origin, dir, t_min, far).or(best)
    }

    /// The closest curve along the ray in `[t_min, t_max)`.
    pub(super) fn curve_hit(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
    ) -> Option<RtHit> {
        if self.curves.is_empty() {
            return None;
        }
        let found = self.curves.intersect(origin, dir, t_min, t_max)?;
        Some(self.curves.hit(found))
    }

    fn intersect_triangles(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
    ) -> Option<RtHit> {
        let flat = &self.tris[..self.flat_count as usize];
        let mut best = self.bvh.intersect(flat, origin, dir, t_min, t_max);
        if self.instances.is_empty() {
            return best;
        }
        let mut far = best.map_or(t_max, |h| h.t);
        self.tlas.visit(origin, dir, t_min, &mut far, |i, far| {
            let inst = &self.instances[i as usize];
            let blas = &self.blases[inst.blas as usize];
            let tris = &self.tris[blas.first as usize..(blas.first + blas.count) as usize];
            // The same ray in the instance's space: `t` means the same there,
            // since the direction is transformed and not renormalised.
            let o = origin.apply_matrix4(&inst.inv);
            let d = transform_direction(&inst.inv, dir);
            if let Some(h) = blas.bvh.intersect(tris, o, d, t_min, *far) {
                *far = h.t;
                best = Some(RtHit {
                    triangle: h.triangle + blas.first,
                    instance: i,
                    ..h
                });
            }
            false
        });
        best
    }

    /// Whether anything blocks the ray in `[t_min, t_max)`.
    pub fn occluded(&self, origin: Vector3, dir: Vector3, t_min: f32, t_max: f32) -> bool {
        self.occluded_where(origin, dir, t_min, t_max, |_| true)
    }

    /// As [`Self::occluded`], counting only the triangles (indices into
    /// `tris`) for which `blocks` says so.
    pub fn occluded_where(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
        blocks: impl Fn(u32) -> bool,
    ) -> bool {
        let flat = &self.tris[..self.flat_count as usize];
        if self
            .bvh
            .occluded_where(flat, origin, dir, t_min, t_max, &blocks)
        {
            return true;
        }
        if !self.curves.is_empty()
            && self
                .curves
                .occluded_where(origin, dir, t_min, t_max, &blocks)
        {
            return true;
        }
        let mut hit = false;
        let mut far = t_max;
        self.tlas.visit(origin, dir, t_min, &mut far, |i, _| {
            let inst = &self.instances[i as usize];
            let blas = &self.blases[inst.blas as usize];
            let tris = &self.tris[blas.first as usize..(blas.first + blas.count) as usize];
            let o = origin.apply_matrix4(&inst.inv);
            let d = transform_direction(&inst.inv, dir);
            hit = blas
                .bvh
                .occluded_where(tris, o, d, t_min, t_max, |t| blocks(t + blas.first));
            hit
        });
        hit
    }

    /// Every hit along the ray in `[t_min, t_max)`, nearest first.
    pub fn intersect_all(
        &self,
        origin: Vector3,
        dir: Vector3,
        t_min: f32,
        t_max: f32,
        out: &mut Vec<RtHit>,
    ) {
        let flat = &self.tris[..self.flat_count as usize];
        out.clear();
        self.bvh
            .append_all(flat, origin, dir, t_min, t_max, 0, NO_INSTANCE, out);
        let mut far = t_max;
        self.tlas.visit(origin, dir, t_min, &mut far, |i, _| {
            let inst = &self.instances[i as usize];
            let blas = &self.blases[inst.blas as usize];
            let tris = &self.tris[blas.first as usize..(blas.first + blas.count) as usize];
            let o = origin.apply_matrix4(&inst.inv);
            let d = transform_direction(&inst.inv, dir);
            blas.bvh
                .append_all(tris, o, d, t_min, t_max, blas.first, i, out);
            false
        });
        if !self.curves.is_empty() {
            let mut met = Vec::new();
            self.curves
                .intersect_all(origin, dir, t_min, t_max, &mut met);
            out.extend(met.into_iter().map(|m| self.curves.hit(m)));
        }
        out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    }

    /// Triangle `triangle`'s corners in world space, as hit through
    /// `instance` (`NO_INSTANCE` for a world-space one).
    pub fn world_triangle(&self, triangle: u32, instance: u32) -> [Vector3; 3] {
        let t = self.tris[triangle as usize];
        match self.instances.get(instance as usize) {
            None => t,
            Some(i) => t.map(|p| p.apply_matrix4(&i.world)),
        }
    }

    /// The tint of `instance` (white for a world-space triangle).
    pub fn instance_color(&self, instance: u32) -> Vector3 {
        self.instances
            .get(instance as usize)
            .map_or(Vector3::ONE, |i| i.color)
    }

    /// A normal of triangle `triangle`'s, from its space to the world's.
    pub fn world_normal(&self, n: Vector3, instance: u32) -> Vector3 {
        match self.instances.get(instance as usize) {
            None => n,
            Some(i) => {
                let e = &i.normal.elements;
                Vector3::new(
                    e[0] * n.x + e[3] * n.y + e[6] * n.z,
                    e[1] * n.x + e[4] * n.y + e[7] * n.z,
                    e[2] * n.x + e[5] * n.y + e[8] * n.z,
                )
            }
        }
    }

    /// Length of the scene's diagonal, or 1 for an empty scene.
    pub fn scale(&self) -> f32 {
        let (min, max) = self.bounds();
        let d = (max - min).length();
        if d.is_finite() && d > 0.0 {
            d
        } else {
            1.0
        }
    }

    /// True when at least one thing can put light into the scene. A scene that
    /// fails this renders black however many samples you throw at it.
    pub fn has_light(&self) -> bool {
        !self.lights.is_empty() || !self.emissive.is_empty() || !self.world.is_black()
    }

    /// Append the triangles of `geometry` under `world`. `span` is a draw's
    /// `start..end` of the index (vertices, unindexed): the triangles
    /// `j = start, start + 3, …` with `j + 3 <= end`, which is what the GPU
    /// rasterises for that draw. `None` is every triangle.
    /// An area light's face: its triangles in the world, wound to face the
    /// way it emits, with a material of its own (one per light — its colour,
    /// map, spread and options are its own).
    fn append_area_light(
        &mut self,
        light: &crate::lights::RectAreaLight,
        world: &Matrix4,
        tag: ObjTag,
        flags: ObjFlags,
        cache: &mut TextureCache,
        settings: &RaytraceSettings,
    ) {
        let mut m = RtMaterial {
            base_color: Vector3::ZERO,
            roughness: 1.0,
            emission: v3(light.color) * light.intensity,
            emissive_map: light.map.as_ref().and_then(|t| cache.get(t)),
            area_light: true,
            spread: light.spread.clamp(0.0, std::f32::consts::PI),
            ..Default::default()
        };
        flags.apply(&mut m);
        // A light casts no shadow, and is neither a catcher nor a holdout.
        m.visibility &= !VIS_SHADOW;
        m.shadow_catcher = false;
        m.holdout = false;
        if !m.is_emissive() {
            return;
        }
        // The way it emits, local −Z, in the world — what the winding must
        // agree with whatever the matrix does to handedness.
        let right = transform_direction(world, Vector3::new(1.0, 0.0, 0.0));
        let up = transform_direction(world, Vector3::new(0.0, 1.0, 0.0));
        let facing = -right.cross(up);
        if facing.length_sq() <= 0.0 {
            return;
        }
        let normal = facing.normalize();
        self.materials.push(m);
        let slot = (self.materials.len() - 1) as u32;
        let before = self.tris.len();
        for tri in area_light_triangles(light) {
            let mut p = tri.map(|(p, _)| p.apply_matrix4(world));
            let mut uv = tri.map(|(_, uv)| uv);
            if (p[1] - p[0]).cross(p[2] - p[0]).dot(normal) < 0.0 {
                p.swap(1, 2);
                uv.swap(1, 2);
            }
            self.tris.push(p);
            self.shading.push(TriShading {
                normals: [normal; 3],
                uvs: uv,
                colors: [Vector3::ONE; 3],
                material: slot,
            });
        }
        self.tri_tags.resize(self.tris.len(), tag.tag);
        if settings.cryptomatte {
            self.tri_crypto.resize(self.tris.len(), tag.crypto);
        }
        if self.tris.len() > before {
            self.report.lights += 1;
        }
    }

    fn append_geometry(
        &mut self,
        geometry: &crate::core::BufferGeometry,
        world: &Matrix4,
        material: u32,
        mat: &RtMaterial,
        span: Option<(u32, u32)>,
    ) {
        let Some(pos) = geometry.get_attribute("position") else {
            return;
        };
        if pos.item_size < 3 {
            return;
        }
        let vertex_count = pos.count();
        let normal_attr = geometry
            .get_attribute("normal")
            .filter(|a| a.item_size >= 3);
        let uv_attr = geometry.get_attribute("uv").filter(|a| a.item_size >= 2);
        let normal_matrix = Matrix3::normal_matrix(world);

        let read_pos = |i: usize, uv: Vector2, n: Vector3| -> Vector3 {
            let b = i * pos.item_size;
            let mut p = Vector3::new(pos.array[b], pos.array[b + 1], pos.array[b + 2]);
            if let Some(map) = &mat.displacement_map {
                let h = map.sample(uv)[0] * mat.displacement_scale + mat.displacement_bias;
                p = p + n * h;
            }
            p.apply_matrix4(world)
        };
        let read_normal = |i: usize| -> Option<Vector3> {
            let a = normal_attr?;
            let b = i * a.item_size;
            let n = Vector3::new(a.array[b], a.array[b + 1], a.array[b + 2]);
            Some(apply_matrix3(&normal_matrix, n))
        };
        // Vertex colours, if the geometry supplied them. White otherwise, so a
        // geometry without the attribute multiplies through unchanged.
        let color_attr = geometry
            .attributes
            .get("color")
            .filter(|a| a.item_size >= 3);
        let read_color = |i: usize| -> Vector3 {
            match color_attr {
                Some(a) => {
                    let b = i * a.item_size;
                    Vector3::new(a.array[b], a.array[b + 1], a.array[b + 2])
                }
                None => Vector3::new(1.0, 1.0, 1.0),
            }
        };
        let read_uv = |i: usize| -> Vector2 {
            match uv_attr {
                Some(a) => {
                    let b = i * a.item_size;
                    Vector2::new(a.array[b], a.array[b + 1])
                }
                None => Vector2::new(0.0, 0.0),
            }
        };

        let push = |a: usize, b: usize, c: usize, s: &mut Self| {
            if a >= vertex_count || b >= vertex_count || c >= vertex_count {
                return;
            }
            let uvs = [read_uv(a), read_uv(b), read_uv(c)];
            let colors = [read_color(a), read_color(b), read_color(c)];
            let n = match (read_normal(a), read_normal(b), read_normal(c)) {
                (Some(na), Some(nb), Some(nc)) => [na, nb, nc],
                _ => {
                    let p0 = Vector3::new(
                        pos.array[a * pos.item_size],
                        pos.array[a * pos.item_size + 1],
                        pos.array[a * pos.item_size + 2],
                    )
                    .apply_matrix4(world);
                    let p1 = Vector3::new(
                        pos.array[b * pos.item_size],
                        pos.array[b * pos.item_size + 1],
                        pos.array[b * pos.item_size + 2],
                    )
                    .apply_matrix4(world);
                    let p2 = Vector3::new(
                        pos.array[c * pos.item_size],
                        pos.array[c * pos.item_size + 1],
                        pos.array[c * pos.item_size + 2],
                    )
                    .apply_matrix4(world);
                    let face = (p1 - p0).cross(p2 - p0);
                    if face.length_sq() <= 0.0 {
                        return;
                    }
                    let face = face.normalize();
                    [face; 3]
                }
            };
            let p = [
                read_pos(a, uvs[0], n[0]),
                read_pos(b, uvs[1], n[1]),
                read_pos(c, uvs[2], n[2]),
            ];
            let face = (p[1] - p[0]).cross(p[2] - p[0]);
            if face.length_sq() <= 0.0 || !face.x.is_finite() {
                return;
            }
            let face = face.normalize();
            let nn = [
                normalize_or(n[0], face),
                normalize_or(n[1], face),
                normalize_or(n[2], face),
            ];
            s.tris.push(p);
            s.shading.push(TriShading {
                normals: nn,
                uvs,
                colors,
                material,
            });
        };

        let count = match &geometry.index {
            Some(idx) => idx.len(),
            None => vertex_count,
        };
        let (start, end) = match span {
            Some((s, e)) => (s as usize, (e as usize).min(count)),
            None => (0, count),
        };
        let mut j = start;
        while j + 3 <= end {
            match &geometry.index {
                Some(idx) => push(
                    idx[j] as usize,
                    idx[j + 1] as usize,
                    idx[j + 2] as usize,
                    self,
                ),
                None => push(j, j + 1, j + 2, self),
            }
            j += 3;
        }
    }

    /// The light trees: analytic lights with a position by their bounds,
    /// intensity and emission cone (a spot's by its outer angle, a rect's by
    /// its face; a profiled light's is all directions); emitter entries by
    /// their world bounds and weight, a one-sided area light's face as its
    /// cone. Directional lights stay out.
    fn build_light_trees(&mut self) {
        use super::light_tree::{Cone, LightItem, LightTree};
        let mut items = Vec::new();
        self.tree_lights.clear();
        self.distant_lights.clear();
        for (i, l) in self.lights.iter().enumerate() {
            let profiled = self.light_profiles.get(i).is_some_and(|p| p.is_some());
            let item = match *l {
                RtLight::Directional { .. } => None,
                RtLight::Point {
                    position,
                    intensity,
                    radius,
                    ..
                } => {
                    let r = Vector3::new(radius, radius, radius);
                    Some(LightItem {
                        min: position - r,
                        max: position + r,
                        energy: luminance(intensity),
                        cone: Cone::SPHERE,
                    })
                }
                RtLight::Spot {
                    position,
                    direction,
                    intensity,
                    radius,
                    cos_outer,
                    ..
                } => {
                    let r = Vector3::new(radius, radius, radius);
                    let cone = if profiled {
                        Cone::SPHERE
                    } else {
                        Cone {
                            axis: direction.normalize(),
                            theta_o: 0.0,
                            theta_e: cos_outer.clamp(-1.0, 1.0).acos(),
                        }
                    };
                    Some(LightItem {
                        min: position - r,
                        max: position + r,
                        energy: luminance(intensity),
                        cone,
                    })
                }
                RtLight::Rect {
                    position,
                    right,
                    up,
                    radiance,
                } => {
                    let corners = [
                        position + right + up,
                        position + right - up,
                        position - right + up,
                        position - right - up,
                    ];
                    let min = corners.iter().fold(corners[0], |a, &c| a.min(c));
                    let max = corners.iter().fold(corners[0], |a, &c| a.max(c));
                    let face = right.cross(up);
                    let area = 4.0 * face.length();
                    Some(LightItem {
                        min,
                        max,
                        energy: luminance(radiance) * area,
                        cone: Cone::surface(face.normalize()),
                    })
                }
            };
            match item {
                Some(it) if it.energy > 0.0 && it.energy.is_finite() => {
                    items.push(it);
                    self.tree_lights.push(i as u32);
                }
                Some(_) => {}
                None => self.distant_lights.push(i as u32),
            }
        }
        self.light_tree = LightTree::build(&items);

        let total = self.emissive.total_weight;
        let mut items = Vec::with_capacity(self.emissive.tris.len());
        let mut prev = 0.0f32;
        for e in &self.emissive.tris {
            let energy = ((e.cdf - prev) * total).max(0.0);
            prev = e.cdf;
            let mut min = Vector3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
            let mut max = -min;
            let cone = if e.triangle != COPY_ENTRY {
                let t = self.tris[e.triangle as usize];
                for p in t {
                    min = min.min(p);
                    max = max.max(p);
                }
                let m = &self.materials[self.shading[e.triangle as usize].material as usize];
                let face = (t[1] - t[0]).cross(t[2] - t[0]);
                if m.area_light && face.length_sq() > 0.0 {
                    Cone::surface(face.normalize())
                } else {
                    Cone::SPHERE
                }
            } else {
                let c = self.emissive.copies[e.instance as usize];
                for l in &self.emissive.local[c.first as usize..(c.first + c.count) as usize] {
                    for p in self.world_triangle(l.triangle, e.instance) {
                        min = min.min(p);
                        max = max.max(p);
                    }
                }
                Cone::SPHERE
            };
            items.push(LightItem {
                min,
                max,
                energy,
                cone,
            });
        }
        self.emissive_tree = LightTree::build(&items);
    }

    /// Pick an analytic light for point `p`: its index in `lights`, and the
    /// probability of the pick. Distant lights uniformly, with their share
    /// of the count; the rest by the light tree — or, with it off or nothing
    /// in it able to light `p`, everything uniformly.
    pub fn pick_light(&self, p: Vector3, rand: &mut impl FnMut() -> f32) -> Option<(usize, f32)> {
        let n = self.lights.len();
        if n == 0 {
            return None;
        }
        let tree_live = self.use_light_tree
            && !self.light_tree.is_empty()
            && self.light_tree.importance(0, p) > 0.0;
        if !tree_live {
            if self.use_light_tree && !self.distant_lights.is_empty() {
                // Only the distant ones can light it.
                let k = self.distant_lights.len();
                let i = ((rand() * k as f32) as usize).min(k - 1);
                return Some((self.distant_lights[i] as usize, 1.0 / k as f32));
            }
            if self.use_light_tree {
                return None;
            }
            let i = ((rand() * n as f32) as usize).min(n - 1);
            return Some((i, 1.0 / n as f32));
        }
        let q = self.distant_lights.len() as f32
            / (self.distant_lights.len() + self.tree_lights.len()) as f32;
        if rand() < q {
            let k = self.distant_lights.len();
            let i = ((rand() * k as f32) as usize).min(k - 1);
            return Some((self.distant_lights[i] as usize, q / k as f32));
        }
        let (item, pdf) = self.light_tree.sample(p, rand)?;
        Some((self.tree_lights[item as usize] as usize, (1.0 - q) * pdf))
    }

    /// Pick an emitting triangle for point `p` ([`EmissiveSet::sample`] by
    /// the light tree when it is on): it, and the probability of the pick.
    pub fn pick_emitter(
        &self,
        p: Vector3,
        rand: &mut impl FnMut() -> f32,
    ) -> Option<(EmitterPick, f32)> {
        if !self.use_light_tree || self.emissive_tree.is_empty() {
            return self.emissive.sample(rand());
        }
        let (entry, p_entry) = self.emissive_tree.sample(p, rand)?;
        let (pick, p_local) = self.emissive.pick_in_entry(entry as usize, rand());
        Some((pick, (p_entry * p_local).max(1e-12)))
    }

    /// The probability [`Self::pick_emitter`] picks triangle `tri` through
    /// copy `instance` for point `p`.
    pub fn emitter_probability(&self, tri: u32, instance: u32, p: Vector3) -> f32 {
        if !self.use_light_tree || self.emissive_tree.is_empty() {
            return self.emissive.probability_of(tri, instance);
        }
        match self.emissive.entry_of(tri, instance) {
            Some((entry, p_local)) => self.emissive_tree.pdf(entry, p) * p_local,
            None => 0.0,
        }
    }

    fn build_emissive_set(&mut self) {
        let mut slot_of = vec![u32::MAX; self.tris.len()];
        let mut tris: Vec<EmissiveTri> = Vec::new();
        let mut total = 0.0f32;
        // A triangle's radiance weight, before its (world) area.
        let weight = |s: &Self, i: usize| -> f32 {
            let m = &s.materials[s.shading[i].material as usize];
            // A textured emitter is weighted by its constant term alone. The
            // map only attenuates it, so this over-weights a mostly-black map
            // — which costs a little importance-sampling quality and nothing
            // in correctness, since the estimator divides by whatever density
            // it used.
            if m.is_emissive() {
                luminance(m.emission)
            } else {
                0.0
            }
        };
        let area = |t: [Vector3; 3]| 0.5 * (t[1] - t[0]).cross(t[2] - t[0]).length();
        // World-space emitters, one entry each.
        for i in 0..self.flat_count as usize {
            let w = weight(self, i) * area(self.tris[i]);
            if w.is_nan() || w <= 0.0 {
                continue;
            }
            total += w;
            slot_of[i] = tris.len() as u32;
            tris.push(EmissiveTri {
                triangle: i as u32,
                instance: NO_INSTANCE,
                area: area(self.tris[i]),
                cdf: total,
            });
        }
        // Each instanced geometry's emitters, weighted in its own space; then
        // an entry a copy, weighted by its emitters' area in the world.
        let mut local: Vec<LocalEmitter> = Vec::new();
        let mut ranges: Vec<(u32, u32)> = Vec::with_capacity(self.blases.len());
        for b in &self.blases {
            let first = local.len() as u32;
            let mut sum = 0.0f32;
            for i in b.first..b.first + b.count {
                let w = weight(self, i as usize) * area(self.tris[i as usize]);
                if w > 0.0 {
                    sum += w;
                    slot_of[i as usize] = local.len() as u32;
                    local.push(LocalEmitter {
                        triangle: i,
                        cdf: sum,
                    });
                }
            }
            for l in &mut local[first as usize..] {
                l.cdf /= sum;
            }
            if let Some(last) = local[first as usize..].last_mut() {
                last.cdf = 1.0;
            }
            ranges.push((first, local.len() as u32 - first));
        }
        let mut copies = Vec::with_capacity(self.instances.len());
        for k in 0..self.instances.len() {
            let (first, count) = ranges[self.instances[k].blas as usize];
            let mut c = CopyEmitters {
                entry: u32::MAX,
                first,
                count,
            };
            let (mut w, mut a) = (0.0f32, 0.0f32);
            for l in &local[first as usize..(first + count) as usize] {
                let ta = area(self.world_triangle(l.triangle, k as u32));
                w += weight(self, l.triangle as usize) * ta;
                a += ta;
            }
            if w > 0.0 {
                total += w;
                c.entry = tris.len() as u32;
                tris.push(EmissiveTri {
                    triangle: COPY_ENTRY,
                    instance: k as u32,
                    area: a,
                    cdf: total,
                });
            }
            copies.push(c);
        }
        if total > 0.0 {
            for e in &mut tris {
                e.cdf /= total;
            }
            // Guard the search: floating-point division can leave the last
            // entry a hair under 1, and a u of 0.9999999 would then fall off
            // the end.
            if let Some(last) = tris.last_mut() {
                last.cdf = 1.0;
            }
        }
        self.emissive = EmissiveSet {
            tris,
            local,
            copies,
            slot_of,
            total_weight: total,
        };
    }
}

/// How far `world` stretches a unit length at most: its axes' longest.
fn stretch_of(world: &Matrix4) -> f32 {
    let e = &world.elements;
    [0usize, 4, 8]
        .iter()
        .map(|&c| Vector3::new(e[c], e[c + 1], e[c + 2]).length())
        .fold(0.0f32, f32::max)
        .max(1e-9)
}

/// Displacement finer than the mesh (`RaytraceSettings::displacement_edge`):
/// split `geometry` until the map shows at edges of about that length in the
/// world — `stretch` being how far its placement stretches it — displace it
/// on the CPU with the normals recomputed from the moved surface, and take
/// the map off `material`, which then displaces nothing more. `None` when
/// there is nothing to do.
fn displace_finer(
    geometry: &Arc<crate::core::BufferGeometry>,
    span: Option<(u32, u32)>,
    material: &mut RtMaterial,
    stretch: f32,
    settings: &RaytraceSettings,
    view: Option<crate::geometries::ViewDicing>,
) -> Option<Arc<crate::core::BufferGeometry>> {
    if settings.displacement_edge <= 0.0 && view.is_none() {
        return None;
    }
    let map = material.displacement_map.as_ref()?;
    let edge = settings.displacement_edge / stretch;
    let options = crate::geometries::TessellateOptions {
        max_edge: edge * 8.0,
        tolerance: edge * 0.25,
        scale: material.displacement_scale,
        view,
        // Dicing by the view keeps halving edges near the camera; depth is
        // bounded by the triangle cap instead.
        max_depth: if view.is_some() { 16 } else { 10 },
        ..Default::default()
    };
    let dense = crate::geometries::displacement::tessellate_cpu(geometry, span, map, &options);
    let displaced = crate::geometries::displacement::displace_cpu(
        &dense,
        map,
        material.displacement_scale,
        material.displacement_bias,
    );
    material.displacement_map = None;
    Some(Arc::new(displaced))
}

/// Map a three.js material onto the principled surface the tracer integrates.
/// The second return value is a note for [`crate::raytrace::scene::BuildReport::approximated`] when the
/// mapping involved a judgement call.
fn convert_material(material: &Material, cache: &mut TextureCache) -> (RtMaterial, Option<String>) {
    let mut tex = |t: &Option<Arc<crate::textures::Texture>>| t.as_ref().and_then(|t| cache.get(t));
    match material {
        Material::Standard(m) => (
            RtMaterial {
                base_color: v3(m.color),
                base_color_map: tex(&m.map),
                opacity: m.opacity,
                roughness: m.roughness,
                roughness_map: tex(&m.roughness_map),
                metallic: m.metalness,
                metallic_map: tex(&m.metalness_map),
                emission: v3(m.emissive) * m.emissive_intensity,
                emissive_map: tex(&m.emissive_map),
                normal_map: tex(&m.normal_map),
                normal_scale: m.normal_scale,
                displacement_map: tex(&m.displacement_map),
                displacement_scale: m.displacement_scale,
                displacement_bias: m.displacement_bias,
                ..Default::default()
            },
            None,
        ),
        Material::Physical(m) => (
            RtMaterial {
                base_color: v3(m.color),
                base_color_map: tex(&m.map),
                opacity: m.opacity,
                roughness: m.roughness,
                roughness_map: tex(&m.roughness_map),
                metallic: m.metalness,
                metallic_map: tex(&m.metalness_map),
                emission: v3(m.emissive) * m.emissive_intensity,
                emissive_map: tex(&m.emissive_map),
                normal_map: tex(&m.normal_map),
                normal_scale: m.normal_scale,
                transmission: m.transmission,
                ior: m.ior,
                attenuation_color: v3(m.attenuation_color),
                attenuation_distance: m.attenuation_distance,
                clearcoat: m.clearcoat,
                clearcoat_roughness: m.clearcoat_roughness,
                clearcoat_tint: v3(m.clearcoat_tint),
                diffuse_transmission: m.diffuse_transmission,
                diffuse_transmission_color: v3(m.diffuse_transmission_color),
                diffuse_transmission_map: tex(&m.diffuse_transmission_map),
                diffuse_transmission_color_map: tex(&m.diffuse_transmission_color_map),
                anisotropy: m.anisotropy,
                anisotropy_rotation: m.anisotropy_rotation,
                sheen: m.sheen,
                sheen_color: v3(m.sheen_color),
                sheen_roughness: m.sheen_roughness,
                iridescence: m.iridescence,
                iridescence_ior: m.iridescence_ior,
                iridescence_thickness: m.iridescence_thickness_range[1],
                iridescence_thickness_map: tex(&m.iridescence_thickness_map),
                dispersion: m.dispersion,
                subsurface: m.subsurface,
                subsurface_radius: m.subsurface_radius,
                thin_walled: m.transmission > 0.0 && m.thickness <= 0.0,
                displacement_map: tex(&m.displacement_map),
                displacement_scale: m.displacement_scale,
                displacement_bias: m.displacement_bias,
                ..Default::default()
            },
            unsupported_physical(m),
        ),
        Material::Lambert(m) => (
            RtMaterial {
                base_color: v3(m.color),
                opacity: m.opacity,
                roughness: 1.0,
                metallic: 0.0,
                emission: v3(m.emissive),
                ..Default::default()
            },
            None,
        ),
        Material::Phong(m) => {
            // Blinn-Phong's exponent and GGX's roughness describe the same lobe
            // width differently. Equating the two at their half-widths gives
            // α = sqrt(2 / (shininess + 2)), and roughness is sqrt(α).
            let alpha = (2.0 / (m.shininess.max(0.0) + 2.0)).sqrt();
            (
                RtMaterial {
                    base_color: v3(m.color),
                    opacity: m.opacity,
                    roughness: alpha.sqrt().clamp(0.02, 1.0),
                    metallic: 0.0,
                    specular_tint: v3(m.specular),
                    emission: v3(m.emissive),
                    ..Default::default()
                },
                Some(format!(
                    "MeshPhongMaterial: shininess {} mapped to GGX roughness {:.3}, and `specular` \
                     becomes the dielectric F0 tint",
                    m.shininess,
                    alpha.sqrt()
                )),
            )
        }
        Material::Toon(m) => (
            RtMaterial {
                base_color: v3(m.color),
                opacity: m.opacity,
                roughness: 1.0,
                ..Default::default()
            },
            Some("MeshToonMaterial: the ramp is a raster effect; traced as a matte diffuse surface"
                .into()),
        ),
        Material::Matcap(m) => (
            RtMaterial {
                base_color: v3(m.color),
                opacity: m.opacity,
                roughness: 0.5,
                ..Default::default()
            },
            Some(
                "MeshMatcapMaterial: the capture bakes in a light rig; traced as a mid-gloss dielectric"
                    .into(),
            ),
        ),
        Material::Basic(m) => (
            RtMaterial {
                base_color: Vector3::ZERO,
                // The map lands in both slots: it colours the emission, and its
                // alpha is what the cutout test reads.
                base_color_map: tex(&m.map),
                emission: v3(m.color),
                emissive_map: tex(&m.map),
                opacity: m.opacity,
                alpha_test: m.alpha_test,
                unlit: true,
                ..Default::default()
            },
            Some(
                "MeshBasicMaterial: unlit, so traced as a pure emitter of its own colour — it lights the scene"
                    .into(),
            ),
        ),
        Material::Mirror(m) => (
            RtMaterial {
                base_color: v3(m.color),
                roughness: 0.0,
                metallic: 1.0,
                ..Default::default()
            },
            Some("MirrorMaterial: traced as a smooth metal instead of a projected render target".into()),
        ),
        Material::Normal(_) => (
            RtMaterial {
                base_color: Vector3::new(0.5, 0.5, 0.5),
                roughness: 1.0,
                ..Default::default()
            },
            Some("MeshNormalMaterial: a debug view with no BSDF; traced as 50% grey".into()),
        ),
        Material::Depth(_) => (
            RtMaterial {
                base_color: Vector3::new(0.5, 0.5, 0.5),
                roughness: 1.0,
                ..Default::default()
            },
            Some("MeshDepthMaterial: a debug view with no BSDF; traced as 50% grey".into()),
        ),
        // A line material is unlit by definition — that is what
        // `LineBasicMaterial` means, and what the raster path does with it. It
        // was traced as a plain diffuse surface, which in a scene with no
        // lights resolves to black: the geometry is present, gets hit, and
        // returns nothing. Emitting its own colour instead matches the raster
        // result and needs no light to be visible.
        Material::Line(m) => (
            RtMaterial {
                base_color: Vector3::ZERO,
                emission: Vector3::new(
                    m.color.r * m.opacity.max(0.0),
                    m.color.g * m.opacity.max(0.0),
                    m.color.b * m.opacity.max(0.0),
                ),
                unlit: true,
                ..Default::default()
            },
            Some("line material: traced as unlit emission, as the raster path draws it".into()),
        ),
        // Points and sprites are unlit too, for the same reason lines are: the
        // raster path draws them as flat colour, and tracing them as diffuse
        // makes them black in any scene without lights.
        Material::Points(m) => (
            RtMaterial {
                base_color: Vector3::ZERO,
                emission: Vector3::new(
                    m.color.r * m.opacity.max(0.0),
                    m.color.g * m.opacity.max(0.0),
                    m.color.b * m.opacity.max(0.0),
                ),
                unlit: true,
                ..Default::default()
            },
            Some("points material: traced as unlit emission, as the raster path draws it".into()),
        ),
        Material::Sprite(m) => (
            RtMaterial {
                base_color: Vector3::ZERO,
                emission: Vector3::new(
                    m.color.r * m.opacity.max(0.0),
                    m.color.g * m.opacity.max(0.0),
                    m.color.b * m.opacity.max(0.0),
                ),
                unlit: true,
                ..Default::default()
            },
            Some("sprite material: traced as unlit emission, as the raster path draws it".into()),
        ),
        // A distance material is a depth debug view, not a surface.
        Material::Distance(_) => (
            RtMaterial {
                base_color: Vector3::new(0.8, 0.8, 0.8),
                ..Default::default()
            },
            Some("distance material on a mesh: traced as a plain diffuse surface".into()),
        ),
        Material::Sky(_) => (
            RtMaterial {
                base_color: Vector3::ZERO,
                emission: Vector3::new(0.4, 0.6, 1.0),
                unlit: true,
                ..Default::default()
            },
            Some(
                "SkyMaterial: the Preetham model is not evaluated here; traced as a flat blue emitter"
                    .into(),
            ),
        ),
        Material::Atmosphere(_) => (
            RtMaterial {
                base_color: Vector3::new(0.6, 0.75, 1.0),
                transmission: 1.0,
                ior: 1.0003,
                roughness: 0.0,
                ..Default::default()
            },
            Some(
                "AtmosphereMaterial: analytic scattering is not evaluated here; traced as a clear tinted shell"
                    .into(),
            ),
        ),
        Material::Shader(_) => (
            RtMaterial {
                base_color: Vector3::new(0.8, 0.8, 0.8),
                roughness: 0.8,
                ..Default::default()
            },
            Some(
                "ShaderMaterial: custom WGSL cannot run on the CPU tracer; traced as a rough dielectric"
                    .into(),
            ),
        ),
    }
}

/// Name the `MeshPhysicalMaterial` features this BSDF does not model, or `None`
/// if the material uses none of them.
fn unsupported_physical(_m: &crate::materials::PhysicalMaterial) -> Option<String> {
    None
}

/// A `LineSegments` geometry cut to its draw range (three.js draws lines
/// over `drawRange` too): the same geometry when the range covers it, else a
/// copy whose index is the range.
fn line_span(g: &Arc<crate::core::BufferGeometry>) -> Arc<crate::core::BufferGeometry> {
    let Some((start, end)) = g.draw_span(None) else {
        let mut empty = (**g).clone();
        empty.set_index(Vec::new());
        return Arc::new(empty);
    };
    if start == 0 && end as usize == g.draw_count() {
        return g.clone();
    }
    let idx: Vec<u32> = match &g.index {
        Some(idx) => idx[start as usize..end as usize].to_vec(),
        None => (start..end).collect(),
    };
    let mut cut = (**g).clone();
    cut.set_index(idx);
    Arc::new(cut)
}

/// A `Points` geometry cut to its draw range: the vertices the range names,
/// in order, positions and colours copied out (the point expansion reads
/// vertices, not an index).
fn point_span(g: &Arc<crate::core::BufferGeometry>) -> Arc<crate::core::BufferGeometry> {
    let (start, end) = g.draw_span(None).unwrap_or((0, 0));
    if start == 0 && end as usize == g.draw_count() && g.index.is_none() {
        return g.clone();
    }
    let vertices: Vec<usize> = match &g.index {
        Some(idx) => idx[start as usize..end as usize]
            .iter()
            .map(|&v| v as usize)
            .collect(),
        None => (start as usize..end as usize).collect(),
    };
    let mut cut = crate::core::BufferGeometry::new();
    for name in ["position", "color"] {
        if let Some(a) = g.get_attribute(name) {
            let n = a.item_size;
            let data: Vec<f32> = vertices
                .iter()
                .filter_map(|&v| a.array.get(v * n..v * n + n))
                .flatten()
                .copied()
                .collect();
            cut.set_attribute(name, crate::core::BufferAttribute::new(data, n));
        }
    }
    Arc::new(cut)
}

/// Decode all six faces of an environment cube.
///
/// `faces_f32` first when it is there. That field is the HDR input — the 8-bit
/// `faces` beside it is a Reinhard-compressed, gamma-encoded copy kept so that
/// display paths keep working, and integrating *that* would throw away the
/// several thousand to one range between an HDRI's sun and its sky, which is
/// the whole reason to light a scene with one.
///
/// Returns `None` if any face cannot be decoded: a cube missing a face would
/// leak black into one sixth of the sky.
fn decode_cube(cube: &CubeTexture) -> Option<[CpuTexture; 6]> {
    let bilinear = cube.mag_filter == crate::textures::TextureFilter::Linear;
    let mut faces = Vec::with_capacity(6);
    for i in 0..6 {
        let decoded = match &cube.faces_f32 {
            Some(hdr) => {
                CpuTexture::from_linear_f32(cube.size, cube.size, hdr[i].as_ref().clone(), bilinear)
            }
            None => {
                let mut tex = crate::textures::Texture::new(
                    cube.size,
                    cube.size,
                    cube.format,
                    cube.faces[i].as_ref().clone(),
                );
                tex.mag_filter = cube.mag_filter;
                tex.min_filter = cube.min_filter;
                tex.wrap_s = crate::textures::TextureWrap::ClampToEdge;
                tex.wrap_t = crate::textures::TextureWrap::ClampToEdge;
                // Face data is stored top-row-first and the direction mapping
                // below assumes that, so no flip.
                tex.flip_y = false;
                CpuTexture::from_texture(&tex)
            }
        };
        faces.push(decoded?);
    }
    let mut it = faces.into_iter();
    Some([
        it.next()?,
        it.next()?,
        it.next()?,
        it.next()?,
        it.next()?,
        it.next()?,
    ])
}

/// Sample a decoded cube along `dir`.
///
/// The mapping is the inverse of the one
/// [`PmremGenerator::from_equirect_f32`](crate::extras::PmremGenerator::from_equirect_f32)
/// writes with, which is the standard cube-map convention — the same one the
/// hardware sampler uses when the raster renderer binds a plain
/// `CubeTexture`, and therefore the convention the bytes in
/// [`CubeTexture::faces`](crate::textures::CubeTexture::faces) are actually
/// stored in.
///
/// It is deliberately *not* three.js's CubeUV convention. That one applies to
/// the PMREM atlas, which is a different layout reached through a blit that
/// flips rows and swaps ±X — so reading `faces` as if it were CubeUV rotates
/// every face by half a turn, which is invisible on any test that only checks
/// which face a direction lands on.
fn sample_cube(faces: &[CpuTexture; 6], dir: Vector3) -> Vector3 {
    let (ax, ay, az) = (dir.x.abs(), dir.y.abs(), dir.z.abs());
    let (face, sc, tc, ma) = if ax >= ay && ax >= az {
        if dir.x > 0.0 {
            (0usize, -dir.z, -dir.y, ax)
        } else {
            (1, dir.z, -dir.y, ax)
        }
    } else if ay >= az {
        if dir.y > 0.0 {
            (2, dir.x, dir.z, ay)
        } else {
            (3, dir.x, -dir.z, ay)
        }
    } else if dir.z > 0.0 {
        (4, dir.x, -dir.y, az)
    } else {
        (5, -dir.x, -dir.y, az)
    };
    if ma <= 0.0 {
        return Vector3::ZERO;
    }
    let uv = Vector2::new((sc / ma + 1.0) * 0.5, (tc / ma + 1.0) * 0.5);
    if !uv.x.is_finite() || !uv.y.is_finite() {
        return Vector3::ZERO;
    }
    faces[face].sample_rgb(uv)
}

fn v3(c: Color) -> Vector3 {
    Vector3::new(c.r, c.g, c.b)
}

/// Rec. 709 luminance — the weighting used to turn an emitter's colour into a
/// single sampling weight.
pub fn luminance(c: Vector3) -> f32 {
    0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z
}

fn normalize_or(v: Vector3, fallback: Vector3) -> Vector3 {
    if v.length_sq() > 1e-20 {
        v.normalize()
    } else {
        fallback
    }
}

/// Rotate a direction by a matrix's upper 3×3, ignoring translation.
pub(super) fn transform_direction(m: &Matrix4, v: Vector3) -> Vector3 {
    let e = &m.elements;
    Vector3::new(
        e[0] * v.x + e[4] * v.y + e[8] * v.z,
        e[1] * v.x + e[5] * v.y + e[9] * v.z,
        e[2] * v.x + e[6] * v.y + e[10] * v.z,
    )
}

fn apply_matrix3(m: &Matrix3, v: Vector3) -> Vector3 {
    let e = &m.elements;
    Vector3::new(
        e[0] * v.x + e[3] * v.y + e[6] * v.z,
        e[1] * v.x + e[4] * v.y + e[7] * v.z,
        e[2] * v.x + e[5] * v.y + e[8] * v.z,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Object3D;
    use crate::geometries::BoxGeometry;
    use crate::lights::{AmbientLight, DirectionalLight, PointLight};
    use crate::materials::StandardMaterial;

    fn box_mesh(color: Color) -> crate::core::Mesh {
        crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(StandardMaterial::new(color)),
        )
    }

    /// The path tracer's skinned triangles are the ones the raster backends
    /// draw and the raycaster hits — three.js's skinning, with a non-identity
    /// mesh matrix, posed bones and weights summing to 0.7 — at the vertex.
    #[test]
    fn skinned_triangles_are_where_the_rasterisers_draw_them() {
        use crate::core::{Bone, BufferAttribute, ObjectId, Raycaster, Skeleton, SkinnedMesh};
        let mut geom = crate::geometries::PlaneGeometry::with_segments(1.0, 1.0, 2, 2);
        let n = geom.get_attribute("position").unwrap().count();
        let mut joints = vec![0.0f32; n * 4];
        let mut weights = vec![0.0f32; n * 4];
        for v in 0..n {
            joints[v * 4 + 1] = 1.0;
            weights[v * 4] = 0.4;
            weights[v * 4 + 1] = 0.3;
        }
        geom.set_attribute("joint", BufferAttribute::new(joints, 4));
        geom.set_attribute("weight", BufferAttribute::new(weights, 4));
        let mut skeleton = Skeleton::new(vec![
            Bone {
                node: ObjectId::default(),
                inverse_bind: Matrix4::identity(),
            },
            Bone {
                node: ObjectId::default(),
                inverse_bind: Matrix4::identity(),
            },
        ]);
        skeleton.bone_matrices = vec![
            Matrix4::translation(Vector3::new(0.2, 0.0, -1.0)),
            Matrix4::from_quaternion(crate::math::Euler::new(0.3, 0.0, 0.5).to_quaternion()),
        ];
        let mut obj = Object3D::skinned_mesh(SkinnedMesh::new(
            geom,
            Material::Standard(StandardMaterial::new(Color::WHITE)),
            skeleton,
        ));
        obj.position = Vector3::new(1.0, 2.0, 3.0);
        obj.rotate_y(0.8);
        let mut scene = Scene::new();
        let id = scene.add(obj);
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let o = scene.arena.get(id).unwrap();
        let ObjectKind::SkinnedMesh(sm) = &o.kind else {
            unreachable!()
        };
        let t = Vector3::new(
            o.matrix_world.elements[12],
            o.matrix_world.elements[13],
            o.matrix_world.elements[14],
        );
        let pos = sm.geometry.get_attribute("position").unwrap();
        let drawn = |v: u32| {
            let v = v as usize;
            let p = Vector3::new(pos.array[v * 3], pos.array[v * 3 + 1], pos.array[v * 3 + 2]);
            p.apply_matrix4(&sm.skeleton.bone_matrices[0]) * 0.4
                + p.apply_matrix4(&sm.skeleton.bone_matrices[1]) * 0.3
                + t * 0.3
        };
        assert_eq!(rt.tris.len(), sm.geometry.triangle_count());
        for (i, tri) in rt.tris.iter().enumerate() {
            let [a, b, c] = sm.geometry.triangle(i);
            for (got, v) in tri.iter().zip([a, b, c]) {
                assert!(
                    (*got - drawn(v)).length() < 1e-5,
                    "tri {i}: {got:?} vs {:?}",
                    drawn(v)
                );
            }
            // And the raycaster hits that triangle there.
            let centroid = (tri[0] + tri[1] + tri[2]) * (1.0 / 3.0);
            let normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize();
            let from = centroid + normal * 4.0;
            let rc = Raycaster::new(from, normal * -1.0, 0.0, f32::INFINITY);
            let hits = rc.intersect_object(&scene.arena, scene.root, true);
            assert!(!hits.is_empty(), "tri {i}");
            assert!(
                (hits[0].point - centroid).length() < 1e-4,
                "tri {i}: {:?} vs {centroid:?}",
                hits[0].point
            );
        }
    }

    #[test]
    fn a_box_flattens_to_twelve_triangles() {
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(box_mesh(Color::WHITE)));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.tris.len(), 12);
        assert_eq!(rt.shading.len(), 12);
        assert_eq!(rt.materials.len(), 1);
        assert_eq!(rt.report.meshes, 1);
    }

    #[test]
    fn world_matrices_are_applied() {
        let mut scene = Scene::new();
        let mut obj = Object3D::mesh(box_mesh(Color::WHITE));
        obj.position = Vector3::new(10.0, 0.0, 0.0);
        scene.add(obj);
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let (min, max) = rt.bounds();
        assert!(min.x > 9.0, "min {min:?}");
        assert!(max.x < 11.0, "max {max:?}");
    }

    #[test]
    fn shared_materials_collapse_to_one_slot() {
        let mut scene = Scene::new();
        let geom = Arc::new(BoxGeometry::new(1.0, 1.0, 1.0));
        let mat = Arc::new(Material::Standard(StandardMaterial::new(Color::RED)));
        for i in 0..5 {
            let mut obj = Object3D::mesh(crate::core::Mesh::from_arc(geom.clone(), mat.clone()));
            obj.position = Vector3::new(i as f32 * 3.0, 0.0, 0.0);
            scene.add(obj);
        }
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.materials.len(), 1, "one Arc, one material slot");
        assert_eq!(rt.tris.len(), 60);
    }

    #[test]
    fn instanced_meshes_are_placed_not_copied() {
        let mut scene = Scene::new();
        let mut im = crate::core::InstancedMesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(StandardMaterial::new(Color::WHITE)),
            4,
        );
        for i in 0..4 {
            im.set_matrix_at(
                i,
                Matrix4::translation(Vector3::new(i as f32 * 2.0, 0.0, 0.0)),
            );
        }
        scene.add(Object3D::instanced_mesh(im));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        // One box stored, placed four times.
        assert_eq!(rt.tris.len(), 12);
        assert_eq!(rt.instances.len(), 4);
        let (min, max) = rt.bounds();
        assert!(
            max.x - min.x > 6.0,
            "instances did not spread: {min:?}..{max:?}"
        );
    }

    #[test]
    fn lights_are_collected_with_three_js_conventions() {
        let mut scene = Scene::new();
        let mut dir = Object3D::light(DirectionalLight::new(Color::WHITE, 1.0));
        dir.position = Vector3::new(0.0, 10.0, 0.0);
        scene.add(dir);
        let mut pt = Object3D::light(PointLight::new(Color::RED, 2.0));
        pt.position = Vector3::new(3.0, 0.0, 0.0);
        scene.add(pt);
        scene.add_light(AmbientLight::new(Color::WHITE, 0.25));

        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.lights.len(), 2, "ambient is world lighting, not a light");
        assert!((rt.world.ambient.x - 0.25).abs() < 1e-6);

        match rt.lights[0] {
            RtLight::Directional { direction, .. } => {
                // Light above the origin shines straight down.
                assert!((direction.y + 1.0).abs() < 1e-5, "got {direction:?}");
            }
            other => panic!("expected a directional light, got {other:?}"),
        }
        match rt.lights[1] {
            RtLight::Point {
                position,
                intensity,
                ..
            } => {
                assert!((position.x - 3.0).abs() < 1e-5);
                assert!((intensity.x - 2.0).abs() < 1e-5);
            }
            other => panic!("expected a point light, got {other:?}"),
        }
    }

    #[test]
    fn emissive_surfaces_enter_the_sampling_distribution() {
        let mut scene = Scene::new();
        let mut mat = StandardMaterial::new(Color::BLACK);
        mat.emissive = Color::WHITE;
        mat.emissive_intensity = 5.0;
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(mat),
        )));
        scene.add(Object3D::mesh(box_mesh(Color::WHITE)));

        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.emissive.len(), 12, "only the emitting box's faces");
        assert!(rt.emissive.total_weight() > 0.0);
        // The CDF must be sorted, end at 1, and every entry must be findable.
        let mut prev = 0.0;
        for e in &rt.emissive.tris {
            assert!(e.cdf >= prev, "cdf not monotonic");
            prev = e.cdf;
        }
        assert!((prev - 1.0).abs() < 1e-6);
        for e in &rt.emissive.tris {
            assert!(rt.emissive.probability_of(e.triangle, NO_INSTANCE) > 0.0);
        }
    }

    #[test]
    fn emissive_sampling_hits_every_slot() {
        let mut scene = Scene::new();
        let mut mat = StandardMaterial::new(Color::BLACK);
        mat.emissive = Color::WHITE;
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(mat),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let mut seen = vec![false; rt.emissive.len()];
        for i in 0..1000 {
            let u = i as f32 / 1000.0;
            let (e, p) = rt.emissive.sample(u).unwrap();
            assert!(p > 0.0);
            let slot = rt
                .emissive
                .tris
                .iter()
                .position(|t| t.triangle == e.triangle)
                .unwrap();
            seen[slot] = true;
        }
        assert!(seen.iter().all(|&s| s), "some emitter is unreachable");
    }

    #[test]
    fn displacement_is_baked_at_build_time() {
        let mut scene = Scene::new();
        let mut m = crate::materials::PhysicalMaterial::new(Color::WHITE);
        m.displacement_map = Some(Arc::new(crate::textures::Texture::new(
            2,
            2,
            crate::textures::TextureFormat::R8Unorm,
            vec![255u8; 4],
        )));
        m.displacement_scale = 0.5;
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Physical(m),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(
            rt.report.approximated.is_empty(),
            "displacement is baked into geometry: {:?}",
            rt.report.approximated
        );
        assert!(rt.materials[0].displacement_map.is_some());
    }

    #[test]
    fn physical_material_features_are_simulated_not_approximated() {
        // Sheen and iridescence are simulated — not approximated.
        let mut scene = Scene::new();
        let mut m = crate::materials::PhysicalMaterial::new(Color::WHITE);
        m.sheen = 0.8;
        m.iridescence = 0.4;
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Physical(m),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(
            rt.report.approximated.is_empty(),
            "simulated features must not be approximated: {:?}",
            rt.report.approximated
        );
        assert!((rt.materials[0].sheen - 0.8).abs() < 1e-6);
        assert!((rt.materials[0].iridescence - 0.4).abs() < 1e-6);

        // A plain physical material has nothing to report.
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Physical(crate::materials::PhysicalMaterial::new(Color::WHITE)),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(
            rt.report.approximated.is_empty(),
            "{:?}",
            rt.report.approximated
        );
    }

    #[test]
    fn basic_material_becomes_an_emitter() {
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Basic(crate::materials::BasicMaterial::new(Color::GREEN)),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(rt.materials[0].unlit);
        assert!(rt.materials[0].emission.y > 0.9);
        assert!(
            !rt.report.approximated.is_empty(),
            "the choice must be reported"
        );
    }

    #[test]
    fn empty_scene_is_valid_and_unlit() {
        let mut scene = Scene::new();
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.tris.len(), 0);
        assert!(!rt.has_light());
        assert_eq!(rt.scale(), 1.0);
    }

    #[test]
    fn degenerate_triangles_are_dropped() {
        let mut g = crate::core::BufferGeometry::new();
        g.set_attribute(
            "position",
            crate::core::BufferAttribute::new(
                vec![
                    // A real triangle.
                    0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, //
                    // Three collinear points.
                    0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0,
                ],
                3,
            ),
        );
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            g,
            Material::Standard(StandardMaterial::new(Color::WHITE)),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.tris.len(), 1);
    }

    #[test]
    fn geometry_without_normals_shades_flat() {
        let mut g = crate::core::BufferGeometry::new();
        g.set_attribute(
            "position",
            crate::core::BufferAttribute::new(vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 3),
        );
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            g,
            Material::Standard(StandardMaterial::new(Color::WHITE)),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let n = rt.shading[0].normals;
        assert!((n[0] - n[1]).length() < 1e-6 && (n[1] - n[2]).length() < 1e-6);
        assert!(
            (n[0].z.abs() - 1.0).abs() < 1e-5,
            "expected +/-Z, got {:?}",
            n[0]
        );
    }

    #[test]
    fn ambient_only_world_still_counts_as_lit() {
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(box_mesh(Color::WHITE)));
        scene.add_light(AmbientLight::new(Color::WHITE, 0.5));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(rt.has_light());
        let l = rt.world.lighting_radiance(Vector3::UP);
        assert!((l.x - 0.5).abs() < 1e-6);
    }

    #[test]
    fn background_mode_does_not_change_lighting() {
        let mut scene = Scene::new();
        scene.background = Color::from_hex(0xff0000);
        scene.add_light(AmbientLight::new(Color::WHITE, 0.25));
        let s = RaytraceSettings {
            background: BackgroundMode::Transparent,
            ..Default::default()
        };
        let rt = RaytraceScene::build(&mut scene, &s);
        let (bg, alpha) = rt.world.camera_radiance(Vector3::UP);
        assert_eq!(alpha, 0.0);
        assert_eq!(bg, Vector3::ZERO);
        // Lighting is unaffected.
        assert!((rt.world.lighting_radiance(Vector3::UP).x - 0.25).abs() < 1e-6);
    }

    #[test]
    fn cube_sampling_recovers_the_face_a_direction_points_at() {
        // Six faces, each a distinct constant, in CubeTexture order.
        let size = 4u32;
        let mut faces: [Vec<u8>; 6] = Default::default();
        for (i, f) in faces.iter_mut().enumerate() {
            let mut px = vec![0u8; (size * size * 4) as usize];
            for p in px.as_chunks_mut::<4>().0 {
                p[0] = (i * 40) as u8;
                p[1] = (i * 40) as u8;
                p[2] = (i * 40) as u8;
                p[3] = 255;
            }
            *f = px;
        }
        let cube = CubeTexture::new(size, crate::textures::TextureFormat::Rgba8Unorm, faces);
        let decoded = decode_cube(&cube).unwrap();
        // CubeTexture order: +X, -X, +Y, -Y, +Z, -Z.
        let expect = [
            (Vector3::new(1.0, 0.0, 0.0), 0),
            (Vector3::new(-1.0, 0.0, 0.0), 1),
            (Vector3::new(0.0, 1.0, 0.0), 2),
            (Vector3::new(0.0, -1.0, 0.0), 3),
            (Vector3::new(0.0, 0.0, 1.0), 4),
            (Vector3::new(0.0, 0.0, -1.0), 5),
        ];
        for (dir, face) in expect {
            let got = sample_cube(&decoded, dir);
            let want = (face * 40) as f32 / 255.0;
            assert!(
                (got.x - want).abs() < 1e-3,
                "direction {dir:?} should read face {face} ({want}), got {got:?}"
            );
        }
    }

    /// An opaque texture must not put every shadow ray in the scene on the slow
    /// attenuating walk. Only a map that actually contains transparency should.
    #[test]
    fn an_opaque_texture_keeps_the_fast_shadow_path() {
        let opaque = Arc::new(crate::textures::Texture::new(
            2,
            2,
            crate::textures::TextureFormat::Rgba8Unorm,
            vec![255u8; 16],
        ));
        let mut cutout_data = vec![255u8; 16];
        cutout_data[3] = 0;
        let cutout = Arc::new(crate::textures::Texture::new(
            2,
            2,
            crate::textures::TextureFormat::Rgba8Unorm,
            cutout_data,
        ));

        for (map, expect_opaque) in [(opaque, true), (cutout, false)] {
            let mut scene = Scene::new();
            let mut m = StandardMaterial::new(Color::WHITE);
            m.map = Some(map);
            scene.add(Object3D::mesh(crate::core::Mesh::new(
                BoxGeometry::new(1.0, 1.0, 1.0),
                Material::Standard(m),
            )));
            let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
            assert_eq!(
                rt.shadows_all_opaque, expect_opaque,
                "textured material classified wrongly"
            );
        }
    }

    /// three.js multiplies `emissiveMap` by `emissive`, which defaults to black.
    /// Counting such a material as a light spends next-event samples on a
    /// surface that returns zero every time.
    #[test]
    fn an_emissive_map_without_an_emissive_colour_is_not_a_light() {
        let map = Arc::new(crate::textures::Texture::new(
            2,
            2,
            crate::textures::TextureFormat::Rgba8Unorm,
            vec![255u8; 16],
        ));
        let mut scene = Scene::new();
        let mut m = StandardMaterial::new(Color::WHITE);
        m.emissive_map = Some(map.clone());
        // emissive stays at its default, black.
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(m),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(rt.emissive.is_empty(), "black emissive should emit nothing");

        // Give it a colour and it becomes one.
        let mut scene = Scene::new();
        let mut m = StandardMaterial::new(Color::WHITE);
        m.emissive_map = Some(map);
        m.emissive = Color::WHITE;
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(m),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.emissive.len(), 12);
    }

    /// A round trip through the equirect -> cube conversion the HDR
    /// environment path uses.
    ///
    /// The map encodes its own coordinates, so a sampled direction can be
    /// checked against the direction it should have come from. This catches
    /// three things at once that a face-identity test cannot: the within-face
    /// orientation (a half-turn per face leaves every face centre where it
    /// was), the latitude mapping, and whether the HDR faces are read at all.
    #[test]
    fn an_hdr_environment_round_trips_through_the_cube() {
        let (w, h) = (256u32, 128u32);
        let mut src = vec![0.0f32; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                src[i] = (x as f32 + 0.5) / w as f32; // red  = longitude
                src[i + 1] = (y as f32 + 0.5) / h as f32; // green = latitude
                src[i + 3] = 1.0;
            }
        }
        let cube = crate::extras::PmremGenerator::from_equirect_f32(&src, w, h, 64);
        let mut scene = Scene::new();
        scene.environment = Some(Arc::new(cube));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());

        // Every face, and off-centre on each — a half-turn per face leaves the
        // centres alone. Nothing sits on the longitude seam at ±pi: the red
        // channel encodes longitude and is discontinuous there, so a bilinear
        // tap across it averages 0.99 and 0.01 into a meaningless 0.5.
        for d in [
            Vector3::new(1.0, 0.2, -0.3).normalize(),
            Vector3::new(-1.0, -0.25, 0.4).normalize(),
            Vector3::new(0.15, 0.2, 1.0).normalize(),
            Vector3::new(0.3, -0.2, -1.0).normalize(),
            Vector3::new(0.89, 0.38, 0.25).normalize(),
            Vector3::new(-0.40, 0.80, 0.45).normalize(),
            Vector3::new(0.3, -0.9, -0.31).normalize(),
        ] {
            let lon = d.z.atan2(d.x);
            let lat = d.y.clamp(-1.0, 1.0).asin();
            let want_u = (lon / (2.0 * std::f32::consts::PI) + 0.5).rem_euclid(1.0);
            let want_v = (0.5 - lat / std::f32::consts::PI).clamp(0.0, 1.0);
            let got = rt.world.lighting_radiance(d);
            assert!(
                (got.x - want_u).abs() < 0.02,
                "direction {d:?}: longitude {want_u} read back as {}",
                got.x
            );
            assert!(
                (got.y - want_v).abs() < 0.02,
                "direction {d:?}: latitude {want_v} read back as {}",
                got.y
            );
        }
    }

    /// The dynamic range has to survive. `CubeTexture::new_f32` keeps the HDR
    /// data in `faces_f32` and puts a Reinhard-compressed, gamma-encoded copy
    /// in `faces` for display; integrating the display copy would cap an
    /// environment at about 1.0 and lose the sun entirely.
    #[test]
    fn an_hdr_environment_keeps_values_above_one() {
        let size = 8u32;
        let bright = 500.0f32;
        let faces: [Vec<f32>; 6] = std::array::from_fn(|_| {
            let mut f = vec![0.0f32; (size * size * 4) as usize];
            for p in f.as_chunks_mut::<4>().0 {
                p[0] = bright;
                p[1] = bright;
                p[2] = bright;
                p[3] = 1.0;
            }
            f
        });
        let mut scene = Scene::new();
        scene.environment = Some(Arc::new(crate::textures::CubeTexture::new_f32(size, faces)));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let l = rt.world.lighting_radiance(Vector3::new(0.0, 1.0, 0.0));
        assert!(
            (l.x - bright).abs() < 0.01 * bright,
            "expected {bright}, read {} — the 8-bit fallback was used",
            l.x
        );
    }

    #[test]
    fn shadow_opacity_is_detected() {
        let mut scene = Scene::new();
        scene.add(Object3D::mesh(box_mesh(Color::WHITE)));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(rt.shadows_all_opaque);

        let mut scene = Scene::new();
        let mut m = StandardMaterial::new(Color::WHITE);
        m.opacity = 0.4;
        scene.add(Object3D::mesh(crate::core::Mesh::new(
            BoxGeometry::new(1.0, 1.0, 1.0),
            Material::Standard(m),
        )));
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert!(!rt.shadows_all_opaque);
    }

    #[test]
    fn fog_modes_match_three_js_curves() {
        let mut w = World {
            fog_color: Vector3::new(1.0, 0.0, 0.0),
            fog_mode: 1,
            fog_near: 0.0,
            fog_far: 10.0,
            ..Default::default()
        };
        let (vis, fog) = w.fog_at(5.0);
        assert!((vis - 0.5).abs() < 1e-5);
        assert!((fog.x - 0.5).abs() < 1e-5);

        w.fog_mode = 2;
        w.fog_density = 0.1;
        let (vis, _) = w.fog_at(10.0);
        let expect = (-0.1f32 * 0.1 * 10.0).exp();
        assert!((vis - expect).abs() < 1e-5);
    }

    // ---- groups, draw range, morph targets, sprites: traced vs raycast ----

    use crate::cameras::PerspectiveCamera;
    use crate::core::Raycaster;

    /// Linear radiance per pixel, rgb, of an unlit scene on black.
    fn trace(scene: &mut Scene, cam: &PerspectiveCamera, w: u32, h: u32) -> Vec<f32> {
        let mut r = crate::raytrace::RaytraceRenderer::new(w, h);
        r.set_settings(
            RaytraceSettings::default()
                .with_samples(4)
                .with_denoise(false),
        );
        r.render(scene, cam).unwrap();
        r.film().resolve_hdr()
    }

    /// What the raycaster says is under pixel `(x, y)`'s centre — the
    /// ground truth every renderer has to agree with.
    fn under(
        scene: &Scene,
        cam: &PerspectiveCamera,
        w: u32,
        h: u32,
        x: u32,
        y: u32,
    ) -> Option<crate::core::Intersection> {
        let ndc = Vector2::new(
            (x as f32 + 0.5) / w as f32 * 2.0 - 1.0,
            1.0 - (y as f32 + 0.5) / h as f32 * 2.0,
        );
        let mut rc = Raycaster::default();
        rc.layers.enable_all();
        rc.set_from_camera(ndc, cam);
        rc.intersect_object(&scene.arena, scene.root, true)
            .into_iter()
            .next()
    }

    /// Compare the traced image with `expect(raycast hit)` at every pixel
    /// whose 3x3 neighbourhood the raycaster sees as one thing (an edge pixel
    /// is a blend, legitimately). Returns how many pixels of each expected
    /// colour were checked.
    fn agree(
        scene: &mut Scene,
        cam: &PerspectiveCamera,
        w: u32,
        h: u32,
        expect: impl Fn(Option<&crate::core::Intersection>) -> [f32; 3],
    ) -> HashMap<[u32; 3], usize> {
        let hdr = trace(scene, cam, w, h);
        let truth: Vec<[f32; 3]> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| expect(under(scene, cam, w, h, x, y).as_ref()))
            .collect();
        let mut seen = HashMap::new();
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let c = truth[(y * w + x) as usize];
                let uniform = (-1i32..=1).all(|dy| {
                    (-1i32..=1).all(|dx| {
                        truth[((y as i32 + dy) as u32 * w + (x as i32 + dx) as u32) as usize] == c
                    })
                });
                if !uniform {
                    continue;
                }
                let i = ((y * w + x) * 4) as usize;
                let got = [hdr[i], hdr[i + 1], hdr[i + 2]];
                for k in 0..3 {
                    assert!(
                        (got[k] - c[k]).abs() < 0.02,
                        "pixel ({x}, {y}): traced {got:?}, raycaster says {c:?}"
                    );
                }
                *seen.entry(c.map(|v| v.to_bits())).or_insert(0) += 1;
            }
        }
        seen
    }

    fn unlit(c: Color) -> Arc<Material> {
        Arc::new(Material::Basic(crate::materials::BasicMaterial::new(c)))
    }

    /// Four unit quads along x, centred, facing +z.
    fn quad_strip() -> crate::core::BufferGeometry {
        let mut pos = Vec::new();
        for i in 0..=4 {
            pos.extend_from_slice(&[i as f32 - 2.0, -0.5, 0.0, i as f32 - 2.0, 0.5, 0.0]);
        }
        let mut idx = Vec::new();
        for i in 0..4u32 {
            let (a, b, c, d) = (2 * i, 2 * i + 1, 2 * i + 2, 2 * i + 3);
            idx.extend_from_slice(&[a, c, b, b, c, d]);
        }
        let mut g = crate::core::BufferGeometry::new();
        g.set_attribute("position", crate::core::BufferAttribute::new(pos, 3));
        g.set_index(idx);
        g
    }

    fn black_scene() -> Scene {
        let mut scene = Scene::new();
        scene.background = Color::new(0.0, 0.0, 0.0);
        scene
    }

    fn cam(pos: Vector3, aspect: f32) -> PerspectiveCamera {
        let mut c = PerspectiveCamera::new(50.0, aspect, 0.1, 100.0);
        c.position = pos;
        c.look_at(Vector3::ZERO);
        c
    }

    /// A material array traces per group: each triangle carries its group's
    /// material, and the triangles the draw range cuts are not there at all —
    /// pixel for pixel what the raycaster reports.
    #[test]
    fn groups_and_draw_range_trace_as_the_raycaster_hits() {
        let mut g = quad_strip();
        g.add_group(0, 12, 0).add_group(12, 12, 1);
        g.set_draw_range(0, 18);
        let (red, green) = (Color::new(1.0, 0.0, 0.0), Color::new(0.0, 1.0, 0.0));
        let mut scene = black_scene();
        scene.add(Object3D::mesh(crate::core::Mesh::with_materials(
            Arc::new(g),
            vec![unlit(red), unlit(green)],
        )));
        let c = cam(Vector3::new(0.0, 0.0, 5.0), 2.0);
        let seen = agree(&mut scene, &c, 64, 32, |hit| match hit {
            Some(h) => match h.face.unwrap().material_index {
                0 => [1.0, 0.0, 0.0],
                _ => [0.0, 1.0, 0.0],
            },
            None => [0.0, 0.0, 0.0],
        });
        let n = |c: [f32; 3]| seen.get(&c.map(|v| v.to_bits())).copied().unwrap_or(0);
        assert!(n([1.0, 0.0, 0.0]) > 20, "red group checked: {seen:?}");
        assert!(n([0.0, 1.0, 0.0]) > 10, "green group checked: {seen:?}");
        assert!(n([0.0, 0.0, 0.0]) > 100, "background checked: {seen:?}");
        // The cut quad (x in 1..2) is background where it would have been.
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        assert_eq!(rt.tris.len(), 6, "three quads of the four");
        assert_eq!(rt.materials.len(), 2);
    }

    /// The tracer draws the morphed pose: an absolute target widening the
    /// plane to 1.5x, at influence 0.6, traces where the raycaster hits —
    /// including the strip past the rest pose's edge.
    #[test]
    fn morph_targets_trace_where_the_raycaster_hits() {
        let mut g = crate::geometries::PlaneGeometry::new(2.0, 2.0);
        let base = g.get_attribute("position").unwrap().array.clone();
        let wide: Vec<f32> = base
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0] * 1.5, p[1], p[2]])
            .collect();
        g.set_morph_attribute("position", vec![crate::core::BufferAttribute::new(wide, 3)]);
        let mut mesh = crate::core::Mesh::from_arc(Arc::new(g), unlit(Color::new(1.0, 1.0, 1.0)));
        mesh.morph_influences = vec![0.6];
        let mut scene = black_scene();
        scene.add(Object3D::mesh(mesh));
        let c = cam(Vector3::new(0.0, 0.0, 5.0), 1.0);
        let (w, h) = (48, 48);
        let seen = agree(&mut scene, &c, w, h, |hit| match hit {
            Some(_) => [1.0, 1.0, 1.0],
            None => [0.0, 0.0, 0.0],
        });
        assert!(seen.len() == 2, "{seen:?}");
        // A ray at x = 1.15 (beyond the rest edge at 1, inside the morphed
        // edge at 1.3) hits.
        let mut rc = Raycaster::new(
            Vector3::new(1.15, 0.0, 5.0),
            Vector3::new(0.0, 0.0, -1.0),
            0.0,
            f32::INFINITY,
        );
        rc.layers.enable_all();
        assert_eq!(rc.intersect_object(&scene.arena, scene.root, true).len(), 1);
        let rt = RaytraceScene::build(&mut scene, &RaytraceSettings::default());
        let max_x = rt
            .tris
            .iter()
            .flatten()
            .map(|p| p.x)
            .fold(f32::MIN, f32::max);
        assert!((max_x - 1.3).abs() < 1e-5, "traced edge at {max_x}");
    }

    /// A sprite traces as the camera-facing quad three.js draws — centre,
    /// rotation and all — seen here from an oblique camera, where the
    /// sprite's own xy plane would be a sliver.
    #[test]
    fn sprites_trace_as_the_billboard_the_raycaster_hits() {
        for size_attenuation in [true, false] {
            let mut m = crate::materials::SpriteMaterial::new(Color::new(0.0, 0.0, 1.0));
            m.rotation = 0.4;
            m.size_attenuation = size_attenuation;
            let mut sprite = crate::core::Sprite::new(Material::Sprite(m));
            sprite.center = Vector2::new(0.3, 0.6);
            let mut o = Object3D::sprite(sprite);
            o.scale = if size_attenuation {
                Vector3::new(2.0, 1.0, 1.0)
            } else {
                Vector3::new(0.2, 0.1, 1.0)
            };
            o.position = Vector3::new(0.3, 0.2, 0.0);
            let mut scene = black_scene();
            scene.add(o);
            let c = cam(Vector3::new(5.0, 2.0, 3.0), 1.0);
            let seen = agree(&mut scene, &c, 48, 48, |hit| match hit {
                Some(_) => [0.0, 0.0, 1.0],
                None => [0.0, 0.0, 0.0],
            });
            let blue = seen
                .get(&[0.0f32, 0.0, 1.0].map(|v| v.to_bits()))
                .copied()
                .unwrap_or(0);
            assert!(blue > 15, "attenuation {size_attenuation}: {seen:?}");
        }
    }

    /// The fingerprint that decides re-tracing sees what the tracer now
    /// draws: influences, groups, draw range and the material array.
    #[test]
    fn fingerprint_tracks_morphs_groups_and_draw_range() {
        use crate::raytrace::SceneFingerprint;
        let mut g = quad_strip();
        g.set_morph_attribute(
            "position",
            vec![crate::core::BufferAttribute::new(vec![0.0; 30], 3)],
        );
        let g = Arc::new(g);
        let mut scene = black_scene();
        let id = scene.add(Object3D::mesh(crate::core::Mesh::from_arc(
            g.clone(),
            unlit(Color::new(1.0, 0.0, 0.0)),
        )));
        let s = RaytraceSettings::default();
        let fp = |scene: &Scene| SceneFingerprint::of(scene, &s);
        let edit = |scene: &mut Scene, f: &dyn Fn(&mut crate::core::Mesh)| {
            if let ObjectKind::Mesh(m) = &mut scene.get_mut(id).unwrap().kind {
                f(m);
            }
        };
        let base = fp(&scene);
        edit(&mut scene, &|m| m.morph_influences = vec![0.5]);
        let a = fp(&scene);
        assert_ne!(a, base, "influence");
        let mut g2 = (*g).clone();
        g2.set_draw_range(0, 6);
        let g2 = Arc::new(g2);
        edit(&mut scene, &|m| m.geometry = g2.clone());
        let b = fp(&scene);
        assert_ne!(b, a, "draw range");
        edit(&mut scene, &|m| {
            m.materials = vec![unlit(Color::new(0.0, 1.0, 0.0))]
        });
        assert_ne!(fp(&scene), b, "material array");
    }
}

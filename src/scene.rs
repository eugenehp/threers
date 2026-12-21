use crate::core::{Object3D, ObjectArena, ObjectId};
use crate::lights::Light;
use crate::math::{Color, Matrix4, Vector3};
use crate::textures::CubeTexture;
use std::sync::Arc;

/// Fog parameters mirroring three.js [`Fog`](https://threejs.org/docs/#api/en/scene/Fog)
/// (linear) and `FogExp2`.
///
/// `mode`: `0` = disabled, `1` = linear, `2` = exponential squared.
#[derive(Debug, Clone, Copy)]
pub struct FogParams {
    pub color: Color,
    pub near: f32,
    pub far: f32,
    pub density: f32,
    pub mode: u32,
}
impl Default for FogParams {
    fn default() -> Self {
        Self {
            color: Color::WHITE,
            near: 1.0,
            far: 1000.0,
            density: 0.0,
            mode: 0,
        }
    }
}

/// Root scene container: object arena, background, environment, fog.
///
/// Mirrors three.js [`Scene`](https://threejs.org/docs/#api/en/scenes/Scene) —
/// the root is an `Object3D` group named `"Scene"`.
pub struct Scene {
    pub arena: ObjectArena,
    pub root: ObjectId,
    pub background: Color,
    /// Clear alpha for the background (0.0 = fully transparent framebuffer,
    /// 1.0 = opaque). Lets offscreen renders produce transparent PNGs.
    pub background_alpha: f32,
    /// three.js `scene.environment`: the image-based light of every Standard
    /// and Physical material without an `envMap` of its own. Sampled through
    /// its PMREM atlas when it carries one, else through its mip chain.
    pub environment: Option<Arc<CubeTexture>>,
    /// three.js `scene.environmentIntensity` (default 1).
    pub environment_intensity: f32,
    /// three.js `scene.environmentRotation` (default zero).
    pub environment_rotation: crate::math::Euler,
    /// Alternate environment input: a CubeRenderTarget's cube view. When set,
    /// the renderer samples from the live RT contents (typically produced by
    /// a CubeCamera) instead of the CPU-backed `environment` cube texture.
    pub environment_cube_rt: Option<u32>,
    pub fog: FogParams,
    /// A participating medium the lights scatter in. `None` (the default) is
    /// clear air. Unlike `fog`, which fades what the camera sees toward a
    /// colour, it is lit: it shows where light passes and is dark where
    /// shadows fall, and a spot light's cookie cuts its shafts. The path
    /// tracer integrates it (CPU and GPU); the raster renderers march it
    /// along each surface's view ray, so the sky behind shows no shafts
    /// there.
    pub medium: Option<Medium>,
    /// Volumes that vary through space — smoke, fire, clouds — as voxel
    /// grids ([`GridVolume`](crate::grid_volume::GridVolume)). The path
    /// tracer renders them (CPU and GPU); the raster renderers do not draw
    /// them.
    pub volumes: Vec<crate::grid_volume::GridVolume>,
    /// Bounced light for the raster renderers: a box of irradiance probes
    /// ([`ProbeVolume`](crate::probe_volume::ProbeVolume)), usually baked by
    /// the path tracer. Surfaces inside it take their indirect diffuse light
    /// from it. The path tracer ignores it — it traces that light itself.
    pub probe_volume: Option<std::sync::Arc<crate::probe_volume::ProbeVolume>>,
}

impl Scene {
    /// Every visible [`PositionalAudio`](crate::audio::PositionalAudio) as
    /// `listener` hears it, for a playback backend to apply each frame. Uses
    /// the world matrices of the last update.
    #[cfg(feature = "audio")]
    pub fn audio_mix(
        &self,
        listener: &crate::audio::AudioListener,
    ) -> Vec<(ObjectId, crate::audio::SpatialMix)> {
        let mut mix = Vec::new();
        self.arena.traverse_visible(self.root, &mut |id, obj| {
            if let crate::core::ObjectKind::Audio(audio) = &obj.kind {
                mix.push((id, audio.mix(&obj.matrix_world, listener)));
            }
        });
        mix
    }

    /// Empty scene with dark gray background and no fog.
    pub fn new() -> Self {
        let mut arena = ObjectArena::new();
        let mut root_obj = Object3D::group();
        root_obj.name = "Scene".into();
        let root = arena.insert(root_obj);
        Self {
            arena,
            root,
            background: Color::from_hex(0x111111),
            background_alpha: 1.0,
            environment: None,
            environment_cube_rt: None,
            environment_intensity: 1.0,
            environment_rotation: crate::math::Euler::default(),
            fog: FogParams::default(),
            medium: None,
            volumes: Vec::new(),
            probe_volume: None,
        }
    }

    /// `scene.add(obj)` — insert and parent under the scene root.
    pub fn add(&mut self, obj: Object3D) -> ObjectId {
        let id = self.arena.insert(obj);
        self.arena.add_child(self.root, id);
        id
    }

    /// Convenience: build a light Object3D and add it to the scene.
    /// Geometry plus material into the scene, in one call.
    ///
    /// `scene.add(Object3D::mesh(Mesh::new(geometry, material)))` is three
    /// constructors deep to say one thing, and it is the single most repeated
    /// line in every example in this crate.
    pub fn add_mesh(
        &mut self,
        geometry: crate::core::BufferGeometry,
        material: crate::materials::Material,
    ) -> ObjectId {
        self.add(Object3D::mesh(crate::core::Mesh::new(geometry, material)))
    }

    pub fn add_light(&mut self, light: impl Into<Light>) -> ObjectId {
        self.add(Object3D::light(light))
    }

    /// Add under a specific parent (not the scene root).
    pub fn add_to(&mut self, parent: ObjectId, obj: Object3D) -> ObjectId {
        let id = self.arena.insert(obj);
        self.arena.add_child(parent, id);
        id
    }

    /// Give the scene root a fixed transform that every object inherits — the
    /// single orienting/centring group a host app (e.g. a viewer that rotates
    /// its whole scene) would otherwise keep on the CPU side. `update_world`
    /// composes it into each child's world matrix, so cameras, picking and
    /// rendering all see the objects in that frame. Takes the matrix as given
    /// (auto-recompose from position/quaternion/scale is turned off on the root).
    pub fn set_root_transform(&mut self, matrix: Matrix4) {
        if let Some(root) = self.arena.get_mut(self.root) {
            root.matrix = matrix;
            root.matrix_auto_update = false;
            root.matrix_world_auto_update = true;
        }
    }

    pub fn get(&self, id: ObjectId) -> Option<&Object3D> {
        self.arena.get(id)
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut Object3D> {
        self.arena.get_mut(id)
    }

    /// Refresh all `matrix_world`s. The renderer calls this each frame.
    /// Bring every world matrix up to date — what three.js's renderer does
    /// with `scene.updateMatrixWorld()` before drawing, and skips when the
    /// root's `matrix_world_auto_update` is off.
    pub fn update_world(&mut self) {
        if self
            .arena
            .get(self.root)
            .is_some_and(|r| !r.matrix_world_auto_update)
        {
            return;
        }
        self.arena
            .update_world_matrices(self.root, Matrix4::identity());
        // three.js's renderer runs `skeleton.update()` for each skinned mesh
        // it draws, from the bones' fresh world matrices.
        crate::core::update_skeletons(&mut self.arena);
    }

    /// three.js `lod.addLevel(object, distance, hysteresis)`: add `object` as
    /// a level of the LOD node `lod` ([`Object3D::lod`]), shown from
    /// `distance` outward. Returns its id.
    ///
    /// ```
    /// use threers::{Object3D, Scene, Vector3};
    ///
    /// let mut scene = Scene::new();
    /// let lod = scene.add(Object3D::lod());
    /// let detailed = scene.add_lod_level(lod, Object3D::group(), 0.0, 0.0);
    /// let coarse = scene.add_lod_level(lod, Object3D::group(), 20.0, 0.0);
    /// scene.update_world();
    /// scene.update_lods(Vector3::new(0.0, 0.0, 50.0), 1.0);
    /// assert!(!scene.get(detailed).unwrap().visible);
    /// assert!(scene.get(coarse).unwrap().visible);
    /// ```
    pub fn add_lod_level(
        &mut self,
        lod: ObjectId,
        object: Object3D,
        distance: f32,
        hysteresis: f32,
    ) -> ObjectId {
        let id = self.arena.insert(object);
        self.arena.add_lod_level(lod, id, distance, hysteresis);
        id
    }

    /// Show each visible auto-updating LOD's level for a camera at `eye`
    /// with three.js's `zoom` (the distance is divided by it), as three.js's
    /// renderer does while it walks the scene. The renderers call it after
    /// [`update_world`](Self::update_world) with the camera's
    /// [`position`](crate::cameras::Camera::position) and
    /// [`zoom`](crate::cameras::Camera::zoom); call it yourself to pick
    /// levels without rendering.
    pub fn update_lods(&mut self, eye: Vector3, zoom: f32) {
        self.arena.update_lods(self.root, eye, zoom);
    }

    /// Writes each object's [`flicker`](Object3D::flicker) at `time`
    /// seconds into the scene, for the frame about to be drawn: an object
    /// at level 0 is hidden, one partly shown has its materials' opacity and
    /// its light's intensity scaled. A flicker reaches what is under its
    /// object, multiplied by any flicker of their own. Call it once a frame,
    /// before rendering, with the time the frame will show at; nothing
    /// flickers until it is called.
    ///
    /// ```
    /// use threers::math::flicker::Flicker;
    /// use threers::{Object3D, Scene};
    ///
    /// let mut scene = Scene::new();
    /// let marker = scene.add(Object3D::group());
    /// scene.get_mut(marker).unwrap().flicker = Some(Flicker::square(15.0));
    /// scene.apply_flicker(0.05); // 0.75 of a cycle in
    /// assert!(!scene.get(marker).unwrap().visible);
    /// ```
    pub fn apply_flicker(&mut self, time: f64) {
        let mut stack = vec![(self.root, 1.0f32)];
        let mut children = Vec::new();
        while let Some((id, above)) = stack.pop() {
            let Some(obj) = self.arena.get_mut(id) else {
                continue;
            };
            // Most scenes flicker nothing: nothing to write, and nothing to give back.
            let level = above * obj.flicker.map_or(1.0, |f| f.level(time));
            if level < 1.0 || obj.flicker_saved.is_some() {
                obj.show_at(level);
            }
            // Hidden takes what is under it out of the frame too; it is
            // brought up to date when it shows again.
            if level > 0.0 {
                children.clone_from(&obj.children);
                stack.extend(children.iter().map(|&c| (c, level)));
            }
        }
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

/// A homogeneous participating medium ([`Scene::medium`]): haze, smoke,
/// the air of a dusty room — what the lights scatter in, so a spot light
/// through its cookie throws visible shafts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Medium {
    /// Extinction per world unit: light goes `1 / density` on average before
    /// it meets a particle. Haze in a room is about 0.02–0.2 per metre.
    pub density: f32,
    /// Of what a particle meets, the share scattered, per channel (the rest
    /// is absorbed): white for water droplets, darker for smoke.
    pub albedo: Vector3,
    /// Henyey–Greenstein anisotropy, −1 to 1: 0 scatters evenly, toward 1
    /// forward, as haze does (0.3–0.8), so shafts glow most looking into the
    /// light.
    pub anisotropy: f32,
    /// The box the medium fills, `(min, max)` in world space; `None` fills
    /// all space (and then the sky is lost in it, as in a real fog bank).
    pub bounds: Option<(Vector3, Vector3)>,
}

impl Default for Medium {
    fn default() -> Self {
        Self {
            density: 0.1,
            albedo: Vector3::ONE,
            anisotropy: 0.5,
            bounds: None,
        }
    }
}

impl Medium {
    /// The span of the ray `origin + t·dir` in the medium within `[0,
    /// t_max)`: `(enter, leave)`, or `None` for none.
    pub fn span(&self, origin: Vector3, dir: Vector3, t_max: f32) -> Option<(f32, f32)> {
        if self.density <= 0.0 {
            return None;
        }
        let Some((lo, hi)) = self.bounds else {
            return Some((0.0, t_max));
        };
        let (mut t0, mut t1) = (0.0f32, t_max);
        for (o, d, a, b) in [
            (origin.x, dir.x, lo.x, hi.x),
            (origin.y, dir.y, lo.y, hi.y),
            (origin.z, dir.z, lo.z, hi.z),
        ] {
            if d.abs() < 1e-12 {
                if o < a || o > b {
                    return None;
                }
                continue;
            }
            let (mut ta, mut tb) = ((a - o) / d, (b - o) / d);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
        }
        (t0 < t1).then_some((t0, t1))
    }

    /// What of light gets along the ray from 0 to `t_max` unscattered.
    pub fn transmittance(&self, origin: Vector3, dir: Vector3, t_max: f32) -> f32 {
        match self.span(origin, dir, t_max) {
            None => 1.0,
            Some((_, b)) if b.is_infinite() => 0.0,
            Some((a, b)) => (-(b - a) * self.density).exp(),
        }
    }

    /// The Henyey–Greenstein phase function for the angle whose cosine is
    /// `cos` between the travelling direction and the scattered one.
    pub fn phase(&self, cos: f32) -> f32 {
        let g = self.anisotropy.clamp(-0.99, 0.99);
        let denom = 1.0 + g * g - 2.0 * g * cos;
        (1.0 - g * g) / (4.0 * std::f32::consts::PI * denom * denom.max(1e-12).sqrt())
    }

    /// A direction scattered from travelling `dir`, drawn from [`Self::phase`]
    /// with uniform numbers `u1`, `u2`; its density is `phase` of the cosine.
    pub fn sample_phase(&self, dir: Vector3, u1: f32, u2: f32) -> Vector3 {
        let g = self.anisotropy.clamp(-0.99, 0.99);
        let cos = if g.abs() < 1e-3 {
            1.0 - 2.0 * u1
        } else {
            let s = (1.0 - g * g) / (1.0 - g + 2.0 * g * u1);
            ((1.0 + g * g - s * s) / (2.0 * g)).clamp(-1.0, 1.0)
        };
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        let phi = std::f32::consts::TAU * u2;
        // A frame about `dir` (Duff et al. 2017).
        let sign = if dir.z >= 0.0 { 1.0 } else { -1.0 };
        let a = -1.0 / (sign + dir.z);
        let b = dir.x * dir.y * a;
        let t = Vector3::new(1.0 + sign * dir.x * dir.x * a, sign * b, -sign * dir.x);
        let bt = Vector3::new(b, sign + dir.y * dir.y * a, -dir.y);
        (t * (sin * phi.cos()) + bt * (sin * phi.sin()) + dir * cos).normalize()
    }
}

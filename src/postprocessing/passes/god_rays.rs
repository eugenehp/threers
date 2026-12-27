//! GodRaysPass, threers's own: light shafts as a radial blur of an occlusion
//! mask toward the light on screen (GPU Gems 3, ch. 13).

use std::sync::Arc;

use super::basic::out;
use crate::core::ObjectId;
use crate::materials::{BasicMaterial, Material};
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw, Visibility};
use crate::postprocessing::params::{
    assign_array, assign_bool, assign_f32, ParamInfo, ParamKind, ParamValue,
};
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// Light shafts, threers's own: what lets light through is drawn into a
/// small mask, the mask is smeared along each pixel's line to the light on
/// screen, and the result is added to the frame in linear light, tinted by
/// `color`.
///
/// The mask comes one of two ways:
///
/// * **Sky** (no `sources`, the default): the background lets light
///   through and every mesh blocks it — a sun behind trees or clouds of
///   geometry. Only the background within `sunSize` of the light counts,
///   so the whole sky does not glow. Meshes that should not block — a sky
///   dome, a skybox mesh — go in `ignore`.
/// * **Sources**: the listed meshes (and their children) let light through
///   and everything else blocks it — a lamp, a window, a sun mesh. The
///   light is then their centre, and `lightPosition` is not used.
///
/// `lightPosition` is a world point, or, with `directional`, the direction
/// toward the light (a sun at infinity). The shafts fade out as the light
/// leaves the screen and are gone once it is behind the camera — this is a
/// screen-space effect, and a light off screen casts none. An orthographic
/// camera sees a directional light nowhere, so it casts none there either.
///
/// `intensity` is the light added where the whole path to the light is
/// open (the result is a weighted average, so it does not grow with
/// `samples`); `density` how much of the way to the light each pixel
/// looks, 1 all of it; `decay` the weight lost per sample, which shortens
/// the shafts; `resolution` the mask's size as a fraction of the frame.
/// The mask draws every mesh opaque, so cut-out leaves block as their
/// whole quads.
#[derive(Debug)]
pub struct GodRaysPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub light_position: [f32; 3],
    pub directional: bool,
    pub sources: Vec<ObjectId>,
    pub ignore: Vec<ObjectId>,
    pub color: Color,
    pub intensity: f32,
    pub density: f32,
    pub decay: f32,
    pub samples: u32,
    pub sun_size: f32,
    pub resolution: f32,
    /// Keep the frame's alpha meaningful: where shafts are added, alpha becomes at least their
    /// strength, so they show over a transparent canvas (and the pixel stays a valid
    /// premultiplied one). Off: the frame's alpha passes through unchanged.
    pub preserve_alpha: bool,
    open: Arc<Material>,
    blocked: Arc<Material>,
    mask_rt: Option<Target>,
    rays_rt: Option<Target>,
}

impl GodRaysPass {
    /// Shafts from `light_position`, a world point, in the sky mode.
    pub fn new(scene: usize, camera: usize, light_position: [f32; 3]) -> Self {
        let flat = |c: Color| {
            let mut m = BasicMaterial::new(c);
            m.side = 2;
            m.tone_mapped = false;
            Arc::new(Material::Basic(m))
        };
        Self {
            state: PassState::default(),
            scene,
            camera,
            light_position,
            directional: false,
            sources: Vec::new(),
            ignore: Vec::new(),
            color: Color::new(1.0, 0.95, 0.85),
            intensity: 0.8,
            density: 1.0,
            decay: 0.97,
            samples: 64,
            sun_size: 0.3,
            resolution: 0.5,
            preserve_alpha: false,
            open: flat(Color::WHITE),
            blocked: flat(Color::BLACK),
            mask_rt: None,
            rays_rt: None,
        }
    }

    /// Shafts from a sun at infinity in `direction` (toward the light).
    pub fn directional(scene: usize, camera: usize, direction: [f32; 3]) -> Self {
        let mut p = Self::new(scene, camera, direction);
        p.directional = true;
        p
    }

    /// Shafts from `sources`, the meshes that let light through.
    pub fn from_sources(scene: usize, camera: usize, sources: Vec<ObjectId>) -> Self {
        let mut p = Self::new(scene, camera, [0.0; 3]);
        p.sources = sources;
        p.sun_size = 0.0;
        p
    }

    /// The light's homogeneous world position: the sources' centre, else
    /// `light_position` as a point or a direction.
    fn light(&self, ctx: &mut PassContext<'_, '_>) -> [f32; 4] {
        if !self.sources.is_empty()
            && let Some(scene) = ctx.scene_mut(self.scene)
        {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0;
            for &id in &self.sources {
                if let Some(obj) = scene.arena.get(id) {
                    let p = obj.world_position();
                    sum = [sum[0] + p.x, sum[1] + p.y, sum[2] + p.z];
                    n += 1.0;
                }
            }
            if n > 0.0 {
                return [sum[0] / n, sum[1] / n, sum[2] / n, 1.0];
            }
        }
        let [x, y, z] = self.light_position;
        [x, y, z, if self.directional { 0.0 } else { 1.0 }]
    }

    /// The light in texture-space uv (v down) and how much of the shafts
    /// to keep: 1 on screen, falling to 0 a third of a screen off it, and 0
    /// behind the camera.
    fn light_on_screen(&self, ctx: &mut PassContext<'_, '_>) -> ([f32; 2], f32) {
        let light = self.light(ctx);
        let Some(camera) = ctx.camera(self.camera) else {
            return ([0.5, 0.5], 0.0);
        };
        let apply = |m: &[f32; 16], v: &[f32; 4]| -> [f32; 4] {
            std::array::from_fn(|r| (0..4).map(|c| m[c * 4 + r] * v[c]).sum())
        };
        // Behind the camera (which looks down -z) there are none, whichever
        // the projection: an orthographic one would still put it on screen.
        let view = apply(&camera.view_matrix().elements, &light);
        let clip = apply(&camera.projection_matrix().elements, &view);
        if view[2] >= 0.0 || clip[3] <= 1e-6 {
            return ([0.5, 0.5], 0.0);
        }
        let uv = [clip[0] / clip[3] * 0.5 + 0.5, 0.5 - clip[1] / clip[3] * 0.5];
        let outside = |v: f32| (v - 0.5).abs() - 0.5;
        let off = outside(uv[0]).max(outside(uv[1])).max(0.0);
        (uv, (1.0 - off * 3.0).clamp(0.0, 1.0))
    }
}

impl Pass for GodRaysPass {
    pass_common!("GodRaysPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (light_uv, fade) = self.light_on_screen(ctx);
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        if fade <= 0.0 || self.intensity <= 0.0 {
            ctx.fx(Fx::copy(read, 1.0).blend(PostFxBlend::Overwrite), dest);
            return;
        }

        let scale = self.resolution.clamp(0.05, 1.0);
        let mw = ((read.width() as f32 * scale).round() as u32).max(1);
        let mh = ((read.height() as f32 * scale).round() as u32).max(1);
        let mask = ctx.target(&mut self.mask_rt, mw, mh);
        let rays = ctx.target(&mut self.rays_rt, mw, mh);

        // The mask is flat white and black: no fog or lit medium over it.
        let (fog, medium) = match ctx.scene_mut(self.scene) {
            Some(scene) => (
                std::mem::take(&mut scene.fog),
                std::mem::take(&mut scene.medium),
            ),
            None => return,
        };
        let sky = self.sources.is_empty();
        ctx.render_scene(
            Dest::Target(&mask),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: sky.then(|| self.blocked.clone()),
                override_by_selection: (!sky).then(|| {
                    (
                        self.sources.clone(),
                        self.open.clone(),
                        self.blocked.clone(),
                    )
                }),
                visibility: Visibility::Except(self.ignore.clone()),
                clear: Some((if sky { Color::WHITE } else { Color::BLACK }, 1.0)),
                ..SceneDraw::default()
            },
        );
        if let Some(scene) = ctx.scene_mut(self.scene) {
            scene.fog = fog;
            scene.medium = medium;
        }

        let aspect = read.width() as f32 / read.height().max(1) as f32;
        ctx.fx(
            Fx::new(kinds::GOD_RAYS)
                .input(&mask)
                .p2([light_uv[0], light_uv[1], self.density, self.decay])
                .p3([self.samples as f32, self.sun_size, aspect, 0.0])
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&rays),
        );
        let k = self.intensity * fade;
        ctx.fx(
            Fx::new(kinds::ADD_SCALED)
                .input(read)
                .depth(&rays)
                .linear_aux()
                .p2([self.color.r * k, self.color.g * k, self.color.b * k, 0.0])
                .p3([if self.preserve_alpha { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0])
                .blend(PostFxBlend::Overwrite),
            dest,
        );
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("lightPosition", ParamKind::Vec3),
            ("directional", ParamKind::Bool),
            ("sources", ParamKind::Objects),
            ("ignore", ParamKind::Objects),
            ("color", ParamKind::Color),
            ("intensity", ParamKind::Float),
            ("density", ParamKind::Float),
            ("decay", ParamKind::Float),
            ("samples", ParamKind::Int),
            ("sunSize", ParamKind::Float),
            ("resolution", ParamKind::Float),
            ("preserveAlpha", ParamKind::Bool),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "lightPosition" => ParamValue::Vec3(self.light_position),
            "directional" => ParamValue::Bool(self.directional),
            "sources" => ParamValue::Objects(self.sources.clone()),
            "ignore" => ParamValue::Objects(self.ignore.clone()),
            "color" => ParamValue::Color([self.color.r, self.color.g, self.color.b]),
            "intensity" => ParamValue::Float(self.intensity),
            "density" => ParamValue::Float(self.density),
            "decay" => ParamValue::Float(self.decay),
            "samples" => ParamValue::Int(self.samples as i32),
            "sunSize" => ParamValue::Float(self.sun_size),
            "resolution" => ParamValue::Float(self.resolution),
            "preserveAlpha" => ParamValue::Bool(self.preserve_alpha),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "lightPosition" => assign_array(&mut self.light_position, &value),
            "directional" => assign_bool(&mut self.directional, &value),
            "sources" | "ignore" => match value {
                ParamValue::Objects(ids) => {
                    *if name == "sources" {
                        &mut self.sources
                    } else {
                        &mut self.ignore
                    } = ids;
                    true
                }
                _ => false,
            },
            "color" => value
                .as_array::<3>()
                .map(|c| self.color = Color::new(c[0], c[1], c[2]))
                .is_some(),
            "intensity" => assign_f32(&mut self.intensity, &value),
            "density" => assign_f32(&mut self.density, &value),
            "decay" => assign_f32(&mut self.decay, &value),
            "samples" => value
                .as_i32()
                .map(|v| self.samples = v.clamp(1, 128) as u32)
                .is_some(),
            "sunSize" => assign_f32(&mut self.sun_size, &value),
            "resolution" => assign_f32(&mut self.resolution, &value),
            "preserveAlpha" => assign_bool(&mut self.preserve_alpha, &value),
            _ => false,
        }
    }

    fn scene_slots(&self) -> Vec<(usize, usize)> {
        vec![(self.scene, self.camera)]
    }

    fn set_scene_slot(&mut self, n: usize, scene: usize, camera: usize) {
        if n == 0 {
            self.scene = scene;
            self.camera = camera;
        }
    }
}

//! The passes that read the scene's geometry back from depth and normal
//! prepasses: SSAOPass, SAOPass, SSRPass and OutlinePass, and threers's own
//! MotionBlurPass.

use std::collections::HashMap;
use std::sync::Arc;

use super::basic::out;
use crate::core::ObjectId;
use crate::core::ObjectKind;
use crate::materials::{BasicMaterial, Material, NormalMaterial, ShaderMaterial};
use crate::math::Color;
use crate::math::Matrix4;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw, Visibility};
use crate::postprocessing::params::{assign_bool, assign_f32, ParamInfo, ParamKind, ParamValue};
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::random::{random, SimplexNoise};
use crate::postprocessing::target::Target;
use crate::postprocessing::upload;
use crate::renderer::{PostFxBlend, PostFxNoise};
use crate::textures::Texture;

pub(super) fn normal_material() -> Arc<Material> {
    Arc::new(Material::Normal(NormalMaterial::new()))
}

/// An opaque material for a depth-only pass, both faces drawn.
pub(super) fn depth_material(double_sided: bool) -> Arc<Material> {
    let mut m = BasicMaterial::new(Color::WHITE);
    if double_sided {
        m.side = 2;
    }
    Arc::new(Material::Basic(m))
}

/// Where several draws meant for `dest` go: a stand-in when it is the
/// screen (see [`PassContext::screen_stand_in`]), else `dest` itself.
fn composite_dest(
    ctx: &mut PassContext<'_, '_>,
    to_screen: bool,
    target: &Target,
) -> Option<Target> {
    if to_screen {
        ctx.screen_stand_in()
    } else {
        Some(target.clone())
    }
}

fn composite_into<'t>(to_screen: bool, t: &'t Target) -> Dest<'t> {
    if to_screen {
        Dest::StandIn(t)
    } else {
        Dest::Target(t)
    }
}

// ---------------------------------------------------------------------------

/// three.js `SSAOPass.OUTPUT`.
pub mod ssao_output {
    pub const DEFAULT: i32 = 0;
    pub const SSAO: i32 = 1;
    pub const BLUR: i32 = 2;
    pub const DEPTH: i32 = 3;
    pub const NORMAL: i32 = 4;
}

/// three.js `SSAOPass(scene, camera, width, height, kernelSize)`.
///
/// The sample kernel and the rotation noise are drawn from
/// [`random`](crate::postprocessing::random::random) in three.js's order —
/// the kernel, then `SimplexNoise`'s permutation, then the noise
/// coordinates — so a seeded run builds three.js's exactly.
#[derive(Debug)]
pub struct SsaoPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub width: u32,
    pub height: u32,
    pub kernel_radius: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    /// One of [`ssao_output`].
    pub output: i32,
    kernel_size: u32,
    kernel: Vec<[f32; 3]>,
    noise: [f32; 16],
    normal_material: Arc<Material>,
    normal_rt: Option<Target>,
    ssao_rt: Option<Target>,
    blur_rt: Option<Target>,
}

impl SsaoPass {
    pub fn new(scene: usize, camera: usize, width: u32, height: u32, kernel_size: u32) -> Self {
        let mut p = Self {
            state: PassState {
                clear: true,
                ..PassState::default()
            },
            scene,
            camera,
            width: width.max(1),
            height: height.max(1),
            kernel_radius: 8.0,
            min_distance: 0.005,
            max_distance: 0.1,
            output: ssao_output::DEFAULT,
            kernel_size: kernel_size.clamp(1, 32),
            kernel: Vec::new(),
            noise: [0.0; 16],
            normal_material: normal_material(),
            normal_rt: None,
            ssao_rt: None,
            blur_rt: None,
        };
        p.generate_sample_kernel(kernel_size);
        p.generate_random_kernel_rotations();
        p
    }

    /// three.js `generateSampleKernel`: points in the +z hemisphere, denser
    /// towards the centre. (The shader's kernel holds 32.)
    pub fn generate_sample_kernel(&mut self, kernel_size: u32) {
        let n = kernel_size.max(1);
        self.kernel_size = n.min(32);
        self.kernel = (0..n)
            .map(|i| {
                let x = random() * 2.0 - 1.0;
                let y = random() * 2.0 - 1.0;
                let z = random();
                let len = (x * x + y * y + z * z).sqrt();
                let (x, y, z) = if len > 0.0 {
                    (x / len, y / len, z / len)
                } else {
                    (0.0, 0.0, 0.0)
                };
                let mut scale = i as f64 / n as f64;
                scale = 0.1 + (1.0 - 0.1) * (scale * scale);
                [(x * scale) as f32, (y * scale) as f32, (z * scale) as f32]
            })
            .collect();
    }

    /// three.js `generateRandomKernelRotations`: a 4×4 simplex-noise texture.
    pub fn generate_random_kernel_rotations(&mut self) {
        let simplex = SimplexNoise::new();
        for v in self.noise.iter_mut() {
            let x = random() * 2.0 - 1.0;
            let y = random() * 2.0 - 1.0;
            *v = simplex.noise3d(x, y, 0.0) as f32;
        }
    }

    pub fn kernel(&self) -> &[[f32; 3]] {
        &self.kernel
    }

    pub fn noise(&self) -> &[f32; 16] {
        &self.noise
    }
}

impl Pass for SsaoPass {
    pass_common!("SSAOPass");

    fn set_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = (self.width, self.height);
        let normal = ctx.target(&mut self.normal_rt, w, h);
        // Normals and depth, meshes only. three.js clears to 0x7777ff and the
        // scene's colour background clears again over it; the second wins.
        ctx.render_scene(
            Dest::Target(&normal),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: Some(self.normal_material.clone()),
                visibility: Visibility::MeshesOnly,
                ..SceneDraw::default()
            },
        );

        let weights: Vec<[f32; 4]> = self
            .kernel
            .iter()
            .take(32)
            .map(|k| [k[0], k[1], k[2], 0.0])
            .collect();
        ctx.renderer.set_postfx_kernel(&weights);
        ctx.renderer.set_ssao_noise(&self.noise);
        let mut camera = ctx.postfx_camera(self.camera);
        camera.kernel_radius = self.kernel_radius;
        camera.kernel_size = self.kernel_size;

        let ssao = ctx.target(&mut self.ssao_rt, w, h);
        ctx.fx(
            Fx::new(kinds::SSAO)
                .input(read)
                .normal(&normal)
                .hw_depth(&normal)
                .camera(camera.clone())
                .p2([self.min_distance, self.max_distance, 0.0, 0.0])
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&ssao),
        );
        let blur = ctx.target(&mut self.blur_rt, w, h);
        ctx.fx(
            Fx::new(kinds::SSAO_BLUR)
                .input(&ssao)
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&blur),
        );

        let to_screen = self.state.render_to_screen;
        let dest = out(&self.state, write);
        match self.output {
            ssao_output::SSAO => ctx.fx(Fx::copy(&ssao, 1.0).blend(PostFxBlend::Overwrite), dest),
            ssao_output::BLUR => ctx.fx(Fx::copy(&blur, 1.0).blend(PostFxBlend::Overwrite), dest),
            ssao_output::DEPTH => ctx.fx(
                Fx::new(kinds::DEPTH_VIEW)
                    .hw_depth(&normal)
                    .camera(camera)
                    .blend(PostFxBlend::Overwrite),
                dest,
            ),
            ssao_output::NORMAL => {
                ctx.fx(Fx::copy(&normal, 1.0).blend(PostFxBlend::Overwrite), dest)
            }
            _ => {
                // The beauty, then the blurred occlusion multiplied in.
                let Some(t) = composite_dest(ctx, to_screen, write) else {
                    return;
                };
                let d = composite_into(to_screen, &t);
                ctx.fx(Fx::copy(read, 1.0).blend(PostFxBlend::Overwrite), d);
                ctx.fx(Fx::copy(&blur, 1.0).blend(PostFxBlend::Multiply), d);
                if to_screen {
                    ctx.present_stand_in(&t);
                }
            }
        }
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("kernelRadius", ParamKind::Float),
            ParamInfo::prop("minDistance", ParamKind::Float),
            ParamInfo::prop("maxDistance", ParamKind::Float),
            ParamInfo::prop("output", ParamKind::Int),
            ParamInfo::prop("width", ParamKind::Int),
            ParamInfo::prop("height", ParamKind::Int),
            ParamInfo::prop("kernelSize", ParamKind::Int),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "kernelRadius" => ParamValue::Float(self.kernel_radius),
            "minDistance" => ParamValue::Float(self.min_distance),
            "maxDistance" => ParamValue::Float(self.max_distance),
            "output" => ParamValue::Int(self.output),
            "width" => ParamValue::Int(self.width as i32),
            "height" => ParamValue::Int(self.height as i32),
            "kernelSize" => ParamValue::Int(self.kernel_size as i32),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "kernelRadius" => assign_f32(&mut self.kernel_radius, &value),
            "minDistance" => assign_f32(&mut self.min_distance, &value),
            "maxDistance" => assign_f32(&mut self.max_distance, &value),
            "output" => value.as_i32().map(|v| self.output = v).is_some(),
            "width" => value
                .as_i32()
                .map(|v| self.width = v.max(1) as u32)
                .is_some(),
            "height" => value
                .as_i32()
                .map(|v| self.height = v.max(1) as u32)
                .is_some(),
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

// ---------------------------------------------------------------------------

/// three.js `SAOPass.OUTPUT`.
pub mod sao_output {
    pub const DEFAULT: i32 = 0;
    pub const SAO: i32 = 1;
    pub const NORMAL: i32 = 2;
}

/// three.js `SAOPass(scene, camera, resolution)`: scalable ambient obscurance
/// from a normal-and-depth prepass, blurred with the depth-limited blur,
/// multiplied into `readBuffer`. Its `params` object's fields are the
/// parameters here (`saoBias`, `saoIntensity`, …).
#[derive(Debug)]
pub struct SaoPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub output: i32,
    pub sao_bias: f32,
    pub sao_intensity: f32,
    pub sao_scale: f32,
    pub sao_kernel_radius: f32,
    pub sao_min_resolution: f32,
    pub sao_blur: bool,
    pub sao_blur_radius: f32,
    pub sao_blur_std_dev: f32,
    pub sao_blur_depth_cutoff: f32,
    width: u32,
    height: u32,
    normal_material: Arc<Material>,
    normal_rt: Option<Target>,
    sao_rt: Option<Target>,
    blur_rt: Option<Target>,
}

impl SaoPass {
    pub fn new(scene: usize, camera: usize, width: u32, height: u32) -> Self {
        Self {
            state: PassState {
                clear: true,
                ..PassState::swapping(false)
            },
            scene,
            camera,
            output: sao_output::DEFAULT,
            sao_bias: 0.5,
            sao_intensity: 0.18,
            sao_scale: 1.0,
            sao_kernel_radius: 100.0,
            sao_min_resolution: 0.0,
            sao_blur: true,
            sao_blur_radius: 8.0,
            sao_blur_std_dev: 4.0,
            sao_blur_depth_cutoff: 0.01,
            width: width.max(1),
            height: height.max(1),
            normal_material: normal_material(),
            normal_rt: None,
            sao_rt: None,
            blur_rt: None,
        }
    }
}

/// three.js `BlurShaderUtils`' `gaussian`.
fn gaussian(x: f64, std_dev: f64) -> f64 {
    (-(x * x) / (2.0 * (std_dev * std_dev))).exp() / ((2.0 * std::f64::consts::PI).sqrt() * std_dev)
}

impl Pass for SaoPass {
    pass_common!("SAOPass");

    fn set_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = (self.width, self.height);
        let to_screen = self.state.render_to_screen;
        // Onto the screen three.js first copies readBuffer and later
        // multiplies the occlusion over it: both into a stand-in.
        let stand_in = if to_screen {
            let Some(s) = ctx.screen_stand_in() else {
                return;
            };
            ctx.fx(
                Fx::copy(read, 1.0).blend(PostFxBlend::Overwrite),
                Dest::StandIn(&s),
            );
            Some(s)
        } else {
            None
        };

        let normal = ctx.target(&mut self.normal_rt, w, h);
        ctx.render_scene(
            Dest::Target(&normal),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: Some(self.normal_material.clone()),
                ..SceneDraw::default()
            },
        );

        let camera = ctx.postfx_camera(self.camera);
        let perspective = if ctx.camera_is_perspective(self.camera) {
            1.0
        } else {
            0.0
        };
        let white = [1.0, 1.0, 1.0, 1.0];
        let sao = ctx.target(&mut self.sao_rt, w, h);
        ctx.fx(
            Fx::new(kinds::SAO)
                .normal(&normal)
                .hw_depth(&normal)
                .camera(camera.clone())
                .p2([
                    self.sao_bias,
                    self.sao_intensity,
                    self.sao_scale,
                    self.sao_kernel_radius,
                ])
                .p3([self.sao_min_resolution, 0.0, perspective, 0.0])
                .clear_color(white),
            Dest::Target(&sao),
        );

        if self.sao_blur {
            let radius = self.sao_blur_radius.floor().clamp(0.0, 127.0) as usize;
            let std_dev = self.sao_blur_std_dev as f64;
            let mut weights = vec![[0f32; 4]; 32];
            for i in 0..=radius {
                weights[i / 4][i % 4] = gaussian(i as f64, std_dev) as f32;
            }
            ctx.renderer.set_postfx_kernel(&weights);
            let cutoff = self.sao_blur_depth_cutoff * (camera.far - camera.near);
            let blur = ctx.target(&mut self.blur_rt, w, h);
            let blur_fx = |input: &Target, dir: [f32; 2]| {
                Fx::new(kinds::DEPTH_LIMITED_BLUR)
                    .input(input)
                    .hw_depth(&normal)
                    .camera(camera.clone())
                    .p2([radius as f32, dir[0], dir[1], cutoff])
                    .p3([perspective, 0.0, 0.0, 0.0])
                    .clear_color(white)
            };
            ctx.fx(blur_fx(&sao, [0.0, 1.0]), Dest::Target(&blur));
            ctx.fx(blur_fx(&blur, [1.0, 0.0]), Dest::Target(&sao));
        }

        let source = if self.output == sao_output::NORMAL {
            &normal
        } else {
            &sao
        };
        let blend = if self.output == sao_output::DEFAULT {
            PostFxBlend::Multiply
        } else {
            PostFxBlend::Overwrite
        };
        let copy = Fx::copy(source, 1.0).blend(blend);
        match stand_in {
            Some(s) => {
                ctx.fx(copy, Dest::StandIn(&s));
                ctx.present_stand_in(&s);
            }
            None => ctx.fx(copy, Dest::Target(read)),
        }
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("output", ParamKind::Int),
            ("saoBias", ParamKind::Float),
            ("saoIntensity", ParamKind::Float),
            ("saoScale", ParamKind::Float),
            ("saoKernelRadius", ParamKind::Float),
            ("saoMinResolution", ParamKind::Float),
            ("saoBlur", ParamKind::Bool),
            ("saoBlurRadius", ParamKind::Float),
            ("saoBlurStdDev", ParamKind::Float),
            ("saoBlurDepthCutoff", ParamKind::Float),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "output" => ParamValue::Int(self.output),
            "saoBias" => ParamValue::Float(self.sao_bias),
            "saoIntensity" => ParamValue::Float(self.sao_intensity),
            "saoScale" => ParamValue::Float(self.sao_scale),
            "saoKernelRadius" => ParamValue::Float(self.sao_kernel_radius),
            "saoMinResolution" => ParamValue::Float(self.sao_min_resolution),
            "saoBlur" => ParamValue::Bool(self.sao_blur),
            "saoBlurRadius" => ParamValue::Float(self.sao_blur_radius),
            "saoBlurStdDev" => ParamValue::Float(self.sao_blur_std_dev),
            "saoBlurDepthCutoff" => ParamValue::Float(self.sao_blur_depth_cutoff),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "output" => value.as_i32().map(|v| self.output = v).is_some(),
            "saoBias" => assign_f32(&mut self.sao_bias, &value),
            "saoIntensity" => assign_f32(&mut self.sao_intensity, &value),
            "saoScale" => assign_f32(&mut self.sao_scale, &value),
            "saoKernelRadius" => assign_f32(&mut self.sao_kernel_radius, &value),
            "saoMinResolution" => assign_f32(&mut self.sao_min_resolution, &value),
            "saoBlur" => assign_bool(&mut self.sao_blur, &value),
            "saoBlurRadius" => assign_f32(&mut self.sao_blur_radius, &value),
            "saoBlurStdDev" => assign_f32(&mut self.sao_blur_std_dev, &value),
            "saoBlurDepthCutoff" => assign_f32(&mut self.sao_blur_depth_cutoff, &value),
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

// ---------------------------------------------------------------------------

/// Camera motion blur, threers's own: each pixel smeared along the path it
/// took across the screen since the last frame, found from a depth prepass
/// and the camera's view-projection then and now. It blurs what the camera's
/// own movement moves — a pan, a turn, a dolly. With `perObject` it blurs
/// what moves too: each mesh draws its own velocity, from its transform this
/// frame and last, and McGuire et al.'s reconstruction filter (2012) smears
/// it — past its own silhouette over what is behind, as a shutter would —
/// where the camera-only blur leaves a moving object's outline hard. Meshes
/// are taken as rigid: a skinned mesh's bones and an instanced mesh's
/// per-instance matrices moving do not count, only the whole object.
///
/// `intensity` is the shutter as a fraction of the frame (1 smears the whole
/// way, 0.5 is a 180° shutter); `samples` the taps along the path;
/// `maxBlur` the longest path, in uv, so a cut does not smear the frame.
/// The first frame, and the first after [`MotionBlurPass::reset`], is sharp.
#[derive(Debug)]
pub struct MotionBlurPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub intensity: f32,
    pub samples: u32,
    pub max_blur: f32,
    width: u32,
    height: u32,
    pub per_object: bool,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
    previous: Option<[f32; 16]>,
    velocity: VelocityPrepass,
    tile_rt: Option<Target>,
    neighbor_rt: Option<Target>,
}

/// A mesh's screen velocity this frame, in texture-space uv: `u_data` 0–3
/// take this frame's world positions to last frame's (the last model matrix
/// times the inverse of this one), 4–7 are last frame's view-projection.
const VELOCITY_WGSL: &str = r#"
@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let back = mat4x4<f32>(u_data.data[0], u_data.data[1], u_data.data[2], u_data.data[3]);
    let last_vp = mat4x4<f32>(u_data.data[4], u_data.data[5], u_data.data[6], u_data.data[7]);
    let now = frame.view_proj * vec4<f32>(in.world_pos, 1.0);
    let then = last_vp * (back * vec4<f32>(in.world_pos, 1.0));
    var v = vec2<f32>(0.0);
    if (then.w > 1e-6) {
        v = (now.xy / now.w - then.xy / then.w) * vec2<f32>(0.5, -0.5);
    }
    return vec4<f32>(v, 0.0, 1.0);
}
"#;

/// Each mesh's screen velocity, drawn with its own [`VELOCITY_WGSL`]
/// material fed its transform last frame and this: texture-space uv per
/// frame in rg, alpha 1 where a mesh was drawn, and the depth alongside.
/// Shared by MotionBlurPass and TemporalAaPass.
#[derive(Debug, Default)]
pub(super) struct VelocityPrepass {
    materials: HashMap<ObjectId, Arc<Material>>,
    previous_models: HashMap<ObjectId, Matrix4>,
    rt: Option<Target>,
}

impl VelocityPrepass {
    /// Forget last frame's transforms: every mesh reads as still.
    pub(super) fn reset(&mut self) {
        self.previous_models.clear();
    }

    /// The velocities drawn last, kept until the next draw.
    pub(super) fn last(&self) -> Option<Target> {
        self.rt.clone()
    }

    /// Draw the velocities, `last_vp` being last frame's (unjittered)
    /// view-projection; meshes gone from the scene are forgotten.
    pub(super) fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        scene: usize,
        camera: usize,
        width: u32,
        height: u32,
        last_vp: &[f32; 16],
    ) -> Target {
        let mut now = HashMap::new();
        if let Some(s) = ctx.scene_mut(scene) {
            for (id, obj) in s.arena.nodes.iter() {
                if matches!(
                    obj.kind,
                    ObjectKind::Mesh(_) | ObjectKind::SkinnedMesh(_) | ObjectKind::InstancedMesh(_)
                ) {
                    now.insert(id, obj.matrix_world);
                }
            }
        }
        let col = |e: &[f32; 16], c: usize| [e[c * 4], e[c * 4 + 1], e[c * 4 + 2], e[c * 4 + 3]];
        let mut overrides = HashMap::new();
        for (&id, model) in &now {
            let last = self.previous_models.get(&id).copied().unwrap_or(*model);
            let back = last.multiply(&model.invert()).elements;
            let material = self
                .materials
                .entry(id)
                .or_insert_with(|| Arc::new(Material::Shader(ShaderMaterial::new(VELOCITY_WGSL))));
            if let Material::Shader(m) = &**material {
                m.set_data(&[
                    col(&back, 0),
                    col(&back, 1),
                    col(&back, 2),
                    col(&back, 3),
                    col(last_vp, 0),
                    col(last_vp, 1),
                    col(last_vp, 2),
                    col(last_vp, 3),
                ]);
            }
            overrides.insert(id, material.clone());
        }
        self.materials.retain(|id, _| now.contains_key(id));
        self.previous_models = now;
        let velocity = ctx.target(&mut self.rt, width, height);
        ctx.render_scene(
            Dest::Target(&velocity),
            &SceneDraw {
                scene,
                camera,
                per_object: overrides,
                visibility: Visibility::MeshesOnly,
                clear: Some((Color::BLACK, 0.0)),
                ..SceneDraw::default()
            },
        );
        velocity
    }
}

impl MotionBlurPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        Self {
            state: PassState::default(),
            scene,
            camera,
            intensity: 1.0,
            samples: 16,
            max_blur: 0.05,
            width: 1,
            height: 1,
            per_object: false,
            depth_material: depth_material(false),
            depth_rt: None,
            previous: None,
            velocity: VelocityPrepass::default(),
            tile_rt: None,
            neighbor_rt: None,
        }
    }

    /// Forget the last frame's camera and objects — after a cut, so the next
    /// frame is not smeared from where they were.
    pub fn reset(&mut self) {
        self.previous = None;
        self.velocity.reset();
    }

    /// The per-object path: a velocity prepass, its tile and neighbour
    /// maxima, and the gather.
    fn render_per_object(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        view_proj: Matrix4,
        previous: Option<[f32; 16]>,
    ) {
        let last_vp = previous.unwrap_or(view_proj.elements);
        let (w, h) = (read.width(), read.height());
        let velocity = self
            .velocity
            .render(ctx, self.scene, self.camera, w, h, &last_vp);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        cam.proj = last_vp;
        let perspective = if ctx.camera_is_perspective(self.camera) {
            1.0
        } else {
            0.0
        };
        // Tiles as wide as the longest blur, in pixels.
        let tile = ((self.max_blur * w.max(h) as f32 * 0.5).ceil() as u32).clamp(1, 64);
        let p2 = [
            self.intensity,
            self.samples as f32,
            self.max_blur,
            tile as f32,
        ];
        let p3 = [perspective, 0.0, 0.0, 0.0];
        let (tw, th) = (w.div_ceil(tile), h.div_ceil(tile));
        let tiles = ctx.target(&mut self.tile_rt, tw, th);
        let neighbors = ctx.target(&mut self.neighbor_rt, tw, th);
        let over = PostFxBlend::Overwrite;
        ctx.fx(
            Fx::new(kinds::MOTION_TILE_MAX)
                .normal(&velocity)
                .hw_depth(&velocity)
                .camera(cam.clone())
                .p2(p2)
                .p3(p3)
                .blend(over),
            Dest::Target(&tiles),
        );
        ctx.fx(
            Fx::new(kinds::MOTION_NEIGHBOR_MAX)
                .input(&tiles)
                .blend(over),
            Dest::Target(&neighbors),
        );
        let fx = Fx::new(kinds::MOTION_GATHER)
            .input(read)
            .depth(&neighbors)
            .normal(&velocity)
            .hw_depth(&velocity)
            .camera(cam)
            .p2(p2)
            .p3(p3);
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(fx.blend(over), dest);
    }
}

impl Pass for MotionBlurPass {
    pass_common!("MotionBlurPass");

    fn set_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let Some(camera) = ctx.camera(self.camera) else {
            return;
        };
        let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
        let previous = self.previous.replace(view_proj.elements);
        if self.per_object {
            self.render_per_object(ctx, write, read, view_proj, previous);
            return;
        }

        let depth = ctx.target(&mut self.depth_rt, read.width(), read.height());
        ctx.render_scene(
            Dest::Target(&depth),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: Some(self.depth_material.clone()),
                ..SceneDraw::default()
            },
        );
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        // No last frame: last frame's camera is this one, and nothing moves.
        cam.proj = previous.unwrap_or(view_proj.elements);
        let fx = Fx::new(kinds::MOTION_BLUR)
            .input(read)
            .hw_depth(&depth)
            .camera(cam)
            .p2([self.intensity, self.samples as f32, self.max_blur, 0.0]);
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(fx.blend(PostFxBlend::Overwrite), dest);
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("intensity", ParamKind::Float),
            ("samples", ParamKind::Int),
            ("maxBlur", ParamKind::Float),
            ("perObject", ParamKind::Bool),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "intensity" => ParamValue::Float(self.intensity),
            "samples" => ParamValue::Int(self.samples as i32),
            "maxBlur" => ParamValue::Float(self.max_blur),
            "perObject" => ParamValue::Bool(self.per_object),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "intensity" => assign_f32(&mut self.intensity, &value),
            "samples" => value
                .as_i32()
                .map(|v| self.samples = v.clamp(1, 64) as u32)
                .is_some(),
            "maxBlur" => assign_f32(&mut self.max_blur, &value),
            "perObject" => assign_bool(&mut self.per_object, &value),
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

// ---------------------------------------------------------------------------

/// three.js `GTAOPass.OUTPUT`.
pub mod gtao_output {
    pub const OFF: i32 = -1;
    pub const DEFAULT: i32 = 0;
    pub const DIFFUSE: i32 = 1;
    pub const DEPTH: i32 = 2;
    pub const NORMAL: i32 = 3;
    pub const AO: i32 = 4;
    pub const DENOISE: i32 = 5;
}

/// three.js `generateMagicSquare(size)`: the odd-order magic square,
/// row-major.
fn magic_square(size: usize) -> Vec<usize> {
    let n = if size.is_multiple_of(2) {
        size + 1
    } else {
        size
    };
    let mut square = vec![0usize; n * n];
    let (mut i, mut j) = ((n / 2) as i64, n as i64 - 1);
    let mut num = 1;
    while num <= n * n {
        if i == -1 && j == n as i64 {
            j = n as i64 - 2;
            i = 0;
        } else {
            if j == n as i64 {
                j = 0;
            }
            if i < 0 {
                i = n as i64 - 1;
            }
        }
        let k = (i * n as i64 + j) as usize;
        if square[k] != 0 {
            j -= 2;
            i += 1;
            continue;
        }
        square[k] = num;
        num += 1;
        j += 1;
        i -= 1;
    }
    square
}

/// A byte as a `Uint8Array` stores it: truncated, as a texel reads it.
fn u8_texel(v: f64) -> f32 {
    (v as i64).rem_euclid(256) as f32 / 255.0
}

/// three.js `generateMagicSquareNoise(5)`: rotation vectors at the magic
/// square's angles, `n × n` texels.
fn magic_square_noise() -> (u32, Vec<[f32; 4]>) {
    let square = magic_square(5);
    let count = square.len();
    let texels = square
        .iter()
        .map(|&k| {
            let angle = 2.0 * std::f64::consts::PI * k as f64 / count as f64;
            [
                u8_texel((angle.cos() * 0.5 + 0.5) * 255.0),
                u8_texel((angle.sin() * 0.5 + 0.5) * 255.0),
                127.0 / 255.0,
                1.0,
            ]
        })
        .collect();
    (5, texels)
}

/// three.js `GTAOPass.generateNoise(64)`: four simplex channels, from the
/// shared random stream.
fn gtao_denoise_noise() -> (u32, Vec<[f32; 4]>) {
    let size = 64usize;
    let simplex = SimplexNoise::new();
    let mut texels = vec![[0f32; 4]; size * size];
    for i in 0..size {
        for j in 0..size {
            let (x, y, n) = (i as f64, j as f64, size as f64);
            let c = |v: f64| u8_texel((v * 0.5 + 0.5) * 255.0);
            texels[i * size + j] = [
                c(simplex.noise(x, y)),
                c(simplex.noise(x + n, y)),
                c(simplex.noise(x, y + n)),
                c(simplex.noise(x + n, y + n)),
            ];
        }
    }
    (size as u32, texels)
}

/// three.js `GTAOPass(scene, camera, width, height)`: ground-truth ambient
/// occlusion (Jimenez et al.) from a normal-and-depth prepass, its Poisson
/// denoise, multiplied over the frame.
///
/// The `aoParameters` (`updateGtaoMaterial`) are `radius`,
/// `distanceExponent`, `thickness`, `distanceFallOff`, `scale`, `samples`
/// and `screenSpaceRadius`; the `pdParameters` (`updatePdMaterial`) are
/// `lumaPhi`, `depthPhi`, `normalPhi`, `pdRadius` (its `radius`),
/// `pdRadiusExponent`, `pdRings` and `pdSamples`. As in three.js the denoise
/// disk starts at radius exponent 1 although `pdRadiusExponent` reads 2: the
/// shader's define is three.js's default until the exponent is changed.
/// [`GtaoPass::set_scene_clip_box`] is `setSceneClipBox`. Its own G-buffer
/// (`setGBuffer`) is not ported; the pass renders one.
#[derive(Debug)]
pub struct GtaoPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub output: i32,
    pub blend_intensity: f32,
    pub radius: f32,
    pub distance_exponent: f32,
    pub thickness: f32,
    pub distance_fall_off: f32,
    pub scale: f32,
    pub samples: u32,
    pub screen_space_radius: bool,
    pub luma_phi: f32,
    pub depth_phi: f32,
    pub normal_phi: f32,
    pub pd_radius: f32,
    pd_rings: f32,
    pd_radius_exponent: f32,
    pd_samples: u32,
    /// The disk the denoise shader was last built with: samples, rings,
    /// radius exponent.
    pd_disk: (u32, f32, f32),
    clip_box: Option<([f32; 3], [f32; 3])>,
    width: u32,
    height: u32,
    normal_material: Arc<Material>,
    gtao_noise: (u32, Vec<[f32; 4]>),
    pd_noise: (u32, Vec<[f32; 4]>),
    gtao_noise_rt: Option<Target>,
    pd_noise_rt: Option<Target>,
    noise_uploaded: Option<(u32, u32)>,
    normal_rt: Option<Target>,
    gtao_rt: Option<Target>,
    pd_rt: Option<Target>,
}

impl GtaoPass {
    pub fn new(scene: usize, camera: usize, width: u32, height: u32) -> Self {
        // three.js's constructor draws from `Math.random` for the UUIDs of
        // what it makes — 12 before the denoise noise's SimplexNoise and 104
        // after, counted by running r165's — so later passes see the stream
        // where three.js leaves it.
        let gtao_noise = magic_square_noise();
        for _ in 0..12 {
            random();
        }
        let pd_noise = gtao_denoise_noise();
        for _ in 0..104 {
            random();
        }
        Self {
            state: PassState {
                clear: true,
                ..PassState::default()
            },
            scene,
            camera,
            output: gtao_output::DEFAULT,
            blend_intensity: 1.0,
            radius: 0.25,
            distance_exponent: 1.0,
            thickness: 1.0,
            distance_fall_off: 1.0,
            scale: 1.0,
            samples: 16,
            screen_space_radius: false,
            luma_phi: 10.0,
            depth_phi: 2.0,
            normal_phi: 3.0,
            pd_radius: 8.0,
            pd_rings: 2.0,
            pd_radius_exponent: 2.0,
            pd_samples: 16,
            pd_disk: (16, 2.0, 1.0),
            clip_box: None,
            width: width.max(1),
            height: height.max(1),
            normal_material: normal_material(),
            gtao_noise,
            pd_noise,
            gtao_noise_rt: None,
            pd_noise_rt: None,
            noise_uploaded: None,
            normal_rt: None,
            gtao_rt: None,
            pd_rt: None,
        }
    }

    /// three.js `setSceneClipBox(box)`: occlusion only within `radius` of
    /// the box, fading to none at its edge; `None` everywhere.
    pub fn set_scene_clip_box(&mut self, bounds: Option<([f32; 3], [f32; 3])>) {
        self.clip_box = bounds;
    }

    /// The denoise noise, `64 × 64` texels row-major.
    #[cfg(test)]
    pub(crate) fn denoise_noise(&self) -> &[[f32; 4]] {
        &self.pd_noise.1
    }

    /// The magic-square rotation noise, `5 × 5` texels row-major.
    #[cfg(test)]
    pub(crate) fn rotation_noise(&self) -> &[[f32; 4]] {
        &self.gtao_noise.1
    }

    fn rebuild_disk(&mut self) {
        self.pd_disk = (self.pd_samples, self.pd_rings, self.pd_radius_exponent);
    }
}

impl Pass for GtaoPass {
    pass_common!("GTAOPass");

    fn set_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = (self.width, self.height);
        let white = [1.0, 1.0, 1.0, 1.0];

        let normal = ctx.target(&mut self.normal_rt, w, h);
        ctx.render_scene(
            Dest::Target(&normal),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: Some(self.normal_material.clone()),
                visibility: Visibility::MeshesOnly,
                clear: Some((Color::from_hex(0x7777ff), 1.0)),
                ..SceneDraw::default()
            },
        );

        let (gs, ps) = (self.gtao_noise.0, self.pd_noise.0);
        let gtao_noise = ctx.target(&mut self.gtao_noise_rt, gs, gs);
        let pd_noise = ctx.target(&mut self.pd_noise_rt, ps, ps);
        if self.noise_uploaded != Some((gtao_noise.id(), pd_noise.id())) {
            ctx.renderer
                .upload_render_target_f16(gtao_noise.id(), &self.gtao_noise.1);
            ctx.renderer
                .upload_render_target_f16(pd_noise.id(), &self.pd_noise.1);
            self.noise_uploaded = Some((gtao_noise.id(), pd_noise.id()));
        }

        let camera = ctx.postfx_camera(self.camera);
        let perspective = if ctx.camera_is_perspective(self.camera) {
            1.0
        } else {
            0.0
        };
        // The clip box, and the camera's world matrix to put it in view.
        let mut extra = [[0f32; 4]; 6];
        if let Some((lo, hi)) = self.clip_box {
            extra[0] = [lo[0], lo[1], lo[2], 1.0];
            extra[1] = [hi[0], hi[1], hi[2], 0.0];
            let m = ctx.camera_world(self.camera).elements;
            for c in 0..4 {
                extra[2 + c] = [m[c * 4], m[c * 4 + 1], m[c * 4 + 2], m[c * 4 + 3]];
            }
        }
        ctx.renderer.set_postfx_kernel(&extra);
        let gtao = ctx.target(&mut self.gtao_rt, w, h);
        ctx.fx(
            Fx::new(kinds::GTAO)
                .normal(&normal)
                .hw_depth(&normal)
                .noise(PostFxNoise::Color(gtao_noise.id()))
                .camera(camera.clone())
                .p2([
                    self.radius,
                    self.distance_exponent,
                    self.thickness,
                    self.distance_fall_off,
                ])
                .p3([
                    self.scale,
                    self.samples as f32,
                    perspective,
                    if self.screen_space_radius { 1.0 } else { 0.0 },
                ])
                .clear_color(white),
            Dest::Target(&gtao),
        );

        let (samples, rings, exponent) = self.pd_disk;
        let pd = ctx.target(&mut self.pd_rt, w, h);
        ctx.fx(
            Fx::new(kinds::POISSON_DENOISE)
                .input(&gtao)
                .normal(&normal)
                .hw_depth(&normal)
                .noise(PostFxNoise::Color(pd_noise.id()))
                .camera(camera.clone())
                .p2([
                    self.luma_phi,
                    self.depth_phi,
                    self.normal_phi,
                    self.pd_radius,
                ])
                .p3([samples as f32, rings, exponent, 0.0])
                .clear_color(white),
            Dest::Target(&pd),
        );

        let to_screen = self.state.render_to_screen;
        let copy = |t: &Target| Fx::copy(t, 1.0).blend(PostFxBlend::Overwrite);
        match self.output {
            gtao_output::OFF => {}
            gtao_output::DIFFUSE => ctx.fx(copy(read), out(&self.state, write)),
            gtao_output::AO => ctx.fx(copy(&gtao), out(&self.state, write)),
            gtao_output::DENOISE => ctx.fx(copy(&pd), out(&self.state, write)),
            gtao_output::NORMAL => ctx.fx(copy(&normal), out(&self.state, write)),
            gtao_output::DEPTH => ctx.fx(
                Fx::new(kinds::GTAO_DEPTH)
                    .hw_depth(&normal)
                    .camera(camera)
                    .p2([perspective, 0.0, 0.0, 0.0])
                    .blend(PostFxBlend::Overwrite),
                out(&self.state, write),
            ),
            gtao_output::DEFAULT => {
                let Some(dest) = composite_dest(ctx, to_screen, write) else {
                    return;
                };
                ctx.fx(copy(read), composite_into(to_screen, &dest));
                ctx.fx(
                    Fx::new(kinds::GTAO_BLEND)
                        .input(&pd)
                        .p2([self.blend_intensity, 0.0, 0.0, 0.0])
                        .blend(PostFxBlend::Multiply),
                    composite_into(to_screen, &dest),
                );
                if to_screen {
                    ctx.present_stand_in(&dest);
                }
            }
            // three.js warns of an unknown output and draws nothing.
            _ => {}
        }
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("output", ParamKind::Int),
            ("blendIntensity", ParamKind::Float),
            ("radius", ParamKind::Float),
            ("distanceExponent", ParamKind::Float),
            ("thickness", ParamKind::Float),
            ("distanceFallOff", ParamKind::Float),
            ("scale", ParamKind::Float),
            ("samples", ParamKind::Int),
            ("screenSpaceRadius", ParamKind::Bool),
            ("lumaPhi", ParamKind::Float),
            ("depthPhi", ParamKind::Float),
            ("normalPhi", ParamKind::Float),
            ("pdRadius", ParamKind::Float),
            ("pdRadiusExponent", ParamKind::Float),
            ("pdRings", ParamKind::Float),
            ("pdSamples", ParamKind::Int),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        use ParamValue::{Bool, Float, Int};
        Some(match name {
            "output" => Int(self.output),
            "blendIntensity" => Float(self.blend_intensity),
            "radius" => Float(self.radius),
            "distanceExponent" => Float(self.distance_exponent),
            "thickness" => Float(self.thickness),
            "distanceFallOff" => Float(self.distance_fall_off),
            "scale" => Float(self.scale),
            "samples" => Int(self.samples as i32),
            "screenSpaceRadius" => Bool(self.screen_space_radius),
            "lumaPhi" => Float(self.luma_phi),
            "depthPhi" => Float(self.depth_phi),
            "normalPhi" => Float(self.normal_phi),
            "pdRadius" => Float(self.pd_radius),
            "pdRadiusExponent" => Float(self.pd_radius_exponent),
            "pdRings" => Float(self.pd_rings),
            "pdSamples" => Int(self.pd_samples as i32),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        let count = |v: &ParamValue| v.as_i32().map(|n| n.clamp(1, 64) as u32);
        match name {
            "output" => value.as_i32().map(|v| self.output = v).is_some(),
            "blendIntensity" => assign_f32(&mut self.blend_intensity, &value),
            "radius" => assign_f32(&mut self.radius, &value),
            "distanceExponent" => assign_f32(&mut self.distance_exponent, &value),
            "thickness" => assign_f32(&mut self.thickness, &value),
            "distanceFallOff" => assign_f32(&mut self.distance_fall_off, &value),
            "scale" => assign_f32(&mut self.scale, &value),
            "samples" => count(&value).map(|n| self.samples = n).is_some(),
            "screenSpaceRadius" => assign_bool(&mut self.screen_space_radius, &value),
            "lumaPhi" => assign_f32(&mut self.luma_phi, &value),
            "depthPhi" => assign_f32(&mut self.depth_phi, &value),
            "normalPhi" => assign_f32(&mut self.normal_phi, &value),
            "pdRadius" => assign_f32(&mut self.pd_radius, &value),
            // `updatePdMaterial`: a change to any of the three rebuilds the
            // disk from all three.
            "pdRadiusExponent" | "pdRings" | "pdSamples" => {
                let ok = match name {
                    "pdRadiusExponent" => value.as_f32().map(|v| {
                        let changed = v != self.pd_radius_exponent;
                        self.pd_radius_exponent = v;
                        changed
                    }),
                    "pdRings" => value.as_f32().map(|v| {
                        let changed = v != self.pd_rings;
                        self.pd_rings = v;
                        changed
                    }),
                    _ => count(&value).map(|n| {
                        let changed = n != self.pd_samples;
                        self.pd_samples = n;
                        changed
                    }),
                };
                if ok == Some(true) {
                    self.rebuild_disk();
                }
                ok.is_some()
            }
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

// ---------------------------------------------------------------------------

/// three.js `SSRPass.OUTPUT`.
pub mod ssr_output {
    pub const DEFAULT: i32 = 0;
    pub const SSR: i32 = 1;
    pub const BEAUTY: i32 = 3;
    pub const DEPTH: i32 = 4;
    pub const NORMAL: i32 = 5;
    pub const METALNESS: i32 = 7;
}

/// three.js `SSRPass({ scene, camera, width, height, selects, bouncing })`:
/// screen-space reflections, ray-marched over its own beauty, normal and
/// depth renders. (`groundReflector` — a `ReflectorForSSRPass` — has no
/// counterpart here.)
#[derive(Debug)]
pub struct SsrPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub width: u32,
    pub height: u32,
    pub opacity: f32,
    pub output: i32,
    pub max_distance: f32,
    pub thickness: f32,
    pub blur: bool,
    pub distance_attenuation: bool,
    pub fresnel: bool,
    pub infinite_thick: bool,
    pub bouncing: bool,
    /// three.js `selects`: when set, only these reflect.
    pub selects: Option<Vec<ObjectId>>,
    normal_material: Arc<Material>,
    metal_on: Arc<Material>,
    metal_off: Arc<Material>,
    beauty: Option<Target>,
    prev: Option<Target>,
    normal_rt: Option<Target>,
    metalness: Option<Target>,
    ssr: Option<Target>,
    blur1: Option<Target>,
    blur2: Option<Target>,
}

impl SsrPass {
    pub fn new(scene: usize, camera: usize, width: u32, height: u32) -> Self {
        Self {
            state: PassState {
                clear: true,
                ..PassState::default()
            },
            scene,
            camera,
            width: width.max(1),
            height: height.max(1),
            opacity: 0.5,
            output: ssr_output::DEFAULT,
            max_distance: 180.0,
            thickness: 0.018,
            blur: true,
            distance_attenuation: true,
            fresnel: true,
            infinite_thick: false,
            bouncing: false,
            selects: None,
            normal_material: normal_material(),
            metal_on: Arc::new(Material::Basic(BasicMaterial::new(Color::WHITE))),
            metal_off: Arc::new(Material::Basic(BasicMaterial::new(Color::BLACK))),
            beauty: None,
            prev: None,
            normal_rt: None,
            metalness: None,
            ssr: None,
            blur1: None,
            blur2: None,
        }
    }
}

impl Pass for SsrPass {
    pass_common!("SSRPass");

    fn set_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        _read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = (self.width, self.height);
        let draw = |m: Option<Arc<Material>>| SceneDraw {
            scene: self.scene,
            camera: self.camera,
            override_material: m,
            ..SceneDraw::default()
        };
        let beauty = ctx.target(&mut self.beauty, w, h);
        ctx.render_scene(Dest::Target(&beauty), &draw(None));
        let normal = ctx.target(&mut self.normal_rt, w, h);
        ctx.render_scene(
            Dest::Target(&normal),
            &draw(Some(self.normal_material.clone())),
        );
        let metalness = ctx.target(&mut self.metalness, w, h);
        if let Some(selects) = &self.selects {
            ctx.render_scene(
                Dest::Target(&metalness),
                &SceneDraw {
                    override_by_selection: Some((
                        selects.clone(),
                        self.metal_on.clone(),
                        self.metal_off.clone(),
                    )),
                    ..draw(None)
                },
            );
        }
        let prev = ctx.target(&mut self.prev, w, h);

        let camera = ctx.postfx_camera(self.camera);
        let perspective = if ctx.camera_is_perspective(self.camera) {
            1.0
        } else {
            0.0
        };
        let flags = u32::from(self.distance_attenuation)
            | u32::from(self.fresnel) << 1
            | u32::from(self.infinite_thick) << 2
            | u32::from(self.selects.is_some()) << 3;
        let max_step = ((w * w + h * h) as f32).sqrt();
        let ssr = ctx.target(&mut self.ssr, w, h);
        ctx.fx(
            Fx::new(kinds::SSR)
                .input(if self.bouncing { &prev } else { &beauty })
                .hw_depth(&beauty)
                .normal(&normal)
                .depth(&metalness)
                .camera(camera.clone())
                .p2([
                    self.opacity,
                    self.max_distance,
                    self.thickness,
                    flags as f32,
                ])
                .p3([max_step, perspective, 0.0, 0.0])
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&ssr),
        );
        let blur2 = if self.blur {
            let b1 = ctx.target(&mut self.blur1, w, h);
            ctx.fx(
                Fx::new(kinds::SSR_BLUR)
                    .input(&ssr)
                    .blend(PostFxBlend::Overwrite),
                Dest::Target(&b1),
            );
            let b2 = ctx.target(&mut self.blur2, w, h);
            ctx.fx(
                Fx::new(kinds::SSR_BLUR)
                    .input(&b1)
                    .blend(PostFxBlend::Overwrite),
                Dest::Target(&b2),
            );
            Some(b2)
        } else {
            None
        };
        let reflection = blur2.as_ref().unwrap_or(&ssr);

        let to_screen = self.state.render_to_screen;
        let dest = out(&self.state, write);
        let copy = |t: &Target, blend| Fx::copy(t, 1.0).blend(blend);
        match self.output {
            ssr_output::SSR => {
                ctx.fx(copy(reflection, PostFxBlend::Overwrite), dest);
                if self.bouncing {
                    ctx.fx(
                        copy(blur2.as_ref().unwrap_or(&beauty), PostFxBlend::Overwrite),
                        Dest::Target(&prev),
                    );
                    ctx.fx(copy(&ssr, PostFxBlend::Normal), Dest::Target(&prev));
                }
            }
            ssr_output::BEAUTY => ctx.fx(copy(&beauty, PostFxBlend::Overwrite), dest),
            ssr_output::DEPTH => ctx.fx(
                Fx::new(kinds::DEPTH_VIEW)
                    .hw_depth(&beauty)
                    .camera(camera)
                    .p2([1.0, 0.0, 0.0, 0.0])
                    .blend(PostFxBlend::Overwrite),
                dest,
            ),
            ssr_output::NORMAL => ctx.fx(copy(&normal, PostFxBlend::Overwrite), dest),
            ssr_output::METALNESS => ctx.fx(copy(&metalness, PostFxBlend::Overwrite), dest),
            _ => {
                if self.bouncing {
                    ctx.fx(copy(&beauty, PostFxBlend::Overwrite), Dest::Target(&prev));
                    ctx.fx(copy(reflection, PostFxBlend::Normal), Dest::Target(&prev));
                    ctx.fx(copy(&prev, PostFxBlend::Overwrite), dest);
                } else {
                    let Some(t) = composite_dest(ctx, to_screen, write) else {
                        return;
                    };
                    let d = composite_into(to_screen, &t);
                    ctx.fx(copy(&beauty, PostFxBlend::Overwrite), d);
                    ctx.fx(copy(reflection, PostFxBlend::Normal), d);
                    if to_screen {
                        ctx.present_stand_in(&t);
                    }
                }
            }
        }
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("opacity", ParamKind::Float),
            ParamInfo::prop("output", ParamKind::Int),
            ParamInfo::prop("maxDistance", ParamKind::Float),
            ParamInfo::prop("thickness", ParamKind::Float),
            ParamInfo::prop("blur", ParamKind::Bool),
            ParamInfo::prop("distanceAttenuation", ParamKind::Bool),
            ParamInfo::prop("fresnel", ParamKind::Bool),
            ParamInfo::prop("infiniteThick", ParamKind::Bool),
            ParamInfo::prop("bouncing", ParamKind::Bool),
            ParamInfo::prop("selects", ParamKind::Objects),
            ParamInfo::prop("width", ParamKind::Int),
            ParamInfo::prop("height", ParamKind::Int),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "opacity" => ParamValue::Float(self.opacity),
            "output" => ParamValue::Int(self.output),
            "maxDistance" => ParamValue::Float(self.max_distance),
            "thickness" => ParamValue::Float(self.thickness),
            "blur" => ParamValue::Bool(self.blur),
            "distanceAttenuation" => ParamValue::Bool(self.distance_attenuation),
            "fresnel" => ParamValue::Bool(self.fresnel),
            "infiniteThick" => ParamValue::Bool(self.infinite_thick),
            "bouncing" => ParamValue::Bool(self.bouncing),
            "selects" => ParamValue::Objects(self.selects.clone().unwrap_or_default()),
            "width" => ParamValue::Int(self.width as i32),
            "height" => ParamValue::Int(self.height as i32),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "opacity" => assign_f32(&mut self.opacity, &value),
            "output" => value.as_i32().map(|v| self.output = v).is_some(),
            "maxDistance" => assign_f32(&mut self.max_distance, &value),
            "thickness" => assign_f32(&mut self.thickness, &value),
            "blur" => assign_bool(&mut self.blur, &value),
            "distanceAttenuation" => assign_bool(&mut self.distance_attenuation, &value),
            "fresnel" => assign_bool(&mut self.fresnel, &value),
            "infiniteThick" => assign_bool(&mut self.infinite_thick, &value),
            "bouncing" => assign_bool(&mut self.bouncing, &value),
            "width" => value
                .as_i32()
                .map(|v| self.width = v.max(1) as u32)
                .is_some(),
            "height" => value
                .as_i32()
                .map(|v| self.height = v.max(1) as u32)
                .is_some(),
            "selects" => match value {
                ParamValue::Objects(ids) => {
                    self.selects = Some(ids);
                    true
                }
                _ => {
                    self.selects = None;
                    true
                }
            },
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

// ---------------------------------------------------------------------------

const MAX_EDGE_THICKNESS: f32 = 4.0;
const MAX_EDGE_GLOW: f32 = 4.0;

/// Milliseconds since the first call — three.js's `performance.now()` for
/// OutlinePass's pulse.
fn now_ms() -> f64 {
    static START: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(web_time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1000.0
}

/// three.js `OutlinePass(resolution, scene, camera, selectedObjects)`: a glow
/// round the selected objects, in `visibleEdgeColor` where they are in view
/// and `hiddenEdgeColor` where something else hides them.
#[derive(Debug)]
pub struct OutlinePass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub selected: Vec<ObjectId>,
    pub visible_edge_color: Color,
    pub hidden_edge_color: Color,
    pub edge_glow: f32,
    pub use_pattern_texture: bool,
    pub edge_thickness: f32,
    pub edge_strength: f32,
    pub down_sample_ratio: f32,
    pub pulse_period: f32,
    pub pattern_texture: Option<Arc<Texture>>,
    pub resolution: [f32; 2],
    width: u32,
    height: u32,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
    selected_rt: Option<Target>,
    mask_rt: Option<Target>,
    mask_down: Option<Target>,
    blur1: Option<Target>,
    edge1: Option<Target>,
    blur2: Option<Target>,
    edge2: Option<Target>,
    pattern: Option<(u64, Target)>,
}

impl OutlinePass {
    pub fn new(
        width: u32,
        height: u32,
        scene: usize,
        camera: usize,
        selected: Vec<ObjectId>,
    ) -> Self {
        Self {
            state: PassState::swapping(false),
            scene,
            camera,
            selected,
            visible_edge_color: Color::new(1.0, 1.0, 1.0),
            hidden_edge_color: Color::new(0.1, 0.04, 0.02),
            edge_glow: 0.0,
            use_pattern_texture: false,
            edge_thickness: 1.0,
            edge_strength: 3.0,
            down_sample_ratio: 2.0,
            pulse_period: 0.0,
            pattern_texture: None,
            resolution: [width as f32, height as f32],
            width: width.max(1),
            height: height.max(1),
            depth_material: depth_material(true),
            depth_rt: None,
            selected_rt: None,
            mask_rt: None,
            mask_down: None,
            blur1: None,
            edge1: None,
            blur2: None,
            edge2: None,
            pattern: None,
        }
    }
}

impl Pass for OutlinePass {
    pass_common!("OutlinePass");

    fn set_size(&mut self, width: u32, height: u32) {
        self.width = width.max(1);
        self.height = height.max(1);
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        if !self.selected.is_empty() {
            let (w, h) = (self.width, self.height);
            let round = |v: f32| (v + 0.5).floor().max(1.0) as u32;
            let (hw, hh) = (
                round(w as f32 / self.down_sample_ratio),
                round(h as f32 / self.down_sample_ratio),
            );
            let (qw, qh) = (round(hw as f32 / 2.0), round(hh as f32 / 2.0));

            // 1. Depth of everything but the selection, and of the selection
            //    alone; the mask compares the two (three.js renders the
            //    selection comparing against a packed depth texture).
            let depth = ctx.target(&mut self.depth_rt, w, h);
            let draw = |visibility| SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_material: Some(self.depth_material.clone()),
                visibility,
                clear: Some((Color::WHITE, 1.0)),
                ..SceneDraw::default()
            };
            ctx.render_scene(
                Dest::Target(&depth),
                &draw(Visibility::Except(self.selected.clone())),
            );
            let selected = ctx.target(&mut self.selected_rt, w, h);
            ctx.render_scene(
                Dest::Target(&selected),
                &draw(Visibility::Only(self.selected.clone())),
            );
            let mask = ctx.target(&mut self.mask_rt, w, h);
            ctx.fx(
                Fx::new(kinds::OUTLINE_MASK)
                    .hw_depth(&depth)
                    .noise(PostFxNoise::Depth(selected.id())),
                Dest::Target(&mask),
            );

            // 2. Downsample to half resolution.
            let mask_down = ctx.target(&mut self.mask_down, hw, hh);
            ctx.fx(Fx::copy(&mask, 1.0), Dest::Target(&mask_down));

            let mut visible = self.visible_edge_color;
            let mut hidden = self.hidden_edge_color;
            if self.pulse_period > 0.0 {
                let s = (1.0 + 0.25) / 2.0
                    + (now_ms() * 0.01 / self.pulse_period as f64).cos() as f32 * (1.0 - 0.25)
                        / 2.0;
                visible = Color::new(visible.r * s, visible.g * s, visible.b * s);
                hidden = Color::new(hidden.r * s, hidden.g * s, hidden.b * s);
            }

            // 3. Edge detection.
            let edge1 = ctx.target(&mut self.edge1, hw, hh);
            ctx.fx(
                Fx::new(kinds::OUTLINE_EDGE)
                    .input(&mask_down)
                    .p2([visible.r, visible.g, visible.b, 0.0])
                    .p3([hidden.r, hidden.g, hidden.b, 0.0]),
                Dest::Target(&edge1),
            );

            // 4. Blur at half and at quarter resolution.
            let blur = |input: &Target, radius: f32, dir: [f32; 2], max: f32| {
                Fx::new(kinds::OUTLINE_BLUR)
                    .input(input)
                    .p2([radius, dir[0], dir[1], max])
            };
            let blur1 = ctx.target(&mut self.blur1, hw, hh);
            ctx.fx(
                blur(&edge1, self.edge_thickness, [1.0, 0.0], MAX_EDGE_THICKNESS),
                Dest::Target(&blur1),
            );
            ctx.fx(
                blur(&blur1, self.edge_thickness, [0.0, 1.0], MAX_EDGE_THICKNESS),
                Dest::Target(&edge1),
            );
            let blur2 = ctx.target(&mut self.blur2, qw, qh);
            ctx.fx(
                blur(&edge1, MAX_EDGE_GLOW, [1.0, 0.0], MAX_EDGE_GLOW),
                Dest::Target(&blur2),
            );
            let edge2 = ctx.target(&mut self.edge2, qw, qh);
            ctx.fx(
                blur(&blur2, MAX_EDGE_GLOW, [0.0, 1.0], MAX_EDGE_GLOW),
                Dest::Target(&edge2),
            );

            // 5. Added over readBuffer.
            let mut overlay = Fx::new(kinds::OUTLINE_OVERLAY)
                .input(&edge1)
                .depth(&edge2)
                .normal(&mask)
                .linear_aux()
                .p2([
                    self.edge_strength,
                    self.edge_glow,
                    if self.use_pattern_texture { 1.0 } else { 0.0 },
                    0.0,
                ])
                .blend(PostFxBlend::AddAlpha);
            if let Some(tex) = &self.pattern_texture
                && let Some(p) = upload::texture_target(ctx.renderer, tex, &mut self.pattern)
            {
                overlay = overlay.noise(PostFxNoise::Color(p.id()));
            }
            ctx.fx(overlay, Dest::Target(read));
        }
        if self.state.render_to_screen {
            ctx.fx(
                Fx::copy(read, 1.0).blend(PostFxBlend::Overwrite),
                Dest::Screen,
            );
        }
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("selectedObjects", ParamKind::Objects),
            ParamInfo::prop("visibleEdgeColor", ParamKind::Color),
            ParamInfo::prop("hiddenEdgeColor", ParamKind::Color),
            ParamInfo::prop("edgeGlow", ParamKind::Float),
            ParamInfo::prop("usePatternTexture", ParamKind::Bool),
            ParamInfo::prop("edgeThickness", ParamKind::Float),
            ParamInfo::prop("edgeStrength", ParamKind::Float),
            ParamInfo::prop("downSampleRatio", ParamKind::Float),
            ParamInfo::prop("pulsePeriod", ParamKind::Float),
            ParamInfo::prop("patternTexture", ParamKind::Texture),
            ParamInfo::prop("resolution", ParamKind::Vec2),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        let c = |c: Color| ParamValue::Color([c.r, c.g, c.b]);
        Some(match name {
            "selectedObjects" => ParamValue::Objects(self.selected.clone()),
            "visibleEdgeColor" => c(self.visible_edge_color),
            "hiddenEdgeColor" => c(self.hidden_edge_color),
            "edgeGlow" => ParamValue::Float(self.edge_glow),
            "usePatternTexture" => ParamValue::Bool(self.use_pattern_texture),
            "edgeThickness" => ParamValue::Float(self.edge_thickness),
            "edgeStrength" => ParamValue::Float(self.edge_strength),
            "downSampleRatio" => ParamValue::Float(self.down_sample_ratio),
            "pulsePeriod" => ParamValue::Float(self.pulse_period),
            "patternTexture" => ParamValue::Texture(self.pattern_texture.clone()),
            "resolution" => ParamValue::Vec2(self.resolution),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        let color = |v: &ParamValue| v.as_array::<3>().map(|c| Color::new(c[0], c[1], c[2]));
        match name {
            "selectedObjects" => match value {
                ParamValue::Objects(ids) => {
                    self.selected = ids;
                    true
                }
                _ => false,
            },
            "visibleEdgeColor" => color(&value).map(|c| self.visible_edge_color = c).is_some(),
            "hiddenEdgeColor" => color(&value).map(|c| self.hidden_edge_color = c).is_some(),
            "edgeGlow" => assign_f32(&mut self.edge_glow, &value),
            "usePatternTexture" => assign_bool(&mut self.use_pattern_texture, &value),
            "edgeThickness" => assign_f32(&mut self.edge_thickness, &value),
            "edgeStrength" => assign_f32(&mut self.edge_strength, &value),
            "downSampleRatio" => assign_f32(&mut self.down_sample_ratio, &value),
            "pulsePeriod" => assign_f32(&mut self.pulse_period, &value),
            "patternTexture" => match value {
                ParamValue::Texture(t) => {
                    self.pattern_texture = t;
                    true
                }
                _ => false,
            },
            "resolution" => value.as_array::<2>().map(|r| self.resolution = r).is_some(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::postprocessing::random::{seed_random, test_lock, unseed_random};

    /// GTAOPass's noise textures byte for byte against three.js r165's own
    /// constructor run in Node with `Math.random` the parity LCG from seed
    /// 12345: the magic square, the denoise noise after the constructor's
    /// UUID draws, and the stream where the constructor leaves it.
    #[test]
    fn gtao_noise_is_three_js_noise() {
        let bytes = |t: &[[f32; 4]]| -> Vec<u8> {
            t.iter()
                .flatten()
                .map(|v| (v * 255.0).round() as u8)
                .collect()
        };
        #[rustfmt::skip]
        let magic: [u8; 100] = [
            46, 225, 127, 255, 220, 214, 127, 255, 220, 40, 127, 255, 46, 29, 127, 255,
            24, 52, 127, 255, 239, 188, 127, 255, 195, 19, 127, 255, 166, 6, 127, 255,
            8, 80, 127, 255, 73, 242, 127, 255, 255, 127, 127, 255, 135, 0, 127, 255,
            1, 111, 127, 255, 103, 252, 127, 255, 250, 159, 127, 255, 103, 2, 127, 255,
            1, 143, 127, 255, 135, 254, 127, 255, 166, 248, 127, 255, 250, 95, 127, 255,
            8, 174, 127, 255, 24, 202, 127, 255, 195, 235, 127, 255, 239, 66, 127, 255,
            73, 12, 127, 255,
        ];
        let (size, texels) = magic_square_noise();
        assert_eq!(size, 5);
        assert_eq!(bytes(&texels), magic);

        let _guard = test_lock();
        seed_random(12345);
        let pass = GtaoPass::new(0, 0, 64, 64);
        let next = random();
        unseed_random();
        assert_eq!(pass.pd_noise.0, 64);
        let pd = bytes(&pass.pd_noise.1);
        assert_eq!(
            pd[..16],
            [127, 200, 209, 85, 83, 21, 180, 73, 185, 216, 171, 174, 97, 82, 27, 143]
        );
        let hash = pd
            .iter()
            .fold(0u32, |h, &b| h.wrapping_mul(31).wrapping_add(b as u32));
        assert_eq!(hash, 2_525_444_453);
        assert_eq!(next, 0.364920312538743, "the stream after the constructor");
    }
}

//! threers's own light-transport passes: SsgiPass (one bounce of indirect
//! light in screen space) and SubsurfacePass (light scattering under the
//! surface of skin, wax, marble).

use std::sync::Arc;

use super::basic::Uniforms;
use super::common::{finish, one_scene, prepass, prop_params};
use super::screen_space::normal_material;
use crate::core::ObjectId;
use crate::materials::{BasicMaterial, Material};
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw, Visibility};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// Screen-space global illumination, threers's own: one bounce of indirect
/// light. From each surface, `rays` cosine-weighted rays are marched
/// `steps` times out to `radius` world units through a normal prepass;
/// where one meets a surface facing it within `thickness`, it brings back
/// the light seen there. Gathered at `resolution` of the frame, smoothed
/// along each surface, and added by `intensity`, coloured by the surface it
/// lands on — a red wall throws red onto a white floor. The frame's own
/// colour stands in for the albedo (there is no albedo buffer), so a
/// brightly lit dark surface bounces as if it were light; and only what is
/// on screen bounces. The noise changes every frame, for a temporal pass to
/// settle.
#[derive(Debug)]
pub struct SsgiPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    frame: u32,
    normal_material: Arc<Material>,
    normal_rt: Option<Target>,
    gi: Option<Target>,
    tmp: Option<Target>,
}

impl SsgiPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("radius", Float(2.0)),
                ("rays", Int(8)),
                ("steps", Int(12)),
                ("thickness", Float(0.5)),
                ("intensity", Float(1.0)),
                ("resolution", Float(0.5)),
            ]),
            frame: 0,
            normal_material: normal_material(),
            normal_rt: None,
            gi: None,
            tmp: None,
        }
    }
}

impl Pass for SsgiPass {
    pass_common!("SSGIPass");
    prop_params!();
    one_scene!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = read.size();
        let normal = prepass(
            ctx,
            &mut self.normal_rt,
            self.scene,
            self.camera,
            &self.normal_material,
            w,
            h,
        );
        let scale = self.props.f("resolution").clamp(0.1, 1.0);
        let gw = ((w as f32 * scale).round() as u32).max(1);
        let gh = ((h as f32 * scale).round() as u32).max(1);
        let gi = ctx.target(&mut self.gi, gw, gh);
        let tmp = ctx.target(&mut self.tmp, gw, gh);
        let cam = ctx.postfx_camera(self.camera);
        let p = &self.props;
        self.frame = self.frame.wrapping_add(1);
        let over = PostFxBlend::Overwrite;
        ctx.fx(
            Fx::new(kinds::SSGI)
                .input(read)
                .normal(&normal)
                .hw_depth(&normal)
                .camera(cam.clone())
                .p2([p.f("radius"), p.f("rays"), p.f("steps"), p.f("thickness")])
                .p3([(self.frame % 64) as f32, 0.0, 0.0, 0.0])
                .blend(over),
            Dest::Target(&gi),
        );
        let (tx, ty) = (1.0 / gw as f32, 1.0 / gh as f32);
        for (input, output, step) in [(&gi, &tmp, [tx, 0.0]), (&tmp, &gi, [0.0, ty])] {
            ctx.fx(
                Fx::new(kinds::SSGI_DENOISE)
                    .input(input)
                    .normal(&normal)
                    .hw_depth(&normal)
                    .camera(cam.clone())
                    .p2([step[0], step[1], 0.0, 0.0])
                    .blend(over),
                Dest::Target(output),
            );
        }
        let fx = Fx::new(kinds::SSGI_COMPOSITE)
            .input(read)
            .depth(&gi)
            .linear_aux()
            .p2([p.f("intensity"), 0.0, 0.0, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

// ---------------------------------------------------------------------------

/// Screen-space subsurface scattering, threers's own (after Jimenez's
/// separable SSS): the listed meshes are blurred across their own surface,
/// `width` world units wide — the same on screen however far away — each
/// channel by its own share of it, `falloff` (red furthest, as light
/// travels in skin), and blended in by `strength`. The blur stays off
/// everything else and does not cross a step in depth, so an ear does not
/// bleed onto the cheek behind it. Light that goes through thin parts is
/// not modelled.
#[derive(Debug)]
pub struct SubsurfacePass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    on: Arc<Material>,
    off: Arc<Material>,
    mask_rt: Option<Target>,
    tmp: Option<Target>,
}

impl SubsurfacePass {
    pub fn new(scene: usize, camera: usize, objects: Vec<ObjectId>) -> Self {
        use ParamValue::{Float, Objects};
        let flat = |c: Color| Arc::new(Material::Basic(BasicMaterial::new(c)));
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("objects", Objects(objects)),
                ("width", Float(0.012)),
                ("strength", Float(1.0)),
                ("falloff", ParamValue::Color([1.0, 0.37, 0.3])),
            ]),
            on: flat(Color::WHITE),
            off: flat(Color::BLACK),
            mask_rt: None,
            tmp: None,
        }
    }

    fn objects(&self) -> Vec<ObjectId> {
        match self.props.0.get("objects") {
            Some(ParamValue::Objects(ids)) => ids.clone(),
            _ => Vec::new(),
        }
    }
}

impl Pass for SubsurfacePass {
    pass_common!("SubsurfacePass");
    prop_params!();
    one_scene!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let objects = self.objects();
        if objects.is_empty() {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        }
        let (w, h) = read.size();
        let mask = ctx.target(&mut self.mask_rt, w, h);
        ctx.render_scene(
            Dest::Target(&mask),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                override_by_selection: Some((objects, self.on.clone(), self.off.clone())),
                visibility: Visibility::MeshesOnly,
                clear: Some((Color::BLACK, 1.0)),
                ..SceneDraw::default()
            },
        );
        let tmp = ctx.target(&mut self.tmp, w, h);
        let cam = ctx.postfx_camera(self.camera);
        let f = self.props.v3("falloff");
        let sss = |dir: [f32; 2]| {
            Fx::new(kinds::SSS_BLUR)
                .normal(&mask)
                .hw_depth(&mask)
                .camera(cam.clone())
                .p2([
                    dir[0],
                    dir[1],
                    self.props.f("width"),
                    self.props.f("strength"),
                ])
                .p3([f[0], f[1], f[2], 0.0])
        };
        ctx.fx(
            sss([1.0, 0.0]).input(read).blend(PostFxBlend::Overwrite),
            Dest::Target(&tmp),
        );
        finish(ctx, &self.state, sss([0.0, 1.0]).input(&tmp), write);
    }
}

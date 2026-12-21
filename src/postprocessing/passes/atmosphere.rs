//! threers's own passes for the air and the ground: HeightFogPass
//! (exponential height fog lit by the sun) and ContactShadowsPass (short
//! screen-space shadows where things meet).

use std::sync::Arc;

use super::basic::Uniforms;
use super::common::{finish, one_scene, prepass, prop_params};
use super::screen_space::depth_material;
use crate::materials::Material;
use crate::postprocessing::context::{kinds, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;

/// Exponential height fog, threers's own: fog whose density falls off with
/// height above `baseHeight` (by e every 1/`falloff`), so it pools in low
/// ground and thins over hills, integrated exactly along each view ray from
/// `start` on, `density` thick at the base, hiding at most `maxOpacity`.
/// Looking toward `sunDirection` it brightens by `sunColor`, sharper as
/// `sunExponent` rises — light scattered forward. The background counts as
/// `skyDistance` away. Scene fog fades with distance alone; this has height.
#[derive(Debug)]
pub struct HeightFogPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
}

impl HeightFogPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("color", Color([0.62, 0.68, 0.76])),
                ("density", Float(0.04)),
                ("falloff", Float(0.3)),
                ("baseHeight", Float(0.0)),
                ("start", Float(0.0)),
                ("maxOpacity", Float(1.0)),
                ("skyDistance", Float(500.0)),
                ("sunColor", Color([0.9, 0.75, 0.5])),
                ("sunDirection", Vec3([0.0, 0.3, -1.0])),
                ("sunExponent", Float(8.0)),
            ]),
            depth_material: depth_material(false),
            depth_rt: None,
        }
    }
}

impl Pass for HeightFogPass {
    pass_common!("HeightFogPass");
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
        let Some(camera) = ctx.camera(self.camera) else {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        };
        let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
        let depth = prepass(
            ctx,
            &mut self.depth_rt,
            self.scene,
            self.camera,
            &self.depth_material,
            read.width(),
            read.height(),
        );
        let p = &self.props;
        let world = ctx.camera_world(self.camera).elements;
        let sun = p.v3("sunDirection");
        let len = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2])
            .sqrt()
            .max(1e-6);
        let (c, s) = (p.v3("color"), p.v3("sunColor"));
        ctx.renderer.set_postfx_kernel(&[
            [c[0], c[1], c[2], p.f("density")],
            [s[0], s[1], s[2], p.f("sunExponent")],
            [sun[0] / len, sun[1] / len, sun[2] / len, p.f("falloff")],
            [world[12], world[13], world[14], p.f("baseHeight")],
            [p.f("start"), p.f("maxOpacity"), p.f("skyDistance"), 0.0],
        ]);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        let fx = Fx::new(kinds::HEIGHT_FOG)
            .input(read)
            .hw_depth(&depth)
            .camera(cam);
        finish(ctx, &self.state, fx, write);
    }
}

// ---------------------------------------------------------------------------

/// Contact shadows, threers's own: from each surface a short march of
/// `length` world units toward the light through the depth buffer, in
/// `steps`; where it passes behind something less than `thickness` deep, the
/// pixel darkens by `intensity`, less the further along. It grounds what a
/// shadow map is too coarse to — a foot on a floor, a small part on a
/// bracket — and only for what is on screen. `lightDirection` points toward
/// the light, in world space.
#[derive(Debug)]
pub struct ContactShadowsPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
}

impl ContactShadowsPass {
    pub fn new(scene: usize, camera: usize, light_direction: [f32; 3]) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("lightDirection", Vec3(light_direction)),
                ("length", Float(0.3)),
                ("steps", Int(16)),
                ("thickness", Float(0.1)),
                ("intensity", Float(0.6)),
            ]),
            depth_material: depth_material(false),
            depth_rt: None,
        }
    }
}

impl Pass for ContactShadowsPass {
    pass_common!("ContactShadowsPass");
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
        let Some(camera) = ctx.camera(self.camera) else {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        };
        let view = camera.view_matrix().elements;
        let d = self.props.v3("lightDirection");
        let v: [f32; 3] =
            std::array::from_fn(|i| (0..3).map(|c| view[c * 4 + i] * d[c]).sum::<f32>());
        let depth = prepass(
            ctx,
            &mut self.depth_rt,
            self.scene,
            self.camera,
            &self.depth_material,
            read.width(),
            read.height(),
        );
        let p = &self.props;
        let fx = Fx::new(kinds::CONTACT_SHADOWS)
            .input(read)
            .hw_depth(&depth)
            .camera(ctx.postfx_camera(self.camera))
            .p2([
                p.f("length"),
                p.f("steps"),
                p.f("thickness"),
                p.f("intensity"),
            ])
            .p3([v[0], v[1], v[2], 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

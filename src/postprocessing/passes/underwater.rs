//! UnderwaterPass, threers's own.

use std::sync::Arc;

use super::basic::Uniforms;
use super::common::{finish, one_scene, prepass, prop_params};
use super::screen_space::depth_material;
use crate::materials::Material;
use crate::postprocessing::context::{kinds, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;

/// Underwater, threers's own: light is absorbed along each view ray, red
/// first, then green, blue last (Beer–Lambert, `absorption` per world unit
/// scaling water's 0.45 : 0.09 : 0.06), and replaced by the water's own
/// scattered `color`, so distant things sink into blue-green and lose their
/// reds; and caustics — sunlight focused by the waves above — ripple over
/// every surface by `caustics`, `causticScale` waves per unit, moving at
/// `speed`, fading with distance.
#[derive(Debug)]
pub struct UnderwaterPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    time: f32,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
}

impl UnderwaterPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("absorption", Float(0.15)),
                ("color", Color([0.01, 0.09, 0.13])),
                ("caustics", Float(1.0)),
                ("causticScale", Float(2.0)),
                ("speed", Float(1.0)),
            ]),
            time: 0.0,
            depth_material: depth_material(false),
            depth_rt: None,
        }
    }
}

impl Pass for UnderwaterPass {
    pass_common!("UnderwaterPass");
    prop_params!();
    one_scene!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        delta: f32,
        _m: bool,
    ) {
        let Some(camera) = ctx.camera(self.camera) else {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        };
        let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
        self.time += delta.max(0.0) * self.props.f("speed");
        let depth = prepass(
            ctx,
            &mut self.depth_rt,
            self.scene,
            self.camera,
            &self.depth_material,
            read.width(),
            read.height(),
        );
        let world = ctx.camera_world(self.camera).elements;
        ctx.renderer
            .set_postfx_kernel(&[[world[12], world[13], world[14], 0.0]]);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        let p = &self.props;
        let c = p.v3("color");
        let fx = Fx::new(kinds::UNDERWATER)
            .input(read)
            .hw_depth(&depth)
            .camera(cam)
            .p2([
                p.f("absorption"),
                p.f("caustics"),
                self.time,
                p.f("causticScale"),
            ])
            .p3([c[0], c[1], c[2], 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

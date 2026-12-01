//! threers's own passes that read the scene's depth for placement:
//! PrecipitationPass (rain and snow behind and in front of things) and
//! StereoPass (anaglyph and side-by-side 3D from one picture).

use std::sync::Arc;

use super::basic::Uniforms;
use super::common::{finish, one_scene, prepass, prop_params};
use super::screen_space::depth_material;
use crate::materials::Material;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// Rain or snow, threers's own: four layers of streaks (`mode` 0) or
/// drifting flakes (1) at distances from 1.5 to about 16 world units, each
/// drawn only where nothing in the scene is nearer — so a wall hides the
/// rain behind it and the rain in front of it shows. `intensity` is how
/// much falls, `speed` how fast, `wind` how slanted, `size` how large,
/// `color` its colour; `lensDrops` adds drops on the lens (the LensDrops
/// shader) by that amount.
#[derive(Debug)]
pub struct PrecipitationPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    time: f32,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
    tmp: Option<Target>,
}

impl PrecipitationPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("mode", Int(0)),
                ("intensity", Float(0.5)),
                ("speed", Float(1.0)),
                ("wind", Float(0.2)),
                ("size", Float(1.0)),
                ("color", Color([0.7, 0.75, 0.8])),
                ("lensDrops", Float(0.0)),
            ]),
            time: 0.0,
            depth_material: depth_material(false),
            depth_rt: None,
            tmp: None,
        }
    }
}

impl Pass for PrecipitationPass {
    pass_common!("PrecipitationPass");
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
        self.time += delta.max(0.0);
        let (w, h) = read.size();
        let depth = prepass(
            ctx,
            &mut self.depth_rt,
            self.scene,
            self.camera,
            &self.depth_material,
            w,
            h,
        );
        let p = &self.props;
        let c = p.v3("color");
        ctx.renderer
            .set_postfx_kernel(&[[c[0], c[1], c[2], p.f("speed")]]);
        let perspective = if ctx.camera_is_perspective(self.camera) {
            1.0
        } else {
            0.0
        };
        let fx = Fx::new(kinds::PRECIPITATION)
            .input(read)
            .hw_depth(&depth)
            .camera(ctx.postfx_camera(self.camera))
            .p2([p.f("mode"), p.f("intensity"), self.time, p.f("wind")])
            .p3([p.f("size"), perspective, 0.0, 0.0]);
        let drops = p.f("lensDrops");
        if drops <= 0.0 {
            finish(ctx, &self.state, fx, write);
            return;
        }
        let tmp = ctx.target(&mut self.tmp, w, h);
        ctx.fx(fx.blend(PostFxBlend::Overwrite), Dest::Target(&tmp));
        let lens = Fx::new(kinds::LENS_DROPS)
            .input(&tmp)
            .p2([drops, 8.0, self.time, 0.06]);
        finish(ctx, &self.state, lens, write);
    }
}

// ---------------------------------------------------------------------------

/// Stereo 3D from one picture and its depth, threers's own: each eye's view
/// shifted by its disparity — `separation` of the frame's width, nothing at
/// the `convergence` distance (where the picture sits on the screen),
/// nearer things toward the viewer — and combined as a red/cyan anaglyph
/// (`mode` 0, the left eye's red taken from its luminance so a red object
/// does not flicker between eyes) or side by side (1, each half squeezed,
/// for a headset or a 3D TV). Shifting a single picture opens small holes
/// at depth edges, filled from beside them: subtle separations look best.
#[derive(Debug)]
pub struct StereoPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
}

impl StereoPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("mode", Int(0)),
                ("separation", Float(0.015)),
                ("convergence", Float(5.0)),
            ]),
            depth_material: depth_material(false),
            depth_rt: None,
        }
    }
}

impl Pass for StereoPass {
    pass_common!("StereoPass");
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
        let depth = prepass(
            ctx,
            &mut self.depth_rt,
            self.scene,
            self.camera,
            &self.depth_material,
            w,
            h,
        );
        let perspective = if ctx.camera_is_perspective(self.camera) {
            1.0
        } else {
            0.0
        };
        let p = &self.props;
        let fx = Fx::new(kinds::STEREO)
            .input(read)
            .hw_depth(&depth)
            .camera(ctx.postfx_camera(self.camera))
            .p2([p.f("mode"), p.f("separation"), p.f("convergence"), 0.0])
            .p3([perspective, 0.0, 0.0, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

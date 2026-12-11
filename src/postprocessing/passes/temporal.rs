//! TemporalAaPass, threers's own: temporal antialiasing that holds up while
//! things move.

use super::basic::{out, Uniforms};
use super::common::{one_scene, prop_params};
use super::screen_space::VelocityPrepass;
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::{PostFxBlend, PostFxNoise};

/// The radical inverse of `i` in `base`: the Halton sequence.
fn halton(mut i: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0f32, 0.0f32);
    while i > 0 {
        f /= base as f32;
        r += f * (i % base) as f32;
        i /= base;
    }
    r
}

/// Temporal antialiasing, threers's own, in place of a RenderPass: the scene
/// is drawn each frame a sub-pixel off (a Halton (2, 3) sequence of eight),
/// and blended into a history that follows what moved — each pixel fetches
/// the history from where it was last frame, by a velocity prepass of every
/// mesh and the camera (TAARenderPass accumulates only while nothing
/// moves). The history is clipped to the colours around the pixel now, so
/// what is uncovered or changed does not ghost; `gamma` is how far outside
/// their spread it may stay (lower ghosts less and flickers more).
/// `feedback` is this frame's weight, 0.1 a settled average of about ten.
/// Softer than the raw frame, as all TAA is: a CAS pass after it sharpens.
#[derive(Debug)]
pub struct TemporalAaPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    index: u32,
    previous: Option<[f32; 16]>,
    velocity: VelocityPrepass,
    /// The cleared velocity `staticScene` reads.
    still: Option<Target>,
    /// `smaa`: the filter, and the frame it writes.
    smaa: Option<super::SmaaPass>,
    smaa_out: Option<Target>,
    /// The jittered frame, two of them in turn so last frame's depth is
    /// still there for `disocclusion`.
    current: [Option<Target>; 2],
    which_current: usize,
    history: [Option<Target>; 2],
    which: usize,
    fresh: bool,
}

impl TemporalAaPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("feedback", Float(0.1)),
                ("gamma", Float(1.0)),
                ("jitter", Bool(true)),
                ("staticScene", Bool(false)),
                // How many sub-pixel positions the jitter cycles through:
                // 8 (Halton) by default; 2 is SMAA T2x's diagonal pair.
                ("jitterCount", Float(8.0)),
                // SMAA 1x on each jittered frame before it joins the history
                // — with `jitterCount` 2 and `feedback` 0.5, SMAA T2x.
                ("smaa", Bool(false)),
                // Drop history where last frame's depth says the surface
                // here was hidden then (camera motion only).
                ("disocclusion", Bool(false)),
            ]),
            index: 0,
            previous: None,
            velocity: VelocityPrepass::default(),
            still: None,
            smaa: None,
            smaa_out: None,
            current: [None, None],
            which_current: 0,
            history: [None, None],
            which: 0,
            fresh: true,
        }
    }

    /// Start over — after a cut, so the next frame does not blend with the
    /// last shot.
    pub fn reset(&mut self) {
        self.previous = None;
        self.velocity.reset();
        self.fresh = true;
    }
}

impl Pass for TemporalAaPass {
    pass_common!("TemporalAAPass");
    prop_params!();
    one_scene!();

    fn set_size(&mut self, _width: u32, _height: u32) {
        self.fresh = true;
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
        let last_vp = self.previous.replace(view_proj.elements);
        let (w, h) = read.size();

        // Alternate only for `disocclusion`, which reads last frame's depth:
        // one target otherwise, so a frozen renderer's recording (made for a
        // target) is replayed rather than made again each frame.
        if self.props.b("disocclusion") {
            self.which_current = 1 - self.which_current;
        }
        let current = ctx.target(&mut self.current[self.which_current], w, h);
        // Last frame's, for `disocclusion` — when it exists at this size.
        let last_frame = self.current[1 - self.which_current]
            .clone()
            .filter(|t| t.size() == (w, h) && self.props.b("disocclusion"));
        let count = (self.props.f("jitterCount").round() as u32).clamp(1, 8);
        self.index = (self.index + 1) % count;
        let jitter = self.props.b("jitter").then(|| {
            if count == 2 {
                // SMAA T2x's pair: a quarter pixel each way along a diagonal.
                [(0.25, -0.25), (-0.25, 0.25)][self.index as usize]
            } else {
                (
                    halton(self.index + 1, 2) - 0.5,
                    halton(self.index + 1, 3) - 0.5,
                )
            }
        });
        ctx.render_scene(
            Dest::Target(&current),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                view_offset: jitter,
                ..SceneDraw::default()
            },
        );
        // `staticScene`: nothing but the camera moves, so the motion is the
        // camera's, which the resolve reprojects from depth wherever the
        // velocity's alpha is 0 — a cleared target, and this frame's own
        // depth, in place of a second draw of the whole scene.
        let (velocity, motion_depth) = if self.props.b("staticScene") {
            self.velocity.reset();
            let v = ctx.target(&mut self.still, w, h);
            ctx.clear(Dest::Target(&v), Color::BLACK, 0.0);
            (v, current.clone())
        } else {
            let v = self.velocity.render(
                ctx,
                self.scene,
                self.camera,
                w,
                h,
                &last_vp.unwrap_or(view_proj.elements),
            );
            (v.clone(), v)
        };

        // SMAA on this frame alone, before it is blended with the others.
        let frame = if self.props.b("smaa") {
            let out = ctx.target(&mut self.smaa_out, w, h);
            let smaa = self.smaa.get_or_insert_with(|| super::SmaaPass::new(w, h));
            smaa.set_size(w, h);
            smaa.render(ctx, &out, &current, 0.0, false);
            out
        } else {
            current.clone()
        };
        let read_hist = ctx.target(&mut self.history[self.which], w, h);
        let write_hist = ctx.target(&mut self.history[1 - self.which], w, h);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        cam.proj = last_vp.unwrap_or(view_proj.elements);
        let first = self.fresh || last_vp.is_none();
        let disocclusion = self.props.b("disocclusion") && last_frame.is_some();
        let mut resolve = Fx::new(kinds::TAA_RESOLVE)
            .input(&frame)
            .depth(&read_hist)
            .linear_aux()
            .normal(&velocity)
            .hw_depth(&motion_depth)
            .camera(cam)
            .p2([
                self.props.f("feedback").clamp(0.01, 1.0),
                self.props.f("gamma"),
                if first { 1.0 } else { 0.0 },
                if disocclusion { 1.0 } else { 0.0 },
            ])
            .blend(PostFxBlend::Overwrite);
        if let (true, Some(last)) = (disocclusion, &last_frame) {
            resolve = resolve.noise(PostFxNoise::Depth(last.id()));
        }
        ctx.fx(resolve, Dest::Target(&write_hist));
        self.which = 1 - self.which;
        self.fresh = false;

        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(
            Fx::copy(&write_hist, 1.0).blend(PostFxBlend::Overwrite),
            dest,
        );
    }
}

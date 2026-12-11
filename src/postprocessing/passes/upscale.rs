//! threers's own passes built on the velocity prepass: TemporalUpscalePass
//! (render small, rebuild full size over time), RollingShutterPass,
//! DatamoshPass and FrameInterpolationPass.

use super::basic::{out, Uniforms};
use super::common::{finish, one_scene, prop_params};
use super::screen_space::VelocityPrepass;
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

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

/// Temporal upscaling, threers's own (in the manner of FSR 2's
/// reconstruction), in place of a RenderPass: the scene is drawn at `scale`
/// of the output's size, a different sub-pixel off each frame (sixteen of a
/// Halton (2, 3) sequence), and each output pixel blends in the low-res
/// sample that landed nearest it — fully when one landed on it, hardly when
/// none did — over a history that follows motion (the velocity prepass) and
/// is clipped to the samples around it so nothing ghosts. A still scene
/// settles to near full-resolution detail at `scale`² of the shading cost;
/// a moving one is as sharp as its history allows. `feedback` is the most a
/// new sample takes, `gamma` the history's leeway. A CAS pass after it
/// sharpens what the blending softened.
#[derive(Debug)]
pub struct TemporalUpscalePass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    index: u32,
    previous: Option<[f32; 16]>,
    velocity: VelocityPrepass,
    /// The cleared velocity `staticScene` reads.
    still: Option<Target>,
    low: Option<Target>,
    history: [Option<Target>; 2],
    which: usize,
    fresh: bool,
}

impl TemporalUpscalePass {
    pub fn new(scene: usize, camera: usize, scale: f32) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("scale", Float(scale)),
                ("feedback", Float(0.1)),
                ("gamma", Float(1.25)),
                ("staticScene", Bool(false)),
            ]),
            index: 0,
            previous: None,
            velocity: VelocityPrepass::default(),
            still: None,
            low: None,
            history: [None, None],
            which: 0,
            fresh: true,
        }
    }

    /// Start over — after a cut.
    pub fn reset(&mut self) {
        self.previous = None;
        self.velocity.reset();
        self.fresh = true;
    }
}

impl Pass for TemporalUpscalePass {
    pass_common!("TemporalUpscalePass");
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
        let scale = self.props.f("scale").clamp(0.25, 1.0);
        let (lw, lh) = (
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
        );
        if self.low.as_ref().is_some_and(|t| t.size() != (lw, lh)) {
            self.fresh = true;
        }
        let low = ctx.target(&mut self.low, lw, lh);
        self.index = (self.index + 1) % 16;
        let jitter = (
            halton(self.index + 1, 2) - 0.5,
            halton(self.index + 1, 3) - 0.5,
        );
        ctx.render_scene(
            Dest::Target(&low),
            &SceneDraw {
                scene: self.scene,
                camera: self.camera,
                view_offset: Some(jitter),
                ..SceneDraw::default()
            },
        );
        // `staticScene`: nothing but the camera moves, so the motion is the
        // camera's, which the resolve reprojects from depth wherever the
        // velocity's alpha is 0 — a cleared target, and this frame's own
        // depth, in place of a second draw of the whole scene.
        let (velocity, motion_depth) = if self.props.b("staticScene") {
            self.velocity.reset();
            let v = ctx.target(&mut self.still, lw, lh);
            ctx.clear(Dest::Target(&v), Color::BLACK, 0.0);
            (v, low.clone())
        } else {
            let v = self.velocity.render(
                ctx,
                self.scene,
                self.camera,
                lw,
                lh,
                &last_vp.unwrap_or(view_proj.elements),
            );
            (v.clone(), v)
        };
        let read_hist = ctx.target(&mut self.history[self.which], w, h);
        let write_hist = ctx.target(&mut self.history[1 - self.which], w, h);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        cam.proj = last_vp.unwrap_or(view_proj.elements);
        let first = self.fresh || last_vp.is_none();
        ctx.fx(
            Fx::new(kinds::UPSCALE_RESOLVE)
                .input(&low)
                .depth(&read_hist)
                .linear_aux()
                .normal(&velocity)
                .hw_depth(&motion_depth)
                .camera(cam)
                .p2([
                    self.props.f("feedback").clamp(0.01, 1.0),
                    self.props.f("gamma"),
                    if first { 1.0 } else { 0.0 },
                    0.0,
                ])
                .p3([jitter.0, jitter.1, 0.0, 0.0])
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&write_hist),
        );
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

// ---------------------------------------------------------------------------

/// A rolling shutter, threers's own: a sensor that reads its rows one after
/// another, `readout` of a frame from top to bottom, so that what moves
/// across the frame leans, and a fast pan skews the whole picture. Each
/// row is shifted along the velocity (every mesh's own and the camera's)
/// by its moment's offset from the middle of the frame. The first frame,
/// with no last frame to measure from, is straight.
#[derive(Debug)]
pub struct RollingShutterPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    previous: Option<[f32; 16]>,
    velocity: VelocityPrepass,
}

impl RollingShutterPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![("readout", ParamValue::Float(0.5))]),
            previous: None,
            velocity: VelocityPrepass::default(),
        }
    }
}

impl Pass for RollingShutterPass {
    pass_common!("RollingShutterPass");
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
        let last_vp = self
            .previous
            .replace(view_proj.elements)
            .unwrap_or(view_proj.elements);
        let (w, h) = read.size();
        let velocity = self
            .velocity
            .render(ctx, self.scene, self.camera, w, h, &last_vp);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        cam.proj = last_vp;
        let fx = Fx::new(kinds::ROLLING_SHUTTER)
            .input(read)
            .normal(&velocity)
            .hw_depth(&velocity)
            .camera(cam)
            .p2([self.props.f("readout"), 0.0, 0.0, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

// ---------------------------------------------------------------------------

/// Datamosh, threers's own, the glitch-art effect: as if a video had lost
/// its key frames, the last picture is carried forward along each pixel's
/// motion (the velocity prepass, by `amount`) instead of being redrawn, so
/// colour smears and melts with movement; blocks `block` pixels square
/// refresh from the true frame at `refresh` per frame, and every
/// `keyframeEvery` frames (0 never) the whole picture does.
#[derive(Debug)]
pub struct DatamoshPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    frame: u32,
    previous: Option<[f32; 16]>,
    velocity: VelocityPrepass,
    held: [Option<Target>; 2],
    which: usize,
    fresh: bool,
}

impl DatamoshPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("amount", Float(1.0)),
                ("refresh", Float(0.02)),
                ("block", Float(16.0)),
                ("keyframeEvery", Int(0)),
            ]),
            frame: 0,
            previous: None,
            velocity: VelocityPrepass::default(),
            held: [None, None],
            which: 0,
            fresh: true,
        }
    }

    /// A key frame next: the true picture, then the smearing starts again.
    pub fn keyframe(&mut self) {
        self.fresh = true;
    }
}

impl Pass for DatamoshPass {
    pass_common!("DatamoshPass");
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
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        };
        let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
        let last_vp = self
            .previous
            .replace(view_proj.elements)
            .unwrap_or(view_proj.elements);
        let (w, h) = read.size();
        let velocity = self
            .velocity
            .render(ctx, self.scene, self.camera, w, h, &last_vp);
        self.frame = self.frame.wrapping_add(1);
        let every = self.props.f("keyframeEvery").max(0.0) as u32;
        let key = self.fresh || (every > 0 && self.frame.is_multiple_of(every));
        let last = ctx.target(&mut self.held[self.which], w, h);
        let next = ctx.target(&mut self.held[1 - self.which], w, h);
        let mut cam = ctx.postfx_camera(self.camera);
        cam.inv_proj = view_proj.invert().elements;
        cam.proj = last_vp;
        let p = &self.props;
        ctx.fx(
            Fx::new(kinds::DATAMOSH)
                .input(read)
                .depth(&last)
                .linear_aux()
                .normal(&velocity)
                .hw_depth(&velocity)
                .camera(cam)
                .p2([
                    p.f("refresh"),
                    p.f("block"),
                    (self.frame % 997) as f32,
                    if key { 1.0 } else { 0.0 },
                ])
                .p3([p.f("amount"), 0.0, 0.0, 0.0])
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&next),
        );
        self.which = 1 - self.which;
        self.fresh = false;
        finish(ctx, &self.state, Fx::copy(&next, 1.0), write);
    }
}

// ---------------------------------------------------------------------------

/// Frame interpolation, threers's own: a frame `t` of the way between the
/// last frame drawn and this one, each fetched along the motion (the
/// velocity prepass) to where things were at `t` and blended. To show twice
/// as many frames as are rendered, render one frame (`hold` off, `t` 1),
/// then show the in-between with `hold` on and `t` 0.5 and the scene's
/// RenderPass disabled: held, the pass neither reads the new frame nor
/// redraws its velocities, it reuses the pair it has.
#[derive(Debug)]
pub struct FrameInterpolationPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    previous: Option<[f32; 16]>,
    velocity: VelocityPrepass,
    frames: [Option<Target>; 2],
    which: usize,
    fresh: bool,
    cam: Option<crate::renderer::PostFxCamera>,
}

impl FrameInterpolationPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![("t", Float(1.0)), ("hold", Bool(false))]),
            previous: None,
            velocity: VelocityPrepass::default(),
            frames: [None, None],
            which: 0,
            fresh: true,
            cam: None,
        }
    }
}

impl Pass for FrameInterpolationPass {
    pass_common!("FrameInterpolationPass");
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
        let (w, h) = read.size();
        let hold = self.props.b("hold") && !self.fresh;
        if !hold {
            let Some(camera) = ctx.camera(self.camera) else {
                finish(ctx, &self.state, Fx::copy(read, 1.0), write);
                return;
            };
            let view_proj = camera.projection_matrix().multiply(&camera.view_matrix());
            let last_vp = self
                .previous
                .replace(view_proj.elements)
                .unwrap_or(view_proj.elements);
            // Kept by the prepass until the next one: a held frame reads it
            // again, depth and all.
            self.velocity
                .render(ctx, self.scene, self.camera, w, h, &last_vp);
            let this = ctx.target(&mut self.frames[1 - self.which], w, h);
            ctx.fx(
                Fx::copy(read, 1.0).blend(PostFxBlend::Overwrite),
                Dest::Target(&this),
            );
            if self.fresh {
                let last = ctx.target(&mut self.frames[self.which], w, h);
                ctx.fx(
                    Fx::copy(read, 1.0).blend(PostFxBlend::Overwrite),
                    Dest::Target(&last),
                );
            }
            let mut cam = ctx.postfx_camera(self.camera);
            cam.inv_proj = view_proj.invert().elements;
            cam.proj = last_vp;
            self.cam = Some(cam);
            self.which = 1 - self.which;
            self.fresh = false;
        }
        // `which` names this frame's slot, the other the last's.
        let this = ctx.target(&mut self.frames[self.which], w, h);
        let last = ctx.target(&mut self.frames[1 - self.which], w, h);
        let Some(velocity) = self.velocity.last() else {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        };
        let fx = Fx::new(kinds::FRAME_INTERP)
            .input(&this)
            .depth(&last)
            .linear_aux()
            .normal(&velocity)
            .hw_depth(&velocity)
            .camera(self.cam.clone().unwrap_or_default())
            .p2([self.props.f("t"), 0.0, 0.0, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

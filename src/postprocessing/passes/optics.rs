//! threers's own camera optics: LensFlarePass (ghosts, a halo and a streak
//! from what is bright), DepthOfFieldPass (a circle-of-confusion gather,
//! by depth or tilt-shift) and HalationPass (film's red glow around
//! highlights).

use std::sync::Arc;

use super::basic::out;
use super::screen_space::depth_material;
use crate::materials::Material;
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw};
use crate::postprocessing::params::{assign_bool, assign_f32, ParamInfo, ParamKind, ParamValue};
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::postprocessing::upload;
use crate::renderer::PostFxBlend;
use crate::textures::Texture;

/// A pass's draws to its output, cleared first when the pass asks.
fn finish(ctx: &mut PassContext<'_, '_>, state: &PassState, fx: Fx, write: &Target) {
    let dest = out(state, write);
    if state.clear && !state.render_to_screen {
        ctx.clear(dest, Color::BLACK, 0.0);
    }
    ctx.fx(fx.blend(PostFxBlend::Overwrite), dest);
}

fn half(read: &Target) -> (u32, u32) {
    ((read.width() / 2).max(1), (read.height() / 2).max(1))
}

// ---------------------------------------------------------------------------

/// A screen-space lens flare, threers's own (after John Chapman's pseudo
/// lens flare and Kawase's light streaks): what is brighter than
/// `threshold` is mirrored through the centre as `ghosts` ghosts `spacing`
/// apart, ringed by a halo `haloWidth` from the centre, its colours split by
/// `chromatic`, and smeared sideways into an anamorphic streak `streak`
/// strong with tail `streakLength` (0–1, longer toward 1). Added in linear
/// light, `intensity` overall, tinted by `color`. Every bright pixel flares,
/// with nothing to place — unlike a `Lensflare` object, which needs one per
/// light. A `dirt` texture — smudges and dust on the front element — shows
/// where the flare lights it, by `dirtAmount`. Works at half size.
#[derive(Debug)]
pub struct LensFlarePass {
    pub state: PassState,
    pub threshold: f32,
    pub smooth_width: f32,
    pub intensity: f32,
    pub color: Color,
    pub ghosts: u32,
    pub spacing: f32,
    pub halo_width: f32,
    pub chromatic: f32,
    pub streak: f32,
    pub streak_length: f32,
    pub dirt: Option<Arc<Texture>>,
    pub dirt_amount: f32,
    dirt_rt: Option<(u64, Target)>,
    bright: Option<Target>,
    a: Option<Target>,
    b: Option<Target>,
    c: Option<Target>,
}

impl Default for LensFlarePass {
    fn default() -> Self {
        Self::new()
    }
}

impl LensFlarePass {
    pub fn new() -> Self {
        Self {
            state: PassState::default(),
            threshold: 1.0,
            smooth_width: 0.5,
            // A real lens's ghosts are a few percent of the light.
            intensity: 0.1,
            color: Color::WHITE,
            ghosts: 5,
            spacing: 0.35,
            halo_width: 0.45,
            chromatic: 0.006,
            streak: 0.5,
            streak_length: 0.85,
            dirt: None,
            dirt_amount: 1.0,
            dirt_rt: None,
            bright: None,
            a: None,
            b: None,
            c: None,
        }
    }
}

impl Pass for LensFlarePass {
    pass_common!("LensFlarePass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        if self.intensity <= 0.0 {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        }
        let (w, h) = half(read);
        let bright = ctx.target(&mut self.bright, w, h);
        let a = ctx.target(&mut self.a, w, h);
        let b = ctx.target(&mut self.b, w, h);
        let c = ctx.target(&mut self.c, w, h);
        let over = PostFxBlend::Overwrite;

        ctx.fx(
            Fx::new(kinds::LUMINOSITY_HIGH_PASS)
                .input(read)
                .p2([self.threshold, self.smooth_width, 0.0, 0.0])
                .blend(over),
            Dest::Target(&bright),
        );
        let aspect = w as f32 / h as f32;
        ctx.fx(
            Fx::new(kinds::LENS_FLARE)
                .input(&bright)
                .p2([
                    self.ghosts as f32,
                    self.spacing,
                    self.halo_width,
                    self.chromatic,
                ])
                .p3([aspect, 1.0, 0.0, 0.0])
                .blend(over),
            Dest::Target(&a),
        );
        // Ghosts are out-of-focus images of the source: soften them.
        let (tx, ty) = (1.0 / w as f32, 1.0 / h as f32);
        for (input, output, kind, step) in [
            (&a, &b, kinds::HORIZONTAL_BLUR, tx),
            (&b, &a, kinds::VERTICAL_BLUR, ty),
        ] {
            ctx.fx(
                Fx::new(kind)
                    .input(input)
                    .p2([step, 0.0, 0.0, 0.0])
                    .blend(over),
                Dest::Target(output),
            );
        }
        if self.streak > 0.0 {
            let falloff = self.streak_length.clamp(0.0, 0.999);
            // Three passes 1, 4 and 16 taps apart; the last adds onto the
            // ghosts, scaled.
            for (pass, input, output) in [(0, &bright, &b), (1, &b, &c), (2, &c, &a)] {
                let mult = 4f32.powi(pass);
                let last = pass == 2;
                ctx.fx(
                    Fx::new(kinds::STREAK)
                        .input(input)
                        .p2([tx, 0.0, falloff, if last { self.streak } else { 1.0 }])
                        .p3([mult, 0.0, 0.0, 0.0])
                        .blend(if last { PostFxBlend::Add } else { over }),
                    Dest::Target(output),
                );
            }
        }
        let k = self.intensity;
        let mut fx = Fx::new(kinds::ADD_SCALED)
            .input(read)
            .depth(&a)
            .linear_aux()
            .p2([self.color.r * k, self.color.g * k, self.color.b * k, 0.0]);
        if let Some(tex) = &self.dirt
            && let Some(dirt) = upload::texture_target(ctx.renderer, tex, &mut self.dirt_rt)
        {
            fx = fx.normal(&dirt);
            fx.op.p2[3] = self.dirt_amount.clamp(0.0, 1.0);
        }
        finish(ctx, &self.state, fx, write);
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("threshold", ParamKind::Float),
            ("smoothWidth", ParamKind::Float),
            ("intensity", ParamKind::Float),
            ("color", ParamKind::Color),
            ("ghosts", ParamKind::Int),
            ("spacing", ParamKind::Float),
            ("haloWidth", ParamKind::Float),
            ("chromatic", ParamKind::Float),
            ("streak", ParamKind::Float),
            ("streakLength", ParamKind::Float),
            ("dirt", ParamKind::Texture),
            ("dirtAmount", ParamKind::Float),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "threshold" => ParamValue::Float(self.threshold),
            "smoothWidth" => ParamValue::Float(self.smooth_width),
            "intensity" => ParamValue::Float(self.intensity),
            "color" => ParamValue::Color([self.color.r, self.color.g, self.color.b]),
            "ghosts" => ParamValue::Int(self.ghosts as i32),
            "spacing" => ParamValue::Float(self.spacing),
            "haloWidth" => ParamValue::Float(self.halo_width),
            "chromatic" => ParamValue::Float(self.chromatic),
            "streak" => ParamValue::Float(self.streak),
            "streakLength" => ParamValue::Float(self.streak_length),
            "dirt" => ParamValue::Texture(self.dirt.clone()),
            "dirtAmount" => ParamValue::Float(self.dirt_amount),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "threshold" => assign_f32(&mut self.threshold, &value),
            "smoothWidth" => assign_f32(&mut self.smooth_width, &value),
            "intensity" => assign_f32(&mut self.intensity, &value),
            "color" => value
                .as_array::<3>()
                .map(|c| self.color = Color::new(c[0], c[1], c[2]))
                .is_some(),
            "ghosts" => value
                .as_i32()
                .map(|v| self.ghosts = v.clamp(0, 16) as u32)
                .is_some(),
            "spacing" => assign_f32(&mut self.spacing, &value),
            "haloWidth" => assign_f32(&mut self.halo_width, &value),
            "chromatic" => assign_f32(&mut self.chromatic, &value),
            "streak" => assign_f32(&mut self.streak, &value),
            "streakLength" => assign_f32(&mut self.streak_length, &value),
            "dirt" => match value {
                ParamValue::Texture(t) => {
                    self.dirt = t;
                    true
                }
                _ => false,
            },
            "dirtAmount" => assign_f32(&mut self.dirt_amount, &value),
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------

/// Depth of field from a circle of confusion, threers's own. Each pixel's
/// circle comes from its depth, as a thin lens focused at `focus` sees it —
/// `blur` pixels across at infinity, nothing within `range` of the focus —
/// or, with `tiltShift`, from its height on screen: sharp within `band` of
/// `center` (screen heights from the top), blurring over `feather`, the
/// miniature look. A gather of `samples` taps then blurs each pixel by its
/// circle; the background does not blur over a sharp subject, and a blurred
/// foreground spreads over what is behind it — where three.js's BokehPass
/// bleeds both ways. The aperture shapes the bokeh: `blades` for a polygon,
/// `squeeze` for an anamorphic oval, `catEye` for the lemon shapes toward
/// the frame's edge.
#[derive(Debug)]
pub struct DepthOfFieldPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub focus: f32,
    pub range: f32,
    pub blur: f32,
    pub samples: u32,
    pub tilt_shift: bool,
    pub center: f32,
    pub band: f32,
    pub feather: f32,
    /// The aperture's blades: 0 for a round one, 3 and up for a polygon —
    /// the shape a bright point blurs into.
    pub blades: u32,
    /// The blades' rotation, in radians.
    pub blade_rotation: f32,
    /// An anamorphic lens's squeeze: above 1 the bokeh is that much taller
    /// than wide.
    pub squeeze: f32,
    /// Cat's-eye bokeh: toward the frame's edge the lens barrel cuts the
    /// disc into a lemon pointing at the centre, this much (0 none, 1 a
    /// lot).
    pub cat_eye: f32,
    depth_material: Arc<Material>,
    depth_rt: Option<Target>,
    coc_rt: Option<Target>,
}

impl DepthOfFieldPass {
    /// Focused at `focus` world units from the camera.
    pub fn new(scene: usize, camera: usize, focus: f32) -> Self {
        Self {
            state: PassState::default(),
            scene,
            camera,
            focus,
            range: 0.0,
            blur: 10.0,
            samples: 48,
            tilt_shift: false,
            center: 0.5,
            band: 0.15,
            feather: 0.25,
            blades: 0,
            blade_rotation: 0.0,
            squeeze: 1.0,
            cat_eye: 0.0,
            depth_material: depth_material(false),
            depth_rt: None,
            coc_rt: None,
        }
    }

    /// Tilt-shift: sharp in a band across the screen at `center`.
    pub fn tilt_shift(scene: usize, camera: usize, center: f32) -> Self {
        let mut p = Self::new(scene, camera, 0.0);
        p.tilt_shift = true;
        p.center = center;
        p
    }
}

impl Pass for DepthOfFieldPass {
    pass_common!("DepthOfFieldPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let coc = ctx.target(&mut self.coc_rt, read.width(), read.height());
        let mut fx = Fx::new(kinds::DOF_COC)
            .input(read)
            .p2([
                self.focus,
                self.range,
                self.blur,
                if self.tilt_shift { 1.0 } else { 0.0 },
            ])
            .p3([self.center, self.band, self.feather, 0.0]);
        if !self.tilt_shift {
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
            fx = fx.hw_depth(&depth).camera(ctx.postfx_camera(self.camera));
        }
        ctx.fx(fx.blend(PostFxBlend::Overwrite), Dest::Target(&coc));
        ctx.renderer.set_postfx_kernel(&[[
            self.blades as f32,
            self.blade_rotation,
            self.squeeze,
            self.cat_eye,
        ]]);
        let gather = Fx::new(kinds::DOF_GATHER).input(&coc).p2([
            self.blur,
            self.samples as f32,
            if self.tilt_shift { 0.0 } else { 1.0 },
            0.0,
        ]);
        finish(ctx, &self.state, gather, write);
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("focus", ParamKind::Float),
            ("range", ParamKind::Float),
            ("blur", ParamKind::Float),
            ("samples", ParamKind::Int),
            ("tiltShift", ParamKind::Bool),
            ("center", ParamKind::Float),
            ("band", ParamKind::Float),
            ("feather", ParamKind::Float),
            ("blades", ParamKind::Int),
            ("bladeRotation", ParamKind::Float),
            ("squeeze", ParamKind::Float),
            ("catEye", ParamKind::Float),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "focus" => ParamValue::Float(self.focus),
            "range" => ParamValue::Float(self.range),
            "blur" => ParamValue::Float(self.blur),
            "samples" => ParamValue::Int(self.samples as i32),
            "tiltShift" => ParamValue::Bool(self.tilt_shift),
            "center" => ParamValue::Float(self.center),
            "band" => ParamValue::Float(self.band),
            "feather" => ParamValue::Float(self.feather),
            "blades" => ParamValue::Int(self.blades as i32),
            "bladeRotation" => ParamValue::Float(self.blade_rotation),
            "squeeze" => ParamValue::Float(self.squeeze),
            "catEye" => ParamValue::Float(self.cat_eye),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "focus" => assign_f32(&mut self.focus, &value),
            "range" => assign_f32(&mut self.range, &value),
            "blur" => assign_f32(&mut self.blur, &value),
            "samples" => value
                .as_i32()
                .map(|v| self.samples = v.clamp(1, 128) as u32)
                .is_some(),
            "tiltShift" => assign_bool(&mut self.tilt_shift, &value),
            "center" => assign_f32(&mut self.center, &value),
            "band" => assign_f32(&mut self.band, &value),
            "feather" => assign_f32(&mut self.feather, &value),
            "blades" => value
                .as_i32()
                .map(|v| self.blades = v.clamp(0, 16) as u32)
                .is_some(),
            "bladeRotation" => assign_f32(&mut self.blade_rotation, &value),
            "squeeze" => assign_f32(&mut self.squeeze, &value),
            "catEye" => assign_f32(&mut self.cat_eye, &value),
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

/// Halation, threers's own: the warm glow colour film shows around bright
/// highlights, where light passing through the emulsion reflects off the
/// film base and comes back exposing the red layer around them. What is
/// over `threshold` is blurred `radius` pixels wide and added back, tinted
/// `color` (red-orange), by `strength` — a thin fringe, not bloom's broad
/// white haze.
#[derive(Debug)]
pub struct HalationPass {
    pub state: PassState,
    pub threshold: f32,
    pub radius: f32,
    pub strength: f32,
    pub color: Color,
    bright: Option<Target>,
    tmp: Option<Target>,
}

impl Default for HalationPass {
    fn default() -> Self {
        Self::new()
    }
}

impl HalationPass {
    pub fn new() -> Self {
        Self {
            state: PassState::default(),
            threshold: 0.8,
            radius: 12.0,
            strength: 0.4,
            color: Color::new(1.0, 0.22, 0.06),
            bright: None,
            tmp: None,
        }
    }
}

impl Pass for HalationPass {
    pass_common!("HalationPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = half(read);
        let bright = ctx.target(&mut self.bright, w, h);
        let tmp = ctx.target(&mut self.tmp, w, h);
        let over = PostFxBlend::Overwrite;
        ctx.fx(
            Fx::new(kinds::LUMINOSITY_HIGH_PASS)
                .input(read)
                .p2([self.threshold, 0.2, 0.0, 0.0])
                .blend(over),
            Dest::Target(&bright),
        );
        // The 9-tap blur reaches four taps; at half size each tap is
        // `radius / 8` full-size pixels.
        let step = (self.radius / 8.0).max(0.25);
        for _ in 0..2 {
            for (input, output, kind, unit) in [
                (
                    &bright,
                    &tmp,
                    kinds::HORIZONTAL_BLUR,
                    step / read.width() as f32,
                ),
                (
                    &tmp,
                    &bright,
                    kinds::VERTICAL_BLUR,
                    step / read.height() as f32,
                ),
            ] {
                ctx.fx(
                    Fx::new(kind)
                        .input(input)
                        .p2([unit, 0.0, 0.0, 0.0])
                        .blend(over),
                    Dest::Target(output),
                );
            }
        }
        let k = self.strength;
        let fx = Fx::new(kinds::ADD_SCALED)
            .input(read)
            .depth(&bright)
            .linear_aux()
            .p2([self.color.r * k, self.color.g * k, self.color.b * k, 0.0]);
        finish(ctx, &self.state, fx, write);
    }

    fn params(&self) -> Vec<ParamInfo> {
        [
            ("threshold", ParamKind::Float),
            ("radius", ParamKind::Float),
            ("strength", ParamKind::Float),
            ("color", ParamKind::Color),
        ]
        .into_iter()
        .map(|(n, k)| ParamInfo::prop(n, k))
        .collect()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        Some(match name {
            "threshold" => ParamValue::Float(self.threshold),
            "radius" => ParamValue::Float(self.radius),
            "strength" => ParamValue::Float(self.strength),
            "color" => ParamValue::Color([self.color.r, self.color.g, self.color.b]),
            _ => return None,
        })
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "threshold" => assign_f32(&mut self.threshold, &value),
            "radius" => assign_f32(&mut self.radius, &value),
            "strength" => assign_f32(&mut self.strength, &value),
            "color" => value
                .as_array::<3>()
                .map(|c| self.color = Color::new(c[0], c[1], c[2]))
                .is_some(),
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------

/// Diffraction starbursts, threers's own: the spikes a bright point throws
/// through an aperture of straight blades — one spike per blade for an even
/// count, two for an odd one, as real lenses do — `length` of the frame's
/// height long, fading by `falloff`, turned by `rotation`, red reaching
/// further than blue by `chroma`. From what is over `threshold`, added by
/// `intensity` in `color`. Works at half size.
#[derive(Debug)]
pub struct StarburstPass {
    pub state: PassState,
    pub props: super::basic::Uniforms,
    bright: Option<Target>,
    rays: Option<Target>,
}

impl Default for StarburstPass {
    fn default() -> Self {
        Self::new()
    }
}

impl StarburstPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: super::basic::Uniforms::from_defaults(vec![
                ("threshold", Float(1.0)),
                ("blades", Int(6)),
                ("length", Float(0.12)),
                ("falloff", Float(3.0)),
                ("rotation", Float(0.2)),
                ("chroma", Float(0.08)),
                ("intensity", Float(0.5)),
                ("color", Color([1.0, 1.0, 1.0])),
            ]),
            bright: None,
            rays: None,
        }
    }
}

impl Pass for StarburstPass {
    pass_common!("StarburstPass");
    super::common::prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let p = &self.props;
        if p.f("intensity") <= 0.0 {
            finish(ctx, &self.state, Fx::copy(read, 1.0), write);
            return;
        }
        let (w, h) = half(read);
        let bright = ctx.target(&mut self.bright, w, h);
        let rays = ctx.target(&mut self.rays, w, h);
        let over = PostFxBlend::Overwrite;
        ctx.fx(
            Fx::new(kinds::LUMINOSITY_HIGH_PASS)
                .input(read)
                .p2([p.f("threshold"), 0.2, 0.0, 0.0])
                .blend(over),
            Dest::Target(&bright),
        );
        let blades = (p.f("blades").round() as u32).max(2);
        let spikes = if blades.is_multiple_of(2) {
            blades
        } else {
            blades * 2
        };
        ctx.fx(
            Fx::new(kinds::STARBURST)
                .input(&bright)
                .p2([
                    spikes as f32,
                    p.f("length"),
                    p.f("falloff"),
                    p.f("rotation"),
                ])
                .p3([p.f("chroma"), 0.0, 0.0, 0.0])
                .blend(over),
            Dest::Target(&rays),
        );
        let k = p.f("intensity");
        let c = p.v3("color");
        let fx = Fx::new(kinds::ADD_SCALED)
            .input(read)
            .depth(&rays)
            .linear_aux()
            .p2([c[0] * k, c[1] * k, c[2] * k, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

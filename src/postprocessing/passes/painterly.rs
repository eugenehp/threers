//! threers's own hand-made looks: WatercolorPass, CelShadingPass,
//! FormStudyPass and PencilSketchPass.

use std::sync::Arc;

use super::basic::Uniforms;
use super::common::{finish, one_scene, prepass, prop_params};
use super::screen_space::normal_material;
use crate::materials::Material;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// Watercolour, threers's own: the frame flattened into washes (a Kuwahara
/// filter `radius` texels wide), then painted — the brush wobbling by
/// `wobble` pixels, pigment pooling dark where washes meet (`edges`),
/// settling into the paper's tooth where it is thick (`granulation`), and
/// the paper's fibre showing through (`paper`).
#[derive(Debug)]
pub struct WatercolorPass {
    pub state: PassState,
    pub props: Uniforms,
    flat: Option<Target>,
}

impl Default for WatercolorPass {
    fn default() -> Self {
        Self::new()
    }
}

impl WatercolorPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("radius", Int(3)),
                ("edges", Float(0.6)),
                ("granulation", Float(0.4)),
                ("paper", Float(1.0)),
                ("wobble", Float(2.5)),
            ]),
            flat: None,
        }
    }
}

impl Pass for WatercolorPass {
    pass_common!("WatercolorPass");
    prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let flat = ctx.target(&mut self.flat, read.width(), read.height());
        let p = &self.props;
        ctx.fx(
            Fx::new(kinds::KUWAHARA)
                .input(read)
                .p2([p.f("radius"), 0.0, 0.0, 0.0])
                .blend(PostFxBlend::Overwrite),
            Dest::Target(&flat),
        );
        let fx = Fx::new(kinds::WATERCOLOR).input(&flat).p2([
            p.f("edges"),
            p.f("granulation"),
            p.f("paper"),
            p.f("wobble"),
        ]);
        finish(ctx, &self.state, fx, write);
    }
}

// ---------------------------------------------------------------------------

/// Cel shading as a post pass, threers's own: the frame's brightness
/// stepped into `bands` flat tones (edges `softness` wide), colour kept,
/// and with `outline` the whole scene inked — silhouettes and creases from
/// a normal prepass, as InkEdgesPass draws them, `thickness` pixels, in
/// `color`. Any lit material comes out cartoon-shaded, with no toon
/// material on the meshes.
#[derive(Debug)]
pub struct CelShadingPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    normal_material: Arc<Material>,
    normal_rt: Option<Target>,
    bands: Option<Target>,
}

impl CelShadingPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("bands", Float(4.0)),
                ("softness", Float(0.04)),
                ("outline", Bool(true)),
                ("thickness", Float(1.0)),
                ("color", Color([0.02, 0.02, 0.03])),
            ]),
            normal_material: normal_material(),
            normal_rt: None,
            bands: None,
        }
    }
}

impl Pass for CelShadingPass {
    pass_common!("CelShadingPass");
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
        let p = &self.props;
        let cel = Fx::new(kinds::CEL)
            .input(read)
            .p2([p.f("bands"), p.f("softness"), 0.0, 0.0]);
        if !p.b("outline") {
            finish(ctx, &self.state, cel, write);
            return;
        }
        let (w, h) = read.size();
        let bands = ctx.target(&mut self.bands, w, h);
        ctx.fx(cel.blend(PostFxBlend::Overwrite), Dest::Target(&bands));
        let normal = prepass(
            ctx,
            &mut self.normal_rt,
            self.scene,
            self.camera,
            &self.normal_material,
            w,
            h,
        );
        let c = self.props.v3("color");
        let fx = Fx::new(kinds::INK_EDGES)
            .input(&bands)
            .normal(&normal)
            .hw_depth(&normal)
            .camera(ctx.postfx_camera(self.camera))
            .p2([0.02, 0.1, self.props.f("thickness"), 1.0])
            .p3([c[0], c[1], c[2], 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

// ---------------------------------------------------------------------------

/// A white model, threers's own: the scene as a form study, the way an
/// architect's white card model or Blender's Workbench in clay reads —
/// every surface the same near-white, whatever its material, so only the
/// shape shows. The scene's materials and lights are not used: a normal
/// prepass is shaded under one `light` fixed to the camera (a view-space
/// direction; the default comes from the upper left, in front), its
/// Lambert term stepped into `bands` soft tones (edges `softness` wide, 1
/// band for smooth shading) running from `shadow` (facing away from the
/// light, 0–1 on the display scale, so nothing goes black) up to white. `cavity` darkens
/// creases that turn in and lightens ridges. `tint` keeps that much of each
/// surface's own hue, 0 for pure white. With `outline` the silhouettes and
/// creases are inked, as InkEdgesPass draws them, `thickness` pixels, in
/// `color`. Behind the model: `background` grey (0–1 on the display scale),
/// or with `keepBackground` the frame's own. Everything is drawn at
/// `supersample` times the frame's size (1, 2 or 4; 2 by default) and box
/// filtered down, which smooths the ink, the band edges and the silhouettes
/// (the prepass has no MSAA of its own).
#[derive(Debug)]
pub struct FormStudyPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub props: Uniforms,
    normal_material: Arc<Material>,
    normal_rt: Option<Target>,
    toned: Option<Target>,
    inked: Option<Target>,
    halves: Option<Target>,
}

/// The largest side a supersampled target may have: WebGPU's default
/// `maxTextureDimension2D`.
const MAX_SIDE: u32 = 8192;

impl FormStudyPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            scene,
            camera,
            props: Uniforms::from_defaults(vec![
                ("light", Vec3([-0.45, 0.6, 0.65])),
                ("bands", Float(3.0)),
                ("softness", Float(0.08)),
                ("shadow", Float(0.62)),
                ("cavity", Float(0.5)),
                ("tint", Float(0.0)),
                ("background", Float(1.0)),
                ("keepBackground", Bool(false)),
                ("outline", Bool(true)),
                ("thickness", Float(1.0)),
                ("color", Color([0.035, 0.035, 0.04])),
                ("supersample", Int(2)),
            ]),
            normal_material: normal_material(),
            normal_rt: None,
            toned: None,
            inked: None,
            halves: None,
        }
    }

    /// The supersampling factor for a `w` × `h` frame: 1, 2 or 4 (halved
    /// down to a box filter by bilinear copies), no larger than fits.
    fn factor(&self, w: u32, h: u32) -> u32 {
        let want = self.props.f("supersample").round().max(1.0) as u32;
        let mut ss = if want >= 4 {
            4
        } else if want >= 2 {
            2
        } else {
            1
        };
        while ss > 1 && w.max(h) * ss > MAX_SIDE {
            ss /= 2;
        }
        ss
    }
}

impl Pass for FormStudyPass {
    pass_common!("FormStudyPass");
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
        let ss = self.factor(w, h);
        let (sw, sh) = (w * ss, h * ss);
        let normal = prepass(
            ctx,
            &mut self.normal_rt,
            self.scene,
            self.camera,
            &self.normal_material,
            sw,
            sh,
        );
        let p = &self.props;
        let l = p.v3("light");
        let bg = if p.b("keepBackground") {
            -1.0
        } else {
            p.f("background").clamp(0.0, 1.0)
        };
        // The cavity's reach is in the frame's pixels whatever the factor:
        // the kind measures it against its input, the frame.
        let mut fx = Fx::new(kinds::FORM_STUDY)
            .input(read)
            .normal(&normal)
            .hw_depth(&normal)
            .camera(ctx.postfx_camera(self.camera))
            .p0z(bg)
            .p2([
                p.f("bands"),
                p.f("softness"),
                p.f("shadow").clamp(0.0, 1.0),
                p.f("cavity"),
            ])
            .p3([l[0], l[1], l[2], p.f("tint")]);
        if p.b("outline") {
            let toned = ctx.target(&mut self.toned, sw, sh);
            ctx.fx(fx.blend(PostFxBlend::Overwrite), Dest::Target(&toned));
            let c = p.v3("color");
            // InkEdgesPass measures the line against its input, here the
            // supersampled tone: so many times the pixels, so many times
            // as wide.
            fx = Fx::new(kinds::INK_EDGES)
                .input(&toned)
                .normal(&normal)
                .hw_depth(&normal)
                .camera(ctx.postfx_camera(self.camera))
                .p2([0.02, 0.1, p.f("thickness") * ss as f32, 1.0])
                .p3([c[0], c[1], c[2], 0.0]);
        }
        if ss == 1 {
            finish(ctx, &self.state, fx, write);
            return;
        }
        // Down to the frame by halves, each a bilinear copy read at the
        // centre of a 2 × 2 block: a box filter.
        let big = ctx.target(&mut self.inked, sw, sh);
        ctx.fx(fx.blend(PostFxBlend::Overwrite), Dest::Target(&big));
        let mut src = big;
        if ss == 4 {
            let half = ctx.target(&mut self.halves, w * 2, h * 2);
            ctx.fx(
                Fx::copy(&src, 1.0).blend(PostFxBlend::Overwrite),
                Dest::Target(&half),
            );
            src = half;
        }
        finish(ctx, &self.state, Fx::copy(&src, 1.0), write);
    }
}

// ---------------------------------------------------------------------------

/// A pencil sketch, threers's own: graphite strokes that follow the shapes —
/// a fine noise smeared along the local edge direction (from the frame's
/// smoothed structure tensor, as OilPaintPass finds it) over `length`
/// pixels — laid where the frame is dark, more of them the darker
/// (`density`), the edges themselves traced by `edges`, on white paper.
#[derive(Debug)]
pub struct PencilSketchPass {
    pub state: PassState,
    pub props: Uniforms,
    tensor: Option<Target>,
    tmp: Option<Target>,
}

impl Default for PencilSketchPass {
    fn default() -> Self {
        Self::new()
    }
}

impl PencilSketchPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("length", Float(8.0)),
                ("density", Float(0.6)),
                ("edges", Float(1.0)),
            ]),
            tensor: None,
            tmp: None,
        }
    }
}

impl Pass for PencilSketchPass {
    pass_common!("PencilSketchPass");
    prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = read.size();
        let tensor = ctx.target(&mut self.tensor, w, h);
        let tmp = ctx.target(&mut self.tmp, w, h);
        let over = PostFxBlend::Overwrite;
        ctx.fx(
            Fx::new(kinds::STRUCTURE_TENSOR).input(read).blend(over),
            Dest::Target(&tensor),
        );
        let (tx, ty) = (2.0 / w as f32, 2.0 / h as f32);
        for (input, output, kind, step) in [
            (&tensor, &tmp, kinds::HORIZONTAL_BLUR, tx),
            (&tmp, &tensor, kinds::VERTICAL_BLUR, ty),
        ] {
            ctx.fx(
                Fx::new(kind)
                    .input(input)
                    .p2([step, 0.0, 0.0, 0.0])
                    .blend(over),
                Dest::Target(output),
            );
        }
        let p = &self.props;
        let fx = Fx::new(kinds::PENCIL).input(read).depth(&tensor).p2([
            p.f("length"),
            p.f("density"),
            p.f("edges"),
            0.0,
        ]);
        finish(ctx, &self.state, fx, write);
    }
}

//! threers's own painterly and glitch passes: OilPaintPass (an anisotropic
//! Kuwahara filter) and PixelSortPass.

use super::basic::Uniforms;
use super::common::{finish, prop_params};
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// An oil-paint look, threers's own (Kyprianidis et al.'s anisotropic
/// Kuwahara filter, polynomial weights): the frame's local edge direction
/// is found from a smoothed structure tensor, and each pixel takes the
/// calmest of eight sectors of an ellipse `radius` pixels across, stretched
/// along that edge by `anisotropy` — flat patches that follow the shapes,
/// like brush strokes, where the plain Kuwahara shader makes square blocks.
/// `sharpness` is how strongly the calmest sector wins.
#[derive(Debug)]
pub struct OilPaintPass {
    pub state: PassState,
    pub props: Uniforms,
    tensor: Option<Target>,
    tmp: Option<Target>,
}

impl Default for OilPaintPass {
    fn default() -> Self {
        Self::new()
    }
}

impl OilPaintPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("radius", Float(6.0)),
                ("sharpness", Float(8.0)),
                ("anisotropy", Float(1.0)),
            ]),
            tensor: None,
            tmp: None,
        }
    }
}

impl Pass for OilPaintPass {
    pass_common!("OilPaintPass");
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
        // Smoothed twice, so the direction is a neighbourhood's, not a pixel's.
        let (tx, ty) = (2.0 / w as f32, 2.0 / h as f32);
        for _ in 0..2 {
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
        }
        let p = &self.props;
        let fx = Fx::new(kinds::ANISO_KUWAHARA)
            .input(read)
            .depth(&tensor)
            .p2([p.f("radius"), p.f("sharpness"), p.f("anisotropy"), 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

// ---------------------------------------------------------------------------

/// Pixel sorting, threers's own, the glitch-art effect: along each row (or
/// column, `vertical`), every run of pixels whose luminance lies between
/// `low` and `high` is sorted dark to light. Done as `iterations` steps of
/// an odd-even transposition sort, so runs up to that many pixels long end
/// fully sorted and longer ones streak part of the way.
#[derive(Debug)]
pub struct PixelSortPass {
    pub state: PassState,
    pub props: Uniforms,
    a: Option<Target>,
    b: Option<Target>,
}

impl Default for PixelSortPass {
    fn default() -> Self {
        Self::new()
    }
}

impl PixelSortPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("iterations", Int(64)),
                ("low", Float(0.25)),
                ("high", Float(0.9)),
                ("vertical", Bool(false)),
            ]),
            a: None,
            b: None,
        }
    }
}

impl Pass for PixelSortPass {
    pass_common!("PixelSortPass");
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
        let a = ctx.target(&mut self.a, w, h);
        let b = ctx.target(&mut self.b, w, h);
        let p = &self.props;
        let n = (p.f("iterations") as u32).clamp(1, 1024);
        let step = |parity: u32| {
            Fx::new(kinds::PIXEL_SORT).p2([
                parity as f32,
                p.f("low"),
                p.f("high"),
                if p.b("vertical") { 1.0 } else { 0.0 },
            ])
        };
        let mut src = read.clone();
        for i in 0..n - 1 {
            let dst = if i % 2 == 0 { &a } else { &b };
            ctx.fx(
                step(i % 2).input(&src).blend(PostFxBlend::Overwrite),
                Dest::Target(dst),
            );
            src = dst.clone();
        }
        finish(ctx, &self.state, step((n - 1) % 2).input(&src), write);
    }
}

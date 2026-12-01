//! ScopesPass, threers's own: a camera operator's exposure aids over the
//! frame.

use super::basic::Uniforms;
use super::common::{finish, prop_params};
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// The scopes' copy of the frame: one column per waveform column.
const SOURCE: (u32, u32) = (128, 72);
/// The waveform's levels and the histogram's bins.
const LEVELS: u32 = 64;

/// Camera scopes, threers's own: `mode` 1 paints the frame in false colour
/// (exposure zones of the encoded luminance: crushed purple, near-black
/// blue, middle-grey green, a stop over in pink, near-clipping yellow,
/// clipped red), 2 lays zebra stripes over what is above `threshold`, 3
/// marks focus — edges sharper than `peaking` — in `peakingColor`; 0
/// leaves the frame. Over it, a luminance `waveform` (each column's spread
/// of brightness, bright at the top) at the bottom right and an RGB
/// `histogram` at the bottom left, each `size` of the frame's width, at
/// `opacity`. Measured on the encoded value of what reaches the pass, so
/// it belongs just before the OutputPass with tone mapping off, or after
/// it.
#[derive(Debug)]
pub struct ScopesPass {
    pub state: PassState,
    pub props: Uniforms,
    time: f32,
    painted: Option<Target>,
    source: Option<Target>,
    waveform: Option<Target>,
    histogram: Option<Target>,
}

impl Default for ScopesPass {
    fn default() -> Self {
        Self::new()
    }
}

impl ScopesPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("mode", Int(0)),
                ("threshold", Float(0.95)),
                ("peaking", Float(0.12)),
                ("peakingColor", Color([1.0, 0.15, 0.15])),
                ("waveform", Bool(true)),
                ("histogram", Bool(true)),
                ("size", Float(0.3)),
                ("opacity", Float(0.85)),
            ]),
            time: 0.0,
            painted: None,
            source: None,
            waveform: None,
            histogram: None,
        }
    }
}

impl Pass for ScopesPass {
    pass_common!("ScopesPass");
    prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        delta: f32,
        _m: bool,
    ) {
        self.time += delta.max(0.0);
        let p = &self.props;
        let over = PostFxBlend::Overwrite;
        let mode = p.f("mode").round() as i32;
        let mut frame = read.clone();
        if (1..=3).contains(&mode) {
            let painted = ctx.target(&mut self.painted, read.width(), read.height());
            let threshold = if mode == 3 {
                p.f("peaking")
            } else {
                p.f("threshold")
            };
            let c = p.v3("peakingColor");
            ctx.fx(
                Fx::new(kinds::SCOPE)
                    .input(read)
                    .p2([(mode - 1) as f32, threshold, self.time, 0.0])
                    .p3([c[0], c[1], c[2], 0.0])
                    .blend(over),
                Dest::Target(&painted),
            );
            frame = painted;
        }
        let show = u32::from(p.b("waveform")) | (u32::from(p.b("histogram")) << 1);
        if show == 0 {
            finish(ctx, &self.state, Fx::copy(&frame, 1.0), write);
            return;
        }
        let source = ctx.target(&mut self.source, SOURCE.0, SOURCE.1);
        let waveform = ctx.target(&mut self.waveform, SOURCE.0, LEVELS);
        let histogram = ctx.target(&mut self.histogram, LEVELS, 1);
        ctx.fx(Fx::copy(read, 1.0).blend(over), Dest::Target(&source));
        ctx.fx(
            Fx::new(kinds::WAVEFORM).input(&source).blend(over),
            Dest::Target(&waveform),
        );
        ctx.fx(
            Fx::new(kinds::RGB_HISTOGRAM).input(&source).blend(over),
            Dest::Target(&histogram),
        );
        let fx = Fx::new(kinds::SCOPE_OVERLAY)
            .input(&frame)
            .depth(&waveform)
            .normal(&histogram)
            .linear_aux()
            .p2([p.f("size"), p.f("opacity"), show as f32, 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

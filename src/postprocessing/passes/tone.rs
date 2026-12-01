//! threers's own exposure passes: AutoExposurePass (a histogram-metered
//! eye adaptation) and LocalToneMapPass (dodging and burning by region).

use super::basic::Uniforms;
use super::common::{finish, prop_params};
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext};
use crate::postprocessing::params::ParamValue;
use crate::postprocessing::pass::{pass_common, Pass, PassState};
use crate::postprocessing::target::Target;
use crate::renderer::PostFxBlend;

/// The histogram's bins.
const BINS: u32 = 64;
/// The side of the log-luminance grid the histogram counts.
const METER: u32 = 64;

/// Automatic exposure from a luminance histogram, threers's own: the frame
/// is metered on a 64 × 64 grid of log luminance, binned between `minEv`
/// and `maxEv`; the mean of the shares between `low` and `high` — the
/// middle of the histogram, so a bright window or a black corner does not
/// swing it — is brought to `key` (middle grey, 0.18), and the exposure
/// eases there at `speed` EV per second, as an eye adapts. The light is
/// scaled before tone mapping, so it belongs ahead of the OutputPass.
/// AdaptiveToneMappingPass meters the plain average, which one hot spot
/// drags down.
#[derive(Debug)]
pub struct AutoExposurePass {
    pub state: PassState,
    pub props: Uniforms,
    meter: Option<Target>,
    histogram: Option<Target>,
    exposure: [Option<Target>; 2],
    which: usize,
    fresh: bool,
}

impl Default for AutoExposurePass {
    fn default() -> Self {
        Self::new()
    }
}

impl AutoExposurePass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("low", Float(0.1)),
                ("high", Float(0.9)),
                ("key", Float(0.18)),
                ("speed", Float(1.5)),
                ("minEv", Float(-12.0)),
                ("maxEv", Float(12.0)),
            ]),
            meter: None,
            histogram: None,
            exposure: [None, None],
            which: 0,
            fresh: true,
        }
    }

    /// Meter from scratch on the next frame, with no easing — after a cut.
    pub fn reset(&mut self) {
        self.fresh = true;
    }
}

impl Pass for AutoExposurePass {
    pass_common!("AutoExposurePass");
    prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        delta: f32,
        _m: bool,
    ) {
        let over = PostFxBlend::Overwrite;
        let meter = ctx.target(&mut self.meter, METER, METER);
        let histogram = ctx.target(&mut self.histogram, BINS, 1);
        let last = ctx.target(&mut self.exposure[self.which], 1, 1);
        let next = ctx.target(&mut self.exposure[1 - self.which], 1, 1);
        let p = &self.props;
        ctx.fx(
            Fx::new(kinds::LOG_LUMINANCE).input(read).blend(over),
            Dest::Target(&meter),
        );
        ctx.fx(
            Fx::new(kinds::LUMINANCE_HISTOGRAM)
                .input(&meter)
                .p2([p.f("minEv"), p.f("maxEv"), 0.0, 0.0])
                .blend(over),
            Dest::Target(&histogram),
        );
        ctx.fx(
            Fx::new(kinds::EXPOSURE_ADAPT)
                .input(&histogram)
                .depth(&last)
                .p2([p.f("low"), p.f("high"), p.f("key"), p.f("speed")])
                .p3([
                    p.f("minEv"),
                    p.f("maxEv"),
                    delta.max(0.0),
                    if self.fresh { 1.0 } else { 0.0 },
                ])
                .blend(over),
            Dest::Target(&next),
        );
        self.which = 1 - self.which;
        self.fresh = false;
        finish(
            ctx,
            &self.state,
            Fx::new(kinds::APPLY_EXPOSURE).input(read).depth(&next),
            write,
        );
    }
}

// ---------------------------------------------------------------------------

/// Local tone mapping, threers's own: the log luminance is split into a
/// smooth base (blurred over about `radius` of the frame's height) and the
/// detail on it; the base is pulled toward middle grey by `compression`
/// (1 leaves it, 0 flattens it) and the detail kept, or boosted by
/// `detail` — a dodge and burn by region, so a window and the shade beside
/// it both read and local contrast survives. The base is not edge-aware:
/// strong compression shows a soft halo along high-contrast edges. Before
/// the OutputPass, on linear light.
#[derive(Debug)]
pub struct LocalToneMapPass {
    pub state: PassState,
    pub props: Uniforms,
    base: Option<Target>,
    tmp: Option<Target>,
}

impl Default for LocalToneMapPass {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalToneMapPass {
    pub fn new() -> Self {
        use ParamValue::*;
        Self {
            state: PassState::default(),
            props: Uniforms::from_defaults(vec![
                ("compression", Float(0.5)),
                ("detail", Float(1.0)),
                ("radius", Float(0.05)),
            ]),
            base: None,
            tmp: None,
        }
    }
}

impl Pass for LocalToneMapPass {
    pass_common!("LocalToneMapPass");
    prop_params!();

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _d: f32,
        _m: bool,
    ) {
        let (w, h) = ((read.width() / 4).max(1), (read.height() / 4).max(1));
        let base = ctx.target(&mut self.base, w, h);
        let tmp = ctx.target(&mut self.tmp, w, h);
        let over = PostFxBlend::Overwrite;
        ctx.fx(
            Fx::new(kinds::LOG_LUMINANCE).input(read).blend(over),
            Dest::Target(&base),
        );
        // Two rounds of the 9-tap blur, each spanning `radius` of the height.
        let span = self.props.f("radius").max(0.0) / 8.0;
        let aspect = h as f32 / w as f32;
        for _ in 0..2 {
            for (input, output, kind, step) in [
                (&base, &tmp, kinds::HORIZONTAL_BLUR, span * aspect),
                (&tmp, &base, kinds::VERTICAL_BLUR, span),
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
        let fx = Fx::new(kinds::LOCAL_TONE)
            .input(read)
            .depth(&base)
            .linear_aux()
            .p2([p.f("compression"), p.f("detail"), 0.18f32.log2(), 0.0]);
        finish(ctx, &self.state, fx, write);
    }
}

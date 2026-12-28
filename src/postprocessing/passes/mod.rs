//! three.js's post-processing passes (`examples/jsm/postprocessing`, r165,
//! with AdaptiveToneMappingPass from r152).

mod accumulate;
mod atmosphere;
mod basic;
mod bloom;
mod common;
mod depth_fx;
mod effects;
mod glare;
pub(crate) use effects::smaa_tables;
mod god_rays;
mod ink;
mod lighting;
mod optics;
mod painterly;
mod render_variants;
mod scopes;
mod screen_space;
mod stylise;
mod temporal;
mod tone;
mod underwater;
mod upscale;

pub use accumulate::AccumulatePass;
pub use atmosphere::{ContactShadowsPass, HeightFogPass};
pub use basic::{
    fxaa_pass, ClearMaskPass, ClearPass, CopyPass, CubeTexturePass, DrawContext, DrawPass,
    MaskPass, OutputPass, RenderPass, ShaderKind, ShaderPass, TexturePass, Uniforms,
};
pub use bloom::{convolution_kernel, BloomPass, UnrealBloomPass};
pub use depth_fx::{PrecipitationPass, StereoPass};
pub use effects::{
    AfterimagePass, BokehPass, DotScreenPass, FilmPass, GlitchPass, GrainPass, HalftonePass,
    InvertPass, LutPass, SharpenPass, SmaaPass,
};
pub use glare::{glare_kernel, glare_psf, Aperture, GlarePass, GlareShape};
pub use god_rays::GodRaysPass;
pub use ink::InkEdgesPass;
pub use lighting::{SsgiPass, SubsurfacePass};
pub use optics::{DepthOfFieldPass, HalationPass, LensFlarePass, StarburstPass};
pub use painterly::{CelShadingPass, FormStudyPass, PencilSketchPass, WatercolorPass};
pub use render_variants::{
    AdaptiveToneMappingPass, RenderPixelatedPass, RenderTransitionPass, SsaaRenderPass,
    TaaRenderPass, JITTER_VECTORS,
};
pub use scopes::ScopesPass;
pub use screen_space::{
    gtao_output, sao_output, ssao_output, ssr_output, GtaoPass, MotionBlurPass, OutlinePass,
    SaoPass, SsaoPass, SsrPass,
};
pub use stylise::{OilPaintPass, PixelSortPass};
pub use temporal::TemporalAaPass;
pub use tone::{AutoExposurePass, LocalToneMapPass};
pub use underwater::UnderwaterPass;
pub use upscale::{DatamoshPass, FrameInterpolationPass, RollingShutterPass, TemporalUpscalePass};

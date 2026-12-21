//! MetalFX: Apple's upscaler, for frames drawn below the size they are shown
//! at (the `metalfx` feature).
//!
//! [`MetalHeadlessConfig::render_scale`](super::MetalHeadlessConfig) draws at
//! `1/N` of the output and scales up on the GPU. By default that is a
//! bilinear stretch; with [`MetalUpscale::MetalFx`](super::MetalUpscale) it is
//! `MTLFXSpatialScaler`, which reconstructs edges and detail from the one
//! frame. It runs where the bilinear pass does — after the tone map, on the
//! display-encoded colour — and needs nothing from the scene.
//!
//! MetalFX is an Objective-C framework like Metal, driven the same way: by
//! hand, through [`objc`](super::objc). It is linked only with the feature,
//! so a build without it does not depend on the framework at all.
//!
//! A device or format MetalFX refuses is not an error: [`SpatialScaler::new`]
//! returns `None` and the caller keeps the bilinear pass.

use super::enums::NSUInteger;
use super::objc::{alloc_init, class, msg0, msg1, sel, AutoreleasePool, Bool, Id, Owned, NIL};

#[link(name = "MetalFX", kind = "framework")]
unsafe extern "C" {}

/// `MTLFXSpatialScalerColorProcessingMode`.
mod color_processing {
    use super::NSUInteger;
    /// Display-encoded (sRGB / gamma) colour — what the tone map writes.
    pub const PERCEPTUAL: NSUInteger = 0;
}

/// An `id<MTLFXSpatialScaler>` for one input size, output size and format.
pub(crate) struct SpatialScaler {
    scaler: Owned,
    /// The `MTLTextureUsage` the scaler needs its output texture created with.
    output_usage: NSUInteger,
    input: (u32, u32),
}

impl SpatialScaler {
    /// A scaler from `input` to `output` pixels in `format`, on `device`
    /// (an `id<MTLDevice>`), or `None` where MetalFX is missing, refuses the
    /// device or refuses the format.
    pub(crate) fn new(
        device: Id,
        input: (u32, u32),
        output: (u32, u32),
        format: NSUInteger,
    ) -> Option<Self> {
        let _pool = AutoreleasePool::new();
        unsafe {
            let cls = class!("MTLFXSpatialScalerDescriptor");
            if cls.is_null() {
                return None;
            }
            let supported: Bool = msg1(cls, sel!("supportsDevice:"), device);
            if supported == 0 {
                return None;
            }
            let desc = Owned::from_retained(alloc_init(cls))?;
            let d = desc.id();
            let _: () = msg1(d, sel!("setInputWidth:"), input.0 as NSUInteger);
            let _: () = msg1(d, sel!("setInputHeight:"), input.1 as NSUInteger);
            let _: () = msg1(d, sel!("setOutputWidth:"), output.0 as NSUInteger);
            let _: () = msg1(d, sel!("setOutputHeight:"), output.1 as NSUInteger);
            let _: () = msg1(d, sel!("setColorTextureFormat:"), format);
            let _: () = msg1(d, sel!("setOutputTextureFormat:"), format);
            let _: () = msg1(
                d,
                sel!("setColorProcessingMode:"),
                color_processing::PERCEPTUAL,
            );
            // `new…` returns +1.
            let scaler: Id = msg1(d, sel!("newSpatialScalerWithDevice:"), device);
            let scaler = Owned::from_retained(scaler)?;
            let output_usage: NSUInteger = msg0(scaler.id(), sel!("outputTextureUsage"));
            Some(Self {
                scaler,
                output_usage,
                input,
            })
        }
    }

    /// The usage the output texture has to be created with.
    pub(crate) fn output_usage(&self) -> NSUInteger {
        self.output_usage
    }

    /// Scale `color` into `output` on `cmd` (an `id<MTLCommandBuffer>`).
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub(crate) fn encode(&self, cmd: Id, color: Id, output: Id) {
        if cmd == NIL || color == NIL || output == NIL {
            return;
        }
        unsafe {
            let s = self.scaler.id();
            let _: () = msg1(s, sel!("setColorTexture:"), color);
            let _: () = msg1(s, sel!("setOutputTexture:"), output);
            let _: () = msg1(s, sel!("setInputContentWidth:"), self.input.0 as NSUInteger);
            let _: () = msg1(
                s,
                sel!("setInputContentHeight:"),
                self.input.1 as NSUInteger,
            );
            let _: () = msg1(s, sel!("encodeToCommandBuffer:"), cmd);
        }
    }
}

/// An `id<MTLFXTemporalScaler>`: jittered frames, their depth and motion,
/// rebuilt into a history at the output size.
pub(crate) struct TemporalScaler {
    scaler: Owned,
    output_usage: NSUInteger,
    input: (u32, u32),
}

impl TemporalScaler {
    /// A scaler from `input` to `output` pixels: colour in `format`, depth
    /// `Depth32Float`, motion `RG16Float` in pixels. `None` where MetalFX is
    /// missing or refuses.
    pub(crate) fn new(
        device: Id,
        input: (u32, u32),
        output: (u32, u32),
        format: NSUInteger,
        depth_format: NSUInteger,
        motion_format: NSUInteger,
    ) -> Option<Self> {
        let _pool = AutoreleasePool::new();
        unsafe {
            let cls = class!("MTLFXTemporalScalerDescriptor");
            if cls.is_null() {
                return None;
            }
            let supported: Bool = msg1(cls, sel!("supportsDevice:"), device);
            if supported == 0 {
                return None;
            }
            let desc = Owned::from_retained(alloc_init(cls))?;
            let d = desc.id();
            let _: () = msg1(d, sel!("setInputWidth:"), input.0 as NSUInteger);
            let _: () = msg1(d, sel!("setInputHeight:"), input.1 as NSUInteger);
            let _: () = msg1(d, sel!("setOutputWidth:"), output.0 as NSUInteger);
            let _: () = msg1(d, sel!("setOutputHeight:"), output.1 as NSUInteger);
            let _: () = msg1(d, sel!("setColorTextureFormat:"), format);
            let _: () = msg1(d, sel!("setOutputTextureFormat:"), format);
            let _: () = msg1(d, sel!("setDepthTextureFormat:"), depth_format);
            let _: () = msg1(d, sel!("setMotionTextureFormat:"), motion_format);
            let scaler: Id = msg1(d, sel!("newTemporalScalerWithDevice:"), device);
            let scaler = Owned::from_retained(scaler)?;
            let output_usage: NSUInteger = msg0(scaler.id(), sel!("outputTextureUsage"));
            Some(Self {
                scaler,
                output_usage,
                input,
            })
        }
    }

    pub(crate) fn output_usage(&self) -> NSUInteger {
        self.output_usage
    }

    /// Fold `color` (drawn with the projection offset by `jitter` pixels,
    /// `+x` right and `+y` down) into the history and write `output`.
    /// `motion` holds pixels from each pixel now to where it was; `reset`
    /// drops the history (the first frame, a cut).
    #[allow(clippy::not_unsafe_ptr_arg_deref, clippy::too_many_arguments)]
    pub(crate) fn encode(
        &self,
        cmd: Id,
        color: Id,
        depth: Id,
        motion: Id,
        output: Id,
        jitter: (f32, f32),
        motion_scale: f32,
        reset: bool,
    ) {
        if [cmd, color, depth, motion, output].contains(&NIL) {
            return;
        }
        unsafe {
            let s = self.scaler.id();
            let _: () = msg1(s, sel!("setColorTexture:"), color);
            let _: () = msg1(s, sel!("setDepthTexture:"), depth);
            let _: () = msg1(s, sel!("setMotionTexture:"), motion);
            let _: () = msg1(s, sel!("setOutputTexture:"), output);
            let _: () = msg1(s, sel!("setInputContentWidth:"), self.input.0 as NSUInteger);
            let _: () = msg1(
                s,
                sel!("setInputContentHeight:"),
                self.input.1 as NSUInteger,
            );
            let _: () = msg1(s, sel!("setJitterOffsetX:"), jitter.0);
            let _: () = msg1(s, sel!("setJitterOffsetY:"), jitter.1);
            let _: () = msg1(s, sel!("setMotionVectorScaleX:"), motion_scale);
            let _: () = msg1(s, sel!("setMotionVectorScaleY:"), motion_scale);
            let _: () = msg1(s, sel!("setDepthReversed:"), 0 as Bool);
            let _: () = msg1(
                s,
                sel!("setReset:"),
                if reset { 1 as Bool } else { 0 as Bool },
            );
            let _: () = msg1(s, sel!("encodeToCommandBuffer:"), cmd);
        }
    }
}

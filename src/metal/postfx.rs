//! GPU bloom, supersample downsample, and bilinear upscale for Metal.
//!
//! Metal counterparts of [`crate::renderer::bloom::Bloom`] and
//! [`crate::renderer::downsample::Downsampler`]. Compose them with
//! [`PostFxChain`] on a finished colour target before readback.

use super::device::{wait_until_completed, MetalDevice, MetalError};
use super::enums::*;
use super::objc::{msg0, msg2, msg3, sel, AutoreleasePool, Id, Owned};
pub(crate) use super::pass::{
    encode_fullscreen, fullscreen_pipeline_blend, fullscreen_pipeline_with, render_pass_descriptor,
};
use super::resources::new_texture_2d;

const BLOOM_SHRINK: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BloomParams {
    threshold: f32,
    radius: f32,
    dx: f32,
    dy: f32,
    /// Off: an sRGB source reads decoded (see `BLOOM` in
    /// `renderer/bloom.rs`, the shared source).
    decode: f32,
    pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DownsampleParams {
    factor: u32,
    srgb: u32,
    /// 0 = box, 1 = Mitchell. Matches
    /// [`DownsampleFilter`](crate::renderer::DownsampleFilter) on the wgpu path.
    filter: u32,
    _pad0: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct TonemapParams {
    exposure: f32,
    white: f32,
    _pad0: f32,
    _pad1: f32,
}

/// A Metal texture's width and height.
fn current_size(tex: Id) -> (u32, u32) {
    unsafe {
        let w: NSUInteger = msg0(tex, sel!("width"));
        let h: NSUInteger = msg0(tex, sel!("height"));
        (w as u32, h as u32)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FilmParams {
    vignette: f32,
    grain: f32,
    seed: f32,
    _pad0: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SsaoParams {
    near_z: f32,
    far_z: f32,
    radius: f32,
    strength: f32,
    tan_half_fov: f32,
    aspect: f32,
    _pad0: f32,
    _pad1: f32,
}

/// Camera shape SSAO needs to reconstruct view space, plus its two dials.
/// `near`/`far` MUST match the camera the depth was drawn with — the
/// linearisation is wrong otherwise, and wrong quietly.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SsaoSettings {
    pub strength: f32,
    /// World units, so it tracks scene scale rather than resolution.
    pub radius: f32,
    pub near: f32,
    pub far: f32,
    pub tan_half_fov: f32,
    pub aspect: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct UpscaleParams {
    src_size: [f32; 2],
    dst_size: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
/// Must stay every-member-four-byte-aligned; see the note on the Metal side.
struct CompositeParams {
    strength: f32,
    bloom_w: f32,
    bloom_h: f32,
    /// Match fly `ref_look` chroma punch (1 = identity).
    chroma_sat: f32,
    chroma_lift: f32,
}

// The shader's view of this struct is five consecutive floats. If a member is
// ever added that Metal would align more strictly — a `float2`, a `float4`, a
// matrix — this stops matching and the failure is silent, so it is worth the
// one line to notice.
const _: () = assert!(std::mem::size_of::<CompositeParams>() == 20);

/// Depth-only ambient occlusion as a fullscreen pass: colour in, colour times
/// occlusion out, at the source resolution.
///
/// Full resolution rather than the half-res the wgpu pass uses. That pass runs
/// on surfaces metres across, where AO is genuinely low-frequency; here the
/// occluders are neurites a pixel or two wide, and halving the resolution
/// throws away the very contacts the effect exists to show.
pub struct MetalSsao {
    texture: Owned,
    /// the occluded fraction at half resolution (`fs_ssao_occ`)
    occ: Owned,
    params: Owned,
    width: u32,
    height: u32,
    settings: SsaoSettings,
}

impl MetalSsao {
    pub fn new(
        device: &MetalDevice,
        width: u32,
        height: u32,
        color_format: NSUInteger,
        settings: SsaoSettings,
    ) -> Result<Self, MetalError> {
        let texture = new_texture_2d(
            device,
            width,
            height,
            color_format,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
            storage_mode::PRIVATE,
            1,
            1,
        )?;
        let occ = new_texture_2d(
            device,
            width.div_ceil(2).max(1),
            height.div_ceil(2).max(1),
            pixel_format::R16_FLOAT,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
            storage_mode::PRIVATE,
            1,
            1,
        )?;
        Ok(Self {
            texture,
            occ,
            params: param_buffer(
                device,
                SsaoParams {
                    near_z: settings.near,
                    far_z: settings.far,
                    radius: settings.radius,
                    strength: settings.strength,
                    tan_half_fov: settings.tan_half_fov,
                    aspect: settings.aspect,
                    _pad0: 0.0,
                    _pad1: 0.0,
                },
            )?,
            width,
            height,
            settings,
        })
    }

    pub fn texture(&self) -> Id {
        self.texture.id()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn settings(&self) -> SsaoSettings {
        self.settings
    }

    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn encode(
        &self,
        pipelines: &PostFxPipelines,
        cmd: Id,
        src: Id,
        depth: Id,
        color_format: NSUInteger,
    ) -> Result<(), MetalError> {
        let (Some(pipeline), Some(occ_pipeline)) = (
            pipelines.ssao_for(color_format),
            pipelines.ssao_occ.as_ref().map(|p| p.id()),
        ) else {
            return Ok(());
        };
        // the occluded fraction, at half resolution
        encode_fullscreen(
            cmd,
            occ_pipeline,
            self.occ.id(),
            pixel_format::R16_FLOAT,
            |enc| unsafe {
                let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), depth, 1usize);
                let _: () = msg3(
                    enc,
                    sel!("setFragmentBuffer:offset:atIndex:"),
                    self.params.id(),
                    0usize,
                    0usize,
                );
            },
        )?;
        // then averaged and applied to the frame
        encode_fullscreen(
            cmd,
            pipeline,
            self.texture.id(),
            color_format,
            |enc| unsafe {
                let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), src, 0usize);
                let _: () = msg2(
                    enc,
                    sel!("setFragmentTexture:atIndex:"),
                    self.occ.id(),
                    2usize,
                );
                let _: () = msg3(
                    enc,
                    sel!("setFragmentBuffer:offset:atIndex:"),
                    self.params.id(),
                    0usize,
                    0usize,
                );
            },
        )
    }
}

/// Cached post-processing pipeline states for a device.
pub struct PostFxPipelines {
    bloom_threshold: Owned,
    bloom_blur: Owned,
    downsample: Owned,
    upscale: Owned,
    /// Camera motion from depth, for MetalFX's temporal scaler.
    #[cfg(feature = "metalfx")]
    motion: Owned,
    composite: Owned,
    /// HDR variants. An HDR chain keeps every intermediate in float, so the
    /// passes that write those intermediates need pipelines declared against
    /// the float format — a pipeline's colour format has to match the
    /// attachment it renders into.
    downsample_hdr: Owned,
    composite_hdr: Owned,
    ssao_hdr: Option<Owned>,
    /// Float in, sRGB out. The step that turns an HDR chain into a picture.
    tonemap: Owned,
    film: Owned,
    /// Optional, unlike its five neighbours: the chain is built with
    /// `PostFxChain::new(..).ok()`, so a pipeline that fails to build takes
    /// every other pass down with it. AO is the one pass here that is a
    /// nice-to-have, and `depth2d` is the one feature that might not build, so
    /// it degrades to "no AO" rather than "no post-processing".
    ssao: Option<Owned>,
    /// the occlusion pass before it, into a half-resolution R16 float
    ssao_occ: Option<Owned>,
}

/// True for the float format the HDR chain uses.
fn is_hdr(format: NSUInteger) -> bool {
    format == pixel_format::RGBA16_FLOAT
}

impl PostFxPipelines {
    fn downsample_for(&self, format: NSUInteger) -> Id {
        if is_hdr(format) {
            self.downsample_hdr.id()
        } else {
            self.downsample.id()
        }
    }

    fn composite_for(&self, format: NSUInteger) -> Id {
        if is_hdr(format) {
            self.composite_hdr.id()
        } else {
            self.composite.id()
        }
    }

    fn ssao_for(&self, format: NSUInteger) -> Option<Id> {
        if is_hdr(format) {
            self.ssao_hdr.as_ref().map(|p| p.id())
        } else {
            self.ssao.as_ref().map(|p| p.id())
        }
    }

    pub fn new(device: &MetalDevice) -> Result<Self, MetalError> {
        Ok(Self {
            // Bloom chain stays in linear float16 (matches wgpu headless bloom).
            // Bloom's two passes are generated, with the WebGL2 path's WGSL,
            // from one `passes!` source (`BLOOM` in `renderer/bloom.rs`).
            bloom_threshold: fullscreen_pipeline_with(
                device,
                "bloom_vs",
                "bloom_fs_threshold",
                pixel_format::RGBA16_FLOAT,
            )?,
            bloom_blur: fullscreen_pipeline_with(
                device,
                "bloom_vs",
                "bloom_fs_blur",
                pixel_format::RGBA16_FLOAT,
            )?,
            downsample: fullscreen_pipeline(
                device,
                "fs_downsample",
                pixel_format::RGBA8_UNORM_SRGB,
            )?,
            upscale: fullscreen_pipeline(device, "fs_upscale", pixel_format::RGBA8_UNORM_SRGB)?,
            #[cfg(feature = "metalfx")]
            motion: fullscreen_pipeline(device, "fs_camera_motion", pixel_format::RG16_FLOAT)?,
            composite: fullscreen_pipeline(
                device,
                "fs_bloom_composite",
                pixel_format::RGBA8_UNORM_SRGB,
            )?,
            ssao: match fullscreen_pipeline(device, "fs_ssao", pixel_format::RGBA8_UNORM_SRGB) {
                Ok(p) => Some(p),
                Err(e) => {
                    log::warn!("SSAO pipeline unavailable, continuing without it: {e}");
                    None
                }
            },
            downsample_hdr: fullscreen_pipeline(
                device,
                "fs_downsample",
                pixel_format::RGBA16_FLOAT,
            )?,
            composite_hdr: fullscreen_pipeline(
                device,
                "fs_bloom_composite",
                pixel_format::RGBA16_FLOAT,
            )?,
            ssao_hdr: fullscreen_pipeline(device, "fs_ssao", pixel_format::RGBA16_FLOAT).ok(),
            ssao_occ: fullscreen_pipeline(device, "fs_ssao_occ", pixel_format::R16_FLOAT).ok(),
            tonemap: fullscreen_pipeline(device, "fs_tonemap", pixel_format::RGBA8_UNORM_SRGB)?,
            film: fullscreen_pipeline(device, "fs_film", pixel_format::RGBA8_UNORM_SRGB)?,
        })
    }
}

/// Threshold + quarter-res blur, matching the wgpu headless bloom.
pub struct MetalBloom {
    tex_a: Owned,
    tex_b: Owned,
    bw: u32,
    bh: u32,
    src_size: (u32, u32),
    threshold_buf: Owned,
    blur_h_buf: Owned,
    blur_v_buf: Owned,
}

impl MetalBloom {
    pub fn new(
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        threshold: f32,
        radius: f32,
    ) -> Result<Self, MetalError> {
        let (bw, bh) = ((src_w / BLOOM_SHRINK).max(1), (src_h / BLOOM_SHRINK).max(1));
        let tex_a = new_texture_2d(
            device,
            bw,
            bh,
            pixel_format::RGBA16_FLOAT,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
            storage_mode::PRIVATE,
            1,
            1,
        )?;
        let tex_b = new_texture_2d(
            device,
            bw,
            bh,
            pixel_format::RGBA16_FLOAT,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
            storage_mode::PRIVATE,
            1,
            1,
        )?;
        Ok(Self {
            tex_a,
            tex_b,
            bw,
            bh,
            src_size: (src_w, src_h),
            threshold_buf: param_buffer(
                device,
                BloomParams {
                    threshold,
                    radius,
                    dx: 0.0,
                    dy: 0.0,
                    decode: 0.0,
                    pad: [0.0; 3],
                },
            )?,
            blur_h_buf: param_buffer(
                device,
                BloomParams {
                    threshold,
                    radius,
                    dx: 1.0,
                    dy: 0.0,
                    decode: 0.0,
                    pad: [0.0; 3],
                },
            )?,
            blur_v_buf: param_buffer(
                device,
                BloomParams {
                    threshold,
                    radius,
                    dx: 0.0,
                    dy: 1.0,
                    decode: 0.0,
                    pad: [0.0; 3],
                },
            )?,
        })
    }

    pub fn src_size(&self) -> (u32, u32) {
        self.src_size
    }

    pub fn texture(&self) -> Id {
        self.tex_a.id()
    }

    pub fn encode(
        &self,
        pipelines: &PostFxPipelines,
        cmd: Id,
        src: Id,
        _color_format: NSUInteger,
    ) -> Result<(), MetalError> {
        let bloom_fmt = pixel_format::RGBA16_FLOAT;
        let pass = |dst: Id, pipeline: Id, input: Id, params: &Owned| -> Result<(), MetalError> {
            encode_fullscreen(cmd, pipeline, dst, bloom_fmt, |enc| unsafe {
                let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), input, 0usize);
                let _: () = msg3(
                    enc,
                    sel!("setFragmentBuffer:offset:atIndex:"),
                    params.id(),
                    0usize,
                    0usize,
                );
            })
        };
        pass(
            self.tex_a.id(),
            pipelines.bloom_threshold.id(),
            src,
            &self.threshold_buf,
        )?;
        pass(
            self.tex_b.id(),
            pipelines.bloom_blur.id(),
            self.tex_a.id(),
            &self.blur_h_buf,
        )?;
        pass(
            self.tex_a.id(),
            pipelines.bloom_blur.id(),
            self.tex_b.id(),
            &self.blur_v_buf,
        )
    }
}

/// Resolve a supersampled render target down by `factor`, in linear light when
/// `srgb`.
///
/// Mirrors [`crate::renderer::downsample`], including its default filter: the
/// plain block average leaves a staircase on shallow edges that no amount of
/// extra supersampling removes, so the default reaches wider. See that module
/// for the measurements.
pub struct MetalDownsampler {
    texture: Owned,
    factor: u32,
    width: u32,
    height: u32,
    params: Owned,
}

impl MetalDownsampler {
    /// [`with_filter`](Self::with_filter) with the default filter, which
    /// matches the wgpu path's [`DownsampleFilter::Mitchell`](crate::renderer::DownsampleFilter::Mitchell).
    pub fn new(
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        factor: u32,
        color_format: NSUInteger,
    ) -> Result<Self, MetalError> {
        Self::with_filter(
            device,
            src_w,
            src_h,
            factor,
            color_format,
            crate::renderer::DownsampleFilter::default(),
        )
    }

    /// As [`new`](Self::new), with the reconstruction filter spelled out. Only
    /// [`Box`](crate::renderer::DownsampleFilter::Box) and the wider default are
    /// distinguished here; the intermediate filters fall in with the default.
    pub fn with_filter(
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        factor: u32,
        color_format: NSUInteger,
        filter: crate::renderer::DownsampleFilter,
    ) -> Result<Self, MetalError> {
        if factor < 2 || !src_w.is_multiple_of(factor) || !src_h.is_multiple_of(factor) {
            return Err(MetalError::Unsupported(format!(
                "downsample factor {factor} invalid for {src_w}x{src_h}"
            )));
        }
        let (width, height) = (src_w / factor, src_h / factor);
        let srgb = u32::from(pixel_format::is_srgb(color_format));
        let texture = new_texture_2d(
            device,
            width,
            height,
            color_format,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
            storage_mode::PRIVATE,
            1,
            1,
        )?;
        Ok(Self {
            texture,
            factor,
            width,
            height,
            params: param_buffer(
                device,
                DownsampleParams {
                    factor,
                    srgb,
                    filter: u32::from(filter != crate::renderer::DownsampleFilter::Box),
                    _pad0: 0,
                },
            )?,
        })
    }

    pub fn texture(&self) -> Id {
        self.texture.id()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn factor(&self) -> u32 {
        self.factor
    }

    // `Id` is `*mut Object`, so clippy asks for `unsafe fn`. Every `Id` in this
    // module comes from the Metal runtime and is only ever handed back to it;
    // making the encoders unsafe would put the keyword on the whole backend
    // without making any caller check anything it is not already checking.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn encode(
        &self,
        pipelines: &PostFxPipelines,
        cmd: Id,
        src: Id,
        color_format: NSUInteger,
    ) -> Result<(), MetalError> {
        encode_fullscreen(
            cmd,
            pipelines.downsample_for(color_format),
            self.texture.id(),
            color_format,
            |enc| unsafe {
                let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), src, 0usize);
                let _: () = msg3(
                    enc,
                    sel!("setFragmentBuffer:offset:atIndex:"),
                    self.params.id(),
                    0usize,
                    0usize,
                );
            },
        )
    }
}

/// How a frame drawn below its output size is scaled up
/// ([`MetalHeadlessConfig::render_scale`](super::MetalHeadlessConfig)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MetalUpscale {
    /// A bilinear stretch.
    #[default]
    Bilinear,
    /// Apple's `MTLFXSpatialScaler` (the `metalfx` feature), which rebuilds
    /// edges and detail from the frame. Where MetalFX refuses the device or
    /// the format, the bilinear stretch, with a note on stderr.
    #[cfg(feature = "metalfx")]
    MetalFx,
    /// Apple's `MTLFXTemporalScaler`: each frame drawn a different sub-pixel
    /// off, rebuilt with its depth and the camera's motion into a history at
    /// the output size — detail a single frame never drew. Motion comes from
    /// depth, so it is the camera's alone: for scenes where only the camera
    /// moves. Needs MSAA off and no supersampling; otherwise, or where
    /// MetalFX refuses, the spatial scaler.
    #[cfg(feature = "metalfx")]
    MetalFxTemporal,
}

/// What [`MetalUpscale::MetalFxTemporal`] needs from the frame, set by the
/// renderer before the post chain is encoded.
#[cfg(feature = "metalfx")]
#[derive(Clone, Copy)]
pub(crate) struct TemporalFrame {
    pub depth: Id,
    /// The projection's offset this frame, in render pixels (`+y` down).
    pub jitter: (f32, f32),
    /// This frame's unjittered view-projection, inverted.
    pub inv_vp: [f32; 16],
    /// Last frame's unjittered view-projection.
    pub prev_vp: [f32; 16],
    pub reset: bool,
    /// MetalFX's motion vector scale (the motion texture is in pixels).
    pub motion_scale: f32,
}

#[cfg(feature = "metalfx")]
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MotionParams {
    inv_vp: [f32; 16],
    prev_vp: [f32; 16],
    size: [f32; 2],
    _pad: [f32; 2],
}

/// Upscale from a smaller texture to a larger render target: bilinear, or
/// MetalFX's spatial scaler.
pub struct MetalUpscaler {
    texture: Owned,
    pub(crate) src_size: (u32, u32),
    pub(crate) dst_size: (u32, u32),
    params: Owned,
    pub(crate) mode: MetalUpscale,
    /// The MetalFX scaler, when `mode` asks for it and MetalFX took it.
    #[cfg(feature = "metalfx")]
    fx: Option<super::metalfx::SpatialScaler>,
    /// The temporal scaler and the motion texture it reads.
    #[cfg(feature = "metalfx")]
    fx_temporal: Option<(super::metalfx::TemporalScaler, Owned, Owned)>,
}

impl MetalUpscaler {
    pub fn new(
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        color_format: NSUInteger,
    ) -> Result<Self, MetalError> {
        Self::with_mode(
            device,
            src_w,
            src_h,
            dst_w,
            dst_h,
            color_format,
            MetalUpscale::Bilinear,
        )
    }

    /// [`new`](Self::new) with the scaler chosen.
    pub fn with_mode(
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        color_format: NSUInteger,
        mode: MetalUpscale,
    ) -> Result<Self, MetalError> {
        if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
            return Err(MetalError::Unsupported(
                "upscale sizes must be non-zero".into(),
            ));
        }
        #[cfg(feature = "metalfx")]
        let fx_temporal = match mode {
            MetalUpscale::MetalFxTemporal => super::metalfx::TemporalScaler::new(
                device.device_id(),
                (src_w, src_h),
                (dst_w, dst_h),
                color_format,
                pixel_format::DEPTH32_FLOAT,
                pixel_format::RG16_FLOAT,
            )
            .and_then(|t| {
                let motion = new_texture_2d(
                    device,
                    src_w,
                    src_h,
                    pixel_format::RG16_FLOAT,
                    texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
                    storage_mode::PRIVATE,
                    1,
                    1,
                )
                .ok()?;
                let params =
                    param_buffer(device, <MotionParams as bytemuck::Zeroable>::zeroed()).ok()?;
                Some((t, motion, params))
            }),
            _ => None,
        };
        #[cfg(feature = "metalfx")]
        let fx = match mode {
            MetalUpscale::MetalFx | MetalUpscale::MetalFxTemporal if fx_temporal.is_none() => {
                let fx = super::metalfx::SpatialScaler::new(
                    device.device_id(),
                    (src_w, src_h),
                    (dst_w, dst_h),
                    color_format,
                );
                if fx.is_none() {
                    static SAID: std::sync::Once = std::sync::Once::new();
                    SAID.call_once(|| {
                        eprintln!(
                            "threers: MetalFX declined this device or format; upscaling bilinearly"
                        );
                    });
                }
                fx
            }
            _ => None,
        };
        #[cfg(feature = "metalfx")]
        let fx_usage = fx.as_ref().map_or(0, |f| f.output_usage())
            | fx_temporal.as_ref().map_or(0, |(t, _, _)| t.output_usage());
        #[cfg(not(feature = "metalfx"))]
        let fx_usage = 0;
        let texture = new_texture_2d(
            device,
            dst_w,
            dst_h,
            color_format,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ | fx_usage,
            storage_mode::PRIVATE,
            1,
            1,
        )?;
        Ok(Self {
            texture,
            src_size: (src_w, src_h),
            dst_size: (dst_w, dst_h),
            params: param_buffer(
                device,
                UpscaleParams {
                    src_size: [src_w as f32, src_h as f32],
                    dst_size: [dst_w as f32, dst_h as f32],
                },
            )?,
            mode,
            #[cfg(feature = "metalfx")]
            fx,
            #[cfg(feature = "metalfx")]
            fx_temporal,
        })
    }

    /// Whether frames go through MetalFX (asked for, and accepted).
    pub fn is_metalfx(&self) -> bool {
        #[cfg(feature = "metalfx")]
        {
            self.fx.is_some() || self.fx_temporal.is_some()
        }
        #[cfg(not(feature = "metalfx"))]
        {
            false
        }
    }

    pub fn texture(&self) -> Id {
        self.texture.id()
    }

    pub fn dst_size(&self) -> (u32, u32) {
        self.dst_size
    }

    // `Id` is `*mut Object`, so clippy asks for `unsafe fn`. Every `Id` in this
    // module comes from the Metal runtime and is only ever handed back to it;
    // making the encoders unsafe would put the keyword on the whole backend
    // without making any caller check anything it is not already checking.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub fn encode(
        &self,
        pipelines: &PostFxPipelines,
        cmd: Id,
        src: Id,
        color_format: NSUInteger,
    ) -> Result<(), MetalError> {
        self.encode_frame(pipelines, cmd, src, color_format, None)
    }

    /// [`encode`](Self::encode), with what the temporal scaler needs from
    /// this frame; without it, or without the temporal scaler, the spatial
    /// or bilinear path.
    #[allow(clippy::not_unsafe_ptr_arg_deref)]
    pub(crate) fn encode_frame(
        &self,
        pipelines: &PostFxPipelines,
        cmd: Id,
        src: Id,
        color_format: NSUInteger,
        #[cfg(feature = "metalfx")] frame: Option<TemporalFrame>,
        #[cfg(not(feature = "metalfx"))] frame: Option<()>,
    ) -> Result<(), MetalError> {
        #[cfg(not(feature = "metalfx"))]
        let _ = frame;
        #[cfg(feature = "metalfx")]
        if let (Some((scaler, motion, params)), Some(f)) = (&self.fx_temporal, frame) {
            let value = MotionParams {
                inv_vp: f.inv_vp,
                prev_vp: f.prev_vp,
                size: [self.src_size.0 as f32, self.src_size.1 as f32],
                _pad: [0.0; 2],
            };
            // A shared buffer of `MotionParams`' size, this upscaler's own; the
            // frame before has been waited on (headless readback) before the
            // next frame writes it.
            unsafe {
                let ptr: *mut std::ffi::c_void = msg0(params.id(), sel!("contents"));
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(
                        bytemuck::bytes_of(&value).as_ptr(),
                        ptr as *mut u8,
                        std::mem::size_of::<MotionParams>(),
                    );
                }
            }
            encode_fullscreen(
                cmd,
                pipelines.motion.id(),
                motion.id(),
                pixel_format::RG16_FLOAT,
                |enc| unsafe {
                    let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), f.depth, 1usize);
                    let _: () = msg3(
                        enc,
                        sel!("setFragmentBuffer:offset:atIndex:"),
                        params.id(),
                        0usize,
                        0usize,
                    );
                },
            )?;
            scaler.encode(
                cmd,
                src,
                f.depth,
                motion.id(),
                self.texture.id(),
                f.jitter,
                f.motion_scale,
                f.reset,
            );
            return Ok(());
        }
        #[cfg(feature = "metalfx")]
        if let Some(fx) = &self.fx {
            fx.encode(cmd, src, self.texture.id());
            return Ok(());
        }
        encode_fullscreen(
            cmd,
            pipelines.upscale.id(),
            self.texture.id(),
            color_format,
            |enc| unsafe {
                let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), src, 0usize);
                let _: () = msg3(
                    enc,
                    sel!("setFragmentBuffer:offset:atIndex:"),
                    self.params.id(),
                    0usize,
                    0usize,
                );
            },
        )
    }
}

/// Owns postfx resources and encodes bloom / downsample / upscale passes.
pub struct PostFxChain {
    pipelines: PostFxPipelines,
    bloom: Option<MetalBloom>,
    downsample: Option<MetalDownsampler>,
    upscale: Option<MetalUpscaler>,
    /// This frame's inputs for the temporal scaler, set by the renderer.
    #[cfg(feature = "metalfx")]
    temporal_frame: Option<TemporalFrame>,
    ssao: Option<MetalSsao>,
    scratch: Option<Owned>,
    /// LDR destination for the tone map, and its parameters.
    tonemapped: Option<Owned>,
    tonemap_params: Option<Owned>,
    exposure: f32,
    white: f32,
    composite_params: Option<Owned>,
    bloom_strength: f32,
    chroma_sat: f32,
    chroma_lift: f32,
    /// Set by [`set_tonemap`](Self::set_tonemap); see there for why the pass
    /// cannot simply key off the target being float.
    tonemap_requested: bool,
    /// Destination for the film grade, and its parameters.
    filmed: Option<Owned>,
    film_params: Option<Owned>,
    vignette: f32,
    grain: f32,
    grain_seed: f32,
}

impl PostFxChain {
    pub fn new(device: &MetalDevice) -> Result<Self, MetalError> {
        Ok(Self {
            pipelines: PostFxPipelines::new(device)?,
            bloom: None,
            downsample: None,
            upscale: None,
            #[cfg(feature = "metalfx")]
            temporal_frame: None,
            ssao: None,
            scratch: None,
            tonemapped: None,
            tonemap_params: None,
            exposure: 1.0,
            white: 0.0,
            composite_params: None,
            bloom_strength: 0.0,
            chroma_sat: 1.0,
            chroma_lift: 0.0,
            tonemap_requested: false,
            filmed: None,
            film_params: None,
            vignette: 0.0,
            grain: 0.0,
            grain_seed: 0.0,
        })
    }

    /// Drop cached pass resources after a resize or bloom-parameter change.
    pub fn invalidate(&mut self) {
        self.bloom = None;
        self.downsample = None;
        self.upscale = None;
        self.ssao = None;
        self.scratch = None;
        self.tonemapped = None;
        self.composite_params = None;
    }

    /// Configure bloom. Rebuilds GPU resources when size or parameters change.
    pub fn set_bloom(
        &mut self,
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        strength: f32,
        threshold: f32,
        radius: f32,
    ) -> Result<(), MetalError> {
        if strength <= 0.0 {
            self.bloom = None;
            self.bloom_strength = 0.0;
            return Ok(());
        }
        let rebuild = self
            .bloom
            .as_ref()
            .map(|b| b.src_size() != (src_w, src_h))
            .unwrap_or(true);
        if rebuild {
            self.bloom = Some(MetalBloom::new(device, src_w, src_h, threshold, radius)?);
        }
        self.bloom_strength = strength;
        Ok(())
    }

    /// GPU chroma punch applied in the bloom composite (1/0 = identity).
    pub fn set_chroma(&mut self, sat_scale: f32, lift: f32) {
        self.chroma_sat = sat_scale.max(0.0);
        self.chroma_lift = lift.max(0.0);
    }

    pub fn ensure_downsample(
        &mut self,
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        factor: u32,
        format: NSUInteger,
    ) -> Result<(), MetalError> {
        if factor < 2 {
            self.downsample = None;
            return Ok(());
        }
        let rebuild = self
            .downsample
            .as_ref()
            .map(|d| d.factor() != factor || d.size() != (src_w / factor, src_h / factor))
            .unwrap_or(true);
        if rebuild {
            self.downsample = Some(MetalDownsampler::new(device, src_w, src_h, factor, format)?);
        }
        Ok(())
    }

    /// Exposure applied before the filmic curve, and the luminance that maps to
    /// white (0 = use the curve's own shoulder).
    /// Set the tone curve's exposure and white point.
    ///
    /// Calling this at all turns the pass on. It used to run only when the
    /// render target was a float format — the case it is *required* for, since
    /// an 8-bit readback of float pixels is garbage without it — and the effect
    /// was that on an ordinary 8-bit target `set_tonemap` did nothing at all,
    /// silently: three different exposures produced byte-identical frames. A
    /// grade that quietly does nothing is worse than one that is wrong, because
    /// the number the caller passed says otherwise.
    ///
    /// On an 8-bit target the pass is still well defined. An sRGB-formatted
    /// texture decodes on sample and re-encodes on write, so the curve is
    /// applied in linear light either way. It is lossier than grading in float,
    /// the input having already been quantised — but that is the caller's
    /// trade to make, not this function's to make on their behalf and without
    /// saying so.
    pub fn set_tonemap(&mut self, exposure: f32, white: f32) {
        if (self.exposure, self.white) != (exposure, white) {
            self.exposure = exposure;
            self.white = white;
            self.tonemap_params = None;
        }
        self.tonemap_requested = true;
    }

    /// Whether a caller has asked for a tone curve.
    fn grading(&self) -> bool {
        self.tonemap_requested
    }

    /// Vignette and grain, both 0 to disable. Matches
    /// [`HeadlessRenderer::set_film_grade`](crate::HeadlessRenderer::set_film_grade).
    pub fn set_film_grade(&mut self, vignette: f32, grain: f32) {
        if (self.vignette, self.grain) != (vignette, grain) {
            self.vignette = vignette.max(0.0);
            self.grain = grain.max(0.0);
            self.film_params = None;
        }
    }

    /// Advance the grain's seed, so it moves between frames. Static grain is
    /// dirt on the lens.
    pub fn set_grain_seed(&mut self, seed: f32) {
        if self.grain_seed != seed {
            self.grain_seed = seed;
            self.film_params = None;
        }
    }

    fn filming(&self) -> bool {
        self.vignette > 0.0 || self.grain > 0.0
    }

    /// Configure SSAO, or clear it when `settings` is `None`. Rebuilds only
    /// when the size or a parameter actually changed — a turntable that keeps
    /// the same near/far reuses the buffer for the whole clip.
    pub fn ensure_ssao(
        &mut self,
        device: &MetalDevice,
        width: u32,
        height: u32,
        format: NSUInteger,
        settings: Option<SsaoSettings>,
    ) -> Result<(), MetalError> {
        let Some(settings) = settings
            .filter(|s| s.strength > 0.0)
            .filter(|_| self.pipelines.ssao.is_some() || self.pipelines.ssao_hdr.is_some())
        else {
            self.ssao = None;
            return Ok(());
        };
        let rebuild = self
            .ssao
            .as_ref()
            .map(|a| a.size() != (width, height) || a.settings() != settings)
            .unwrap_or(true);
        if rebuild {
            self.ssao = Some(MetalSsao::new(device, width, height, format, settings)?);
        }
        Ok(())
    }

    pub fn ensure_upscale(
        &mut self,
        device: &MetalDevice,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
        format: NSUInteger,
        mode: MetalUpscale,
    ) -> Result<(), MetalError> {
        if (src_w, src_h) == (dst_w, dst_h) {
            self.upscale = None;
            return Ok(());
        }
        let rebuild = self
            .upscale
            .as_ref()
            .map(|u| u.src_size != (src_w, src_h) || u.dst_size != (dst_w, dst_h) || u.mode != mode)
            .unwrap_or(true);
        if rebuild {
            self.upscale = Some(MetalUpscaler::with_mode(
                device, src_w, src_h, dst_w, dst_h, format, mode,
            )?);
        }
        Ok(())
    }

    /// The upscale pass, when the chain has one.
    pub fn upscaler(&self) -> Option<&MetalUpscaler> {
        self.upscale.as_ref()
    }

    /// What the temporal scaler needs from the frame about to be encoded.
    #[cfg(feature = "metalfx")]
    pub(crate) fn set_temporal_frame(&mut self, frame: Option<TemporalFrame>) {
        self.temporal_frame = frame;
    }

    /// Encode postfx onto `cmd` without committing. Returns the colour texture
    /// to read back, or `None` if no postfx was needed (`src` is used as-is).
    pub fn encode_on(
        &mut self,
        device: &MetalDevice,
        cmd: Id,
        src: Id,
        depth: Id,
        src_w: u32,
        src_h: u32,
        format: NSUInteger,
    ) -> Result<Option<Id>, MetalError> {
        // An HDR target *always* needs the chain, whatever else is configured:
        // the readback buffer is 8-bit, so without the tone map the float
        // texture would be blitted into it and read as garbage.
        let needs = is_hdr(format)
            || self.grading()
            || self.filming()
            || self.downsample.is_some()
            || self.upscale.is_some()
            || self.ssao.is_some()
            || (self.bloom.is_some() && self.bloom_strength > 0.0);
        if !needs {
            return Ok(None);
        }

        let mut current = src;
        // Tracked because the tone map changes it mid-chain, and a pipeline has
        // to match the attachment it writes.
        let mut cur_format = format;

        // AO first, at full render resolution and before any resolve: it is a
        // lighting term, so everything downstream — bloom especially — should
        // see the darkened image rather than bloom the un-occluded one.
        if let Some(ao) = self.ssao.as_ref()
            && !depth.is_null()
        {
            ao.encode(&self.pipelines, cmd, current, depth, format)?;
            current = ao.texture();
        }

        if let Some(ds) = self.downsample.as_ref() {
            ds.encode(&self.pipelines, cmd, current, format)?;
            current = ds.texture();
        }

        // Bloom before upscale so the blur runs at the cheaper resolution.
        if self.bloom_strength > 0.0 {
            if let Some(bloom) = self.bloom.as_ref() {
                bloom.encode(&self.pipelines, cmd, current, format)?;
            }
            if let Some(bloom) = self.bloom.as_ref() {
                let bloom_tex = bloom.texture();
                let bloom_bw = bloom.bw;
                let bloom_bh = bloom.bh;
                let (w, h) = if let Some(ds) = self.downsample.as_ref() {
                    ds.size()
                } else {
                    (src_w, src_h)
                };
                let rebuild = self
                    .scratch
                    .as_ref()
                    .map(|t| {
                        let tw: NSUInteger = unsafe { msg0(t.id(), sel!("width")) };
                        let th: NSUInteger = unsafe { msg0(t.id(), sel!("height")) };
                        tw as u32 != w || th as u32 != h
                    })
                    .unwrap_or(true);
                if rebuild {
                    self.scratch = Some(new_texture_2d(
                        device,
                        w,
                        h,
                        format,
                        texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
                        storage_mode::PRIVATE,
                        1,
                        1,
                    )?);
                }
                let scratch_id = self.scratch.as_ref().expect("scratch").id();
                self.composite_params = Some(param_buffer(
                    device,
                    CompositeParams {
                        strength: self.bloom_strength,
                        bloom_w: bloom_bw as f32,
                        bloom_h: bloom_bh as f32,
                        chroma_sat: self.chroma_sat,
                        chroma_lift: self.chroma_lift,
                    },
                )?);
                let composite = self.composite_params.as_ref().expect("composite params");
                encode_fullscreen(
                    cmd,
                    self.pipelines.composite_for(format),
                    scratch_id,
                    format,
                    |enc| unsafe {
                        let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), current, 0usize);
                        let _: () =
                            msg2(enc, sel!("setFragmentTexture:atIndex:"), bloom_tex, 1usize);
                        let _: () = msg3(
                            enc,
                            sel!("setFragmentBuffer:offset:atIndex:"),
                            composite.id(),
                            0usize,
                            0usize,
                        );
                    },
                )?;
                current = scratch_id;
            }
        }

        // Tone map last in float, before any LDR resampling: compressing after
        // an upscale would resample values the display can never show.
        if is_hdr(cur_format) || self.grading() {
            let (w, h) = if let Some(ds) = self.downsample.as_ref() {
                ds.size()
            } else {
                (src_w, src_h)
            };
            let rebuild = self
                .tonemapped
                .as_ref()
                .map(|t| unsafe {
                    let tw: NSUInteger = msg0(t.id(), sel!("width"));
                    let th: NSUInteger = msg0(t.id(), sel!("height"));
                    tw as u32 != w || th as u32 != h
                })
                .unwrap_or(true);
            if rebuild {
                self.tonemapped = Some(new_texture_2d(
                    device,
                    w,
                    h,
                    pixel_format::RGBA8_UNORM_SRGB,
                    texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
                    storage_mode::PRIVATE,
                    1,
                    1,
                )?);
            }
            if self.tonemap_params.is_none() {
                self.tonemap_params = Some(param_buffer(
                    device,
                    TonemapParams {
                        exposure: self.exposure,
                        white: self.white,
                        _pad0: 0.0,
                        _pad1: 0.0,
                    },
                )?);
            }
            let dst = self.tonemapped.as_ref().expect("tonemap target").id();
            let params = self.tonemap_params.as_ref().expect("tonemap params").id();
            encode_fullscreen(
                cmd,
                self.pipelines.tonemap.id(),
                dst,
                pixel_format::RGBA8_UNORM_SRGB,
                |enc| unsafe {
                    let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), current, 0usize);
                    let _: () = msg3(
                        enc,
                        sel!("setFragmentBuffer:offset:atIndex:"),
                        params,
                        0usize,
                        0usize,
                    );
                },
            )?;
            current = dst;
            cur_format = pixel_format::RGBA8_UNORM_SRGB;
        }

        // The film grade goes after the tone map and before any upscale, for
        // the reason the tone map goes where it does: grain resampled by an
        // upscale is no longer grain, it is a soft texture that moves.
        if self.filming() {
            let (w, h) = current_size(current);
            let rebuild = self
                .filmed
                .as_ref()
                .map(|t| current_size(t.id()) != (w, h))
                .unwrap_or(true);
            if rebuild {
                self.filmed = Some(new_texture_2d(
                    device,
                    w,
                    h,
                    pixel_format::RGBA8_UNORM_SRGB,
                    texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
                    storage_mode::PRIVATE,
                    1,
                    1,
                )?);
            }
            if self.film_params.is_none() {
                self.film_params = Some(param_buffer(
                    device,
                    FilmParams {
                        vignette: self.vignette,
                        grain: self.grain,
                        seed: self.grain_seed,
                        _pad0: 0.0,
                    },
                )?);
            }
            let dst = self.filmed.as_ref().expect("film target").id();
            let params = self.film_params.as_ref().expect("film params").id();
            encode_fullscreen(
                cmd,
                self.pipelines.film.id(),
                dst,
                pixel_format::RGBA8_UNORM_SRGB,
                |enc| unsafe {
                    let _: () = msg2(enc, sel!("setFragmentTexture:atIndex:"), current, 0usize);
                    let _: () = msg3(
                        enc,
                        sel!("setFragmentBuffer:offset:atIndex:"),
                        params,
                        0usize,
                        0usize,
                    );
                },
            )?;
            current = dst;
            cur_format = pixel_format::RGBA8_UNORM_SRGB;
        }

        if let Some(up) = self.upscale.as_ref() {
            #[cfg(feature = "metalfx")]
            let frame = self.temporal_frame;
            #[cfg(not(feature = "metalfx"))]
            let frame = None;
            up.encode_frame(&self.pipelines, cmd, current, cur_format, frame)?;
            current = up.texture();
        }

        Ok(Some(current))
    }

    /// Encode postfx into a new command buffer and **commit without waiting**.
    ///
    /// The command buffer comes back retained: `[queue commandBuffer]` is
    /// autoreleased into this call's pool, and once the GPU is done with it
    /// nothing else would keep it alive to be waited on.
    pub fn encode_async(
        &mut self,
        device: &MetalDevice,
        src: Id,
        depth: Id,
        src_w: u32,
        src_h: u32,
        format: NSUInteger,
    ) -> Result<Option<(Owned, Id)>, MetalError> {
        let _pool = AutoreleasePool::new();
        let needs = self.downsample.is_some()
            || self.upscale.is_some()
            || self.ssao.is_some()
            || (self.bloom.is_some() && self.bloom_strength > 0.0);
        if !needs {
            return Ok(None);
        }
        let cmd = device.command_buffer();
        if cmd.is_null() {
            return Err(MetalError::NoCommandQueue);
        }
        let tex = self
            .encode_on(device, cmd, src, depth, src_w, src_h, format)?
            .expect("needs was true");
        unsafe {
            let _: () = msg0(cmd, sel!("commit"));
            let cmd = Owned::retain(cmd).ok_or(MetalError::NoCommandQueue)?;
            Ok(Some((cmd, tex)))
        }
    }

    /// Returns the texture to read back after post-processing (`src` if unchanged).
    pub fn encode(
        &mut self,
        device: &MetalDevice,
        src: Id,
        depth: Id,
        src_w: u32,
        src_h: u32,
        format: NSUInteger,
    ) -> Result<Id, MetalError> {
        match self.encode_async(device, src, depth, src_w, src_h, format)? {
            None => Ok(src),
            Some((cmd, tex)) => {
                unsafe { wait_until_completed(cmd.id())? };
                Ok(tex)
            }
        }
    }
}

fn param_buffer<T: Copy + bytemuck::Pod>(
    device: &MetalDevice,
    value: T,
) -> Result<Owned, MetalError> {
    device.new_buffer(bytemuck::bytes_of(&value))
}

fn fullscreen_pipeline(
    device: &MetalDevice,
    fragment: &str,
    color_format: NSUInteger,
) -> Result<Owned, MetalError> {
    fullscreen_pipeline_with(device, "vs_fullscreen", fragment, color_format)
}

#[cfg(all(test, metal_backend))]
mod gpu_tests {
    use super::*;
    use crate::metal::objc::AutoreleasePool;

    #[test]
    fn downsample_pass_completes() {
        let device = match MetalDevice::new() {
            Ok(d) => d,
            Err(MetalError::NoDevice) => {
                eprintln!("skipping: no Metal device");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let _pool = AutoreleasePool::new();
        let format = pixel_format::RGBA8_UNORM_SRGB;
        let src = new_texture_2d(
            &device,
            64,
            64,
            format,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
            storage_mode::PRIVATE,
            1,
            1,
        )
        .unwrap();
        let ds = MetalDownsampler::new(&device, 64, 64, 2, format).unwrap();
        let pipelines = PostFxPipelines::new(&device).unwrap();
        let cmd = device.command_buffer();
        assert!(!cmd.is_null());
        ds.encode(&pipelines, cmd, src.id(), format).unwrap();
        unsafe {
            let _: () = msg0(cmd, sel!("commit"));
            let _: () = msg0(cmd, sel!("waitUntilCompleted"));
        }
    }
}

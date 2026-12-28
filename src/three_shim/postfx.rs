//! Post-processing passes: the parameter mapping of every `*Pass` class onto
//! `WebPass`, EffectComposer pass ordering, render-target sizing and swaps.
//!
//! One [`PassSpec`] per shim class in [`PASSES`]: the Rust pass it builds,
//! its constructor arguments in order and their defaults and ranges, and the
//! named groups of properties it sets from an options object (`options`,
//! SAOPass's `params`, GTAOPass's `updateGtaoMaterial` / `updatePdMaterial`
//! with their renames, AdaptiveToneMappingPass's setters). The shim's classes
//! hand their arguments over raw; `undefined` and `null` take the defaults
//! here, as three.js's default parameters and `??` fallbacks do.

#[cfg(feature = "render")]
use crate::postprocessing as pp;
#[cfg(feature = "render")]
use pp::Pass;

/// How a value is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Float,
    /// Truncated toward zero, as `x | 0`.
    Int,
    /// Truthiness: 0 is `false`.
    Bool,
}

/// What a falsy value (0, `false`) does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falsy {
    /// It is the value.
    Value,
    /// It takes the default, as `x || default`.
    Default,
    /// It leaves the parameter alone, as `if (x) this.p = x`.
    Skip,
}

/// One argument or property: the name the shim uses and the Rust pass's
/// parameter it sets.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub to: &'static str,
    pub kind: Kind,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub abs: bool,
    pub falsy: Falsy,
}

const fn f(name: &'static str, default: f64) -> Param {
    Param {
        name,
        to: name,
        kind: Kind::Float,
        default,
        min: f64::NEG_INFINITY,
        max: f64::INFINITY,
        abs: false,
        falsy: Falsy::Value,
    }
}

const fn i(name: &'static str, default: f64, min: f64) -> Param {
    Param {
        kind: Kind::Int,
        min,
        ..f(name, default)
    }
}

const fn b(name: &'static str, default: bool) -> Param {
    Param {
        kind: Kind::Bool,
        ..f(name, if default { 1.0 } else { 0.0 })
    }
}

impl Param {
    const fn to(self, to: &'static str) -> Param {
        Param { to, ..self }
    }
    const fn falsy(self, falsy: Falsy) -> Param {
        Param { falsy, ..self }
    }
    const fn abs(self) -> Param {
        Param { abs: true, ..self }
    }

    /// The value to set for `raw` (`None`: undefined or null), or `None` to
    /// leave the parameter alone.
    pub fn resolve(&self, raw: Option<f64>, use_default: bool) -> Option<f64> {
        let x = match raw {
            Some(x) if x.is_nan() => return None,
            Some(x) if x == 0.0 && self.falsy == Falsy::Skip => return None,
            Some(x) if x == 0.0 && self.falsy == Falsy::Default => self.default,
            Some(x) => x,
            None if use_default => self.default,
            None => return None,
        };
        let x = if self.abs { x.abs() } else { x };
        let x = match self.kind {
            Kind::Float => x,
            Kind::Int => x.trunc(),
            Kind::Bool => (x != 0.0) as u8 as f64,
        };
        Some(x.clamp(self.min, self.max))
    }
}

/// A named group of properties a class sets from one object.
#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub name: &'static str,
    /// Missing entries take their defaults (destructured options with
    /// defaults); otherwise they are left alone.
    pub defaults: bool,
    pub params: &'static [Param],
}

/// One shim class.
#[derive(Clone, Copy, Debug)]
pub struct PassSpec {
    pub class: &'static str,
    /// The Rust pass's name (`Pass::name`).
    pub kind: &'static str,
    /// The arguments the pass is built from, in order.
    pub args: &'static [Param],
    pub groups: &'static [Group],
    /// A vec2 parameter `setSize` sets to `1 / size` (FXAAPass's
    /// `resolution`).
    pub texel_size: Option<&'static str>,
}

const fn pass(class: &'static str, args: &'static [Param]) -> PassSpec {
    PassSpec {
        class,
        kind: class,
        args,
        groups: &[],
        texel_size: None,
    }
}

const fn options(params: &'static [Param]) -> Group {
    Group {
        name: "options",
        defaults: true,
        params,
    }
}

const SIZE: [Param; 2] = [i("width", 512.0, 0.0), i("height", 512.0, 0.0)];
const RESOLUTION: [Param; 2] = [i("resolution.x", 256.0, 0.0), i("resolution.y", 256.0, 0.0)];
const CLEAR: [Param; 2] = [f("clearColor", 0.0), f("clearAlpha", 0.0)];

/// Every pass class of the shim.
pub static PASSES: &[PassSpec] = &[
    pass("RenderPass", &[]),
    pass("ShaderPass", &[]),
    PassSpec {
        kind: "ShaderPass",
        texel_size: Some("resolution"),
        ..pass("FXAAPass", &[])
    },
    pass("TexturePass", &[f("opacity", 1.0)]),
    pass("CubeTexturePass", &[f("opacity", 1.0)]),
    pass("ClearPass", &CLEAR),
    pass("MaskPass", &[]),
    pass("ClearMaskPass", &[]),
    pass("OutputPass", &[]),
    pass(
        "UnrealBloomPass",
        &[
            RESOLUTION[0],
            RESOLUTION[1],
            f("strength", 1.0),
            f("radius", 0.0),
            f("threshold", 0.0),
        ],
    ),
    pass(
        "BloomPass",
        &[
            f("strength", 1.0),
            i("kernelSize", 25.0, 1.0),
            f("sigma", 4.0),
        ],
    ),
    pass("FilmPass", &[f("intensity", 0.5), b("grayscale", false)]),
    pass(
        "DotScreenPass",
        &[
            f("center.x", 0.5),
            f("center.y", 0.5),
            f("angle", 1.57),
            f("scale", 1.0),
        ],
    ),
    pass(
        "HalftonePass",
        &[i("width", 0.0, 0.0), i("height", 0.0, 0.0)],
    ),
    pass("GlitchPass", &[i("dt_size", 64.0, 1.0)]),
    pass("AfterimagePass", &[f("damp", 0.96)]),
    pass("InvertPass", &[f("amount", 1.0)]),
    pass("SharpenPass", &[f("amount", 0.5)]),
    pass(
        "GrainPass",
        &[f("amount", 0.08), f("size", 1.0), b("colored", false)],
    ),
    PassSpec {
        groups: &[options(&[
            f("intensity", 1.0),
            i("samples", 16.0, 1.0),
            f("maxBlur", 0.05),
            b("perObject", false),
        ])],
        ..pass("MotionBlurPass", &[])
    },
    PassSpec {
        groups: &[options(&[
            b("directional", false),
            f("intensity", 0.8),
            f("density", 1.0),
            f("decay", 0.97),
            i("samples", 64.0, 1.0),
            f("resolution", 0.5),
        ])],
        ..pass("GodRaysPass", &[])
    },
    pass("LensFlarePass", &[]),
    pass("DepthOfFieldPass", &[]),
    pass("InkEdgesPass", &[]),
    pass("HalationPass", &[]),
    pass("HeightFogPass", &[]),
    pass("ContactShadowsPass", &[]),
    pass("SSGIPass", &[]),
    pass("SubsurfacePass", &[]),
    pass("TemporalAAPass", &[]),
    pass("OilPaintPass", &[]),
    pass("PixelSortPass", &[]),
    pass("AutoExposurePass", &[]),
    pass("LocalToneMapPass", &[]),
    pass("DatamoshPass", &[]),
    pass("FrameInterpolationPass", &[]),
    pass("PrecipitationPass", &[]),
    pass("StereoPass", &[]),
    pass("PencilSketchPass", &[]),
    pass("TemporalUpscalePass", &[f("scale", 0.67)]),
    pass("StarburstPass", &[]),
    pass("GlarePass", &[]),
    pass("AccumulatePass", &[]),
    pass("ScopesPass", &[]),
    pass("WatercolorPass", &[]),
    pass("CelShadingPass", &[]),
    pass("FormStudyPass", &[]),
    pass("RollingShutterPass", &[]),
    pass("UnderwaterPass", &[]),
    pass("LUTPass", &[f("intensity", 1.0)]),
    pass("SMAAPass", &[i("width", 1.0, 0.0), i("height", 1.0, 0.0)]),
    pass(
        "BokehPass",
        &[f("focus", 1.0), f("aperture", 0.025), f("maxblur", 1.0)],
    ),
    pass("SSAOPass", &[SIZE[0], SIZE[1], i("kernelSize", 32.0, 1.0)]),
    PassSpec {
        groups: &[Group {
            name: "params",
            defaults: false,
            params: &[
                i("output", 0.0, 0.0),
                f("saoBias", 0.5),
                f("saoIntensity", 0.18),
                f("saoScale", 1.0),
                f("saoKernelRadius", 100.0),
                f("saoMinResolution", 0.0),
                b("saoBlur", true),
                f("saoBlurRadius", 8.0),
                f("saoBlurStdDev", 4.0),
                f("saoBlurDepthCutoff", 0.01),
            ],
        }],
        ..pass("SAOPass", &RESOLUTION)
    },
    PassSpec {
        groups: &[
            Group {
                name: "ao",
                defaults: false,
                params: &[
                    f("radius", 0.25),
                    f("distanceExponent", 1.0),
                    f("thickness", 1.0),
                    f("distanceFallOff", 1.0),
                    f("scale", 1.0),
                    i("samples", 16.0, 1.0),
                    b("screenSpaceRadius", false),
                ],
            },
            Group {
                name: "pd",
                defaults: false,
                params: &[
                    f("lumaPhi", 10.0),
                    f("depthPhi", 2.0),
                    f("normalPhi", 3.0),
                    f("radius", 8.0).to("pdRadius"),
                    f("radiusExponent", 2.0).to("pdRadiusExponent"),
                    f("rings", 2.0).to("pdRings"),
                    i("samples", 16.0, 1.0).to("pdSamples"),
                ],
            },
        ],
        ..pass("GTAOPass", &SIZE)
    },
    PassSpec {
        groups: &[options(&[b("bouncing", false)])],
        ..pass("SSRPass", &SIZE)
    },
    pass("OutlinePass", &RESOLUTION),
    PassSpec {
        groups: &[options(&CLEAR)],
        ..pass("SSAARenderPass", &[])
    },
    PassSpec {
        groups: &[options(&CLEAR)],
        ..pass("TAARenderPass", &[])
    },
    PassSpec {
        groups: &[options(&[
            f("normalEdgeStrength", 0.3).falsy(Falsy::Default),
            f("depthEdgeStrength", 0.4).falsy(Falsy::Default),
        ])],
        ..pass("RenderPixelatedPass", &[i("pixelSize", 1.0, 1.0)])
    },
    pass("RenderTransitionPass", &[]),
    PassSpec {
        kind: "RenderTransitionPass",
        ..pass("TransitionPass", &[])
    },
    PassSpec {
        groups: &[Group {
            name: "set",
            defaults: false,
            params: &[
                f("adaptionRate", 1.0).abs().falsy(Falsy::Skip),
                f("minLuminance", 0.01).falsy(Falsy::Skip),
                f("maxLuminance", 16.0).falsy(Falsy::Skip),
                f("averageLuminance", 1.0).falsy(Falsy::Skip),
                f("middleGrey", 0.6).falsy(Falsy::Skip),
            ],
        }],
        ..pass(
            "AdaptiveToneMappingPass",
            &[b("adaptive", true), i("resolution", 256.0, 1.0)],
        )
    },
];

/// The spec of a shim class.
pub fn spec(class: &str) -> Option<&'static PassSpec> {
    PASSES.iter().find(|s| s.class == class)
}

/// A group of `spec`'s properties.
pub fn group(spec: &PassSpec, name: &str) -> Option<&'static Group> {
    spec.groups.iter().find(|g| g.name == name)
}

/// A property by the shim's name in a group of `class`.
pub fn param(class: &str, group_name: &str, name: &str) -> Option<&'static Param> {
    let g = group(spec(class)?, group_name)?;
    g.params.iter().find(|p| p.name == name)
}

/// The constructor arguments for `raw` (`None` where undefined or null).
pub fn args(spec: &PassSpec, raw: &[Option<f64>]) -> Vec<f64> {
    spec.args
        .iter()
        .enumerate()
        .map(|(n, p)| {
            let r = raw.get(n).copied().flatten().filter(|x| !x.is_nan());
            p.resolve(r, true).unwrap_or(p.default)
        })
        .collect()
}

/// Build the pass of `spec` from resolved [`args`]; FXAAPass's shader and
/// ShaderPass's copy (the shim names a ShaderPass's shader itself).
#[cfg(feature = "render")]
pub fn build(spec: &PassSpec, a: &[f64]) -> Box<dyn Pass> {
    let a = |n: usize| a.get(n).copied().unwrap_or(spec.args[n].default);
    let u = |n: usize| a(n) as u32;
    let x = |n: usize| a(n) as f32;
    match spec.class {
        "RenderPass" => Box::new(pp::RenderPass::new()),
        "ShaderPass" => Box::new(pp::ShaderPass::new(pp::ShaderKind::Copy)),
        "FXAAPass" => Box::new(pp::ShaderPass::new(
            pp::ShaderKind::from_name("FXAAShader").unwrap_or(pp::ShaderKind::Copy),
        )),
        "TexturePass" => Box::new(pp::TexturePass::new(None, x(0))),
        "CubeTexturePass" => Box::new(pp::CubeTexturePass::new(0, None, x(0))),
        // The shim converts a clear colour itself (a hex through `Color`).
        "ClearPass" => Box::new(pp::ClearPass::new(None, x(1))),
        "MaskPass" => Box::new(pp::MaskPass::new(0, 0)),
        "ClearMaskPass" => Box::new(pp::ClearMaskPass::new()),
        "OutputPass" => Box::new(pp::OutputPass::new()),
        "UnrealBloomPass" => Box::new(pp::UnrealBloomPass::new(u(0), u(1), x(2), x(3), x(4))),
        "BloomPass" => Box::new(pp::BloomPass::new(x(0), u(1), x(2))),
        "FilmPass" => Box::new(pp::FilmPass::new(x(0), a(1) != 0.0)),
        "DotScreenPass" => Box::new(pp::DotScreenPass::new(
            Some([x(0), x(1)]),
            Some(x(2)),
            Some(x(3)),
        )),
        "HalftonePass" => Box::new(pp::HalftonePass::new(u(0), u(1), &[])),
        "GlitchPass" => Box::new(pp::GlitchPass::new(u(0))),
        "AfterimagePass" => Box::new(pp::AfterimagePass::new(x(0))),
        "InvertPass" => Box::new(pp::InvertPass::new(x(0))),
        "SharpenPass" => Box::new(pp::SharpenPass::new(x(0))),
        "GrainPass" => Box::new(pp::GrainPass::new(x(0), x(1), a(2) != 0.0)),
        "MotionBlurPass" => Box::new(pp::MotionBlurPass::new(0, 0)),
        "GodRaysPass" => Box::new(pp::GodRaysPass::new(0, 0, [0.0, 0.0, 0.0])),
        "LensFlarePass" => Box::new(pp::LensFlarePass::new()),
        "DepthOfFieldPass" => Box::new(pp::DepthOfFieldPass::new(0, 0, 10.0)),
        "InkEdgesPass" => Box::new(pp::InkEdgesPass::new(0, 0)),
        "HalationPass" => Box::new(pp::HalationPass::new()),
        "HeightFogPass" => Box::new(pp::HeightFogPass::new(0, 0)),
        "ContactShadowsPass" => Box::new(pp::ContactShadowsPass::new(0, 0, [0.0, 1.0, 0.0])),
        "SSGIPass" => Box::new(pp::SsgiPass::new(0, 0)),
        "SubsurfacePass" => Box::new(pp::SubsurfacePass::new(0, 0, Vec::new())),
        "TemporalAAPass" => Box::new(pp::TemporalAaPass::new(0, 0)),
        "OilPaintPass" => Box::new(pp::OilPaintPass::new()),
        "PixelSortPass" => Box::new(pp::PixelSortPass::new()),
        "AutoExposurePass" => Box::new(pp::AutoExposurePass::new()),
        "LocalToneMapPass" => Box::new(pp::LocalToneMapPass::new()),
        "DatamoshPass" => Box::new(pp::DatamoshPass::new(0, 0)),
        "FrameInterpolationPass" => Box::new(pp::FrameInterpolationPass::new(0, 0)),
        "PrecipitationPass" => Box::new(pp::PrecipitationPass::new(0, 0)),
        "StereoPass" => Box::new(pp::StereoPass::new(0, 0)),
        "PencilSketchPass" => Box::new(pp::PencilSketchPass::new()),
        "TemporalUpscalePass" => Box::new(pp::TemporalUpscalePass::new(0, 0, x(0))),
        "StarburstPass" => Box::new(pp::StarburstPass::new()),
        "GlarePass" => Box::new(pp::GlarePass::new()),
        "AccumulatePass" => Box::new(pp::AccumulatePass::new(0, 0)),
        "ScopesPass" => Box::new(pp::ScopesPass::new()),
        "WatercolorPass" => Box::new(pp::WatercolorPass::new()),
        "CelShadingPass" => Box::new(pp::CelShadingPass::new(0, 0)),
        "FormStudyPass" => Box::new(pp::FormStudyPass::new(0, 0)),
        "RollingShutterPass" => Box::new(pp::RollingShutterPass::new(0, 0)),
        "UnderwaterPass" => Box::new(pp::UnderwaterPass::new(0, 0)),
        "LUTPass" => Box::new(pp::LutPass::new(x(0))),
        "SMAAPass" => Box::new(pp::SmaaPass::new(u(0), u(1))),
        "BokehPass" => Box::new(pp::BokehPass::new(0, 0, x(0), x(1), x(2))),
        "SSAOPass" => Box::new(pp::SsaoPass::new(0, 0, u(0), u(1), u(2))),
        "SAOPass" => Box::new(pp::SaoPass::new(0, 0, u(0), u(1))),
        "GTAOPass" => Box::new(pp::GtaoPass::new(0, 0, u(0), u(1))),
        "SSRPass" => Box::new(pp::SsrPass::new(0, 0, u(0), u(1))),
        "OutlinePass" => Box::new(pp::OutlinePass::new(u(0), u(1), 0, 0, Vec::new())),
        "SSAARenderPass" => Box::new(pp::SsaaRenderPass::new(0, 0)),
        "TAARenderPass" => Box::new(pp::TaaRenderPass::new(0, 0)),
        "RenderPixelatedPass" => Box::new(pp::RenderPixelatedPass::new(u(0), 0, 0)),
        "RenderTransitionPass" | "TransitionPass" => {
            Box::new(pp::RenderTransitionPass::new(0, 0, 1, 1))
        }
        "AdaptiveToneMappingPass" => Box::new(pp::AdaptiveToneMappingPass::new(a(0) != 0.0, u(1))),
        other => unreachable!("no pass for the spec of {other}"),
    }
}

/// `setSize`'s size, at least 1×1, as `Math.max(1, x | 0)`.
pub fn pass_size(width: f64, height: f64) -> (u32, u32) {
    let c = |v: f64| {
        if v.is_finite() {
            v.trunc().max(1.0) as u32
        } else {
            1
        }
    };
    (c(width), c(height))
}

/// A LUT's texels as RGBA floats: `data` holds `size³` texels of
/// `data.len() / size³` channels (rounded), each scaled by `scale`; missing
/// channels are 1. `None` for an empty LUT.
pub fn lut_rgba(size: u32, data: &[f32], scale: f32) -> Option<Vec<f32>> {
    let n = (size as usize).pow(3);
    if n == 0 || data.is_empty() {
        return None;
    }
    let channels = (data.len() as f64 / n as f64).round() as usize;
    let mut out = vec![1.0; n * 4];
    for (t, px) in out.chunks_exact_mut(4).enumerate() {
        for (c, v) in px.iter_mut().enumerate().take(channels.min(4)) {
            *v = data.get(t * channels + c).copied().unwrap_or(0.0) * scale;
        }
    }
    Some(out)
}

/// The composer's scene and camera slots, from the scene and camera ids of
/// each enabled pass's references (NaN for none), in pass order.
#[derive(Debug, Default, PartialEq)]
pub struct Slots {
    /// Per reference: its scene's slot (0 for none).
    pub scene: Vec<u32>,
    /// Per reference: its camera's slot (0 for none).
    pub camera: Vec<u32>,
    /// The reference that brings each distinct scene, in slot order.
    pub scenes: Vec<u32>,
    /// The reference that brings each distinct camera, in slot order.
    pub cameras: Vec<u32>,
    /// The references with both a scene and a camera.
    pub pairs: Vec<u32>,
    /// Per distinct scene: the first pair with it (`u32::MAX` for none),
    /// whose camera steps its fur.
    pub fur: Vec<u32>,
    /// The four camera slots the composer renders with, by reference: a
    /// missing slot repeats the first camera.
    pub cameras4: Vec<u32>,
}

pub fn slots(scene_ids: &[f64], camera_ids: &[f64]) -> Slots {
    fn assign(ids: &[f64], firsts: &mut Vec<u32>) -> Vec<u32> {
        ids.iter()
            .enumerate()
            .map(|(k, id)| {
                if id.is_nan() {
                    return 0;
                }
                let found = firsts.iter().position(|&j| ids[j as usize] == *id);
                found.unwrap_or_else(|| {
                    firsts.push(k as u32);
                    firsts.len() - 1
                }) as u32
            })
            .collect()
    }
    let mut s = Slots::default();
    s.scene = assign(scene_ids, &mut s.scenes);
    s.camera = assign(camera_ids, &mut s.cameras);
    let has = |ids: &[f64], k: usize| ids.get(k).is_some_and(|x| !x.is_nan());
    s.pairs = (0..scene_ids.len())
        .filter(|&k| has(scene_ids, k) && has(camera_ids, k))
        .map(|k| k as u32)
        .collect();
    s.fur = s
        .scenes
        .iter()
        .map(|&j| {
            let id = scene_ids[j as usize];
            s.pairs
                .iter()
                .copied()
                .find(|&k| scene_ids[k as usize] == id)
                .unwrap_or(u32::MAX)
        })
        .collect();
    if let Some(&first) = s.cameras.first() {
        s.cameras4 = (0..4)
            .map(|n| s.cameras.get(n).copied().unwrap_or(first))
            .collect();
    }
    s
}

/// Which `render*` the composer calls: 0 with no camera, 1 with one scene
/// (or none: an empty one), 2 with two.
pub fn render_arity(slots: &Slots) -> usize {
    if slots.cameras.is_empty() {
        0
    } else {
        slots.scenes.len().clamp(1, 2)
    }
}

/// `isLastEnabledPass(i)`: no pass after `i` is enabled.
pub fn is_last_enabled(enabled: &[bool], index: usize) -> bool {
    !enabled.iter().skip(index + 1).any(|&e| e)
}

/// How the shim reads and writes a parameter of `kind` (`paramSchema`'s
/// kind name): `live` keeps a three.js object pushed before each render,
/// `held` keeps the JavaScript value (a texture, a list of objects),
/// `value` reads the pass; the setter names what to push.
pub fn accessor_modes(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "vec2" | "vec3" | "vec4" | "color" => ("live", "live"),
        "floats" => ("live", "floats"),
        "texture" => ("held", "texture"),
        "cubeTexture" => ("held", "cubeTexture"),
        "objects" => ("held", "objects"),
        "bool" => ("bool", "bool"),
        _ => ("value", "number"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shim's pass classes before the port (web/threejs-shim.js,
    /// version 1), with the defaults of their constructor parameters,
    /// destructured options and `??` / `||` fallbacks, extracted with a
    /// node script over the shim's syntax tree.
    const V1_CLASSES: &[&str] = &[
        "RenderPass",
        "ShaderPass",
        "FXAAPass",
        "TexturePass",
        "CubeTexturePass",
        "ClearPass",
        "MaskPass",
        "ClearMaskPass",
        "OutputPass",
        "UnrealBloomPass",
        "BloomPass",
        "FilmPass",
        "DotScreenPass",
        "HalftonePass",
        "GlitchPass",
        "AfterimagePass",
        "InvertPass",
        "SharpenPass",
        "GrainPass",
        "MotionBlurPass",
        "GodRaysPass",
        "LensFlarePass",
        "DepthOfFieldPass",
        "InkEdgesPass",
        "HalationPass",
        "HeightFogPass",
        "ContactShadowsPass",
        "SSGIPass",
        "SubsurfacePass",
        "TemporalAAPass",
        "OilPaintPass",
        "PixelSortPass",
        "AutoExposurePass",
        "LocalToneMapPass",
        "DatamoshPass",
        "FrameInterpolationPass",
        "PrecipitationPass",
        "StereoPass",
        "PencilSketchPass",
        "TemporalUpscalePass",
        "StarburstPass",
        "GlarePass",
        "AccumulatePass",
        "ScopesPass",
        "WatercolorPass",
        "CelShadingPass",
        "FormStudyPass",
        "RollingShutterPass",
        "UnderwaterPass",
        "LUTPass",
        "SMAAPass",
        "BokehPass",
        "SSAOPass",
        "SAOPass",
        "GTAOPass",
        "SSRPass",
        "OutlinePass",
        "SSAARenderPass",
        "TAARenderPass",
        "RenderPixelatedPass",
        "RenderTransitionPass",
        "TransitionPass",
        "AdaptiveToneMappingPass",
    ];
    const V1_DEFAULTS: &[(&str, &str, f64)] = &[
        ("TexturePass", "opacity", 1.0),
        ("CubeTexturePass", "opacity", 1.0),
        ("ClearPass", "clearColor", 0.0),
        ("ClearPass", "clearAlpha", 0.0),
        ("UnrealBloomPass", "resolution.x", 256.0),
        ("UnrealBloomPass", "resolution.y", 256.0),
        ("UnrealBloomPass", "strength", 1.0),
        ("UnrealBloomPass", "radius", 0.0),
        ("UnrealBloomPass", "threshold", 0.0),
        ("BloomPass", "strength", 1.0),
        ("BloomPass", "kernelSize", 25.0),
        ("BloomPass", "sigma", 4.0),
        ("FilmPass", "intensity", 0.5),
        ("FilmPass", "grayscale", 0.0),
        ("DotScreenPass", "center.x", 0.5),
        ("DotScreenPass", "center.y", 0.5),
        ("DotScreenPass", "angle", 1.57),
        ("DotScreenPass", "scale", 1.0),
        ("GlitchPass", "dt_size", 64.0),
        ("AfterimagePass", "damp", 0.96),
        ("InvertPass", "amount", 1.0),
        ("SharpenPass", "amount", 0.5),
        ("GrainPass", "amount", 0.08),
        ("GrainPass", "size", 1.0),
        ("GrainPass", "colored", 0.0),
        ("MotionBlurPass", "intensity", 1.0),
        ("MotionBlurPass", "samples", 16.0),
        ("MotionBlurPass", "maxBlur", 0.05),
        ("MotionBlurPass", "perObject", 0.0),
        ("GodRaysPass", "directional", 0.0),
        ("GodRaysPass", "intensity", 0.8),
        ("GodRaysPass", "density", 1.0),
        ("GodRaysPass", "decay", 0.97),
        ("GodRaysPass", "samples", 64.0),
        ("GodRaysPass", "resolution", 0.5),
        ("TemporalUpscalePass", "scale", 0.67),
        ("SMAAPass", "width", 1.0),
        ("SMAAPass", "height", 1.0),
        ("BokehPass", "focus", 1.0),
        ("BokehPass", "aperture", 0.025),
        ("BokehPass", "maxblur", 1.0),
        ("SSAOPass", "width", 512.0),
        ("SSAOPass", "height", 512.0),
        ("SSAOPass", "kernelSize", 32.0),
        ("SAOPass", "resolution.x", 256.0),
        ("SAOPass", "resolution.y", 256.0),
        ("GTAOPass", "width", 512.0),
        ("GTAOPass", "height", 512.0),
        ("SSRPass", "width", 512.0),
        ("SSRPass", "height", 512.0),
        ("SSRPass", "bouncing", 0.0),
        ("OutlinePass", "resolution.x", 256.0),
        ("OutlinePass", "resolution.y", 256.0),
        ("SSAARenderPass", "clearColor", 0.0),
        ("SSAARenderPass", "clearAlpha", 0.0),
        ("TAARenderPass", "clearColor", 0.0),
        ("TAARenderPass", "clearAlpha", 0.0),
        ("RenderPixelatedPass", "normalEdgeStrength", 0.3),
        ("RenderPixelatedPass", "depthEdgeStrength", 0.4),
        ("AdaptiveToneMappingPass", "adaptive", 1.0),
        ("AdaptiveToneMappingPass", "resolution", 256.0),
    ];

    #[test]
    fn every_pass_name_resolves_to_its_pass() {
        assert_eq!(PASSES.len(), V1_CLASSES.len());
        for class in V1_CLASSES {
            let s = spec(class).unwrap_or_else(|| panic!("{class} has no spec"));
            #[cfg(feature = "render")]
            assert_eq!(build(s, &args(s, &[])).name(), s.kind, "{class}");
            let _ = s;
        }
        assert!(spec("MyOwnPass").is_none());
    }

    #[test]
    fn defaults_are_the_version_1_shims() {
        for &(class, name, v) in V1_DEFAULTS {
            let s = spec(class).unwrap();
            let p = s
                .args
                .iter()
                .chain(s.groups.iter().flat_map(|g| g.params))
                .find(|p| p.name == name)
                .unwrap_or_else(|| panic!("{class}.{name} is not in the table"));
            assert_eq!(p.default, v, "{class}.{name}");
        }
    }

    #[cfg(feature = "render")]
    #[test]
    fn built_passes_start_at_the_defaults() {
        let s = spec("FilmPass").unwrap();
        let p = build(s, &args(s, &[None, None]));
        assert!(matches!(p.get("intensity"), Some(pp::ParamValue::Float(x)) if x == 0.5));
        let s = spec("BokehPass").unwrap();
        let p = build(s, &args(s, &[Some(2.0)]));
        assert!(matches!(p.get("focus"), Some(pp::ParamValue::Float(x)) if x == 2.0));
        assert!(matches!(p.get("aperture"), Some(pp::ParamValue::Float(x)) if x == 0.025));
    }

    #[cfg(feature = "render")]
    #[test]
    fn group_defaults_are_the_rust_passes_own() {
        for s in PASSES {
            let p = build(s, &args(s, &[]));
            for g in s.groups.iter().filter(|g| !g.defaults) {
                for q in g.params {
                    let v = match p.get(q.to) {
                        Some(pp::ParamValue::Float(x)) => x as f64,
                        Some(pp::ParamValue::Int(x)) => x as f64,
                        Some(pp::ParamValue::Bool(b)) => b as u8 as f64,
                        other => panic!("{}.{}: {other:?}", s.class, q.to),
                    };
                    assert!((v - q.default).abs() < 1e-6, "{}.{}: {v}", s.class, q.to);
                }
            }
        }
    }

    #[test]
    fn arguments_and_setters_follow_the_shims_rules() {
        let s = spec("RenderPixelatedPass").unwrap();
        // `Math.max(1, pixelSize | 0)`.
        assert_eq!(args(s, &[Some(0.6)]), vec![1.0]);
        assert_eq!(args(s, &[Some(6.9)]), vec![6.0]);
        // `options.normalEdgeStrength || 0.3`.
        let p = param("RenderPixelatedPass", "options", "normalEdgeStrength").unwrap();
        assert_eq!(p.resolve(Some(0.0), true), Some(0.3));
        assert_eq!(p.resolve(None, true), Some(0.3));
        // `if (rate) this.adaptionRate = Math.abs(rate)`.
        let p = param("AdaptiveToneMappingPass", "set", "adaptionRate").unwrap();
        assert_eq!(p.resolve(Some(-2.0), false), Some(2.0));
        assert_eq!(p.resolve(Some(0.0), false), None);
        // updatePdMaterial's renames.
        assert_eq!(param("GTAOPass", "pd", "rings").unwrap().to, "pdRings");
        assert_eq!(param("GTAOPass", "ao", "radius").unwrap().to, "radius");
        assert_eq!(pass_size(-3.0, 7.9), (1, 7));
    }

    #[test]
    fn lut_texels_expand_to_rgba() {
        let rgb: Vec<f32> = (0..24).map(|v| v as f32).collect();
        let out = lut_rgba(2, &rgb, 0.5).unwrap();
        assert_eq!(&out[..8], &[0.0, 0.5, 1.0, 1.0, 1.5, 2.0, 2.5, 1.0]);
        assert_eq!(out.len(), 32);
        assert_eq!(lut_rgba(0, &rgb, 1.0), None);
    }

    #[test]
    fn composer_slots_dedupe_scenes_and_cameras_in_pass_order() {
        let nan = f64::NAN;
        // A RenderPass (scene 7, camera 3), a CubeTexturePass (camera 4) and
        // a second RenderPass on the same scene and camera.
        let s = slots(&[7.0, nan, 7.0], &[3.0, 4.0, 3.0]);
        assert_eq!(s.scene, vec![0, 0, 0]);
        assert_eq!(s.camera, vec![0, 1, 0]);
        assert_eq!(s.scenes, vec![0]);
        assert_eq!(s.cameras, vec![0, 1]);
        assert_eq!(s.pairs, vec![0, 2]);
        assert_eq!(s.fur, vec![0]);
        assert_eq!(s.cameras4, vec![0, 1, 0, 0]);
        assert_eq!(render_arity(&s), 1);
        assert_eq!(render_arity(&slots(&[], &[])), 0);
        assert!(is_last_enabled(&[true, true, false], 1));
        assert!(!is_last_enabled(&[true, true, false], 0));
    }
}

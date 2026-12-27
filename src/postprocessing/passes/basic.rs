//! The structural passes: RenderPass, ShaderPass and its shaders, TexturePass,
//! CubeTexturePass, ClearPass, MaskPass / ClearMaskPass, OutputPass, and
//! DrawPass for a pass written as a closure.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::materials::Material;
use crate::math::Color;
use crate::postprocessing::context::{kinds, Dest, Fx, PassContext, SceneDraw};
use crate::postprocessing::params::{assign_bool, assign_f32, ParamInfo, ParamKind, ParamValue};
use crate::postprocessing::pass::{pass_common, MaskRole, Pass, PassState, PassThreading};
use crate::postprocessing::target::Target;
use crate::postprocessing::upload;
use crate::renderer::PostFxBlend;
use crate::textures::{CubeTexture, Texture};

/// Where a pass's output goes: the screen when it is the last, else `write`.
pub(crate) fn out<'t>(state: &PassState, write: &'t Target) -> Dest<'t> {
    if state.render_to_screen {
        Dest::Screen
    } else {
        Dest::Target(write)
    }
}

/// Where a pass that draws in place goes: the screen when it is the last,
/// else `read`.
pub(crate) fn in_place<'t>(state: &PassState, read: &'t Target) -> Dest<'t> {
    if state.render_to_screen {
        Dest::Screen
    } else {
        Dest::Target(read)
    }
}

// ---------------------------------------------------------------------------

/// three.js `RenderPass(scene, camera, overrideMaterial, clearColor, clearAlpha)`:
/// renders the scene into `readBuffer` (or the screen), without swapping.
#[derive(Debug)]
pub struct RenderPass {
    pub state: PassState,
    /// Index of the scene in the composer's list.
    pub scene: usize,
    /// Index of the camera.
    pub camera: usize,
    pub override_material: Option<Arc<Material>>,
    pub clear_color: Option<Color>,
    pub clear_alpha: Option<f32>,
    pub clear_depth: bool,
}

impl Default for RenderPass {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderPass {
    /// Scene 0 through camera 0.
    pub fn new() -> Self {
        Self {
            state: PassState {
                clear: true,
                ..PassState::swapping(false)
            },
            scene: 0,
            camera: 0,
            override_material: None,
            clear_color: None,
            clear_alpha: None,
            clear_depth: false,
        }
    }

    /// Scene `scene` through camera `camera`.
    pub fn with_slots(scene: usize, camera: usize) -> Self {
        Self {
            scene,
            camera,
            ..Self::new()
        }
    }
}

impl Pass for RenderPass {
    pass_common!("RenderPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let clear =
            if self.state.clear && (self.clear_color.is_some() || self.clear_alpha.is_some()) {
                let background = ctx
                    .scene_mut(self.scene)
                    .map(|s| (s.background, s.background_alpha))
                    .unwrap_or((Color::BLACK, 1.0));
                Some((
                    self.clear_color.unwrap_or(background.0),
                    self.clear_alpha.unwrap_or(background.1),
                ))
            } else {
                None
            };
        let draw = SceneDraw {
            scene: self.scene,
            camera: self.camera,
            override_material: self.override_material.clone(),
            clear,
            keep: !self.state.clear,
            ..SceneDraw::default()
        };
        ctx.render_scene(in_place(&self.state, read), &draw);
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("clearDepth", ParamKind::Bool),
            ParamInfo::prop("clearAlpha", ParamKind::Float),
            ParamInfo::prop("clearColor", ParamKind::Color),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        match name {
            "clearDepth" => Some(ParamValue::Bool(self.clear_depth)),
            "clearAlpha" => self.clear_alpha.map(ParamValue::Float),
            "clearColor" => self.clear_color.map(|c| ParamValue::Color([c.r, c.g, c.b])),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "clearDepth" => assign_bool(&mut self.clear_depth, &value),
            "clearAlpha" => {
                self.clear_alpha = value.as_f32();
                true
            }
            "clearColor" => {
                self.clear_color = value.as_array::<3>().map(|c| Color::new(c[0], c[1], c[2]));
                true
            }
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

/// The shaders a [`ShaderPass`] can run: three.js's
/// `examples/jsm/shaders` that have a `POSTFX_SHADER` kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderKind {
    /// `CopyShader`: `opacity`.
    Copy,
    /// `FXAAShader`: `resolution` (the texel size; three.js's default is
    /// `1/1024, 1/512`, which the caller is expected to set).
    Fxaa,
    /// `FilmShader`: `intensity`, `grayscale`, `time`.
    Film,
    /// `DotScreenShader`: `center`, `angle`, `scale`, `tSize`.
    DotScreen,
    /// `HalftoneShader`.
    Halftone,
    /// `DigitalGlitch`, with its uniforms set by hand (GlitchPass sets them
    /// itself).
    DigitalGlitch,
    /// `LuminosityShader`.
    Luminosity,
    /// `LuminosityHighPassShader`.
    LuminosityHighPass,
    /// `OutputShader`: `toneMappingExposure`, plus `toneMapping` and
    /// `outputColorSpace` (which three.js takes from the renderer).
    Output,
    /// `InvertShader`, threers's own (three.js has none): `amount`, as CSS
    /// `invert()`. The negative is taken on sRGB-encoded values.
    Invert,
    /// `BrightnessContrastShader`: `brightness`, `contrast` (−1..1 each).
    BrightnessContrast,
    /// `HueSaturationShader`: `hue`, `saturation` (−1..1 each).
    HueSaturation,
    /// `ExposureShader`: `exposure`.
    Exposure,
    /// `GammaCorrectionShader`: no uniforms: the sRGB transfer.
    GammaCorrection,
    /// `VignetteShader`: `offset`, `darkness`.
    Vignette,
    /// `RGBShiftShader`: `amount`, `angle`: chromatic aberration.
    RgbShift,
    /// `SepiaShader`: `amount`.
    Sepia,
    /// `ColorifyShader`: `color`: the luminance, tinted.
    Colorify,
    /// `BleachBypassShader`: `opacity`.
    BleachBypass,
    /// `TechnicolorShader`: no uniforms; writes alpha 1.
    Technicolor,
    /// `ColorCorrectionShader`: `powRGB`, `mulRGB`, `addRGB`.
    ColorCorrection,
    /// `SobelOperatorShader`: `resolution` in pixels; left at zero it follows the read buffer, where three.js's divides by zero.
    SobelOperator,
    /// `HorizontalBlurShader`: `h`, the tap spacing in uv (three.js's default is `1/512`).
    HorizontalBlur,
    /// `VerticalBlurShader`: `v`, the tap spacing in uv.
    VerticalBlur,
    /// `KaleidoShader`: `sides`, `angle`.
    Kaleido,
    /// `MirrorShader`: `side`: 0 left onto right, 1 right onto left, 2 top down, 3 bottom up.
    Mirror,
    /// `LensDistortionShader`, threers's own: barrel (`k1`, `k2` positive)
    /// or pincushion distortion, `k1` the corners' move; `scale` zooms past
    /// the edges and `chromatic` distorts red and blue apart.
    LensDistortion,
    /// `KuwaharaShader`, threers's own: `radius` in texels; a painted look.
    Kuwahara,
    /// `CRTShader`, threers's own: `curvature`, `scanlines` (their depth),
    /// `lines` (how many down the screen) and `mask` (the aperture grille's
    /// depth).
    Crt,
    /// `HeatHazeShader`, threers's own: `strength` in uv, `scale` (waves
    /// across the screen), `speed`, and `time`, which the page advances.
    HeatHaze,
    /// `CASShader`, threers's own: AMD's contrast-adaptive sharpening,
    /// `sharpness` 0–1; sharper edges without an unsharp mask's halos.
    Cas,
    /// `DitherShader`, threers's own: ordered (Bayer) dithering to `levels`
    /// per channel in cells `scale` pixels wide; `mono` dithers the
    /// luminance alone (`levels` 2 is 1-bit).
    Dither,
    /// `PosterizeShader`, threers's own: `levels` steps per channel, spaced
    /// by `gamma`.
    Posterize,
    /// `HatchingShader`, threers's own: pen hatching, more layers of lines
    /// the darker it is; `spacing` and `thickness` in pixels, `ink` its
    /// colour, `tint` how much of the frame's colour the paper takes.
    Hatching,
    /// `LensDropsShader`, threers's own: water drops on the lens — `amount`
    /// (the share of cells with one), `size` (cells down the screen),
    /// `time` (they slide), `refraction`.
    LensDrops,
    /// `ScopeShader`, threers's own exposure aids: `mode` 0 false colour
    /// (zones of the encoded luminance painted), 1 zebra stripes over
    /// `threshold`, 2 focus peaking (edges sharper than `threshold` in
    /// `color`); `time` moves the zebra.
    Scope,
    /// `PrintShader`, threers's own: `mode` 0 CMYK plates out of register by
    /// `misregistration` pixels, 1 a two-ink risograph (`ink1` the darks,
    /// `ink2` the colour) in grainy stipple, 2 newsprint halftone `dot`
    /// pixels apart; `grain` in the paper.
    Print,
    /// `VisionShader`, threers's own: `mode` 0 night vision (amplified by
    /// `gain`, `noise`, `time`), 1 thermal (an iron palette), 2 infrared
    /// film.
    Vision,
    /// `VHSShader`, threers's own: chroma bleed (`amount`), a rolling
    /// tracking band (`tracking`), line jitter and dropouts (`noise`),
    /// `time`.
    Vhs,
    /// `ZoomBlurShader`, threers's own: a radial blur toward `center` over
    /// `strength` of the distance, `samples` taps.
    ZoomBlur,
    /// `LetterboxShader`, threers's own: bars of `color` framing `aspect`,
    /// and an anamorphic `squeeze` stretching the picture wide.
    Letterbox,
    /// `LightLeakShader`, threers's own: warm leaks from the edges by
    /// `amount`, drifting with `time` from `seed`, and a film burn opening
    /// as `burn` goes 0 to 1.
    LightLeak,
    /// `LensFrostShader`, threers's own: frost growing in from the edges
    /// with `amount`, crystals `scale` across, blurring `blur` pixels.
    LensFrost,
    /// `ColorVisionShader`, threers's own: colour vision deficiency (Machado
    /// et al. 2009) — `mode` 0 protanopia, 1 deuteranopia, 2 tritanopia at
    /// `severity`; with `daltonize`, the correction for it instead.
    ColorVision,
    /// `PaniniShader`, threers's own wide-angle projection of a frame drawn
    /// with a `fov`° vertical field: `mode` 0 Panini (straight verticals,
    /// the wide shot's stretched edges brought back, by `distance`, scaled
    /// by `fill` to keep the width), 1 an equidistant fisheye `fisheye`°
    /// across the diagonal.
    Panini,
    /// `PaletteShader`, threers's own: the nearest colour of `palette` (0
    /// Game Boy, 1 CGA, 2 PICO-8, 3 one-bit, 4 your `colors`, four sRGB
    /// colours) after an ordered dither of `dither` steps, in cells `pixel`
    /// wide.
    Palette,
    /// `MosaicShader`, threers's own: `mode` 0 stained glass (Voronoi cells
    /// `cell` pixels across, leaded `lead` pixels), 1 pointillism.
    Mosaic,
    /// `SelectiveColorShader`, threers's own: black and white except colours
    /// within `range`° of `hue`, fading over `softness`°.
    SelectiveColor,
    /// `ChromaKeyShader`, threers's own: what is near `key` (sRGB) in chroma
    /// — within `threshold`, fading over `softness` — replaced by
    /// `background` (linear), the key's spill pulled out by `spill`.
    ChromaKey,
    /// `AsciiShader`, threers's own: the frame drawn in 5 × 5 characters in
    /// cells `cell` pixels square, in `color` or, with `colored`, the
    /// cell's own.
    Ascii,
    /// `LensVignetteShader`, threers's own: the cos⁴ falloff of a real lens
    /// of `fov`° vertical field, by `amount`, and lens breathing — the
    /// picture scaled by `breathing`.
    LensVignette,
}

impl ShaderKind {
    /// From a three.js shader's `name`.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "CopyShader" => Self::Copy,
            "FXAAShader" => Self::Fxaa,
            "FilmShader" => Self::Film,
            "DotScreenShader" => Self::DotScreen,
            "HalftoneShader" => Self::Halftone,
            "DigitalGlitch" => Self::DigitalGlitch,
            "LuminosityShader" => Self::Luminosity,
            "LuminosityHighPassShader" => Self::LuminosityHighPass,
            "OutputShader" => Self::Output,
            "InvertShader" => Self::Invert,
            "BrightnessContrastShader" => Self::BrightnessContrast,
            "HueSaturationShader" => Self::HueSaturation,
            "ExposureShader" => Self::Exposure,
            "GammaCorrectionShader" => Self::GammaCorrection,
            "VignetteShader" => Self::Vignette,
            "RGBShiftShader" => Self::RgbShift,
            "SepiaShader" => Self::Sepia,
            "ColorifyShader" => Self::Colorify,
            "BleachBypassShader" => Self::BleachBypass,
            "TechnicolorShader" => Self::Technicolor,
            "ColorCorrectionShader" => Self::ColorCorrection,
            "SobelOperatorShader" => Self::SobelOperator,
            "HorizontalBlurShader" => Self::HorizontalBlur,
            "VerticalBlurShader" => Self::VerticalBlur,
            "KaleidoShader" => Self::Kaleido,
            "MirrorShader" => Self::Mirror,
            "LensDistortionShader" => Self::LensDistortion,
            "KuwaharaShader" => Self::Kuwahara,
            "CRTShader" => Self::Crt,
            "HeatHazeShader" => Self::HeatHaze,
            "CASShader" => Self::Cas,
            "DitherShader" => Self::Dither,
            "PosterizeShader" => Self::Posterize,
            "HatchingShader" => Self::Hatching,
            "LensDropsShader" => Self::LensDrops,
            "ScopeShader" => Self::Scope,
            "PrintShader" => Self::Print,
            "VisionShader" => Self::Vision,
            "VHSShader" => Self::Vhs,
            "ZoomBlurShader" => Self::ZoomBlur,
            "LetterboxShader" => Self::Letterbox,
            "LightLeakShader" => Self::LightLeak,
            "LensFrostShader" => Self::LensFrost,
            "ColorVisionShader" => Self::ColorVision,
            "PaniniShader" => Self::Panini,
            "PaletteShader" => Self::Palette,
            "MosaicShader" => Self::Mosaic,
            "SelectiveColorShader" => Self::SelectiveColor,
            "ChromaKeyShader" => Self::ChromaKey,
            "AsciiShader" => Self::Ascii,
            "LensVignetteShader" => Self::LensVignette,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Copy => "CopyShader",
            Self::Fxaa => "FXAAShader",
            Self::Film => "FilmShader",
            Self::DotScreen => "DotScreenShader",
            Self::Halftone => "HalftoneShader",
            Self::DigitalGlitch => "DigitalGlitch",
            Self::Luminosity => "LuminosityShader",
            Self::LuminosityHighPass => "LuminosityHighPassShader",
            Self::Output => "OutputShader",
            Self::Invert => "InvertShader",
            Self::BrightnessContrast => "BrightnessContrastShader",
            Self::HueSaturation => "HueSaturationShader",
            Self::Exposure => "ExposureShader",
            Self::GammaCorrection => "GammaCorrectionShader",
            Self::Vignette => "VignetteShader",
            Self::RgbShift => "RGBShiftShader",
            Self::Sepia => "SepiaShader",
            Self::Colorify => "ColorifyShader",
            Self::BleachBypass => "BleachBypassShader",
            Self::Technicolor => "TechnicolorShader",
            Self::ColorCorrection => "ColorCorrectionShader",
            Self::SobelOperator => "SobelOperatorShader",
            Self::HorizontalBlur => "HorizontalBlurShader",
            Self::VerticalBlur => "VerticalBlurShader",
            Self::Kaleido => "KaleidoShader",
            Self::Mirror => "MirrorShader",
            Self::LensDistortion => "LensDistortionShader",
            Self::Kuwahara => "KuwaharaShader",
            Self::Crt => "CRTShader",
            Self::HeatHaze => "HeatHazeShader",
            Self::Cas => "CASShader",
            Self::Dither => "DitherShader",
            Self::Posterize => "PosterizeShader",
            Self::Hatching => "HatchingShader",
            Self::LensDrops => "LensDropsShader",
            Self::Scope => "ScopeShader",
            Self::Print => "PrintShader",
            Self::Vision => "VisionShader",
            Self::Vhs => "VHSShader",
            Self::ZoomBlur => "ZoomBlurShader",
            Self::Letterbox => "LetterboxShader",
            Self::LightLeak => "LightLeakShader",
            Self::LensFrost => "LensFrostShader",
            Self::ColorVision => "ColorVisionShader",
            Self::Panini => "PaniniShader",
            Self::Palette => "PaletteShader",
            Self::Mosaic => "MosaicShader",
            Self::SelectiveColor => "SelectiveColorShader",
            Self::ChromaKey => "ChromaKeyShader",
            Self::Ascii => "AsciiShader",
            Self::LensVignette => "LensVignetteShader",
        }
    }

    /// The shader's uniforms and three.js's default values.
    pub fn uniforms(self) -> Vec<(&'static str, ParamValue)> {
        use std::f32::consts::PI;
        use ParamValue::*;
        match self {
            Self::Copy => vec![("opacity", Float(1.0))],
            Self::Fxaa => vec![("resolution", Vec2([1.0 / 1024.0, 1.0 / 512.0]))],
            Self::Film => vec![
                ("intensity", Float(0.5)),
                ("grayscale", Bool(false)),
                ("time", Float(0.0)),
            ],
            Self::DotScreen => vec![
                ("tSize", Vec2([256.0, 256.0])),
                ("center", Vec2([0.5, 0.5])),
                ("angle", Float(1.57)),
                ("scale", Float(1.0)),
            ],
            Self::Halftone => vec![
                ("shape", Int(1)),
                ("radius", Float(4.0)),
                ("rotateR", Float(PI / 12.0)),
                ("rotateG", Float(PI / 12.0 * 2.0)),
                ("rotateB", Float(PI / 12.0 * 3.0)),
                ("scatter", Float(0.0)),
                ("width", Float(1.0)),
                ("height", Float(1.0)),
                ("blending", Float(1.0)),
                ("blendingMode", Int(1)),
                ("greyscale", Bool(false)),
                ("disable", Bool(false)),
            ],
            Self::DigitalGlitch => vec![
                ("byp", Int(0)),
                ("amount", Float(0.08)),
                ("angle", Float(0.02)),
                ("seed", Float(0.02)),
                ("seed_x", Float(0.02)),
                ("seed_y", Float(0.02)),
                ("distortion_x", Float(0.5)),
                ("distortion_y", Float(0.6)),
                ("col_s", Float(0.05)),
            ],
            Self::Luminosity => vec![],
            Self::LuminosityHighPass => vec![
                ("luminosityThreshold", Float(1.0)),
                ("smoothWidth", Float(1.0)),
                ("defaultColor", Color([0.0, 0.0, 0.0])),
                ("defaultOpacity", Float(0.0)),
            ],
            Self::Output => vec![
                ("toneMappingExposure", Float(1.0)),
                ("toneMapping", Int(0)),
                ("srgbTransfer", Bool(true)),
                // threers: the frame is premultiplied (a transparent canvas): tone-map the
                // un-premultiplied colour and premultiply again, so colour never exceeds alpha
                // (an invalid premultiplied pixel, which Safari shows as garbage). Off: three.js.
                ("premultipliedAlpha", Bool(false)),
            ],
            Self::Invert => vec![("amount", Float(1.0))],
            Self::BrightnessContrast => vec![("brightness", Float(0.0)), ("contrast", Float(0.0))],
            Self::HueSaturation => vec![("hue", Float(0.0)), ("saturation", Float(0.0))],
            Self::Exposure => vec![("exposure", Float(1.0))],
            Self::GammaCorrection => vec![],
            Self::Vignette => vec![("offset", Float(1.0)), ("darkness", Float(1.0))],
            Self::RgbShift => vec![("amount", Float(0.005)), ("angle", Float(0.0))],
            Self::Sepia => vec![("amount", Float(1.0))],
            Self::Colorify => vec![("color", Color([1.0, 1.0, 1.0]))],
            Self::BleachBypass => vec![("opacity", Float(1.0))],
            Self::Technicolor => vec![],
            Self::ColorCorrection => vec![
                ("powRGB", Vec3([2.0, 2.0, 2.0])),
                ("mulRGB", Vec3([1.0, 1.0, 1.0])),
                ("addRGB", Vec3([0.0, 0.0, 0.0])),
            ],
            Self::SobelOperator => vec![("resolution", Vec2([0.0, 0.0]))],
            Self::HorizontalBlur => vec![("h", Float(1.0 / 512.0))],
            Self::VerticalBlur => vec![("v", Float(1.0 / 512.0))],
            Self::Kaleido => vec![("sides", Float(6.0)), ("angle", Float(0.0))],
            Self::Mirror => vec![("side", Int(1))],
            Self::LensDistortion => vec![
                ("k1", Float(0.15)),
                ("k2", Float(0.0)),
                ("scale", Float(1.0)),
                ("chromatic", Float(0.01)),
            ],
            Self::Kuwahara => vec![("radius", Int(4))],
            Self::Crt => vec![
                ("curvature", Float(0.08)),
                ("scanlines", Float(0.4)),
                ("lines", Float(240.0)),
                ("mask", Float(0.25)),
            ],
            Self::HeatHaze => vec![
                ("strength", Float(0.004)),
                ("scale", Float(6.0)),
                ("speed", Float(2.0)),
                ("time", Float(0.0)),
            ],
            Self::Cas => vec![("sharpness", Float(0.5))],
            Self::Dither => vec![
                ("levels", Float(4.0)),
                ("scale", Float(1.0)),
                ("mono", Bool(false)),
            ],
            Self::Posterize => vec![("levels", Float(6.0)), ("gamma", Float(1.0))],
            Self::Hatching => vec![
                ("spacing", Float(6.0)),
                ("thickness", Float(1.2)),
                ("tint", Float(0.0)),
                ("ink", Color([0.05, 0.05, 0.08])),
            ],
            Self::LensDrops => vec![
                ("amount", Float(0.35)),
                ("size", Float(8.0)),
                ("time", Float(0.0)),
                ("refraction", Float(0.06)),
            ],
            Self::Scope => vec![
                ("mode", Int(0)),
                ("threshold", Float(0.95)),
                ("time", Float(0.0)),
                ("color", Color([1.0, 0.15, 0.15])),
            ],
            Self::Print => vec![
                ("mode", Int(0)),
                ("misregistration", Float(2.0)),
                ("dot", Float(6.0)),
                ("grain", Float(0.06)),
                ("ink1", Color([0.0, 0.18, 0.5])),
                ("ink2", Color([1.0, 0.06, 0.32])),
            ],
            Self::Vision => vec![
                ("mode", Int(0)),
                ("gain", Float(4.0)),
                ("noise", Float(0.15)),
                ("time", Float(0.0)),
            ],
            Self::Vhs => vec![
                ("amount", Float(0.6)),
                ("tracking", Float(0.3)),
                ("noise", Float(0.5)),
                ("time", Float(0.0)),
            ],
            Self::ZoomBlur => vec![
                ("center", Vec2([0.5, 0.5])),
                ("strength", Float(0.15)),
                ("samples", Int(24)),
            ],
            Self::Letterbox => vec![
                ("aspect", Float(2.39)),
                ("squeeze", Float(1.0)),
                ("color", Color([0.0, 0.0, 0.0])),
            ],
            Self::LightLeak => vec![
                ("amount", Float(0.6)),
                ("burn", Float(0.0)),
                ("time", Float(0.0)),
                ("seed", Float(1.0)),
            ],
            Self::LensFrost => vec![
                ("amount", Float(0.5)),
                ("scale", Float(6.0)),
                ("blur", Float(6.0)),
            ],
            Self::ColorVision => vec![
                ("mode", Int(1)),
                ("severity", Float(1.0)),
                ("daltonize", Bool(false)),
            ],
            Self::Panini => vec![
                ("mode", Int(0)),
                ("fov", Float(100.0)),
                ("distance", Float(1.0)),
                ("fill", Float(1.0)),
                ("fisheye", Float(180.0)),
            ],
            Self::Palette => vec![
                ("palette", Int(0)),
                ("dither", Float(0.5)),
                ("pixel", Float(1.0)),
                (
                    "colors",
                    Floats(vec![
                        0.0, 0.0, 0.0, 0.33, 0.33, 0.33, 0.67, 0.67, 0.67, 1.0, 1.0, 1.0,
                    ]),
                ),
            ],
            Self::Mosaic => vec![
                ("mode", Int(0)),
                ("cell", Float(16.0)),
                ("lead", Float(1.5)),
            ],
            Self::SelectiveColor => vec![
                ("hue", Float(0.0)),
                ("range", Float(20.0)),
                ("softness", Float(15.0)),
            ],
            Self::ChromaKey => vec![
                ("key", Color([0.0, 0.69, 0.25])),
                ("threshold", Float(0.08)),
                ("softness", Float(0.06)),
                ("spill", Float(0.7)),
                ("background", Color([0.0, 0.0, 0.0])),
            ],
            Self::Ascii => vec![
                ("cell", Float(8.0)),
                ("colored", Bool(false)),
                ("color", Color([0.6, 1.0, 0.6])),
            ],
            Self::LensVignette => vec![
                ("fov", Float(60.0)),
                ("amount", Float(1.0)),
                ("breathing", Float(1.0)),
            ],
        }
    }
}

/// The uniforms of a shader-backed pass, by name.
#[derive(Clone, Debug, Default)]
pub struct Uniforms(pub BTreeMap<&'static str, ParamValue>);

impl Uniforms {
    pub fn from_defaults(defaults: Vec<(&'static str, ParamValue)>) -> Self {
        Self(defaults.into_iter().collect())
    }

    pub fn f(&self, name: &str) -> f32 {
        self.0.get(name).and_then(|v| v.as_f32()).unwrap_or(0.0)
    }

    pub fn b(&self, name: &str) -> bool {
        self.0.get(name).and_then(|v| v.as_bool()).unwrap_or(false)
    }

    pub fn v2(&self, name: &str) -> [f32; 2] {
        self.0
            .get(name)
            .and_then(|v| v.as_array::<2>())
            .unwrap_or([0.0; 2])
    }

    pub fn v3(&self, name: &str) -> [f32; 3] {
        self.0
            .get(name)
            .and_then(|v| v.as_array::<3>())
            .unwrap_or([0.0; 3])
    }

    /// Assign `name` if the shader has it, keeping its shape.
    pub fn set(&mut self, name: &str, value: ParamValue) -> bool {
        let Some(slot) = self.0.get_mut(name) else {
            return false;
        };
        let new = match slot {
            ParamValue::Float(_) => value.as_f32().map(ParamValue::Float),
            ParamValue::Int(_) => value.as_f32().map(|v| ParamValue::Int(v as i32)),
            ParamValue::Bool(_) => value.as_bool().map(ParamValue::Bool),
            ParamValue::Vec2(_) => value.as_array::<2>().map(ParamValue::Vec2),
            ParamValue::Vec3(_) => value.as_array::<3>().map(ParamValue::Vec3),
            ParamValue::Vec4(_) => value.as_array::<4>().map(ParamValue::Vec4),
            ParamValue::Color(_) => value.as_array::<3>().map(ParamValue::Color),
            ParamValue::Floats(_) => value.as_floats().map(ParamValue::Floats),
            _ => Some(value),
        };
        match new {
            Some(v) => {
                *slot = v;
                true
            }
            None => false,
        }
    }

    pub fn infos(&self) -> Vec<ParamInfo> {
        self.0
            .iter()
            .map(|(name, v)| {
                let kind = match v {
                    ParamValue::Float(_) => ParamKind::Float,
                    ParamValue::Int(_) => ParamKind::Int,
                    ParamValue::Bool(_) => ParamKind::Bool,
                    ParamValue::Vec2(_) => ParamKind::Vec2,
                    ParamValue::Vec3(_) => ParamKind::Vec3,
                    ParamValue::Vec4(_) => ParamKind::Vec4,
                    ParamValue::Color(_) => ParamKind::Color,
                    ParamValue::Floats(_) => ParamKind::Floats,
                    ParamValue::Texture(_) => ParamKind::Texture,
                    ParamValue::CubeTexture(_) => ParamKind::CubeTexture,
                    ParamValue::Objects(_) => ParamKind::Objects,
                };
                ParamInfo::uniform(name, kind)
            })
            .collect()
    }
}

/// The draw for `kind`'s shader over `read` with `uniforms`.
pub(crate) fn shader_fx(kind: ShaderKind, u: &Uniforms, read: &Target) -> Fx {
    match kind {
        ShaderKind::Copy => Fx::copy(read, u.f("opacity")),
        ShaderKind::Fxaa => {
            let r = u.v2("resolution");
            Fx::new(kinds::FXAA).input(read).p2([r[0], r[1], 0.0, 0.0])
        }
        ShaderKind::Film => Fx::new(kinds::FILM).input(read).time(u.f("time")).p2([
            u.f("intensity"),
            if u.b("grayscale") { 1.0 } else { 0.0 },
            0.0,
            0.0,
        ]),
        ShaderKind::DotScreen => {
            let c = u.v2("center");
            let t = u.v2("tSize");
            Fx::new(kinds::DOT_SCREEN)
                .input(read)
                .p2([u.f("angle"), u.f("scale"), c[0], c[1]])
                .p3([t[0], t[1], 0.0, 0.0])
        }
        ShaderKind::Halftone => {
            let mut fx = Fx::new(kinds::HALFTONE)
                .input(read)
                .p2([u.f("radius"), u.f("scatter"), u.f("shape"), u.f("blending")])
                .p3([
                    u.f("rotateR"),
                    u.f("rotateG"),
                    u.f("rotateB"),
                    u.f("blendingMode"),
                ]);
            // `width` / `height` ride in params.yz and `greyscale` in the
            // camera block's first slot, where the halftone branch reads them.
            fx = fx.time(u.f("width")).p0z(u.f("height"));
            fx.op.camera.near = if u.b("greyscale") { 1.0 } else { 0.0 };
            if u.b("disable") {
                fx.op.kind = kinds::COPY;
                fx.op.p2 = [1.0, 0.0, 0.0, 0.0];
            }
            fx
        }
        ShaderKind::DigitalGlitch => Fx::new(kinds::GLITCH)
            .input(read)
            .time(u.f("seed"))
            .p0z(u.f("byp"))
            .p2([
                u.f("amount"),
                u.f("angle"),
                u.f("distortion_x"),
                u.f("distortion_y"),
            ])
            .p3([u.f("seed_x"), u.f("seed_y"), u.f("col_s"), u.f("byp")]),
        ShaderKind::Luminosity => Fx::new(kinds::LUMINOSITY).input(read),
        ShaderKind::LuminosityHighPass => {
            let c = u.v3("defaultColor");
            Fx::new(kinds::LUMINOSITY_HIGH_PASS)
                .input(read)
                .p2([
                    u.f("luminosityThreshold"),
                    u.f("smoothWidth"),
                    u.f("defaultOpacity"),
                    0.0,
                ])
                .p3([c[0], c[1], c[2], 0.0])
        }
        ShaderKind::Output => Fx::new(kinds::OUTPUT).input(read).p2([
            u.f("toneMapping"),
            u.f("toneMappingExposure"),
            if u.b("srgbTransfer") { 1.0 } else { 0.0 },
            if u.b("premultipliedAlpha") { 1.0 } else { 0.0 },
        ]),
        ShaderKind::Invert => Fx::new(kinds::INVERT)
            .input(read)
            .p2([u.f("amount"), 0.0, 0.0, 0.0]),
        ShaderKind::BrightnessContrast => Fx::new(kinds::BRIGHTNESS_CONTRAST).input(read).p2([
            u.f("brightness"),
            u.f("contrast"),
            0.0,
            0.0,
        ]),
        ShaderKind::HueSaturation => {
            Fx::new(kinds::HUE_SATURATION)
                .input(read)
                .p2([u.f("hue"), u.f("saturation"), 0.0, 0.0])
        }
        ShaderKind::Exposure => {
            Fx::new(kinds::EXPOSURE)
                .input(read)
                .p2([u.f("exposure"), 0.0, 0.0, 0.0])
        }
        ShaderKind::GammaCorrection => Fx::new(kinds::GAMMA_CORRECTION).input(read),
        ShaderKind::Vignette => {
            Fx::new(kinds::VIGNETTE)
                .input(read)
                .p2([u.f("offset"), u.f("darkness"), 0.0, 0.0])
        }
        ShaderKind::RgbShift => {
            Fx::new(kinds::RGB_SHIFT)
                .input(read)
                .p2([u.f("amount"), u.f("angle"), 0.0, 0.0])
        }
        ShaderKind::Sepia => Fx::new(kinds::SEPIA)
            .input(read)
            .p2([u.f("amount"), 0.0, 0.0, 0.0]),
        ShaderKind::Colorify => {
            let c = u.v3("color");
            Fx::new(kinds::COLORIFY)
                .input(read)
                .p2([c[0], c[1], c[2], 0.0])
        }
        ShaderKind::BleachBypass => {
            Fx::new(kinds::BLEACH_BYPASS)
                .input(read)
                .p2([u.f("opacity"), 0.0, 0.0, 0.0])
        }
        ShaderKind::Technicolor => Fx::new(kinds::TECHNICOLOR).input(read),
        ShaderKind::ColorCorrection => {
            let (pw, m, a) = (u.v3("powRGB"), u.v3("mulRGB"), u.v3("addRGB"));
            // `addRGB` rides in the two spare `w`s and `time`.
            Fx::new(kinds::COLOR_CORRECTION)
                .input(read)
                .p2([pw[0], pw[1], pw[2], a[0]])
                .p3([m[0], m[1], m[2], a[1]])
                .time(a[2])
        }
        ShaderKind::SobelOperator => {
            let r = u.v2("resolution");
            Fx::new(kinds::SOBEL).input(read).p2([r[0], r[1], 0.0, 0.0])
        }
        ShaderKind::HorizontalBlur => {
            Fx::new(kinds::HORIZONTAL_BLUR)
                .input(read)
                .p2([u.f("h"), 0.0, 0.0, 0.0])
        }
        ShaderKind::VerticalBlur => {
            Fx::new(kinds::VERTICAL_BLUR)
                .input(read)
                .p2([u.f("v"), 0.0, 0.0, 0.0])
        }
        ShaderKind::Kaleido => {
            Fx::new(kinds::KALEIDO)
                .input(read)
                .p2([u.f("sides"), u.f("angle"), 0.0, 0.0])
        }
        ShaderKind::Mirror => Fx::new(kinds::MIRROR)
            .input(read)
            .p2([u.f("side"), 0.0, 0.0, 0.0]),
        ShaderKind::LensDistortion => Fx::new(kinds::LENS_DISTORTION).input(read).p2([
            u.f("k1"),
            u.f("k2"),
            u.f("scale"),
            u.f("chromatic"),
        ]),
        ShaderKind::Kuwahara => {
            Fx::new(kinds::KUWAHARA)
                .input(read)
                .p2([u.f("radius"), 0.0, 0.0, 0.0])
        }
        ShaderKind::Crt => Fx::new(kinds::CRT).input(read).p2([
            u.f("curvature"),
            u.f("scanlines"),
            u.f("lines"),
            u.f("mask"),
        ]),
        ShaderKind::HeatHaze => Fx::new(kinds::HEAT_HAZE).input(read).p2([
            u.f("strength"),
            u.f("scale"),
            u.f("speed"),
            u.f("time"),
        ]),
        ShaderKind::Cas => Fx::new(kinds::CAS)
            .input(read)
            .p2([u.f("sharpness"), 0.0, 0.0, 0.0]),
        ShaderKind::Dither => Fx::new(kinds::DITHER).input(read).p2([
            u.f("levels"),
            u.f("scale"),
            if u.b("mono") { 1.0 } else { 0.0 },
            0.0,
        ]),
        ShaderKind::Posterize => {
            Fx::new(kinds::POSTERIZE)
                .input(read)
                .p2([u.f("levels"), u.f("gamma"), 0.0, 0.0])
        }
        ShaderKind::Hatching => {
            let ink = u.v3("ink");
            Fx::new(kinds::HATCHING)
                .input(read)
                .p2([u.f("spacing"), u.f("thickness"), u.f("tint"), 0.0])
                .p3([ink[0], ink[1], ink[2], 0.0])
        }
        ShaderKind::LensDrops => Fx::new(kinds::LENS_DROPS).input(read).p2([
            u.f("amount"),
            u.f("size"),
            u.f("time"),
            u.f("refraction"),
        ]),
        ShaderKind::Scope => {
            let c = u.v3("color");
            Fx::new(kinds::SCOPE)
                .input(read)
                .p2([u.f("mode"), u.f("threshold"), u.f("time"), 0.0])
                .p3([c[0], c[1], c[2], 0.0])
        }
        ShaderKind::Print => {
            let (a, b) = (u.v3("ink1"), u.v3("ink2"));
            let mut fx = Fx::new(kinds::PRINT)
                .input(read)
                .p2([
                    u.f("mode"),
                    u.f("misregistration"),
                    u.f("dot"),
                    u.f("grain"),
                ])
                .p3([a[0], a[1], a[2], 0.0]);
            // The second ink rides in the camera block, as the halftone's
            // greyscale flag does.
            fx.op.camera.proj[..3].copy_from_slice(&b);
            fx
        }
        ShaderKind::Vision => Fx::new(kinds::VISION).input(read).p2([
            u.f("mode"),
            u.f("gain"),
            u.f("noise"),
            u.f("time"),
        ]),
        ShaderKind::Vhs => Fx::new(kinds::VHS).input(read).p2([
            u.f("amount"),
            u.f("tracking"),
            u.f("noise"),
            u.f("time"),
        ]),
        ShaderKind::ZoomBlur => {
            let c = u.v2("center");
            Fx::new(kinds::ZOOM_BLUR)
                .input(read)
                .p2([c[0], c[1], u.f("strength"), u.f("samples")])
        }
        ShaderKind::Letterbox => {
            let c = u.v3("color");
            Fx::new(kinds::LETTERBOX)
                .input(read)
                .p2([u.f("aspect"), u.f("squeeze"), 0.0, 0.0])
                .p3([c[0], c[1], c[2], 0.0])
        }
        ShaderKind::LightLeak => Fx::new(kinds::LIGHT_LEAK).input(read).p2([
            u.f("amount"),
            u.f("burn"),
            u.f("time"),
            u.f("seed"),
        ]),
        ShaderKind::LensFrost => Fx::new(kinds::LENS_FROST).input(read).p2([
            u.f("amount"),
            u.f("scale"),
            u.f("blur"),
            0.0,
        ]),
        ShaderKind::ColorVision => Fx::new(kinds::COLOR_VISION).input(read).p2([
            u.f("mode"),
            u.f("severity"),
            if u.b("daltonize") { 1.0 } else { 0.0 },
            0.0,
        ]),
        ShaderKind::Panini => {
            let fisheye = u.f("mode") > 0.5;
            Fx::new(kinds::PANINI).input(read).p2([
                u.f("mode"),
                u.f("fov"),
                if fisheye {
                    u.f("fisheye")
                } else {
                    u.f("distance")
                },
                u.f("fill"),
            ])
        }
        ShaderKind::Palette => {
            let mut fx = Fx::new(kinds::PALETTE).input(read).p2([
                u.f("palette"),
                u.f("dither"),
                u.f("pixel"),
                0.0,
            ]);
            // Four custom colours ride in the camera block, a column each.
            if let Some(ParamValue::Floats(c)) = u.0.get("colors") {
                for (i, rgb) in c.chunks(3).take(4).enumerate() {
                    for (j, v) in rgb.iter().enumerate() {
                        fx.op.camera.proj[i * 4 + j] = *v;
                    }
                }
            }
            fx
        }
        ShaderKind::Mosaic => {
            Fx::new(kinds::MOSAIC)
                .input(read)
                .p2([u.f("mode"), u.f("cell"), u.f("lead"), 0.0])
        }
        ShaderKind::SelectiveColor => Fx::new(kinds::SELECTIVE_COLOR).input(read).p2([
            u.f("hue"),
            u.f("range"),
            u.f("softness"),
            0.0,
        ]),
        ShaderKind::ChromaKey => {
            let (k, b) = (u.v3("key"), u.v3("background"));
            let mut fx = Fx::new(kinds::CHROMA_KEY)
                .input(read)
                .p2([u.f("threshold"), u.f("softness"), u.f("spill"), 0.0])
                .p3([k[0], k[1], k[2], 0.0]);
            fx.op.camera.proj[..3].copy_from_slice(&b);
            fx
        }
        ShaderKind::Ascii => {
            let c = u.v3("color");
            Fx::new(kinds::ASCII)
                .input(read)
                .p2([
                    u.f("cell"),
                    if u.b("colored") { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                ])
                .p3([c[0], c[1], c[2], 0.0])
        }
        ShaderKind::LensVignette => Fx::new(kinds::LENS_VIGNETTE).input(read).p2([
            u.f("fov"),
            u.f("amount"),
            u.f("breathing"),
            0.0,
        ]),
    }
}

/// three.js `ShaderPass(shader)` for the shaders in [`ShaderKind`]. A shader
/// it does not know — user GLSL — cannot run here; such a pass copies.
#[derive(Debug)]
pub struct ShaderPass {
    pub state: PassState,
    pub kind: ShaderKind,
    pub uniforms: Uniforms,
}

impl ShaderPass {
    pub fn new(kind: ShaderKind) -> Self {
        Self {
            state: PassState::default(),
            kind,
            uniforms: Uniforms::from_defaults(kind.uniforms()),
        }
    }

    /// `ShaderPass(CopyShader)`.
    pub fn copy() -> Self {
        Self::new(ShaderKind::Copy)
    }

    /// `ShaderPass(FXAAShader)` with `resolution` set to `width × height`'s
    /// texel size, as three.js examples do.
    pub fn fxaa(width: u32, height: u32) -> Self {
        let mut p = Self::new(ShaderKind::Fxaa);
        p.uniforms.set(
            "resolution",
            ParamValue::Vec2([1.0 / width.max(1) as f32, 1.0 / height.max(1) as f32]),
        );
        p
    }
}

impl Pass for ShaderPass {
    pass_common!("ShaderPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(
            shader_fx(self.kind, &self.uniforms, read).blend(PostFxBlend::Overwrite),
            dest,
        );
    }

    fn params(&self) -> Vec<ParamInfo> {
        self.uniforms.infos()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        self.uniforms.0.get(name).cloned()
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        self.uniforms.set(name, value)
    }
}

/// `ShaderPass(CopyShader)`.
pub type CopyPass = ShaderPass;

/// `ShaderPass(FXAAShader)`, sized.
pub fn fxaa_pass(width: u32, height: u32) -> ShaderPass {
    ShaderPass::fxaa(width, height)
}

// ---------------------------------------------------------------------------

/// three.js `TexturePass(map, opacity)`: copies a texture into `readBuffer`
/// (or onto the screen), blended when `opacity < 1`.
#[derive(Debug, Default)]
pub struct TexturePass {
    pub state: PassState,
    pub map: Option<Arc<Texture>>,
    pub opacity: f32,
    uploaded: Option<(u64, Target)>,
}

impl TexturePass {
    pub fn new(map: Option<Arc<Texture>>, opacity: f32) -> Self {
        Self {
            state: PassState::swapping(false),
            map,
            opacity,
            uploaded: None,
        }
    }
}

impl Pass for TexturePass {
    pass_common!("TexturePass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let dest = in_place(&self.state, read);
        if self.state.clear {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        let Some(map) = &self.map else {
            return;
        };
        let Some(src) = upload::texture_target(ctx.renderer, map, &mut self.uploaded) else {
            return;
        };
        // `premultipliedAlpha`, and blended only when `transparent`, which
        // three.js sets from `opacity < 1`.
        let blend = if self.opacity < 1.0 {
            PostFxBlend::NormalPremultiplied
        } else {
            PostFxBlend::Overwrite
        };
        ctx.fx(Fx::copy(&src, self.opacity).blend(blend), dest);
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("map", ParamKind::Texture),
            ParamInfo::prop("opacity", ParamKind::Float),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        match name {
            "map" => Some(ParamValue::Texture(self.map.clone())),
            "opacity" => Some(ParamValue::Float(self.opacity)),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match (name, value) {
            ("map", ParamValue::Texture(t)) => {
                self.map = t;
                true
            }
            ("opacity", v) => assign_f32(&mut self.opacity, &v),
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------

/// three.js `CubeTexturePass(camera, tCube, opacity)`: the cube texture as a
/// background seen through `camera`'s rotation and projection, into
/// `readBuffer`.
#[derive(Debug, Default)]
pub struct CubeTexturePass {
    pub state: PassState,
    pub camera: usize,
    pub cube: Option<Arc<CubeTexture>>,
    pub opacity: f32,
    /// three.js `tFlip`: -1 for a cube texture from images, 1 for a cube
    /// render target's texture.
    pub flip: f32,
    atlas: Option<(usize, Target)>,
}

impl CubeTexturePass {
    pub fn new(camera: usize, cube: Option<Arc<CubeTexture>>, opacity: f32) -> Self {
        Self {
            state: PassState::swapping(false),
            camera,
            cube,
            opacity,
            flip: -1.0,
            atlas: None,
        }
    }
}

impl Pass for CubeTexturePass {
    pass_common!("CubeTexturePass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let dest = in_place(&self.state, read);
        if self.state.clear {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        let Some(cube) = &self.cube else {
            return;
        };
        let Some(atlas) = upload::cube_atlas(ctx.renderer, cube, &mut self.atlas) else {
            return;
        };
        let mut camera = ctx.postfx_camera(self.camera);
        camera.proj = ctx.camera_world(self.camera).elements;
        let blend = if self.opacity < 1.0 {
            PostFxBlend::Normal
        } else {
            PostFxBlend::Overwrite
        };
        ctx.fx(
            Fx::new(kinds::CUBE_BACKGROUND)
                .normal(&atlas)
                .linear_aux()
                .camera(camera)
                .p2([self.opacity, self.flip, cube.size as f32, 0.0])
                .blend(blend),
            dest,
        );
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("tCube", ParamKind::CubeTexture),
            ParamInfo::prop("opacity", ParamKind::Float),
            ParamInfo::prop("tFlip", ParamKind::Float),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        match name {
            "tCube" => Some(ParamValue::CubeTexture(self.cube.clone())),
            "opacity" => Some(ParamValue::Float(self.opacity)),
            "tFlip" => Some(ParamValue::Float(self.flip)),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match (name, value) {
            ("tCube", ParamValue::CubeTexture(c)) => {
                self.cube = c;
                true
            }
            ("opacity", v) => assign_f32(&mut self.opacity, &v),
            ("tFlip", v) => assign_f32(&mut self.flip, &v),
            _ => false,
        }
    }

    fn scene_slots(&self) -> Vec<(usize, usize)> {
        Vec::new()
    }

    fn set_scene_slot(&mut self, n: usize, _scene: usize, camera: usize) {
        if n == 0 {
            self.camera = camera;
        }
    }
}

// ---------------------------------------------------------------------------

/// three.js `ClearPass(clearColor, clearAlpha)`: clears `readBuffer` (or the
/// screen). three.js only applies its colour when it is truthy — `0x000000`
/// is not — and otherwise clears with the renderer's, black and opaque by
/// default; `None` here is that.
#[derive(Debug)]
pub struct ClearPass {
    pub state: PassState,
    pub clear_color: Option<Color>,
    pub clear_alpha: f32,
}

impl ClearPass {
    pub fn new(clear_color: Option<Color>, clear_alpha: f32) -> Self {
        Self {
            state: PassState::swapping(false),
            clear_color,
            clear_alpha,
        }
    }
}

impl Pass for ClearPass {
    pass_common!("ClearPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let (c, a) = match self.clear_color {
            Some(c) => (c, self.clear_alpha),
            None => (Color::BLACK, 1.0),
        };
        ctx.clear(in_place(&self.state, read), c, a);
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![
            ParamInfo::prop("clearColor", ParamKind::Color),
            ParamInfo::prop("clearAlpha", ParamKind::Float),
        ]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        match name {
            "clearColor" => self.clear_color.map(|c| ParamValue::Color([c.r, c.g, c.b])),
            "clearAlpha" => Some(ParamValue::Float(self.clear_alpha)),
            _ => None,
        }
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        match name {
            "clearColor" => {
                // three.js tests truthiness: black (0x000000) counts as unset.
                self.clear_color = value
                    .as_array::<3>()
                    .map(|c| Color::new(c[0], c[1], c[2]))
                    .filter(|c| c.r != 0.0 || c.g != 0.0 || c.b != 0.0);
                true
            }
            "clearAlpha" => assign_f32(&mut self.clear_alpha, &value),
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------

/// three.js `MaskPass(scene, camera)`: from here until a [`ClearMaskPass`],
/// passes only change the pixels the scene covers (or, `inverse`, those it
/// does not). three.js writes the stencil buffer; here the scene's coverage
/// is a depth buffer the composer tests each masked pass's output against.
#[derive(Debug)]
pub struct MaskPass {
    pub state: PassState,
    pub scene: usize,
    pub camera: usize,
    pub inverse: bool,
    mask: Option<Target>,
}

impl MaskPass {
    pub fn new(scene: usize, camera: usize) -> Self {
        Self {
            state: PassState {
                clear: true,
                ..PassState::swapping(false)
            },
            scene,
            camera,
            inverse: false,
            mask: None,
        }
    }
}

impl Pass for MaskPass {
    pass_common!("MaskPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        _write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let t = ctx.target(&mut self.mask, read.width(), read.height());
        let draw = SceneDraw {
            scene: self.scene,
            camera: self.camera,
            clear: Some((Color::BLACK, 0.0)),
            ..SceneDraw::default()
        };
        ctx.render_scene(Dest::Target(&t), &draw);
    }

    fn mask_role(&self) -> MaskRole {
        match &self.mask {
            Some(t) => MaskRole::Set {
                target: t.clone(),
                inverse: self.inverse,
            },
            None => MaskRole::None,
        }
    }

    fn params(&self) -> Vec<ParamInfo> {
        vec![ParamInfo::prop("inverse", ParamKind::Bool)]
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        (name == "inverse").then_some(ParamValue::Bool(self.inverse))
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        name == "inverse" && assign_bool(&mut self.inverse, &value)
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

/// three.js `ClearMaskPass`: ends a [`MaskPass`].
#[derive(Debug)]
pub struct ClearMaskPass {
    pub state: PassState,
}

impl Default for ClearMaskPass {
    fn default() -> Self {
        Self::new()
    }
}

impl ClearMaskPass {
    pub fn new() -> Self {
        Self {
            state: PassState::swapping(false),
        }
    }
}

impl Pass for ClearMaskPass {
    pass_common!("ClearMaskPass");

    fn render(
        &mut self,
        _ctx: &mut PassContext<'_, '_>,
        _w: &Target,
        _r: &Target,
        _d: f32,
        _m: bool,
    ) {
    }

    fn mask_role(&self) -> MaskRole {
        MaskRole::Clear
    }
}

// ---------------------------------------------------------------------------

/// three.js `OutputPass`: tone mapping and the sRGB transfer, as the renderer
/// would apply them drawing to the screen. three.js takes the operator,
/// exposure and colour space from the renderer; here they are fields
/// (`toneMapping` uses three.js's constants: 0 none, 1 linear, 2 Reinhard,
/// 3 Cineon, 4 ACES filmic, 6 AgX, 7 neutral).
#[derive(Debug)]
pub struct OutputPass {
    pub state: PassState,
    pub uniforms: Uniforms,
}

impl Default for OutputPass {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputPass {
    pub fn new() -> Self {
        Self {
            state: PassState::default(),
            uniforms: Uniforms::from_defaults(ShaderKind::Output.uniforms()),
        }
    }
}

impl Pass for OutputPass {
    pass_common!("OutputPass");

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let dest = out(&self.state, write);
        if self.state.clear && !self.state.render_to_screen {
            ctx.clear(dest, Color::BLACK, 0.0);
        }
        ctx.fx(
            shader_fx(ShaderKind::Output, &self.uniforms, read).blend(PostFxBlend::Overwrite),
            dest,
        );
    }

    fn params(&self) -> Vec<ParamInfo> {
        self.uniforms.infos()
    }

    fn get(&self, name: &str) -> Option<ParamValue> {
        self.uniforms.0.get(name).cloned()
    }

    fn set(&mut self, name: &str, value: ParamValue) -> bool {
        self.uniforms.set(name, value)
    }
}

// ---------------------------------------------------------------------------

/// What a [`DrawPass`] is given: where the chain has got to, where its output
/// goes, and the device to draw with.
pub struct DrawContext<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    /// The depth the scene was rendered with into `input` — the render pass's
    /// — for a pass that needs the geometry the colour no longer carries.
    pub depth: Option<&'a wgpu::Texture>,
    /// Camera 0's near and far planes.
    pub near_far: (f32, f32),
    /// `tan(fov_y / 2)` and the aspect, from camera 0's projection.
    pub tan_half_fov: f32,
    pub aspect: f32,
    /// Record into this; the composer submits it after the pass returns.
    pub encoder: &'a mut wgpu::CommandEncoder,
    /// `readBuffer`.
    pub input: &'a wgpu::TextureView,
    pub input_texture: &'a wgpu::Texture,
    /// `writeBuffer`, or the screen when the pass is the last.
    pub target: &'a wgpu::TextureView,
    /// The texture behind `target`; `None` for a swapchain image.
    pub target_texture: Option<&'a wgpu::Texture>,
    pub format: wgpu::TextureFormat,
    pub width: u32,
    pub height: u32,
}

impl DrawContext<'_> {
    /// The target as a [`fullscreen::Target`](crate::renderer::fullscreen::Target).
    pub fn target(&self) -> crate::renderer::fullscreen::Target<'_> {
        crate::renderer::fullscreen::Target {
            view: self.target,
            format: self.format,
            width: self.width,
            height: self.height,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
type DrawFn = Box<dyn FnMut(&mut DrawContext<'_>) + Send>;
#[cfg(target_arch = "wasm32")]
type DrawFn = Box<dyn FnMut(&mut DrawContext<'_>)>;

/// A pass written as a closure, for anything that owns GPU state and wants to
/// run inside the chain: a fluid simulation, a particle system, a UI layer.
/// It reads `readBuffer` and writes `writeBuffer` (the screen when last).
///
/// ```no_run
/// # use threers::postprocessing::{DrawPass, EffectComposer, RenderPass};
/// # fn demo(composer: &mut EffectComposer) {
/// composer.add_pass(RenderPass::new());
/// composer.add_pass(DrawPass::new("fluid", move |ctx| {
///     // record into ctx.encoder, writing ctx.target
///     let _ = &ctx;
/// }));
/// # }
/// ```
pub struct DrawPass {
    pub state: PassState,
    name: &'static str,
    draw: std::sync::Mutex<DrawFn>,
}

impl DrawPass {
    pub fn new(
        name: &'static str,
        draw: impl FnMut(&mut DrawContext<'_>) + PassThreading + 'static,
    ) -> Self {
        Self {
            state: PassState::default(),
            name,
            draw: std::sync::Mutex::new(Box::new(draw)),
        }
    }
}

impl std::fmt::Debug for DrawPass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrawPass")
            .field("name", &self.name)
            .finish()
    }
}

impl Pass for DrawPass {
    fn name(&self) -> &'static str {
        self.name
    }
    fn state(&self) -> PassState {
        self.state
    }
    fn set_state(&mut self, state: PassState) {
        self.state = state;
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn render(
        &mut self,
        ctx: &mut PassContext<'_, '_>,
        write: &Target,
        read: &Target,
        _delta: f32,
        _mask: bool,
    ) {
        let (near_far, tan_half_fov, aspect) = match ctx.camera(0) {
            Some(c) => {
                let p = c.projection_matrix().elements;
                let tan = if p[5].abs() > 1e-8 { 1.0 / p[5] } else { 1.0 };
                let aspect = if p[0].abs() > 1e-8 { p[5] / p[0] } else { 1.0 };
                (c.near_far(), tan, aspect)
            }
            None => ((0.1, 100.0), 1.0, 1.0),
        };
        // The callback encodes wgpu commands; another backend has nothing to
        // hand it, and the chain carries on without this pass.
        let Some(renderer) = ctx.renderer.wgpu() else {
            warn_skipped_custom_pass(self.name);
            return;
        };
        if write.wgpu_render_target().is_none() || read.wgpu_render_target().is_none() {
            return;
        }
        let device = renderer.device_arc();
        let queue = renderer.queue_arc();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some(self.name),
        });
        let screen_target = if self.state.render_to_screen {
            match ctx.screen {
                crate::postprocessing::Screen::Target(t) => Some((
                    &t.render_target().color_view,
                    Some(&t.render_target().color_texture),
                    t.format(),
                    t.width(),
                    t.height(),
                )),
                crate::postprocessing::Screen::View {
                    view,
                    format,
                    width,
                    height,
                } => Some((*view, None, *format, *width, *height)),
                crate::postprocessing::Screen::None => return,
            }
        } else {
            None
        };
        let w = write.render_target();
        let (target, target_texture, format, width, height) = screen_target.unwrap_or((
            &w.color_view,
            Some(&w.color_texture),
            w.format,
            w.width,
            w.height,
        ));
        let r = read.render_target();
        let mut draw_ctx = DrawContext {
            device: &device,
            queue: &queue,
            depth: Some(&r.depth_texture),
            near_far,
            tan_half_fov,
            aspect,
            encoder: &mut encoder,
            input: &r.color_view,
            input_texture: &r.color_texture,
            target,
            target_texture,
            format,
            width,
            height,
        };
        let mut f = match self.draw.lock() {
            Ok(f) => f,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut draw_ctx);
        drop(f);
        queue.submit(Some(encoder.finish()));
    }
}

/// Say once that a raw-wgpu pass was skipped on another backend.
fn warn_skipped_custom_pass(name: &str) {
    static WARNED: std::sync::Once = std::sync::Once::new();
    WARNED.call_once(|| {
        eprintln!(
            "threers: post pass `{name}` draws with raw wgpu commands and is skipped on this backend"
        );
    });
}

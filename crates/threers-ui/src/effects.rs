//! A library of layer effects for motion graphics and UI: colour grades,
//! glows and shadows, distortions, blurs, transitions and generated
//! textures, each a ready-made [`Effect`] for [`Ui::set_effect`](crate::Ui::set_effect).
//!
//! Every effect is a [shader](crate::shader) on the box: what the box and
//! its contents draw, remade pixel by pixel. Their settings are the effect's
//! arguments, so any of them can be changed later ([`Effect::set`],
//! [`Ui::set_effect_arg`](crate::Ui::set_effect_arg)) or animated on a
//! [`Timeline`](crate::timeline::Timeline) with
//! [`Property::EffectArg`](crate::animation::Property::EffectArg) (see
//! [`arg`]): a wipe's `progress` from 0 to 1, a glow's `intensity`, a
//! warp's `amplitude`.
//!
//! ```
//! use threers_ui::effects;
//! use threers_ui::{style, Ui};
//!
//! let mut ui = Ui::new();
//! let root = ui.root();
//! let title = ui.add_box(root, style! { width: 400px; height: 80px; });
//! ui.set_effect(title, Some(effects::glow(12.0, 1.5, 0.6, [0.4, 0.7, 1.0, 1.0])));
//! // Revealed left to right by a wipe on the box around it.
//! let reveal = effects::linear_wipe(0.0, 0.0, 24.0);
//! assert!(reveal.shader.error().is_none());
//! ```
//!
//! Colours are straight RGBA, 0 to 1, as a stylesheet gives them. Colour
//! grades work on the values shown (sRGB), as an editor's do, whatever the
//! painter blends in. Effects that reach past the box (glows, shadows,
//! outlines, warps) say how far with [`Effect::overflow`]; give the box room
//! or wrap it in a larger one if it is clipped.
//!
//! One effect a box: to stack them, nest boxes, the inner effect first.
//! Painters that cannot run shaders draw the box as it is.

use crate::animation::Property;
use crate::shader::{Effect, Shader};
use crate::shader_lib::Library;

/// Helpers every effect here is written with.
const COMMON: &str = r#"
fn fx_luma(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)); }
// The layer's colour as shown (straight, sRGB).
fn fx_shown(c: vec4<f32>) -> vec3<f32> {
    if (c.a <= 0.0) { return vec3<f32>(0.0); }
    return ui_display(clamp(c.rgb / c.a, vec3<f32>(0.0), vec3<f32>(1.0)));
}
// A colour as shown back into the layer's terms, premultiplied.
fn fx_layer(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    return vec4<f32>(ui_working(clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0))) * a, a);
}
// A straight colour argument, premultiplied in the layer's terms.
fn fx_paint(c: vec4<f32>) -> vec4<f32> { return fx_layer(c.rgb, c.a); }
fn fx_over(top: vec4<f32>, under: vec4<f32>) -> vec4<f32> { return top + under * (1.0 - top.a); }
fn fx_rotate(v: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * v.x - s * v.y, s * v.x + c * v.y);
}
// The layer blurred over a disc of `radius` (a golden-angle spiral of 24 taps).
fn fx_disc(p: vec2<f32>, radius: f32) -> vec4<f32> {
    var sum = layer(p);
    for (var i = 1; i < 24; i++) {
        let r = radius * sqrt(f32(i) / 23.0);
        let a = f32(i) * 2.39996323;
        sum += layer(p + r * vec2<f32>(cos(a), sin(a)));
    }
    return sum / 24.0;
}
fn fx_rgb_to_hsl(c: vec3<f32>) -> vec3<f32> {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let l = (mx + mn) * 0.5;
    let d = mx - mn;
    if (d <= 1e-6) { return vec3<f32>(0.0, 0.0, l); }
    let s = select(d / (2.0 - mx - mn), d / (mx + mn), l < 0.5);
    var h = 0.0;
    if (mx == c.r) { h = (c.g - c.b) / d + select(0.0, 6.0, c.g < c.b); }
    else if (mx == c.g) { h = (c.b - c.r) / d + 2.0; }
    else { h = (c.r - c.g) / d + 4.0; }
    return vec3<f32>(h / 6.0, s, l);
}
fn fx_hue(p: f32, q: f32, t0: f32) -> f32 {
    let t = fract(t0);
    if (t < 1.0 / 6.0) { return p + (q - p) * 6.0 * t; }
    if (t < 0.5) { return q; }
    if (t < 2.0 / 3.0) { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
    return p;
}
fn fx_hsl_to_rgb(c: vec3<f32>) -> vec3<f32> {
    if (c.y <= 0.0) { return vec3<f32>(c.z); }
    let q = select(c.z + c.y - c.z * c.y, c.z * (1.0 + c.y), c.z < 0.5);
    let p = 2.0 * c.z - q;
    return vec3<f32>(fx_hue(p, q, c.x + 1.0 / 3.0), fx_hue(p, q, c.x), fx_hue(p, q, c.x - 1.0 / 3.0));
}
"#;

/// Defines a cached shader (`$source`, its function last).
macro_rules! shader {
    ($fn_name:ident, $source:expr) => {
        fn $fn_name() -> Shader {
            thread_local! {
                static S: Shader = Shader::with_libraries(
                    &[Library::Noise],
                    &format!("{COMMON}\n{}", $source),
                );
            }
            S.with(|s| s.clone())
        }
    };
}

/// The [`Property`] that animates argument `name` of `effect` (its first
/// component; [`Property::EffectArg`]`(slot, 1)` and on for a vector's
/// others). `None` when the effect has no argument by that name.
///
/// ```
/// use threers_ui::effects;
/// use threers_ui::keyframes::Keyframes;
/// use threers_math::easing::Easing;
///
/// let wipe = effects::linear_wipe(0.0, 0.0, 20.0);
/// let progress = effects::arg(&wipe, "progress").unwrap();
/// let reveal = Keyframes::new().track_eased(progress, &[(0.0, 0.0, Easing::Linear), (1.0, 1.0, Easing::CubicInOut)]);
/// assert!(reveal.duration() == 1.0);
/// ```
pub fn arg(effect: &Effect, name: &str) -> Option<Property> {
    effect
        .shader
        .slot_of(name)
        .map(|slot| Property::EffectArg(slot as u8, 0))
}

// ------------------------------------------------------------------ colour

shader!(
    levels_shader,
    r#"
fn fx_levels(p: vec2<f32>, color: vec4<f32>, input: vec2<f32>, gamma: f32, output: vec2<f32>) -> vec4<f32> {
    let c = fx_shown(color);
    let t = clamp((c - vec3<f32>(input.x)) / max(input.y - input.x, 1e-4), vec3<f32>(0.0), vec3<f32>(1.0));
    let g = pow(t, vec3<f32>(1.0 / max(gamma, 1e-3)));
    return fx_layer(mix(vec3<f32>(output.x), vec3<f32>(output.y), g), color.a);
}"#
);

/// Levels: values from `input_black` to `input_white` stretched to
/// `output_black`..`output_white`, midtones bent by `gamma` (above 1
/// brighter).
pub fn levels(
    input_black: f32,
    input_white: f32,
    gamma: f32,
    output_black: f32,
    output_white: f32,
) -> Effect {
    Effect::new(&levels_shader())
        .arg("input", [input_black, input_white])
        .arg("gamma", gamma)
        .arg("output", [output_black, output_white])
}

shader!(
    curves_shader,
    r#"
fn fx_curve(x: f32, k: vec3<f32>) -> f32 {
    // Through (0,0), (.25, .25+k.x), (.5, .5+k.y), (.75, .75+k.z), (1,1), smoothly.
    var ys = array<f32, 5>(0.0, 0.25 + k.x, 0.5 + k.y, 0.75 + k.z, 1.0);
    let f = clamp(x, 0.0, 1.0) * 4.0;
    let i = min(i32(floor(f)), 3);
    let t = f - f32(i);
    let y0 = ys[max(i - 1, 0)];
    let y1 = ys[i];
    let y2 = ys[i + 1];
    let y3 = ys[min(i + 2, 4)];
    // Catmull-Rom.
    return 0.5 * (2.0 * y1 + (-y0 + y2) * t + (2.0 * y0 - 5.0 * y1 + 4.0 * y2 - y3) * t * t + (-y0 + 3.0 * y1 - 3.0 * y2 + y3) * t * t * t);
}
fn fx_curves(p: vec2<f32>, color: vec4<f32>, bend: vec3<f32>) -> vec4<f32> {
    let c = fx_shown(color);
    return fx_layer(vec3<f32>(fx_curve(c.r, bend), fx_curve(c.g, bend), fx_curve(c.b, bend)), color.a);
}"#
);

/// Curves: shadows, midtones and highlights lifted (positive) or lowered
/// (negative) by up to a quarter, along one smooth curve.
pub fn curves(shadows: f32, midtones: f32, highlights: f32) -> Effect {
    Effect::new(&curves_shader()).arg("bend", [shadows, midtones, highlights])
}

shader!(
    tint_shader,
    r#"
fn fx_tint(p: vec2<f32>, color: vec4<f32>, dark: vec4<f32>, light: vec4<f32>, amount: f32) -> vec4<f32> {
    let c = fx_shown(color);
    let t = mix(dark.rgb, light.rgb, fx_luma(c));
    return fx_layer(mix(c, t, amount), color.a);
}"#
);

/// Tint: the picture's lightness mapped from `dark` to `light`, `amount`
/// of the way (1: all of it).
pub fn tint(dark: [f32; 4], light: [f32; 4], amount: f32) -> Effect {
    Effect::new(&tint_shader())
        .arg("dark", dark)
        .arg("light", light)
        .arg("amount", amount)
}

shader!(
    tritone_shader,
    r#"
fn fx_tritone(p: vec2<f32>, color: vec4<f32>, shadows: vec4<f32>, midtones: vec4<f32>, highlights: vec4<f32>, amount: f32) -> vec4<f32> {
    let c = fx_shown(color);
    let l = fx_luma(c);
    let t = select(mix(midtones.rgb, highlights.rgb, (l - 0.5) * 2.0), mix(shadows.rgb, midtones.rgb, l * 2.0), l < 0.5);
    return fx_layer(mix(c, t, amount), color.a);
}"#
);

/// Tritone: lightness mapped through three colours.
pub fn tritone(shadows: [f32; 4], midtones: [f32; 4], highlights: [f32; 4], amount: f32) -> Effect {
    Effect::new(&tritone_shader())
        .arg("shadows", shadows)
        .arg("midtones", midtones)
        .arg("highlights", highlights)
        .arg("amount", amount)
}

shader!(
    hue_saturation_shader,
    r#"
fn fx_hue_saturation(p: vec2<f32>, color: vec4<f32>, hue: f32, saturation: f32, lightness: f32) -> vec4<f32> {
    var h = fx_rgb_to_hsl(fx_shown(color));
    h.x = fract(h.x + hue / 360.0);
    h.y = clamp(h.y * saturation, 0.0, 1.0);
    h.z = clamp(h.z + lightness, 0.0, 1.0);
    return fx_layer(fx_hsl_to_rgb(h), color.a);
}"#
);

/// Hue turned by `hue` degrees, saturation scaled by `saturation` (0 grey,
/// 1 as it is), lightness raised by `lightness` (-1 to 1).
pub fn hue_saturation(hue: f32, saturation: f32, lightness: f32) -> Effect {
    Effect::new(&hue_saturation_shader())
        .arg("hue", hue)
        .arg("saturation", saturation)
        .arg("lightness", lightness)
}

shader!(
    brightness_contrast_shader,
    r#"
fn fx_brightness_contrast(p: vec2<f32>, color: vec4<f32>, brightness: f32, contrast: f32) -> vec4<f32> {
    let c = fx_shown(color);
    return fx_layer((c - 0.5) * contrast + 0.5 + brightness, color.a);
}"#
);

/// Brightness added (-1 to 1) and contrast scaled about the middle grey
/// (1 as it is).
pub fn brightness_contrast(brightness: f32, contrast: f32) -> Effect {
    Effect::new(&brightness_contrast_shader())
        .arg("brightness", brightness)
        .arg("contrast", contrast)
}

shader!(
    exposure_shader,
    r#"
fn fx_exposure(p: vec2<f32>, color: vec4<f32>, stops: f32, offset: f32, gamma: f32) -> vec4<f32> {
    if (color.a <= 0.0) { return color; }
    // In light, as a camera's exposure works.
    let light = ui_working(fx_shown(color)) * exp2(stops) + offset;
    let shown = pow(max(ui_display(clamp(light, vec3<f32>(0.0), vec3<f32>(1.0))), vec3<f32>(0.0)), vec3<f32>(1.0 / max(gamma, 1e-3)));
    return fx_layer(shown, color.a);
}"#
);

/// Exposure: light scaled by `stops` (each doubles it), `offset` added,
/// then `gamma` on what is shown.
pub fn exposure(stops: f32, offset: f32, gamma: f32) -> Effect {
    Effect::new(&exposure_shader())
        .arg("stops", stops)
        .arg("offset", offset)
        .arg("gamma", gamma)
}

shader!(
    invert_shader,
    r#"
fn fx_invert(p: vec2<f32>, color: vec4<f32>, amount: f32) -> vec4<f32> {
    let c = fx_shown(color);
    return fx_layer(mix(c, 1.0 - c, amount), color.a);
}"#
);

/// Colours turned to their opposites, `amount` of the way.
pub fn invert(amount: f32) -> Effect {
    Effect::new(&invert_shader()).arg("amount", amount)
}

shader!(
    posterize_shader,
    r#"
fn fx_posterize(p: vec2<f32>, color: vec4<f32>, steps: f32) -> vec4<f32> {
    let n = max(steps - 1.0, 1.0);
    return fx_layer(floor(fx_shown(color) * n + 0.5) / n, color.a);
}"#
);

/// Each channel in `steps` levels.
pub fn posterize(steps: f32) -> Effect {
    Effect::new(&posterize_shader()).arg("steps", steps)
}

shader!(
    threshold_shader,
    r#"
fn fx_threshold(p: vec2<f32>, color: vec4<f32>, level: f32) -> vec4<f32> {
    return fx_layer(vec3<f32>(step(level, fx_luma(fx_shown(color)))), color.a);
}"#
);

/// Black below `level` of lightness, white above.
pub fn threshold(level: f32) -> Effect {
    Effect::new(&threshold_shader()).arg("level", level)
}

shader!(
    black_white_shader,
    r#"
fn fx_black_white(p: vec2<f32>, color: vec4<f32>, amount: f32) -> vec4<f32> {
    let c = fx_shown(color);
    return fx_layer(mix(c, vec3<f32>(fx_luma(c)), amount), color.a);
}"#
);

/// Colour drained to grey, `amount` of the way.
pub fn black_white(amount: f32) -> Effect {
    Effect::new(&black_white_shader()).arg("amount", amount)
}

shader!(
    photo_filter_shader,
    r#"
fn fx_photo_filter(p: vec2<f32>, color: vec4<f32>, lens: vec4<f32>, density: f32) -> vec4<f32> {
    let c = fx_shown(color);
    let l = fx_luma(c);
    let f = c * mix(vec3<f32>(1.0), lens.rgb, density);
    // Keep the lightness: a filter warms or cools, it does not darken.
    return fx_layer(f * l / max(fx_luma(f), 1e-4), color.a);
}"#
);

/// A coloured filter over the lens (warm, cool), `density` 0 to 1, the
/// lightness kept.
pub fn photo_filter(filter: [f32; 4], density: f32) -> Effect {
    Effect::new(&photo_filter_shader())
        .arg("lens", filter)
        .arg("density", density)
}

shader!(
    vignette_shader,
    r#"
fn fx_vignette(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, amount: f32, radius: f32, softness: f32) -> vec4<f32> {
    // 0 at the middle, 1 at the corners.
    let d = length((p / size - 0.5) * 2.0) * 0.70710678;
    let k = 1.0 - amount * smoothstep(radius, radius + max(softness, 1e-3), d);
    return vec4<f32>(color.rgb * k, color.a);
}"#
);

/// The edges darkened, `amount` 0 to 1, from `radius` (0 the middle, 1
/// the corners) over `softness`.
pub fn vignette(amount: f32, radius: f32, softness: f32) -> Effect {
    Effect::new(&vignette_shader())
        .arg("amount", amount)
        .arg("radius", radius)
        .arg("softness", softness)
}

shader!(
    color_key_shader,
    r#"
fn fx_color_key(p: vec2<f32>, color: vec4<f32>, key: vec4<f32>, tolerance: f32, softness: f32) -> vec4<f32> {
    let d = distance(fx_shown(color), key.rgb);
    let keep = smoothstep(tolerance, tolerance + max(softness, 1e-3), d);
    return color * keep;
}"#
);

/// A colour keyed out: transparent within `tolerance` of `key`, fading
/// back in over `softness`.
pub fn color_key(key: [f32; 4], tolerance: f32, softness: f32) -> Effect {
    Effect::new(&color_key_shader())
        .arg("key", key)
        .arg("tolerance", tolerance)
        .arg("softness", softness)
}

shader!(
    channel_shift_shader,
    r#"
fn fx_channel_shift(p: vec2<f32>, color: vec4<f32>, offset: vec2<f32>) -> vec4<f32> {
    let r = layer(p + offset);
    let b = layer(p - offset);
    let a = max(max(r.a, b.a), color.a);
    return vec4<f32>(r.r, color.g, b.b, a);
}"#
);

/// Chromatic aberration: red moved by `offset` pixels, blue the other way.
pub fn channel_shift(offset: [f32; 2]) -> Effect {
    let reach = offset[0].abs().max(offset[1].abs());
    Effect::new(&channel_shift_shader())
        .arg("offset", offset)
        .overflow(reach)
}

// ------------------------------------------------------------------ stylise

shader!(
    glow_shader,
    r#"
fn fx_glow(p: vec2<f32>, color: vec4<f32>, radius: f32, intensity: f32, threshold: f32, tint: vec4<f32>) -> vec4<f32> {
    // What is brighter than `threshold`, spread and added.
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 32; i++) {
        let r = radius * sqrt((f32(i) + 0.5) / 32.0);
        let a = f32(i) * 2.39996323;
        let s = layer(p + r * vec2<f32>(cos(a), sin(a)));
        let bright = smoothstep(threshold, threshold + 0.1, fx_luma(fx_shown(s)));
        sum += s * bright;
    }
    var g = sum / 32.0 * intensity;
    if (tint.a > 0.0) { g = fx_paint(vec4<f32>(tint.rgb, clamp(tint.a * g.a, 0.0, 1.0))); }
    return min(color + g * (1.0 - color.a * 0.5), vec4<f32>(1.0));
}"#
);

/// Glow: what is brighter than `threshold` (lightness, 0 to 1) spread
/// over `radius` pixels and added, `intensity` times; in its own colour,
/// or in `tint` when its alpha is not 0.
pub fn glow(radius: f32, intensity: f32, threshold: f32, tint: [f32; 4]) -> Effect {
    Effect::new(&glow_shader())
        .arg("radius", radius)
        .arg("intensity", intensity)
        .arg("threshold", threshold)
        .arg("tint", tint)
        .overflow(radius)
}

shader!(
    outer_glow_shader,
    r#"
fn fx_outer_glow(p: vec2<f32>, color: vec4<f32>, glow: vec4<f32>, radius: f32, intensity: f32) -> vec4<f32> {
    let a = clamp(fx_disc(p, radius).a * intensity, 0.0, 1.0);
    return fx_over(color, fx_paint(vec4<f32>(glow.rgb, glow.a * a)));
}"#
);

/// A soft glow of `glow` around the shape of what the box draws.
pub fn outer_glow(glow: [f32; 4], radius: f32, intensity: f32) -> Effect {
    Effect::new(&outer_glow_shader())
        .arg("glow", glow)
        .arg("radius", radius)
        .arg("intensity", intensity)
        .overflow(radius)
}

shader!(
    outline_shader,
    r#"
fn fx_outline(p: vec2<f32>, color: vec4<f32>, stroke: vec4<f32>, width: f32) -> vec4<f32> {
    // The shape grown by `width`: the most coverage within it.
    var a = color.a;
    for (var i = 0; i < 24; i++) {
        let ang = f32(i) / 24.0 * 6.2831853;
        for (var k = 1; k <= 3; k++) {
            a = max(a, layer(p + width * f32(k) / 3.0 * vec2<f32>(cos(ang), sin(ang))).a);
        }
    }
    return fx_over(color, fx_paint(vec4<f32>(stroke.rgb, stroke.a * a)));
}"#
);

/// A line of `stroke`, `width` pixels, round the outside of what the box
/// draws (text, shapes).
pub fn outline(stroke: [f32; 4], width: f32) -> Effect {
    Effect::new(&outline_shader())
        .arg("stroke", stroke)
        .arg("width", width)
        .overflow(width + 1.0)
}

shader!(
    drop_shadow_shader,
    r#"
fn fx_drop_shadow(p: vec2<f32>, color: vec4<f32>, shadow: vec4<f32>, offset: vec2<f32>, blur: f32) -> vec4<f32> {
    let a = fx_disc(p - offset, blur).a;
    return fx_over(color, fx_paint(vec4<f32>(shadow.rgb, shadow.a * a)));
}"#
);

/// A shadow in the shape of what the box draws (not its box), moved by
/// `offset` and softened over `blur` pixels.
pub fn drop_shadow(shadow: [f32; 4], offset: [f32; 2], blur: f32) -> Effect {
    Effect::new(&drop_shadow_shader())
        .arg("shadow", shadow)
        .arg("offset", offset)
        .arg("blur", blur)
        .overflow(blur + offset[0].abs().max(offset[1].abs()))
}

shader!(
    inner_shadow_shader,
    r#"
fn fx_inner_shadow(p: vec2<f32>, color: vec4<f32>, shadow: vec4<f32>, offset: vec2<f32>, blur: f32) -> vec4<f32> {
    let outside = 1.0 - fx_disc(p - offset, blur).a;
    let s = fx_paint(vec4<f32>(shadow.rgb, shadow.a * outside * color.a));
    return vec4<f32>(s.rgb + color.rgb * (1.0 - s.a), color.a);
}"#
);

/// A shadow cast inside the shape's edge, as if it were cut out.
pub fn inner_shadow(shadow: [f32; 4], offset: [f32; 2], blur: f32) -> Effect {
    Effect::new(&inner_shadow_shader())
        .arg("shadow", shadow)
        .arg("offset", offset)
        .arg("blur", blur)
}

shader!(
    bevel_shader,
    r#"
fn fx_bevel(p: vec2<f32>, color: vec4<f32>, depth: f32, angle: f32, strength: f32) -> vec4<f32> {
    // The shape's alpha, softened, as a height: lit from `angle`.
    let d = max(depth, 1.0);
    let hx = fx_disc(p + vec2<f32>(1.0, 0.0), d).a - fx_disc(p - vec2<f32>(1.0, 0.0), d).a;
    let hy = fx_disc(p + vec2<f32>(0.0, 1.0), d).a - fx_disc(p - vec2<f32>(0.0, 1.0), d).a;
    let light = vec2<f32>(cos(angle), sin(angle));
    let shade = clamp(-dot(vec2<f32>(hx, hy), light) * d * strength, -1.0, 1.0);
    let c = fx_shown(color);
    let lit = select(mix(c, vec3<f32>(0.0), -shade), mix(c, vec3<f32>(1.0), shade), shade > 0.0);
    return fx_layer(lit, color.a);
}"#
);

/// Bevel: the shape's edges raised `depth` pixels, lit from `angle`
/// radians (0 from the right, going clockwise), highlights and shadows
/// `strength` strong.
pub fn bevel(depth: f32, angle: f32, strength: f32) -> Effect {
    Effect::new(&bevel_shader())
        .arg("depth", depth)
        .arg("angle", angle)
        .arg("strength", strength)
}

shader!(
    emboss_shader,
    r#"
fn fx_emboss(p: vec2<f32>, color: vec4<f32>, strength: f32, angle: f32) -> vec4<f32> {
    let o = vec2<f32>(cos(angle), sin(angle));
    let d = fx_luma(fx_shown(layer(p - o))) - fx_luma(fx_shown(layer(p + o)));
    return fx_layer(vec3<f32>(0.5 + d * strength), color.a);
}"#
);

/// Emboss: the picture as a grey relief, lit from `angle` radians.
pub fn emboss(strength: f32, angle: f32) -> Effect {
    Effect::new(&emboss_shader())
        .arg("strength", strength)
        .arg("angle", angle)
}

shader!(
    find_edges_shader,
    r#"
fn fx_find_edges(p: vec2<f32>, color: vec4<f32>, amount: f32) -> vec4<f32> {
    let l = fx_luma(fx_shown(layer(p - vec2<f32>(1.0, 0.0))));
    let r = fx_luma(fx_shown(layer(p + vec2<f32>(1.0, 0.0))));
    let u = fx_luma(fx_shown(layer(p - vec2<f32>(0.0, 1.0))));
    let d = fx_luma(fx_shown(layer(p + vec2<f32>(0.0, 1.0))));
    let e = clamp(length(vec2<f32>(r - l, d - u)) * amount, 0.0, 1.0);
    return fx_layer(vec3<f32>(e), color.a);
}"#
);

/// Edges found: light where the picture changes, dark where it is flat.
pub fn find_edges(amount: f32) -> Effect {
    Effect::new(&find_edges_shader()).arg("amount", amount)
}

shader!(
    sharpen_shader,
    r#"
fn fx_sharpen(p: vec2<f32>, color: vec4<f32>, amount: f32) -> vec4<f32> {
    let blur = (layer(p + vec2<f32>(1.0, 0.0)) + layer(p - vec2<f32>(1.0, 0.0)) + layer(p + vec2<f32>(0.0, 1.0)) + layer(p - vec2<f32>(0.0, 1.0))) * 0.25;
    return clamp(color + (color - blur) * amount, vec4<f32>(0.0), vec4<f32>(color.a));
}"#
);

/// Sharpen: detail pushed out of its surroundings, `amount` times.
pub fn sharpen(amount: f32) -> Effect {
    Effect::new(&sharpen_shader()).arg("amount", amount)
}

shader!(
    mosaic_shader,
    r#"
fn fx_mosaic(p: vec2<f32>, cell: f32) -> vec4<f32> {
    let c = max(cell, 1.0);
    return layer((floor(p / c) + 0.5) * c);
}"#
);

/// Mosaic: the picture in squares of `cell` pixels.
pub fn mosaic(cell: f32) -> Effect {
    Effect::new(&mosaic_shader()).arg("cell", cell)
}

shader!(
    grain_shader,
    r#"
fn fx_grain(p: vec2<f32>, color: vec4<f32>, time: f32, amount: f32, scale: f32) -> vec4<f32> {
    let n = ui_hash(floor(p / max(scale, 1.0)) + vec2<f32>(floor(time * 24.0) * 17.0, 3.0)) - 0.5;
    return fx_layer(fx_shown(color) + n * amount, color.a);
}"#
);

/// Film grain, new each frame (at 24 a second), `amount` strong, grains
/// `scale` pixels.
pub fn grain(amount: f32, scale: f32) -> Effect {
    Effect::new(&grain_shader())
        .arg("amount", amount)
        .arg("scale", scale)
}

// ------------------------------------------------------------------ generate

shader!(
    fractal_noise_shader,
    r#"
fn fx_fractal_noise(p: vec2<f32>, color: vec4<f32>, time: f32, scale: f32, speed: f32, dark: vec4<f32>, light: vec4<f32>, mix_with: f32) -> vec4<f32> {
    let q = p / max(scale, 1.0) + vec2<f32>(time * speed, time * speed * 0.6);
    let n = clamp(ui_fbm(q) * 1.4 - 0.2, 0.0, 1.0);
    let c = fx_paint(mix(dark, light, n));
    return mix(c, color * c.a, mix_with);
}"#
);

/// Fractal noise, cloud-like, drifting at `speed`, features `scale`
/// pixels, from `dark` to `light`; `mix_with` 0 replaces the box's
/// picture, 1 uses the noise as its matte.
pub fn fractal_noise(
    scale: f32,
    speed: f32,
    dark: [f32; 4],
    light: [f32; 4],
    mix_with: f32,
) -> Effect {
    Effect::new(&fractal_noise_shader())
        .arg("scale", scale)
        .arg("speed", speed)
        .arg("dark", dark)
        .arg("light", light)
        .arg("mix_with", mix_with)
}

shader!(
    cell_pattern_shader,
    r#"
fn fx_cell_pattern(p: vec2<f32>, color: vec4<f32>, time: f32, scale: f32, speed: f32, ink: vec4<f32>) -> vec4<f32> {
    let v = ui_voronoi(p / max(scale, 1.0) + vec2<f32>(time * speed));
    let edge = 1.0 - smoothstep(0.0, 0.08, v.y - v.x);
    return fx_over(fx_paint(vec4<f32>(ink.rgb, ink.a * edge)), color);
}"#
);

/// Cells: the lines between Voronoi cells of `scale` pixels, in `ink`,
/// over the picture, drifting at `speed`.
pub fn cell_pattern(scale: f32, speed: f32, ink: [f32; 4]) -> Effect {
    Effect::new(&cell_pattern_shader())
        .arg("scale", scale)
        .arg("speed", speed)
        .arg("ink", ink)
}

shader!(
    light_sweep_shader,
    r#"
fn fx_light_sweep(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, position: f32, width: f32, angle: f32, shine: vec4<f32>) -> vec4<f32> {
    // A band across the box at `position` (0 left of it, 1 right of it).
    let dir = vec2<f32>(cos(angle), sin(angle));
    let span = abs(dir.x) * size.x + abs(dir.y) * size.y + width * 2.0;
    let at = dot(p - size * 0.5, dir) + span * 0.5 - width;
    let d = abs(at - position * span);
    let k = 1.0 - smoothstep(0.0, max(width, 1.0), d);
    return min(color + fx_paint(vec4<f32>(shine.rgb, shine.a * k)) * color.a, vec4<f32>(color.a));
}"#
);

/// A light sweeping across what the box draws: a band of `width` pixels
/// at `position` (animate it 0 to 1), turned `angle` radians, in `shine`.
pub fn light_sweep(position: f32, width: f32, angle: f32, shine: [f32; 4]) -> Effect {
    Effect::new(&light_sweep_shader())
        .arg("position", position)
        .arg("width", width)
        .arg("angle", angle)
        .arg("shine", shine)
}

// ------------------------------------------------------------------ distort

shader!(
    wave_warp_shader,
    r#"
fn fx_wave_warp(p: vec2<f32>, time: f32, amplitude: f32, wavelength: f32, speed: f32, angle: f32) -> vec4<f32> {
    let dir = vec2<f32>(cos(angle), sin(angle));
    let along = dot(p, dir);
    let push = sin((along / max(wavelength, 1.0) - time * speed) * 6.2831853) * amplitude;
    return layer(p + vec2<f32>(-dir.y, dir.x) * push);
}"#
);

/// Waves running through the picture: `amplitude` pixels, `wavelength`
/// pixels apart, `speed` waves a second, travelling at `angle` radians.
pub fn wave_warp(amplitude: f32, wavelength: f32, speed: f32, angle: f32) -> Effect {
    Effect::new(&wave_warp_shader())
        .arg("amplitude", amplitude)
        .arg("wavelength", wavelength)
        .arg("speed", speed)
        .arg("angle", angle)
        .overflow(amplitude.abs())
}

shader!(
    turbulent_displace_shader,
    r#"
fn fx_turbulent_displace(p: vec2<f32>, time: f32, amount: f32, scale: f32, speed: f32) -> vec4<f32> {
    let q = p / max(scale, 1.0) + vec2<f32>(time * speed);
    let d = vec2<f32>(ui_fbm(q), ui_fbm(q + vec2<f32>(5.2, 1.3))) - 0.5;
    return layer(p + d * 2.0 * amount);
}"#
);

/// Turbulent displacement: the picture pushed about by noise of `scale`
/// pixels, up to `amount` pixels, churning at `speed`.
pub fn turbulent_displace(amount: f32, scale: f32, speed: f32) -> Effect {
    Effect::new(&turbulent_displace_shader())
        .arg("amount", amount)
        .arg("scale", scale)
        .arg("speed", speed)
        .overflow(amount.abs())
}

shader!(
    twirl_shader,
    r#"
fn fx_twirl(p: vec2<f32>, size: vec2<f32>, angle: f32, radius: f32, center: vec2<f32>) -> vec4<f32> {
    let c = center * size;
    let d = p - c;
    let r = length(d);
    let k = max(0.0, 1.0 - r / max(radius, 1.0));
    return layer(c + fx_rotate(d, -angle * k * k));
}"#
);

/// Twirl: turned `angle` radians at `center` (fractions of the box),
/// less and less out to `radius` pixels.
pub fn twirl(angle: f32, radius: f32, center: [f32; 2]) -> Effect {
    Effect::new(&twirl_shader())
        .arg("angle", angle)
        .arg("radius", radius)
        .arg("center", center)
}

shader!(
    ripple_shader,
    r#"
fn fx_ripple(p: vec2<f32>, size: vec2<f32>, time: f32, amplitude: f32, wavelength: f32, speed: f32, center: vec2<f32>) -> vec4<f32> {
    let c = center * size;
    let d = p - c;
    let r = max(length(d), 1e-3);
    let push = sin((r / max(wavelength, 1.0) - time * speed) * 6.2831853) * amplitude;
    return layer(p + d / r * push);
}"#
);

/// Ripples spreading from `center` (fractions of the box).
pub fn ripple(amplitude: f32, wavelength: f32, speed: f32, center: [f32; 2]) -> Effect {
    Effect::new(&ripple_shader())
        .arg("amplitude", amplitude)
        .arg("wavelength", wavelength)
        .arg("speed", speed)
        .arg("center", center)
        .overflow(amplitude.abs())
}

shader!(
    bulge_shader,
    r#"
fn fx_bulge(p: vec2<f32>, size: vec2<f32>, amount: f32, radius: f32, center: vec2<f32>) -> vec4<f32> {
    let c = center * size;
    let d = p - c;
    let r = length(d) / max(radius, 1.0);
    if (r >= 1.0) { return layer(p); }
    // Inside: drawn from nearer the middle (positive, a lens) or farther
    // (negative, pinched).
    let k = pow(r, 1.0 + amount) / max(r, 1e-4);
    return layer(c + d * k);
}"#
);

/// Bulge (positive `amount`) or pinch (negative) within `radius` pixels
/// of `center` (fractions of the box).
pub fn bulge(amount: f32, radius: f32, center: [f32; 2]) -> Effect {
    Effect::new(&bulge_shader())
        .arg("amount", amount)
        .arg("radius", radius)
        .arg("center", center)
}

shader!(
    polar_shader,
    r#"
fn fx_polar(p: vec2<f32>, size: vec2<f32>, amount: f32) -> vec4<f32> {
    // Rectangular to polar: the top edge wrapped round the middle.
    let d = p - size * 0.5;
    let a = (atan2(d.x, -d.y) / 6.2831853 + 0.5) * size.x;
    let r = length(d) / (min(size.x, size.y) * 0.5) * size.y;
    return layer(mix(p, vec2<f32>(a, r), amount));
}"#
);

/// Polar coordinates: the picture wrapped round its middle, `amount` of
/// the way.
pub fn polar_coordinates(amount: f32) -> Effect {
    Effect::new(&polar_shader()).arg("amount", amount)
}

shader!(
    mirror_shader,
    r#"
fn fx_mirror(p: vec2<f32>, size: vec2<f32>, angle: f32, at: f32) -> vec4<f32> {
    // Reflected across a line through the middle, `at` pixels off it.
    let n = vec2<f32>(cos(angle), sin(angle));
    let d = dot(p - size * 0.5, n) - at;
    return layer(select(p, p - 2.0 * d * n, d > 0.0));
}"#
);

/// Mirror: one side reflected onto the other across a line at `angle`
/// radians, `at` pixels from the middle.
pub fn mirror(angle: f32, at: f32) -> Effect {
    Effect::new(&mirror_shader())
        .arg("angle", angle)
        .arg("at", at)
}

shader!(
    lens_distortion_shader,
    r#"
fn fx_lens_distortion(p: vec2<f32>, size: vec2<f32>, amount: f32) -> vec4<f32> {
    let h = size * 0.5;
    let d = (p - h) / length(h);
    let r2 = dot(d, d);
    return layer(h + d * (1.0 + amount * r2) * length(h));
}"#
);

/// Lens distortion: barrel (positive `amount`) or pincushion (negative).
pub fn lens_distortion(amount: f32) -> Effect {
    Effect::new(&lens_distortion_shader()).arg("amount", amount)
}

shader!(
    motion_tile_shader,
    r#"
fn fx_motion_tile(p: vec2<f32>, size: vec2<f32>, offset: vec2<f32>, mirrored: f32) -> vec4<f32> {
    var q = p - offset;
    let cell = floor(q / size);
    q = q - cell * size;
    // Every other tile reflected, so the seams meet.
    let odd = abs(cell - 2.0 * floor(cell / 2.0)) * mirrored;
    q = mix(q, size - q, odd);
    return layer(clamp(q, vec2<f32>(0.5), size - 0.5));
}"#
);

/// The picture moved by `offset` pixels and tiled round, `mirrored`
/// reflecting every other tile.
pub fn motion_tile(offset: [f32; 2], mirrored: bool) -> Effect {
    Effect::new(&motion_tile_shader())
        .arg("offset", offset)
        .arg("mirrored", if mirrored { 1.0 } else { 0.0 })
}

// ------------------------------------------------------------------ blur

shader!(
    blur_shader,
    r#"
fn fx_blur(p: vec2<f32>, radius: f32) -> vec4<f32> {
    if (radius < 0.5) { return layer(p); }
    return fx_disc(p, radius);
}"#
);

/// Blur over a disc of `radius` pixels (animatable, unlike `filter:
/// blur()`).
pub fn blur(radius: f32) -> Effect {
    Effect::new(&blur_shader())
        .arg("radius", radius)
        .overflow(radius)
}

shader!(
    directional_blur_shader,
    r#"
fn fx_directional_blur(p: vec2<f32>, length: f32, angle: f32) -> vec4<f32> {
    let d = vec2<f32>(cos(angle), sin(angle)) * length;
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 24; i++) {
        sum += layer(p + d * (f32(i) / 23.0 - 0.5));
    }
    return sum / 24.0;
}"#
);

/// Directional (motion) blur: smeared `length` pixels along `angle`
/// radians.
pub fn directional_blur(length: f32, angle: f32) -> Effect {
    Effect::new(&directional_blur_shader())
        .arg("length", length)
        .arg("angle", angle)
        .overflow(length / 2.0)
}

shader!(
    radial_blur_shader,
    r#"
fn fx_radial_blur(p: vec2<f32>, size: vec2<f32>, amount: f32, center: vec2<f32>) -> vec4<f32> {
    let c = center * size;
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 24; i++) {
        let k = 1.0 - amount * f32(i) / 23.0;
        sum += layer(c + (p - c) * k);
    }
    return sum / 24.0;
}"#
);

/// Zoom blur toward `center` (fractions of the box), `amount` of the way
/// (0.1 is strong).
pub fn radial_blur(amount: f32, center: [f32; 2]) -> Effect {
    Effect::new(&radial_blur_shader())
        .arg("amount", amount)
        .arg("center", center)
}

shader!(
    spin_blur_shader,
    r#"
fn fx_spin_blur(p: vec2<f32>, size: vec2<f32>, angle: f32, center: vec2<f32>) -> vec4<f32> {
    let c = center * size;
    var sum = vec4<f32>(0.0);
    for (var i = 0; i < 24; i++) {
        sum += layer(c + fx_rotate(p - c, angle * (f32(i) / 23.0 - 0.5)));
    }
    return sum / 24.0;
}"#
);

/// Spin blur: smeared round `center` over `angle` radians.
pub fn spin_blur(angle: f32, center: [f32; 2]) -> Effect {
    Effect::new(&spin_blur_shader())
        .arg("angle", angle)
        .arg("center", center)
}

// ------------------------------------------------------------------ transitions

shader!(
    linear_wipe_shader,
    r#"
fn fx_linear_wipe(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, progress: f32, angle: f32, feather: f32) -> vec4<f32> {
    let dir = vec2<f32>(cos(angle), sin(angle));
    let span = abs(dir.x) * size.x + abs(dir.y) * size.y;
    let along = dot(p - size * 0.5, dir) / span + 0.5;
    let f = max(feather, 1.0) / span;
    let shown = 1.0 - smoothstep(progress * (1.0 + f) - f, progress * (1.0 + f), along);
    return color * shown;
}"#
);

/// Linear wipe: shown up to `progress` (0 nothing, 1 all) across the box
/// in the direction `angle` radians (0 left to right), edge `feather`
/// pixels soft.
pub fn linear_wipe(progress: f32, angle: f32, feather: f32) -> Effect {
    Effect::new(&linear_wipe_shader())
        .arg("progress", progress)
        .arg("angle", angle)
        .arg("feather", feather)
}

shader!(
    radial_wipe_shader,
    r#"
fn fx_radial_wipe(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, progress: f32, start: f32, feather: f32) -> vec4<f32> {
    let d = p - size * 0.5;
    let a = fract((atan2(d.x, -d.y) - start) / 6.2831853);
    let f = max(feather, 0.001);
    return color * (1.0 - smoothstep(progress * (1.0 + f) - f, progress * (1.0 + f), a));
}"#
);

/// Radial (clock) wipe: shown clockwise from `start` radians (0 straight
/// up) up to `progress` of a turn, edge `feather` of a turn soft.
pub fn radial_wipe(progress: f32, start: f32, feather: f32) -> Effect {
    Effect::new(&radial_wipe_shader())
        .arg("progress", progress)
        .arg("start", start)
        .arg("feather", feather)
}

shader!(
    iris_wipe_shader,
    r#"
fn fx_iris_wipe(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, progress: f32, center: vec2<f32>, feather: f32) -> vec4<f32> {
    let c = center * size;
    let far = length(max(c, size - c));
    let r = progress * (far + feather);
    return color * (1.0 - smoothstep(r - max(feather, 1.0), r, length(p - c)));
}"#
);

/// Iris wipe: shown inside a circle round `center` (fractions of the box)
/// that opens to the farthest corner as `progress` goes 0 to 1.
pub fn iris_wipe(progress: f32, center: [f32; 2], feather: f32) -> Effect {
    Effect::new(&iris_wipe_shader())
        .arg("progress", progress)
        .arg("center", center)
        .arg("feather", feather)
}

shader!(
    venetian_blinds_shader,
    r#"
fn fx_venetian_blinds(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, progress: f32, count: f32, angle: f32) -> vec4<f32> {
    let dir = vec2<f32>(cos(angle), sin(angle));
    let span = abs(dir.x) * size.x + abs(dir.y) * size.y;
    let along = (dot(p - size * 0.5, dir) / span + 0.5) * max(count, 1.0);
    return color * step(fract(along), progress);
}"#
);

/// Venetian blinds: `count` slats across the box (at `angle` radians),
/// each open `progress` of its width.
pub fn venetian_blinds(progress: f32, count: f32, angle: f32) -> Effect {
    Effect::new(&venetian_blinds_shader())
        .arg("progress", progress)
        .arg("count", count)
        .arg("angle", angle)
}

shader!(
    block_dissolve_shader,
    r#"
fn fx_block_dissolve(p: vec2<f32>, color: vec4<f32>, progress: f32, block: f32, seed: f32) -> vec4<f32> {
    let h = ui_hash(floor(p / max(block, 1.0)) + vec2<f32>(seed * 13.1, seed * 7.7));
    return color * step(h, progress);
}"#
);

/// Block dissolve: shown in blocks of `block` pixels, in an order set by
/// `seed`, `progress` of them.
pub fn block_dissolve(progress: f32, block: f32, seed: f32) -> Effect {
    Effect::new(&block_dissolve_shader())
        .arg("progress", progress)
        .arg("block", block)
        .arg("seed", seed)
}

shader!(
    gradient_wipe_shader,
    r#"
fn fx_gradient_wipe(p: vec2<f32>, color: vec4<f32>, progress: f32, softness: f32) -> vec4<f32> {
    // The picture's own lightness decides the order: light first.
    let l = 1.0 - fx_luma(fx_shown(color));
    let s = max(softness, 0.001);
    return color * (1.0 - smoothstep(progress * (1.0 + s) - s, progress * (1.0 + s), l));
}"#
);

/// Gradient wipe: revealed in the order of its own lightness, light parts
/// first, as `progress` goes 0 to 1.
pub fn gradient_wipe(progress: f32, softness: f32) -> Effect {
    Effect::new(&gradient_wipe_shader())
        .arg("progress", progress)
        .arg("softness", softness)
}

// ------------------------------------------------------------------ audio

shader!(
    audio_bars_shader,
    r#"
fn fx_audio_bars(p: vec2<f32>, color: vec4<f32>, size: vec2<f32>, b0: vec4<f32>, b1: vec4<f32>, b2: vec4<f32>, b3: vec4<f32>, b4: vec4<f32>, b5: vec4<f32>, ink: vec4<f32>, gap: f32) -> vec4<f32> {
    let i = clamp(i32(floor(p.x / size.x * 24.0)), 0, 23);
    var v = array<vec4<f32>, 6>(b0, b1, b2, b3, b4, b5);
    let level = clamp(v[i / 4][i % 4], 0.0, 1.0);
    let w = size.x / 24.0;
    let x = p.x - f32(i) * w;
    let inside = step(gap * 0.5, x) * step(x, w - gap * 0.5);
    let bar = step(size.y * (1.0 - level), p.y) * inside;
    return fx_over(fx_paint(vec4<f32>(ink.rgb, ink.a * bar)), color);
}"#
);

/// Audio bars: 24 levels (0 to 1, low to high frequencies) as bars across
/// the box in `ink`, `gap` pixels apart. Set them each frame from a sound's
/// spectrum with [`set_audio_bars`].
pub fn audio_bars(levels: &[f32], ink: [f32; 4], gap: f32) -> Effect {
    let mut e = Effect::new(&audio_bars_shader())
        .arg("ink", ink)
        .arg("gap", gap);
    set_audio_bars(&mut e, levels);
    e
}

/// Sets an [`audio_bars`] effect's 24 levels (missing ones are 0).
pub fn set_audio_bars(effect: &mut Effect, levels: &[f32]) {
    for k in 0..6 {
        let at = |i: usize| levels.get(k * 4 + i).copied().unwrap_or(0.0);
        effect.set(&format!("b{k}"), [at(0), at(1), at(2), at(3)]);
    }
}

/// Every effect here, by name, as built with its defaults: for galleries,
/// pickers and tests.
pub fn all() -> Vec<(&'static str, Effect)> {
    let white = [1.0, 1.0, 1.0, 1.0];
    let black = [0.0, 0.0, 0.0, 0.6];
    vec![
        ("levels", levels(0.05, 0.95, 1.0, 0.0, 1.0)),
        ("curves", curves(0.0, 0.08, 0.0)),
        (
            "tint",
            tint([0.1, 0.1, 0.3, 1.0], [1.0, 0.9, 0.7, 1.0], 1.0),
        ),
        (
            "tritone",
            tritone(
                [0.1, 0.0, 0.2, 1.0],
                [0.8, 0.3, 0.4, 1.0],
                [1.0, 0.95, 0.8, 1.0],
                1.0,
            ),
        ),
        ("hue_saturation", hue_saturation(30.0, 1.2, 0.0)),
        ("brightness_contrast", brightness_contrast(0.05, 1.2)),
        ("exposure", exposure(0.5, 0.0, 1.0)),
        ("invert", invert(1.0)),
        ("posterize", posterize(4.0)),
        ("threshold", threshold(0.5)),
        ("black_white", black_white(1.0)),
        ("photo_filter", photo_filter([1.0, 0.6, 0.2, 1.0], 0.4)),
        ("vignette", vignette(0.6, 0.6, 0.4)),
        ("color_key", color_key([0.0, 1.0, 0.0, 1.0], 0.3, 0.1)),
        ("channel_shift", channel_shift([3.0, 0.0])),
        ("glow", glow(12.0, 1.5, 0.6, [0.0; 4])),
        ("outer_glow", outer_glow([0.3, 0.6, 1.0, 1.0], 10.0, 1.5)),
        ("outline", outline(white, 3.0)),
        ("drop_shadow", drop_shadow(black, [4.0, 6.0], 8.0)),
        ("inner_shadow", inner_shadow(black, [2.0, 3.0], 4.0)),
        ("bevel", bevel(4.0, -0.8, 0.6)),
        ("emboss", emboss(2.0, 0.8)),
        ("find_edges", find_edges(4.0)),
        ("sharpen", sharpen(1.0)),
        ("mosaic", mosaic(8.0)),
        ("grain", grain(0.15, 1.5)),
        (
            "fractal_noise",
            fractal_noise(60.0, 0.2, [0.0, 0.0, 0.0, 1.0], white, 0.0),
        ),
        ("cell_pattern", cell_pattern(40.0, 0.1, white)),
        ("light_sweep", light_sweep(0.5, 30.0, 0.4, white)),
        ("wave_warp", wave_warp(6.0, 80.0, 0.5, 0.0)),
        ("turbulent_displace", turbulent_displace(8.0, 50.0, 0.3)),
        ("twirl", twirl(1.5, 120.0, [0.5, 0.5])),
        ("ripple", ripple(4.0, 30.0, 1.0, [0.5, 0.5])),
        ("bulge", bulge(0.5, 80.0, [0.5, 0.5])),
        ("polar_coordinates", polar_coordinates(1.0)),
        ("mirror", mirror(0.0, 0.0)),
        ("lens_distortion", lens_distortion(0.2)),
        ("motion_tile", motion_tile([20.0, 10.0], true)),
        ("blur", blur(6.0)),
        ("directional_blur", directional_blur(20.0, 0.0)),
        ("radial_blur", radial_blur(0.1, [0.5, 0.5])),
        ("spin_blur", spin_blur(0.2, [0.5, 0.5])),
        ("linear_wipe", linear_wipe(0.5, 0.0, 10.0)),
        ("radial_wipe", radial_wipe(0.5, 0.0, 0.02)),
        ("iris_wipe", iris_wipe(0.5, [0.5, 0.5], 10.0)),
        ("venetian_blinds", venetian_blinds(0.5, 8.0, 0.0)),
        ("block_dissolve", block_dissolve(0.5, 12.0, 1.0)),
        ("gradient_wipe", gradient_wipe(0.5, 0.1)),
        ("audio_bars", audio_bars(&[0.5; 24], white, 2.0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_effect_has_a_well_formed_signature_and_its_arguments() {
        for (name, e) in all() {
            assert!(e.shader.error().is_none(), "{name}: {:?}", e.shader.error());
            assert!(e.shader.function().starts_with("fx_"), "{name}");
        }
    }

    #[test]
    fn a_timeline_animates_an_effects_argument() {
        use crate::keyframes::Keyframes;
        use crate::timeline::Timeline;
        use threers_math::easing::Easing;
        let mut ui = crate::Ui::new();
        let root = ui.root();
        let b = ui.add_box(root, crate::style! { width: 10px; height: 10px; });
        let wipe = linear_wipe(0.0, 0.0, 4.0);
        let progress = arg(&wipe, "progress").unwrap();
        ui.set_effect(b, Some(wipe));
        let mut tl = Timeline::new();
        tl.add(
            b,
            0.0,
            Keyframes::new().track_eased(
                progress,
                &[(0.0, 0.0, Easing::Linear), (2.0, 1.0, Easing::Linear)],
            ),
        );
        tl.seek(&mut ui, 0.5);
        assert_eq!(ui.effect(b).unwrap().values()[0][0], 0.25);
        tl.seek(&mut ui, 3.0);
        assert_eq!(ui.effect(b).unwrap().values()[0][0], 1.0);
    }

    #[test]
    fn effect_arguments_are_animatable_properties() {
        let wipe = linear_wipe(0.25, 0.0, 4.0);
        assert_eq!(arg(&wipe, "progress"), Some(Property::EffectArg(0, 0)));
        assert_eq!(arg(&wipe, "feather"), Some(Property::EffectArg(2, 0)));
        assert_eq!(arg(&wipe, "nonsense"), None);
    }
}

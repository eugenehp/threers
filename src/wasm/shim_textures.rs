//! Bindings for `crate::three_shim::lights` and `crate::three_shim::textures`:
//! light direction, power conversions, shadow defaults, `SphericalHarmonics3`
//! through the scratch buffer, texture defaults and versions, colours to
//! bytes, and `VideoTexture`'s frame decisions.

use std::cell::Cell;

use js_sys::{Object, Reflect};
use wasm_bindgen::prelude::*;

use super::shim_abi::scratch;
use crate::three_shim::lights::{self as l, Sh3};
use crate::three_shim::textures::{self as t, TextureDefaults};

/// A plain object of `(name, value)` fields.
fn object(fields: &[(&str, JsValue)]) -> Object {
    let o = Object::new();
    for (key, v) in fields {
        Reflect::set(&o, &JsValue::from_str(key), v).expect("setting a field on a plain object");
    }
    o
}

// ---- Lights ----

/// `Light._lightDirection`: the light's `matrixWorld.elements` at scratch
/// 0..16, the target's at 16..32; the direction comes back at 0..3.
#[wasm_bindgen(js_name = shimLightDirection)]
pub fn shim_light_direction() {
    let s = scratch();
    let mut light = [0.0; 16];
    let mut target = [0.0; 16];
    light.copy_from_slice(&s[..16]);
    target.copy_from_slice(&s[16..32]);
    s[..3].copy_from_slice(&l::light_direction(&light, &target));
}

#[wasm_bindgen(js_name = shimPointLightPower)]
pub fn shim_point_light_power(intensity: f64) -> f64 {
    l::point_power(intensity)
}

#[wasm_bindgen(js_name = shimPointLightIntensity)]
pub fn shim_point_light_intensity(power: f64) -> f64 {
    l::point_intensity(power)
}

#[wasm_bindgen(js_name = shimSpotLightPower)]
pub fn shim_spot_light_power(intensity: f64) -> f64 {
    l::spot_power(intensity)
}

#[wasm_bindgen(js_name = shimSpotLightIntensity)]
pub fn shim_spot_light_intensity(power: f64) -> f64 {
    l::spot_intensity(power)
}

#[wasm_bindgen(js_name = shimSpotLightDefaultAngle)]
pub fn shim_spot_light_default_angle() -> f64 {
    l::SPOT_DEFAULT_ANGLE
}

#[wasm_bindgen(js_name = shimRectAreaLightPower)]
pub fn shim_rect_area_light_power(intensity: f64, width: f64, height: f64) -> f64 {
    l::rect_area_power(intensity, width, height)
}

#[wasm_bindgen(js_name = shimRectAreaLightIntensity)]
pub fn shim_rect_area_light_intensity(power: f64, width: f64, height: f64) -> f64 {
    l::rect_area_intensity(power, width, height)
}

/// A new `light.shadow.camera`'s planes, `{ left, right, top, bottom, near,
/// far }`.
#[wasm_bindgen(js_name = shimShadowCameraDefaults)]
pub fn shim_shadow_camera_defaults() -> Object {
    let fields: Vec<(&str, JsValue)> = l::SHADOW_CAMERA_KEYS
        .iter()
        .zip(l::SHADOW_CAMERA_DEFAULTS)
        .map(|(k, v)| (*k, v.into()))
        .collect();
    object(&fields)
}

/// A new `light.shadow`'s numbers: `{ mapSize, bias, normalBias, radius,
/// fitView }`, `mapSize` the side of the square map.
#[wasm_bindgen(js_name = shimShadowDefaults)]
pub fn shim_shadow_defaults() -> Object {
    object(&[
        ("mapSize", l::SHADOW_MAP_SIZE.into()),
        ("bias", 0.0.into()),
        ("normalBias", 0.0.into()),
        ("radius", l::SHADOW_RADIUS.into()),
        ("fitView", 0.0.into()),
    ])
}

thread_local! {
    static LIGHT_MAP_NEXT: Cell<f64> = const { Cell::new(1.0) };
}

/// The next id `_lightMapKey` gives a texture it hasn't seen, from 1.
#[wasm_bindgen(js_name = shimLightMapNextId)]
pub fn shim_light_map_next_id() -> f64 {
    LIGHT_MAP_NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1.0);
        id
    })
}

#[wasm_bindgen(js_name = shimLightMapKey)]
pub fn shim_light_map_key(id: f64, version: Option<f64>) -> f64 {
    l::light_map_key(id, version.unwrap_or(0.0))
}

// ---- SphericalHarmonics3: coefficients at scratch 0..27, an operand at 27.. ----

fn sh3_at(at: usize) -> Sh3 {
    let mut c = [0.0; 27];
    c.copy_from_slice(&scratch()[at..at + 27]);
    Sh3(c)
}

fn normal_at(at: usize) -> [f64; 3] {
    let s = scratch();
    [s[at], s[at + 1], s[at + 2]]
}

/// `getAt`: the normal at 27..30, the radiance back at 0..3.
#[wasm_bindgen(js_name = shimSh3GetAt)]
pub fn shim_sh3_get_at() {
    let v = sh3_at(0).get_at(normal_at(27));
    scratch()[..3].copy_from_slice(&v);
}

/// `getIrradianceAt`: the normal at 27..30, the irradiance back at 0..3.
#[wasm_bindgen(js_name = shimSh3GetIrradianceAt)]
pub fn shim_sh3_get_irradiance_at() {
    let v = sh3_at(0).get_irradiance_at(normal_at(27));
    scratch()[..3].copy_from_slice(&v);
}

/// `getBasisAt`: the normal at 0..3, the nine basis values back at 0..9.
#[wasm_bindgen(js_name = shimSh3BasisAt)]
pub fn shim_sh3_basis_at() {
    let b = Sh3::basis_at(normal_at(0));
    scratch()[..9].copy_from_slice(&b);
}

/// `add(sh)`: `sh` at 27..54, the sum back at 0..27.
#[wasm_bindgen(js_name = shimSh3Add)]
pub fn shim_sh3_add() {
    let mut a = sh3_at(0);
    a.add(&sh3_at(27));
    scratch()[..27].copy_from_slice(&a.0);
}

/// `addScaledSH(sh, s)`: `sh` at 27..54.
#[wasm_bindgen(js_name = shimSh3AddScaled)]
pub fn shim_sh3_add_scaled(s: f64) {
    let mut a = sh3_at(0);
    a.add_scaled(&sh3_at(27), s);
    scratch()[..27].copy_from_slice(&a.0);
}

/// `scale(s)`.
#[wasm_bindgen(js_name = shimSh3Scale)]
pub fn shim_sh3_scale(s: f64) {
    let mut a = sh3_at(0);
    a.scale(s);
    scratch()[..27].copy_from_slice(&a.0);
}

/// `lerp(sh, alpha)`: `sh` at 27..54.
#[wasm_bindgen(js_name = shimSh3Lerp)]
pub fn shim_sh3_lerp(alpha: f64) {
    let mut a = sh3_at(0);
    a.lerp(&sh3_at(27), alpha);
    scratch()[..27].copy_from_slice(&a.0);
}

/// `equals(sh)`: `sh` at 27..54.
#[wasm_bindgen(js_name = shimSh3Equals)]
pub fn shim_sh3_equals() -> bool {
    sh3_at(0).equals(&sh3_at(27))
}

// ---- Textures ----

fn defaults_object(d: &TextureDefaults, all: bool) -> Object {
    let mut fields: Vec<(&str, JsValue)> = vec![
        ("magFilter", d.mag_filter.into()),
        ("minFilter", d.min_filter.into()),
        ("wrapS", d.wrap_s.into()),
        ("wrapT", d.wrap_t.into()),
        ("format", d.format.into()),
        ("type", d.type_.into()),
    ];
    if let Some(r) = d.wrap_r {
        fields.push(("wrapR", r.into()));
    }
    if all {
        fields.push(("generateMipmaps", d.generate_mipmaps.into()));
        fields.push(("flipY", d.flip_y.into()));
        fields.push(("unpackAlignment", d.unpack_alignment.into()));
    }
    object(&fields)
}

/// A 2-D texture's `{ magFilter, minFilter, wrapS, wrapT, format, type }`.
#[wasm_bindgen(js_name = shimTextureDefaults)]
pub fn shim_texture_defaults() -> Object {
    defaults_object(&t::texture_defaults(), false)
}

/// A `Data3DTexture`'s settings, `FloatType` for `Float32Array` voxels.
#[wasm_bindgen(js_name = shimData3DTextureDefaults)]
pub fn shim_data3d_texture_defaults(float_voxels: bool) -> Object {
    defaults_object(&t::data3d_defaults(float_voxels), true)
}

/// `version` after `needsUpdate = true`.
#[wasm_bindgen(js_name = shimTextureNextVersion)]
pub fn shim_texture_next_version(version: Option<f64>) -> f64 {
    t::next_version(version)
}

/// The 1×1 white RGBA texel of a texture without an image.
#[wasm_bindgen(js_name = shimTextureWhitePixel)]
pub fn shim_texture_white_pixel() -> Vec<u8> {
    t::WHITE_PIXEL.to_vec()
}

#[wasm_bindgen(js_name = shimCubeTextureIsRefraction)]
pub fn shim_cube_texture_is_refraction(mapping: f64) -> bool {
    t::is_refraction(mapping)
}

#[wasm_bindgen(js_name = shimCubeTextureDefaultMapping)]
pub fn shim_cube_texture_default_mapping() -> u32 {
    t::CUBE_REFLECTION_MAPPING
}

/// `[r, g, b, a]` bytes from CSS hex (`#rgb`, `#rrggbb`, `#rrggbbaa`).
#[wasm_bindgen(js_name = shimRgba8Css)]
pub fn shim_rgba8_css(css: &str, alpha: u8) -> Vec<u8> {
    t::rgba8_from_css(css, alpha).to_vec()
}

/// `[r, g, b, a]` bytes from `0xRRGGBB`.
#[wasm_bindgen(js_name = shimRgba8Hex)]
pub fn shim_rgba8_hex(hex: f64, alpha: u8) -> Vec<u8> {
    t::rgba8_from_hex(hex as u32, alpha).to_vec()
}

/// `VideoTexture`'s GPU path for this frame: 0 fall back to a canvas, 1 make
/// a new streamed texture, 2 copy into the one it has (see
/// [`t::video_gpu_plan`]).
#[wasm_bindgen(js_name = shimVideoGpuPlan)]
pub fn shim_video_gpu_plan(
    streamed: bool,
    width: f64,
    height: f64,
    ready_state: f64,
    gpu_texture: bool,
    last_width: Option<f64>,
    last_height: Option<f64>,
) -> u8 {
    let last = [
        last_width.unwrap_or(f64::NAN),
        last_height.unwrap_or(f64::NAN),
    ];
    t::video_gpu_plan(streamed, width, height, ready_state, gpu_texture, last) as u8
}

#[wasm_bindgen(js_name = shimVideoShouldCopy)]
pub fn shim_video_should_copy(frame_callbacks: bool, fresh: bool) -> bool {
    t::video_should_copy(frame_callbacks, fresh)
}

#[wasm_bindgen(js_name = shimVideoHasFrame)]
pub fn shim_video_has_frame(ready_state: f64) -> bool {
    t::video_has_frame(ready_state)
}

/// `[width, height]` the fallback path draws a frame at.
#[wasm_bindgen(js_name = shimVideoCanvasSize)]
pub fn shim_video_canvas_size(width: f64, height: f64) -> Vec<f64> {
    t::video_canvas_size(width, height).to_vec()
}

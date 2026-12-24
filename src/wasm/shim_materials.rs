//! Bindings for `crate::three_shim::materials`: thin wrappers, one call per
//! material option set rather than one per number.
//!
//! Options are read off the JS object through [`JsOptions`]; resolved options
//! go back as plain objects in three.js's names, as `materialPreset` does.
//! Textures and uniform values are never read here: they stay JS references.

use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;

use super::WebShaderMaterial;
use crate::three_shim::materials::{self as k, Options, Value};

/// A three.js options object, read key by key (`'key' in o`, then its value).
struct JsOptions<'a>(&'a JsValue);

impl Options for JsOptions<'_> {
    fn get(&self, key: &str) -> Value {
        if !self.0.is_object() {
            return Value::Missing;
        }
        let key = JsValue::from_str(key);
        if !Reflect::has(self.0, &key).unwrap_or(false) {
            return Value::Missing;
        }
        value(&Reflect::get(self.0, &key).unwrap_or(JsValue::UNDEFINED))
    }
}

fn value(v: &JsValue) -> Value {
    if v.is_undefined() {
        Value::Undefined
    } else if v.is_null() {
        Value::Null
    } else if let Some(x) = v.as_f64() {
        Value::Number(x)
    } else if let Some(b) = v.as_bool() {
        Value::Bool(b)
    } else if Array::is_array(v) || js_sys::ArrayBuffer::is_view(v) {
        Value::Array(js_sys::Float64Array::new(v).to_vec())
    } else {
        // JavaScript's own `Number(v)`: a string such as "12" is 12. js-sys
        // deprecates `Number::new` for `Number::from`, but that takes Rust
        // numbers, not a JsValue, so nothing else converts like this.
        #[allow(deprecated)]
        let number = js_sys::Number::new(v).value_of();
        Value::Other {
            number,
            truthy: v.is_truthy(),
        }
    }
}

/// A plain object of `(name, value)` fields.
fn object(fields: &[(&str, JsValue)]) -> Object {
    let o = Object::new();
    for (key, v) in fields {
        Reflect::set(&o, &JsValue::from_str(key), v).expect("setting a field on a plain object");
    }
    o
}

fn names(keys: &[&str]) -> Array {
    keys.iter().map(|k| JsValue::from_str(k)).collect()
}

/// `_initMaterialBase`'s options over three.js's defaults; `alphaTest` and
/// `transparent` fall back to the material's own values.
#[wasm_bindgen(js_name = shimMaterialBaseOptions)]
pub fn shim_material_base_options(
    opts: &JsValue,
    alpha_test: Option<f64>,
    transparent: Option<bool>,
) -> Object {
    let b = k::BaseOptions::resolve(&JsOptions(opts), alpha_test, transparent);
    object(&[
        ("side", b.side.into()),
        ("alphaTest", b.alpha_test.into()),
        ("transparent", b.transparent.into()),
        ("clipIntersection", b.clip_intersection.into()),
        ("clipShadows", b.clip_shadows.into()),
        ("polygonOffset", b.polygon_offset.into()),
        ("polygonOffsetFactor", b.polygon_offset_factor.into()),
        ("polygonOffsetUnits", b.polygon_offset_units.into()),
        ("depthTest", b.depth_test.into()),
        ("depthWrite", b.depth_write.into()),
        ("depthFunc", b.depth_func.into()),
        ("colorWrite", b.color_write.into()),
        ("toneMapped", b.tone_mapped.into()),
        ("blending", b.blending.into()),
        ("opacity", b.opacity.into()),
        ("visible", b.visible.into()),
        ("wireframe", b.wireframe.into()),
    ])
}

/// `material.version` after `needsUpdate = true`.
#[wasm_bindgen(js_name = shimMaterialNextVersion)]
pub fn shim_material_next_version(version: f64) -> f64 {
    k::next_version(version)
}

/// The fields `Material.copy` takes.
#[wasm_bindgen(js_name = shimMaterialCopyKeys)]
pub fn shim_material_copy_keys() -> Array {
    names(&k::COPY_KEYS)
}

/// MeshPhysicalMaterial's options over three.js's defaults: its scalars
/// (`iridescenceThicknessRange` as `[min, max]`) and roughness / metalness.
#[wasm_bindgen(js_name = shimPhysicalOptions)]
pub fn shim_physical_options(opts: &JsValue) -> Object {
    let p = k::PhysicalOptions::resolve(&JsOptions(opts));
    let [tmin, tmax] = p.iridescence_thickness_range;
    object(&[
        ("roughness", p.roughness.into()),
        ("metalness", p.metalness.into()),
        ("clearcoat", p.clearcoat.into()),
        ("clearcoatRoughness", p.clearcoat_roughness.into()),
        ("ior", p.ior.into()),
        ("specularIntensity", p.specular_intensity.into()),
        ("sheen", p.sheen.into()),
        ("sheenRoughness", p.sheen_roughness.into()),
        ("iridescence", p.iridescence.into()),
        ("iridescenceIOR", p.iridescence_ior.into()),
        (
            "iridescenceThicknessRange",
            Array::of2(&tmin.into(), &tmax.into()).into(),
        ),
        ("anisotropy", p.anisotropy.into()),
        ("anisotropyRotation", p.anisotropy_rotation.into()),
        ("transmission", p.transmission.into()),
        ("thickness", p.thickness.into()),
        ("attenuationDistance", p.attenuation_distance.into()),
        ("dispersion", p.dispersion.into()),
    ])
}

/// The scalars MeshPhysicalMaterial keeps live, in `setPhysical`'s order.
#[wasm_bindgen(js_name = shimPhysicalKeys)]
pub fn shim_physical_keys() -> Array {
    names(&k::PHYSICAL_KEYS)
}

/// MeshPhysicalMaterial's own map slots.
#[wasm_bindgen(js_name = shimPhysicalMapKeys)]
pub fn shim_physical_map_keys() -> Array {
    names(&k::PHYSICAL_MAP_KEYS)
}

/// The options of `materialPreset` that are linear `[r, g, b]` colours.
#[wasm_bindgen(js_name = shimPresetColorKeys)]
pub fn shim_preset_color_keys() -> Array {
    names(&k::PRESET_COLOR_KEYS)
}

#[wasm_bindgen(js_name = shimIorToReflectivity)]
pub fn shim_ior_to_reflectivity(ior: f64) -> f64 {
    k::ior_to_reflectivity(ior)
}

#[wasm_bindgen(js_name = shimReflectivityToIor)]
pub fn shim_reflectivity_to_ior(r: f64) -> f64 {
    k::reflectivity_to_ior(r)
}

/// A glass mode's code for `setTransparencyMode`; `undefined` for anything
/// that is not one of the names.
#[wasm_bindgen(js_name = shimTransparencyMode)]
pub fn shim_transparency_mode(name: &JsValue) -> Option<u32> {
    name.as_string().and_then(|n| k::transparency_mode(&n))
}

/// AtmosphereMaterial's numeric options over its defaults.
#[wasm_bindgen(js_name = shimAtmosphereOptions)]
pub fn shim_atmosphere_options(opts: &JsValue) -> Object {
    let a = k::AtmosphereOptions::resolve(&JsOptions(opts));
    object(&[
        ("planetRadius", a.planet_radius.into()),
        ("atmosphereRadius", a.atmosphere_radius.into()),
        ("intensity", a.intensity.into()),
        ("falloff", a.falloff.into()),
        ("opacity", a.opacity.into()),
        ("airglow", a.airglow.into()),
    ])
}

/// ShaderMaterial's options onto its wasm material: `vertex` /
/// `vertexShader`, `uniforms` (an array is the raw block; three.js's
/// `{ name: { value } }` becomes named uniforms, read as `uniforms().name`),
/// `storage0`..`2`, `background`, and the pipeline flags.
#[wasm_bindgen(js_name = shimShaderMaterialApply)]
pub fn shim_shader_material_apply(sm: &mut WebShaderMaterial, opts: &JsValue) {
    let o = JsOptions(opts);
    let field = |key: &str| match o.get(key) {
        Value::Missing => JsValue::UNDEFINED,
        _ => Reflect::get(opts, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED),
    };
    let floats = |v: &JsValue| js_sys::Float32Array::new(v).to_vec();
    let vertex = [field("vertex"), field("vertexShader")]
        .into_iter()
        .find(|v| !v.is_null() && !v.is_undefined());
    let has_vertex = vertex.as_ref().is_some_and(JsValue::is_truthy);
    if let Some(src) = vertex
        .filter(JsValue::is_truthy)
        .and_then(|v| v.as_string())
    {
        sm.set_vertex(&src);
    }
    let uniforms = field("uniforms");
    if Array::is_array(&uniforms) || js_sys::ArrayBuffer::is_view(&uniforms) {
        sm.set_data(floats(&uniforms));
    } else if uniforms.is_object() {
        sm.set_named_uniforms(&uniforms);
    }
    // threers' `background: true`: the fullscreen stage, unless the material
    // brings a vertex stage of its own, and both sides, since which way the
    // one triangle winds is not the caller's concern.
    let background = o.get("background").truthy();
    if background && !has_vertex {
        sm.set_background();
    }
    for (slot, key) in k::SHADER_STORAGE_KEYS.iter().enumerate() {
        let data = field(key);
        if data.is_truthy() {
            sm.set_storage(slot as u32, floats(&data));
        }
    }
    let s = k::ShaderOptions::resolve(&o);
    if s.transparent {
        sm.set_transparent(true);
    }
    if let Some(opacity) = s.opacity {
        sm.set_opacity(opacity as f32);
    }
    if let Some(side) = s.side {
        sm.set_side(side as u32);
    } else if background {
        sm.set_side(2);
    }
    if let Some(write) = s.depth_write {
        sm.set_depth_write(write);
    }
    if s.screen_space {
        sm.set_screen_space(true);
    }
    if s.alpha_to_coverage {
        sm.set_alpha_to_coverage(true);
    }
}

/// Whether a volume upload failed only for want of a renderer.
#[wasm_bindgen(js_name = shimIsNoRendererError)]
pub fn shim_is_no_renderer_error(message: &str) -> bool {
    k::is_no_renderer_error(message)
}

/// The top two rows of a texture's uv matrix (see
/// [`k::texture_uv_rows`]): `matrix` is `Texture.matrix.elements` with
/// `matrixAutoUpdate` off, else `undefined`.
#[wasm_bindgen(js_name = shimTextureUvRows)]
#[allow(clippy::too_many_arguments)]
pub fn shim_texture_uv_rows(
    matrix: Option<Vec<f64>>,
    offset_x: f64,
    offset_y: f64,
    repeat_x: f64,
    repeat_y: f64,
    center_x: f64,
    center_y: f64,
    rotation: f64,
    flip: bool,
) -> Array {
    k::texture_uv_rows(
        matrix.as_deref(),
        [offset_x, offset_y],
        [repeat_x, repeat_y],
        [center_x, center_y],
        rotation,
        flip,
    )
    .iter()
    .map(|&x| JsValue::from_f64(x))
    .collect()
}

/// `_syncMaterialTextures`: the map slots whose uv matrix is pushed (see
/// [`k::texture_uv_sync_slots`]).
#[wasm_bindgen(js_name = shimTextureUvSyncSlots)]
pub fn shim_texture_uv_sync_slots(held: &[u8]) -> Vec<u32> {
    k::texture_uv_sync_slots(held)
}

/// `_syncMaterialTextures`: the slots whose filters and wraps are pushed (see
/// [`k::texture_filter_sync_slots`]).
#[wasm_bindgen(js_name = shimTextureFilterSyncSlots)]
pub fn shim_texture_filter_sync_slots(held: &[u8], drawn: &[u8]) -> Vec<u32> {
    k::texture_filter_sync_slots(held, drawn)
}

/// `_syncMaterialTextures`: the slots bound again (see
/// [`k::texture_rebind_slots`]).
#[wasm_bindgen(js_name = shimTextureRebindSlots)]
pub fn shim_texture_rebind_slots(uv_changed: &[u8], filters_changed: &[u8]) -> Vec<u32> {
    k::texture_rebind_slots(uv_changed, filters_changed)
}

/// `_rebindTexture`: the bound slots it binds again (see
/// [`k::texture_live_slots`]).
#[wasm_bindgen(js_name = shimTextureLiveSlots)]
pub fn shim_texture_live_slots(alive: &[u8], holds: &[u8]) -> Vec<u32> {
    k::texture_live_slots(alive, holds)
}

/// `_rebindTexture`: the bound slots it drops (see
/// [`k::texture_stale_slots`]).
#[wasm_bindgen(js_name = shimTextureStaleSlots)]
pub fn shim_texture_stale_slots(alive: &[u8], holds: &[u8]) -> Vec<u32> {
    k::texture_stale_slots(alive, holds)
}

/// The Colors every material tracks (`color`, `emissive`).
#[wasm_bindgen(js_name = shimColorSlotKeys)]
pub fn shim_color_slot_keys() -> Array {
    names(&k::COLOR_SLOT_KEYS)
}

/// The wasm setter of each of [`shim_color_slot_keys`].
#[wasm_bindgen(js_name = shimColorSlotSetters)]
pub fn shim_color_slot_setters() -> Array {
    names(&k::COLOR_SLOT_SETTERS)
}

/// How many volumes a `ShaderMaterial` binds.
#[wasm_bindgen(js_name = shimShaderVolumeSlots)]
pub fn shim_shader_volume_slots() -> usize {
    k::SHADER_VOLUME_SLOTS
}

/// `_syncVolumes`: the slots it clears (see [`k::volume_clear_slots`]).
#[wasm_bindgen(js_name = shimVolumeClearSlots)]
pub fn shim_volume_clear_slots(present: &[u8], sent: &[u8]) -> Vec<u32> {
    k::volume_clear_slots(present, sent)
}

/// `_syncVolumes`: the slots it uploads (see [`k::volume_upload_slots`]).
#[wasm_bindgen(js_name = shimVolumeUploadSlots)]
pub fn shim_volume_upload_slots(present: &[u8], same: &[u8]) -> Vec<u32> {
    k::volume_upload_slots(present, same)
}

/// Whether a volume goes up as float (see [`k::volume_is_f32`]).
#[wasm_bindgen(js_name = shimVolumeIsF32)]
pub fn shim_volume_is_f32(ty: Option<f64>, f32_data: bool) -> bool {
    k::volume_is_f32(ty, f32_data)
}

/// A byte volume's channels (see [`k::volume_channels`]).
#[wasm_bindgen(js_name = shimVolumeChannels)]
pub fn shim_volume_channels(format: Option<f64>) -> u32 {
    k::volume_channels(format)
}

/// `CubeTexture._upload`: six images, all there.
#[wasm_bindgen(js_name = shimCubeFacesReady)]
pub fn shim_cube_faces_ready(present: &[u8]) -> bool {
    crate::three_shim::textures::cube_faces_ready(present)
}

/// A cube's face size from its first image.
#[wasm_bindgen(js_name = shimCubeFaceSize)]
pub fn shim_cube_face_size(width: Option<f64>, natural_width: Option<f64>) -> f64 {
    crate::three_shim::textures::cube_face_size(
        width.unwrap_or(f64::NAN),
        natural_width.unwrap_or(f64::NAN),
    )
}

/// The faces whose `data` is taken as it is.
#[wasm_bindgen(js_name = shimCubeFaceRawSlots)]
pub fn shim_cube_face_raw_slots(has_data: &[u8], widths: &[f64], size: f64) -> Vec<u32> {
    crate::three_shim::textures::cube_face_raw_slots(has_data, widths, size)
}

/// The faces drawn through a canvas.
#[wasm_bindgen(js_name = shimCubeFaceDrawnSlots)]
pub fn shim_cube_face_drawn_slots(has_data: &[u8], widths: &[f64], size: f64) -> Vec<u32> {
    crate::three_shim::textures::cube_face_drawn_slots(has_data, widths, size)
}

/// `ShaderBackground`'s `resolution`: whether it draws through a smaller
/// target (a finite scale below 1 and above 0) rather than straight to the
/// frame.
#[wasm_bindgen(js_name = shimBackgroundScaled)]
pub fn shim_background_scaled(resolution: f64) -> bool {
    resolution.is_finite() && resolution > 0.0 && resolution < 1.0
}

/// The size of that target for a drawing buffer of `width` × `height`: each
/// side scaled and rounded, at least one pixel.
#[wasm_bindgen(js_name = shimBackgroundTargetSize)]
pub fn shim_background_target_size(width: f64, height: f64, resolution: f64) -> Vec<u32> {
    let side = |v: f64| ((v * resolution).round().max(1.0)) as u32;
    vec![side(width), side(height)]
}

//! `MeshPhysicalMaterial.preset(name, param, overrides)`: the measured presets
//! of [`crate::materials::presets`], handed to the shim as three.js-named
//! options. The values stay in Rust, so the browser and native builds cannot
//! drift apart; the shim only spreads them into an ordinary constructor call.

use crate::materials::{presets, TransparencyMode};
use crate::math::Color;
use wasm_bindgen::prelude::*;

/// A preset as `MeshPhysicalMaterial` options: three.js's names, colours as
/// linear `[r, g, b]` (the shim's working space, so no conversion), and
/// threers's `transparencyMode`. Every physical field is set, not only the
/// ones the preset changed, so the result is the Rust preset exactly rather
/// than the preset over three.js's defaults.
#[wasm_bindgen(js_name = materialPreset)]
pub fn material_preset(name: &str, param: Option<f32>) -> Result<js_sys::Object, JsError> {
    let m = presets::by_name(name, param).ok_or_else(|| {
        JsError::new(&format!(
            "MeshPhysicalMaterial.preset: no preset '{name}' (one of {})",
            presets::NAMES.join(", ")
        ))
    })?;
    let o = js_sys::Object::new();
    let set = |key: &str, v: JsValue| {
        js_sys::Reflect::set(&o, &JsValue::from_str(key), &v)
            .expect("setting a field on a plain object");
    };
    let num = |key: &str, v: f32| set(key, JsValue::from_f64(v as f64));
    let rgb = |key: &str, c: Color| {
        set(
            key,
            js_sys::Array::of3(
                &(c.r as f64).into(),
                &(c.g as f64).into(),
                &(c.b as f64).into(),
            )
            .into(),
        )
    };
    rgb("color", m.color);
    num("metalness", m.metalness);
    num("roughness", m.roughness);
    num("clearcoat", m.clearcoat);
    num("clearcoatRoughness", m.clearcoat_roughness);
    num("ior", m.ior);
    num("specularIntensity", m.specular_intensity);
    rgb("specularColor", m.specular_color);
    num("sheen", m.sheen);
    rgb("sheenColor", m.sheen_color);
    num("sheenRoughness", m.sheen_roughness);
    num("iridescence", m.iridescence);
    num("iridescenceIOR", m.iridescence_ior);
    let [tmin, tmax] = m.iridescence_thickness_range;
    set(
        "iridescenceThicknessRange",
        js_sys::Array::of2(&(tmin as f64).into(), &(tmax as f64).into()).into(),
    );
    num("anisotropy", m.anisotropy);
    num("anisotropyRotation", m.anisotropy_rotation);
    num("transmission", m.transmission);
    num("thickness", m.thickness);
    num("dispersion", m.dispersion);
    rgb("attenuationColor", m.attenuation_color);
    // f32::INFINITY (no absorption) arrives as JavaScript's Infinity, which is
    // three.js's default for it too.
    num("attenuationDistance", m.attenuation_distance);
    let mode = match m.transparency {
        TransparencyMode::Blend => "blend",
        TransparencyMode::Glass => "glass",
        TransparencyMode::Oit => "oit",
        TransparencyMode::Refract => "refract",
    };
    set("transparencyMode", JsValue::from_str(mode));
    Ok(o)
}

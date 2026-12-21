//! Bindings for `crate::three_shim::postfx`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use wasm_bindgen::prelude::*;

use super::postfx::{from_js, kind_name, WebEffectComposer, WebPass};
use crate::postprocessing::ParamValue;
use crate::three_shim::postfx::{self as k, Kind, Param};

/// A number, a boolean as 0 / 1, or `None` for `undefined`, `null` and
/// anything else (a string goes through `Number`, as `Number(v)` would).
fn number(v: &JsValue) -> Option<f64> {
    if v.is_undefined() || v.is_null() {
        return None;
    }
    if let Some(b) = v.as_bool() {
        return Some(b as u8 as f64);
    }
    Some(
        v.as_f64()
            .unwrap_or_else(|| js_sys::Number::from(v.clone()).value_of()),
    )
}

fn put(pass: &WebPass, p: &Param, x: f64) -> bool {
    let v = match p.kind {
        Kind::Bool => ParamValue::Bool(x != 0.0),
        _ => ParamValue::Float(x as f32),
    };
    pass.with(|q| q.set(p.to, v))
}

/// `new X(...args)` for the shim's class `class`: the arguments in the
/// order of its table entry, `undefined` and `null` taking the defaults.
/// `undefined` for a class the table does not have.
#[wasm_bindgen(js_name = shimPassNew)]
pub fn shim_pass_new(class: &str, args: js_sys::Array) -> Option<WebPass> {
    let spec = k::spec(class)?;
    let raw: Vec<Option<f64>> = args.iter().map(|v| number(&v)).collect();
    Some(WebPass::from_box(k::build(spec, &k::args(spec, &raw))))
}

/// Set one property of a table group by the shim's name (renamed, ranged,
/// skipped when falsy as the table says); a name the group does not have
/// goes to the pass as it is.
#[wasm_bindgen(js_name = shimPassSet)]
pub fn shim_pass_set(pass: &WebPass, class: &str, group: &str, name: &str, value: JsValue) -> bool {
    match k::param(class, group, name) {
        Some(p) => match p.resolve(number(&value), false) {
            Some(x) => put(pass, p, x),
            None => false,
        },
        None => from_js(&value).is_some_and(|v| pass.with(|q| q.set(name, v))),
    }
}

/// Set a table group from an object (`options`, `params`, three.js's
/// `aoParameters` / `pdParameters`): the entries it has, and for a group of
/// destructured options the defaults of those it lacks.
#[wasm_bindgen(js_name = shimPassApply)]
pub fn shim_pass_apply(pass: &WebPass, class: &str, group: &str, values: JsValue) {
    let Some(g) = k::spec(class).and_then(|s| k::group(s, group)) else {
        return;
    };
    for p in g.params {
        let v = js_sys::Reflect::get(&values, &p.name.into()).unwrap_or(JsValue::UNDEFINED);
        if let Some(x) = p.resolve(number(&v), g.defaults) {
            put(pass, p, x);
        }
    }
}

/// Set every number or boolean of `values` the pass has a parameter for
/// (HalftonePass's `params`).
#[wasm_bindgen(js_name = shimPassAssign)]
pub fn shim_pass_assign(pass: &WebPass, values: JsValue) {
    let names: Vec<&str> = pass.with(|q| q.params().iter().map(|p| p.name).collect());
    for name in names {
        let v = js_sys::Reflect::get(&values, &name.into()).unwrap_or(JsValue::UNDEFINED);
        if v.as_f64().is_some() || v.as_bool().is_some() {
            let _ = from_js(&v).map(|v| pass.with(|q| q.set(name, v)));
        }
    }
}

/// The shim's names in a table group (SAOPass's `params` keys).
#[wasm_bindgen(js_name = shimPassGroupNames)]
pub fn shim_pass_group_names(class: &str, group: &str) -> js_sys::Array {
    k::spec(class)
        .and_then(|s| k::group(s, group))
        .map(|g| g.params.iter().map(|p| JsValue::from_str(p.name)).collect())
        .unwrap_or_default()
}

/// `pass.setSize(width, height)`, at least 1×1; for a class whose table
/// entry names a texel-size parameter (FXAAPass's `resolution`), that too.
#[wasm_bindgen(js_name = shimPassSetSize)]
pub fn shim_pass_set_size(pass: &WebPass, class: &str, width: f64, height: f64) {
    let (w, h) = k::pass_size(width, height);
    pass.set_size(w, h);
    if let Some(name) = k::spec(class).and_then(|s| s.texel_size) {
        let v = ParamValue::Floats(vec![1.0 / w as f32, 1.0 / h as f32]);
        pass.with(|q| q.set(name, v));
    }
}

/// LUTPass's `lut`: `size`³ texels of any typed array, bytes scaled to
/// [0, 1]; none clears it.
#[wasm_bindgen(js_name = shimPassSetLut)]
pub fn shim_pass_set_lut(pass: &WebPass, size: f64, data: JsValue) -> bool {
    let size = if size.is_finite() && size > 0.0 {
        size as u32
    } else {
        0
    };
    let bytes = data.is_instance_of::<js_sys::Uint8Array>()
        || data.is_instance_of::<js_sys::Uint8ClampedArray>();
    let texels = if data.is_object() {
        js_sys::Float32Array::new(&data).to_vec()
    } else {
        Vec::new()
    };
    let scale = if bytes { 1.0 / 255.0 } else { 1.0 };
    match k::lut_rgba(size, &texels, scale) {
        Some(rgba) => pass.set_lut(size, Some(rgba)),
        None => pass.set_lut(0, None),
    }
}

/// `[{ name, kind, uniform, get, set }]`: `paramSchema` with how the shim
/// reads and writes each one ([`k::accessor_modes`]).
#[wasm_bindgen(js_name = shimPassSchema)]
pub fn shim_pass_schema(pass: &WebPass) -> js_sys::Array {
    let out = js_sys::Array::new();
    for info in pass.with(|q| q.params()) {
        let kind = kind_name(info.kind);
        let (get, set) = k::accessor_modes(kind);
        let o = js_sys::Object::new();
        for (key, v) in [
            ("name", JsValue::from_str(info.name)),
            ("kind", kind.into()),
            ("uniform", info.uniform.into()),
            ("get", get.into()),
            ("set", set.into()),
        ] {
            let _ = js_sys::Reflect::set(&o, &key.into(), &v);
        }
        out.push(&o);
    }
    out
}

/// `composer.setSize(width, height)`, at least 1×1.
#[wasm_bindgen(js_name = shimComposerSetSize)]
pub fn shim_composer_set_size(composer: &mut WebEffectComposer, width: f64, height: f64) {
    let (w, h) = k::pass_size(width, height);
    composer.set_size(w, h);
}

/// `isLastEnabledPass(index)` over the passes' `enabled` flags.
#[wasm_bindgen(js_name = shimComposerIsLastEnabled)]
pub fn shim_composer_is_last_enabled(enabled: js_sys::Array, index: u32) -> bool {
    let e: Vec<bool> = enabled.iter().map(|v| v.is_truthy()).collect();
    k::is_last_enabled(&e, index as usize)
}

/// The composer's slots ([`k::slots`]) for the scene and camera ids of each
/// reference (`NaN` for none): `{ scene, camera, scenes, cameras, pairs,
/// fur, cameras4, arity }`, index arrays into the references.
#[wasm_bindgen(js_name = shimComposerSlots)]
pub fn shim_composer_slots(scene_ids: Vec<f64>, camera_ids: Vec<f64>) -> js_sys::Object {
    let s = k::slots(&scene_ids, &camera_ids);
    let o = js_sys::Object::new();
    let arity = k::render_arity(&s);
    for (key, v) in [
        ("scene", &s.scene),
        ("camera", &s.camera),
        ("scenes", &s.scenes),
        ("cameras", &s.cameras),
        ("pairs", &s.pairs),
        ("fur", &s.fur),
        ("cameras4", &s.cameras4),
    ] {
        let a = js_sys::Uint32Array::from(v.as_slice());
        let _ = js_sys::Reflect::set(&o, &key.into(), &a);
    }
    let _ = js_sys::Reflect::set(&o, &"arity".into(), &(arity as u32).into());
    o
}

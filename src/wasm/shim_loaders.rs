//! Bindings for `crate::three_shim::loaders`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.

use crate::three_shim::loaders as l;
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;

/// `LoaderUtils.resolveURL(url, path)`: `url` not a string gives ''; `path`
/// as JavaScript's `String(path)`.
#[wasm_bindgen(js_name = shimResolveUrl)]
pub fn shim_resolve_url(url: JsValue, path: &str) -> String {
    match url.as_string() {
        Some(url) => l::resolve_url(&url, path),
        None => String::new(),
    }
}

/// `GLTFLoader.load`'s resource path.
#[wasm_bindgen(js_name = shimGltfResourcePath)]
pub fn shim_gltf_resource_path(resource_path: &str, path: &str, url: &str) -> String {
    l::gltf_resource_path(resource_path, path, url)
}

/// `MTLLoader.parse(text)`'s materials, in order: `{ name, color }` and,
/// when the file gives them, `specular` (`{ r, g, b }`), `shininess`,
/// `opacity` and `mapKd`.
#[wasm_bindgen(js_name = shimParseMtl)]
pub fn shim_parse_mtl(text: &str) -> Array {
    let set = |o: &Object, k: &str, v: JsValue| {
        Reflect::set(o, &JsValue::from_str(k), &v).expect("setting a field on a plain object");
    };
    l::parse_mtl(text)
        .into_iter()
        .map(|m| {
            let o = Object::new();
            set(&o, "name", m.name.into());
            set(&o, "color", m.color.into());
            if let Some([r, g, b]) = m.specular {
                let s = Object::new();
                set(&s, "r", r.into());
                set(&s, "g", g.into());
                set(&s, "b", b.into());
                set(&o, "specular", s.into());
            }
            if let Some(v) = m.shininess {
                set(&o, "shininess", v.into());
            }
            if let Some(v) = m.opacity {
                set(&o, "opacity", v.into());
            }
            if let Some(v) = m.map_kd {
                set(&o, "mapKd", v.into());
            }
            JsValue::from(o)
        })
        .collect()
}

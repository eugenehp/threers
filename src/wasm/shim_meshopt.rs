//! meshoptimizer's buffer decoding for the shim's `MeshoptDecoder`, by
//! `crate::loaders::meshopt` (the decoder the glTF loader already uses): no
//! second wasm module to fetch and instantiate, as meshoptimizer's own
//! `meshopt_decoder.module.js` was.
#![allow(non_snake_case)]

use crate::loaders::meshopt::{decode, Filter, Mode};
use wasm_bindgen::prelude::*;

/// `count` elements of `stride` bytes from `source`; `mode` and `filter` as
/// glTF's EXT_meshopt_compression names them (`"ATTRIBUTES"`,
/// `"TRIANGLES"`, `"INDICES"`; `"NONE"`, `"OCTAHEDRAL"`, `"QUATERNION"`,
/// `"EXPONENTIAL"`, `"COLOR"`). The decoded bytes.
#[wasm_bindgen]
pub fn shimMeshoptDecode(
    count: u32,
    stride: u32,
    source: &[u8],
    mode: &str,
    filter: &str,
) -> Result<Vec<u8>, JsError> {
    let mode = match mode {
        "ATTRIBUTES" => Mode::Attributes,
        "TRIANGLES" => Mode::Triangles,
        "INDICES" => Mode::Indices,
        _ => {
            return Err(JsError::new(&format!(
                "MeshoptDecoder: unknown mode {mode}"
            )))
        }
    };
    decode(
        count as usize,
        stride as usize,
        source,
        mode,
        Filter::parse(filter),
    )
    .map_err(|e| JsError::new(&format!("MeshoptDecoder: {e:?}")))
}

//! `computeVertexNormals` straight from a position attribute as it is stored
//! (any typed array, interleaved, normalized or half-float): its values made
//! and the normals computed in one call, where the glue used to bring the
//! packed `f32` values out of wasm (`shimAttrPacked*`) only to pass them back
//! in to `shimGeomComputeVertexNormals`. The same values, so the same normals.
#![allow(non_snake_case)]

use crate::three_shim::geometry::{self as g, ArrayKind, Layout};
use wasm_bindgen::prelude::*;

macro_rules! normals_from_attribute {
    ($($t:ty: $name:ident;)*) => {$(
        /// Normals into `normals` (packed f32, 3 a vertex) from the position
        /// attribute `a` with its layout (item size, stride, offset, count,
        /// normalized, `ArrayKind` code). Not indexed when `index` is
        /// `undefined`.
        #[wasm_bindgen]
        pub fn $name(
            a: &[$t],
            item_size: u32,
            stride: u32,
            offset: u32,
            count: f64,
            normalized: bool,
            kind: u32,
            index: Option<Vec<u32>>,
            normals: &mut [f32],
        ) -> Result<(), JsError> {
            let kind = ArrayKind::from_code(kind).ok_or_else(|| JsError::new(g::INVALID_COMPONENT))?;
            let l = Layout { item_size: item_size as usize, stride: stride as usize, offset: offset as usize, count, normalized, kind };
            let positions: Vec<f32> = g::values(a, &l).map_err(JsError::new)?;
            g::compute_vertex_normals(&positions, item_size as usize, index.as_deref(), normals);
            Ok(())
        }
    )*};
}

normals_from_attribute! {
    f32: shimGeomComputeVertexNormalsAttrF32;
    i8: shimGeomComputeVertexNormalsAttrI8;
    u8: shimGeomComputeVertexNormalsAttrU8;
    i16: shimGeomComputeVertexNormalsAttrI16;
    u16: shimGeomComputeVertexNormalsAttrU16;
    i32: shimGeomComputeVertexNormalsAttrI32;
    u32: shimGeomComputeVertexNormalsAttrU32;
}

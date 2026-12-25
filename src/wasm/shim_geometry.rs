//! Bindings for `crate::three_shim::geometry`: thin wrappers, numbers through
//! `super::shim_abi::scratch()` where a kernel takes or returns more than a few.
//!
//! Attribute kernels come once per typed-array element type (`F32`, `F64`,
//! `I8`, `U8`, `I16`, `U16`, `I32`, `U32` suffixes; a `Uint8ClampedArray`
//! goes through `U8`, a `Float16BufferAttribute` through `U16`) and take the
//! array as a slice, then its layout: item size, stride, offset, count,
//! normalized and the `ArrayKind` code. The glue picks the one for its array
//! by constructor. Matrices for `shimAttrTransform*` sit at scratch slot 0.
#![allow(non_snake_case)]

use super::shim_abi::scratch;
use super::WebBufferGeometry;
use crate::three_shim::geometry::{
    self as g, primitives, utils as gu, ArrayKind, Layout, Transform,
};
use js_sys::Array;
use wasm_bindgen::prelude::*;

fn err(e: &str) -> JsError {
    JsError::new(e)
}

fn layout(
    item_size: u32,
    stride: u32,
    offset: u32,
    count: f64,
    normalized: bool,
    kind: u32,
) -> Result<Layout, JsError> {
    let kind = ArrayKind::from_code(kind).ok_or_else(|| err(g::INVALID_COMPONENT))?;
    Ok(Layout {
        item_size: item_size as usize,
        stride: stride as usize,
        offset: offset as usize,
        count,
        normalized,
        kind,
    })
}

macro_rules! attr_kernels {
    ($($t:ty: $transform:ident $normalize:ident $gather:ident $packed:ident $values:ident $scatter:ident $expand:ident;)*) => {$(
        /// `applyMatrix3/4`, `applyNormalMatrix`, `transformDirection` (`op`
        /// 0–3) in place; the matrix at scratch slot 0.
        #[wasm_bindgen]
        pub fn $transform(a: &mut [$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32, op: u32) -> Result<(), JsError> {
            let l = layout(item_size, stride, offset, count, normalized, kind)?;
            let op = Transform::from_code(op).ok_or_else(|| err("unknown transform"))?;
            let m: [f64; 16] = scratch()[..16].try_into().unwrap();
            g::attr_transform(a, &l, op, &m).map_err(err)
        }
        /// `normalizeNormals` in place.
        #[wasm_bindgen]
        pub fn $normalize(a: &mut [$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32) -> Result<(), JsError> {
            g::normalize_normals(a, &layout(item_size, stride, offset, count, normalized, kind)?).map_err(err)
        }
        /// The raw elements, packed.
        #[wasm_bindgen]
        pub fn $gather(a: &[$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32) -> Result<Vec<$t>, JsError> {
            Ok(g::gather(a, &layout(item_size, stride, offset, count, normalized, kind)?))
        }
        /// The values, packed, as `f32`.
        #[wasm_bindgen]
        pub fn $packed(a: &[$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32) -> Result<Vec<f32>, JsError> {
            g::values(a, &layout(item_size, stride, offset, count, normalized, kind)?).map_err(err)
        }
        /// The values, packed, as `f64`.
        #[wasm_bindgen]
        pub fn $values(a: &[$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32) -> Result<Vec<f64>, JsError> {
            g::values(a, &layout(item_size, stride, offset, count, normalized, kind)?).map_err(err)
        }
        /// Packed `src` written through the setters.
        #[wasm_bindgen]
        pub fn $scatter(a: &mut [$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32, src: &[f32]) -> Result<(), JsError> {
            g::scatter(a, &layout(item_size, stride, offset, count, normalized, kind)?, src).map_err(err)
        }
        /// `toNonIndexed`: the raw elements of each vertex of `index`.
        #[wasm_bindgen]
        pub fn $expand(a: &[$t], item_size: u32, stride: u32, offset: u32, count: f64, normalized: bool, kind: u32, index: &[u32]) -> Result<Vec<$t>, JsError> {
            Ok(g::expand(a, &layout(item_size, stride, offset, count, normalized, kind)?, index))
        }
    )*};
}

attr_kernels! {
    f32: shimAttrTransformF32 shimAttrNormalizeF32 shimAttrGatherF32 shimAttrPackedF32 shimAttrValuesF32 shimAttrScatterF32 shimAttrExpandF32;
    f64: shimAttrTransformF64 shimAttrNormalizeF64 shimAttrGatherF64 shimAttrPackedF64 shimAttrValuesF64 shimAttrScatterF64 shimAttrExpandF64;
    i8: shimAttrTransformI8 shimAttrNormalizeI8 shimAttrGatherI8 shimAttrPackedI8 shimAttrValuesI8 shimAttrScatterI8 shimAttrExpandI8;
    u8: shimAttrTransformU8 shimAttrNormalizeU8 shimAttrGatherU8 shimAttrPackedU8 shimAttrValuesU8 shimAttrScatterU8 shimAttrExpandU8;
    i16: shimAttrTransformI16 shimAttrNormalizeI16 shimAttrGatherI16 shimAttrPackedI16 shimAttrValuesI16 shimAttrScatterI16 shimAttrExpandI16;
    u16: shimAttrTransformU16 shimAttrNormalizeU16 shimAttrGatherU16 shimAttrPackedU16 shimAttrValuesU16 shimAttrScatterU16 shimAttrExpandU16;
    i32: shimAttrTransformI32 shimAttrNormalizeI32 shimAttrGatherI32 shimAttrPackedI32 shimAttrValuesI32 shimAttrScatterI32 shimAttrExpandI32;
    u32: shimAttrTransformU32 shimAttrNormalizeU32 shimAttrGatherU32 shimAttrPackedU32 shimAttrValuesU32 shimAttrScatterU32 shimAttrExpandU32;
}

/// `getX` and friends: the raw element `raw` of an array of `kind` as three.js
/// reads it.
#[wasm_bindgen]
pub fn shimAttrDecode(raw: f64, kind: u32, normalized: bool) -> Result<f64, JsError> {
    let kind = ArrayKind::from_code(kind).ok_or_else(|| err(g::INVALID_COMPONENT))?;
    g::decode(raw, kind, normalized).map_err(err)
}

/// `setX` and friends: what to store for `v`.
#[wasm_bindgen]
pub fn shimAttrEncode(v: f64, kind: u32, normalized: bool) -> Result<f64, JsError> {
    let kind = ArrayKind::from_code(kind).ok_or_else(|| err(g::INVALID_COMPONENT))?;
    g::encode(v, kind, normalized).map_err(err)
}

/// A `BufferAttribute`'s (`truncate`) or `InterleavedBuffer`'s count.
#[wasm_bindgen]
pub fn shimAttrItemCount(len: f64, item_size: f64, truncate: bool) -> f64 {
    g::item_count(len, item_size, truncate)
}

/// `version + 1`: `needsUpdate` and the geometry's change counters.
#[wasm_bindgen]
pub fn shimNextVersion(v: f64) -> f64 {
    v + 1.0
}

/// `computeVertexNormals` into `normals` (packed f32, 3 a vertex) from packed
/// positions. Not indexed when `index` is `undefined`.
#[wasm_bindgen]
pub fn shimGeomComputeVertexNormals(
    positions: &[f32],
    item_size: u32,
    index: Option<Vec<u32>>,
    normals: &mut [f32],
) {
    g::compute_vertex_normals(positions, item_size as usize, index.as_deref(), normals);
}

/// The same from `f64` positions (a Float64Array position attribute).
#[wasm_bindgen]
pub fn shimGeomComputeVertexNormalsF64(
    positions: &[f64],
    item_size: u32,
    index: Option<Vec<u32>>,
    normals: &mut [f32],
) {
    g::compute_vertex_normals(positions, item_size as usize, index.as_deref(), normals);
}

/// `computeTangents` into `tangents` (packed f32, 4 a vertex); `groups` is
/// `start, count` pairs.
#[wasm_bindgen]
pub fn shimGeomComputeTangents(
    positions: &[f64],
    normals: &[f64],
    uvs: &[f64],
    index: &[u32],
    groups: &[u32],
    tangents: &mut [f32],
) {
    g::compute_tangents(positions, normals, uvs, index, groups, tangents);
}

/// `_triangleCount`: `index_len` undefined when not indexed.
#[wasm_bindgen]
pub fn shimGeomTriangleCount(index_len: Option<f64>, position_len: f64, item_size: f64) -> f64 {
    g::triangle_count(index_len, position_len, item_size)
}

/// `setPolygons`' check; throws three.js-style messages.
#[wasm_bindgen]
pub fn shimGeomCheckPolygons(counts: &[u32], triangles: f64) -> Result<(), JsError> {
    g::check_polygons(counts, triangles).map_err(|e| err(&e))
}

#[wasm_bindgen]
pub fn shimGeomMergeLength(len: f64, other_len: f64, other_item_size: f64, offset: f64) -> f64 {
    g::merge_length(len, other_len, other_item_size, offset)
}

#[wasm_bindgen]
pub fn shimGeomInferQuadsAngle() -> f64 {
    g::infer_quads_angle()
}

#[wasm_bindgen]
pub fn shimGeomSegments(n: f64) -> f64 {
    g::segments(n)
}

#[wasm_bindgen]
pub fn shimGeomQuadCorners() -> Vec<f64> {
    g::QUAD_CORNERS.to_vec()
}

/// `_extrudeCustomUVs`' plan for the `UVGenerator` calls; see
/// `primitives::extrude_uv_plan`.
#[wasm_bindgen]
pub fn shimGeomExtrudeUvPlan(face_kinds: &[u8]) -> Vec<u32> {
    primitives::extrude_uv_plan(face_kinds)
}

/// `ParametricGeometry`'s `func` calls: every `u`, then every `v`, then every
/// call's target (0 = the point's vector, 1 = the neighbours').
#[wasm_bindgen]
pub fn shimGeomParametricSamples(slices: f64, stacks: f64) -> Vec<f64> {
    primitives::parametric_samples(slices, stacks)
}

/// `ParametricGeometry` from the points `func` gave, xyz each.
#[wasm_bindgen]
pub fn shimGeomParametric(points: &[f64], slices: f64, stacks: f64) -> WebBufferGeometry {
    let p = primitives::parametric(points, slices, stacks);
    let mut geometry = crate::BufferGeometry::new();
    geometry
        .set_attribute("position", crate::BufferAttribute::new(p.positions, 3))
        .set_attribute("normal", crate::BufferAttribute::new(p.normals, 3))
        .set_attribute("uv", crate::BufferAttribute::new(p.uvs, 2))
        .set_index(p.index);
    WebBufferGeometry {
        inner: std::sync::Arc::new(geometry),
    }
}

/// `ParametricGeometry`'s default surface's `z`.
#[wasm_bindgen]
pub fn shimGeomParametricDefault(u: f64, v: f64) -> f64 {
    primitives::parametric_default_z(u, v)
}

#[wasm_bindgen]
pub fn shimGeomRoundedBoxDivisions(segments: f64) -> f64 {
    primitives::rounded_box_divisions(segments)
}

#[wasm_bindgen]
pub fn shimGeomRoundedBoxSegments(segments: f64) -> f64 {
    primitives::rounded_box_segments(segments)
}

// ---- the add-ons' array work (`three_shim::geometry::utils`) ----

fn put3(v: [f64; 3]) {
    scratch()[..3].copy_from_slice(&v);
}

/// `ParametricGeometries.klein(u, v)`, at scratch 0..3.
#[wasm_bindgen]
pub fn shimGeomKlein(u: f64, v: f64) {
    put3(gu::klein(u, v));
}

/// `ParametricGeometries.mobius(u, t)`, at scratch 0..3.
#[wasm_bindgen]
pub fn shimGeomMobius(u: f64, t: f64) {
    put3(gu::mobius(u, t));
}

/// `ParametricGeometries.plane(width, height)(u, v)`, at scratch 0..3.
#[wasm_bindgen]
pub fn shimGeomPlane(width: f64, height: f64, u: f64, v: f64) {
    put3(gu::plane(width, height, u, v));
}

/// Entry `i` of a JS array of typed arrays (or undefined), as `f32`s.
fn f32s(a: &Array, i: u32) -> Option<Vec<f32>> {
    let v = a.get(i);
    (!v.is_undefined() && !v.is_null()).then(|| js_sys::Float32Array::new(&v).to_vec())
}

fn f64s(v: &JsValue) -> Option<Vec<f64>> {
    (!v.is_undefined() && !v.is_null()).then(|| js_sys::Float64Array::new(v).to_vec())
}

/// `BufferGeometryUtils.mergeGeometries`: per geometry its packed position,
/// normal and uv arrays and its index (each undefined where it has none);
/// back come `[position, normal, uv, index]`.
#[wasm_bindgen]
pub fn shimGeomMerge(positions: Array, normals: Array, uvs: Array, indices: Array) -> Array {
    let parts: Vec<gu::MergePart> = (0..positions.length())
        .map(|i| gu::MergePart {
            position: f32s(&positions, i).unwrap_or_default(),
            normal: f32s(&normals, i),
            uv: f32s(&uvs, i),
            index: f64s(&indices.get(i)),
        })
        .collect();
    let m = gu::merge_geometries(&parts);
    let out = Array::new();
    out.push(&js_sys::Float32Array::from(&m.position[..]));
    out.push(&js_sys::Float32Array::from(&m.normal[..]));
    out.push(&js_sys::Float32Array::from(&m.uv[..]));
    out.push(&js_sys::Float64Array::from(&m.index[..]));
    out
}

/// `mergeAttributes`: the arrays end to end.
#[wasm_bindgen]
pub fn shimGeomConcat(parts: Array) -> Vec<f64> {
    let parts: Vec<Vec<f64>> = parts.iter().map(|p| f64s(&p).unwrap_or_default()).collect();
    gu::concat(&parts)
}

/// `interleaveAttributes`: each attribute's packed elements and item size;
/// back come an offset per attribute, the stride, then the buffer.
#[wasm_bindgen]
pub fn shimGeomInterleave(parts: Array, item_sizes: &[u32]) -> Vec<f64> {
    let parts: Vec<Vec<f64>> = parts.iter().map(|p| f64s(&p).unwrap_or_default()).collect();
    let sizes: Vec<usize> = item_sizes.iter().map(|&s| s as usize).collect();
    gu::interleave(&parts, &sizes)
}

/// `estimateBytesUsed`: per attribute its count, item size, element bytes,
/// array bytes and whether it is interleaved; then the index's bytes.
#[wasm_bindgen]
pub fn shimGeomEstimateBytes(
    counts: &[f64],
    item_sizes: &[f64],
    element_bytes: &[f64],
    byte_lengths: &[f64],
    interleaved: &[u8],
    index_bytes: f64,
) -> f64 {
    gu::estimate_bytes(
        counts,
        item_sizes,
        element_bytes,
        byte_lengths,
        interleaved,
        index_bytes,
    )
}

/// `LineGeometry.setPositions`: a strip as segment pairs.
#[wasm_bindgen]
pub fn shimGeomStripToSegments(src: &[f32]) -> Vec<f32> {
    gu::strip_to_segments(src)
}

/// `ConvexHull`'s half-edges from `faceVertexIndices()`: five numbers an
/// edge (head vertex, face, next, previous, twin or -1).
#[wasm_bindgen]
pub fn shimGeomHalfEdges(loops: &[u32]) -> Vec<i32> {
    gu::half_edges(loops)
        .into_iter()
        .map(|v| v as i32)
        .collect()
}

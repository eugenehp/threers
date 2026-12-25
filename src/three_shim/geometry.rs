//! BufferAttribute and BufferGeometry: typed-array normalisation, item size and
//! draw range bookkeeping, groups, `toNonIndexed`, `computeVertexNormals`,
//! `computeTangents`, `applyMatrix4`, interleaved buffers, and the parameter
//! handling of the geometry classes (Box/Sphere/…/Tube/Extrude/Text/Edges/
//! Wireframe/Decal/Parametric/Convex/RoundedBox/Teapot/LineSegments).
//!
//! The vertex data stays in the page's typed arrays. Every kernel here takes
//! slices: the bindings receive the typed array, wasm-bindgen copies it into
//! wasm memory for the call (and back out for a `&mut` slice), and nothing
//! outlives the call. A Rust-owned buffer the page views would save one of
//! those copies, but the arrays belong to three.js objects the page may hold,
//! swap or release (`onUpload`), and a second home for them would have to be
//! kept in step; at 1M vertices the copies are a few milliseconds against the
//! JS loop they replace (see `compute_vertex_normals`).
//!
//! An attribute is read and written through a [`Layout`]: item size, stride
//! and offset (a plain attribute's stride is its item size), and the array's
//! [`ArrayKind`], which decides normalisation and what a JS store of a double
//! into it keeps.

use super::math::{
    js_max, js_round, v2_apply_m3, v3_apply_m4, v3_apply_normal_matrix, v3_cross,
    v3_transform_direction, vec_normalize, Mat3, Mat4, Vec3,
};

/// A typed array's element type, numbered as the glue passes it
/// (`_ARRAY_KINDS` in the shim). `Half` is a `Float16BufferAttribute`'s
/// `Uint16Array` of half-float bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrayKind {
    F32 = 0,
    F64 = 1,
    I8 = 2,
    U8 = 3,
    U8Clamped = 4,
    I16 = 5,
    U16 = 6,
    I32 = 7,
    U32 = 8,
    Half = 9,
}

impl ArrayKind {
    pub fn from_code(code: u32) -> Option<Self> {
        use ArrayKind::*;
        [F32, F64, I8, U8, U8Clamped, I16, U16, I32, U32, Half]
            .get(code as usize)
            .copied()
    }
}

pub const INVALID_COMPONENT: &str = "Invalid component type.";

/// three.js r165 `MathUtils.denormalize`: a normalised integer to its float.
pub fn denormalize(v: f64, kind: ArrayKind) -> Result<f64, &'static str> {
    use ArrayKind::*;
    Ok(match kind {
        F32 => v,
        U32 => v / 4294967295.0,
        U16 | Half => v / 65535.0,
        U8 => v / 255.0,
        I32 => js_max(v / 2147483647.0, -1.0),
        I16 => js_max(v / 32767.0, -1.0),
        I8 => js_max(v / 127.0, -1.0),
        F64 | U8Clamped => return Err(INVALID_COMPONENT),
    })
}

/// three.js r165 `MathUtils.normalize`: a float to its normalised integer.
pub fn normalize(v: f64, kind: ArrayKind) -> Result<f64, &'static str> {
    use ArrayKind::*;
    Ok(match kind {
        F32 => v,
        U32 => js_round(v * 4294967295.0),
        U16 | Half => js_round(v * 65535.0),
        U8 => js_round(v * 255.0),
        I32 => js_round(v * 2147483647.0),
        I16 => js_round(v * 32767.0),
        I8 => js_round(v * 127.0),
        F64 | U8Clamped => return Err(INVALID_COMPONENT),
    })
}

/// three.js r165 `DataUtils.fromHalfFloat`: exact.
pub fn from_half(bits: u16) -> f64 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = i32::from((bits >> 10) & 0x1f);
    let m = f64::from(bits & 0x3ff);
    match e {
        0 => sign * m * 2f64.powi(-24),
        31 if m == 0.0 => sign * f64::INFINITY,
        31 => f64::NAN,
        _ => sign * (1.0 + m / 1024.0) * 2f64.powi(e - 15),
    }
}

/// three.js r165 `DataUtils.toHalfFloat`: clamped to ±65504, through a
/// float32, then its base/shift tables — the mantissa is truncated, not
/// rounded.
pub fn to_half(v: f64) -> u16 {
    let v = if v.is_nan() {
        v
    } else {
        v.clamp(-65504.0, 65504.0)
    };
    let f = (v as f32).to_bits();
    let i = (f >> 23) & 0x1ff;
    let e = (i & 0xff) as i32 - 127;
    let sign: u32 = if i & 0x100 != 0 { 0x8000 } else { 0 };
    let (base, shift) = if e < -27 {
        (0, 24)
    } else if e < -14 {
        (0x0400 >> (-e - 14), (-e - 1) as u32)
    } else if e <= 15 {
        (((e + 15) as u32) << 10, 13)
    } else if e < 128 {
        (0x7c00, 24)
    } else {
        (0x7c00, 13)
    };
    ((base | sign) + ((f & 0x007f_ffff) >> shift)) as u16
}

/// What a typed array of `kind` keeps of `a[i] = v`.
pub fn js_store(kind: ArrayKind, v: f64) -> f64 {
    fn int(v: f64, bits: i32, signed: bool) -> f64 {
        if !v.is_finite() {
            return 0.0;
        }
        let m = 2f64.powi(bits);
        let mut r = v.trunc().rem_euclid(m);
        if signed && r >= m / 2.0 {
            r -= m;
        }
        r + 0.0
    }
    use ArrayKind::*;
    match kind {
        F32 => v as f32 as f64,
        F64 => v,
        I8 => int(v, 8, true),
        U8 => int(v, 8, false),
        U8Clamped if v.is_nan() => 0.0,
        U8Clamped => v.clamp(0.0, 255.0).round_ties_even(),
        I16 => int(v, 16, true),
        U16 | Half => int(v, 16, false),
        I32 => int(v, 32, true),
        U32 => int(v, 32, false),
    }
}

/// An attribute component as three.js's `getX` returns it, from the raw
/// array element.
pub fn decode(raw: f64, kind: ArrayKind, normalized: bool) -> Result<f64, &'static str> {
    let v = if kind == ArrayKind::Half {
        from_half(raw as u16)
    } else {
        raw
    };
    if normalized {
        denormalize(v, kind)
    } else {
        Ok(v)
    }
}

/// The value three.js's `setX` writes into the array for `v` (the array's
/// own store conversion still applies, see [`js_store`]).
pub fn encode(v: f64, kind: ArrayKind, normalized: bool) -> Result<f64, &'static str> {
    let v = if normalized { normalize(v, kind)? } else { v };
    Ok(if kind == ArrayKind::Half {
        f64::from(to_half(v))
    } else {
        v
    })
}

/// A typed-array element.
pub trait Elem: Copy {
    fn get(self) -> f64;
    /// From a value [`js_store`] has already converted, so exact.
    fn put(v: f64) -> Self;
}
macro_rules! elem {
    ($($t:ty)*) => {$(
        impl Elem for $t {
            #[inline(always)]
            fn get(self) -> f64 { self as f64 }
            #[inline(always)]
            fn put(v: f64) -> Self { v as $t }
        }
    )*};
}
elem!(f32 f64 i8 u8 i16 u16 i32 u32);

/// Where an attribute's components sit in its array.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub item_size: usize,
    /// Elements per vertex: the item size, or an `InterleavedBuffer`'s stride.
    pub stride: usize,
    pub offset: usize,
    /// three.js's `count`; an `InterleavedBuffer`'s need not be whole.
    pub count: f64,
    pub normalized: bool,
    pub kind: ArrayKind,
}

impl Layout {
    /// A plain `BufferAttribute`'s layout.
    pub fn packed(item_size: usize, count: f64, kind: ArrayKind, normalized: bool) -> Self {
        Layout {
            item_size,
            stride: item_size,
            offset: 0,
            count,
            normalized,
            kind,
        }
    }
    /// The vertices a three.js `for (i < count)` loop visits.
    fn vertices(&self) -> usize {
        if self.count > 0.0 {
            self.count.ceil() as usize
        } else {
            0
        }
    }
    #[inline(always)]
    fn at(&self, i: usize, c: usize) -> usize {
        i * self.stride + self.offset + c
    }
    /// `getComponent(i, c)`; NaN past the end of the array, as JS's
    /// `undefined` comes out of arithmetic.
    #[inline(always)]
    pub fn get<T: Elem>(&self, a: &[T], i: usize, c: usize) -> Result<f64, &'static str> {
        match a.get(self.at(i, c)) {
            Some(&v) => decode(v.get(), self.kind, self.normalized),
            None => Ok(f64::NAN),
        }
    }
    /// `setComponent(i, c, v)`; past the end, nothing, as a typed array.
    #[inline(always)]
    pub fn set<T: Elem>(
        &self,
        a: &mut [T],
        i: usize,
        c: usize,
        v: f64,
    ) -> Result<(), &'static str> {
        let v = encode(v, self.kind, self.normalized)?;
        if let Some(slot) = a.get_mut(self.at(i, c)) {
            *slot = T::put(js_store(self.kind, v));
        }
        Ok(())
    }
    fn get3<T: Elem>(&self, a: &[T], i: usize) -> Result<Vec3, &'static str> {
        Ok([self.get(a, i, 0)?, self.get(a, i, 1)?, self.get(a, i, 2)?])
    }
    fn set3<T: Elem>(&self, a: &mut [T], i: usize, v: Vec3) -> Result<(), &'static str> {
        for (c, &x) in v.iter().enumerate() {
            self.set(a, i, c, x)?;
        }
        Ok(())
    }
}

/// The matrix an attribute is transformed by, three.js's four methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    /// `applyMatrix3`: a Vector2 per item when the item size is 2.
    Matrix3 = 0,
    Matrix4 = 1,
    /// `applyNormalMatrix`: by a Matrix3, normalised.
    NormalMatrix = 2,
    /// `transformDirection`: the Matrix4's upper 3×3, normalised.
    Direction = 3,
}

impl Transform {
    pub fn from_code(code: u32) -> Option<Self> {
        use Transform::*;
        [Matrix3, Matrix4, NormalMatrix, Direction]
            .get(code as usize)
            .copied()
    }
}

/// three.js r165 `BufferAttribute.applyMatrix3` / `applyMatrix4` /
/// `applyNormalMatrix` / `transformDirection` (and the
/// `InterleavedBufferAttribute` ones): each vertex read in f64 through the
/// accessors, transformed, written back through `setXY` / `setXYZ`. `m` holds
/// a Matrix3 in its first 9 elements for `Matrix3` and `NormalMatrix`.
pub fn attr_transform<T: Elem>(
    a: &mut [T],
    l: &Layout,
    op: Transform,
    m: &Mat4,
) -> Result<(), &'static str> {
    let m3: Mat3 = m[..9].try_into().unwrap();
    for i in 0..l.vertices() {
        if op == Transform::Matrix3 && l.item_size == 2 {
            let v = v2_apply_m3([l.get(a, i, 0)?, l.get(a, i, 1)?], &m3);
            l.set(a, i, 0, v[0])?;
            l.set(a, i, 1, v[1])?;
            continue;
        }
        let v = l.get3(a, i)?;
        let v = match op {
            Transform::Matrix3 => super::math::v3_apply_m3(v, &m3),
            Transform::Matrix4 => v3_apply_m4(v, m),
            Transform::NormalMatrix => v3_apply_normal_matrix(v, &m3),
            Transform::Direction => v3_transform_direction(v, m),
        };
        l.set3(a, i, v)?;
    }
    Ok(())
}

/// three.js r165 `normalizeNormals`: each vertex scaled to unit length
/// (`Vector3.normalize`, so a zero vector stays zero).
pub fn normalize_normals<T: Elem>(a: &mut [T], l: &Layout) -> Result<(), &'static str> {
    for i in 0..l.vertices() {
        let v = vec_normalize(l.get3(a, i)?);
        l.set3(a, i, v)?;
    }
    Ok(())
}

/// The raw elements, `item_size` a vertex: an interleaved attribute's
/// `_deinterleaved()` (three.js's `clone()` / `toJSON()` without shared data).
pub fn gather<T: Elem>(a: &[T], l: &Layout) -> Vec<T> {
    let mut out = Vec::with_capacity(l.vertices() * l.item_size);
    for i in 0..l.vertices() {
        for c in 0..l.item_size {
            out.push(
                a.get(l.at(i, c))
                    .copied()
                    .unwrap_or_else(|| T::put(js_store(l.kind, f64::NAN))),
            );
        }
    }
    out
}

/// The values as three.js's accessors read them, packed `item_size` a vertex
/// over the whole vertices (`Math.floor(count)`), each in `f64` or rounded to
/// `f32`: how geometry crosses into the Rust renderer (`_attrPacked`) and into
/// the kernels below.
pub fn values<T: Elem, U: Elem>(a: &[T], l: &Layout) -> Result<Vec<U>, &'static str> {
    let n = if l.count > 0.0 {
        l.count.floor() as usize
    } else {
        0
    };
    let mut out = Vec::with_capacity(n * l.item_size);
    for i in 0..n {
        for c in 0..l.item_size {
            out.push(U::put(l.get(a, i, c)?));
        }
    }
    Ok(out)
}

/// Packed values written back through the attribute's setters: the inverse
/// of [`values`].
pub fn scatter<T: Elem>(a: &mut [T], l: &Layout, src: &[f32]) -> Result<(), &'static str> {
    for (k, &v) in src.iter().enumerate() {
        l.set(a, k / l.item_size, k % l.item_size, f64::from(v))?;
    }
    Ok(())
}

/// three.js r165 `toNonIndexed`'s `convertBufferAttribute`: the raw elements
/// of each indexed vertex in index order, interleaved or not.
pub fn expand<T: Elem>(a: &[T], l: &Layout, index: &[u32]) -> Vec<T> {
    let mut out = Vec::with_capacity(index.len() * l.item_size);
    for &v in index {
        for c in 0..l.item_size {
            out.push(
                a.get(l.at(v as usize, c))
                    .copied()
                    .unwrap_or_else(|| T::put(js_store(l.kind, f64::NAN))),
            );
        }
    }
    out
}

/// A packed array's item `i`, NaN past its end.
#[inline(always)]
fn item3<T: Elem>(a: &[T], item_size: usize, i: usize) -> Vec3 {
    let o = i * item_size;
    // the whole item in range: one check (the common case, inlined)
    if let Some(s) = a.get(o..o + 3) {
        return [s[0].get(), s[1].get(), s[2].get()];
    }
    let at = |c: usize| a.get(o + c).map_or(f64::NAN, |v| v.get());
    [at(0), at(1), at(2)]
}

/// three.js r165 `computeVertexNormals` then `normalizeNormals`, into the
/// normal attribute's packed `f32` array (its current contents are the
/// starting point, as three.js's own attribute is).
///
/// Cross products in f64; each accumulation is stored as `f32` before the
/// next one reads it, as three.js's `setXYZ` into a Float32Array rounds it.
/// Indexed: the normals are zeroed, then each triangle's face normal is added
/// to its three vertices. Not indexed: each vertex takes its triangle's.
/// `positions` are packed values `pos_item_size` a vertex. A triangle left
/// incomplete at the end of the index is skipped.
pub fn compute_vertex_normals<P: Elem>(
    positions: &[P],
    pos_item_size: usize,
    index: Option<&[u32]>,
    normals: &mut [f32],
) {
    let p = |v: usize| item3(positions, pos_item_size, v);
    match index {
        Some(index) => {
            normals.fill(0.0);
            // inlined helpers rather than closures: in the size-tuned wasm
            // build the closures were calls, most of the kernel's time
            for t in index.chunks_exact(3) {
                let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
                let n = face_normal(
                    item3(positions, pos_item_size, a),
                    item3(positions, pos_item_size, b),
                    item3(positions, pos_item_size, c),
                );
                add_normal(normals, a, n);
                add_normal(normals, b, n);
                add_normal(normals, c, n);
            }
        }
        None => {
            let count = positions.len() / pos_item_size.max(1);
            for i in (0..count).step_by(3) {
                let n = face_normal(p(i), p(i + 1), p(i + 2));
                for v in i..i + 3 {
                    if let Some(s) = normals.get_mut(v * 3..v * 3 + 3) {
                        for c in 0..3 {
                            s[c] = n[c] as f32;
                        }
                    }
                }
            }
        }
    }
    for s in normals.chunks_exact_mut(3) {
        let n = vec_normalize([f64::from(s[0]), f64::from(s[1]), f64::from(s[2])]);
        for c in 0..3 {
            s[c] = n[c] as f32;
        }
    }
}

/// `n` added to vertex `v`'s normal, each sum stored as `f32` before the next
/// one reads it (three.js's `setXYZ` into a Float32Array); a vertex past the
/// end left alone.
#[inline(always)]
fn add_normal(normals: &mut [f32], v: usize, n: Vec3) {
    if let Some(s) = normals.get_mut(v * 3..v * 3 + 3) {
        s[0] = (f64::from(s[0]) + n[0]) as f32;
        s[1] = (f64::from(s[1]) + n[1]) as f32;
        s[2] = (f64::from(s[2]) + n[2]) as f32;
    }
}

/// `cb.subVectors(pC, pB).cross(ab.subVectors(pA, pB))`.
#[inline(always)]
fn face_normal(a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    v3_cross(
        [c[0] - b[0], c[1] - b[1], c[2] - b[2]],
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]],
    )
}

/// three.js r165 `computeTangents`, into the tangent attribute's packed `f32`
/// array (4 a vertex; vertices no triangle reaches keep what they had).
/// `positions` and `normals` are packed 3 a vertex, `uvs` 2, all values as
/// the accessors read them; `groups` is `start, count` pairs, the whole index
/// when empty. The caller has checked index, position, normal and uv exist.
pub fn compute_tangents(
    positions: &[f64],
    normals: &[f64],
    uvs: &[f64],
    index: &[u32],
    groups: &[u32],
    tangents: &mut [f32],
) {
    let vertices = positions.len() / 3;
    let mut tan1 = vec![[0.0f64; 3]; vertices];
    let mut tan2 = vec![[0.0f64; 3]; vertices];
    let whole = [0, index.len() as u32];
    let groups = if groups.is_empty() {
        &whole[..]
    } else {
        groups
    };
    let idx = |j: usize| index.get(j).map(|&v| v as usize);
    let uv = |v: usize| {
        [
            uvs.get(v * 2).copied().unwrap_or(f64::NAN),
            uvs.get(v * 2 + 1).copied().unwrap_or(f64::NAN),
        ]
    };
    let triangles = |f: &mut dyn FnMut(usize, usize, usize)| {
        for g in groups.chunks_exact(2) {
            let (start, end) = (g[0] as usize, g[0] as usize + g[1] as usize);
            let mut j = start;
            while j < end {
                if let (Some(a), Some(b), Some(c)) = (idx(j), idx(j + 1), idx(j + 2)) {
                    if a < vertices && b < vertices && c < vertices {
                        f(a, b, c);
                    }
                }
                j += 3;
            }
        }
    };
    triangles(&mut |a, b, c| {
        let (va, vb, vc) = (
            item3(positions, 3, a),
            item3(positions, 3, b),
            item3(positions, 3, c),
        );
        let (uva, uvb, uvc) = (uv(a), uv(b), uv(c));
        let vb = [vb[0] - va[0], vb[1] - va[1], vb[2] - va[2]];
        let vc = [vc[0] - va[0], vc[1] - va[1], vc[2] - va[2]];
        let uvb = [uvb[0] - uva[0], uvb[1] - uva[1]];
        let uvc = [uvc[0] - uva[0], uvc[1] - uva[1]];
        let r = 1.0 / (uvb[0] * uvc[1] - uvc[0] * uvb[1]);
        if !r.is_finite() {
            return;
        }
        let mut sdir = [0.0; 3];
        let mut tdir = [0.0; 3];
        for k in 0..3 {
            sdir[k] = (vb[k] * uvc[1] + vc[k] * -uvb[1]) * r;
            tdir[k] = (vc[k] * uvb[0] + vb[k] * -uvc[0]) * r;
        }
        for v in [a, b, c] {
            for k in 0..3 {
                tan1[v][k] += sdir[k];
                tan2[v][k] += tdir[k];
            }
        }
    });
    triangles(&mut |a, b, c| {
        for v in [a, b, c] {
            let n = item3(normals, 3, v);
            let t = tan1[v];
            let d = n[0] * t[0] + n[1] * t[1] + n[2] * t[2];
            let tmp = vec_normalize([t[0] - n[0] * d, t[1] - n[1] * d, t[2] - n[2] * d]);
            let tmp2 = v3_cross(n, t);
            let test = tmp2[0] * tan2[v][0] + tmp2[1] * tan2[v][1] + tmp2[2] * tan2[v][2];
            let w = if test < 0.0 { -1.0 } else { 1.0 };
            if let Some(s) = tangents.get_mut(v * 4..v * 4 + 4) {
                s.copy_from_slice(&[tmp[0] as f32, tmp[1] as f32, tmp[2] as f32, w]);
            }
        }
    });
}

/// `BufferAttribute`'s `count`: the shim floors it (`length / itemSize | 0`),
/// an `InterleavedBuffer`'s is the plain quotient, as three.js's.
pub fn item_count(len: f64, item_size: f64, truncate: bool) -> f64 {
    let q = len / item_size;
    if !truncate {
        q
    } else if q.is_finite() {
        js_store(ArrayKind::I32, q)
    } else {
        0.0
    }
}

/// The triangles a geometry draws: its index's, or its positions'.
pub fn triangle_count(index_len: Option<f64>, position_len: f64, item_size: f64) -> f64 {
    match index_len {
        Some(n) => (n / 3.0).floor(),
        None => {
            let item_size = if item_size == 0.0 || item_size.is_nan() {
                3.0
            } else {
                item_size
            };
            (position_len / item_size / 3.0).floor()
        }
    }
}

/// `setPolygons`' check: every polygon at least one triangle, and all of
/// them the geometry's `triangles`.
pub fn check_polygons(counts: &[u32], triangles: f64) -> Result<(), String> {
    let mut sum = 0.0;
    for (i, &c) in counts.iter().enumerate() {
        if c == 0 {
            return Err(format!("setPolygons: polygon {i} has zero triangles"));
        }
        sum += f64::from(c);
    }
    if sum != triangles {
        return Err(format!(
            "setPolygons: counts sum to {sum} triangles but the geometry draws {triangles}"
        ));
    }
    Ok(())
}

/// three.js's (pre-r125) `merge(geometry, offset)`: how many elements of the
/// other attribute fit from vertex `offset` on.
pub fn merge_length(len: f64, other_len: f64, other_item_size: f64, offset: f64) -> f64 {
    js_max(0.0, other_len.min(len - other_item_size * offset))
}

/// `inferQuads`' default angles: 40°.
pub fn infer_quads_angle() -> f64 {
    40.0 * std::f64::consts::PI / 180.0
}

/// `QuadGeometry`'s segment count: `Math.max(1, Math.floor(n))`.
pub fn segments(n: f64) -> f64 {
    js_max(1.0, n.floor())
}

/// `QuadGeometry`'s default corners: the unit square in the XY plane,
/// counter-clockwise from bottom-left.
pub const QUAD_CORNERS: [f64; 12] = [
    -0.5, -0.5, 0.0, 0.5, -0.5, 0.0, 0.5, 0.5, 0.0, -0.5, 0.5, 0.0,
];

pub mod primitives;
pub mod utils;

#[cfg(test)]
mod tests;
